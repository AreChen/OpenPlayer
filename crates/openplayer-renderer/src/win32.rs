//! Render a local file inside the playback worker. Vulkan and D3D11 use the
//! same broker-granted NT texture and key sequence. No swapchain, pointers or
//! device handles from the worker are ever accepted by the host.
use super::{shared::SharedTexture, *};
use anyhow::ensure;
use openplayer_isolation::Signal;
use serde::{Deserialize, Serialize};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use windows::{
    Win32::{
        Foundation::LUID,
        Graphics::{
            Direct3D11::ID3D11Device,
            Dxgi::{CreateDXGIFactory1, IDXGIDevice, IDXGIFactory2},
        },
    },
    core::Interface,
};

const TARGET_PARAM: sys::mpv_render_param_type = 0x4f50;
const DEVICE_PARAM: sys::mpv_render_param_type = 0x4f51;

/// Identity of the device that actually created the broker's texture.
/// The adapter chosen by Windows can differ from DXGI enumeration index 0.
#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct AdapterLuid {
    low: u32,
    high: i32,
}

impl AdapterLuid {
    pub fn of(device: &ID3D11Device) -> Result<Self> {
        let dxgi: IDXGIDevice = device.cast()?;
        // SAFETY: GetAdapter returns an owned COM reference.
        let id = unsafe { dxgi.GetAdapter()?.GetDesc()?.AdapterLuid };
        Ok(Self {
            low: id.LowPart,
            high: id.HighPart,
        })
    }
}

#[repr(C)]
struct Selection {
    luid: LUID,
    uuid: [u8; 37],
}

pub struct DecoderDevice {
    pub dxgi_index: u32,
    pub vulkan_uuid: String,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
struct Shape {
    width: u32,
    height: u32,
    format: u32,
}

/// The broker sends the texture metadata only on allocation or replacement.
/// Vulkan can import this NT handle directly without opening a D3D11 device.
#[derive(Serialize, Deserialize)]
pub struct TextureGrant {
    handle: usize,
    shape: Shape,
}

impl TextureGrant {
    pub fn new(texture: &SharedTexture, handle: usize) -> Self {
        let desc = texture.description();
        Self {
            handle,
            shape: Shape {
                width: desc.Width,
                height: desc.Height,
                format: desc.Format.0 as u32,
            },
        }
    }
}

#[repr(C)]
struct Frame {
    width: u32,
    height: u32,
    format: u32,
    status: u32,
    handle: *mut c_void,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Backend {
    D3d11,
    Vulkan,
}

enum Target {
    D3d11 {
        device: ID3D11Device,
        texture: Option<SharedTexture>,
    },
    Vulkan(Option<Shape>),
}

pub struct WorkerRenderer {
    pub context: RenderContext,
    target: Target,
}

impl WorkerRenderer {
    pub fn d3d11(mpv: Arc<Mpv>, device: ID3D11Device, signal: Signal) -> Result<Self> {
        let context = RenderContext::new_worker(mpv, &device, signal)?;
        Ok(Self {
            context,
            target: Target::D3d11 {
                device,
                texture: None,
            },
        })
    }

    /// Must service the returned updates on the owning thread, independently
    /// of synchronous control requests, even with a paused or hidden window.
    pub fn vulkan(
        mpv: Arc<Mpv>,
        adapter: AdapterLuid,
    ) -> Result<(Self, Receiver<()>, DecoderDevice)> {
        let luid = LUID {
            LowPart: adapter.low,
            HighPart: adapter.high,
        };
        // FFmpeg's two standalone backends select by different identifiers.
        // Resolve the real adapter, including the default and duplicate GPUs.
        let factory = unsafe { CreateDXGIFactory1::<IDXGIFactory2>()? };
        let mut dxgi_index = 0;
        while unsafe { factory.EnumAdapters1(dxgi_index)?.GetDesc1()?.AdapterLuid } != luid {
            dxgi_index += 1;
        }
        let mut selection = Selection {
            luid,
            uuid: [0; 37],
        };
        let mut advanced = 1_i32;
        let mut params = [
            sys::mpv_render_param {
                type_: sys::mpv_render_param_type_MPV_RENDER_PARAM_API_TYPE,
                data: c"openplayer-vulkan-win32-v1".as_ptr().cast_mut().cast(),
            },
            render_param(DEVICE_PARAM, &mut selection),
            render_param(
                sys::mpv_render_param_type_MPV_RENDER_PARAM_ADVANCED_CONTROL,
                &mut advanced,
            ),
            param_end(),
        ];
        let (context, updates) = RenderContext::create(mpv, &mut params)?;
        let vulkan_uuid = CStr::from_bytes_with_nul(&selection.uuid)?
            .to_str()?
            .to_owned();
        Ok((
            Self {
                context,
                target: Target::Vulkan(None),
            },
            updates,
            DecoderDevice {
                dxgi_index,
                vulkan_uuid,
            },
        ))
    }

    pub fn active_d3d11_device(&self) -> Option<&ID3D11Device> {
        match &self.target {
            Target::D3d11 {
                device,
                texture: Some(_),
            } => Some(device),
            _ => None,
        }
    }

    /// # Safety
    /// Each grant must contain a fresh, owned broker handle for the described
    /// texture. Only consume a grant once, including when an import fails.
    pub unsafe fn draw(&mut self, grant: Option<TextureGrant>) -> Result<()> {
        let current = match &mut self.target {
            Target::D3d11 { device, texture } => {
                if let Some(grant) = grant {
                    *texture = Some(unsafe { SharedTexture::receive(device, grant.handle) }?);
                }
                return texture
                    .as_ref()
                    .context("missing playback target")?
                    .produce(|t| self.context.draw(t));
            }
            Target::Vulkan(current) => current,
        };
        // The Vulkan import retains its own reference. The NT handle only
        // needs to survive the synchronous draw, not the lifetime of the image.
        let handle = grant.map(|grant| {
            *current = Some(grant.shape);
            unsafe { OwnedHandle::from_raw_handle(grant.handle as _) }
        });
        let shape = current.context("missing Vulkan target")?;
        let mut frame = Frame {
            width: shape.width,
            height: shape.height,
            format: shape.format,
            status: 0,
            handle: handle
                .as_ref()
                .map_or(ptr::null_mut(), AsRawHandle::as_raw_handle),
        };
        let mut block = 0_i32;
        let mut params = [
            render_param(TARGET_PARAM, &mut frame),
            render_param(
                sys::mpv_render_param_type_MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME,
                &mut block,
            ),
            param_end(),
        ];
        // SAFETY: the frame and optional NT handle remain live until done_frame.
        mpv_result(unsafe {
            sys::mpv_render_context_render(self.context.raw.as_ptr(), params.as_mut_ptr())
        })
        .context("render Vulkan into DXGI texture")?;
        ensure!(
            frame.status == 2,
            "Vulkan did not release the DXGI target (status {})",
            frame.status
        );
        Ok(())
    }
}
