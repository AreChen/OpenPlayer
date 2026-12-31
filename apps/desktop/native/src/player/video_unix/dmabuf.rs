//! Two host-owned slots, only allocated for a matching Vulkan device.
//! mpv owns the decoding and final scaling. The UI reads a completed slot
//! once into GPUI's persistent video texture and never maps its pixels.
#[path = "dmabuf/buffer.rs"]
mod buffer;
use super::VideoFrame;
use crate::player::isolation::playback::{SharedResult, SoftwareRenderer};
use anyhow::{Context, Result, ensure};
use buffer::{Buffer, Device};
use gpui::{DevicePixels, Window, size};
use gpui_wgpu::{WgpuContext, WgpuDynamicTexture, wgpu};
use std::{
    os::fd::AsFd,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

pub(super) fn display_device() -> super::DisplayAdapter {
    let ui = gpui_wgpu::wgpu_context()?;
    buffer::identity(&ui)
}

pub(super) struct Connection {
    pub(super) device: super::DisplayAdapter,
    context: OnceLock<Option<WgpuContext>>,
    disabled: AtomicBool,
}

impl Connection {
    pub(super) fn new(device: super::DisplayAdapter, import: bool) -> Self {
        let share = device.is_some() && import;
        Self {
            device,
            // Don't acquire or retain a display device for software playback,
            // stream previews, or when running against the system libmpv.
            context: if share {
                OnceLock::new()
            } else {
                OnceLock::from(None)
            },
            disabled: AtomicBool::new(!share),
        }
    }

    pub(super) fn attach(&self) {
        // GPUI's wgpu context lives in thread-local storage on the UI thread.
        self.context.get_or_init(gpui_wgpu::wgpu_context);
    }

    pub(super) fn disable(&self, err: anyhow::Error) {
        if !self.disabled.swap(true, Ordering::Relaxed) {
            eprintln!("OpenPlayer: DMA-BUF unavailable, using a memory surface: {err:#}");
        }
    }
}

pub(in crate::player) enum Pixels {
    Memory(Vec<u8>),
    Shared(Arc<Slot>),
}

struct Pipeline {
    device: Device,
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
}

impl Pipeline {
    fn new(device: Device) -> Self {
        let ui = &device.ui;
        let module = ui
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("OpenPlayer DMA-BUF sampler"),
                source: wgpu::ShaderSource::Wgsl(include_str!("dmabuf/video.wgsl").into()),
            });
        let pipeline = ui
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("OpenPlayer DMA-BUF presentation"),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vertex"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fragment"),
                    compilation_options: Default::default(),
                    targets: &[Some(ui.color_texture_format().into())],
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            });
        let layout = pipeline.get_bind_group_layout(0);
        Self {
            device,
            pipeline,
            layout,
        }
    }
}

pub(in crate::player) struct Slot {
    pipeline: Arc<Pipeline>,
    input: wgpu::BindGroup,
    buffer: Buffer,
    last_read: Mutex<Option<wgpu::SubmissionIndex>>,
}

impl Slot {
    fn new(pipeline: Arc<Pipeline>, bytes: u64) -> Result<Self> {
        let buffer = pipeline.device.allocate(bytes)?;
        let input = pipeline
            .device
            .ui
            .device
            .create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("OpenPlayer DMA-BUF slot"),
                layout: &pipeline.layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buffer.data.as_entire_binding(),
                }],
            });
        Ok(Self {
            pipeline,
            input,
            buffer,
            last_read: Mutex::new(None),
        })
    }

    fn recycle(&mut self) -> Result<()> {
        if let Some(submitted) = self.last_read.get_mut().unwrap().take() {
            self.pipeline.device.wait(submitted)?;
        }
        Ok(())
    }

    pub(super) fn present(
        &self,
        window: &mut Window,
        frame: &mut Option<VideoFrame>,
        width: u32,
        height: u32,
    ) -> Result<()> {
        let ui = &self.pipeline.device.ui;
        ensure!(!ui.device_lost(), "GPUI device lost");
        let dimensions = size(DevicePixels(width as i32), DevicePixels(height as i32));
        let current = match frame {
            Some(VideoFrame::Gpu(current)) if current.size == dimensions => current.clone(),
            _ => Arc::new(Texture {
                size: dimensions,
                texture: ui.create_dynamic_texture(dimensions)?,
            }),
        };
        current.texture.render(window, |color| {
            let mut encoder = ui.device.create_command_encoder(&Default::default());
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: color,
                        resolve_target: None,
                        depth_slice: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
                pass.set_pipeline(&self.pipeline.pipeline);
                pass.set_bind_group(0, &self.input, &[]);
                pass.draw(0..3, width..width + 1);
            }
            let submitted = self
                .pipeline
                .device
                .submit(&self.buffer, encoder.finish())?;
            *self.last_read.lock().unwrap() = Some(submitted);
            Ok(())
        })?;
        *frame = Some(VideoFrame::Gpu(current));
        Ok(())
    }
}

pub(in crate::player) struct Texture {
    size: gpui::Size<DevicePixels>,
    pub(super) texture: WgpuDynamicTexture,
}

impl Texture {
    pub(super) fn matches(&self, (width, height): (u32, u32)) -> bool {
        self.size == size(DevicePixels(width as i32), DevicePixels(height as i32))
    }
}

#[derive(Default)]
pub(super) struct Pool {
    pipeline: Option<Arc<Pipeline>>,
    slots: [Option<Arc<Slot>>; 2],
    index: usize,
    trim: [Trim; 2],
}

// A short fullscreen excursion should not pin two 4K buffers for the rest
// of the movie. Keep the high-water mark while the window is still moving.
#[derive(Default)]
struct Trim(Option<(u64, Instant)>);

impl Trim {
    fn due(&mut self, allocated: u64, requested: u64, now: Instant) -> bool {
        if requested > allocated / 2 || allocated - requested < 4 * 1024 * 1024 {
            self.0 = None;
        } else if let Some((size, since)) = self.0
            && size == requested
        {
            if now.duration_since(since) >= Duration::from_secs(2) {
                self.0 = None;
                return true;
            }
        } else {
            self.0 = Some((requested, now));
        }
        false
    }
}

impl Pool {
    pub(super) fn busy(&self) -> bool {
        self.slots
            .iter()
            .all(|slot| slot.as_ref().is_some_and(|s| Arc::strong_count(s) > 1))
    }

    pub(super) fn draw(
        &mut self,
        decoder: &mut SoftwareRenderer,
        connection: &Connection,
        width: u32,
        height: u32,
    ) -> Result<Option<Pixels>> {
        if connection.disabled.load(Ordering::Relaxed) && self.pipeline.is_some() {
            *self = Self::default();
        }
        if width != 0
            && height != 0
            && !connection.disabled.load(Ordering::Relaxed)
            && let Some(id) = connection.device
            && let Some(Some(context)) = connection.context.get()
        {
            match self.share(decoder, context, id, width, height) {
                Ok(frame) => return Ok(frame.map(Pixels::Shared)),
                Err(err) => {
                    connection.disable(err);
                    *self = Self::default();
                }
            }
        }
        Ok(decoder.draw(width, height)?.map(Pixels::Memory))
    }

    fn share(
        &mut self,
        decoder: &mut SoftwareRenderer,
        context: &WgpuContext,
        id: openplayer_renderer::vulkan::DeviceId,
        width: u32,
        height: u32,
    ) -> Result<Option<Arc<Slot>>> {
        let bytes = capacity(width, height)?;
        if self.pipeline.is_none() {
            self.pipeline = Some(Arc::new(Pipeline::new(Device::new(context.clone(), id)?)));
        }
        let pipeline = self.pipeline.as_ref().unwrap();
        ensure!(!pipeline.device.ui.device_lost(), "lost the display device");
        // The latest-frame mailbox holds one Arc until GPUI consumes it.
        // Never write a slot while the UI thread still has a reference.
        let index = [self.index, 1 - self.index]
            .into_iter()
            .find(|&i| {
                self.slots[i]
                    .as_ref()
                    .is_none_or(|s| Arc::strong_count(s) == 1)
            })
            .context("both video slots are busy")?;
        let slot = &mut self.slots[index];
        if let Some(current) = slot {
            Arc::get_mut(current)
                .context("busy video slot")?
                .recycle()?;
        }
        let allocated = slot.as_ref().map_or(0, |s| s.buffer.data.size());
        let mut fresh = allocated < bytes;
        if fresh {
            self.trim[index] = Trim::default();
            if slot.is_none() {
                eprintln!("OpenPlayer: Vulkan DMA-BUF slot {index} at {width}x{height}");
            }
            *slot = Some(Arc::new(Slot::new(pipeline.clone(), bytes)?));
        } else if allocated > bytes
            && self.trim[index].due(allocated, bytes, Instant::now())
            && let Ok(smaller) = Slot::new(pipeline.clone(), bytes)
        {
            // Shrinking is optional. An allocation failure keeps the current
            // working buffer. Transfer the replacement like any other new slot.
            *slot = Some(Arc::new(smaller));
            fresh = true;
        } else if allocated == bytes {
            self.trim[index] = Trim::default();
        }
        let slot = slot.as_ref().unwrap();
        let grant = fresh.then(|| slot.buffer.fd.as_fd());
        match decoder.draw_shared(width, height, index as u8, grant)? {
            SharedResult::Pending => Ok(None),
            SharedResult::Ready => {
                self.index = 1 - index;
                Ok(Some(slot.clone()))
            }
            SharedResult::Unsupported => anyhow::bail!("worker rejected DMA-BUF import"),
        }
    }
}

fn capacity(width: u32, height: u32) -> Result<u64> {
    ensure!(
        (1..=16384).contains(&width) && (1..=16384).contains(&height),
        "invalid shared dimensions"
    );
    let bytes = 4 * u64::from(width) * u64::from(height);
    ensure!(bytes <= 512 * 1024 * 1024, "oversized shared frame");
    Ok(bytes.next_multiple_of(64 * 1024))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shrink_requires_a_stable_size_and_meaningful_savings() {
        let full = capacity(3840, 2160).unwrap();
        let half = capacity(1920, 1080).unwrap();
        let small = capacity(640, 360).unwrap();
        let mut trim = Trim::default();
        let start = Instant::now();
        let tick = |seconds| start + Duration::from_secs(seconds);
        assert!(!trim.due(full, half, start));
        assert!(!trim.due(full, small, tick(1)));
        assert!(!trim.due(full, small, tick(2)));
        assert!(!trim.due(full, full, tick(3)));
        assert!(!trim.due(full, small, tick(4)));
        assert!(trim.due(full, small, tick(6)));
        assert!(!trim.due(small, small / 2, tick(7)));
        assert!(!trim.due(small, small / 2, tick(10)));
    }

    #[test]
    fn shared_buffers_are_bounded_and_aligned() {
        for (w, h) in [
            (0, 8),
            (8, 0),
            (16385, 1),
            (16384, 8193),
            (u32::MAX, u32::MAX),
        ] {
            assert!(capacity(w, h).is_err());
        }
        assert_eq!(capacity(16384, 8192).unwrap(), 512 << 20);
        let bytes = capacity(721, 405).unwrap();
        assert_eq!(bytes % 65536, 0);
        assert!((721 * 405 * 4..721 * 405 * 4 + 65536).contains(&bytes));
    }

    #[test]
    fn software_never_opens_a_display_connection() {
        for connection in [
            Connection::new(None, true),
            Connection::new(Some([7; 32]), false),
        ] {
            connection.attach();
            assert!(matches!(connection.context.get(), Some(None)));
        }
    }
}
