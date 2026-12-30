//! Encode the rendered stream on a dedicated thread. The player keeps no
//! uncompressed history. Only the selected audio track is read at mux time.
use super::filter::{self, Child, Mode};
use super::{Encoder, FFMPEG, HARDWARE, rgba::Matroska};
use crate::player::capture::{
    Captions, OutputStream, Recording, SavedRecording, WorkingFile, buffers::Sample,
    captions::RecordingCaptions, playable, reserve_file,
};
use anyhow::{Context, Result, bail, ensure};
use openplayer_backend_mpv::Mpv;
use openplayer_plugin_sdk::{
    RecordingAcceleration, RecordingCodec, RecordingEncoding, RecordingFormat,
};
use std::{
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

pub(in crate::player) struct EnhancedRecording {
    stop: Arc<AtomicBool>,
    task: Option<JoinHandle<Result<Video>>>,
    format: RecordingFormat,
    audio: Audio,
}

enum Audio {
    None,
    Local(PathBuf, String),
    // Keep authenticated and signed network addresses inside the player.
    Stream(Box<Recording>, f64),
}

struct Video {
    path: WorkingFile,
    start: f64,
    duration: f64,
    encoder: &'static str,
}

impl EnhancedRecording {
    pub(in crate::player) fn start(
        mpv: &Mpv,
        stream: OutputStream,
        captions: Option<Captions>,
        directory: &Path,
        format: RecordingFormat,
        encoding: RecordingEncoding,
    ) -> Result<Self> {
        let binary = FFMPEG
            .as_deref()
            .context("Enhanced recording requires FFmpeg")?;
        let source = mpv.get_property::<String>("path")?;
        let audio = if mpv.get_property::<i64>("aid").unwrap_or(0) <= 0 {
            Audio::None
        } else if Path::new(&source).is_absolute() && Path::new(&source).is_file() {
            ensure!(
                !mpv.get_property::<bool>("current-tracks/audio/external")
                    .unwrap_or(false),
                "External audio cannot be muxed"
            );
            let index = mpv.get_property::<i64>("current-tracks/audio/ff-index")?;
            ensure!(index >= 0, "Missing audio track");
            Audio::Local(source.into(), format!("1:{index}"))
        } else {
            let start = mpv.get_property::<f64>("time-pos")?;
            let recording = Recording::start_with_encoding(
                mpv,
                &source,
                directory,
                RecordingFormat::Mkv,
                RecordingEncoding::default(),
            )?;
            Audio::Stream(Box::new(recording), start)
        };
        let stop = Arc::new(AtomicBool::new(false));
        let done = stop.clone();
        let path = reserve_file(directory, "OpenPlayer-video-", "mkv")?;
        let task = thread::Builder::new()
            .name("enhanced-recorder".into())
            .spawn(move || record(binary, stream, captions, path, encoding, &done))?;
        Ok(Self {
            stop,
            task: Some(task),
            format,
            audio,
        })
    }

    pub(in crate::player) fn ended(&self) -> bool {
        self.task.as_ref().is_none_or(|t| t.is_finished())
    }

    pub(in crate::player) fn stop(&mut self, mpv: &Mpv) -> Result<()> {
        self.stop.store(true, Ordering::Release);
        if let Audio::Stream(ref mut rec, _) = self.audio {
            rec.stop(mpv)?;
        }
        Ok(())
    }

    pub(in crate::player) fn finish(mut self, cancel: &AtomicBool) -> Result<SavedRecording> {
        let video = self
            .task
            .take()
            .context("Missing recording task")?
            .join()
            .map_err(|_| anyhow::anyhow!("Video writer exited"))??;
        let directory = video.path.parent().context("Missing recording directory")?;
        let output = reserve_file(directory, "OpenPlayer-recording-", self.format.extension())?;
        let mut mux = command(FFMPEG.as_deref().context("Missing FFmpeg")?);
        mux.args(["-protocol_whitelist", "file", "-i"])
            .arg(&video.path);
        let spool;
        let audio = match &mut self.audio {
            Audio::None => None,
            Audio::Local(path, index) => Some((path.as_path(), index.as_str(), video.start)),
            Audio::Stream(rec, start) => {
                spool = rec.take_source()?.0;
                Some((spool.as_ref(), "1:a:0", (video.start - *start).max(0.)))
            }
        };
        if let Some((path, index, offset)) = audio {
            mux.args([
                "-protocol_whitelist",
                "file",
                "-ss",
                &format!("{offset:.6}"),
                "-i",
            ])
            .arg(path)
            .args([
                "-map", "0:v:0", "-map", index, "-c:a", "aac", "-b:a", "192k",
            ]);
        } else {
            mux.args(["-map", "0:v:0", "-an"]);
        }
        mux.args(["-c:v", "copy", "-t", &format!("{:.6}", video.duration)])
            .arg(&output);
        video.path.allow_export()?;
        output.allow_export()?;
        let mut child = Process(filter::spawn(&mut mux, Mode::Mux, None, 0)?);
        child.finish(
            cancel,
            Duration::from_secs(60).max(Duration::from_secs_f64(video.duration / 2.)),
        )?;
        let media = playable(&output).context("Cannot read enhanced recording")?;
        ensure!(
            media.video.is_some() && (audio.is_none() || media.audio.is_some()),
            "Incomplete enhanced recording"
        );
        Ok(SavedRecording {
            path: output.keep()?,
            encoder: Some(video.encoder),
            warning: None,
        })
    }
}
impl Drop for EnhancedRecording {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

fn command(binary: &Path) -> Command {
    let mut cmd = Command::new(binary);
    cmd.creation_flags(0x0800_0000)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(if cfg!(test) {
            Stdio::inherit()
        } else {
            Stdio::null()
        })
        .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y"]);
    cmd
}

struct Process(Child);
impl Process {
    fn finish(&mut self, cancel: &AtomicBool, timeout: Duration) -> Result<()> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(status) = self.0.try_wait()? {
                ensure!(
                    status.success(),
                    "FFmpeg failed to encode the enhanced video"
                );
                return Ok(());
            }
            ensure!(
                !cancel.load(Ordering::Acquire) && Instant::now() < deadline,
                "Video encoding interrupted"
            );
            thread::sleep(Duration::from_millis(25));
        }
    }
}
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn select(binary: &Path, encoding: RecordingEncoding, stop: &AtomicBool) -> Result<Encoder> {
    let hevc = encoding.codec == RecordingCodec::Hevc;
    for &encoder in HARDWARE.iter().chain([Encoder::Software].iter()) {
        match (encoding.acceleration, encoder) {
            (RecordingAcceleration::Hardware, Encoder::Software) => continue,
            (RecordingAcceleration::Software, Encoder::Software) => {}
            (RecordingAcceleration::Software, _) => continue,
            _ => {}
        }
        ensure!(
            !stop.load(Ordering::Acquire),
            "Recording stopped before encoder initialization"
        );
        let mut probe = Process(filter::spawn(
            command(binary).args([
                "-f",
                "lavfi",
                "-i",
                "color=size=640x360:rate=30",
                "-frames:v",
                "1",
                "-c:v",
                encoder.name(hevc),
                "-f",
                "null",
                "-",
            ]),
            Mode::Probe,
            None,
            0,
        )?);
        if probe.finish(stop, Duration::from_secs(5)).is_ok() {
            return Ok(encoder);
        }
    }
    bail!("No usable encoder for enhanced video")
}

fn record(
    binary: &Path,
    stream: OutputStream,
    captions: Option<Captions>,
    path: WorkingFile,
    encoding: RecordingEncoding,
    stop: &AtomicBool,
) -> Result<Video> {
    // NVENC/QSV startup may take several frame intervals. Keep only a bounded
    // burst in memory while probing. Backpressure must never block playback.
    let (send, recv) = mpsc::sync_channel::<Sample>(48);
    let child = Mutex::new(None);
    thread::scope(|scope| {
        let pipe = &child;
        let writer = scope.spawn(move || encode(binary, path, encoding, recv, pipe));
        let mut failure = None;
        while !stop.load(Ordering::Acquire) && !writer.is_finished() {
            let next = stream.poll(captions.as_ref());
            // Stop can arrive during the blocking read. Subsequent redraws
            // have no recording clock and a closing tap can return EOF.
            if stop.load(Ordering::Acquire) {
                #[cfg(test)]
                if let Ok(Some(sample)) = &next {
                    eprintln!(
                        "CADENCE recording stopped during read, pts={:?}",
                        sample.frame.media_seconds
                    );
                }
                break;
            }
            let sample = match next {
                Ok(Some(sample)) => sample,
                Ok(None) => continue,
                Err(e) => {
                    failure = Some(e);
                    break;
                }
            };
            // A rejected sample immediately returns its frame to the pool.
            let _ = send.try_send(sample);
        }
        drop(stream);
        drop(send);
        // Kill a stalled encoder even if its input pipe is blocked in write().
        let deadline = Instant::now() + Duration::from_secs(30);
        while !writer.is_finished() {
            if Instant::now() >= deadline {
                if let Ok(mut guard) = child.lock()
                    && let Some(process) = guard.as_mut()
                {
                    let _ = process.0.kill();
                }
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        let result = writer
            .join()
            .map_err(|_| anyhow::anyhow!("Encoder worker exited"))?;
        if let Some(error) = failure {
            return Err(error);
        }
        result
    })
}

#[derive(Default)]
struct RecordingClock {
    first: Option<f64>,
    last_ms: Option<u64>,
}

impl RecordingClock {
    // A redraw or a transiently unavailable mpv clock does not invalidate
    // earlier frames. Keep the real media timeline for the audio mux.
    fn advance(&mut self, pts: Option<f64>) -> Option<u64> {
        let pts = pts.filter(|t| t.is_finite())?;
        let start = *self.first.get_or_insert(pts);
        let ms = ((pts - start) * 1000.).round() as u64;
        if self.last_ms.is_some_and(|last| ms <= last) || ms == u64::MAX {
            return None;
        }
        self.last_ms = Some(ms);
        Some(ms)
    }
}

#[test]
fn enhanced_recording_ignores_untimed_redraws_without_shifting_audio() {
    let mut clock = RecordingClock::default();
    assert_eq!(clock.advance(None), None);
    assert_eq!(clock.advance(Some(f64::NAN)), None);
    assert_eq!(clock.advance(Some(6.25)), Some(0));
    assert_eq!(clock.advance(Some(6.2501)), None);
    assert_eq!(clock.advance(Some(6.20)), None);
    assert_eq!(clock.advance(None), None);
    assert_eq!(clock.advance(Some(6.35)), Some(100));
    assert_eq!(clock.advance(None), None);
    assert_eq!(clock.first, Some(6.25));
    assert_eq!(clock.last_ms, Some(100));
}

fn encode(
    binary: &Path,
    path: WorkingFile,
    encoding: RecordingEncoding,
    recv: mpsc::Receiver<Sample>,
    process: &Mutex<Option<Process>>,
) -> Result<Video> {
    // Close the child before WorkingFile tries to remove a failed recording on Windows.
    struct Cleanup<'a>(&'a Mutex<Option<Process>>);
    impl Drop for Cleanup<'_> {
        fn drop(&mut self) {
            let child = self.0.lock().unwrap_or_else(|e| e.into_inner()).take();
            drop(child);
        }
    }
    let _cleanup = Cleanup(process);
    let encoder = select(binary, encoding, &AtomicBool::new(false))?;
    let name = encoder.name(encoding.codec == RecordingCodec::Hevc);
    let mut cmd = command(binary);
    cmd.stdin(Stdio::piped()).args([
        "-protocol_whitelist",
        "pipe",
        "-f",
        "matroska",
        "-probesize",
        "32",
        "-analyzeduration",
        "0",
        "-i",
        "pipe:0",
        "-map",
        "0:v:0",
        "-an",
        "-vf",
        "pad=ceil(iw/2)*2:ceil(ih/2)*2,format=yuv420p",
        "-fps_mode",
        "passthrough",
        "-enc_time_base",
        "1:1000",
        "-bf",
        "0",
        "-c:v",
        name,
    ]);
    for (key, value) in encoder.quality(12_000_000) {
        cmd.arg(if key == "b" {
            "-b:v".to_owned()
        } else {
            format!("-{key}")
        })
        .arg(value);
    }
    path.allow_export()?;
    let mut child = Process(filter::spawn(cmd.arg(&path), Mode::Realtime, None, 0)?);
    let mut input = child.0.stdin.take();
    *process.lock().unwrap() = Some(child);
    let mut writer = None;
    let mut clock = RecordingClock::default();
    let mut count = 0u64;
    let mut generated = 0u64;
    let mut size = [0, 0];
    let mut captions = RecordingCaptions::default();
    for mut sample in recv {
        let frame = &mut sample.frame;
        let Some(ms) = clock.advance(frame.media_seconds) else {
            continue;
        };
        if let Some(pipe) = input.take() {
            size = frame.size;
            writer = Some(Matroska::new(pipe, size)?);
        }
        let [w, h] = frame.size;
        if let Some(layer) = &sample.overlay {
            // The direct FFmpeg path above always discards alpha in yuv420p.
            // Keep the opaque surface for resizing and all screenshot formats.
            captions.apply(&mut frame.rgba, (w, h), layer, frame.size != size);
        } else {
            captions = RecordingCaptions::default();
        }
        let sink = writer.as_mut().context("Missing encoder")?;
        if frame.size == size {
            sink.frame(ms, &frame.rgba)?;
        } else {
            let image = image::ImageBuffer::<image::Rgba<u8>, _>::from_raw(w, h, &frame.rgba[..])
                .context("Invalid output")?;
            let resized = image::imageops::resize(
                &image,
                size[0],
                size[1],
                image::imageops::FilterType::Triangle,
            );
            sink.frame(ms, resized.as_raw())?;
        }
        count += 1;
        generated += u64::from(frame.interpolated);
    }
    drop(writer);
    let mut child = process
        .lock()
        .unwrap()
        .take()
        .context("Missing encoder process")?;
    ensure!(count >= 2, "No enhanced video frames recorded");
    child.finish(&AtomicBool::new(false), Duration::from_secs(30))?;
    // The raw stream has millisecond ticks and no nominal frame duration.
    // Bound muxed audio by the final real presentation time plus one tick.
    let duration = (clock.last_ms.unwrap_or(0) + 1) as f64 / 1000.;
    #[cfg(test)]
    eprintln!("CADENCE encoded {name} frames={count} generated={generated} seconds={duration:.3}");
    let _ = generated;
    Ok(Video {
        path,
        start: clock.first.unwrap_or_default(),
        duration,
        encoder: name,
    })
}
