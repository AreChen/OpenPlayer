//! Render contexts own their mpv handle and callback storage. The non-Send
//! context stays on the render thread. Only coalesced wakeups cross threads.
#[cfg(windows)]
mod cadence;
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub mod cgl;
#[cfg(windows)]
mod d3d11;
#[cfg(windows)]
pub use cadence::Cadence;
#[cfg(windows)]
pub use d3d11::{FrameInfo, create_device};
#[cfg(windows)]
pub mod shared;
mod software;
pub mod submissions;
#[cfg(windows)]
pub mod win32;
pub use software::SoftwareRenderer;
#[cfg(target_os = "linux")]
pub mod vulkan;

use anyhow::{Context, Result, anyhow};
use libmpv2_sys as sys;
use openplayer_backend_mpv::{Mpv, local};
use std::{
    ffi::{CStr, c_void},
    ptr::{self, NonNull},
    sync::Arc,
};
use tokio::sync::mpsc::{self, Receiver, Sender};

pub struct RenderContext {
    raw: NonNull<sys::mpv_render_context>,
    _mpv: Arc<Mpv>,
    updates: Box<Wake>,
}

enum Wake {
    Local(Sender<()>),
    #[cfg(windows)]
    Worker(openplayer_isolation::Signal),
}

impl RenderContext {
    fn create(mpv: Arc<Mpv>, params: &mut [sys::mpv_render_param]) -> Result<(Self, Receiver<()>)> {
        let (sender, receiver) = mpsc::channel(1);
        Ok((Self::with_wake(mpv, params, Wake::Local(sender))?, receiver))
    }

    fn with_wake(mpv: Arc<Mpv>, params: &mut [sys::mpv_render_param], wake: Wake) -> Result<Self> {
        let mut raw = ptr::null_mut();
        mpv_result(unsafe {
            sys::mpv_render_context_create(&mut raw, local(&mpv).ctx.as_ptr(), params.as_mut_ptr())
        })
        .context("initialize libmpv render API")?;
        let mut render = Self {
            raw: NonNull::new(raw).context("libmpv did not return a render context")?,
            _mpv: mpv,
            updates: Box::new(wake),
        };
        unsafe {
            sys::mpv_render_context_set_update_callback(
                raw,
                Some(wake_render),
                ptr::from_mut(render.updates.as_mut()).cast(),
            );
        }
        Ok(render)
    }

    pub fn updated(&self) -> bool {
        let flags = unsafe { sys::mpv_render_context_update(self.raw.as_ptr()) };
        flags & u64::from(sys::mpv_render_update_flag_MPV_RENDER_UPDATE_FRAME) != 0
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

    pub fn report_swap(&self) {
        unsafe { sys::mpv_render_context_report_swap(self.raw.as_ptr()) }
    }

    #[cfg(windows)]
    pub fn frame_lateness(&self, target_time: i64) -> std::time::Duration {
        if target_time <= 0 {
            return std::time::Duration::ZERO;
        }
        // The pinned libmpv returns render target timestamps in nanoseconds.
        let now_us = unsafe { sys::mpv_get_time_us(local(&self._mpv).ctx.as_ptr()) };
        let elapsed_ns = now_us
            .saturating_mul(1000)
            .saturating_sub(target_time)
            .max(0);
        std::time::Duration::from_nanos(elapsed_ns as u64)
    }
}

impl Drop for RenderContext {
    fn drop(&mut self) {
        unsafe {
            sys::mpv_render_context_set_update_callback(self.raw.as_ptr(), None, ptr::null_mut());
            sys::mpv_render_context_free(self.raw.as_ptr());
        }
    }
}

unsafe extern "C" fn wake_render(userdata: *mut c_void) {
    // SAFETY: the boxed target stays alive until the callback is unregistered
    // and libmpv has freed the context. Neither path waits for the consumer.
    match unsafe { &*userdata.cast::<Wake>() } {
        Wake::Local(sender) => {
            let _ = sender.try_send(());
        }
        // A Windows auto-reset event already coalesces notifications. Signal
        // it directly rather than scheduling a forwarding thread per frame.
        #[cfg(windows)]
        Wake::Worker(signal) => signal.wake(),
    }
}

fn render_param<T>(type_: sys::mpv_render_param_type, data: &mut T) -> sys::mpv_render_param {
    sys::mpv_render_param {
        type_,
        data: ptr::from_mut(data).cast(),
    }
}

fn param_end() -> sys::mpv_render_param {
    sys::mpv_render_param {
        type_: sys::mpv_render_param_type_MPV_RENDER_PARAM_INVALID,
        data: ptr::null_mut(),
    }
}

fn mpv_result(status: i32) -> Result<()> {
    if status < 0 {
        let error = unsafe { CStr::from_ptr(sys::mpv_error_string(status)) };
        return Err(anyhow!("{}", error.to_string_lossy()));
    }
    Ok(())
}
