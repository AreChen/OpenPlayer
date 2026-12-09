use std::{
    env,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        LazyLock,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow, bail, ensure};
use libmpv2::{Mpv, events::Event};
use libmpv2_sys as sys;
use openplayer_plugin_sdk::{
    RecordingAcceleration, RecordingCodec, RecordingEncoding, RecordingFormat,
};
use tempfile::TempPath;

use super::{MediaInfo, file_path, playable, reserve_file};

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

pub(super) fn encode(
    source: &Path,
    media: &MediaInfo,
    format: RecordingFormat,
    encoding: RecordingEncoding,
    cancelled: &AtomicBool,
) -> Result<(TempPath, &'static str)> {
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
                        encode_with_ffmpeg(binary, source, &output, name, &quality, cancelled)
                    }
                    None => encode_with_mpv(source, &output, name, &quality, cancelled),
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
    output: &Path,
    encoder: &str,
    quality: &[(&str, String)],
    cancelled: &AtomicBool,
) -> Result<()> {
    let input = file_path(source)?;
    let output = file_path(output)?;
    let quality = quality
        .iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect::<Vec<_>>()
        .join(",");
    let mpv = Mpv::with_initializer(|init| {
        for (key, value) in [
            ("config", "no"),
            ("load-scripts", "no"),
            ("ytdl", "no"),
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
        Ok(())
    })?;
    mpv.command("loadfile", &[input])?;
    let mut last_change = Instant::now();
    let mut last_position = None;
    while !cancelled.load(Ordering::Relaxed) {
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
    output: &Path,
    encoder: &str,
    quality: &[(&str, String)],
    cancelled: &AtomicBool,
) -> Result<()> {
    let mut command = Command::new(binary);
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
            "-f",
            "matroska",
            "-i",
        ])
        .arg(source)
        .args([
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
    let mut process = command
        .arg(output)
        .spawn()
        .context("Could not start FFmpeg")?;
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
