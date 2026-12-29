//! Transcode an authorized, seekable input. Paths and network transport
//! are resolved by the host. Guests only supply typed export settings.
#[cfg(windows)]
use super::filter;
use super::{Excerpt, FFMPEG, SAMPLE_INTERVAL, pause::Pause};
use crate::player::capture::reserve_file;
use anyhow::{Context, Result, bail, ensure};
use openplayer_plugin_sdk::{
    ExportCodec, ExportFormat, ExportPriority, RecordingAcceleration, TrackSelection, VideoExport,
};
use std::{
    ffi::OsStr,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

#[cfg(windows)]
pub(in crate::player) mod offline;
#[derive(Default)]
pub(in crate::player) struct Control {
    #[cfg(windows)]
    pub effects: Option<offline::Plan>,
    pub cancelled: Arc<AtomicBool>,
    pub paused: AtomicBool,
}

#[derive(Clone, Copy)]
pub(in crate::player) enum Input<'a> {
    Local(&'a Path),
    Relay(&'a str),
}

impl Input<'_> {
    fn add(&self, command: &mut Command, start_ms: u64) -> Result<()> {
        let (path, protocols): (&OsStr, &str) = match self {
            Self::Local(path) => {
                ensure!(
                    path.is_absolute() && path.is_file(),
                    "Media file unavailable"
                );
                (path.as_os_str(), "file")
            }
            Self::Relay(url) => {
                ensure!(
                    url.starts_with("http://127.0.0.1:"),
                    "Expected a host media relay"
                );
                command.args(["-rw_timeout", "15000000"]);
                (OsStr::new(url), "http,tcp,crypto")
            }
        };
        command.args(["-protocol_whitelist", protocols]);
        if start_ms > 0 {
            command.args(["-ss", &seconds(start_ms)]);
        }
        command.arg("-i").arg(path);
        Ok(())
    }
}

fn seconds(ms: u64) -> String {
    format!("{}.{:03}", ms / 1000, ms % 1000)
}

pub(in crate::player) fn available() -> bool {
    FFMPEG.is_some()
}

fn worker(
    priority: ExportPriority,
    #[cfg(target_os = "macos")] grants: (Input<'_>, Option<&Path>, Option<&Path>),
) -> Result<Command> {
    let mut cmd = base(
        priority,
        #[cfg(target_os = "macos")]
        Some(grants),
    )?;
    cmd.args(["-progress", "pipe:1"]);
    Ok(cmd)
}

pub(in crate::player) fn preview(
    input: Input<'_>,
    position_ms: u64,
    cancel: &AtomicBool,
) -> Result<image::RgbaImage> {
    let mut cmd = base(
        ExportPriority::Playback,
        #[cfg(target_os = "macos")]
        Some((input, None, None)),
    )?;
    cmd.args(["-threads", "2", "-filter_threads", "1"]);
    input.add(&mut cmd, position_ms)?;
    // Keep the display aspect ratio, including non-square pixels. Padding to
    // 16:9 here would leave the comparison slider over empty space on portraits.
    cmd.args(["-map","0:V:0","-frames:v","1","-vf",
        "scale='max(1,round(min(1,dar)*640))':'max(1,round(min(1,1/dar)*640))',setsar=1,format=rgba",
        "-an","-sn","-threads:v","1","-c:v","png","-compression_level","1","-f","image2pipe","pipe:1"]);
    #[cfg(windows)]
    let mut child = filter::spawn(
        &mut cmd,
        filter::Mode::Encode,
        None,
        priority_flag(ExportPriority::Playback),
    )?;
    #[cfg(unix)]
    let mut child = cmd.spawn()?;
    let pipe = child.stdout.take().context("No preview stream")?;
    let reader = thread::spawn(move || -> Result<_> {
        let mut data = Vec::new();
        pipe.take(2 * 1024 * 1024).read_to_end(&mut data)?;
        let mut decoder =
            image::ImageReader::with_format(std::io::Cursor::new(data), image::ImageFormat::Png);
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(640);
        limits.max_image_height = Some(640);
        decoder.limits(limits);
        let mut frame = decoder.decode()?.into_rgba8();
        for p in frame.pixels_mut() {
            p.0.swap(0, 2);
        }
        Ok(frame)
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(12);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if !cancel.load(Ordering::Acquire) && std::time::Instant::now() < deadline => {
                thread::sleep(SAMPLE_INTERVAL)
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break;
            }
        }
    }
    reader
        .join()
        .map_err(|_| anyhow::anyhow!("Preview interrupted"))?
        .context("No preview frame")
}

#[cfg(windows)]
fn priority_flag(priority: ExportPriority) -> u32 {
    use windows_sys::Win32::System::Threading::{BELOW_NORMAL_PRIORITY_CLASS, IDLE_PRIORITY_CLASS};
    match priority {
        ExportPriority::Playback => IDLE_PRIORITY_CLASS,
        ExportPriority::Balanced => BELOW_NORMAL_PRIORITY_CLASS,
        ExportPriority::Export => 0,
    }
}

#[cfg(any(windows, test))]
fn base_command(priority: ExportPriority) -> Result<Command> {
    base(
        priority,
        #[cfg(target_os = "macos")]
        None,
    )
}
fn base(
    priority: ExportPriority,
    #[cfg(target_os = "macos")] grants: Option<(Input<'_>, Option<&Path>, Option<&Path>)>,
) -> Result<Command> {
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let tool = FFMPEG.as_ref().context("Video export requires FFmpeg")?;
        match grants {
            Some((input, out, subtitle)) => super::macos::command(tool, input, out, subtitle)?,
            None => Command::new(tool),
        }
    };
    #[cfg(not(target_os = "macos"))]
    let mut cmd = Command::new(FFMPEG.as_ref().context("Video export requires FFmpeg")?);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(
            windows_sys::Win32::System::Threading::CREATE_NO_WINDOW | priority_flag(priority),
        );
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let nice = match priority {
            ExportPriority::Playback => 12,
            ExportPriority::Balanced => 5,
            ExportPriority::Export => 0,
        };
        // SAFETY: setpriority on this child only. No allocation or locks after fork.
        unsafe {
            cmd.pre_exec(move || {
                libc::setpriority(libc::PRIO_PROCESS, 0, nice);
                Ok(())
            });
        }
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y"]);
    Ok(cmd)
}

fn run(
    cmd: &mut Command,
    range: &Excerpt,
    control: &Control,
    _priority: ExportPriority,
    _raw: Option<std::fs::File>,
) -> Result<bool> {
    ensure!(
        !control.cancelled.load(Ordering::Acquire),
        "Export cancelled"
    );
    #[cfg(windows)]
    let mut child = filter::spawn(cmd, filter::Mode::Encode, _raw, priority_flag(_priority))?;
    #[cfg(unix)]
    let mut child = cmd.spawn().context("Start FFmpeg")?;
    let pipe = child.stdout.take().context("Missing progress stream")?;
    let progress = Excerpt {
        start_ms: range.start_ms,
        end_ms: range.end_ms,
        progress: range.progress.clone(),
    };
    let activity = Arc::new(AtomicBool::new(false));
    let worker_activity = activity.clone();
    let reader = thread::spawn(move || {
        let mut last = None;
        for line in super::reports(pipe).map_while(Result::ok) {
            let line = String::from_utf8_lossy(&line);
            if let Some(ms) = line
                .trim_end()
                .strip_prefix("out_time_us=")
                .and_then(|v| v.parse::<u64>().ok())
            {
                if last != Some(ms) {
                    last = Some(ms);
                    worker_activity.store(true, Ordering::Release);
                }
                progress.report(ms / 1000);
            }
        }
    });
    let mut active = std::time::Instant::now();
    let result = loop {
        if control.paused.load(Ordering::Acquire) && !control.cancelled.load(Ordering::Acquire) {
            if let Ok(_guard) = Pause::start(&child) {
                while control.paused.load(Ordering::Acquire)
                    && !control.cancelled.load(Ordering::Acquire)
                {
                    thread::sleep(SAMPLE_INTERVAL);
                }
            } else {
                control.paused.store(false, Ordering::Release);
            }
            active = std::time::Instant::now();
        }
        if activity.swap(false, Ordering::Acquire) {
            active = std::time::Instant::now();
        }
        if active.elapsed() > std::time::Duration::from_secs(120) {
            let _ = child.kill();
            let _ = child.wait();
            break Err(anyhow::anyhow!("Video encoder stopped making progress"));
        }
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status.success()),
            Ok(None) if !control.cancelled.load(Ordering::Acquire) => {
                thread::sleep(SAMPLE_INTERVAL)
            }
            result => {
                let _ = child.kill();
                let _ = child.wait();
                break result
                    .context("Export worker failed")
                    .and_then(|_| anyhow::bail!("Export cancelled"));
            }
        }
    };
    let _ = reader.join();
    result
}

fn codecs(spec: &VideoExport) -> Vec<String> {
    match spec.format {
        ExportFormat::Gif => return vec!["gif".into()],
        ExportFormat::Webp => return vec!["libwebp_anim".into()],
        _ => {}
    }
    let (codec, software) = match spec.codec {
        ExportCodec::H264 => ("h264", "libx264"),
        ExportCodec::Hevc => ("hevc", "libx265"),
        ExportCodec::Av1 => ("av1", "libsvtav1"),
    };
    if spec.nvenc_device.is_some() {
        return vec![format!("{codec}_nvenc")];
    }
    let mut names = vec![];
    if spec.acceleration != RecordingAcceleration::Software {
        #[cfg(target_os = "macos")]
        names.push(format!("{codec}_videotoolbox"));
        #[cfg(not(target_os = "macos"))]
        for backend in ["nvenc", "qsv", "amf"] {
            names.push(format!("{codec}_{backend}"));
        }
    }
    if spec.acceleration != RecordingAcceleration::Hardware {
        names.push(software.to_owned());
        if spec.codec == ExportCodec::Av1 {
            names.push("libaom-av1".into());
        }
    }
    names
}

fn map_track(command: &mut Command, kind: &str, sel: TrackSelection) {
    let map = match sel {
        TrackSelection::None => return,
        TrackSelection::All => format!("0:{kind}?"),
        TrackSelection::Index(n) => format!("0:{kind}:{n}"),
    };
    command.args(["-map", &map]);
}

fn filters(spec: &VideoExport, quality: u8, seeked: bool) -> String {
    let mut filters = vec![];
    // Accurate input seeking drops the preceding picture. Its sub-frame
    // remainder can round up to a blank first frame at the encoder time base.
    // Leave delayed tracks, untrimmed sources and provider timestamps intact.
    if seeked && !spec.enhanced {
        filters.push("setpts='PTS-if(gt(STARTPTS,0)*gt(FRAME_RATE,0)*lt(STARTPTS*TB*FRAME_RATE,1),STARTPTS,0)'".into());
    }
    if let Some(rate) = spec.fps.or(spec.format.animated().then_some(15)) {
        filters.push(format!("fps={rate}"));
    }
    if spec.burn_subtitle.is_some() {
        filters.push("subtitles=cues.ass".into());
    }
    let w = spec
        .width
        .or((spec.format.animated() && spec.height.is_none()).then_some(480));
    match (w, spec.height) {
        (Some(w), Some(h)) => filters.push(format!(
            "scale={w}:{h}:force_original_aspect_ratio=decrease:force_divisible_by=2"
        )),
        (Some(w), None) => filters.push(format!("scale={w}:-2")),
        (None, Some(h)) => filters.push(format!("scale=-2:{h}")),
        _ => {}
    }
    if !spec.format.animated() {
        filters.push("pad=ceil(iw/2)*2:ceil(ih/2)*2,format=yuv420p".into());
    }
    if spec.format == ExportFormat::Gif {
        let colors = 16 + u32::from(quality) * 240 / 100;
        filters.push(format!("split[a][b];[a]palettegen=max_colors={colors}:stats_mode=single[p];[b][p]paletteuse=new=1:dither=bayer"));
    }
    filters.join(",")
}

fn options(cmd: &mut Command, spec: &VideoExport, codec: &str, quality: u8, seeked: bool) {
    cmd.args([
        "-map",
        if spec.enhanced { "1:V:0" } else { "0:V:0" },
        "-c:v",
        codec,
        "-vf",
        &filters(spec, quality, seeked),
    ]);
    if spec.format.animated() {
        cmd.args([
            "-an",
            "-sn",
            "-map_chapters",
            "-1",
            "-loop",
            &spec.loop_count.to_string(),
        ]);
        if spec.format == ExportFormat::Webp {
            cmd.args(["-quality", &quality.to_string()]);
        }
        return;
    }
    if spec.enhanced {
        cmd.args(["-fps_mode", "passthrough", "-bf", "0"]);
    }
    if let Some(id) = spec.nvenc_device {
        cmd.args(["-gpu", &id.to_string()]);
    }
    if codec.starts_with("lib") && spec.priority == ExportPriority::Playback {
        cmd.args(["-threads:v", "2"]);
    }
    map_track(cmd, "a", spec.audio);
    if spec.burn_subtitle.is_none() {
        map_track(cmd, "s", spec.subtitles);
    }
    cmd.args(["-map_chapters", if spec.chapters { "0" } else { "-1" }]);
    match spec.format {
        ExportFormat::Mkv => {
            cmd.args(["-c:a", "copy", "-c:s", "copy"]);
        }
        ExportFormat::Mp4 => {
            cmd.args([
                "-c:a",
                "aac",
                "-b:a",
                "192k",
                "-c:s",
                "mov_text",
                "-movflags",
                "+faststart",
            ]);
        }
        _ => unreachable!(),
    }
    let q = (48 - u32::from(quality) * 36 / 100).to_string();
    if let Some(bitrate) = spec.bitrate_kbps {
        cmd.args(["-b:v", &format!("{bitrate}k")]);
    } else if codec.starts_with("lib") {
        cmd.args(["-crf", &q]);
    } else if codec.ends_with("_nvenc") {
        cmd.args(["-rc", "vbr", "-cq", &q, "-b:v", "0"]);
    } else if codec.ends_with("_qsv") {
        cmd.args(["-global_quality", &q]);
    } else {
        cmd.args(["-b:v", &format!("{}k", 500 + u32::from(quality) * 120)]);
    }
    match codec {
        "libx264" | "libx265" => {
            cmd.args(["-preset", "veryfast"]);
        }
        "libsvtav1" => {
            cmd.args(["-preset", "9"]);
        }
        "libaom-av1" => {
            cmd.args(["-cpu-used", "8"]);
        }
        _ => {}
    }
}

pub(in crate::player) fn export(
    source: Input<'_>,
    directory: &Path,
    spec: &VideoExport,
    range: &Excerpt,
    control: &Control,
) -> Result<PathBuf> {
    encode(source, directory, spec, range, control)?.keep()
}

// Encode a short, isolated sample through the actual export path. It is
// never published, never joins the job list and cannot overwrite a result.
pub(in crate::player) fn comparison(
    source: Input<'_>,
    start_ms: u64,
    duration: u64,
    mut spec: VideoExport,
    control: &Control,
) -> Result<image::RgbaImage> {
    let range = Excerpt {
        start_ms,
        end_ms: (start_ms + 350).min(duration),
        progress: Arc::default(),
    };
    spec.audio = TrackSelection::None;
    spec.subtitles = TrackSelection::None;
    spec.chapters = false;
    spec.max_bytes = None;
    spec.priority = ExportPriority::Playback;
    let file = encode(source, &std::env::temp_dir(), &spec, &range, control)?;
    if spec.format == ExportFormat::Webp {
        let mut input = image::ImageReader::open(&file)?;
        let mut limit = image::Limits::default();
        limit.max_alloc = Some(128 * 1024 * 1024);
        input.limits(limit);
        let mut frame = input
            .decode()?
            .resize(640, 640, image::imageops::FilterType::Triangle)
            .into_rgba8();
        for p in frame.pixels_mut() {
            p.0.swap(0, 2);
        }
        return Ok(frame);
    }
    preview(Input::Local(&file), 0, &control.cancelled)
}

fn encode(
    source: Input<'_>,
    directory: &Path,
    spec: &VideoExport,
    range: &Excerpt,
    control: &Control,
) -> Result<crate::player::capture::WorkingFile> {
    let length = seconds(
        range
            .end_ms
            .checked_sub(range.start_ms)
            .context("Invalid interval")?,
    );
    let temp = tempfile::tempdir()?;
    #[cfg(windows)]
    let subtitle_grant;
    if let Some(index) = spec.burn_subtitle {
        #[cfg(windows)]
        {
            subtitle_grant =
                openplayer_isolation::OutputFile::reserve(&temp.path().join("cues.ass"))?;
            subtitle_grant.allow(openplayer_isolation::Role::Export)?;
        }
        // Use a constant relative filter filename. Source paths never enter filter syntax.
        #[cfg(target_os = "macos")]
        let cues = temp.path().join("cues.ass");
        #[cfg(target_os = "macos")]
        std::fs::File::create_new(&cues)?;
        let mut extract = worker(
            spec.priority,
            #[cfg(target_os = "macos")]
            (source, Some(&cues), None),
        )?;
        source.add(&mut extract, range.start_ms)?;
        extract
            .args([
                "-t",
                &length,
                "-map",
                &format!("0:s:{index}"),
                "-c:s",
                "ass",
            ])
            .arg(temp.path().join("cues.ass"));
        let subtitles = Excerpt {
            start_ms: range.start_ms,
            end_ms: range.end_ms,
            progress: Arc::default(),
        };
        ensure!(
            run(&mut extract, &subtitles, control, spec.priority, None)?,
            "Cannot decode selected text subtitle"
        );
    }
    for codec in codecs(spec) {
        let mut quality = spec.quality;
        loop {
            let out = reserve_file(directory, "OpenPlayer-export-", spec.format.extension())?;
            let mut cmd = worker(
                spec.priority,
                #[cfg(target_os = "macos")]
                (
                    source,
                    Some(&out),
                    spec.burn_subtitle
                        .map(|_| temp.path().join("cues.ass"))
                        .as_deref(),
                ),
            )?;
            cmd.current_dir(temp.path());
            source.add(&mut cmd, range.start_ms)?;
            #[cfg(windows)]
            let mut pipeline = if spec.enhanced {
                Some(offline::Pipeline::start(
                    source, range, control, spec, &mut cmd,
                )?)
            } else {
                None
            };
            #[cfg(not(windows))]
            ensure!(
                !spec.enhanced,
                "Offline effects require Windows and a texture provider"
            );
            // Input seeking starts copied tracks at the preceding keyframe.
            // Discard their negative timestamps before the muxer shifts all tracks.
            cmd.args(["-ss", "0", "-t", &length]);
            options(&mut cmd, spec, &codec, quality, range.start_ms > 0);
            if spec.enhanced && !spec.format.animated() {
                // The RGBA transport carries PTS only. Hold the last real
                // picture to the end of the selection without adding a duplicate.
                cmd.args(["-bsf:v",&format!("setts=duration='if(gt(NEXT_PTS,PTS),NEXT_PTS-PTS,max(1,round({length}/TB)-PTS))'")]);
            }
            cmd.arg(&out);
            #[cfg(windows)]
            let raw = {
                out.allow_export()?;
                pipeline.as_mut().and_then(|p| p.transfer.take())
            };
            #[cfg(unix)]
            let raw = None;
            let success = run(&mut cmd, range, control, spec.priority, raw)?;
            #[cfg(windows)]
            if let Some(pipeline) = pipeline {
                drop(cmd);
                pipeline.finish(success, control)?;
            }
            if !success {
                break;
            }
            ensure!(
                !control.cancelled.load(Ordering::Acquire),
                "Export cancelled"
            );
            let bytes = out.metadata()?.len();
            ensure!(bytes > 0, "Empty export");
            if spec.max_bytes.is_some_and(|limit| bytes > limit) {
                ensure!(
                    spec.format.animated() && quality > 10,
                    "Export exceeds the size limit"
                );
                quality = quality.saturating_sub(15).max(1);
                continue;
            }
            if spec.format.animated() {
                let mut header = [0u8; 12];
                std::fs::File::open(&out)?.read_exact(&mut header)?;
                ensure!(
                    match spec.format {
                        ExportFormat::Gif => header.starts_with(b"GIF8"),
                        ExportFormat::Webp =>
                            header.starts_with(b"RIFF") && &header[8..] == b"WEBP",
                        _ => false,
                    },
                    "Invalid animation"
                );
            } else {
                let info = super::playable(&out).context("Output is not playable")?;
                ensure!(info.video.is_some(), "Missing exported video");
            }
            ensure!(
                !control.cancelled.load(Ordering::Acquire),
                "Export cancelled"
            );
            range.progress.store(100, Ordering::Release);
            return Ok(out);
        }
    }
    bail!("No encoder could export the chosen format and tracks")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "uses FFmpeg with libass and OPENPLAYER_CLIP_SOURCE"]
    fn real_video_export_track_selection_and_burn() -> Result<()> {
        let source =
            std::fs::canonicalize(std::env::var_os("OPENPLAYER_CLIP_SOURCE").context("fixture")?)?;
        let dir = tempfile::tempdir()?;
        let subs = dir.path().join("text.srt");
        std::fs::write(
            &subs,
            "1\n00:00:01,600 --> 00:00:03,200\nOPENPLAYER SUBTITLE TEST\n",
        )?;
        let media = dir.path().join("tracks.mkv");
        let mut cmd = base_command(ExportPriority::Balanced)?;
        Input::Local(&source).add(&mut cmd, 0)?;
        let status = cmd
            .arg("-i")
            .arg(subs)
            .args([
                "-map",
                "0:v:0",
                "-map",
                "0:a:0",
                "-map",
                "0:a:0",
                "-map",
                "1:s:0",
                "-metadata:s:a:0",
                "language=eng",
                "-metadata:s:a:1",
                "language=jpn",
                "-t",
                "5",
                "-c",
                "copy",
                "-c:v",
                "libx264",
                "-vf",
                "scale=640:360,drawbox=color=black:t=fill",
            ])
            .arg(&media)
            .status()?;
        ensure!(status.success(), "Create multi-track input");
        let range = Excerpt {
            start_ms: 1000,
            end_ms: 3500,
            progress: Arc::default(),
        };
        let control = Control::default();
        let mut spec = VideoExport {
            format: ExportFormat::Mkv,
            acceleration: RecordingAcceleration::Software,
            width: Some(640),
            audio: TrackSelection::Index(1),
            subtitles: TrackSelection::Index(0),
            ..Default::default()
        };
        let make = |s: &VideoExport| export(Input::Local(&media), dir.path(), s, &range, &control);
        let saved = make(&spec)?;
        let info = crate::player::media_info::probe_local(&saved)?;
        let audio: Vec<_> = info.tracks.iter().filter(|t| t.kind == "audio").collect();
        ensure!(
            audio.len() == 1
                && audio[0]
                    .language
                    .as_deref()
                    .is_some_and(|s| matches!(s, "ja" | "jpn")),
            "Unexpected audio {audio:?}"
        );
        ensure!(info.tracks.iter().any(|t| t.kind == "sub"), "No subtitle");
        spec.burn_subtitle = Some(0);
        spec.audio = TrackSelection::None;
        let burned = make(&spec)?;
        let info = crate::player::media_info::probe_local(&burned)?;
        ensure!(info.tracks.iter().all(|t| t.kind == "video"));
        let difference = |ms| -> Result<usize> {
            let a = preview(Input::Local(&saved), ms, &control.cancelled)?;
            let b = preview(Input::Local(&burned), ms, &control.cancelled)?;
            Ok(a.pixels()
                .zip(b.pixels())
                .filter(|(p, q)| p[1].abs_diff(q[1]) > 80)
                .count())
        };
        let before = difference(200)?;
        let during = difference(1000)?;
        ensure!(
            during > before + 100,
            "Subtitle pixels before {before}, during {during}"
        );
        Ok(())
    }

    #[test]
    #[ignore = "real FFmpeg child, requires OPENPLAYER_CLIP_SOURCE"]
    fn real_video_export_pause_resume_cancel() -> Result<()> {
        use std::time::{Duration, Instant};
        let input =
            std::fs::canonicalize(std::env::var_os("OPENPLAYER_CLIP_SOURCE").context("fixture")?)?;
        let dir = tempfile::tempdir()?;
        let clock = Instant::now();
        let mut cmd = worker(
            ExportPriority::Playback,
            #[cfg(target_os = "macos")]
            (Input::Local(&input), None, None),
        )?;
        cmd.arg("-re");
        Input::Local(&input).add(&mut cmd, 0)?;
        cmd.args(["-t", "2", "-map", "0:v", "-f", "null", "-"]);
        let control = Control::default();
        let range = Excerpt {
            start_ms: 0,
            end_ms: 2000,
            progress: Arc::default(),
        };
        thread::scope(|scope| -> Result<()> {
            let guard =
                scope.spawn(|| run(&mut cmd, &range, &control, ExportPriority::Playback, None));
            thread::sleep(Duration::from_millis(450));
            control.paused.store(true, Ordering::Release);
            thread::sleep(Duration::from_millis(200));
            let before = range.progress.load(Ordering::Acquire);
            thread::sleep(Duration::from_millis(800));
            let held = before == range.progress.load(Ordering::Acquire)
                && control.paused.swap(false, Ordering::AcqRel);
            control.paused.store(false, Ordering::Release);
            ensure!(held, "progress advanced while paused");
            ensure!(guard.join().unwrap()? && clock.elapsed().as_millis() >= 2450);
            Ok(())
        })?;
        let options = VideoExport {
            format: ExportFormat::Gif,
            width: Some(480),
            ..Default::default()
        };
        let range = Excerpt {
            start_ms: 0,
            end_ms: 60000,
            progress: Arc::default(),
        };
        thread::scope(|scope| {
            let guard = scope
                .spawn(|| export(Input::Local(&input), dir.path(), &options, &range, &control));
            thread::sleep(Duration::from_millis(300));
            control.paused.store(true, Ordering::Release);
            thread::sleep(Duration::from_millis(200));
            control.cancelled.store(true, Ordering::Release);
            assert!(guard.join().unwrap().is_err());
        });
        assert_eq!(dir.path().read_dir()?.count(), 0);
        Ok(())
    }

    #[test]
    fn safe_filter_syntax_and_encoder_selection() {
        let mut spec = VideoExport {
            format: ExportFormat::Gif,
            width: Some(324),
            fps: Some(12),
            ..Default::default()
        };
        assert_eq!(codecs(&spec), ["gif"]);
        assert!(filters(&spec, 60, false).starts_with("fps=12,scale=324:-2,split"));
        assert!(filters(&spec, 60, true).starts_with("setpts="));
        spec.enhanced = true;
        assert!(!filters(&spec, 60, true).contains("setpts"));
        spec.enhanced = false;
        spec.format = ExportFormat::Mp4;
        spec.codec = ExportCodec::Hevc;
        spec.acceleration = RecordingAcceleration::Software;
        assert_eq!(codecs(&spec), ["libx265"]);
        spec.acceleration = RecordingAcceleration::Hardware;
        assert!(codecs(&spec).iter().all(|s| !s.starts_with("lib")));
        assert!(
            Input::Relay("https://server/media")
                .add(&mut Command::new("unused"), 0)
                .is_err()
        );
    }

    #[test]
    #[ignore = "requires FFmpeg with lavfi, libx264 and ffprobe"]
    fn export_between_frames_starts_at_zero() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let source = directory.path().join("source.mp4");
        let ok = base_command(ExportPriority::Playback)?
            .args([
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=160x90:rate=24:duration=3",
                "-f",
                "lavfi",
                "-i",
                "sine=duration=3",
                "-c:v",
                "libx264",
                "-c:a",
                "aac",
            ])
            .arg(&source)
            .output()?;
        ensure!(ok.status.success());
        let file = export(
            Input::Local(&source),
            directory.path(),
            &VideoExport {
                acceleration: RecordingAcceleration::Software,
                ..Default::default()
            },
            &Excerpt {
                start_ms: 176,
                end_ms: 2176,
                progress: Arc::default(),
            },
            &Control::default(),
        )?;
        let probe = Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-show_entries",
                "stream=start_time,duration,codec_type,nb_frames",
                "-of",
                "json",
            ])
            .arg(&file)
            .output()?;
        ensure!(probe.status.success());
        let data: serde_json::Value = serde_json::from_slice(&probe.stdout)?;
        let tracks = data["streams"].as_array().context("missing streams")?;
        assert_eq!(tracks.len(), 2);
        for stream in tracks {
            assert_eq!(stream["start_time"], "0.000000");
            assert_eq!(stream["duration"], "2.000000");
            if stream["codec_type"] == "video" {
                assert_eq!(stream["nb_frames"], "48");
            }
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires FFmpeg, ffprobe and OPENPLAYER_CLIP_SOURCE with audio"]
    fn real_video_export_formats() -> Result<()> {
        let source =
            std::fs::canonicalize(std::env::var_os("OPENPLAYER_CLIP_SOURCE").context("fixture")?)?;
        let directory = tempfile::tempdir()?;
        let range = Excerpt {
            start_ms: 1220,
            end_ms: 2540,
            progress: Arc::default(),
        };
        let cancelled = Control::default();
        for (format, codec) in [
            (ExportFormat::Mp4, ExportCodec::H264),
            (ExportFormat::Mkv, ExportCodec::Hevc),
            (ExportFormat::Mp4, ExportCodec::Av1),
            (ExportFormat::Gif, ExportCodec::H264),
            (ExportFormat::Webp, ExportCodec::H264),
        ] {
            let spec = VideoExport {
                format,
                codec,
                acceleration: RecordingAcceleration::Software,
                width: Some(320),
                fps: Some(12),
                ..Default::default()
            };
            let path = export(
                Input::Local(&source),
                directory.path(),
                &spec,
                &range,
                &cancelled,
            )
            .with_context(|| format!("Failed {codec:?} {format:?}"))?;
            assert_eq!(range.progress.load(Ordering::Acquire), 100);
            eprintln!(
                "Export {format:?} {codec:?} {} bytes",
                path.metadata()?.len()
            );
            if format.animated() {
                let frame = comparison(
                    Input::Local(&source),
                    range.start_ms,
                    range.end_ms,
                    spec.clone(),
                    &cancelled,
                )?;
                ensure!(frame.dimensions() == (640, 360));
                let data = std::fs::read(&path)?;
                let count = match format {
                    ExportFormat::Gif => data.windows(3).filter(|w| *w == [0x21, 0xf9, 4]).count(),
                    _ => data.windows(4).filter(|w| *w == b"ANMF").count(),
                };
                ensure!(
                    (14..=17).contains(&count),
                    "Unexpected animation count {count}"
                );
            } else {
                let info = super::super::playable(&path).context("Missing video")?;
                ensure!(info.audio.is_some());
                ensure!(
                    info.duration_seconds
                        .is_some_and(|d| (d - 1.32).abs() < 0.2)
                );
                let video = info.video.context("Missing track")?;
                ensure!(video.width == Some(320));
                ensure!(
                    video.codec.as_deref()
                        == Some(match codec {
                            ExportCodec::H264 => "h264",
                            ExportCodec::Hevc => "hevc",
                            ExportCodec::Av1 => "av1",
                        })
                );
            }
        }
        cancelled.cancelled.store(true, Ordering::Release);
        assert!(
            export(
                Input::Local(&source),
                directory.path(),
                &VideoExport::default(),
                &range,
                &cancelled
            )
            .is_err()
        );
        assert_eq!(directory.path().read_dir()?.count(), 5);
        Ok(())
    }
}
