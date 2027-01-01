pub(super) mod placement;
use std::{cell::Cell, rc::Rc};

use gpui::{Pixels, Size, Window, px, size};
#[cfg(windows)]
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
    Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow},
    UI::{
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{
            GetClientRect, GetWindowRect, IsIconic, IsZoomed, SWP_NOACTIVATE, SWP_NOZORDER,
            SetWindowPos, WM_NCDESTROY, WM_SIZING,
        },
    },
};

#[cfg(windows)]
use super::hwnd;

const MIN_WIDTH: f32 = 340.;
const MIN_HEIGHT: f32 = 360.;
pub(super) const COMPACT_WIDTH: Pixels = px(520.);

#[cfg(any(target_os = "linux", test))]
fn fit_auxiliary(
    requested: Size<Pixels>,
    minimum: Size<Pixels>,
    work: Size<Pixels>,
) -> (Size<Pixels>, Size<Pixels>) {
    // Some Wayland compositors expose the full output here, including the panel.
    let available = size(
        (work.width - px(28.)).max(minimum.width).min(work.width),
        (work.height - px(80.)).max(minimum.height).min(work.height),
    );
    let limit =
        |s: Size<Pixels>| size(s.width.min(available.width), s.height.min(available.height));
    (limit(requested), limit(minimum))
}

pub(super) fn auxiliary_options(
    requested: Size<Pixels>,
    minimum: Size<Pixels>,
    cx: &gpui::App,
) -> gpui::WindowOptions {
    #[cfg(target_os = "linux")]
    let display = cx
        .active_display()
        .or_else(|| cx.primary_display())
        .or_else(|| cx.displays().into_iter().next());
    #[cfg(target_os = "linux")]
    let (requested, minimum) = display
        .as_ref()
        .map(|d| d.visible_bounds().size)
        .filter(|s| s.width > px(0.) && s.height > px(0.))
        .map(|work| fit_auxiliary(requested, minimum, work))
        .unwrap_or((requested, minimum));
    #[cfg(target_os = "linux")]
    let display_id = display.map(|d| d.id());
    #[cfg(not(target_os = "linux"))]
    let display_id = None;
    gpui::WindowOptions {
        display_id,
        window_bounds: Some(gpui::WindowBounds::Windowed(gpui::Bounds::centered(
            display_id, requested, cx,
        ))),
        window_min_size: Some(minimum),
        #[cfg(target_os = "linux")]
        app_id: Some(crate::distribution::desktop_id()),
        #[cfg(target_os = "linux")]
        window_background: gpui::WindowBackgroundAppearance::Transparent,
        ..Default::default()
    }
}

pub(super) fn minimum_size() -> Size<Pixels> {
    size(px(MIN_WIDTH), px(MIN_HEIGHT))
}

#[cfg(windows)]
pub(super) fn observe_manual_resize(window: &Window, changed: Rc<Cell<bool>>) -> Rc<Cell<bool>> {
    let manual = Rc::new(Cell::new(false));
    if let Ok(handle) = hwnd(window) {
        placement::mark(handle as _);
        let data = Rc::into_raw(Rc::new((manual.clone(), changed)));
        // The subclass owns one reference until the native window is destroyed.
        if unsafe { SetWindowSubclass(handle as HWND, Some(resize_subclass), 0, data as usize) }
            == 0
        {
            unsafe { drop(Rc::from_raw(data)) };
        }
    }
    manual
}

#[cfg(windows)]
unsafe extern "system" fn resize_subclass(
    handle: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    data: usize,
) -> LRESULT {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SC_MAXIMIZE, SC_RESTORE, WM_MOVING, WM_SYSCOMMAND,
    };
    let manual = data as *const (Rc<Cell<bool>>, Rc<Cell<bool>>);
    unsafe {
        match message {
            WM_SIZING => {
                (*manual).0.set(true);
                (*manual).1.set(true);
            }
            WM_MOVING => (*manual).1.set(true),
            WM_SYSCOMMAND if matches!((wparam & 0xfff0) as u32, SC_MAXIMIZE | SC_RESTORE) => {
                (*manual).1.set(true)
            }
            WM_NCDESTROY => {
                RemoveWindowSubclass(handle, Some(resize_subclass), id);
                drop(Rc::from_raw(manual));
            }
            _ => {}
        }
        DefSubclassProc(handle, message, wparam, lparam)
    }
}

#[cfg(windows)]
pub(super) struct FitRequest {
    handle: HWND,
    aspect: f64,
    scale: f32,
}

#[cfg(windows)]
impl FitRequest {
    pub(super) fn new(window: &Window, aspect: f64, _cx: &gpui::App) -> Option<Self> {
        if window.is_fullscreen() || window.is_maximized() || !aspect.is_finite() || aspect <= 0. {
            return None;
        }
        let handle = hwnd(window).ok()? as HWND;
        if unsafe { IsIconic(handle) } != 0 {
            return None;
        }
        Some(Self {
            handle,
            aspect,
            scale: window.scale_factor(),
        })
    }

    pub(super) fn apply(self) {
        fit_window(self.handle, self.aspect, self.scale);
    }
}

#[cfg(windows)]
fn fit_window(handle: HWND, aspect: f64, scale: f32) {
    let mut current = RECT::default();
    let mut client = RECT::default();
    let mut monitor = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..MONITORINFO::default()
    };
    unsafe {
        if IsIconic(handle) != 0
            || IsZoomed(handle) != 0
            || GetWindowRect(handle, &mut current) == 0
            || GetClientRect(handle, &mut client) == 0
            || GetMonitorInfoW(
                MonitorFromWindow(handle, MONITOR_DEFAULTTONEAREST),
                &mut monitor,
            ) == 0
        {
            return;
        }
    }
    let frame_width = ((current.right - current.left) - client.right).max(0);
    let frame_height = ((current.bottom - current.top) - client.bottom).max(0);
    let work = monitor.rcWork;
    let available = (
        work.right - work.left - frame_width,
        work.bottom - work.top - frame_height,
    );
    if available.0 <= 0 || available.1 <= 0 {
        return;
    }
    let min = (
        (MIN_WIDTH * scale).ceil() as i32,
        (MIN_HEIGHT * scale).ceil() as i32,
    );
    let (width, height) = fit_client(aspect, client.bottom, min, available);
    let width = width + frame_width;
    let height = height + frame_height;
    let x = (current.left + (current.right - current.left - width) / 2)
        .clamp(work.left, work.right - width);
    let y = (current.top + (current.bottom - current.top - height) / 2)
        .clamp(work.top, work.bottom - height);
    // Reposition even when client dimensions match if a DPI or work-area
    // change left part of the window off screen.
    if x == current.left
        && y == current.top
        && width == current.right - current.left
        && height == current.bottom - current.top
    {
        return;
    }
    unsafe {
        SetWindowPos(
            handle,
            std::ptr::null_mut(),
            x,
            y,
            width,
            height,
            SWP_NOACTIVATE | SWP_NOZORDER,
        );
    }
}

fn fit_client(aspect: f64, current_height: i32, min: (i32, i32), max: (i32, i32)) -> (i32, i32) {
    let min_width = min.0.min(max.0);
    let min_height = min.1.min(max.1);
    let min_fitted = f64::from(min_height).max(f64::from(min_width) / aspect);
    let max_fitted = f64::from(max.1).min(f64::from(max.0) / aspect);
    // Keep the current height when possible. Extremely narrow clips may leave
    // some margins on short displays so the playback controls still fit.
    let fitted = f64::from(current_height).max(min_fitted).min(max_fitted);
    (
        ((fitted * aspect).round() as i32).clamp(min_width, max.0),
        (fitted.round() as i32).clamp(min_height, max.1),
    )
}

#[cfg(unix)]
pub(super) fn observe_manual_resize(_: &Window, _: Rc<Cell<bool>>) -> Rc<Cell<bool>> {
    Rc::new(Cell::new(false))
}

#[cfg(unix)]
pub(super) struct FitRequest(pub(super) Size<Pixels>);

#[cfg(unix)]
impl FitRequest {
    pub(super) fn new(window: &Window, aspect: f64, cx: &gpui::App) -> Option<Self> {
        if window.is_fullscreen() || window.is_maximized() || !aspect.is_finite() || aspect <= 0.0 {
            return None;
        }
        let bounds = window.viewport_size();
        let available = window.display(cx)?.visible_bounds().size;
        let max = (
            f32::from(available.width) as i32,
            f32::from(available.height) as i32,
        );
        if max.0 <= 0 || max.1 <= 0 {
            return None;
        }
        let (w, h) = fit_client(
            aspect,
            f32::from(bounds.height) as i32,
            (MIN_WIDTH as i32, MIN_HEIGHT as i32),
            max,
        );
        Some(Self(size(px(w as f32), px(h as f32))))
    }
    pub(super) fn apply(self, window: &mut Window) {
        if window.viewport_size() != self.0 {
            window.resize(self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fits_portrait_and_landscape_within_monitor_work_area() {
        assert_eq!(
            fit_client(16. / 9., 540, (680, 720), (640, 480)),
            (640, 480)
        );
        assert_eq!(
            fit_client(16. / 9., 1080, (510, 540), (1536, 840)),
            (1493, 840)
        );
        let min = (340, 360);
        assert_eq!(fit_client(9. / 16., 720, min, (1920, 1000)), (405, 720));
        assert_eq!(fit_client(16. / 9., 720, min, (1920, 1000)), (1280, 720));
        assert_eq!(fit_client(16. / 9., 720, min, (1024, 620)), (1024, 576));
        assert_eq!(fit_client(1. / 3., 720, min, (1024, 620)), (340, 620));
    }
}

#[test]
fn auxiliary_windows_fit_small_logical_displays() {
    let preferred = size(px(960.), px(696.));
    let min = size(px(560.), px(390.));
    assert_eq!(
        fit_auxiliary(preferred, min, size(px(1280.), px(720.))),
        (size(px(960.), px(640.)), min)
    );
    let tiny = size(px(480.), px(320.));
    assert_eq!(fit_auxiliary(preferred, min, tiny), (tiny, tiny));
    assert_eq!(
        fit_auxiliary(preferred, min, size(px(1920.), px(1080.))),
        (preferred, min)
    );
}
