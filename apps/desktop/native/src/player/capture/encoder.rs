use std::{
    env,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        LazyLock,
        atomic::{AtomicBool, AtomicU8, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use crate::player::capture::WorkingFile;
use anyhow::{Context, Result, anyhow, bail, ensure};
use libmpv2::events::Event;
use libmpv2_sys as sys;
use openplayer_backend_mpv::Mpv;
use openplayer_plugin_sdk::{
    RecordingAcceleration, RecordingCodec, RecordingEncoding, RecordingFormat,
};

pub(in crate::player) mod export;
#[cfg(windows)]
mod filter;
#[cfg(target_os = "macos")]
mod macos;
mod pause;
use super::{MediaInfo, file_path, playable, reserve_file};

#[cfg(windows)]
pub(in crate::player) mod realtime;
#[cfg(windows)]
mod rgba;

const SAMPLE_INTERVAL: Duration = Duration::from_millis(50);
const ENCODER_STALL_TIMEOUT: Duration = Duration::from_secs(30);
static NATIVE_ENCODER: LazyLock<bool> = LazyLock::new(|| unsafe {
    let handle = sys::mpv_create();
    if handle.is_null() {
        return false;
    }
    // This option exists only when libmpv was built with encoding support.
    let supported = sys::mpv_set_option_string(handle, c"ovc".as_ptr(), c"mpeg4".as_ptr()) >= 0;
    sys::mpv_destroy(handle);
    supported
});
static FFMPEG: LazyLock<Option<PathBuf>> = LazyLock::new(|| {
    let path = env::var_os("PATH")?;
    let filename = if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    };
    // Avoid implicit executable search through the current directory, which
    // may be a folder where the user opened a media file.
    env::split_paths(&path)
        .filter(|directory| directory.is_absolute())
        .map(|directory| directory.join(filename))
        .find(|candidate| candidate.is_file())
});

pub(crate) fn recording_encoding_available() -> bool {
    *NATIVE_ENCODER || FFMPEG.is_some()
}

#[derive(Clone, Copy)]
enum Encoder {
    #[cfg(not(target_os = "macos"))]
    Nvenc,
    #[cfg(not(target_os = "macos"))]
    QuickSync,
    #[cfg(windows)]
    Amf,
    #[cfg(windows)]
    MediaFoundation,
    #[cfg(target_os = "macos")]
    VideoToolbox,
    Software,
    OpenH264,
}

impl Encoder {
    fn name(self, hevc: bool) -> &'static str {
        match (self, hevc) {
            #[cfg(not(target_os = "macos"))]
            (Self::Nvenc, false) => "h264_nvenc",
            #[cfg(not(target_os = "macos"))]
            (Self::Nvenc, true) => "hevc_nvenc",
            #[cfg(not(target_os = "macos"))]
            (Self::QuickSync, false) => "h264_qsv",
            #[cfg(not(target_os = "macos"))]
            (Self::QuickSync, true) => "hevc_qsv",
            #[cfg(windows)]
            (Self::Amf, false) => "h264_amf",
            #[cfg(windows)]
            (Self::Amf, true) => "hevc_amf",
            #[cfg(windows)]
            (Self::MediaFoundation, false) => "h264_mf",
            #[cfg(windows)]
            (Self::MediaFoundation, true) => "hevc_mf",
            #[cfg(target_os = "macos")]
            (Self::VideoToolbox, false) => "h264_videotoolbox",
            #[cfg(target_os = "macos")]
            (Self::VideoToolbox, true) => "hevc_videotoolbox",
            (Self::Software, false) => "libx264",
            (Self::Software, true) => "libx265",
            (Self::OpenH264, _) => "libopenh264",
        }
    }

    fn quality(self, bitrate: u64) -> Vec<(&'static str, String)> {
        match self {
            #[cfg(not(target_os = "macos"))]
            Self::Nvenc => vec![
                ("preset", "p4".into()),
                ("rc", "vbr".into()),
                ("cq", "21".into()),
                ("b", "0".into()),
            ],
            Self::Software => vec![("preset", "veryfast".into()), ("crf", "21".into())],
            #[cfg(windows)]
            Self::MediaFoundation => vec![("hw_encoding", "1".into()), ("b", bitrate.to_string())],
            #[cfg(target_os = "macos")]
            Self::VideoToolbox => vec![("allow_sw", "0".into()), ("b", bitrate.to_string())],
            _ => vec![("b", bitrate.to_string())],
        }
    }
}

#[cfg(windows)]
const HARDWARE: &[Encoder] = &[
    Encoder::Nvenc,
    Encoder::QuickSync,
    Encoder::Amf,
    Encoder::MediaFoundation,
];
#[cfg(target_os = "macos")]
const HARDWARE: &[Encoder] = &[Encoder::VideoToolbox];
#[cfg(not(any(windows, target_os = "macos")))]
const HARDWARE: &[Encoder] = &[Encoder::Nvenc, Encoder::QuickSync];
const AVC_SOFTWARE: &[Encoder] = &[Encoder::Software, Encoder::OpenH264];
const HEVC_SOFTWARE: &[Encoder] = &[Encoder::Software];

pub(in crate::player) struct Excerpt {
    pub start_ms: u64,
    pub end_ms: u64,
    pub progress: std::sync::Arc<AtomicU8>,
}
impl Excerpt {
    fn report(&self, elapsed_ms: u64) {
        self.progress.store(
            (elapsed_ms.saturating_mul(100) / (self.end_ms - self.start_ms)).min(99) as u8,
            Ordering::Relaxed,
        );
    }

    pub(in crate::player) fn export(
        &self,
        source: &Path,
        directory: &Path,
        format: RecordingFormat,
        cancelled: &AtomicBool,
    ) -> Result<PathBuf> {
        ensure!(
            source.is_absolute() && source.is_file() && self.start_ms < self.end_ms,
            "Choose a valid range in a local video"
        );
        let info = super::probe_local(source)?;
        ensure!(
            info.video.is_some()
                && info
                    .duration_seconds
                    .is_some_and(|duration| self.end_ms as f64 <= duration * 1000. + 100.),
            "Range outside local video"
        );
        let mut failure = anyhow!("No compatible encoder available");
        let duration = (self.end_ms - self.start_ms) as f64 / 1000.;
        for ffmpeg in std::iter::once(None).chain(FFMPEG.as_deref().map(Some)) {
            if ffmpeg.is_none() && !*NATIVE_ENCODER {
                continue;
            }
            for &encoder in HARDWARE.iter().chain(AVC_SOFTWARE) {
                ensure!(!cancelled.load(Ordering::Relaxed), "Export cancelled");
                let name = encoder.name(false);
                let quality = encoder.quality(8_000_000);
                let output = reserve_file(directory, "OpenPlayer-clip-", format.extension())?;
                let encoded = match ffmpeg {
                    None => encode_with_mpv(source, &output, name, &quality, cancelled, Some(self)),
                    Some(binary) => encode_with_ffmpeg(
                        binary,
                        source,
                        &output,
                        name,
                        &quality,
                        cancelled,
                        Some(self),
                    ),
                };
                if let Err(error) = encoded {
                    failure = error;
                    continue;
                }
                ensure!(!cancelled.load(Ordering::Relaxed), "Export cancelled");
                let valid = playable(&output).is_some_and(|media| {
                    media.video.is_some()
                        && media
                            .duration_seconds
                            .is_some_and(|d| (d - duration).abs() <= 0.35)
                });
                if valid {
                    ensure!(!cancelled.load(Ordering::Relaxed), "Export cancelled");
                    let saved = output.keep()?;
                    self.progress.store(100, Ordering::Relaxed);
                    return Ok(saved);
                }
                failure = anyhow!("Invalid exported clip length");
            }
        }
        Err(failure)
    }
}

pub(super) fn encode(
    source: &Path,
    media: &MediaInfo,
    format: RecordingFormat,
    encoding: RecordingEncoding,
    cancelled: &AtomicBool,
) -> Result<(WorkingFile, &'static str)> {
    ensure!(
        !cancelled.load(Ordering::Relaxed),
        "Recording encoding was cancelled"
    );
    let video = media
        .video
        .as_ref()
        .context("There is no video track to encode")?;
    let directory = source
        .parent()
        .context("The recording directory is missing")?;
    let hevc = encoding.codec == RecordingCodec::Hevc;
    let bits_per_pixel = if hevc { 0.10 } else { 0.15 };
    let bitrate = (f64::from(video.width.unwrap_or(1280))
        * f64::from(video.height.unwrap_or(720))
        * video.fps.unwrap_or(30.)
        * bits_per_pixel) as u64;
    let bitrate = bitrate.clamp(400_000, 100_000_000);
    let software = if hevc { HEVC_SOFTWARE } else { AVC_SOFTWARE };
    let groups: &[&[Encoder]] = match encoding.acceleration {
        RecordingAcceleration::Automatic => &[HARDWARE, software],
        RecordingAcceleration::Hardware => &[HARDWARE],
        RecordingAcceleration::Software => &[software],
    };
    let mut failure = anyhow!("No compatible recording encoder is available");
    for group in groups {
        // Honor the requested acceleration before falling back to a different
        // mode. A system FFmpeg can supply encoders missing from libmpv.
        for ffmpeg in std::iter::once(None).chain(FFMPEG.as_deref().map(Some)) {
            if ffmpeg.is_none() && !*NATIVE_ENCODER {
                continue;
            }
            for &encoder in *group {
                ensure!(
                    !cancelled.load(Ordering::Relaxed),
                    "Recording encoding was cancelled"
                );
                let name = encoder.name(hevc);
                let quality = encoder.quality(bitrate);
                let output = reserve_file(directory, "OpenPlayer-encoded-", format.extension())?;
                let result = match ffmpeg {
                    Some(binary) => {
                        encode_with_ffmpeg(binary, source, &output, name, &quality, cancelled, None)
                    }
                    None => encode_with_mpv(source, &output, name, &quality, cancelled, None),
                };
                let result = result.and_then(|()| {
                    let codec = if hevc { "hevc" } else { "h264" };
                    let encoded = playable(&output)
                        .with_context(|| format!("{name} produced no playable recording"))?;
                    ensure!(
                        encoded.video.and_then(|video| video.codec).as_deref() == Some(codec),
                        "{name} could not encode a playable recording"
                    );
                    if let (Some(input), Some(output)) =
                        (media.duration_seconds, encoded.duration_seconds)
                    {
                        ensure!(
                            output + (input * 0.05).max(0.5) >= input,
                            "{name} produced an incomplete recording"
                        );
                    }
                    Ok(())
                });
                match result {
                    Ok(()) => return Ok((output, name)),
                    Err(error) => failure = error,
                }
            }
        }
    }
    Err(failure)
}

fn encode_with_mpv(
    source: &Path,
    output: &WorkingFile,
    encoder: &str,
    quality: &[(&str, String)],
    cancelled: &AtomicBool,
    excerpt: Option<&Excerpt>,
) -> Result<()> {
    let quality = quality
        .iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect::<Vec<_>>()
        .join(",");
    #[cfg(any(windows, target_os = "macos"))]
    {
        use crate::player::isolation::export::{self, Encode};
        #[cfg(windows)]
        output.allow_export()?;
        export::encode(
            source,
            Encode {
                output: file_path(output)?.into(),
                encoder: encoder.into(),
                quality,
                range: excerpt.map(|e| (e.start_ms, e.end_ms)),
            },
            excerpt,
            cancelled,
        )
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    transcode(
        file_path(source)?,
        file_path(output)?,
        encoder,
        quality,
        cancelled,
        excerpt,
    )
}

#[cfg(any(windows, target_os = "macos"))]
pub(in crate::player) fn serve_encode(
    io: &mut openplayer_isolation::Pipe,
    source: &str,
    config: crate::player::isolation::export::Encode,
) -> Result<()> {
    let range = config.range.map(|(start_ms, end_ms)| Excerpt {
        start_ms,
        end_ms,
        progress: Default::default(),
    });
    transcode(
        source,
        &config.output,
        &config.encoder,
        config.quality,
        &AtomicBool::new(false),
        range.as_ref(),
        io,
    )
}

fn transcode(
    input: &str,
    output: &str,
    encoder: &str,
    quality: String,
    cancelled: &AtomicBool,
    excerpt: Option<&Excerpt>,
    #[cfg(any(windows, target_os = "macos"))] io: &mut openplayer_isolation::Pipe,
) -> Result<()> {
    let mpv = Mpv::with_initializer(|init| {
        openplayer_backend_mpv::disable_builtin_scripts(&init)?;
        for (key, value) in [
            ("config", "no"),
            ("load-scripts", "no"),
            ("autoload-files", "no"),
            ("access-references", "no"),
            ("stream-lavf-o", "protocol_whitelist=file"),
            ("demuxer-lavf-o", "protocol_whitelist=file"),
            ("stop-playback-on-init-failure", "yes"),
            ("terminal", "no"),
            ("audio-display", "no"),
            ("sid", "no"),
            ("o", output),
            ("ovc", encoder),
            ("ovcopts", quality.as_str()),
            ("oac", "aac"),
            ("oacopts", "b=192000"),
        ] {
            init.set_option(key, value)?;
        }
        if let Some(range) = excerpt {
            init.set_option(
                "start",
                format!("{:.3}", range.start_ms as f64 / 1000.).as_str(),
            )?;
            init.set_option(
                "end",
                format!("{:.3}", range.end_ms as f64 / 1000.).as_str(),
            )?;
        }
        Ok(())
    })?;
    #[cfg(any(windows, target_os = "macos"))]
    crate::player::isolation::input::register(&mpv)?;
    mpv.command("loadfile", &[input])?;
    let mut last_change = Instant::now();
    let mut last_position = None;
    #[cfg(any(windows, target_os = "macos"))]
    let mut heartbeat = Instant::now();
    while !cancelled.load(Ordering::Relaxed) {
        #[cfg(any(windows, target_os = "macos"))]
        if heartbeat.elapsed() >= Duration::from_millis(125) {
            io.send(&Ok::<_, String>(Some(
                excerpt.map_or(0, |e| e.progress.load(Ordering::Relaxed)),
            )))?;
            heartbeat = Instant::now();
        }
        match mpv.wait_event(SAMPLE_INTERVAL.as_secs_f64()) {
            Some(Ok(Event::EndFile(reason)))
                if reason == sys::mpv_end_file_reason_MPV_END_FILE_REASON_EOF =>
            {
                // Destroying this independent core flushes the output trailer.
                return Ok(());
            }
            Some(Ok(Event::EndFile(_) | Event::Shutdown)) => {
                bail!("{encoder} stopped before encoding completed")
            }
            Some(Err(error)) => {
                return Err(error).context(format!("{encoder} could not encode the recording"));
            }
            _ => {}
        }
        let position = mpv
            .get_property::<f64>("time-pos")
            .ok()
            .filter(|value| value.is_finite());
        if position.is_some() && position != last_position {
            if let (Some(range), Some(pos)) = (excerpt, position) {
                range.report(((pos * 1000.) as u64).saturating_sub(range.start_ms));
            }
            last_position = position;
            last_change = Instant::now();
        }
        ensure!(
            last_change.elapsed() < ENCODER_STALL_TIMEOUT,
            "{encoder} stopped advancing"
        );
    }
    bail!("Recording encoding was cancelled")
}

fn encode_with_ffmpeg(
    binary: &Path,
    source: &Path,
    output: &WorkingFile,
    encoder: &str,
    quality: &[(&str, String)],
    cancelled: &AtomicBool,
    excerpt: Option<&Excerpt>,
) -> Result<()> {
    #[cfg(target_os = "macos")]
    let mut command = macos::command(binary, export::Input::Local(source), Some(output), None)?;
    #[cfg(not(target_os = "macos"))]
    let mut command = std::process::Command::new(binary);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW
        command.creation_flags(0x0800_0000);
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .args([
            "-nostdin",
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-protocol_whitelist",
            "file",
        ]);
    if let Some(range) = excerpt {
        command
            .args([
                "-ss",
                &format!("{:.3}", range.start_ms as f64 / 1000.),
                "-progress",
                "pipe:1",
            ])
            .stdout(Stdio::piped());
    } else {
        command.args(["-f", "matroska"]);
    }
    command.arg("-i").arg(source);
    if let Some(range) = excerpt {
        command.args([
            "-t",
            &format!("{:.3}", (range.end_ms - range.start_ms) as f64 / 1000.),
        ]);
    }
    command.args([
        "-map", "0:V:0", "-map", "0:a:0?", "-c:v", encoder, "-c:a", "aac", "-b:a", "192k",
    ]);
    for (key, value) in quality {
        let flag = if *key == "b" {
            "-b:v".into()
        } else {
            format!("-{key}")
        };
        command.args([&flag, value]);
    }
    command.arg(output);
    #[cfg(windows)]
    let mut process = {
        output.allow_export()?;
        filter::spawn(&mut command, filter::Mode::Encode, None, 0)?
    };
    #[cfg(unix)]
    let mut process = command.spawn().context("Could not start FFmpeg")?;
    if let (Some(pipe), Some(range)) = (process.stdout.take(), excerpt) {
        let range = Excerpt {
            start_ms: range.start_ms,
            end_ms: range.end_ms,
            progress: range.progress.clone(),
        };
        thread::spawn(move || {
            for line in reports(pipe).map_while(Result::ok) {
                let line = String::from_utf8_lossy(&line);
                if let Some(us) = line
                    .trim_end()
                    .strip_prefix("out_time_us=")
                    .and_then(|s| s.parse::<u64>().ok())
                {
                    range.report(us / 1000);
                }
            }
        });
    }
    loop {
        match process.try_wait() {
            Ok(Some(status)) => {
                ensure!(status.success(), "FFmpeg could not encode with {encoder}");
                return Ok(());
            }
            Ok(None) if !cancelled.load(Ordering::Relaxed) => thread::sleep(SAMPLE_INTERVAL),
            result => {
                // Reap our own worker before its temporary output is cleaned up.
                let _ = process.kill();
                let _ = process.wait();
                result.context("Could not wait for the FFmpeg encoder")?;
                bail!("Recording encoding was cancelled");
            }
        }
    }
}

// A worker controls its progress stream, including newlines. Do not buffer
// an unbounded line of metadata in the host, even on a failed conversion.
fn reports(source: impl std::io::Read) -> impl Iterator<Item = std::io::Result<Vec<u8>>> {
    use std::io::{BufRead, BufReader, Error, ErrorKind, Read};
    let mut reader = BufReader::new(source);
    std::iter::from_fn(move || {
        let mut line = Vec::new();
        match reader.by_ref().take(16385).read_until(b'\n', &mut line) {
            Ok(0) => None,
            Ok(n) if n > 16384 => Some(Err(Error::new(
                ErrorKind::InvalidData,
                "Oversize encoder message",
            ))),
            Ok(_) => Some(Ok(line)),
            Err(e) => Some(Err(e)),
        }
    })
}

#[test]
fn encoder_progress_is_bounded() {
    let data = vec![b'A'; 65536];
    assert!(reports(data.as_slice()).next().unwrap().is_err());
    assert_eq!(reports(b"one\r\ntwo".as_slice()).count(), 2);
}

#[test]
#[ignore = "requires OPENPLAYER_CLIP_SOURCE local test video and a video encoder"]
fn real_clip_export() -> Result<()> {
    let source =
        std::fs::canonicalize(env::var_os("OPENPLAYER_CLIP_SOURCE").context("video required")?)?;
    let directory = tempfile::tempdir()?;
    let range = Excerpt {
        start_ms: 1790,
        end_ms: 5020,
        progress: Default::default(),
    };
    let cancelled = AtomicBool::new(true);
    assert!(
        range
            .export(&source, directory.path(), RecordingFormat::Mp4, &cancelled)
            .is_err()
    );
    assert_eq!(directory.path().read_dir()?.count(), 0);
    cancelled.store(false, Ordering::Relaxed);
    for format in [RecordingFormat::Mp4, RecordingFormat::Mkv] {
        let saved = range.export(&source, directory.path(), format, &cancelled)?;
        let info = super::probe_local(&saved)?;
        eprintln!(
            "{format:?} duration {:?} codec {:?}",
            info.duration_seconds,
            info.video.and_then(|v| v.codec)
        );
        assert_eq!(range.progress.load(Ordering::Relaxed), 100);
    }
    Ok(())
}
