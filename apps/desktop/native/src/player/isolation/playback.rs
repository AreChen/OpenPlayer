//! The player owns presentation, plugin state and the authorized file names.
//! The worker owns libmpv, including the demuxer, decoder and D3D11 interop.
//! One keyed texture is reused for SDR, HDR or the input to the GPU stack.
use anyhow::{Context, Result, anyhow, ensure};
use openplayer_backend_mpv::{
    Mpv,
    isolated::{Message, Server},
};
use openplayer_isolation::{Pipe, Role, Signal, Subscription, Worker};
use openplayer_renderer::{FrameInfo, RenderContext, create_device, shared::SharedTexture};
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
struct Start {
    adapter: Option<u32>,
    direct: bool,
    viewport: bool,
    software: bool,
    notify: usize,
}

#[derive(Serialize, Deserialize)]
enum Render {
    Update,
    Info,
    Draw(Option<usize>),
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

struct Decoder {
    render: RenderContext,
    server: Server,
    shared: Option<SharedTexture>,
    device: ID3D11Device,
    reclaim: Reclamation,
}

impl Decoder {
    fn new(start: Start) -> Result<Self> {
        // SAFETY: a newly duplicated notification handle is consumed once.
        let signal = unsafe { Signal::receive(start.notify) };
        let mpv = Arc::new(if start.viewport {
            openplayer_backend_mpv::create_viewport(false)?
        } else {
            openplayer_backend_mpv::create_local_worker(start.direct)?
        });
        let server = Server::new(mpv.clone())?;
        let (device, _) = create_device(start.adapter)?;
        let render = RenderContext::new_worker(mpv, &device, signal)?;
        Ok(Self {
            render,
            server,
            shared: None,
            device,
            reclaim: Reclamation::default(),
        })
    }

    fn execute(&mut self, request: Render) -> Result<Reply> {
        match request {
            Render::Update if !self.render.updated() => return Ok(Reply::Idle),
            Render::Update | Render::Info => {
                let info = self.render.next_frame()?;
                let elapsed = self.render.frame_lateness(info.target_time);
                return Ok(Reply::Frame(info, elapsed.as_nanos() as u64));
            }
            Render::Draw(handle) => {
                if let Some(handle) = handle {
                    // SAFETY: only the broker sends graphics handles. Each new
                    // handle is consumed by the first draw after resize.
                    self.shared = Some(unsafe { SharedTexture::receive(&self.device, handle) }?);
                    self.reclaim.changed();
                }
                self.shared
                    .as_ref()
                    .context("missing playback target")?
                    .produce(|texture| self.render.draw(texture))?;
            }
            Render::Skip => self.render.skip_frame()?,
            Render::Present => self.render.report_swap(),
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
        if let Ok(dxgi) = self.device.cast::<IDXGIDevice3>()
            && let Ok(context) = unsafe { self.device.GetImmediateContext() }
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
        adapter: None,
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
    let decoder = Decoder::new(start);
    io.send(&decoder.as_ref().map(|_| ()).map_err(|e| format!("{e:#}")))?;
    let mut decoder = decoder?;
    while let Ok(message) = io.recv::<Message<Render>>() {
        match message {
            Message::Control(request) => {
                let events = decoder.server.dispatch_with_events(request, io)?;
                if decoder.shared.is_some() {
                    decoder.reclaim.observe(&events);
                }
            }
            // Notifications are ordered with the next draw but have no reply.
            Message::Render(request @ (Render::Present | Render::Idle)) => {
                decoder.execute(request)?;
            }
            Message::Render(request) => {
                let drew = matches!(request, Render::Draw(_));
                let reply = decoder.execute(request).map_err(|e| format!("{e:#}"));
                io.send(&reply)?;
                if drew && reply.is_ok() {
                    decoder.release_unused_buffers(false);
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
    worker: Arc<Worker>,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    shared: RefCell<Option<SharedTexture>>,
    effect_target: Cell<Option<u64>>,
    frame: Cell<Option<(FrameInfo, Instant, Duration)>>,
    dirty: Arc<AtomicBool>,
    _notice: Subscription,
}

impl Remote {
    fn notify(&self, notification: Render) {
        debug_assert!(matches!(notification, Render::Idle | Render::Present));
        let _ = self.worker.with_pipe(Duration::from_secs(5), |io| {
            io.send(&Message::Render(notification))
        });
    }

    fn request(&self, request: Render) -> Result<Reply> {
        self.worker
            .request::<Result<Reply, String>>(&Message::Render(request))?
            .map_err(|e| anyhow!("D3D11 media worker: {e}"))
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
            *shared = Some(resource);
            Some(child)
        } else {
            None
        };
        let result = self.request(Render::Draw(new)).and_then(|_| {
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
    pub(in crate::player) fn start(
        adapter: Option<u32>,
        direct: bool,
        viewport: bool,
    ) -> Result<Ready> {
        let worker = Arc::new(Worker::start(Role::Playback, cfg!(test))?);
        let (tx, rx) = mpsc::channel(1);
        let dirty = Arc::new(AtomicBool::new(true));
        let notify_dirty = dirty.clone();
        let (notice, notify) = Subscription::new(&worker.process, move || {
            notify_dirty.store(true, Ordering::Release);
            let _ = tx.try_send(());
        })?;
        let (device, context) = worker.with_pipe(Duration::from_secs(12), |pipe| {
            pipe.send(&Start {
                adapter,
                direct,
                viewport,
                notify,
                software: false,
            })?;
            // The child initializes its D3D11 device and libmpv while the
            // broker initializes the display device on the same adapter.
            let host = create_device(adapter)?;
            pipe.recv::<Result<(), String>>()?
                .map_err(|e| anyhow!("create playback worker: {e}"))?;
            Ok(host)
        })?;
        ensure!(worker.process.running(), "playback worker exited");
        let mpv = Arc::new(Mpv::remote(worker.clone()));
        let renderer = Self::Worker(Box::new(Remote {
            worker,
            device: device.clone(),
            context: context.clone(),
            shared: RefCell::default(),
            effect_target: Cell::default(),
            frame: Cell::new(None),
            dirty,
            _notice: notice,
        }));
        Ok(Ready {
            device,
            context,
            mpv,
            render: renderer,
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
                    Some(target.share(&remote.worker.process)?)
                } else {
                    None
                };
                remote.request(Render::Draw(next))?;
                remote.effect_target.set(Some(target.id()));
                Ok(())
            }
        }
    }

    pub(in crate::player) fn updated(&self) -> bool {
        match self {
            Self::Local(renderer) => renderer.updated(),
            Self::Worker(remote) => {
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
        adapter: None,
        direct: false,
        viewport: true,
        notify,
        software: true,
    }
}
