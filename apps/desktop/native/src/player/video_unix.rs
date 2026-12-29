use std::sync::Arc;

use anyhow::{Context, Result};
use gpui::{RenderImage, Window};
use image::{Frame, RgbaImage};
use openplayer_backend_mpv::Mpv;

#[cfg(target_os = "linux")]
#[path = "video_unix/preparation.rs"]
mod preparation;
#[cfg(target_os = "linux")]
pub(super) use preparation::{Preparation, PreparedVideo};

#[cfg(target_os = "linux")]
#[derive(Debug)]
pub(super) struct WorkerUnavailable;

#[cfg(target_os = "linux")]
impl std::fmt::Display for WorkerUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Could not initialize isolated playback")
    }
}

use tokio::sync::mpsc::Receiver;

#[path = "video_unix/worker.rs"]
mod worker;
use worker::SoftwareRenderer;

/// A libmpv frame is uploaded into the same GPUI scene as the transport. This also
/// works on Wayland, where clients cannot embed another client's native window.
pub(super) struct VideoRenderer {
    pub(super) viewport: Option<gpui::Bounds<gpui::Pixels>>,
    render: SoftwareRenderer,
    frame: Option<Arc<RenderImage>>,
}

impl VideoRenderer {
    pub(super) fn new(mpv: Arc<Mpv>, _: Option<u32>) -> Result<(Self, Receiver<()>)> {
        let (render, updates) = SoftwareRenderer::new(mpv)?;
        Ok((
            Self {
                viewport: None,
                render,
                frame: None,
            },
            updates,
        ))
    }
    pub(super) fn attach(&mut self, _: &Window) -> Result<()> {
        Ok(())
    }

    pub(super) fn detach(&mut self, window: &mut Window) {
        if let Some(previous) = self.frame.take() {
            let _ = window.drop_image(previous);
        }
    }

    pub(super) fn frame(&self) -> Option<Arc<RenderImage>> {
        self.frame.clone()
    }

    pub(super) fn draw(&mut self, window: &mut Window) -> Result<()> {
        let viewport = self
            .viewport
            .map_or_else(|| window.viewport_size(), |b| b.size);
        let scale = window.scale_factor();
        let width = (f32::from(viewport.width) * scale).round() as u32;
        let height = (f32::from(viewport.height) * scale).round() as u32;

        let Some(bgra) = self.render.draw(width, height)? else {
            return Ok(());
        };
        let buffer =
            RgbaImage::from_raw(width, height, bgra).context("invalid video frame size")?;
        self.detach(window);
        self.frame = Some(Arc::new(RenderImage::new([Frame::new(buffer)])));

        Ok(())
    }
}
