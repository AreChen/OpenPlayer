//! Local plugin viewports keep their decoder isolated even when the GPU
//! device is unavailable. Pixel dimensions are always chosen by the host.
use anyhow::{Result, ensure};
use openplayer_backend_mpv::{
    Mpv,
    isolated::{Message, Server},
};
use openplayer_isolation::{Pipe, Role, Signal, Subscription, Worker};
use openplayer_renderer::SoftwareRenderer as Direct;
use std::{
    io::{Read, Write},
    sync::Arc,
    time::Duration,
};
use tokio::sync::mpsc::{self, Receiver};

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub(in crate::player) mod apple;
#[cfg(all(test, target_os = "macos"))]
mod macos_tests;

pub(in crate::player) enum SoftwareRenderer {
    Direct(Direct),
    Worker(Arc<Worker>, Subscription),
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    Gpu(Arc<Worker>, Subscription, apple::Host),
}

impl SoftwareRenderer {
    pub(in crate::player) fn new(mpv: Arc<Mpv>) -> Result<(Self, Receiver<()>)> {
        #[cfg(target_os = "macos")]
        if let Some(worker) = mpv.worker() {
            return Self::connect(worker, true);
        }
        let (direct, rx) = Direct::new(mpv)?;
        Ok((Self::Direct(direct), rx))
    }
    pub(in crate::player) fn isolated() -> Result<(Arc<Mpv>, Self, Receiver<()>)> {
        let worker = Arc::new(Worker::start(Role::Playback, cfg!(test))?);
        let (renderer, rx) = Self::connect(worker.clone(), false)?;
        Ok((Arc::new(Mpv::remote(worker)), renderer, rx))
    }
    fn connect(worker: Arc<Worker>, _main: bool) -> Result<(Self, Receiver<()>)> {
        let (tx, rx) = mpsc::channel(1);
        let (notice, handle) = Subscription::new(&worker.process, move || {
            let _ = tx.try_send(());
        })?;
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        if _main {
            let renderer = match apple::connect(&worker, handle)? {
                Some(host) => Self::Gpu(worker, notice, host),
                None => Self::Worker(worker, notice),
            };
            return Ok((renderer, rx));
        }
        #[cfg(target_os = "macos")]
        worker.request::<()>(&(handle, _main))?;
        #[cfg(windows)]
        worker.request::<()>(&super::playback::software_init(handle))?;
        Ok((Self::Worker(worker, notice), rx))
    }

    pub(in crate::player) fn draw(&mut self, width: u32, height: u32) -> Result<Option<Vec<u8>>> {
        match self {
            Self::Direct(renderer) => renderer.draw(width, height),
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            Self::Gpu(worker, _keep_alive, host) => host.draw(worker, width, height),
            Self::Worker(worker, _keep_alive) => {
                ensure!(
                    width <= 16384 && height <= 16384 && width * height <= 128 * 1024 * 1024,
                    "viewport too large"
                );
                worker.with_pipe(Duration::from_secs(5), |io| {
                    io.send(&Message::Render((width, height)))?;
                    if !io.recv::<bool>()? {
                        return Ok(None);
                    }
                    let mut pixels = vec![0; (width * height * 4) as usize];
                    io.input.read_exact(&mut pixels)?;
                    Ok(Some(pixels))
                })
            }
        }
    }
    pub(in crate::player) fn report_swap(&self) {
        if let Self::Direct(render) = self {
            render.report_swap();
        }
    }
}

pub(super) fn serve(
    io: &mut Pipe,
    handle: usize,
    #[cfg(target_os = "macos")] main: bool,
) -> Result<()> {
    #[cfg(all(test, target_os = "macos"))]
    if handle == 0 {
        let mpv = Mpv::with_initializer(|init| {
            init.set_option("vo", "null")?;
            init.set_option("ao", "null")?;
            init.set_option("sub-auto", "no")?;
            init.set_option("keep-open", true)
        })?;
        let mut server = Server::new(Arc::new(mpv))?;
        io.send(&())?;
        while let Ok(Message::Control(request)) = io.recv::<Message<()>>() {
            server.dispatch(request, io)?;
        }
        return Ok(());
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    if main
        && let Some(name) = io.recv::<Option<String>>()?
        && apple::serve(io, handle, name)?
    {
        return Ok(());
    }
    #[cfg(windows)]
    let mpv = Arc::new(openplayer_backend_mpv::create_viewport(false)?);
    #[cfg(target_os = "macos")]
    let mpv = Arc::new(if main {
        openplayer_backend_mpv::create_local_worker(false)?
    } else {
        openplayer_backend_mpv::create_viewport(false)?
    });
    mpv.set_property("video-rotate", "no")?;
    let _ = mpv.set_property("sws-allow-zimg", false);
    let mut server = Server::new(mpv.clone())?;
    #[cfg(windows)]
    let (mut render, mut updates) = Direct::new(mpv)?;
    // A synchronous property request can wait for mpv's first frame while
    // holding the control pipe. Service render callbacks independently in
    // the child. This mpv is local, so the renderer never reconnects to IPC.
    #[cfg(target_os = "macos")]
    let (mut render, mut updates) = crate::player::video::SoftwareRenderer::new(mpv.clone())?;
    #[cfg(target_os = "macos")]
    let mut scaler = main.then(super::scaler::PlaybackScaler::default);
    // SAFETY: one newly transferred notification event, owned by the worker.
    #[cfg(windows)]
    let signal = unsafe { Signal::receive(handle) };
    #[cfg(target_os = "macos")]
    let signal = Signal::receive(handle)?;
    std::thread::Builder::new()
        .name("viewport-notify".into())
        .spawn(move || {
            while updates.blocking_recv().is_some() {
                signal.wake()
            }
        })?;
    io.send(&())?;
    while let Ok(request) = io.recv::<Message<(u32, u32)>>() {
        match request {
            #[cfg(windows)]
            Message::Control(request) => server.dispatch(request, io)?,
            #[cfg(target_os = "macos")]
            Message::Control(request) => {
                let events = server.dispatch_with_events(request, io)?;
                if let Some(scaler) = &mut scaler {
                    scaler.observe(&mpv, &events);
                }
            }
            Message::Render((width, height)) => {
                #[cfg(target_os = "macos")]
                if let Some(scaler) = &mut scaler {
                    scaler.resize(&mpv, (width, height));
                }
                let frame = render.draw(width, height)?;
                #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
                let frame = frame.map(|pixels| match pixels {
                    apple::Pixels::Memory(bytes) => bytes,
                    apple::Pixels::Surface(_) => unreachable!("worker local renderer"),
                });
                io.send(&frame.is_some())?;
                if let Some(bytes) = frame {
                    io.output.write_all(&bytes)?;
                    #[cfg(windows)]
                    render.report_swap();
                }
            }
        }
    }
    Ok(())
}
