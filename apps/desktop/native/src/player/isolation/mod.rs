//! Media broker. Each process starts before GPUI and before the
//! single-instance, storage, extension and control services are initialized.
pub(super) use openplayer_backend_mpv::isolated::input;
#[cfg(windows)]
pub(super) mod effects;
#[cfg(windows)]
pub(super) mod export;
#[cfg(windows)]
pub(super) mod playback;
#[cfg(target_os = "linux")]
#[path = "linux.rs"]
pub(super) mod playback;
pub(super) mod preview;
#[cfg(windows)]
pub(super) mod software;

use anyhow::Result;
use openplayer_isolation::{Pipe, Role};

pub(super) fn serve() -> Result<()> {
    let (role, mut io) = Pipe::accept()?;
    match role {
        Role::Preview => preview::serve(&mut io),
        Role::Playback => playback::serve(&mut io),
        #[cfg(windows)]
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
