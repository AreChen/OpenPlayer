//! Round the HWND itself so video, the GPUI surface and the frame share one edge.
use std::{cell::Cell, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::{
        Dwm::{
            DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE, DWMWA_WINDOW_CORNER_PREFERENCE,
            DWMWCP_DONOTROUND, DWMWCP_ROUND, DwmSetWindowAttribute,
        },
        Gdi::{
            ClientToScreen, CombineRgn, CreateRectRgn, CreateRoundRectRgn, DeleteObject, HRGN,
            RGN_OR, SetWindowRgn,
        },
    },
    System::{
        SystemInformation::{GetVersionExW, OSVERSIONINFOEXW},
        SystemServices::VER_NT_WORKSTATION,
    },
    UI::{
        HiDpi::GetDpiForWindow,
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{
            GWL_STYLE, GetClientRect, GetSystemMetrics, GetWindowLongW, GetWindowRect, IsIconic,
            IsWindowArranged, IsZoomed, SM_REMOTESESSION, WM_DPICHANGED, WM_NCDESTROY, WM_SIZE,
            WM_STYLECHANGED, WS_CAPTION,
        },
    },
};

pub(super) fn attach_player(window: &gpui::Window) {
    attach_frame(window, true);
}

/// The first frame is already composed when an initially hidden player
/// appears. Do not fade it in a second time through the desktop compositor.
pub(super) fn reveal_video(window: &mut gpui::Window) {
    fn disable_transition(window: &gpui::Window, disable: bool) -> bool {
        use windows_sys::Win32::Graphics::Dwm::DWMWA_TRANSITIONS_FORCEDISABLED;
        let Ok(handle) = super::hwnd(window) else {
            return false;
        };
        let value = i32::from(disable);
        unsafe {
            DwmSetWindowAttribute(
                handle as HWND,
                DWMWA_TRANSITIONS_FORCEDISABLED as u32,
                (&raw const value).cast(),
                size_of_val(&value) as u32,
            ) >= 0
        }
    }
    let changed = disable_transition(window, true);
    window.activate_window();
    if changed {
        window.on_next_frame(|window, _| {
            disable_transition(window, false);
        });
    }
}

pub(super) fn attach(window: &gpui::Window) {
    attach_frame(window, false);
}

struct Frame {
    native_round: Cell<Option<bool>>,
    use_region: bool,
    shape: Cell<Option<Shape>>,
}

fn set_corners(hwnd: HWND, rounded: bool) -> bool {
    let preference = if rounded {
        DWMWCP_ROUND
    } else {
        DWMWCP_DONOTROUND
    };
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            (&raw const preference).cast(),
            size_of_val(&preference) as u32,
        ) >= 0
    }
}

fn attach_frame(window: &gpui::Window, player: bool) {
    let Ok(handle) = super::hwnd(window) else {
        return;
    };
    let hwnd = handle as HWND;
    // A successful hint doesn't imply a rounded frame on Server or RDP.
    unsafe {
        if player {
            // The system outline is composited over the video, outside GPUI's scene.
            // Keep the resize frame and shadow. Older DWM versions ignore this hint.
            let color = DWMWA_COLOR_NONE;
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_BORDER_COLOR as u32,
                (&raw const color).cast(),
                size_of_val(&color) as u32,
            );
        }
        let rounded = should_round(hwnd);
        let native = set_corners(hwnd, rounded);
        let mut os = OSVERSIONINFOEXW {
            dwOSVersionInfoSize: size_of::<OSVERSIONINFOEXW>() as u32,
            ..Default::default()
        };
        let server = GetVersionExW((&raw mut os).cast()) != 0
            && os.wProductType as u32 != VER_NT_WORKSTATION;
        let use_region = !native || server || GetSystemMetrics(SM_REMOTESESSION) != 0;
        if !player && !use_region {
            return;
        }
        let state = Box::into_raw(Box::new(Frame {
            native_round: Cell::new(native.then_some(rounded)),
            use_region,
            shape: Cell::new(None),
        }));
        if SetWindowSubclass(hwnd, Some(subclass), 0, state as usize) == 0 {
            drop(Box::from_raw(state));
            return;
        }
        sync(hwnd, &*state);
    }
}

unsafe extern "system" fn subclass(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    id: usize,
    data: usize,
) -> LRESULT {
    let state = data as *mut Frame;
    unsafe {
        match msg {
            WM_SIZE | WM_DPICHANGED => sync(hwnd, &*state),
            // A fullscreen transition can change only the frame style, without WM_SIZE.
            WM_STYLECHANGED if wp as i32 == GWL_STYLE => sync(hwnd, &*state),
            WM_NCDESTROY => {
                RemoveWindowSubclass(hwnd, Some(subclass), id);
                drop(Box::from_raw(state));
            }
            _ => {}
        }
        DefSubclassProc(hwnd, msg, wp, lp)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Shape {
    width: i32,
    height: i32,
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    radius: i32,
}

fn should_round(hwnd: HWND) -> bool {
    // GPUI removes WS_CAPTION for fullscreen, including borderless video.
    unsafe {
        GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_CAPTION != 0
            && IsZoomed(hwnd) == 0
            && IsWindowArranged(hwnd) == 0
    }
}

fn sync(hwnd: HWND, frame: &Frame) {
    unsafe {
        if IsIconic(hwnd) != 0 {
            return;
        }
        let rounded = should_round(hwnd);
        if let Some(previous) = frame.native_round.get()
            && previous != rounded
        {
            // Cache before calling DWM in case it synchronously changes the frame.
            frame.native_round.set(Some(rounded));
            if !set_corners(hwnd, rounded) {
                frame.native_round.set(Some(previous));
            }
        }
        if !frame.use_region {
            return;
        }
        let state = &frame.shape;
        if !rounded {
            if state.take().is_some() {
                SetWindowRgn(hwnd, null_mut(), 1);
            }
            return;
        }
        let mut frame = RECT::default();
        let mut client = RECT::default();
        let mut origin = POINT::default();
        if GetWindowRect(hwnd, &mut frame) == 0
            || GetClientRect(hwnd, &mut client) == 0
            || ClientToScreen(hwnd, &mut origin) == 0
            || client.right <= 0
            || client.bottom <= 0
        {
            return;
        }
        let left = origin.x - frame.left;
        let top = origin.y - frame.top;
        let shape = Shape {
            width: frame.right - frame.left,
            height: frame.bottom - frame.top,
            left,
            top,
            right: left + client.right,
            bottom: top + client.bottom,
            radius: ((GetDpiForWindow(hwnd).max(96) * 8 + 48) / 96) as i32,
        };
        if state.get() == Some(shape) {
            return;
        }
        let region = shape.region();
        if region.is_null() {
            return;
        }
        // SetWindowRgn sends synchronous position messages. Cache before entering it.
        let previous = state.replace(Some(shape));
        if SetWindowRgn(hwnd, region, 1) == 0 {
            state.set(previous);
            DeleteObject(region);
        }
    }
}

impl Shape {
    fn region(self) -> HRGN {
        let Self {
            width,
            height,
            left,
            top,
            right,
            bottom,
            radius: r,
        } = self;
        unsafe {
            let region = CreateRoundRectRgn(left, top, right + 1, bottom + 1, 2 * r, 2 * r);
            if region.is_null() {
                return region;
            }
            // Keep the invisible resize gutters along each straight edge.
            for (x, y, w, h) in [
                (0, top + r, width, bottom - r),
                (left + r, 0, right - r, height),
            ] {
                let strip = CreateRectRgn(x, y, w, h);
                if strip.is_null() || CombineRgn(region, region, strip, RGN_OR) == 0 {
                    if !strip.is_null() {
                        DeleteObject(strip);
                    }
                    DeleteObject(region);
                    return null_mut();
                }
                DeleteObject(strip);
            }
            region
        }
    }
}

#[test]
fn window_mask_clips_only_corners_and_retains_resize_edges() {
    use windows_sys::Win32::Graphics::Gdi::PtInRegion;

    for scale in [1, 2, 3] {
        let s = Shape {
            width: 816 * scale,
            height: 488 * scale,
            left: 8 * scale,
            top: 0,
            right: 808 * scale,
            bottom: 480 * scale,
            radius: 8 * scale,
        };
        let mask = s.region();
        assert!(!mask.is_null());
        let contains = |x, y| unsafe { PtInRegion(mask, x, y) != 0 };
        for x in [s.left, s.right - 1] {
            for y in [s.top, s.bottom - 1] {
                assert!(!contains(x, y));
            }
            assert!(contains(x, s.top + s.radius));
            assert!(contains(x, s.bottom - s.radius - 1));
        }
        for x in [0, s.width - 1] {
            assert!(contains(x, s.height / 2));
        }
        for y in [0, s.height - 1] {
            assert!(contains(s.width / 2, y));
        }
        assert!(contains(s.left + 3 * scale, s.top + 3 * scale));
        unsafe {
            DeleteObject(mask);
        }
    }
}
