//! Display-relative placement. Thanks to takagen99 for the window memory proposal (PR #12).
use super::{MIN_HEIGHT, MIN_WIDTH};
use anyhow::{Result, ensure};
use gpui::{App, Bounds, DisplayId, Pixels, Window, WindowBounds, point, px, size};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub(in crate::player) struct Layout {
    pub enabled: bool,
    pub saved: Option<Saved>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(in crate::player) struct Saved {
    display_id: String,
    center_x: f32,
    center_y: f32,
    width: f32,
    height: f32,
    maximized: bool,
}
#[derive(Clone, Copy, Debug, Serialize, PartialEq)]
pub(in crate::player) struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}
impl From<Bounds<Pixels>> for Rect {
    fn from(b: Bounds<Pixels>) -> Self {
        Self {
            x: b.origin.x.into(),
            y: b.origin.y.into(),
            width: b.size.width.into(),
            height: b.size.height.into(),
        }
    }
}
impl Rect {
    fn bounds(self) -> Bounds<Pixels> {
        Bounds::new(
            point(px(self.x), px(self.y)),
            size(px(self.width), px(self.height)),
        )
    }
    fn clamp(mut self, area: Rect) -> Self {
        self.width = self.width.max(MIN_WIDTH).min(area.width);
        self.height = self.height.max(MIN_HEIGHT).min(area.height);
        self.x = self
            .x
            .clamp(area.x, area.x + (area.width - self.width).max(0.));
        self.y = self
            .y
            .clamp(area.y, area.y + (area.height - self.height).max(0.));
        self
    }
    fn visible(self, area: Rect) -> bool {
        (self.x + self.width).min(area.x + area.width) - self.x.max(area.x) >= 80.
            && self.y >= area.y - 8.
            && self.y + 32. <= area.y + area.height
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::player) struct Screen {
    pub display_id: String,
    pub primary: bool,
    pub work_area: Rect,
    pub scale_factor: Option<f32>,
    #[serde(skip)]
    pub native: DisplayId,
}

pub(in crate::player) fn screens(cx: &App) -> Vec<Screen> {
    let primary = cx.primary_display().map(|d| d.id());
    let mut screens: Vec<_> = cx
        .displays()
        .iter()
        .filter_map(|d| {
            let work_area = Rect::from(d.visible_bounds());
            if work_area.width <= 0. || work_area.height <= 0. {
                return None;
            }
            let native = d.id();
            #[cfg(windows)]
            let scale_factor = {
                use windows_sys::Win32::Graphics::Gdi::*;
                let mut m = MONITORINFO {
                    cbSize: size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                (unsafe { GetMonitorInfoW(u64::from(native) as _, &mut m) } != 0)
                    .then(|| (m.rcWork.right - m.rcWork.left) as f32 / work_area.width)
            };
            #[cfg(unix)]
            let scale_factor = None;
            Some(Screen {
                display_id: d
                    .uuid()
                    .map(|v| v.to_string())
                    .unwrap_or_else(|_| format!("screen-{}", u64::from(native))),
                primary: Some(native) == primary,
                work_area,
                scale_factor,
                native,
            })
        })
        .collect();
    screens.sort_by_key(|s| !s.primary);
    screens
}

fn capture(rect: Rect, screen: &Screen, maximized: bool) -> Option<Saved> {
    let a = screen.work_area;
    if rect.width < 100. || rect.height < 100. || !rect.visible(a) {
        return None;
    }
    Some(Saved {
        display_id: screen.display_id.clone(),
        width: rect.width,
        height: rect.height,
        maximized,
        center_x: (rect.x + rect.width / 2. - a.x) / a.width,
        center_y: (rect.y + rect.height / 2. - a.y) / a.height,
    })
}
fn restore(saved: Option<&Saved>, screen: &Screen) -> Rect {
    let work = screen.work_area;
    let (width, height) = saved.map_or((1280., 720.), |s| (s.width, s.height));
    let (x, y) = saved
        .filter(|s| s.display_id == screen.display_id)
        .map_or((0.5, 0.5), |s| (s.center_x, s.center_y));
    Rect {
        x: work.x + work.width * x - width / 2.,
        y: work.y + work.height * y - height / 2.,
        width,
        height,
    }
    .clamp(work)
}
pub(in crate::player) struct Launch {
    pub bounds: WindowBounds,
    pub display_id: Option<DisplayId>,
    #[cfg(target_os = "linux")]
    pub restore_position: bool,
}

#[cfg(any(target_os = "linux", test))]
fn restore_position(layout: &Layout, screen: &Screen) -> bool {
    layout.enabled
        && layout
            .saved
            .as_ref()
            .is_some_and(|s| s.display_id == screen.display_id)
}

pub(in crate::player) fn launch(layout: &Layout, media: bool, cx: &App) -> Launch {
    let list = screens(cx);
    let saved = layout.saved.as_ref().filter(|_| layout.enabled);
    let Some(screen) = saved
        .and_then(|m| list.iter().find(|d| d.display_id == m.display_id))
        .or_else(|| list.first())
    else {
        return Launch {
            bounds: WindowBounds::Windowed(Bounds::centered(None, size(px(1280.), px(720.)), cx)),
            display_id: None,
            #[cfg(target_os = "linux")]
            restore_position: false,
        };
    };
    let rect = restore(saved, screen);
    #[cfg(windows)]
    let rect = cascade(rect, screen);
    let maximize = !media && saved.is_some_and(|s| s.maximized);
    let bounds = if maximize {
        WindowBounds::Maximized(rect.bounds())
    } else {
        WindowBounds::Windowed(rect.bounds())
    };
    Launch {
        bounds,
        display_id: Some(screen.native),
        #[cfg(target_os = "linux")]
        restore_position: restore_position(layout, screen),
    }
}

#[cfg(windows)]
const MARKER: *const u16 = windows_sys::w!("OpenPlayer.MainWindow.3");
#[cfg(windows)]
pub(super) fn mark(hwnd: windows_sys::Win32::Foundation::HWND) {
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::SetPropW(
            hwnd,
            MARKER,
            std::ptr::dangling_mut::<u8>() as _,
        );
    }
}
#[cfg(windows)]
fn cascade(rect: Rect, screen: &Screen) -> Rect {
    use windows_sys::Win32::{Foundation::*, UI::WindowsAndMessaging::*};
    unsafe extern "system" fn collect(hwnd: HWND, ptr: LPARAM) -> i32 {
        let mut r = RECT::default();
        unsafe {
            if !GetPropW(hwnd, MARKER).is_null()
                && IsWindowVisible(hwnd) != 0
                && IsIconic(hwnd) == 0
                && GetWindowRect(hwnd, &mut r) != 0
            {
                (*(ptr as *mut Vec<RECT>)).push(r);
            }
        }
        1
    }
    let mut occupied: Vec<RECT> = Vec::new();
    unsafe {
        EnumWindows(Some(collect), &mut occupied as *mut _ as isize);
    }
    let scale = screen.scale_factor.unwrap_or(1.);
    for delta in [0., 24., 48., 72., 96., 120., -24., -48., -72., -96.] {
        let candidate = Rect {
            x: rect.x + delta,
            y: rect.y + delta,
            ..rect
        }
        .clamp(screen.work_area);
        if !occupied.iter().any(|w| {
            (w.left as f32 / scale - candidate.x).abs() < 16.
                && (w.top as f32 / scale - candidate.y).abs() < 16.
        }) {
            return candidate;
        }
    }
    rect
}

/// Move a new window to its remembered place. GPUI asks for that position when it creates the
/// window, but GNOME's window manager places a new X11 window itself unless told otherwise.
#[cfg(target_os = "linux")]
pub(in crate::player) fn settle(launch: &Launch, window: &Window) {
    if launch.restore_position
        && let WindowBounds::Windowed(b) = &launch.bounds
        && position_supported(window)
    {
        let _ = crate::player::unix_window::place(
            window,
            b.origin.x.into(),
            b.origin.y.into(),
            b.size.height.into(),
        );
    }
}
fn current<'a>(window: &Window, cx: &App, list: &'a [Screen]) -> Option<&'a Screen> {
    window
        .display(cx)
        .and_then(|d| list.iter().find(|s| s.native == d.id()))
        .or_else(|| list.first())
}
pub(in crate::player) fn snapshot(window: &Window, cx: &App) -> Option<Saved> {
    if window.is_fullscreen() {
        return None;
    }
    #[cfg(windows)]
    if unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::IsIconic(crate::player::hwnd(window).ok()? as _)
    } != 0
    {
        return None;
    }
    #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
    let mut bounds = match window.window_bounds() {
        WindowBounds::Windowed(b) | WindowBounds::Maximized(b) => b,
        _ => return None,
    };
    #[cfg(target_os = "linux")]
    if !window.is_maximized()
        && let Ok(Some((x, y))) = crate::player::unix_window::origin(window)
    {
        bounds.origin = point(px(x), px(y));
    }
    let list = screens(cx);
    capture(
        bounds.into(),
        current(window, cx, &list)?,
        window.is_maximized(),
    )
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub(in crate::player) struct Request {
    pub display_id: Option<String>,
    pub x: Option<f32>,
    pub y: Option<f32>,
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub state: Option<String>,
}
pub(in crate::player) fn query(window: &Window, cx: &App) -> Value {
    let list = screens(cx);
    let current = current(window, cx, &list);
    #[cfg(windows)]
    let minimized = crate::player::hwnd(window).is_ok_and(|hwnd| unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::IsIconic(hwnd as _) != 0
    });
    #[cfg(unix)]
    let minimized = false;
    let state = if minimized {
        "minimized"
    } else if window.is_fullscreen() {
        "fullscreen"
    } else if window.is_maximized() {
        "maximized"
    } else {
        "normal"
    };
    json!({"state":state,"bounds":Rect::from(window.bounds()),"displayId":current.map(|s|&s.display_id),"scaleFactor":window.scale_factor(),"positionSupported":position_supported(window)})
}

pub(in crate::player) fn position_supported(_window: &Window) -> bool {
    #[cfg(target_os = "linux")]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        HasWindowHandle::window_handle(_window).is_ok_and(|h| {
            matches!(
                h.as_raw(),
                RawWindowHandle::Xcb(_) | RawWindowHandle::Xlib(_)
            )
        })
    }
    #[cfg(not(target_os = "linux"))]
    true
}

pub(in crate::player) fn apply(req: Request, window: &mut Window, cx: &App) -> Result<Value> {
    let list = screens(cx);
    let target = if let Some(id) = &req.display_id {
        list.iter().find(|s| &s.display_id == id)
    } else {
        current(window, cx, &list)
    }
    .ok_or_else(|| anyhow::anyhow!("Unknown displayId"))?;
    let state = req.state.as_deref().unwrap_or("normal");
    ensure!(
        matches!(
            state,
            "normal" | "maximized" | "minimized" | "fullscreen" | "restore"
        ),
        "Invalid window state"
    );
    let bounds = match window.window_bounds() {
        WindowBounds::Windowed(b) | WindowBounds::Maximized(b) | WindowBounds::Fullscreen(b) => {
            Rect::from(b)
        }
    };
    let width = req.width.unwrap_or(bounds.width);
    let height = req.height.unwrap_or(bounds.height);
    ensure!(
        width.is_finite() && height.is_finite() && width > 0. && height > 0.,
        "Invalid dimensions"
    );
    let area = target.work_area;
    let centered = req.display_id.is_some();
    let x = req.x.unwrap_or(if centered {
        area.x + (area.width - width) / 2.
    } else {
        bounds.x
    });
    let y = req.y.unwrap_or(if centered {
        area.y + (area.height - height) / 2.
    } else {
        bounds.y
    });
    ensure!(x.is_finite() && y.is_finite(), "Invalid coordinates");
    let rect = Rect {
        x,
        y,
        width,
        height,
    }
    .clamp(area);
    let move_window = centered
        || req.x.is_some()
        || req.y.is_some()
        || req.width.is_some()
        || req.height.is_some();
    if window.is_fullscreen() && (state != "fullscreen" || move_window) {
        window.toggle_fullscreen();
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        let handle = crate::player::hwnd(window)? as _;
        unsafe {
            if (move_window || matches!(state, "restore" | "normal"))
                && (IsIconic(handle) != 0 || IsZoomed(handle) != 0)
            {
                ShowWindowAsync(handle, SW_RESTORE);
            }
            if move_window {
                let scale = target.scale_factor.unwrap_or(1.);
                let device = |n: f32| (n * scale).round() as i32;
                // GPUI reports the client area. Include the invisible resize borders in the native frame.
                use windows_sys::Win32::{
                    Foundation::{POINT, RECT},
                    Graphics::Gdi::ClientToScreen,
                };
                let mut outer = RECT::default();
                let mut client = RECT::default();
                let mut origin = POINT::default();
                ensure!(
                    GetWindowRect(handle, &mut outer) != 0
                        && GetClientRect(handle, &mut client) != 0
                        && ClientToScreen(handle, &mut origin) != 0,
                    "Cannot measure window frame"
                );
                let inset = |value: i32| device(value as f32 / window.scale_factor());
                ensure!(
                    SetWindowPos(
                        handle,
                        std::ptr::null_mut(),
                        device(rect.x) + inset(outer.left - origin.x),
                        device(rect.y) + inset(outer.top - origin.y),
                        device(rect.width) + inset(outer.right - outer.left - client.right),
                        device(rect.height) + inset(outer.bottom - outer.top - client.bottom),
                        SWP_NOACTIVATE | SWP_NOZORDER | SWP_ASYNCWINDOWPOS
                    ) != 0,
                    "SetWindowPos failed"
                );
            }
            match state {
                "maximized" => {
                    ShowWindowAsync(handle, SW_MAXIMIZE);
                }
                "minimized" => {
                    ShowWindowAsync(handle, SW_MINIMIZE);
                }
                _ => {}
            }
        }
    }
    #[cfg(unix)]
    {
        if window.is_maximized() && (move_window || matches!(state, "normal" | "restore")) {
            window.zoom_window();
        }
        if move_window {
            window.resize(rect.bounds().size);
            if position_supported(window) {
                crate::player::unix_window::place(window, rect.x, rect.y, rect.height)?;
            }
        }
        if state == "maximized" && !window.is_maximized() {
            window.zoom_window();
        }
        if state == "minimized" {
            window.minimize_window();
        }
        if state == "restore" {
            window.activate_window();
        }
    }
    if state == "fullscreen" && !window.is_fullscreen() {
        window.toggle_fullscreen();
    }
    Ok(
        json!({"accepted":true,"displayId":target.display_id,"requestedBounds":rect,"state":state,"positionSupported":position_supported(window)}),
    )
}

pub(in crate::player) fn rescue(window: &mut Window, cx: &App) {
    if window.is_fullscreen() || window.is_maximized() || !position_supported(window) {
        return;
    }
    #[cfg(windows)]
    if crate::player::hwnd(window).is_ok_and(|hwnd| unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::IsIconic(hwnd as _) != 0
    }) {
        return;
    }
    let list = screens(cx);
    let rect = Rect::from(window.bounds());
    if list.iter().any(|s| rect.visible(s.work_area)) {
        return;
    }
    if let Some(primary) = list.first() {
        let _ = apply(
            Request {
                display_id: Some(primary.display_id.clone()),
                ..Default::default()
            },
            window,
            cx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn display(id: &str, x: f32, w: f32) -> Screen {
        Screen {
            display_id: id.into(),
            native: DisplayId::new(1),
            primary: x == 0.,
            scale_factor: None,
            work_area: Rect {
                x,
                y: 0.,
                width: w,
                height: 900.,
            },
        }
    }

    #[test]
    fn only_explicit_positions_on_the_remembered_display_override_the_window_manager() {
        let screen = display("internal", 0., 1280.);
        let mut layout = Layout::default();
        assert!(!restore_position(&layout, &screen));
        layout.enabled = true;
        assert!(!restore_position(&layout, &screen));
        layout.saved = capture(restore(None, &screen), &screen, false);
        assert!(restore_position(&layout, &screen));
        assert!(!restore_position(&layout, &display("other", 0., 1280.)));
        layout.enabled = false;
        assert!(!restore_position(&layout, &screen));
    }

    #[test]
    fn disconnect_and_reconnect_preserves_relative_position() {
        let secondary = display("projector", -1600., 1600.);
        let rect = Rect {
            x: -1180.,
            y: 50.,
            width: 880.,
            height: 540.,
        };
        let saved = capture(rect, &secondary, true).unwrap();
        assert!(saved.maximized);
        let primary = display("laptop", 0., 1280.);
        let fallback = restore(Some(&saved), &primary);
        assert_eq!(
            fallback,
            Rect {
                x: 200.,
                y: 180.,
                width: 880.,
                height: 540.
            }
        );
        assert_eq!(restore(Some(&saved), &secondary), rect);
        let moved = display("projector", 1280., 1600.);
        assert_eq!(restore(Some(&saved), &moved).x, 1700.);
    }

    #[test]
    fn scaled_work_area_clamps_both_edges_and_preserves_size_if_possible() {
        let d = display("monitor", 0., 2400.);
        let mut m = capture(
            Rect {
                x: 1200.,
                y: 120.,
                width: 1200.,
                height: 720.,
            },
            &d,
            false,
        )
        .unwrap();
        let compact = display("monitor", 0., 1000.);
        let next = restore(Some(&m), &compact);
        assert_eq!((next.width, next.x), (1000., 0.));
        m.width = 640.;
        assert_eq!(restore(Some(&m), &compact).width, 640.);
        assert!(!Layout::default().enabled);
        assert!(
            capture(
                Rect {
                    x: -32000.,
                    y: -32000.,
                    width: 1.,
                    height: 1.
                },
                &d,
                false
            )
            .is_none()
        );
    }
}
