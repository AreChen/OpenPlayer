//! The desktop owns the display. A local media worker only needs a decoder,
//! an audio endpoint and a bounded, host-sized software video surface.
use anyhow::{Context, Result, ensure};
use openplayer_backend_mpv::{
    Mpv,
    isolated::{Message, Server},
};
use openplayer_isolation::{Pipe, Role, Signal, Subscription, Worker};
use openplayer_renderer::SoftwareRenderer as Direct;
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    os::{
        fd::{AsFd, FromRawFd},
        unix::fs::FileExt,
    },
    sync::Arc,
};
use tokio::sync::mpsc::{self, Receiver};

#[derive(Serialize, Deserialize)]
enum Start {
    Playback(usize),
    Viewport(usize),
    #[cfg(test)]
    Headless,
}

#[derive(Serialize, Deserialize)]
struct Draw {
    width: u32,
    height: u32,
    surface: Option<usize>,
}

pub(in crate::player) fn start() -> Result<Arc<Mpv>> {
    let worker = Arc::new(Worker::start(Role::Playback, cfg!(test))?);
    Ok(Arc::new(Mpv::remote(worker)))
}

pub(in crate::player) enum SoftwareRenderer {
    Local(Direct),
    Remote {
        worker: Arc<Worker>,
        _updates: Subscription,
        surface: Option<(File, usize)>,
    },
}

impl SoftwareRenderer {
    pub(in crate::player) fn new(mpv: Arc<Mpv>) -> Result<(Self, Receiver<()>)> {
        if let Some(worker) = mpv.worker() {
            return Self::connect(worker, Start::Playback)
                .context(crate::player::video::WorkerUnavailable);
        }
        let (render, updates) = Direct::new(mpv)?;
        Ok((Self::Local(render), updates))
    }

    pub(in crate::player) fn isolated() -> Result<(Arc<Mpv>, Self, Receiver<()>)> {
        let worker = Arc::new(Worker::start(Role::Playback, cfg!(test))?);
        let (render, updates) = Self::connect(worker.clone(), Start::Viewport)?;
        Ok((Arc::new(Mpv::remote(worker)), render, updates))
    }

    fn connect(worker: Arc<Worker>, init: fn(usize) -> Start) -> Result<(Self, Receiver<()>)> {
        let (tx, rx) = mpsc::channel(1);
        let (notice, handle) = Subscription::new(&worker.process, move || {
            let _ = tx.try_send(());
        })?;
        worker.request::<()>(&init(handle))?;
        Ok((
            Self::Remote {
                worker,
                _updates: notice,
                surface: None,
            },
            rx,
        ))
    }

    pub(in crate::player) fn draw(&mut self, width: u32, height: u32) -> Result<Option<Vec<u8>>> {
        match self {
            Self::Local(renderer) => renderer.draw(width, height),
            Self::Remote {
                worker, surface, ..
            } => {
                ensure!(
                    width <= 16384 && height <= 16384 && width * height <= 128 * 1024 * 1024,
                    "video surface too large"
                );
                let size = (width * height * 4) as usize;
                let mut request = Draw {
                    width,
                    height,
                    surface: None,
                };
                if size > 0
                    && surface
                        .as_ref()
                        .is_none_or(|(_, capacity)| *capacity < size)
                {
                    // Reuse across smaller sizes. Only grant a new fd on growth.
                    let file = surface_file(size)?;
                    request.surface = Some(worker.process.duplicate_fd(file.as_fd())?);
                    *surface = Some((file, size));
                }
                if !worker.request::<bool>(&Message::Render(request))? {
                    return Ok(None);
                }
                ensure!(size > 0, "unexpected empty video frame");
                let mut pixels = vec![0; size];
                // Never borrow bytes that another process can mutate as a Rust slice.
                surface
                    .as_ref()
                    .context("missing video surface")?
                    .0
                    .read_exact_at(&mut pixels, 0)?;
                Ok(Some(pixels))
            }
        }
    }

    pub(in crate::player) fn report_swap(&self) {
        if let Self::Local(render) = self {
            render.report_swap();
        }
    }
}

fn surface_file(bytes: usize) -> Result<File> {
    // SAFETY: fixed NUL-terminated name. Own the newly created fd exactly once.
    let fd = unsafe {
        libc::memfd_create(
            c"openplayer-frame".as_ptr(),
            libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING,
        )
    };
    if fd < 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let file = unsafe { File::from_raw_fd(fd) };
    file.set_len(bytes as u64)?;
    let seals = libc::F_SEAL_SHRINK | libc::F_SEAL_GROW | libc::F_SEAL_SEAL;
    // SAFETY: fd is live and F_ADD_SEALS takes a bitmask.
    if unsafe { libc::fcntl(fd, libc::F_ADD_SEALS, seals) } < 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(file)
}

pub(super) fn serve(io: &mut Pipe) -> Result<()> {
    let (handle, mpv) = match io.recv()? {
        Start::Playback(handle) => (handle, openplayer_backend_mpv::create_local_worker(false)?),
        Start::Viewport(handle) => {
            let mpv = openplayer_backend_mpv::create_viewport(false)?;
            mpv.set_property("video-rotate", "no")?;
            let _ = mpv.set_property("sws-allow-zimg", false);
            (handle, mpv)
        }
        #[cfg(test)]
        Start::Headless => return serve_headless(io),
    };
    let signal = Signal::receive(handle)?;
    let mpv = Arc::new(mpv);
    let mut server = Server::new(mpv.clone())?;
    let (mut render, mut updates) = Direct::new(mpv)?;
    std::thread::Builder::new()
        .name("render-notify".into())
        .spawn(move || {
            while updates.blocking_recv().is_some() {
                signal.wake();
            }
        })?;
    let mut output = None;
    io.send(&())?;
    while let Ok(message) = io.recv::<Message<Draw>>() {
        match message {
            Message::Control(request) => server.dispatch(request, io)?,
            Message::Render(Draw {
                width,
                height,
                surface,
            }) => {
                if let Some(ticket) = surface {
                    let file = File::from(openplayer_isolation::receive_fd(ticket)?);
                    // SAFETY: the broker seals the frame size before sending
                    // this fd. This worker is its sole writer. The host only
                    // reads a copy after receiving the completion message.
                    output = Some(unsafe { memmap2::MmapMut::map_mut(&file)? });
                }
                let frame =
                    render.draw_into(width, height, output.as_deref_mut().unwrap_or_default())?;
                if frame {
                    render.report_swap();
                }
                io.send(&frame)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
pub(in crate::player) fn headless_worker() -> Result<(Mpv, Arc<Worker>)> {
    let worker = Arc::new(Worker::start(Role::Playback, true)?);
    worker.request::<()>(&Start::Headless)?;
    Ok((Mpv::remote(worker.clone()), worker))
}

#[cfg(test)]
pub(in crate::player) fn headless() -> Result<Mpv> {
    Ok(headless_worker()?.0)
}

#[cfg(test)]
fn serve_headless(io: &mut Pipe) -> Result<()> {
    let mpv = Mpv::with_initializer(|init| {
        init.set_option("vo", "null")?;
        init.set_option("ao", "null")?;
        init.set_option("sub-auto", "no")?;
        init.set_option("keep-open", true)
    })?;
    let mut server = Server::new(Arc::new(mpv))?;
    io.send(&())?;
    while let Ok(Message::Control(request)) = io.recv::<Message<Draw>>() {
        server.dispatch(request, io)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use openplayer_isolation::{AccessMode, access_mode};
    use std::time::{Duration, Instant};

    fn center_blue(frame: &[u8], width: u32, height: u32) -> u8 {
        assert_eq!(frame.len(), (width * height * 4) as usize);
        let center = ((height / 2 * width + width / 2) * 4) as usize;
        assert_eq!(frame[center + 3], 255);
        frame[center]
    }

    fn wait_for_frame(
        renderer: &mut SoftwareRenderer,
        updates: &mut Receiver<()>,
        expected: std::ops::RangeInclusive<u8>,
    ) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut last = None;
        while Instant::now() < deadline {
            if updates.try_recv().is_ok()
                && let Some(frame) = renderer.draw(64, 48)?
            {
                let blue = center_blue(&frame, 64, 48);
                if expected.contains(&blue) {
                    return Ok(());
                }
                last = Some(blue);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        anyhow::bail!("timed out waiting for a frame in {expected:?}, last sample {last:?}")
    }

    #[test]
    #[ignore = "requires OPENPLAYER_TEST_BWRAP=1, bubblewrap and user namespaces"]
    fn sandboxed_playback_resizes_and_seeks_while_paused() -> Result<()> {
        ensure!(
            std::env::var_os("OPENPLAYER_TEST_BWRAP").as_deref() == Some(std::ffi::OsStr::new("1")),
            "set OPENPLAYER_TEST_BWRAP=1 to exercise the real sandbox"
        );
        assert_eq!(access_mode(), AccessMode::Sandbox);
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("授权 video.y4m");
        let mut video = b"YUV4MPEG2 W64 H48 F10:1 Ip A1:1 C420jpeg\n".to_vec();
        for i in 0..40 {
            video.extend_from_slice(b"FRAME\n");
            video.extend([if i < 20 { 200 } else { 64 }; 64 * 48]);
            video.extend([128; 64 * 48 / 2]);
        }
        std::fs::write(&path, video)?;

        let mpv = start()?;
        assert!(mpv.isolated());
        let (mut renderer, mut updates) = SoftwareRenderer::new(mpv.clone())?;
        mpv.set_property("pause", true)?;
        mpv.command(
            "loadfile",
            &[path.to_str().context("non-UTF8 test path")?, "replace"],
        )?;
        // The broker granted an open fd. No later operation needs the host path.
        std::fs::remove_file(path)?;
        wait_for_frame(&mut renderer, &mut updates, 160..=255)?;

        // No playback tick is needed to redraw at a new size. Exercise both
        // larger surface grants and smaller views of a previously granted fd.
        for (width, height) in [(328, 246), (128, 96), (512, 384), (64, 48)] {
            let frame = renderer
                .draw(width, height)?
                .context("missing resized frame")?;
            assert!(center_blue(&frame, width, height) >= 160);
        }
        assert!(mpv.get_property::<bool>("pause")?);
        mpv.command("seek", &["2.5", "absolute+exact"])?;
        wait_for_frame(&mut renderer, &mut updates, 24..=100)?;
        assert!(mpv.get_property::<bool>("pause")?);
        Ok(())
    }
}
