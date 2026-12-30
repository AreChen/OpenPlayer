//! A long video GOP can outlive the playback cache. In that case dump-cache
//! may begin mid-GOP or even contain only audio. Copy from the original grant
//! on the writer thread without increasing the steady-state playback budget.
use super::{
    MediaInfo, Recording, RecordingState, WorkingFile, cached_range, reserve_file, source_format,
};
use anyhow::{Context, Result, bail, ensure};
use openplayer_backend_mpv::Mpv;
use openplayer_plugin_sdk::RecordingFormat;
use std::{
    fs::File,
    os::fd::AsRawFd,
    path::Path,
    process::Stdio,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

pub(super) struct Clip {
    input: File,
    start: f64,
    end: Option<f64>,
    video: u32,
    audio: Option<u32>,
    subtitles: [Option<u32>; 2],
}

impl Recording {
    pub(super) fn recover_local(&self, cancelled: &AtomicBool) -> Option<(WorkingFile, MediaInfo)> {
        let clip = self.recovery.as_ref()?;
        if !matches!(self.state, RecordingState::Stopped { .. }) {
            return None;
        }
        let path = self.output.as_deref()?.parent()?;
        let file = clip
            .remux(path, source_format(self.format, self.encoding), cancelled)
            .ok()?;
        // Don't discard the bounded dump until the new output also passes the
        // isolated media probe. A successful mux alone doesn't guarantee A/V.
        let media = self.recorded_media(&file)?;
        Some((file, media))
    }
}

impl Clip {
    pub(super) fn prepare(mpv: &Mpv, source: &str, start: f64) -> Option<Self> {
        if !mpv.isolated() || cached_range(mpv, start, start, 0.).unwrap_or(false) {
            return None;
        }
        let track = |kind: &str| {
            let path = format!("current-tracks/{kind}");
            if mpv.get_property::<bool>(&format!("{path}/external")).ok()? {
                return None;
            }
            let index = mpv.get_property::<i64>(&format!("{path}/ff-index")).ok()?;
            u32::try_from(index).ok()
        };
        let video = track("video")?;
        if mpv
            .get_property::<bool>("current-tracks/video/image")
            .unwrap_or(false)
        {
            return None;
        }
        let audio = if mpv.get_property::<i64>("aid").unwrap_or(0) > 0 {
            Some(track("audio")?)
        } else {
            None
        };
        Some(Self {
            input: mpv.recording_input(source)?,
            start,
            end: None,
            video,
            audio,
            subtitles: ["sub", "sub2"].map(track),
        })
    }

    pub(super) fn set_end(&mut self, end: f64) {
        self.end = Some(end);
    }

    pub(super) fn complete(&self, media: &MediaInfo) -> bool {
        media.video.is_some() && (self.audio.is_none() || media.audio.is_some())
    }

    fn remux(
        &self,
        directory: &Path,
        format: RecordingFormat,
        cancelled: &AtomicBool,
    ) -> Result<WorkingFile> {
        let duration = self.end.context("Recording interrupted")? - self.start;
        ensure!(duration.is_finite() && duration > 0. && self.start >= 0.);
        ensure!(!cancelled.load(Ordering::Acquire), "Recording cancelled");
        let mut cmd = openplayer_isolation::recording_remux()?;
        let output = reserve_file(directory, "OpenPlayer-recording-", format.extension())?;
        let target = output.remux_target()?;
        let muxer = match format {
            RecordingFormat::Mkv => "matroska",
            RecordingFormat::Mp4 => "mp4",
            RecordingFormat::Ts => "mpegts",
        };
        // dup shares the open file description with other pending exports.
        // Reopen this pinned descriptor with its own offset on the writer
        // thread. No original path lookup, even if the source was replaced.
        let input = File::open(format!("/proc/self/fd/{}", self.input.as_raw_fd()))?;
        cmd.stdin(input).stdout(target).stderr(Stdio::null()).args([
            "-nostdin",
            "-v",
            "error",
            "-ss",
            &format!("{:.6}", self.start),
            "-protocol_whitelist",
            "fd",
            "-i",
            "fd:",
            "-t",
            &format!("{duration:.6}"),
            "-map",
            &format!("0:{}", self.video),
        ]);
        for index in self
            .audio
            .into_iter()
            .chain(self.subtitles.into_iter().flatten())
        {
            cmd.args(["-map", &format!("0:{index}")]);
        }
        // Mirror mpv's recorder: only Matroska carries the embedded fonts.
        // Keep stream metadata (language, filename, MIME type), not file tags.
        if format == RecordingFormat::Mkv {
            cmd.args(["-map", "0:t?"]);
        }
        // Attachments are header-only, and a short clip may contain no cue.
        let abort_on =
            if format == RecordingFormat::Mkv || self.subtitles.iter().any(Option::is_some) {
                "empty_output"
            } else {
                "empty_output_stream"
            };
        // Both descriptors are regular files. Input seeking keeps the preceding
        // keyframe and the stream-copy path never decodes the video.
        let mut child = cmd
            .args([
                "-map_metadata:g",
                "-1",
                "-map_chapters",
                "-1",
                "-abort_on",
                abort_on,
                "-c",
                "copy",
                "-avoid_negative_ts",
                "make_zero",
                "-f",
                muxer,
                "fd:",
            ])
            .spawn()?;
        let mut last = (0, Instant::now());
        loop {
            let poll = child.try_wait();
            if let Ok(Some(status)) = poll {
                ensure!(status.success(), "No keyframe recovery available");
                break;
            }
            let bytes = output.metadata().map(|m| m.len()).unwrap_or_default();
            if bytes > last.0 {
                last = (bytes, Instant::now());
            }
            if poll.is_err()
                || cancelled.load(Ordering::Acquire)
                || last.1.elapsed() > Duration::from_secs(30)
            {
                let _ = child.kill();
                let _ = child.wait();
                bail!("Recording recovery interrupted");
            }
            thread::sleep(Duration::from_millis(30));
        }
        Ok(output)
    }
}
