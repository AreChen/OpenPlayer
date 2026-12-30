use super::*;
use openplayer_video_effects::EnhancementSurface;
use windows::Win32::Graphics::{
    Direct3D11::ID3D11DeviceContext,
    Dxgi::{CreateDXGIFactory1, IDXGIFactory2},
};

impl From<anyhow::Error> for Failure {
    fn from(error: anyhow::Error) -> Self {
        let text = format!("{error:#}").chars().take(2048).collect();
        if error.is::<NeuralRuntimeBusy>() {
            Self::Busy
        } else if VideoEffect::queue_stalled(&error) {
            Self::Stalled
        } else if let Some(effect) = VideoEffect::failed(&error) {
            Self::Effect(effect, text)
        } else {
            Self::Message(text)
        }
    }
}

struct Engine {
    gpu: EnhancementSurface,
    device: ID3D11Device,
    immediate: ID3D11DeviceContext,
    shared: Option<SharedTexture>,
    _visual: OwnedHandle,
    profiling: bool,
}

fn open(module: &ApprovedModule) -> Result<Arc<VerifiedInterpolator>> {
    // SAFETY: this endpoint only accepts the broker's one-way list of approved
    // module digests. The worker rehashes the file under a read lock before use.
    Ok(Arc::new(unsafe { module.load()? }))
}

impl Engine {
    fn new(c: Config) -> Result<Self> {
        let visual = unsafe { OwnedHandle::from_raw_handle(c.visual as _) };
        let factory: IDXGIFactory2 = unsafe { CreateDXGIFactory1()? };
        let index = (0..64)
            .map_while(|i| unsafe { factory.EnumAdapters1(i) }.ok())
            .position(|a| {
                unsafe { a.GetDesc1() }.is_ok_and(|info| {
                    [info.AdapterLuid.LowPart, info.AdapterLuid.HighPart as u32] == c.adapter
                })
            })
            .context("video adapter unavailable")?;
        let (device, immediate) = openplayer_renderer::create_device(Some(index as u32))?;
        let config = EnhancementConfig {
            neural_rendering: c
                .nr
                .as_ref()
                .map(open)
                .transpose()
                .context(NeuralRenderingFailed)?,
            frame_generation: if let Some((m, f)) = c.fg {
                Some((open(&m)?, f))
            } else {
                None
            },
            frame_generation_resolution: c.resolution,
            interpolation_settings: c.settings,
            gpus: c.gpus,
        };
        let gpu =
            EnhancementSurface::new(visual.as_handle(), &device, &immediate, &config, c.viewport)?;
        Ok(Self {
            gpu,
            device,
            immediate,
            shared: None,
            _visual: visual,
            profiling: false,
        })
    }

    fn size(&self) -> [u32; 2] {
        let desc = SharedTexture::describe(self.gpu.input_texture());
        [desc.Width, desc.Height]
    }

    fn handle(&mut self, command: Command) -> Result<Reply> {
        let gpu = &mut self.gpu;
        // Completed timestamps are collected when command slots are reused.
        // Discard old samples on configuration changes, without draining the
        // queue or releasing any in-flight query allocations.
        if self.profiling
            && matches!(
                &command,
                Command::Resize(..)
                    | Command::ScaleSequence(..)
                    | Command::Controls(_)
                    | Command::Multiplier(_)
                    | Command::Configure(_)
            )
        {
            gpu.profile(false);
            self.profiling = false;
        }
        match command {
            Command::Prepare => Ok(Reply::Prepared(
                gpu.prepare()?,
                !gpu.needs_input(false, false),
            )),
            Command::ScaleSequence(viewport) => Ok(Reply::Ready(gpu.scale_sequence(viewport)?)),
            Command::Resize(size, resolution) => {
                let ready = gpu.resize(size, resolution)?;
                Ok(Reply::Resized(ready.then(|| self.size())))
            }
            Command::Multiplier(n) => Ok(Reply::Ready(gpu.set_multiplier(n)?)),
            Command::Discontinuity => Ok(Reply::Ready(gpu.timeline_discontinuity_ready()?)),
            Command::Configure(values) => {
                gpu.configure(values)?;
                Ok(Reply::Ready(true))
            }
            Command::Controls(p) => Ok(Reply::Ready(gpu.set_nr_controls(p))),
            Command::Capture {
                once,
                max_fps,
                pipe,
                stop,
            } => {
                // SAFETY: both handles have been freshly duplicated by the broker.
                let (pipe, stop) = unsafe {
                    (
                        std::fs::File::from_raw_handle(pipe as _),
                        OwnedHandle::from_raw_handle(stop as _),
                    )
                };
                output::forward(gpu.capture_output(once, max_fps)?, pipe, stop, once)?;
                Ok(Reply::Ready(true))
            }
            Command::Present {
                attachment,
                drawn,
                ms,
                reset,
                generate,
                process,
                pts,
                profile,
                statistics,
            } => {
                if let Some(handle) = attachment {
                    self.shared = Some(unsafe { SharedTexture::receive(&self.device, handle) }?);
                }
                if self.profiling != profile {
                    self.profiling = profile;
                    gpu.profile(profile);
                }
                let mut shared_wait_ns = None;
                ensure!(
                    drawn == gpu.needs_input(reset, process),
                    "stale GPU frame state"
                );
                if drawn {
                    let target = self.shared.as_ref().context("missing GPU frame")?;
                    ensure!(
                        target.matches(&SharedTexture::describe(gpu.input_texture())),
                        "wrong GPU frame size"
                    );
                    gpu.stage_input(reset, process, |dest| {
                        let start = profile.then(Instant::now);
                        target.consume(|src| {
                            shared_wait_ns = start.map(|t| t.elapsed().as_nanos() as u64);
                            unsafe { self.immediate.CopyResource(dest, src) };
                            Ok(())
                        })
                    })?;
                }
                gpu.capture_position(|| pts);
                let status = gpu.present(ms, reset, generate, process)?;
                let mut sample = DXGI_FRAME_STATISTICS::default();
                let statistics = if statistics
                    && unsafe { gpu.composition_chain().GetFrameStatistics(&mut sample) }.is_ok()
                {
                    Some([sample.PresentCount, sample.PresentRefreshCount])
                } else {
                    None
                };
                Ok(Reply::Presented(Report {
                    status,
                    statistics,
                    profile: profile.then(|| Profile {
                        times: gpu.profile(true).0,
                        shared_wait_ns,
                    }),
                }))
            }
        }
    }
}

pub(in crate::player::isolation) fn serve(io: &mut Pipe) -> Result<()> {
    let config = match io.recv::<Start>()? {
        Start::Describe(module) => {
            return io.send(
                &open(&module)
                    .map(|provider| provider.capabilities())
                    .map_err(Failure::from),
            );
        }
        Start::Open(config) => *config,
        Start::Offline(task) => {
            return io.send(
                &task
                    .run()
                    .map_err(|e| format!("{e:#}").chars().take(2048).collect::<String>()),
            );
        }
    };
    let mut engine = match Engine::new(config) {
        Ok(engine) => engine,
        Err(error) => return io.send(&Result::<[u32; 2], _>::Err(Failure::from(error))),
    };
    io.send(&Result::<_, Failure>::Ok(engine.size()))?;
    while let Ok(command) = io.recv::<Command>() {
        io.send(&engine.handle(command).map_err(Failure::from))?;
    }
    Ok(())
}
