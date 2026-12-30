//! libmpv's public GL render API. The caller owns the current CGL context.
use super::*;

pub struct Renderer(RenderContext);

impl Renderer {
    /// # Safety
    /// Keep the same GL context current on this thread through drop. The
    /// resolver must return valid function addresses or null for missing APIs.
    pub unsafe fn new(
        mpv: Arc<Mpv>,
        resolver: unsafe extern "C" fn(*mut c_void, *const std::ffi::c_char) -> *mut c_void,
    ) -> Result<(Self, Receiver<()>)> {
        let mut init = sys::mpv_opengl_init_params {
            get_proc_address: Some(resolver),
            get_proc_address_ctx: ptr::null_mut(),
        };
        // Service decoder and screenshot requests independently of control IPC.
        let mut advanced = 1i32;
        let mut params = [
            sys::mpv_render_param {
                type_: sys::mpv_render_param_type_MPV_RENDER_PARAM_API_TYPE,
                data: c"opengl".as_ptr().cast_mut().cast(),
            },
            render_param(
                sys::mpv_render_param_type_MPV_RENDER_PARAM_OPENGL_INIT_PARAMS,
                &mut init,
            ),
            render_param(
                sys::mpv_render_param_type_MPV_RENDER_PARAM_ADVANCED_CONTROL,
                &mut advanced,
            ),
            param_end(),
        ];
        let (render, updates) = RenderContext::create(mpv, &mut params)?;
        Ok((Self(render), updates))
    }

    pub fn update(&self) -> bool {
        self.0.updated()
    }

    pub fn skip(&self) -> Result<()> {
        self.0.skip_frame()
    }

    pub fn draw(&self, fbo: u32, w: u32, h: u32) -> Result<()> {
        anyhow::ensure!(
            fbo != 0 && (1..=16384).contains(&w) && (1..=16384).contains(&h),
            "invalid GL framebuffer"
        );
        let mut target = sys::mpv_opengl_fbo {
            fbo: fbo as i32,
            w: w as i32,
            h: h as i32,
            internal_format: 0x8058,
        };
        let mut wait = 0i32;
        let mut params = [
            render_param(
                sys::mpv_render_param_type_MPV_RENDER_PARAM_OPENGL_FBO,
                &mut target,
            ),
            render_param(
                sys::mpv_render_param_type_MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME,
                &mut wait,
            ),
            param_end(),
        ];
        mpv_result(unsafe {
            sys::mpv_render_context_render(self.0.raw.as_ptr(), params.as_mut_ptr())
        })
    }

    pub fn report_swap(&self) {
        self.0.report_swap();
    }
}
