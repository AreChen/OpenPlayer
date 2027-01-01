use std::sync::Arc;

use anyhow::{Context, Result};
use gpui::{AnyElement, IntoElement, RenderImage, Styled, Window};
use image::{Frame, RgbaImage};
use openplayer_backend_mpv::Mpv;

#[path = "video_unix/preparation.rs"]
mod preparation;
pub(super) use preparation::{Preparation, PreparedVideo};

#[derive(Debug)]
pub(super) struct WorkerUnavailable;

impl std::fmt::Display for WorkerUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Could not initialize isolated playback")
    }
}

use tokio::sync::mpsc::Receiver;

#[cfg(target_os = "linux")]
#[path = "video_unix/dmabuf.rs"]
mod dmabuf;

#[cfg(target_os = "linux")]
type DisplayAdapter = Option<openplayer_renderer::vulkan::DeviceId>;
#[cfg(not(target_os = "linux"))]
type DisplayAdapter = Option<u32>;

#[path = "video_unix/worker.rs"]
mod worker;
pub(super) use worker::SoftwareRenderer;

// A canvas can outlive the renderer's current frame during resize. Retire
// the GPUI handle only once the last canvas has finished with it.
#[cfg(target_os = "linux")]
pub(super) struct UploadedTexture {
    handle: gpui::DynamicTexture,
    size: gpui::Size<gpui::DevicePixels>,
}

#[cfg(target_os = "linux")]
impl Drop for UploadedTexture {
    fn drop(&mut self) {
        self.handle.remove();
    }
}

pub(super) enum VideoFrame {
    Image(Arc<RenderImage>),
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    Surface(crate::player::isolation::software::apple::Surface),
    #[cfg(target_os = "linux")]
    Texture(Arc<UploadedTexture>),
    #[cfg(target_os = "linux")]
    Gpu(Arc<dmabuf::Texture>),
}

impl VideoFrame {
    pub(super) fn element(&self, overlay: bool) -> AnyElement {
        fn place(view: impl IntoElement + Styled, overlay: bool) -> AnyElement {
            let view = view.size_full();
            if overlay {
                view.absolute().inset_0().into_any_element()
            } else {
                view.into_any_element()
            }
        }
        match self {
            Self::Image(image) => place(gpui::img(image.clone()), overlay),
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            Self::Surface(frame) => {
                let buffer = frame.0.clone();
                place(
                    gpui::canvas(
                        |_, _, _| (),
                        move |bounds, (), window, _| {
                            window.paint_surface(bounds, buffer);
                        },
                    ),
                    overlay,
                )
            }
            #[cfg(target_os = "linux")]
            Self::Gpu(texture) => {
                let texture = texture.clone();
                place(
                    gpui::canvas(
                        |_, _, _| (),
                        move |bounds, (), window, _| {
                            if let Err(err) = texture.texture.paint(window, bounds) {
                                eprintln!("OpenPlayer: cannot paint shared video: {err}");
                            }
                        },
                    ),
                    overlay,
                )
            }
            #[cfg(target_os = "linux")]
            Self::Texture(texture) => {
                let texture = texture.clone();
                place(
                    gpui::canvas(
                        |_, _, _| (),
                        move |bounds, (), window, _| {
                            if let Err(err) = window.paint_dynamic_texture(bounds, texture.handle) {
                                eprintln!("OpenPlayer: cannot paint video texture: {err}");
                            }
                        },
                    ),
                    overlay,
                )
            }
        }
    }
}

/// A libmpv frame is uploaded into the same GPUI scene as the transport. This also
/// works on Wayland, where clients cannot embed another client's native window.
pub(super) struct VideoRenderer {
    pub(super) viewport: Option<gpui::Bounds<gpui::Pixels>>,
    pub(super) submissions: openplayer_renderer::submissions::SubmissionMeter,
    render: SoftwareRenderer,
    frame: Option<VideoFrame>,
    #[cfg(target_os = "linux")]
    texture_failed: bool,
}

impl VideoRenderer {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub(super) fn set_video_timeline(&mut self, generation: Option<u64>) {
        self.render.timeline = generation;
    }

    #[cfg(target_os = "macos")]
    pub(super) fn render_path(&self) -> &'static str {
        match &self.frame {
            #[cfg(target_arch = "aarch64")]
            Some(VideoFrame::Surface(_)) => "IOSurface → Metal",
            Some(VideoFrame::Image(_)) => "BGRA → Metal",
            None => "—",
        }
    }

    #[cfg(target_os = "linux")]
    pub(super) fn render_path(&self) -> &'static str {
        // Only a frame actually imported by the display is a DMA-BUF frame.
        // Rendering can stay on Vulkan after switching to memory transport.
        if !self.render.uses_vulkan() {
            "CPU"
        } else if matches!(self.frame, Some(VideoFrame::Gpu(_))) {
            "Vulkan · DMA-BUF"
        } else if self.frame.is_some() {
            "Vulkan · memfd"
        } else {
            "Vulkan"
        }
    }

    pub(super) fn new(mpv: Arc<Mpv>, _adapter: DisplayAdapter) -> Result<(Self, Receiver<()>)> {
        #[cfg(target_os = "linux")]
        let (render, updates) = SoftwareRenderer::new(mpv, _adapter)?;
        #[cfg(not(target_os = "linux"))]
        let (render, updates) = SoftwareRenderer::new(mpv)?;
        Ok((
            Self {
                viewport: None,
                render,
                submissions: Default::default(),
                frame: None,
                #[cfg(target_os = "linux")]
                texture_failed: false,
            },
            updates,
        ))
    }
    pub(super) fn attach(&mut self, _: &Window) -> Result<()> {
        Ok(())
    }

    pub(super) fn detach(&mut self, window: &mut Window) {
        if let Some(VideoFrame::Image(previous)) = self.frame.take() {
            let _ = window.drop_image(previous);
        }
    }

    pub(super) fn frame(&self) -> Option<&VideoFrame> {
        self.frame.as_ref()
    }

    // The Linux wgpu backend updates one texture in place.
    #[cfg(target_os = "linux")]
    fn upload(&mut self, window: &mut Window, width: u32, height: u32, bgra: &[u8]) -> Result<()> {
        let size = gpui::size(
            gpui::DevicePixels(i32::try_from(width)?),
            gpui::DevicePixels(i32::try_from(height)?),
        );
        let stride = width.checked_mul(4).context("invalid texture stride")?;
        if let Some(VideoFrame::Texture(current)) = &self.frame
            && current.size == size
        {
            return window.update_dynamic_texture(
                current.handle,
                gpui::Bounds::new(Default::default(), size),
                bgra,
                stride,
            );
        }
        let handle = window.create_dynamic_texture(size, bgra, stride)?;
        self.frame = Some(VideoFrame::Texture(Arc::new(UploadedTexture {
            handle,
            size,
        })));
        Ok(())
    }

    fn output_size(&self, window: &Window) -> (u32, u32) {
        let viewport = self
            .viewport
            .map_or_else(|| window.viewport_size(), |b| b.size);
        let scale = window.scale_factor();
        let width = (f32::from(viewport.width) * scale).round() as u32;
        let height = (f32::from(viewport.height) * scale).round() as u32;
        (width, height)
    }

    #[cfg(target_os = "linux")]
    pub(super) fn can_refresh_texture(&self, window: &Window) -> bool {
        self.viewport.is_none()
            && matches!(&self.frame,
            Some(VideoFrame::Gpu(frame)) if frame.matches(self.output_size(window)))
    }

    pub(super) fn draw(&mut self, window: &mut Window) -> Result<()> {
        let (width, height) = self.output_size(window);
        let Some(bgra) = self.render.draw(width, height)? else {
            return Ok(());
        };
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        let bgra = match bgra {
            worker::Pixels::Memory(bytes) => bytes,
            worker::Pixels::Surface(frame) => {
                // A coalesced notification may have covered both frames, even at pause.
                if self.render.more_pending {
                    window.request_animation_frame();
                }
                self.detach(window);
                self.frame = Some(VideoFrame::Surface(frame));
                self.submissions.delivered(self.render.overwritten);
                return Ok(());
            }
        };
        #[cfg(target_os = "linux")]
        let bgra = match bgra {
            dmabuf::Pixels::Memory(bytes) => bytes,
            dmabuf::Pixels::Shared(slot) => {
                if let Err(err) = slot.present(window, &mut self.frame, width, height) {
                    self.render.fallback(err);
                } else {
                    self.submissions.delivered(self.render.overwritten);
                }
                return Ok(());
            }
        };
        #[cfg(target_os = "linux")]
        if !self.texture_failed {
            match self.upload(window, width, height, &bgra) {
                Ok(()) => {
                    self.submissions.delivered(self.render.overwritten);
                    return Ok(());
                }
                Err(err) => {
                    // Display this very frame and avoid retrying a rejected
                    // upload on every subsequent frame of the same renderer.
                    self.texture_failed = true;
                    eprintln!("OpenPlayer: falling back to video images: {err}");
                }
            }
        }
        let buffer =
            RgbaImage::from_raw(width, height, bgra).context("invalid video frame size")?;
        self.detach(window);
        self.frame = Some(VideoFrame::Image(Arc::new(RenderImage::new([Frame::new(
            buffer,
        )]))));
        self.submissions.delivered(self.render.overwritten);

        Ok(())
    }
}
