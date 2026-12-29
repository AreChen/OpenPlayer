//! Windows media broker. Each process starts before GPUI and before the
//! single-instance, storage, extension and control services are initialized.
pub(super) use openplayer_backend_mpv::isolated::input;
pub(super) mod effects;
pub(super) mod export;
pub(super) mod playback;
pub(super) mod preview;
pub(super) mod software;

use anyhow::Result;
use openplayer_isolation::{Pipe, Role};

pub(super) fn serve() -> Result<()> {
    let (role, mut io) = Pipe::accept()?;
    match role {
        Role::Preview => preview::serve(&mut io),
        Role::Playback => playback::serve(&mut io),
        Role::Export => export::serve(&mut io),
        Role::Effects => effects::serve(&mut io),
    }
}

#[test]
#[ignore = "IPC entry point for an AppContainer spawned by a Windows test"]
fn worker_entry() {
    serve().unwrap();
}
