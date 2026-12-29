//! Media broker. Each process starts before GPUI and before the
//! single-instance, storage, extension and control services are initialized.
pub(super) use openplayer_backend_mpv::isolated::input;
#[cfg(windows)]
pub(super) mod effects;
#[cfg(any(windows, target_os = "macos"))]
pub(super) mod export;
#[cfg(windows)]
pub(super) mod playback;
#[cfg(target_os = "linux")]
#[path = "linux.rs"]
pub(super) mod playback;
#[cfg(target_os = "macos")]
pub(super) mod playback {
    use super::*;
    use openplayer_backend_mpv::Mpv;
    use openplayer_isolation::Worker;
    use std::sync::Arc;

    pub(in crate::player) fn start() -> Result<Arc<Mpv>> {
        let worker = Worker::start(Role::Playback, cfg!(test))?;
        Ok(Arc::new(Mpv::remote(Arc::new(worker))))
    }

    #[cfg(test)]
    pub(in crate::player) fn headless_worker() -> Result<(Mpv, Arc<Worker>)> {
        let worker = Arc::new(Worker::start(Role::Playback, true)?);
        worker.request::<()>(&(0usize, true))?;
        Ok((Mpv::remote(worker.clone()), worker))
    }
    #[cfg(test)]
    pub(in crate::player) fn headless() -> Result<Mpv> {
        Ok(headless_worker()?.0)
    }
}
pub(super) mod preview;
#[cfg(any(windows, target_os = "macos"))]
pub(super) mod software;

use anyhow::Result;
use openplayer_isolation::{Pipe, Role};

pub(super) fn serve() -> Result<()> {
    let (role, mut io) = Pipe::accept()?;
    match role {
        Role::Preview => preview::serve(&mut io),
        #[cfg(not(target_os = "macos"))]
        Role::Playback => playback::serve(&mut io),
        #[cfg(target_os = "macos")]
        Role::Playback => {
            let (handle, main) = io.recv()?;
            software::serve(&mut io, handle, main)
        }
        #[cfg(any(windows, target_os = "macos"))]
        Role::Export => export::serve(&mut io),
        #[cfg(windows)]
        Role::Effects => effects::serve(&mut io),
    }
}

#[test]
#[ignore = "IPC entry point for a media worker spawned by a test"]
fn worker_entry() {
    serve().unwrap();
}
