//! The player owns the display surface and a reusable D3D11 input target.
//! A separate, capability-free process owns the complete D3D12 stack. NR and
//! the interpolator stay together; no native pointer crosses this interface.
mod output;
pub(in crate::player) mod runtime;
use crate::player::capture::export::offline;
mod server;

use super::playback::Renderer;
use anyhow::{Context, Result, anyhow, ensure};
use openplayer_isolation::{Pipe, Role, Worker, allow_gpu_image};
use openplayer_plugin_sdk::{FrameGenerationFactor, native::Settings};
use openplayer_renderer::shared::SharedTexture;
use openplayer_video_effects::{
    ApprovedModule, Capabilities, ComputeGpuPreferences, EnhancementConfig,
    EnhancementQueueStalled, FrameGenerationResolution, GpuTimes, NeuralRenderingFailed,
    NeuralRenderingParameters, NeuralRuntimeBusy, OutputStream, PresentStatus,
    VerifiedInterpolator, VideoEffect,
};
use serde::{Deserialize, Serialize};
use std::{
    os::windows::io::{AsHandle, AsRawHandle, FromRawHandle, OwnedHandle},
    path::Path,
    sync::{Arc, Mutex, Weak, mpsc},
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::HANDLE,
        Graphics::{
            Direct3D11::{D3D11_TEXTURE2D_DESC, ID3D11Device},
            DirectComposition::{
                DCompositionCreateDevice, DCompositionCreateSurfaceHandle, IDCompositionDevice,
                IDCompositionVisual,
            },
            Dxgi::{Common::DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FRAME_STATISTICS, IDXGIDevice},
        },
    },
    core::Interface,
};

pub(super) use server::serve;

#[derive(Serialize, Deserialize)]
struct Config {
    visual: usize,
    adapter: [u32; 2],
    viewport: [u32; 2],
    nr: Option<ApprovedModule>,
    fg: Option<(ApprovedModule, FrameGenerationFactor)>,
    gpus: ComputeGpuPreferences,
    resolution: FrameGenerationResolution,
    settings: Settings,
}

#[derive(Serialize, Deserialize)]
enum Start {
    Describe(ApprovedModule),
    Offline(Box<offline::Task>),
    Open(Box<Config>),
}

#[derive(Serialize, Deserialize)]
enum Command {
    Prepare,
    ScaleSequence([u32; 2]),
    Resize([u32; 2], FrameGenerationResolution),
    Multiplier(FrameGenerationFactor),
    Discontinuity,
    Configure([Settings; 2]),
    Controls(NeuralRenderingParameters),
    Capture {
        once: bool,
        max_fps: Option<u32>,
        pipe: usize,
        stop: usize,
    },
    Present {
        attachment: Option<usize>,
        drawn: bool,
        ms: f32,
        reset: bool,
        generate: bool,
        process: bool,
        pts: Option<f64>,
        profile: bool,
        statistics: bool,
    },
}

#[derive(Serialize, Deserialize)]
struct Report {
    status: PresentStatus,
    statistics: Option<[u32; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    profile: Option<Profile>,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
struct Profile {
    times: GpuTimes,
    shared_wait_ns: Option<u64>,
}

#[derive(Serialize, Deserialize)]
enum Reply {
    Ready(bool),
    Prepared(bool, bool),
    Resized(Option<[u32; 2]>),
    Presented(Report),
}

#[derive(Serialize, Deserialize)]
enum Failure {
    Busy,
    Stalled,
    Effect(VideoEffect, String),
    Message(String),
}

impl Failure {
    fn error(self) -> anyhow::Error {
        match self {
            Self::Busy => NeuralRuntimeBusy.into(),
            Self::Stalled => EnhancementQueueStalled.into(),
            Self::Effect(VideoEffect::NeuralRendering, message) => {
                anyhow!(message).context(NeuralRenderingFailed)
            }
            Self::Effect(effect, message) => anyhow!(message).context(effect.unavailable()),
            Self::Message(message) => anyhow!(message),
        }
    }
}

pub(in crate::player) fn start_offline(worker: &Worker, task: offline::Task) -> Result<()> {
    worker.with_pipe(Duration::from_secs(5), |io| {
        io.send(&Start::Offline(Box::new(task)))
    })
}

pub(in crate::player) fn grant(module: &ApprovedModule) -> Result<()> {
    openplayer_isolation::allow_gpu_directory(module.directory())?;
    allow_gpu_image(module.path()).context("grant approved image")?;
    for entry in std::fs::read_dir(module.directory())? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_file()
            && path
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("dll"))
        {
            allow_gpu_image(&path).context("grant GPU runtime image")?;
        }
    }
    Ok(())
}

/// # Safety
/// The caller must check the user's authorization for this exact native module.
pub(in crate::player) unsafe fn verify(
    directory: &Path,
    code: &[u8],
    stage: u32,
) -> Result<VerifiedInterpolator> {
    let module = ApprovedModule::stage(directory, code, stage)?;
    let probe = Worker::start(Role::Effects, cfg!(test))?;
    allow_gpu_image(module.path())?;
    let info = probe
        .request::<Result<Capabilities, Failure>>(&Start::Describe(module.clone()))?
        .map_err(Failure::error)?;
    module.remote(info)
}

#[derive(Clone)]
pub(in crate::player) struct GpuVisual {
    child: IDCompositionVisual,
    device: IDCompositionDevice,
}

impl GpuVisual {
    pub(in crate::player) fn attach(&self, parent: &IDCompositionVisual) -> Result<()> {
        unsafe {
            parent.AddVisual(&self.child, true, None)?;
            // Linking a visual across devices creates work on both devices.
            // Commit this side *after* AddVisual, including on compositor reset.
            // GPUI commits its parent when it reapplies the portal order.
            self.device.Commit()?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Resize {
    viewport: [u32; 2],
    resolution: FrameGenerationResolution,
    extent: [u32; 2],
}

impl Resize {
    fn apply(self, worker: &Worker) -> Result<bool> {
        let command = Command::Resize(self.viewport, self.resolution);
        let Reply::Resized(next) = worker
            .request::<Result<Reply, Failure>>(&command)?
            .map_err(Failure::error)?
        else {
            anyhow::bail!("unexpected resize reply")
        };
        let Some(size) = next else { return Ok(false) };
        ensure!(
            size == self.extent && valid(size, self.viewport),
            "invalid GPU resize"
        );
        Ok(true)
    }
}

// Texture providers can rebuild a Vulkan device on every change of size.
// Preserve their working set during a burst and commit only the settled size.
#[derive(Debug, PartialEq)]
enum ResizeAction {
    Scale,
    Keep,
    Apply,
}

impl Resize {
    fn sequence_action(
        self,
        current: [u32; 2],
        deferred: Option<(Resize, Instant)>,
        now: Instant,
    ) -> ResizeAction {
        if self.extent == current {
            return ResizeAction::Apply;
        }
        match deferred {
            Some((last, since)) if last == self => {
                if now.duration_since(since) < Duration::from_millis(500) {
                    ResizeAction::Keep
                } else {
                    ResizeAction::Apply
                }
            }
            _ => ResizeAction::Scale,
        }
    }
}

// One resize transaction at a time. A newer window size supersedes the
// pending request until the worker can retire its old frame queue.
struct PendingResize {
    latest: Arc<Mutex<Resize>>,
    done: mpsc::Receiver<Result<Resize>>,
}

impl PendingResize {
    fn start(
        initial: Resize,
        mut apply: impl FnMut(Resize) -> Result<bool> + Send + 'static,
    ) -> Result<Self> {
        let latest = Arc::new(Mutex::new(initial));
        let next = Arc::downgrade(&latest);
        let (tx, done) = mpsc::channel();
        std::thread::Builder::new()
            .name("effects-resize".into())
            .spawn(move || {
                let deadline = std::time::Instant::now() + Duration::from_secs(5);
                while let Some(size) = next.upgrade() {
                    let request = *size.lock().unwrap();
                    match apply(request) {
                        Ok(false) if std::time::Instant::now() >= deadline => {
                            let _ = tx.send(Err(EnhancementQueueStalled.into()));
                            return;
                        }
                        Ok(false) => std::thread::sleep(Duration::from_millis(2)),
                        Ok(true) => {
                            let _ = tx.send(Ok(request));
                            return;
                        }
                        Err(e) => {
                            let _ = tx.send(Err(e));
                            return;
                        }
                    }
                }
            })?;
        Ok(Self { latest, done })
    }
}

pub(in crate::player) struct Surface {
    worker: Arc<Worker>,
    resizing: Option<PendingResize>,
    deferred: Option<(Resize, Instant)>,
    visual: OwnedHandle,
    device: ID3D11Device,
    extent: [u32; 2],
    target: Option<SharedTexture>,
    next: Option<usize>,
    drawn: bool,
    cached: bool,
    multiplier: Option<FrameGenerationFactor>,
    controls: Option<NeuralRenderingParameters>,
    profile: bool,
    trace: bool,
    stats: Option<[u32; 2]>,
    sample: Option<Profile>,
    pts: Option<f64>,
    taps: Vec<Weak<()>>,
    session: Arc<()>,
    _runtime: Option<tempfile::TempDir>,
}

impl Surface {
    pub(in crate::player) fn new(
        device: &ID3D11Device,
        config: &EnhancementConfig,
        viewport: [u32; 2],
    ) -> Result<Self> {
        let worker = Worker::start(Role::Effects, cfg!(test))?;
        let nr = config.neural_rendering().map(|p| p.approved().clone());
        let mut fg = config
            .frame_generation()
            .map(|(p, n)| (p.approved().clone(), n));
        let runtime = runtime::prepare(fg.as_mut().map(|(m, _)| m))?;
        if let Some(m) = &nr {
            grant(m)?;
        }
        if let Some((m, _)) = &fg {
            grant(m)?;
        }
        let dxgi: IDXGIDevice = device.cast()?;
        let luid = unsafe { dxgi.GetAdapter()?.GetDesc()?.AdapterLuid };
        // COMPOSITIONOBJECT_READ | COMPOSITIONOBJECT_WRITE. This handle
        // belongs to a new surface, never to the window or a desktop visual.
        let visual =
            unsafe { OwnedHandle::from_raw_handle(DCompositionCreateSurfaceHandle(3, None)?.0) };
        let start = Config {
            visual: worker.process.duplicate(visual.as_handle())?,
            adapter: [luid.LowPart, luid.HighPart as u32],
            nr,
            fg,
            viewport,
            settings: config.interpolation_settings,
            resolution: config.frame_generation_resolution,
            gpus: config.gpus,
        };
        let extent = worker
            .with_pipe(Duration::from_secs(25), |io| {
                io.send(&Start::Open(Box::new(start)))?;
                io.recv::<Result<[u32; 2], Failure>>()
            })?
            .map_err(Failure::error)?;
        ensure!(valid(extent, viewport), "invalid GPU capture size");
        Ok(Self {
            worker: Arc::new(worker),
            resizing: None,
            deferred: None,
            visual,
            _runtime: runtime,
            device: device.clone(),
            extent,
            target: None,
            next: None,
            drawn: false,
            cached: false,
            multiplier: config.frame_generation().map(|(_, n)| n),
            controls: config
                .neural_rendering()
                .map(|_| NeuralRenderingParameters::default()),
            profile: false,
            trace: std::env::var_os("OPENPLAYER_XEMFG_TRACE").is_some_and(|v| v == "1"),
            stats: None,
            sample: None,
            pts: None,
            taps: Vec::new(),
            session: Arc::new(()),
        })
    }

    pub(in crate::player) fn content(&self) -> Result<GpuVisual> {
        unsafe {
            let dc: IDCompositionDevice = DCompositionCreateDevice(None)?;
            let child = dc.CreateVisual()?;
            let content = dc.CreateSurfaceFromHandle(HANDLE(self.visual.as_raw_handle()))?;
            child.SetContent(&content)?;
            Ok(GpuVisual { child, device: dc })
        }
    }

    pub(in crate::player) fn sample(&self) -> (usize, Option<DXGI_FRAME_STATISTICS>) {
        let stats = self.stats.map(|[p, r]| DXGI_FRAME_STATISTICS {
            PresentCount: p,
            PresentRefreshCount: r,
            ..Default::default()
        });
        (self.visual.as_raw_handle() as usize, stats)
    }

    fn call(&self, command: Command) -> Result<Reply> {
        self.worker
            .request::<Result<Reply, Failure>>(&command)?
            .map_err(Failure::error)
    }

    fn ready(&self, command: Command) -> Result<bool> {
        let Reply::Ready(ready) = self.call(command)? else {
            anyhow::bail!("unexpected GPU reply")
        };
        Ok(ready)
    }

    pub(in crate::player) fn profile(&mut self, enabled: bool) {
        self.profile = enabled;
    }

    pub(in crate::player) fn timings(&self) -> (GpuTimes, Option<Duration>, [u32; 2]) {
        (
            self.sample.map(|s| s.times).unwrap_or_default(),
            self.sample
                .and_then(|s| s.shared_wait_ns)
                .map(Duration::from_nanos),
            self.extent,
        )
    }

    pub(in crate::player) fn timeline_discontinuity_ready(&self) -> Result<bool> {
        self.ready(Command::Discontinuity)
    }

    pub(in crate::player) fn set_multiplier(&mut self, n: FrameGenerationFactor) -> Result<bool> {
        if self.multiplier == Some(n) {
            return Ok(true);
        }
        let ready = self.ready(Command::Multiplier(n))?;
        if ready {
            self.multiplier = Some(n)
        }
        Ok(ready)
    }

    pub(in crate::player) fn configure(&mut self, values: [Settings; 2]) -> Result<()> {
        self.ready(Command::Configure(values))?;
        self.cached = false;
        Ok(())
    }

    pub(in crate::player) fn set_nr_controls(
        &mut self,
        parameters: NeuralRenderingParameters,
    ) -> Result<bool> {
        let Some(current) = self.controls else {
            return Ok(false);
        };
        let bounded = parameters.bounded();
        if current == bounded {
            return Ok(false);
        }
        let changed = self.ready(Command::Controls(bounded))?;
        self.controls = Some(bounded);
        self.cached &= !changed;
        Ok(changed)
    }

    pub(in crate::player) fn resizing(&self) -> bool {
        self.resizing.is_some() || self.deferred.is_some()
    }

    /// None means the worker is busy. Only a new input texture
    /// requires resetting interpolation, not a compositor-only scale.
    pub(in crate::player) fn resize(
        &mut self,
        viewport: [u32; 2],
        resolution: FrameGenerationResolution,
        scale_sequence: bool,
    ) -> Result<Option<bool>> {
        let extent = if self.multiplier.is_some() {
            resolution.extent(viewport)
        } else {
            viewport
        };
        let request = Resize {
            viewport,
            resolution,
            extent,
        };
        if scale_sequence && self.resizing.is_none() {
            let now = Instant::now();
            match request.sequence_action(self.extent, self.deferred, now) {
                ResizeAction::Scale => {
                    if !self.ready(Command::ScaleSequence(viewport))? {
                        return Ok(None);
                    }
                    self.deferred = Some((request, now));
                    return Ok(Some(false));
                }
                ResizeAction::Keep => return Ok(Some(false)),
                ResizeAction::Apply => {}
            }
        }
        self.deferred = None;
        if let Some(job) = &self.resizing {
            *job.latest.lock().unwrap() = request;
            let completed = match job.done.try_recv() {
                Ok(result) => result?,
                Err(mpsc::TryRecvError::Empty) => return Ok(None),
                Err(_) => anyhow::bail!("GPU resize worker exited"),
            };
            self.resizing = None;
            if self.extent != completed.extent {
                self.extent = completed.extent;
                self.target = None;
            }
            if completed == request {
                return Ok(Some(self.target.is_none()));
            }
        }
        if self.extent == extent {
            return Ok(request
                .apply(&self.worker)?
                .then_some(self.target.is_none()));
        }
        let worker = self.worker.clone();
        self.resizing = Some(PendingResize::start(request, move |size| {
            size.apply(&worker)
        })?);
        Ok(None)
    }

    pub(in crate::player) fn prepare(&mut self) -> Result<bool> {
        let Reply::Prepared(ready, cached) = self.call(Command::Prepare)? else {
            anyhow::bail!("unexpected prepare reply")
        };
        self.cached = cached;
        Ok(ready)
    }

    pub(in crate::player) fn stage_input(
        &mut self,
        reset: bool,
        process: bool,
        render: &Renderer,
    ) -> Result<bool> {
        self.drawn = process || reset || !self.cached;
        if self.drawn {
            if self.target.is_none() {
                let (texture, remote) = SharedTexture::allocate(
                    &self.device,
                    &self.worker.process,
                    D3D11_TEXTURE2D_DESC {
                        Width: self.extent[0],
                        Height: self.extent[1],
                        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                        ..Default::default()
                    },
                )?;
                self.target = Some(texture);
                self.next = Some(remote);
            }
            render.draw_effect(self.target.as_ref().unwrap())?;
        }
        Ok(self.drawn)
    }

    #[cfg(test)]
    pub(in crate::player) fn inspect(
        &self,
        read: impl FnOnce(&windows::Win32::Graphics::Direct3D11::ID3D11Texture2D) -> Result<usize>,
    ) -> Result<usize> {
        self.target
            .as_ref()
            .context("missing GPU target")?
            .inspect(read)
    }

    pub(in crate::player) fn capture_position(&mut self, read: impl FnOnce() -> Option<f64>) {
        self.taps.retain(|t| t.strong_count() != 0);
        if !self.taps.is_empty() {
            self.pts = read()
        }
    }

    pub(in crate::player) fn present(
        &mut self,
        ms: f32,
        reset: bool,
        generate: bool,
        process: bool,
    ) -> Result<PresentStatus> {
        let request = Command::Present {
            attachment: self.next.take(),
            drawn: std::mem::take(&mut self.drawn),
            ms,
            reset,
            generate,
            process,
            pts: self.pts.take(),
            profile: self.profile,
            statistics: self.profile || self.trace,
        };
        let Reply::Presented(report) = self.call(request)? else {
            anyhow::bail!("unexpected presentation reply")
        };
        self.sample = report.profile;
        self.stats = report.statistics;
        ensure!(
            report.status.frames_presented <= 6,
            "invalid provider presentation count"
        );
        Ok(report.status)
    }
}

#[test]
fn effects_reply_only_transports_requested_measurements() {
    let mut report = Report {
        status: PresentStatus {
            frames_presented: 1,
            frame_generation_result: 0,
            generation_enabled: false,
        },
        statistics: None,
        profile: None,
    };
    let payload = serde_json::to_value(&report).unwrap();
    assert!(payload.get("profile").is_none());
    assert!(
        serde_json::from_value::<Report>(payload)
            .unwrap()
            .profile
            .is_none()
    );
    report.profile = Some(Profile {
        times: GpuTimes {
            nr: Some(12.5),
            ..Default::default()
        },
        shared_wait_ns: Some(15_800),
    });
    let wire = serde_json::to_vec(&Reply::Presented(report)).unwrap();
    let Reply::Presented(report) = serde_json::from_slice(&wire).unwrap() else {
        panic!("expected presentation reply")
    };
    let sample = report.profile.unwrap();
    assert_eq!(sample.shared_wait_ns, Some(15_800));
    assert_eq!(sample.times.nr, Some(12.5));
    assert_eq!(sample.times.transfer, None);
}

fn valid(size: [u32; 2], viewport: [u32; 2]) -> bool {
    size.into_iter()
        .zip(viewport)
        .all(|(n, limit)| (1..=limit.min(16384)).contains(&n))
}

#[test]
fn sequence_scales_once_then_rebuilds_only_the_settled_size() {
    let window = Resize {
        viewport: [1280, 720],
        extent: [1280, 720],
        resolution: FrameGenerationResolution::Original,
    };
    let full = Resize {
        viewport: [2560, 1440],
        extent: [2560, 1440],
        ..window
    };
    let other = Resize {
        viewport: [1920, 1080],
        extent: [1920, 1080],
        ..window
    };
    let start = Instant::now();
    let pending = Some((full, start));
    let action = |size: Resize, ms| {
        size.sequence_action(window.extent, pending, start + Duration::from_millis(ms))
    };
    assert_eq!(
        full.sequence_action(window.extent, None, start),
        ResizeAction::Scale
    );
    assert_eq!(action(full, 250), ResizeAction::Keep);
    assert_eq!(action(other, 300), ResizeAction::Scale);
    assert_eq!(action(window, 350), ResizeAction::Apply);
    assert_eq!(action(full, 500), ResizeAction::Apply);
}

#[test]
fn resize_coalesces_restores_while_gpu_is_busy() -> Result<()> {
    let original = Resize {
        viewport: [3840, 2160],
        extent: [3840, 2160],
        resolution: FrameGenerationResolution::Original,
    };
    let restore = Resize {
        viewport: [1366, 768],
        extent: [1366, 768],
        ..original
    };
    let (entered, busy) = mpsc::channel();
    let (release, proceed) = mpsc::channel();
    let job = PendingResize::start(original, move |size| {
        if size == original {
            entered.send(())?;
            proceed.recv_timeout(Duration::from_secs(2))?;
            return Ok(false);
        }
        Ok(true)
    })?;
    busy.recv_timeout(Duration::from_secs(2))?;
    // The IPC thread must not hold the request lock across the GPU wait.
    *job.latest.try_lock().unwrap() = restore;
    release.send(())?;
    assert_eq!(job.done.recv_timeout(Duration::from_secs(2))??, restore);
    Ok(())
}
