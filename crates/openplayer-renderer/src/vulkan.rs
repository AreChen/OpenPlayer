//! Worker-only Linux render target in our pinned AppImage libmpv. A system
//! libmpv has no such backend and rejects the private API name at creation.
use super::*;
use anyhow::ensure;
use std::os::fd::{AsRawFd, BorrowedFd};

const TARGET_PARAM: sys::mpv_render_param_type = 0x4f50;
const DEVICE_PARAM: sys::mpv_render_param_type = 0x4f51;
const CAPABILITIES_PARAM: sys::mpv_render_param_type = 0x4f53;
const IMPORT_DMA_BUF: u32 = 1;
pub type DeviceId = [u8; 32];

// Private ABI shared with apps/desktop/scripts/linux/openplayer-vulkan.c.
// This struct is never serialized. All borrows last through the render call.
#[repr(C)]
struct Target {
    width: u32,
    height: u32,
    slot: u32,
    fd: i32,
    status: i32,
    pixels: *mut u8,
}

pub enum Destination<'a> {
    Pixels(&'a mut [u8]),
    DmaBuf {
        slot: u8,
        new_fd: Option<BorrowedFd<'a>>,
    },
}

pub struct Renderer {
    context: RenderContext,
    dimensions: (u32, u32),
    shared: bool,
    device: DeviceId,
    dma_buf: bool,
}

impl Renderer {
    /// The caller must service `update` on every wake, including while
    /// playback is paused. Only the dedicated worker thread owns this object.
    pub fn new(mpv: Arc<Mpv>) -> Result<(Self, Receiver<()>)> {
        let mut device = [0; 32];
        // Older private runtimes leave this optional query untouched. Do
        // not export a handle unless the renderer reports import support.
        let mut caps = 0u32;
        let mut advanced = 1i32;
        let mut params = [
            sys::mpv_render_param {
                type_: sys::mpv_render_param_type_MPV_RENDER_PARAM_API_TYPE,
                data: c"openplayer-vulkan-v1".as_ptr().cast_mut().cast(),
            },
            // Let libmpv render screenshots on this thread. Downloading the
            // decoder's Vulkan image via the software fallback can stall.
            render_param(
                sys::mpv_render_param_type_MPV_RENDER_PARAM_ADVANCED_CONTROL,
                &mut advanced,
            ),
            render_param(DEVICE_PARAM, &mut device),
            render_param(CAPABILITIES_PARAM, &mut caps),
            param_end(),
        ];
        let (context, updates) = RenderContext::create(mpv, &mut params)?;
        let mut renderer = Self {
            context,
            dimensions: (0, 0),
            shared: false,
            device,
            dma_buf: caps & IMPORT_DMA_BUF != 0,
        };
        // Prepare the offscreen target before opening any file. The first
        // driver submission and swap acknowledgement otherwise happen after
        // the playback clock starts. Never send this clear to the window.
        renderer.draw(1, 1, Destination::Pixels(&mut [0; 4]))?;
        renderer.dimensions = (0, 0);
        Ok((renderer, updates))
    }

    pub fn device_id(&self) -> DeviceId {
        self.device
    }

    pub fn can_import_dma_buf(&self) -> bool {
        self.dma_buf
    }

    pub fn update(&self) -> bool {
        self.context.updated()
    }

    pub fn draw(&mut self, width: u32, height: u32, output: Destination<'_>) -> Result<bool> {
        ensure!(
            width <= 16384 && height <= 16384 && width * height <= 128 * 1024 * 1024,
            "invalid Vulkan surface"
        );
        let updated = self.context.updated();
        if width == 0 || height == 0 {
            if updated {
                self.context.skip_frame()?;
            }
            self.dimensions = (0, 0);
            return Ok(false);
        }
        let changing_slot = matches!(
            output,
            Destination::DmaBuf {
                new_fd: Some(_),
                ..
            }
        );
        let shared = matches!(output, Destination::DmaBuf { .. });
        if !updated && !changing_slot && self.shared == shared && self.dimensions == (width, height)
        {
            return Ok(false);
        }
        // A failed import can be retried immediately using a host memfd,
        // even on pause when there will be no new mpv update callback.
        self.dimensions = (0, 0);
        let mut target = Target {
            width,
            height,
            slot: 0,
            fd: -1,
            status: 0,
            pixels: ptr::null_mut(),
        };
        match output {
            Destination::Pixels(bytes) => {
                ensure!(
                    bytes.len() >= (width * height * 4) as usize,
                    "small Vulkan output"
                );
                target.pixels = bytes.as_mut_ptr();
            }
            Destination::DmaBuf { slot, new_fd } => {
                ensure!(self.dma_buf, "DMA-BUF import unsupported");
                ensure!(slot < 2, "invalid DMA-BUF slot");
                target.slot = u32::from(slot);
                target.fd = new_fd.map_or(-1, |fd| fd.as_raw_fd());
            }
        }
        let mut wait = 0i32;
        let mut params = [
            render_param(TARGET_PARAM, &mut target),
            render_param(
                sys::mpv_render_param_type_MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME,
                &mut wait,
            ),
            param_end(),
        ];
        // SAFETY: only this thread uses the context. The adapter returns after
        // completing all writes or reporting an error. It duplicates new fds.
        mpv_result(unsafe {
            sys::mpv_render_context_render(self.context.raw.as_ptr(), params.as_mut_ptr())
        })?;
        ensure!(target.status == 2, "incomplete Vulkan transfer");
        self.dimensions = (width, height);
        self.shared = shared;
        self.context.report_swap();
        Ok(true)
    }
}
