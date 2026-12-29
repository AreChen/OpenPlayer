use libmpv2_sys as sys;
use std::ffi::{CStr, CString};
#[derive(Debug)]
struct Bounds {
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
}

pub(crate) fn bounds(mpv: &libmpv2::Mpv, args: &[&str]) -> Option<[f64; 4]> {
    let args = args
        .iter()
        .copied()
        .map(CString::new)
        .collect::<std::result::Result<Vec<_>, _>>()
        .ok()?;
    let mut ptrs = args
        .iter()
        .map(|a| a.as_ptr())
        .chain([std::ptr::null()])
        .collect::<Vec<_>>();
    let mut node = std::mem::MaybeUninit::uninit();
    // SAFETY: all strings outlive this synchronous call. mpv initializes the
    // result on success. Only access the matching union arm and copy out doubles.
    unsafe {
        if sys::mpv_command_ret(mpv.ctx.as_ptr(), ptrs.as_mut_ptr(), node.as_mut_ptr()) < 0 {
            return None;
        }
        let mut node = node.assume_init();
        let mut b = Bounds {
            left: f64::NAN,
            top: f64::NAN,
            right: f64::NAN,
            bottom: f64::NAN,
        };
        if node.format == sys::mpv_format_MPV_FORMAT_NODE_MAP {
            let list = &*node.u.list;
            for i in 0..list.num as usize {
                let v = &*list.values.add(i);
                if v.format != sys::mpv_format_MPV_FORMAT_DOUBLE || !v.u.double_.is_finite() {
                    continue;
                }
                match CStr::from_ptr(*list.keys.add(i)).to_bytes() {
                    b"x0" => b.left = v.u.double_,
                    b"y0" => b.top = v.u.double_,
                    b"x1" => b.right = v.u.double_,
                    b"y1" => b.bottom = v.u.double_,
                    _ => {}
                }
            }
        }
        sys::mpv_free_node_contents(&mut node);
        (b.left < b.right && b.top < b.bottom).then_some([b.left, b.top, b.right, b.bottom])
    }
}

pub fn measure_overlay(mpv: &crate::Mpv, args: &[&str]) -> Option<[f64; 4]> {
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    return mpv.overlay_bounds(args);
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    bounds(mpv, args)
}
