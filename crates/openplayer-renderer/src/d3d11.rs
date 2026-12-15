use super::*;
use windows::{
    Win32::Graphics::{
        Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN},
        Direct3D11::{
            D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device,
            ID3D11DeviceContext, ID3D11Texture2D,
        },
        Dxgi::{CreateDXGIFactory1, IDXGIAdapter, IDXGIAdapter1, IDXGIDevice, IDXGIFactory2},
    },
    core::Interface,
};

// libmpv2-sys predates the D3D11 declarations in mpv 0.42.0's render.h and
// render_d3d11.h. The two C parameter structs each contain one COM pointer.
const D3D11_INIT_PARAMS: sys::mpv_render_param_type = 21;
const D3D11_FBO: sys::mpv_render_param_type = 22;

#[repr(C)]
struct D3d11RenderParam {
    interface: *mut c_void,
}

#[derive(Clone, Copy, Debug)]
pub struct FrameInfo {
    pub new_frame: bool,
    pub redraw: bool,
    pub repeat: bool,
    pub target_time: i64,
}

impl RenderContext {
    pub fn next_frame(&self) -> Result<FrameInfo> {
        let raw = self.raw.as_ptr();
        let mut info = sys::mpv_render_frame_info {
            flags: 0,
            target_time: 0,
        };
        mpv_result(unsafe {
            sys::mpv_render_context_get_info(
                raw,
                render_param(
                    sys::mpv_render_param_type_MPV_RENDER_PARAM_NEXT_FRAME_INFO,
                    &mut info,
                ),
            )
        })?;
        let present = u64::from(sys::mpv_render_frame_info_flag_MPV_RENDER_FRAME_INFO_PRESENT);
        let redraw = u64::from(sys::mpv_render_frame_info_flag_MPV_RENDER_FRAME_INFO_REDRAW);
        let repeat = u64::from(sys::mpv_render_frame_info_flag_MPV_RENDER_FRAME_INFO_REPEAT);
        let redraw_or_repeat = redraw | repeat;
        let new_frame = info.flags & (present | redraw_or_repeat) == present;

        Ok(FrameInfo {
            new_frame,
            redraw: info.flags & redraw != 0,
            repeat: info.flags & repeat != 0,
            target_time: info.target_time,
        })
    }
}

pub fn create_device(adapter_index: Option<u32>) -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let adapter: Option<IDXGIAdapter> = adapter_index
        .map(|index| unsafe {
            let factory = CreateDXGIFactory1::<IDXGIFactory2>()?;
            factory.EnumAdapters1(index)?.cast()
        })
        .transpose()?;
    let driver = if adapter.is_some() {
        D3D_DRIVER_TYPE_UNKNOWN
    } else {
        D3D_DRIVER_TYPE_HARDWARE
    };
    let mut device = None;
    let mut immediate = None;
    unsafe {
        D3D11CreateDevice(
            adapter.as_ref(),
            driver,
            Default::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut immediate),
        )
        .context("create D3D11 video device")?;
    }
    let device = device.context("D3D11 did not return a device")?;
    let immediate = immediate.context("D3D11 did not return an immediate context")?;
    let dxgi: IDXGIDevice = device.cast()?;
    let adapter: IDXGIAdapter1 = unsafe { dxgi.GetAdapter()?.cast()? };
    let desc = unsafe { adapter.GetDesc1()? };
    eprintln!(
        "D3D11 video adapter: {}",
        String::from_utf16_lossy(&desc.Description).trim_end_matches('\0')
    );
    Ok((device, immediate))
}

impl RenderContext {
    /// A transparent, OSD-only target. No file, audio device or video decoder
    /// is opened. Only the host's escaped subtitle events are sent here.
    pub fn subtitle_layer(device: &ID3D11Device) -> Result<(Self, Arc<Mpv>, Receiver<()>)> {
        let mpv = Arc::new(Mpv::with_initializer(|init| {
            for (key, value) in [
                ("config", "no"),
                ("vo", "libmpv"),
                ("audio", "no"),
                ("idle", "yes"),
                ("osc", "no"),
                ("load-scripts", "no"),
                ("osd-level", "0"),
                ("background", "color"),
                ("background-color", "#00000000"),
            ] {
                init.set_option(key, value)?;
            }
            Ok(())
        })?);
        let (render, updates) = Self::new(mpv.clone(), device)?;
        mpv.set_property("force-window", "immediate")?;
        Ok((render, mpv, updates))
    }

    pub fn new(mpv: Arc<Mpv>, device: &ID3D11Device) -> Result<(Self, Receiver<()>)> {
        let mut init = D3d11RenderParam {
            interface: device.as_raw(),
        };
        let mut params = [
            sys::mpv_render_param {
                type_: sys::mpv_render_param_type_MPV_RENDER_PARAM_API_TYPE,
                data: c"d3d11".as_ptr().cast_mut().cast(),
            },
            render_param(D3D11_INIT_PARAMS, &mut init),
            param_end(),
        ];
        Self::create(mpv, &mut params)
    }

    pub fn draw(&self, texture: &ID3D11Texture2D) -> Result<()> {
        let mut target = D3d11RenderParam {
            interface: texture.as_raw(),
        };
        let mut block_for_target_time = 0_i32;
        let mut params = [
            render_param(D3D11_FBO, &mut target),
            render_param(
                sys::mpv_render_param_type_MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME,
                &mut block_for_target_time,
            ),
            param_end(),
        ];
        mpv_result(unsafe {
            sys::mpv_render_context_render(self.raw.as_ptr(), params.as_mut_ptr())
        })
        .context("render video into the DXGI back buffer")
    }

    pub fn skip_frame(&self) -> Result<()> {
        let mut enabled = 1_i32;
        let mut block_for_target_time = 0_i32;
        let mut params = [
            render_param(
                sys::mpv_render_param_type_MPV_RENDER_PARAM_SKIP_RENDERING,
                &mut enabled,
            ),
            render_param(
                sys::mpv_render_param_type_MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME,
                &mut block_for_target_time,
            ),
            param_end(),
        ];
        let raw = self.raw.as_ptr();
        mpv_result(unsafe { sys::mpv_render_context_render(raw, params.as_mut_ptr()) })?;
        unsafe { sys::mpv_render_context_report_swap(raw) };
        Ok(())
    }
}
