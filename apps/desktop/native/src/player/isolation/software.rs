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

pub(in crate::player) enum SoftwareRenderer {
    Direct(Direct),
    Worker(Arc<Worker>, Subscription),
}

impl SoftwareRenderer {
    pub(in crate::player) fn new(mpv: Arc<Mpv>) -> Result<(Self, Receiver<()>)> {
        let (direct, rx) = Direct::new(mpv)?;
        Ok((Self::Direct(direct), rx))
    }
    pub(in crate::player) fn isolated() -> Result<(Arc<Mpv>, Self, Receiver<()>)> {
        let worker = Arc::new(Worker::start(Role::Playback, cfg!(test))?);
        let (tx, rx) = mpsc::channel(1);
        let (notice, handle) = Subscription::new(&worker.process, move || {
            let _ = tx.try_send(());
        })?;
        worker.request::<()>(&super::playback::software_init(handle))?;
        Ok((
            Arc::new(Mpv::remote(worker.clone())),
            Self::Worker(worker, notice),
            rx,
        ))
    }

    pub(in crate::player) fn draw(&mut self, width: u32, height: u32) -> Result<Option<Vec<u8>>> {
        match self {
            Self::Direct(renderer) => renderer.draw(width, height),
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

pub(super) fn serve(io: &mut Pipe, handle: usize) -> Result<()> {
    let mpv = Arc::new(openplayer_backend_mpv::create_viewport(false)?);
    mpv.set_property("video-rotate", "no")?;
    let _ = mpv.set_property("sws-allow-zimg", false);
    let mut server = Server::new(mpv.clone())?;
    let (mut render, mut updates) = Direct::new(mpv)?;
    // SAFETY: one newly transferred notification event, owned by the worker.
    let signal = unsafe { Signal::receive(handle) };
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
            Message::Control(request) => server.dispatch(request, io)?,
            Message::Render((width, height)) => {
                let frame = render.draw(width, height)?;
                io.send(&frame.is_some())?;
                if let Some(bytes) = frame {
                    io.output.write_all(&bytes)?;
                    render.report_swap()
                }
            }
        }
    }
    Ok(())
}
