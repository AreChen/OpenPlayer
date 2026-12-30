use std::{
    fmt,
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow, ensure};
use openplayer_plugin_sdk::FrameGenerationFactor;
use serde::{Deserialize, Serialize};
use windows::{
    Win32::{
        Foundation::HANDLE,
        Graphics::{
            Direct3D11::{ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D},
            Direct3D12::{ID3D12GraphicsCommandList, ID3D12Resource},
            Dxgi::{
                Common::{DXGI_ALPHA_MODE_IGNORE, DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC},
                DXGI_MATRIX_3X2_F, DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1,
                DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIFactoryMedia, IDXGISwapChain1,
                IDXGISwapChain2, IDXGISwapChain4,
            },
        },
    },
    core::Interface,
};

use super::{
    frame_generation::EnhancementConfig,
    nr::{NeuralRenderingParameters, NrProcessor},
};

#[path = "xefg/abi.rs"]
mod abi;
#[path = "xefg/gpu.rs"]
mod gpu;
pub(crate) mod output;
mod timing;

pub(super) fn trace_enabled() -> bool {
    abi::tracing_enabled()
}
use abi::{Engine, Marker, ResourceKind, trace, trace_frame};
use gpu::{COLOR_FORMAT, FrameTextures, Gpu};

const SWAP_CHAIN_BUFFER_COUNT: u32 = 3;
const MAX_PENDING_PRESENTS: u32 = SWAP_CHAIN_BUFFER_COUNT - 1;
const STALL_LIMIT: Duration = Duration::from_secs(1);

// DXGI counts native presents, including the vendor's generated frames.
// At 6x, waiting for four of six presents before starting NR serializes
// two GPU queues. Overlap NR with the tail of at most one previous batch.
fn presentation_budget(combined: bool, multiplier: u32, settling: bool) -> u32 {
    match (combined, multiplier) {
        (true, 6) => 4,
        // Avoid starting a fresh 2x batch before the provider has issued
        // either frame of the preceding pair after a cadence change.
        (true, 2) if settling => 1,
        _ => MAX_PENDING_PRESENTS,
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct PresentStatus {
    pub frames_presented: u32,
    pub frame_generation_result: i32,
    pub generation_enabled: bool,
}

#[derive(Debug)]
pub struct NeuralRenderingFailed;

impl fmt::Display for NeuralRenderingFailed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DLSS NR failed")
    }
}

impl std::error::Error for NeuralRenderingFailed {}

#[derive(Debug)]
pub struct EnhancementQueueStalled;

impl fmt::Display for EnhancementQueueStalled {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("video enhancement queue stalled")
    }
}

impl std::error::Error for EnhancementQueueStalled {}

/// Newly retired D3D12 queue timestamp pairs, in milliseconds. A result can
/// trail the current submission and is absent when no query completed.
#[derive(Default, Clone, Copy, Debug, Serialize, Deserialize)]
pub struct GpuTimes {
    pub transfer: Option<f64>,
    pub nr: Option<f64>,
    pub presentation: Option<f64>,
}

pub struct EnhancementSurface {
    session: Option<Session>,
}

// Allow one replacement while the previous session drains. Reserve before
// creating D3D12 resources, so even a stuck driver or vendor DESTROY cannot
// accumulate unbounded sessions, teardown workers or textures on retries.
const MAX_SESSIONS: usize = 2;
static LIVE_SESSIONS: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug)]
struct SessionPermit<'a>(&'a AtomicUsize);

impl<'a> SessionPermit<'a> {
    fn reserve(live: &'a AtomicUsize) -> Result<Self> {
        live.try_update(Ordering::AcqRel, Ordering::Acquire, |count| {
            (count < MAX_SESSIONS).then_some(count + 1)
        })
        // The desktop startup worker retries this error for a bounded time
        // while the regular video path keeps presenting.
        .map_err(|_| crate::nr::NeuralRuntimeBusy)
        .context("GPU effect session limit reached")?;
        Ok(Self(live))
    }
}

impl Drop for SessionPermit<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}

struct Session {
    // Release the proxy before destroying the context. The tagged textures
    // remain alive until after the vendor context has been destroyed.
    swap_chain: IDXGISwapChain4,
    engine: Option<Engine>,
    sequence: Option<crate::sequence::Sequence>,
    outputs: Vec<output::Tap>,
    composition_chain: IDXGISwapChain1,
    nr_output: Option<ID3D12Resource>,
    nr: Option<NrProcessor>,
    textures: FrameTextures,
    spare: Option<FrameTextures>,
    resize_started: Option<Instant>,
    gpu: Gpu,
    presentation: Option<PresentationBacklog>,
    viewport: [u32; 2],
    frame_id: u32,
    reset_history: bool,
    settling: u8,
    // Last field so the slot remains occupied through all COM and provider
    // destructors, including a session quarantined after an unrecoverable error.
    _permit: SessionPermit<'static>,
}

struct PresentationBacklog {
    observed: u32,
    pending: u32,
    last_progress: Instant,
}

impl PresentationBacklog {
    fn new(observed: u32) -> Self {
        Self {
            observed,
            pending: 0,
            last_progress: Instant::now(),
        }
    }

    fn observe(&mut self, count: u32, allowed_pending: u32) -> Result<bool> {
        let completed = count.wrapping_sub(self.observed);
        if completed != 0 {
            self.observed = count;
            self.pending = self.pending.saturating_sub(completed);
            self.last_progress = Instant::now();
        }
        if self.pending <= allowed_pending {
            return Ok(true);
        }
        if self.last_progress.elapsed() >= STALL_LIMIT {
            return Err(anyhow!(
                "Interpolation presentation stopped advancing with {} native presents pending (DXGI count {count})",
                self.pending
            ))
            .context(EnhancementQueueStalled);
        }
        Ok(false)
    }

    fn submitted(&mut self, presents: u32) {
        if self.pending == 0 {
            self.last_progress = Instant::now();
        }
        self.pending = self.pending.saturating_add(presents);
    }
}

impl EnhancementSurface {
    pub fn new(
        visual: std::os::windows::io::BorrowedHandle<'_>,
        device: &ID3D11Device,
        immediate: &ID3D11DeviceContext,
        config: &EnhancementConfig,
        [width, height]: [u32; 2],
    ) -> Result<Self> {
        ensure!(
            width != 0 && height != 0,
            "empty enhanced video output size"
        );
        let permit = SessionPermit::reserve(&LIVE_SESSIONS)?;
        let texture_mode = config.frame_generation().is_some_and(|(p, _)| p.sequence);
        if let Some((runtime, factor)) = config.frame_generation() {
            ensure!(
                runtime.supports_factor(factor),
                "Unsupported interpolation multiplier"
            );
        }
        let adapters = if let Some((provider, _)) =
            config.frame_generation().filter(|_| texture_mode)
            && config.neural_rendering.is_none()
            && config
                .gpus
                .selected(super::VideoEffect::FrameGeneration)
                .is_none()
        {
            super::adapters::texture_adapter(device, provider)?
        } else {
            super::adapters::resolve_effect_adapters(
                device,
                config.gpus,
                config.frame_generation.is_some(),
                config.neural_rendering.is_some(),
            )?
        };
        let viewport = [width, height];
        let generation = config.frame_generation();
        let neural_rendering = config.neural_rendering();
        let frame_generation = generation.is_some();
        let [width, height] = if frame_generation {
            trace("create video effects D3D12 devices, queues and fences");
            config.frame_generation_resolution.extent(viewport)
        } else {
            viewport
        };
        let (gpu, factory) = Gpu::new(
            device,
            immediate,
            frame_generation && neural_rendering.is_some(),
            adapters,
        )?;
        ensure!(
            texture_mode || !frame_generation || gpu.adapter_vendor == 0x10de,
            "CUDA XeMFG requires an NVIDIA video adapter"
        );
        let nr = neural_rendering
            .map(|runtime| {
                if frame_generation {
                    trace("initialize DLSS NR on its processing queue");
                }
                NrProcessor::new(
                    runtime,
                    gpu.neural_device(),
                    gpu.neural_queue(),
                    width,
                    height,
                )
                .context("initialize neural rendering")
            })
            .transpose()
            .context(NeuralRenderingFailed)?;
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: width,
            Height: height,
            Format: COLOR_FORMAT,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferCount: SWAP_CHAIN_BUFFER_COUNT,
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_IGNORE,
            ..Default::default()
        };
        let composition_chain = unsafe {
            use std::os::windows::io::AsRawHandle;
            if frame_generation {
                trace("create the DirectComposition swap chain");
            }
            let media: IDXGIFactoryMedia = factory.cast()?;
            media.CreateSwapChainForCompositionSurfaceHandle(
                gpu.presentation_queue(),
                Some(HANDLE(visual.as_raw_handle())),
                &desc,
                None,
            )?
        };
        let sequence = if let Some((runtime, factor)) = generation.filter(|_| texture_mode) {
            Some(crate::sequence::Sequence::new(
                runtime,
                &gpu.device,
                gpu.presentation_queue(),
                composition_chain.cast()?,
                factor,
                [width, height],
                config.interpolation_settings,
            )?)
        } else {
            None
        };
        let (engine, swap_chain) =
            if let Some((runtime, factor)) = generation.filter(|_| !texture_mode) {
                let mut engine = Engine::new(runtime, &gpu.device)?;
                let swap_chain =
                    engine.swap_chain(gpu.presentation_queue(), &composition_chain, factor)?;

                (Some(engine), swap_chain)
            } else {
                (None, composition_chain.cast()?)
            };
        if frame_generation {
            scale_for_viewport(&composition_chain, viewport, [width, height])?;
        }
        let textures = FrameTextures::new(&gpu, width, height, engine.is_some(), nr.is_some())?;
        let presentation = engine
            .is_some()
            .then(|| present_count(&composition_chain).map(PresentationBacklog::new))
            .transpose()?;
        let mut surface = Self {
            session: Some(Session {
                swap_chain,
                engine,
                sequence,
                outputs: Vec::new(),
                composition_chain,
                nr_output: None,
                nr,
                textures,
                spare: None,
                resize_started: None,
                gpu,
                presentation,
                viewport,
                frame_id: 1,
                reset_history: true,
                settling: 3,
                _permit: permit,
            }),
        };
        let session = surface.session.as_mut().unwrap();
        if frame_generation {
            trace("initialize the motion and depth guides");
        }
        session.textures.initialize_guides(&mut session.gpu)?;
        if frame_generation {
            trace("surface ready for portal attachment");
        }
        Ok(surface)
    }

    pub fn profile(&mut self, enabled: bool) -> (GpuTimes, [u32; 2]) {
        let session = self.session.as_mut().unwrap();
        (session.gpu.profile(enabled), session.textures.extent)
    }

    pub fn composition_chain(&self) -> &IDXGISwapChain1 {
        &self.session.as_ref().unwrap().composition_chain
    }

    pub fn input_texture(&self) -> &ID3D11Texture2D {
        &self.session.as_ref().unwrap().textures.input
    }

    /// Apply changed parameter blocks after prepare has retired the previous input.
    pub fn configure(
        &mut self,
        options: [openplayer_plugin_sdk::native::Settings; 2],
    ) -> Result<()> {
        let session = self.session.as_mut().unwrap();
        if options[0].count > 0
            && let Some(filter) = &session.nr
        {
            filter
                .session
                .configure(options[0])
                .context(NeuralRenderingFailed)?;
            session.nr_output = None;
        }
        if let Some(s) = &mut session.sequence {
            s.settings = options[1];
        }
        if options[1].count > 0
            && let Some(engine) = &session.engine
        {
            engine.session.configure(options[1])?;
        }
        session.reset_history = true;
        Ok(())
    }

    pub fn set_nr_controls(&mut self, controls: NeuralRenderingParameters) -> bool {
        let session = self.session.as_mut().unwrap();
        let Some(nr) = &mut session.nr else {
            return false;
        };
        let changed = nr.set_parameters(controls);
        if changed {
            session.nr_output = None;
            session.reset_history = true;
        }
        changed
    }

    /// Returns false while submitted work still uses the old multiplier.
    pub fn set_multiplier(&mut self, factor: FrameGenerationFactor) -> Result<bool> {
        let session = self.session.as_mut().unwrap();
        if let Some(s) = &mut session.sequence {
            if s.factor != factor {
                if !s.ready()? {
                    return Ok(false);
                }
                s.factor = factor;
                session.reset_history = true;
            }
            return Ok(true);
        }
        if session.engine.as_ref().and_then(Engine::multiplier) == Some(factor) {
            return Ok(true);
        }
        if !session.drained_presentation()? {
            return Ok(false);
        }
        let engine = session
            .engine
            .as_mut()
            .context("Swap-chain interpolation is not active")?;
        engine.set_multiplier(factor)?;
        session.reset_history = true;
        Ok(true)
    }

    pub fn prepare(&mut self) -> Result<bool> {
        let session = self.session.as_mut().unwrap();
        let frame = session.frame_id;
        let source_available = trace_frame(frame, "poll source completion", || {
            session.gpu.prepare_input(session.engine.is_some())
        })?;
        // GetLastPresentCount can contend with a vendor Present on the same
        // chain. Never enter DXGI when the input fence already rules out work.
        if !source_available {
            return Ok(false);
        }
        let multiplier = session
            .engine
            .as_ref()
            .and_then(Engine::multiplier)
            .map_or(1, |factor| factor.multiplier());
        let budget = if session.reset_history {
            0
        } else {
            presentation_budget(session.nr.is_some(), multiplier, session.settling > 0)
        };
        if !session.presentation_ready(budget)? {
            return Ok(false);
        }
        if let Some(engine) = &session.engine {
            trace_frame(frame, "XeLL sleep", || engine.sleep(frame))?;
            trace_frame(frame, "XeLL simulation markers", || {
                engine.marker(frame, Marker::SimulationStart)?;
                engine.marker(frame, Marker::SimulationEnd)?;
                engine.marker(frame, Marker::RenderSubmitStart)
            })?;
        }
        Ok(true)
    }

    pub fn timeline_discontinuity_ready(&mut self) -> Result<bool> {
        let session = self.session.as_mut().unwrap();
        if !trace_frame(session.frame_id, "check timeline drain", || {
            session.drained_presentation()
        })? {
            return Ok(false);
        }
        if let Some(engine) = &mut session.engine {
            // XeLL must see the base frame with generation disabled after the old output drains.
            trace_frame(
                session.frame_id,
                "disable generation for discontinuity",
                || engine.set_enabled(false),
            )?;
        }
        session.reset_history = true;
        Ok(true)
    }

    /// Draw and signal the shared texture together on the D3D11 render thread.
    /// A paused capture can present the cached NR output without either step.
    pub fn stage_input(
        &mut self,
        reset: bool,
        process: bool,
        draw: impl FnOnce(&ID3D11Texture2D) -> Result<()>,
    ) -> Result<bool> {
        if !self.needs_input(reset, process) {
            return Ok(false);
        }
        let session = self.session.as_mut().unwrap();
        draw(&session.textures.input)?;
        trace_frame(
            session.frame_id,
            "signal and flush the D3D11 source",
            || session.gpu.stage_source(),
        )?;
        Ok(true)
    }

    pub fn needs_input(&self, reset: bool, process: bool) -> bool {
        process || reset || self.session.as_ref().unwrap().nr_output.is_none()
    }

    /// Subscribe only to textures the host can actually read before presentation.
    pub fn capture_output(
        &mut self,
        once: bool,
        max_fps: Option<u32>,
    ) -> Result<output::OutputStream> {
        let session = self.session.as_mut().unwrap();
        ensure!(
            session.engine.is_none(),
            "The presentation provider does not expose generated frames"
        );
        session.outputs.retain(output::Tap::active);
        ensure!(session.outputs.len() < 2, "Too many output consumers");
        let (tap, stream) = output::Tap::new(
            &session.gpu.device,
            session.gpu.presentation_queue(),
            once,
            max_fps,
        )?;
        session.outputs.push(tap);
        Ok(stream)
    }

    pub fn capture_position(&mut self, read: impl FnOnce() -> Option<f64>) {
        let outputs = &mut self.session.as_mut().unwrap().outputs;
        outputs.retain(output::Tap::active);
        if !outputs.is_empty() {
            let pts = read();
            for tap in outputs {
                tap.position(pts)
            }
        }
    }

    pub fn present(
        &mut self,
        frame_ms: f32,
        reset_history: bool,
        generate: bool,
        process: bool,
    ) -> Result<PresentStatus> {
        let session = self.session.as_mut().unwrap();
        let frame_id = session.frame_id;
        let mut engine = session.engine.as_mut();
        let textures = &session.textures;
        if let Some(engine) = &mut engine {
            trace_frame(frame_id, "set frame generation enabled", || {
                engine.set_enabled(generate)
            })?;
        }
        let chain = &session.swap_chain;
        let back_buffer: ID3D12Resource =
            trace_frame(frame_id, "get swap chain back buffer", || unsafe {
                chain.GetBuffer(chain.GetCurrentBackBufferIndex())
            })?;
        let reset_nr = reset_history || session.nr_output.is_none();
        let evaluate = session
            .nr
            .as_mut()
            .filter(|_| process || reset_nr)
            .map(|nr| {
                move |list: &ID3D12GraphicsCommandList| {
                    nr.process(list, textures.neural_input(), reset_nr)
                        .context("evaluate neural rendering")
                }
            });
        let enhanced = trace_frame(frame_id, "record and submit source frame", || {
            session.gpu.copy_input(
                frame_id,
                textures,
                session.nr_output.as_ref(),
                &back_buffer,
                |list| {
                    if generate
                        && let Some(engine) = &engine
                        && let Some(guides) = &textures.guides
                    {
                        engine.tag_resource(
                            list,
                            frame_id,
                            ResourceKind::MotionVector,
                            &guides.motion,
                            textures.extent,
                        )?;
                        engine.tag_resource(
                            list,
                            frame_id,
                            ResourceKind::Depth,
                            &guides.depth,
                            textures.extent,
                        )?;
                        let frame_ms = if frame_ms.is_finite() && frame_ms > 0. {
                            frame_ms
                        } else {
                            0.
                        };
                        engine.tag_frame(
                            frame_id,
                            frame_ms,
                            session.reset_history || reset_history,
                        )?;
                    }
                    Ok(())
                },
                evaluate,
            )
        })?;
        if enhanced.is_some() {
            session.nr_output = enhanced;
        }
        session.outputs.retain(output::Tap::active);
        if let Some(sequence) = &mut session.sequence {
            let status = sequence.submit(
                frame_id,
                frame_ms,
                reset_history || session.reset_history || !generate,
                textures.extent,
                session.outputs.clone(),
            )?;
            session.frame_id = frame_id.checked_add(1).unwrap_or(1);
            session.reset_history = session.frame_id == 1;
            return Ok(status);
        }
        if let Some(engine) = &engine {
            trace_frame(frame_id, "tag the next presentation", || {
                engine.marker(frame_id, Marker::RenderSubmitEnd)?;
                engine.set_present_id(frame_id)?;
                engine.marker(frame_id, Marker::PresentStart)
            })?;
        }
        for tap in &session.outputs {
            tap.submit(&back_buffer, Instant::now(), 0, 1);
        }
        let presented = trace_frame(frame_id, "swap chain Present", || unsafe {
            chain.Present(0, DXGI_PRESENT(0)).ok()
        });
        let end = engine.as_ref().map(|engine| {
            trace_frame(frame_id, "XeLL present end", || {
                engine.marker(frame_id, Marker::PresentEnd)
            })
        });
        presented.context("present video effects swap chain")?;
        end.transpose()?;
        let status = engine.map_or_else(
            || {
                anyhow::Ok(PresentStatus {
                    frames_presented: 1,
                    frame_generation_result: 0,
                    generation_enabled: false,
                })
            },
            |engine| {
                trace_frame(frame_id, "read provider present status", || {
                    engine.present_status()
                })
            },
        )?;
        if let Some(presentation) = &mut session.presentation {
            let presents = if generate && status.generation_enabled {
                status.frames_presented.max(1)
            } else {
                1
            };
            presentation.submitted(presents);
        }
        session.frame_id = frame_id.checked_add(1).unwrap_or(1);
        session.reset_history = !generate || session.frame_id == 1;
        session.settling = if reset_history || session.reset_history {
            3
        } else {
            session.settling.saturating_sub(1)
        };
        Ok(status)
    }

    /// Keep submitting at the current texture size while the user resizes.
    /// Do not touch the swap chain concurrently with the provider's Present.
    pub fn scale_sequence(&mut self, viewport: [u32; 2]) -> Result<bool> {
        ensure!(!viewport.contains(&0), "empty enhanced video output size");
        let session = self.session.as_mut().unwrap();
        let sequence = session
            .sequence
            .as_mut()
            .context("not a texture provider")?;
        if session.viewport != viewport {
            if !sequence.ready()? {
                return Ok(false);
            }
            scale_for_viewport(
                &session.composition_chain,
                viewport,
                session.textures.extent,
            )?;
            session.viewport = viewport;
        }
        Ok(true)
    }

    /// Returns false while a size change is waiting for existing native presents.
    pub fn resize(
        &mut self,
        viewport: [u32; 2],
        resolution: FrameGenerationResolution,
    ) -> Result<bool> {
        ensure!(!viewport.contains(&0), "empty enhanced video output size");
        let session = self.session.as_mut().unwrap();
        let frame_generation = session.engine.is_some() || session.sequence.is_some();
        let extent = if frame_generation {
            resolution.extent(viewport)
        } else {
            viewport
        };
        if session.viewport != viewport && session.engine.is_some() {
            // Keep the last presented frame covering the new viewport while
            // old GPU submissions drain. Scaling alone preserves NR/FG history.
            scale_for_viewport(
                &session.composition_chain,
                viewport,
                session.textures.extent,
            )?;
            session.viewport = viewport;
        }
        if session.textures.extent != extent {
            // Never wait on a D3D12 event on the window thread. A retry uses
            // the latest viewport, coalescing stale interactive resize requests.
            // For texture providers, ready() means the presentation thread
            // has submitted its last copy and Present, not that the GPU is idle.
            if !session.drained_presentation()?
                || !session.gpu.resize_barrier(session.sequence.is_some())?
            {
                if session
                    .resize_started
                    .get_or_insert_with(Instant::now)
                    .elapsed()
                    >= STALL_LIMIT
                {
                    return Err(EnhancementQueueStalled.into());
                }
                return Ok(false);
            }
            session.resize_started = None;
            let [width, height] = extent;
            let spare = session.spare.take().filter(|t| t.extent == extent);
            let reused = spare.is_some();
            let textures = match spare {
                Some(t) => t,
                None => FrameTextures::new(
                    &session.gpu,
                    width,
                    height,
                    session.engine.is_some(),
                    session.nr.is_some(),
                )?,
            };
            if let Some(engine) = &mut session.engine {
                engine.set_enabled(false)?;
            }
            unsafe {
                session.swap_chain.ResizeBuffers(
                    0,
                    width,
                    height,
                    DXGI_FORMAT_UNKNOWN,
                    DXGI_SWAP_CHAIN_FLAG(0),
                )
            }
            .context("resize video effects swap chain")?;
            if let Some(presentation) = &mut session.presentation {
                *presentation =
                    PresentationBacklog::new(present_count(&session.composition_chain)?);
            }
            // A restored window rarely matches an exact HD preset. Keep one
            // return size, bounded to the same maximum area as the HD preset.
            let old = std::mem::replace(&mut session.textures, textures);
            if cache_return_size(old.extent, extent) {
                session.spare = Some(old);
            }
            if !reused {
                session.textures.initialize_guides(&mut session.gpu)?;
            }
            session.nr_output = None;
            if let Some(nr) = &mut session.nr {
                nr.resize(width, height)
                    .context("resize neural rendering")
                    .context(NeuralRenderingFailed)?;
            }
            if frame_generation {
                scale_for_viewport(&session.composition_chain, viewport, extent)?;
            }
            session.reset_history = true;
        } else if session.sequence.is_some() && session.viewport != viewport {
            session.resize_started = None;
            return self.scale_sequence(viewport);
        } else {
            session.resize_started = None;
        }
        session.viewport = viewport;
        Ok(true)
    }
}

impl Session {
    fn drained_presentation(&mut self) -> Result<bool> {
        if !self.gpu.prepare_input(self.engine.is_some())? {
            return Ok(false);
        }
        self.presentation_ready(0)
    }

    fn presentation_ready(&mut self, budget: u32) -> Result<bool> {
        if let Some(s) = &mut self.sequence {
            return s.ready();
        }
        let Some(backlog) = &mut self.presentation else {
            return Ok(true);
        };
        if backlog.pending <= budget {
            return Ok(true);
        }
        let observed = trace_frame(self.frame_id, "read native present count", || {
            present_count(&self.composition_chain)
        })?;
        backlog.observe(observed, budget)
    }
}

fn present_count(chain: &IDXGISwapChain1) -> Result<u32> {
    unsafe { chain.GetLastPresentCount() }
        .context("read the native DirectComposition present count")
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum FrameGenerationResolution {
    #[default]
    Original,
    P1080,
    P720,
}

impl FrameGenerationResolution {
    pub fn extent(self, [width, height]: [u32; 2]) -> [u32; 2] {
        let [mut max_width, mut max_height] = match self {
            Self::Original => return [width, height],
            Self::P1080 => [1920, 1080],
            Self::P720 => [1280, 720],
        };
        if width < height {
            std::mem::swap(&mut max_width, &mut max_height);
        }
        if width <= max_width && height <= max_height {
            return [width, height];
        }
        let [width, height, max_width, max_height] =
            [width, height, max_width, max_height].map(u64::from);
        if width * max_height >= height * max_width {
            [max_width as u32, (height * max_width / width).max(1) as u32]
        } else {
            [
                (width * max_height / height).max(1) as u32,
                max_height as u32,
            ]
        }
    }
}

fn cache_return_size([w, h]: [u32; 2], [next_w, next_h]: [u32; 2]) -> bool {
    let pixels = u64::from(w) * u64::from(h);
    pixels <= 1920 * 1080
        && (matches!(
            [w, h],
            [1280, 720] | [720, 1280] | [1920, 1080] | [1080, 1920]
        ) || u64::from(next_w) * u64::from(next_h) >= pixels + pixels / 4)
}

fn scale_for_viewport(
    chain: &IDXGISwapChain1,
    [width, height]: [u32; 2],
    [render_width, render_height]: [u32; 2],
) -> Result<()> {
    let chain: IDXGISwapChain2 = chain.cast()?;
    let scale = DXGI_MATRIX_3X2_F {
        _11: width as f32 / render_width as f32,
        _22: height as f32 / render_height as f32,
        ..Default::default()
    };
    unsafe { chain.SetMatrixTransform(&scale) }
        .context("scale interpolation output to the video viewport")
}

impl Drop for EnhancementSurface {
    fn drop(&mut self) {
        // Queue drains, feature destruction and vendor unloading can all
        // block. The worker owns all COM references and DLL leases until idle.
        if let Some(session) = self.session.take() {
            retire(session);
        }
    }
}

fn retire(session: Session) {
    let started = Instant::now();
    let (send, receive) = std::sync::mpsc::channel::<Session>();
    let worker = std::thread::Builder::new()
        .name("effects-teardown".into())
        .spawn(move || {
            if let Ok(session) = receive.recv() {
                retire_queues(session);
                let elapsed = started.elapsed();
                if elapsed >= STALL_LIMIT || trace_enabled() {
                    eprintln!(
                        "Video effects teardown worker finished in {} ms ({} live sessions)",
                        elapsed.as_millis(),
                        LIVE_SESSIONS.load(Ordering::Acquire)
                    );
                }
            }
        });
    match worker {
        Ok(_) => {
            if let Err(error) = send.send(session) {
                std::mem::forget(error.0);
            }
        }
        Err(error) => {
            eprintln!("start effects teardown worker: {error}");
            std::mem::forget(session);
        }
    }
}

fn retire_queues(mut session: Session) {
    if let Err(error) = session.gpu.wait_neural_idle() {
        if !session.gpu.device_removed() {
            eprintln!("retire video effects: {error:#}");
            std::mem::forget(session);
        }
        return;
    }
    if session.engine.is_some() {
        // The independent producer no longer references NGX. This lets another
        // NR session start while an older vendor presentation queue retires.
        session.nr = None;
    }
    if let Err(error) = session.gpu.wait_presentation_idle()
        && !session.gpu.device_removed()
    {
        eprintln!("retire video effects: {error:#}");
        // The driver did not confirm completion. Keep submitted resources
        // alive until process exit.
        std::mem::forget(session);
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AtomicUsize, EnhancementQueueStalled, FrameGenerationResolution, MAX_PENDING_PRESENTS,
        Ordering, PresentationBacklog, STALL_LIMIT, SessionPermit, presentation_budget,
    };

    #[test]
    fn retiring_sessions_bound_reconstruction_until_cleanup_finishes() {
        let live = AtomicUsize::new(0);
        let retiring = SessionPermit::reserve(&live).unwrap();
        let active = SessionPermit::reserve(&live).unwrap();
        for _ in 0..100 {
            assert!(
                SessionPermit::reserve(&live)
                    .unwrap_err()
                    .is::<crate::nr::NeuralRuntimeBusy>()
            );
        }
        drop(retiring);
        let replacement = SessionPermit::reserve(&live).unwrap();
        assert_eq!(live.load(Ordering::Acquire), 2);
        drop((replacement, active));
        assert_eq!(live.load(Ordering::Acquire), 0);
    }

    #[test]
    fn frame_generation_defaults_to_the_full_viewport() {
        let original = FrameGenerationResolution::default();
        assert_eq!(original.extent([3840, 2160]), [3840, 2160]);
        assert_eq!(original.extent([1440, 2560]), [1440, 2560]);
    }

    #[test]
    fn restore_cache_keeps_nonstandard_window_sizes_but_not_4k_or_drag_steps() {
        assert!(super::cache_return_size([1366, 768], [3840, 2160]));
        assert!(super::cache_return_size([900, 1600], [2160, 3840]));
        assert!(!super::cache_return_size([3840, 2160], [1366, 768]));
        assert!(!super::cache_return_size([1366, 768], [1368, 769]));
    }

    #[test]
    fn fullscreen_can_keep_the_same_processing_extent() {
        for cap in [
            FrameGenerationResolution::P720,
            FrameGenerationResolution::P1080,
        ] {
            assert_eq!(cap.extent([1920, 1080]), cap.extent([3840, 2160]));
        }
    }

    #[test]
    fn frame_generation_fits_landscape_and_portrait_viewports() {
        let hd = FrameGenerationResolution::P720;
        let full_hd = FrameGenerationResolution::P1080;
        assert_eq!(hd.extent([640, 479]), [640, 479]);
        assert_eq!(hd.extent([3840, 2160]), [1280, 720]);
        assert_eq!(hd.extent([1440, 2560]), [720, 1280]);
        assert_eq!(hd.extent([3440, 1440]), [1280, 535]);
        assert_eq!(hd.extent([1, 4096]), [1, 1280]);
        assert_eq!(full_hd.extent([1280, 720]), [1280, 720]);
        assert_eq!(full_hd.extent([3840, 2160]), [1920, 1080]);
        assert_eq!(full_hd.extent([1440, 2560]), [1080, 1920]);
    }

    #[test]
    fn guard_only_the_first_interpolated_pairs_after_reset() {
        assert_eq!(presentation_budget(true, 2, true), 1);
        assert_eq!(presentation_budget(true, 2, false), 2);
        assert_eq!(presentation_budget(false, 2, true), 2);
    }

    #[test]
    fn combined_six_x_overlaps_only_after_two_native_presents_and_still_drains() {
        let mut backlog = PresentationBacklog::new(0);
        backlog.submitted(6);
        assert!(
            !backlog
                .observe(1, presentation_budget(true, 6, false))
                .unwrap()
        );
        assert!(
            backlog
                .observe(2, presentation_budget(true, 6, false))
                .unwrap()
        );
        assert!(
            !backlog
                .observe(2, presentation_budget(false, 6, false))
                .unwrap()
        );
        assert!(
            !backlog
                .observe(2, presentation_budget(true, 4, false))
                .unwrap()
        );
        assert!(!backlog.observe(5, 0).unwrap());
        assert!(backlog.observe(6, 0).unwrap());
    }

    #[test]
    fn presentation_backpressure_releases_as_native_presents_advance_and_wrap() {
        let mut backlog = PresentationBacklog::new(u32::MAX - 1);
        backlog.submitted(4);
        assert!(!backlog.observe(u32::MAX - 1, MAX_PENDING_PRESENTS).unwrap());
        assert!(!backlog.observe(u32::MAX, MAX_PENDING_PRESENTS).unwrap());
        assert!(backlog.observe(0, MAX_PENDING_PRESENTS).unwrap());
        assert_eq!(backlog.pending, 2);
        assert!(!backlog.observe(0, 0).unwrap());
        assert!(backlog.observe(2, 0).unwrap());
        assert!(backlog.observe(5, MAX_PENDING_PRESENTS).unwrap());
        assert_eq!(backlog.pending, 0);

        backlog.submitted(6);
        backlog.last_progress -= STALL_LIMIT;
        assert!(
            backlog
                .observe(5, MAX_PENDING_PRESENTS)
                .unwrap_err()
                .is::<EnhancementQueueStalled>()
        );
        assert!(!backlog.observe(6, MAX_PENDING_PRESENTS).unwrap());
    }
}
