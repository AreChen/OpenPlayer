//! The player owns presentation, plugin state and the authorized file names.
//! The worker owns libmpv, including the demuxer, decoder and D3D11 interop.
//! One keyed texture is reused for SDR, HDR or the input to the GPU stack.
use anyhow::{Context, Result, anyhow, ensure};
use openplayer_backend_mpv::{
    Mpv,
    isolated::{Message, Server},
};
use openplayer_isolation::{Pipe, Role, Signal, Subscription, Worker};
use openplayer_renderer::{
    FrameInfo, RenderContext, create_device,
    shared::SharedTexture,
    win32::{AdapterLuid, Backend, TextureGrant, WorkerRenderer},
};
use serde::{Deserialize, Serialize};
use std::{
    cell::{Cell, RefCell},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::mpsc::{self, Receiver};
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D};
use windows::{Win32::Graphics::Dxgi::IDXGIDevice3, core::Interface};

mod reclamation;
use reclamation::Reclamation;

#[derive(Serialize, Deserialize)]
enum Device {
    D3d11(Option<u32>),
    Vulkan(AdapterLuid),
}

#[derive(Serialize, Deserialize)]
struct Start {
    device: Device,
    direct: bool,
    viewport: bool,
    software: bool,
    notify: usize,
}

#[derive(Serialize, Deserialize)]
enum Render {
    Update,
    Info,
    Draw(Option<TextureGrant>),
    Skip,
    Present,
    Idle,
}

#[derive(Serialize, Deserialize)]
enum Reply {
    Done,
    Frame(FrameInfo, u64),
    Idle,
}

mod vulkan;
use vulkan::VulkanThread;

enum Output {
    Direct(Box<Surface>),
    Vulkan(VulkanThread),
}

impl Output {
    fn new(start: Start) -> Result<(Self, Server)> {
        // SAFETY: a newly duplicated notification handle is consumed once.
        let signal = unsafe { Signal::receive(start.notify) };
        let mpv = Arc::new(if start.viewport {
            openplayer_backend_mpv::create_viewport(false)?
        } else {
            openplayer_backend_mpv::create_local_worker(
                start.direct && matches!(start.device, Device::D3d11(_)),
            )?
        });
        let server = Server::new(mpv.clone())?;
        let output = match start.device {
            Device::D3d11(adapter) => {
                let (device, _) = create_device(adapter)?;
                let render = WorkerRenderer::d3d11(mpv, device, signal)?;
                Self::Direct(Box::new(Surface::new(render)))
            }
            Device::Vulkan(adapter) => Self::Vulkan(VulkanThread::start(mpv, adapter, signal)?),
        };
        Ok((output, server))
    }

    fn execute(&mut self, request: Render) -> Result<Reply> {
        match self {
            Self::Direct(surface) => surface.execute(request),
            Self::Vulkan(thread) => thread.execute(request),
        }
    }
}

struct Surface {
    render: WorkerRenderer,
    reclaim: Reclamation,
}

impl Surface {
    fn new(render: WorkerRenderer) -> Self {
        Self {
            render,
            reclaim: Reclamation::default(),
        }
    }

    fn execute(&mut self, request: Render) -> Result<Reply> {
        match request {
            Render::Update if !self.render.context.updated() => return Ok(Reply::Idle),
            Render::Update | Render::Info => {
                let info = self.render.context.next_frame()?;
                let elapsed = self.render.context.frame_lateness(info.target_time);
                return Ok(Reply::Frame(info, elapsed.as_nanos() as u64));
            }
            Render::Draw(grant) => {
                if grant.is_some() {
                    self.reclaim.changed();
                }
                // SAFETY: only the broker sends texture grants. Each new handle
                // is consumed by this call, including on failure.
                unsafe { self.render.draw(grant) }?;
            }
            Render::Skip => self.render.context.skip_frame()?,
            Render::Present => self.render.context.report_swap(),
            Render::Idle => self.release_unused_buffers(true),
        }
        Ok(Reply::Done)
    }

    fn release_unused_buffers(&mut self, idle: bool) {
        if !self.reclaim.due(idle) {
            return;
        }
        // Only touch the decoder's own device on its render thread, outside
        // mpv_render_context_render and after releasing the keyed mutex. The
        // broker can already display this frame while the driver frees caches.
        if let Some(device) = self.render.active_d3d11_device()
            && let Ok(dxgi) = device.cast::<IDXGIDevice3>()
            && let Ok(context) = unsafe { device.GetImmediateContext() }
        {
            unsafe {
                context.ClearState();
                context.Flush();
                dxgi.Trim();
            }
        }
    }
}

#[cfg(test)]
pub(in crate::player) fn headless() -> Result<Mpv> {
    Ok(headless_worker()?.0)
}

#[cfg(test)]
pub(in crate::player) fn headless_worker() -> Result<(Mpv, Arc<Worker>)> {
    let worker = Arc::new(Worker::start(Role::Playback, true)?);
    worker.request::<()>(&Start {
        device: Device::D3d11(None),
        direct: false,
        viewport: false,
        software: false,
        notify: 0,
    })?;
    Ok((Mpv::remote(worker.clone()), worker))
}

pub(super) fn serve(io: &mut Pipe) -> Result<()> {
    let start: Start = io.recv()?;
    #[cfg(test)]
    if start.notify == 0 {
        let mpv = Mpv::with_initializer(|init| {
            init.set_option("vo", "null")?;
            init.set_option("ao", "null")?;
            init.set_option("sub-auto", "no")?;
            init.set_option("keep-open", true)
        })?;
        let mut server = Server::new(Arc::new(mpv))?;
        io.send(&())?;
        while let Ok(Message::Control(request)) = io.recv::<Message<Render>>() {
            server.dispatch(request, io)?;
        }
        return Ok(());
    }
    if start.software {
        return super::software::serve(io, start.notify);
    }
    let output = Output::new(start);
    io.send(&output.as_ref().map(|_| ()).map_err(|e| format!("{e:#}")))?;
    let (mut decoder, mut server) = output?;
    while let Ok(message) = io.recv::<Message<Render>>() {
        match message {
            Message::Control(request) => match &mut decoder {
                Output::Vulkan(_) => server.dispatch(request.with_windows_vulkan(), io)?,
                Output::Direct(surface) => {
                    let events = server.dispatch_with_events(request, io)?;
                    if surface.render.active_d3d11_device().is_some() {
                        surface.reclaim.observe(&events);
                    }
                }
            },
            // Notifications are ordered with the next draw but have no reply.
            Message::Render(request @ (Render::Present | Render::Idle)) => {
                decoder.execute(request)?;
            }
            Message::Render(request) => {
                let drew = matches!(request, Render::Draw(_));
                let reply = decoder.execute(request).map_err(|e| format!("{e:#}"));
                io.send(&reply)?;
                if drew
                    && reply.is_ok()
                    && let Output::Direct(surface) = &mut decoder
                {
                    surface.release_unused_buffers(false);
                }
            }
        }
    }
    Ok(())
}

pub(in crate::player) enum Renderer {
    Local(RenderContext),
    Worker(Box<Remote>),
}

pub(in crate::player) struct Remote {
    backend: Backend,
    worker: Arc<Worker>,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    shared: RefCell<Option<SharedTexture>>,
    effect_target: Cell<Option<u64>>,
    frame: Cell<Option<(FrameInfo, Instant, Duration)>>,
    primed: Cell<bool>,
    dirty: Arc<AtomicBool>,
    _notice: Subscription,
}

impl Remote {
    fn probe(&self) -> Result<()> {
        use windows::Win32::Graphics::{
            Direct3D11::D3D11_TEXTURE2D_DESC,
            Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R10G10B10A2_UNORM},
        };
        // Exercise import, rendering and release before playing. These tiny
        // SDR and HDR targets never reach the window or effects.
        for format in [DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R10G10B10A2_UNORM] {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: 32,
                Height: 32,
                Format: format,
                ..Default::default()
            };
            let (target, grant) =
                SharedTexture::allocate(&self.device, &self.worker.process, desc)?;
            self.request(Render::Draw(Some(TextureGrant::new(&target, grant))))
                .context("probe Vulkan shared target")?;
            target.consume(|_| Ok(()))?;
        }
        Ok(())
    }

    fn notify(&self, notification: Render) {
        debug_assert!(matches!(notification, Render::Idle | Render::Present));
        let _ = self.worker.with_pipe(Duration::from_secs(5), |io| {
            io.send(&Message::Render(notification))
        });
    }

    fn request(&self, request: Render) -> Result<Reply> {
        self.worker
            .request::<Result<Reply, String>>(&Message::Render(request))?
            .map_err(|e| anyhow!("media worker: {e}"))
    }

    fn poll(&self, query: Render) -> Result<Option<FrameInfo>> {
        if let Reply::Frame(info, age) = self.request(query)? {
            self.frame
                .set(Some((info, Instant::now(), Duration::from_nanos(age))));
            return Ok(Some(info));
        }
        Ok(None)
    }

    fn draw(&self, target: &ID3D11Texture2D, wait: Option<&mut Option<Duration>>) -> Result<()> {
        self.frame.set(None);
        self.effect_target.set(None);
        let mut shared = self.shared.borrow_mut();
        let desc = SharedTexture::describe(target);
        let new = if shared.as_ref().is_none_or(|s| !s.matches(&desc)) {
            let (resource, child) =
                SharedTexture::allocate(&self.device, &self.worker.process, desc)?;
            let grant = TextureGrant::new(&resource, child);
            *shared = Some(resource);
            Some(grant)
        } else {
            None
        };
        let trace_setup = new.is_some() && openplayer_renderer::Cadence::benchmark_enabled();
        if trace_setup {
            openplayer_renderer::Cadence::mark_startup("texture_granted");
        }
        let result = self.request(Render::Draw(new)).and_then(|_| {
            if trace_setup {
                openplayer_renderer::Cadence::mark_startup("worker_drawn");
            }
            let timer = wait.map(|out| (out, Instant::now()));
            shared
                .as_ref()
                .context("missing texture")?
                .consume(|texture| {
                    if let Some((out, start)) = timer {
                        *out = Some(start.elapsed());
                    }
                    unsafe { self.context.CopyResource(target, texture) };
                    Ok(())
                })
        });
        if result.is_err() {
            *shared = None
        }
        result
    }
}

pub(in crate::player) struct Ready {
    pub device: ID3D11Device,
    pub context: ID3D11DeviceContext,
    pub mpv: Arc<Mpv>,
    pub render: Renderer,
    pub updates: Receiver<()>,
}

impl Renderer {
    pub(in crate::player) fn uses_vulkan(&self) -> bool {
        matches!(self, Self::Worker(remote) if remote.backend == Backend::Vulkan)
    }

    pub(in crate::player) fn start(
        adapter: Option<u32>,
        direct: bool,
        viewport: bool,
        preference: Backend,
    ) -> Result<Ready> {
        if !viewport && preference == Backend::Vulkan {
            match Self::start_backend(adapter, direct, false, Backend::Vulkan, false) {
                Ok(ready) => {
                    eprintln!("OpenPlayer: Vulkan renderer ready (shared DXGI texture)");
                    return Ok(ready);
                }
                Err(error) => {
                    eprintln!("OpenPlayer: Vulkan unavailable, retrying D3D11: {error:#}");
                }
            }
        }
        Self::start_backend(adapter, direct, viewport, Backend::D3d11, false)
    }

    pub(in crate::player) fn prepare_d3d11(adapter: Option<u32>) -> Result<Ready> {
        Self::start_backend(adapter, true, false, Backend::D3d11, true)
    }

    // Discard a failed or stalled driver before retrying in a fresh worker.
    // No media has been granted or opened at this point.
    fn start_backend(
        adapter: Option<u32>,
        direct: bool,
        viewport: bool,
        backend: Backend,
        background: bool,
    ) -> Result<Ready> {
        // Only join from prepare-video. A DXGI call can send messages to the
        // UI thread. Synchronous retries and plugin viewports stay inline.
        let pending = if background {
            std::thread::Builder::new()
                .name("video-device".into())
                .spawn(move || {
                    openplayer_renderer::Cadence::mark_startup("device_begin");
                    let device = create_device(adapter)?;
                    openplayer_renderer::Cadence::mark_startup("host_device");
                    Ok::<_, anyhow::Error>(device)
                })
                .ok()
        } else {
            None
        };
        let worker = Arc::new(Worker::start(Role::Playback, cfg!(test))?);
        openplayer_renderer::Cadence::mark_startup("worker_handshake");
        let (tx, rx) = mpsc::channel(1);
        let dirty = Arc::new(AtomicBool::new(true));
        let notify_dirty = dirty.clone();
        let (notice, notify) = Subscription::new(&worker.process, move || {
            notify_dirty.store(true, Ordering::Release);
            let _ = tx.try_send(());
        })?;
        let device = worker.with_pipe(Duration::from_secs(12), |pipe| {
            // Choose Vulkan by the broker's actual LUID, including when the
            // user selected the system default. Only the broker needs D3D11.
            let (device, host) = match backend {
                Backend::D3d11 => (Device::D3d11(adapter), None),
                Backend::Vulkan => {
                    let host = create_device(adapter)?;
                    (Device::Vulkan(AdapterLuid::of(&host.0)?), Some(host))
                }
            };
            pipe.send(&Start {
                device,
                direct,
                viewport,
                notify,
                software: false,
            })?;
            let host = match (host, pending.is_some()) {
                (None, false) => Some(create_device(adapter)?),
                (device, _) => device,
            };
            pipe.recv::<Result<(), String>>()?
                .map_err(|e| anyhow!("create playback worker: {e}"))?;
            openplayer_renderer::Cadence::mark_startup("worker_ready");
            Ok(host)
        })?;
        let (device, context) = match pending {
            Some(task) => task
                .join()
                .map_err(|_| anyhow!("video device thread stopped"))??,
            None => device.context("missing video device")?,
        };
        ensure!(worker.process.running(), "playback worker exited");
        openplayer_renderer::Cadence::mark_startup("decoder_ready");
        let mpv = Arc::new(Mpv::remote(worker.clone()));
        let remote = Box::new(Remote {
            backend,
            worker,
            device: device.clone(),
            context: context.clone(),
            shared: RefCell::default(),
            effect_target: Cell::default(),
            frame: Cell::new(None),
            primed: Cell::new(false),
            dirty,
            _notice: notice,
        });
        if backend == Backend::Vulkan {
            remote.probe()?;
        }
        Ok(Ready {
            device,
            context,
            mpv,
            render: Self::Worker(remote),
            updates: rx,
        })
    }

    /// Bind the exact same texture to the decoder and the effects worker.
    /// After the first frame there is no handle traffic or host GPU blit.
    pub(in crate::player) fn draw_effect(&self, target: &SharedTexture) -> Result<()> {
        match self {
            Self::Local(render) => target.produce(|t| render.draw(t)),
            Self::Worker(remote) => {
                remote.frame.set(None);
                let next = if remote.effect_target.get() != Some(target.id()) {
                    remote.shared.borrow_mut().take();
                    Some(TextureGrant::new(
                        target,
                        target.share(&remote.worker.process)?,
                    ))
                } else {
                    None
                };
                remote.request(Render::Draw(next))?;
                remote.effect_target.set(Some(target.id()));
                Ok(())
            }
        }
    }

    // Only for the initial paused D3D11 handoff. Control and draw requests
    // share a pipe. The core may block a property read until we accept the
    // queued picture. SKIP_RENDERING advances libmpv's current frame without
    // producing pixels. The real draw below still paints that retained frame
    // into the correctly sized, color-managed surface before we resume.
    pub(in crate::player) fn prime(&self, redraw_only: bool) -> Result<bool> {
        let Self::Worker(remote) = self else {
            return Ok(true);
        };
        if remote.backend != Backend::D3d11 || remote.frame.get().is_some() {
            return Ok(true);
        }
        let Some(frame) = remote.poll(Render::Update)? else {
            return Ok(false);
        };
        if !frame.redraw && !frame.new_frame && !frame.repeat {
            self.skip_frame()?;
            return Ok(false);
        }
        if (frame.redraw || (!redraw_only && frame.new_frame))
            && let Err(error) = remote.request(Render::Skip)
        {
            remote.frame.set(None);
            remote.dirty.store(true, Ordering::Release);
            return Err(error);
        }
        remote.primed.set(true);
        Ok(true)
    }

    pub(in crate::player) fn updated(&self) -> bool {
        match self {
            Self::Local(renderer) => renderer.updated(),
            Self::Worker(remote) => {
                if remote.primed.replace(false) && remote.frame.get().is_some() {
                    return true;
                }
                if !remote.dirty.swap(false, Ordering::Acquire) {
                    return false;
                }
                remote.poll(Render::Update).ok().flatten().is_some()
            }
        }
    }
    pub(in crate::player) fn next_frame(&self) -> Result<FrameInfo> {
        match self {
            Self::Local(renderer) => renderer.next_frame(),
            Self::Worker(remote) => {
                if let Some((info, ..)) = remote.frame.get() {
                    return Ok(info);
                }
                remote.poll(Render::Info)?.context("missing next frame")
            }
        }
    }
    pub(in crate::player) fn frame_lateness(&self, time: i64) -> Duration {
        match self {
            Self::Local(renderer) => renderer.frame_lateness(time),
            Self::Worker(remote) => remote
                .frame
                .get()
                .filter(|(f, ..)| time > 0 && f.target_time == time)
                .map_or(Duration::ZERO, |(_, at, age)| {
                    age.saturating_add(at.elapsed())
                }),
        }
    }
    pub(in crate::player) fn skip_frame(&self) -> Result<()> {
        match self {
            Self::Local(renderer) => renderer.skip_frame(),
            Self::Worker(remote) => {
                remote.frame.set(None);
                remote.request(Render::Skip).map(drop)
            }
        }
    }
    pub(in crate::player) fn draw(&self, target: &ID3D11Texture2D) -> Result<()> {
        self.draw_timed(target, None)
    }
    pub(in crate::player) fn draw_timed(
        &self,
        target: &ID3D11Texture2D,
        wait: Option<&mut Option<Duration>>,
    ) -> Result<()> {
        match self {
            Self::Local(renderer) => renderer.draw(target),
            Self::Worker(remote) => remote.draw(target, wait),
        }
    }
    /// One-way, only when the host has finished polling a paused video.
    /// No worker timer or further UI wakeups are needed to retire a seek.
    pub(in crate::player) fn idle(&self) {
        if let Self::Worker(remote) = self {
            remote.notify(Render::Idle);
        }
    }

    pub(in crate::player) fn report_swap(&self) {
        match self {
            Self::Local(renderer) => renderer.report_swap(),
            Self::Worker(remote) => remote.notify(Render::Present),
        }
    }
}

pub(super) fn software_init(notify: usize) -> impl Serialize {
    Start {
        device: Device::D3d11(None),
        direct: false,
        viewport: true,
        notify,
        software: true,
    }
}
