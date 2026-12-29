//! Independent, bounded export pipeline. The host owns remote credentials
//! and FFmpeg. The GPU process sees only approved provider IDs, RGBA and PTS.
//! A separate process lets single-session runtimes coexist with playback.
use super::super::rgba::Matroska;
use super::*;
use crate::player::isolation::effects;
use openplayer_isolation::{Role, Worker};
use openplayer_plugin_sdk::{
    FrameGenerationFactor, Permission,
    native::{self, Settings},
};
use openplayer_video_effects::{
    ApprovedModule, ComputeGpuPreferences, EnhancementConfig, NeuralRenderingParameters,
    OfflineProcessor, VideoEffect,
};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{self, Write},
    os::windows::io::{AsHandle, FromRawHandle, OwnedHandle},
    time::{Duration, Instant},
};

#[derive(Clone, Serialize, Deserialize)]
pub(in crate::player) struct ProviderId {
    pub id: String,
    pub approval: String,
}
#[derive(Clone, Serialize, Deserialize)]
pub(in crate::player) struct Plan {
    pub filter: Option<ProviderId>,
    pub generator: Option<(ProviderId, FrameGenerationFactor)>,
    pub params: NeuralRenderingParameters,
    pub gpus: ComputeGpuPreferences,
    pub settings: Vec<u32>,
    pub device: Option<u8>,
}

impl Plan {
    pub fn providers(&self) -> impl Iterator<Item = &ProviderId> {
        self.filter
            .iter()
            .chain(self.generator.iter().map(|(p, _)| p))
    }

    fn authorize(&self, input: usize, output: usize) -> Result<(Task, Option<tempfile::TempDir>)> {
        let (root, permissions) = crate::player::controller::offline_permissions()?;
        let registry = crate::plugins::PluginRegistry::load(&root.join("plugins"));
        let load = |p: &ProviderId, effect: VideoEffect| -> Result<ApprovedModule> {
            ensure!(
                permissions.get(&p.approval) == Some(&true),
                "Video provider disabled"
            );
            let manifest = registry.plugin(&p.id).context("Video provider missing")?;
            let (stage, permission) = match effect {
                VideoEffect::NeuralRendering => (native::FILTER, Permission::NeuralRendering),
                VideoEffect::FrameGeneration => (native::INTERPOLATOR, Permission::FrameGeneration),
            };
            ensure!(
                manifest.permissions.contains(&permission),
                "Invalid video provider"
            );
            let bytes = registry
                .native_module(&p.id, &p.approval)
                .context("Video provider changed")?;
            let folder = match p.id.as_str() {
                "dev.openplayer.dlssnr" | "dev.openplayer.xefg" => effect.runtime_folder(),
                id => id,
            };
            let directory = root.join("video-runtimes").join(folder);
            ApprovedModule::stage(&directory, &bytes, stage)
        };
        ensure!(
            self.settings.len() <= native::MAX_SETTINGS,
            "Too many provider settings"
        );
        let mut settings = Settings {
            count: self.settings.len() as u32,
            ..Default::default()
        };
        settings.values[..self.settings.len()].copy_from_slice(&self.settings);
        let nr = self
            .filter
            .as_ref()
            .map(|p| load(p, VideoEffect::NeuralRendering))
            .transpose()?;
        let mut fg = match &self.generator {
            Some((p, n)) => Some((load(p, VideoEffect::FrameGeneration)?, *n)),
            None => None,
        };
        let runtime = effects::runtime::prepare(fg.as_mut().map(|(m, _)| m))?;
        if let Some(m) = &nr {
            effects::grant(m)?;
        }
        if let Some((m, _)) = &fg {
            effects::grant(m)?;
        }
        Ok((
            Task {
                input,
                output,
                nr,
                fg,
                settings,
                gpus: self.gpus,
                params: self.params,
                device: self.device,
            },
            runtime,
        ))
    }
}

#[derive(Serialize, Deserialize)]
pub(in crate::player) struct Task {
    input: usize,
    output: usize,
    nr: Option<ApprovedModule>,
    fg: Option<(ApprovedModule, FrameGenerationFactor)>,
    settings: Settings,
    gpus: ComputeGpuPreferences,
    params: NeuralRenderingParameters,
    device: Option<u8>,
}

fn read_number(stream: &mut impl Read) -> Result<u32> {
    let mut bytes = [0; 4];
    stream.read_exact(&mut bytes)?;
    Ok(u32::from_le_bytes(bytes))
}

fn frame_bytes([w, h]: [u32; 2]) -> Result<usize> {
    let pixels = u64::from(w) * u64::from(h);
    ensure!(
        w <= 16384 && h <= 16384 && (1..=32 * 1024 * 1024).contains(&pixels),
        "Unsupported frame size"
    );
    Ok(pixels as usize * 4)
}

impl Task {
    pub(in crate::player) fn run(self) -> Result<String> {
        // SAFETY: only the broker supplies these two handles and pre-approved
        // digests. The restricted process re-hashes each DLL before loading.
        let (mut pipe, out) = unsafe {
            (
                File::from_raw_handle(self.input as _),
                File::from_raw_handle(self.output as _),
            )
        };
        let load = |m: &ApprovedModule| unsafe { m.load().map(Arc::new) };
        let config = EnhancementConfig {
            neural_rendering: self.nr.as_ref().map(load).transpose()?,
            frame_generation: if let Some((m, n)) = &self.fg {
                Some((load(m)?, *n))
            } else {
                None
            },
            interpolation_settings: self.settings,
            gpus: self.gpus,
            ..Default::default()
        };
        let size = [read_number(&mut pipe)?, read_number(&mut pipe)?];
        let mut frame = vec![0; frame_bytes(size)?];
        let mut gpu = OfflineProcessor::new(&config, self.params, size, self.device)?;
        let mut stream = Matroska::new(out, size)?;
        let mut previous = None;
        let mut last = None;
        let mut generated = 0u64;
        let mut frames = 0u64;
        loop {
            let mut pts = [0; 8];
            pipe.read_exact(&mut pts)?;
            let us = u64::from_le_bytes(pts);
            if us == u64::MAX {
                break;
            }
            pipe.read_exact(&mut frame)?;
            let before = previous.unwrap_or(us);
            ensure!(
                us >= before && us <= u64::MAX / 16,
                "Invalid input timestamps"
            );
            let delta = us - before;
            let reset = previous.is_none() || delta > 500_000;
            let ms = if reset { 40. } else { delta as f32 / 1000. };
            gpu.process(&frame, ms, reset, |i, count, rgba| {
                let time = (before + delta * u64::from(i + 1) / u64::from(count) + 500) / 1000;
                ensure!(
                    last.is_none_or(|t| t < time),
                    "Output exceeds millisecond precision"
                );
                stream.frame(time, rgba)?;
                last = Some(time);
                generated += u64::from(i + 1 < count);
                frames += 1;
                Ok(())
            })?;
            previous = Some(us);
        }
        ensure!(frames > 0, "Empty video");
        ensure!(
            self.fg.is_none() || frames == 1 || generated > 0,
            "Provider emitted no interpolated frames"
        );
        Ok(format!("OFFLINE frames={frames} generated={generated}"))
    }
}

pub(super) struct Pipeline {
    gpu: Worker,
    decoder: filter::Child,
    pub(super) transfer: Option<std::fs::File>,
    feed: thread::JoinHandle<Result<()>>,
    _runtime: Option<tempfile::TempDir>,
}

impl Pipeline {
    pub(super) fn start(
        source: Input<'_>,
        range: &Excerpt,
        control: &Control,
        spec: &VideoExport,
        cmd: &mut Command,
    ) -> Result<Self> {
        let plan = control
            .effects
            .as_ref()
            .context("Select an active video enhancement")?;
        let mut decoder = base_command(spec.priority)?;
        let length = seconds(range.end_ms - range.start_ms);
        decoder.args([
            "-nostats",
            "-xerror",
            "-loglevel",
            "info",
            "-threads",
            "2",
            "-filter_threads",
            "2",
            "-t",
            &length,
        ]);
        source.add(&mut decoder, range.start_ms)?;
        // Terminal filter reports the exact timestamps of frames sent to
        // the rawvideo muxer. Do not resample VFR sources to a guessed rate.
        decoder.args([
            "-map",
            "0:V:0",
            "-an",
            "-sn",
            "-vf",
            &format!("trim=duration={length},format=rgba,settb=1/1000000,showinfo=checksum=0"),
            "-fps_mode",
            "passthrough",
            "-threads:v",
            "1",
            "-flush_packets",
            "1",
            "-f",
            "rawvideo",
            "pipe:1",
        ]);
        let mut decoder = filter::spawn(
            decoder.stderr(Stdio::piped()),
            filter::Mode::Decode,
            None,
            priority_flag(spec.priority),
        )?;
        let gpu = Worker::start(Role::Effects, cfg!(test))?;
        let (input, sink) = io::pipe()?;
        let (read, output) = io::pipe()?;
        let (task, runtime) = plan.authorize(
            gpu.process.duplicate(input.as_handle())?,
            gpu.process.duplicate(output.as_handle())?,
        )?;
        drop((input, output));
        effects::start_offline(&gpu, task)?;
        let video = decoder.stdout.take().unwrap();
        let info = decoder.stderr.take().unwrap();
        let feed = thread::spawn(move || forward(video, info, sink));
        let transfer = Some(OwnedHandle::from(read).into());
        cmd.args([
            "-protocol_whitelist",
            "pipe",
            "-f",
            "matroska",
            "-i",
            "pipe:0",
        ]);
        Ok(Self {
            transfer,
            gpu,
            decoder,
            feed,
            _runtime: runtime,
        })
    }
    pub(super) fn finish(mut self, encoded: bool, control: &Control) -> Result<()> {
        let start = Instant::now();
        while self.gpu.process.exit_status(false)?.is_none()
            && !control.cancelled.load(Ordering::Acquire)
            && start.elapsed() < Duration::from_secs(if encoded { 12 } else { 1 })
        {
            thread::sleep(SAMPLE_INTERVAL);
        }
        let status = self.gpu.process.exit_status(false)?;
        let message = if status.is_some() {
            match self.gpu.with_pipe(Duration::from_secs(2), |io| {
                io.recv::<Result<String, String>>()
            }) {
                Ok(Ok(message)) => message,
                Ok(Err(message)) => format!("Offline processing failed: {message}"),
                Err(_) => String::new(),
            }
        } else {
            String::new()
        };
        drop(self.gpu);
        if control.cancelled.load(Ordering::Acquire) {
            bail!("Export cancelled")
        }
        let decoded = self.decoder.try_wait()?;
        drop(self.decoder);
        // Close both children before joining so a failed encoder cannot
        // leave the feeder waiting for a raw frame or a writable pipe.
        let feed = self
            .feed
            .join()
            .map_err(|_| anyhow::anyhow!("Decoder interrupted"))?;
        if let Err(error) = &feed
            && error.downcast_ref::<io::Error>().is_none()
        {
            return feed;
        }
        if message.starts_with("Offline processing failed:")
            && !message.contains("os error 232")
            && !message.contains("os error 109")
        {
            bail!("{message}");
        }
        if !encoded {
            return Ok(());
        }
        feed?;
        ensure!(
            decoded.is_some_and(|s| s.success()),
            "Offline decoding failed"
        );
        ensure!(
            status.is_some_and(|s| s.success()) && message.starts_with("OFFLINE frames="),
            "GPU processing did not finish"
        );
        #[cfg(test)]
        eprintln!("{message}");
        Ok(())
    }
}

fn header(line: &str) -> Option<(u64, [u32; 2])> {
    let text = line
        .strip_prefix("[Parsed_showinfo_")?
        .split_once("] n:")?
        .1;
    let (_, fields) = text.split_once(" pts:")?;
    let pts = fields.split_ascii_whitespace().next()?.parse().ok()?;
    let extent = fields
        .split_once(" s:")?
        .1
        .split_ascii_whitespace()
        .next()?;
    let (w, h) = extent.split_once('x')?;
    Some((pts, [w.parse().ok()?, h.parse().ok()?]))
}

fn forward(mut video: impl Read, info: impl Read, mut sink: impl Write) -> Result<()> {
    let mut size = None;
    let mut previous = None;
    let mut frame = Vec::new();
    for line in super::super::reports(info) {
        let line = line?;
        let text = String::from_utf8_lossy(&line);
        if text.starts_with("[Parsed_showinfo_") {
            ensure!(
                !text.contains("color_trc:smpte2084") && !text.contains("color_trc:arib-std-b67"),
                "Offline effects require SDR input"
            );
        }
        if !text.starts_with("[Parsed_showinfo_") || !text.contains("] n:") {
            continue;
        }
        // FFmpeg blocks once stdout fills. Never wait for another header
        // after seeing a frame whose raw byte count or PTS we cannot parse.
        let (us, extent) = header(&text).context("Invalid decoded frame metadata")?;
        ensure!(
            previous.is_none_or(|t| t < us),
            "Non-monotonic decoded video"
        );
        if let Some(size) = size {
            ensure!(size == extent, "Video dimensions changed");
        } else {
            frame.resize(frame_bytes(extent)?, 0);
            for n in extent {
                sink.write_all(&n.to_le_bytes())?;
            }
            size = Some(extent);
        }
        video.read_exact(&mut frame)?;
        sink.write_all(&us.to_le_bytes())?;
        sink.write_all(&frame)?;
        previous = Some(us);
    }
    ensure!(previous.is_some(), "Decoder produced no frames");
    sink.write_all(&u64::MAX.to_le_bytes())?;
    Ok(())
}

#[test]
fn export_offline_timestamps_and_bounds() -> Result<()> {
    assert_eq!(
        header("[Parsed_showinfo_2 @ 04] n:  0 pts:   41000 pts_time:0.041 fmt:rgba s:720x480 i:P"),
        Some((41000, [720, 480]))
    );
    assert!(frame_bytes([u32::MAX, u32::MAX]).is_err());
    let mut output = vec![];
    forward(
        &[1u8; 8][..],
        &b"[Parsed_showinfo_2 @ x] n: 0 pts: 0 s:2x1\n"[..],
        &mut output,
    )?;
    assert_eq!(&output[16..24], &[1; 8]);
    assert!(output.ends_with(&u64::MAX.to_le_bytes()));
    for (line, reason) in [
        (
            "[Parsed_showinfo_2 @ x] n: 1 pts: NOPTS s:2x1",
            "Invalid decoded frame metadata",
        ),
        (
            "[Parsed_showinfo_2 @ x] n: 1 pts: 0 s:2x1",
            "Non-monotonic decoded video",
        ),
        (
            "[Parsed_showinfo_2 @ x] n: 1 pts: 1 s:2x2",
            "Video dimensions changed",
        ),
        (
            "[Parsed_showinfo_2 @ x] color_trc:smpte2084",
            "Offline effects require SDR input",
        ),
    ] {
        output.clear();
        let info = format!("[Parsed_showinfo_2 @ x] n: 0 pts: 0 s:2x1\n{line}\n");
        let error = forward(&[1u8; 8][..], info.as_bytes(), &mut output).unwrap_err();
        assert_eq!(error.to_string(), reason);
        assert_eq!(output.len(), 24);
    }
    Ok(())
}
