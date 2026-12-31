//! Start the decoder alongside GPUI and file enumeration. A preparation
//! never sees a media path and may be discarded if the user changes source.
use super::{DisplayAdapter, Mpv, Receiver, VideoRenderer, WorkerUnavailable};
use crate::player::{controller::Controller, isolation::playback};
use anyhow::{Context, Result};
use std::sync::Arc;
use tokio::sync::oneshot;

type Core = (Arc<Mpv>, VideoRenderer, Receiver<()>);

// Only the window thread can see GPUI's device. Cold startup may run
// before that window exists. Never delay startup waiting for a hint.
fn display_adapter(_adapter: Option<u32>) -> DisplayAdapter {
    #[cfg(target_os = "linux")]
    return super::dmabuf::display_device();
    #[cfg(not(target_os = "linux"))]
    _adapter
}
pub(in crate::player) type Preparation = oneshot::Receiver<PreparedVideo>;

pub(in crate::player) struct PreparedVideo {
    local: bool,
    core: Result<Core>,
}

impl PreparedVideo {
    pub(in crate::player) fn start(adapter: Option<u32>, local: bool) -> Preparation {
        let adapter = display_adapter(adapter);
        let (ready, result) = oneshot::channel();
        let _ = std::thread::Builder::new()
            .name("prepare-video".into())
            .spawn(move || {
                let core = Self::create(adapter, local);
                let _ = ready.send(Self { local, core });
            });
        result
    }

    fn create(adapter: DisplayAdapter, local: bool) -> Result<Core> {
        let mpv = if local {
            playback::start().context(WorkerUnavailable)?
        } else {
            Arc::new(openplayer_backend_mpv::create_player()?)
        };
        let (renderer, updates) = VideoRenderer::new(mpv.clone(), adapter)?;
        Ok((mpv, renderer, updates))
    }

    pub(in crate::player) fn finish(
        ready: Option<Self>,
        adapter: Option<u32>,
        controller: &mut Controller,
    ) -> Result<Core> {
        let local = controller.needs_local_worker();
        match ready {
            Some(video) if video.local == local => video.core,
            _ => Self::create(display_adapter(adapter), local),
        }
    }
}
