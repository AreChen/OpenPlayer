//! Native Unicode NSIS pages for the Windows installer.
//! A page owns its controls for exactly the lifetime of the NSIS child dialog.
//! The NSIS process still performs all validation, file operations and updates.

mod layout;
mod motion;
mod paint;
#[path = "../ribbons.rs"]
mod ribbons;
mod theme;
use layout::*;
use paint::Canvas;
use std::{
    cell::{Cell, RefCell},
    ffi::c_void,
    ptr::{null, null_mut},
    rc::Rc,
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::Com::CoTaskMemFree,
        UI::{
            Accessibility::NotifyWinEvent, Controls::*, HiDpi::GetDpiForWindow,
            Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*,
        },
    },
    core::w,
};

type Area = [i32; 4];
const CORNER_RADIUS: i32 = 22;
const MOTION_TIMER: usize = 0x4f50;
const SYNC_MOTION: u32 = WM_APP + 0x425;

#[derive(Clone, Copy)]
struct Scale(i32);
impl Scale {
    fn px(self, n: i32) -> i32 {
        (n * self.0 + 48) / 96
    }
    fn rect(self, [x, y, w, h]: Area) -> RECT {
        RECT {
            left: self.px(x),
            top: self.px(y),
            right: self.px(x + w),
            bottom: self.px(y + h),
        }
    }
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum Mode {
    Setup,
    Update,
    Uninstall,
    Progress,
    Done,
    Removed,
}

// Unicode NSIS pluginapi.h uses 0..9, R0..R9, CMDLINE, INSTDIR.
const INSTDIR: usize = 21;
#[derive(Clone, Copy)]
struct Vars {
    base: *mut u16,
    len: usize,
}
impl Vars {
    fn get(self, n: usize) -> String {
        // SAFETY: the NSIS host supplies at least INSTDIR+1 fixed-size buffers.
        let wide = unsafe { std::slice::from_raw_parts(self.base.add(n * self.len), self.len) };
        let end = wide.iter().position(|v| *v == 0).unwrap_or(self.len);
        String::from_utf16_lossy(&wide[..end])
    }
    fn set(self, n: usize, s: &str) {
        let data = wide(s);
        if data.len() <= self.len {
            unsafe {
                std::ptr::copy_nonoverlapping(
                    data.as_ptr(),
                    self.base.add(n * self.len),
                    data.len(),
                );
            }
        }
    }
}

struct Page {
    parent: HWND,
    child: HWND,
    scale: Scale,
    mode: Mode,
    art: std::borrow::Cow<'static, [u8]>,
    palette: &'static theme::Palette,
    vars: Vars,
    labels: [String; 20],
    path: RefCell<String>,
    first: Cell<bool>,
    second: Cell<bool>,
    progress: Cell<i32>,
    failed: Cell<bool>,
    bar: HWND,
    layer: Cell<Option<Canvas>>,
    animating: Cell<bool>,
}

impl Page {
    fn text(&self, n: usize) -> &str {
        &self.labels[n]
    }

    // The native owner-drawn button exposes its window text to assistive
    // technology. The visual label and switch remain painted separately.
    fn toggle_name(&self, id: i32) -> Vec<u16> {
        let (label, active) = if id == FIRST {
            (self.text(16), self.first.get())
        } else {
            (self.text(17), self.second.get())
        };
        let state = self.text(if active { 7 } else { 8 });
        wide(&format!("{label}, {state}"))
    }

    fn select_directory(&self) {
        unsafe extern "system" fn init(hwnd: HWND, msg: u32, _: LPARAM, data: LPARAM) -> i32 {
            if msg == BFFM_INITIALIZED {
                unsafe {
                    SendMessageW(hwnd, BFFM_SETSELECTIONW, 1, data);
                }
            }
            0
        }
        let initial = wide(&self.path.borrow());
        let title = wide(self.text(14));
        let info = BROWSEINFOW {
            hwndOwner: self.parent,
            lpszTitle: title.as_ptr(),
            ulFlags: BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE | BIF_EDITBOX,
            lpfn: Some(init),
            lParam: initial.as_ptr() as isize,
            ..Default::default()
        };
        // SAFETY: all callback data outlives the modal Windows folder picker.
        unsafe {
            let item = SHBrowseForFolderW(&info);
            if item.is_null() {
                return;
            }
            let mut buffer = vec![0u16; self.vars.len];
            let ok = SHGetPathFromIDListEx(
                item,
                buffer.as_mut_ptr(),
                buffer.len() as u32,
                GPFIDL_DEFAULT,
            );
            CoTaskMemFree(item.cast());
            if ok != 0 {
                let len = buffer.iter().position(|v| *v == 0).unwrap_or(0);
                if let Ok(mut path) = String::from_utf16(&buffer[..len])
                    && !path.is_empty()
                {
                    if !std::path::Path::new(&path)
                        .file_name()
                        .is_some_and(|n| n.eq_ignore_ascii_case("OpenPlayer"))
                    {
                        path = std::path::Path::new(&path)
                            .join("OpenPlayer")
                            .to_string_lossy()
                            .into_owned();
                    }
                    if path.encode_utf16().count() < self.vars.len {
                        *self.path.borrow_mut() = path;
                    }
                }
            }
        }
    }

    fn command(&self, id: i32) {
        unsafe {
            match id {
                CLOSE | ACCEPT if self.failed.get() => {
                    let cancel = GetDlgItem(self.parent, IDCANCEL);
                    PostMessageW(self.parent, WM_COMMAND, IDCANCEL as usize, cancel as isize);
                    return;
                }
                DIRECTORY => self.select_directory(),
                FIRST => self.first.set(!self.first.get()),
                SECOND => self.second.set(!self.second.get()),
                BACK | CLOSE if !matches!(self.mode, Mode::Done | Mode::Removed) => {
                    PostMessageW(self.parent, WM_CLOSE, 0, 0);
                    return;
                }
                MINIMIZE => {
                    ShowWindow(self.parent, SW_MINIMIZE);
                    return;
                }
                ACCEPT | CLOSE if self.mode != Mode::Progress => {
                    if id == CLOSE {
                        self.first.set(false);
                        self.second.set(false);
                    }
                    self.save();
                    if matches!(self.mode, Mode::Update | Mode::Uninstall) {
                        // Only a deliberate click or keyboard activation of
                        // our visible action can confirm a rollback or removal.
                        self.vars.set(9, "confirmed");
                    }
                    let next = GetDlgItem(self.parent, IDOK);
                    PostMessageW(self.parent, WM_COMMAND, IDOK as usize, next as isize);
                    return;
                }
                _ => return,
            }
            self.save();
            let button = GetDlgItem(self.child, id);
            if matches!(id, FIRST | SECOND) {
                SetWindowTextW(button, self.toggle_name(id).as_ptr());
                NotifyWinEvent(
                    EVENT_OBJECT_NAMECHANGE,
                    button,
                    OBJID_CLIENT,
                    CHILDID_SELF as i32,
                );
            }
            InvalidateRect(button, null(), 0);
        }
    }
    fn save(&self) {
        if self.mode == Mode::Setup {
            self.vars.set(INSTDIR, &self.path.borrow());
        }
        // R7/R8 are read by the NSIS leave callbacks before the next page.
        self.vars.set(17, if self.first.get() { "1" } else { "0" });
        self.vars.set(18, if self.second.get() { "1" } else { "0" });
    }

    fn show(&self) -> bool {
        let width = self.scale.px(740);
        let height = self.scale.px(416);
        unsafe {
            let style = (GetWindowLongW(self.parent, GWL_STYLE) as u32
                & !(WS_CAPTION | WS_THICKFRAME | WS_DLGFRAME))
                | WS_POPUP
                | WS_MINIMIZEBOX
                | WS_CLIPCHILDREN;
            SetWindowLongW(self.parent, GWL_STYLE, style as i32);
            let mut r = RECT::default();
            GetWindowRect(self.parent, &mut r);
            SetWindowPos(
                self.parent,
                null_mut(),
                r.left + (r.right - r.left - width) / 2,
                r.top + (r.bottom - r.top - height) / 2,
                width,
                height,
                SWP_NOZORDER | SWP_FRAMECHANGED | SWP_NOACTIVATE,
            );
            // A hidden progress control still receives real NSIS PBM messages.
            if self.mode == Mode::Progress {
                let mut control = GetWindow(self.child, GW_CHILD);
                while !control.is_null() {
                    ShowWindow(control, SW_HIDE);
                    control = GetWindow(control, GW_HWNDNEXT);
                }
                SetTimer(self.child, 2, 100, None);
            }
            self.hide_shell();
            SetWindowPos(self.child, HWND_TOP, 0, 0, width, height, SWP_NOACTIVATE);
            for (id, area, label) in self.controls() {
                let r = self.scale.rect(area);
                let mut style = WS_CHILD | WS_TABSTOP | BS_OWNERDRAW as u32;
                if self.mode != Mode::Progress || id == MINIMIZE {
                    style |= WS_VISIBLE;
                }
                let name = if matches!(id, FIRST | SECOND) {
                    self.toggle_name(id)
                } else {
                    wide(label)
                };
                let button = CreateWindowExW(
                    0,
                    w!("BUTTON"),
                    name.as_ptr(),
                    style,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    self.child,
                    id as _,
                    null_mut(),
                    null(),
                );
                if button.is_null() {
                    return false;
                }
                if id == FIRST && self.text(0) == "disabled" {
                    EnableWindow(button, 0);
                }
                SetWindowSubclass(button, Some(control_proc), 1, 0);
            }
            // Keep NSIS and its native controls as the actual window. Only
            // compositing changes, so tab order, accelerators and focus remain.
            let ex = GetWindowLongW(self.parent, GWL_EXSTYLE) as u32;
            if ex & WS_EX_LAYERED == 0 {
                SetWindowRgn(self.parent, null_mut(), 0);
                SetWindowLongW(self.parent, GWL_EXSTYLE, (ex | WS_EX_LAYERED) as i32);
            }
            self.rebuild_layer();
            // Only the top-level window is notified about minimization and
            // Windows accessibility preferences. One subscription per page.
            if SetWindowSubclass(self.parent, Some(motion_observer), self.child as usize, 0) != 0 {
                PostMessageW(self.child, SYNC_MOTION, 0, 0);
            }
            SetTimer(self.child, 1, 10, None);
            InvalidateRect(self.child, null(), 1);
            true
        }
    }

    fn rebuild_layer(&self) {
        let mut canvas = Canvas::new(self, self.scale.rect([0, 0, 740, 416]));
        if let Some(c) = canvas.as_mut() {
            self.draw(c);
            c.round_window();
            for (id, area, _) in self.controls() {
                // SAFETY: controls are children of this page and belong to
                // this thread. The parent can still be hidden on first paint.
                let button = unsafe { GetDlgItem(self.child, id) };
                if unsafe { GetWindowLongW(button, GWL_STYLE) } as u32 & WS_VISIBLE == 0 {
                    continue;
                }
                let rect = self.scale.rect(area);
                if let Some(mut part) = Canvas::new(self, rect) {
                    let focus = unsafe { GetFocus() } == button;
                    self.draw_button(&mut part, id, focus, hovered(button), false);
                    c.update_button(rect, &mut part);
                }
            }
            if self.animating.get() {
                c.particles(Some(motion::phase()));
            }
        }
        self.present_layer(canvas);
    }

    fn present_layer(&self, canvas: Option<Canvas>) {
        if let Some(c) = canvas
            && c.composite(self.parent)
        {
            self.layer.set(Some(c));
            return;
        }
        // A display driver may reject per-pixel alpha. Preserve an operable
        // installer through the ordinary GDI paint path in that case.
        self.layer.set(None);
        self.stop_motion();
        unsafe {
            let ex = GetWindowLongW(self.parent, GWL_EXSTYLE) as u32;
            SetWindowLongW(self.parent, GWL_EXSTYLE, (ex & !WS_EX_LAYERED) as i32);
            let diameter = self.scale.px(CORNER_RADIUS * 2);
            let region = CreateRoundRectRgn(
                0,
                0,
                self.scale.px(740) + 1,
                self.scale.px(416) + 1,
                diameter,
                diameter,
            );
            if !region.is_null() && SetWindowRgn(self.parent, region, 1) == 0 {
                DeleteObject(region);
            }
            InvalidateRect(self.child, null(), 1);
        }
    }

    fn stop_motion(&self) {
        if self.animating.replace(false) {
            unsafe { KillTimer(self.child, MOTION_TIMER) };
        }
    }

    fn visible(&self) -> bool {
        unsafe { IsWindowVisible(self.child) != 0 && IsIconic(self.parent) == 0 }
    }

    fn sync_motion(&self) {
        let mut enabled = 0_i32;
        let visible = self.visible();
        let animate = visible
            && unsafe {
                GetWindowLongW(self.parent, GWL_EXSTYLE) as u32 & WS_EX_LAYERED != 0
                    && SystemParametersInfoW(
                        SPI_GETCLIENTAREAANIMATION,
                        0,
                        (&raw mut enabled).cast(),
                        0,
                    ) != 0
                    && enabled != 0
            };
        if animate && !self.animating.get() {
            // WM_TIMER is coalesced and low priority. Use elapsed time so a
            // busy installer never needs to catch up on skipped frames.
            self.animating
                .set(unsafe { SetTimer(self.child, MOTION_TIMER, 33, None) } != 0);
        } else if !animate {
            self.stop_motion();
            if let Some(mut c) = self.layer.take() {
                c.particles(None);
                if visible {
                    c.present_particles(self.parent);
                }
                self.layer.set(Some(c));
            }
        }
    }

    fn motion_frame(&self) {
        if !self.animating.get() || !self.visible() {
            self.stop_motion();
            return;
        }
        if let Some(mut c) = self.layer.take() {
            c.particles(Some(motion::phase()));
            if !c.present_particles(self.parent) {
                // Keep the static UI on systems without dirty-rect updates.
                c.particles(None);
                self.stop_motion();
            }
            self.layer.set(Some(c));
        }
    }

    fn refresh_progress(&self) {
        if self.layer.take().is_some() {
            self.rebuild_layer();
        } else {
            unsafe { InvalidateRect(self.child, null(), 0) };
        }
    }

    fn hide_shell(&self) {
        unsafe {
            // MUI can show the header and action buttons again on page
            // transitions. Leave the placeholder for its next dialog intact.
            let mut item = GetWindow(self.parent, GW_CHILD);
            while !item.is_null() {
                if item != self.child && GetDlgCtrlID(item) != 1018 {
                    ShowWindow(item, SW_HIDE);
                    SetWindowPos(
                        item,
                        null_mut(),
                        -5000,
                        -5000,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
                    );
                }
                item = GetWindow(item, GW_HWNDNEXT);
            }
        }
    }
    fn tick(&self, id: usize) {
        unsafe {
            if id == 1 {
                KillTimer(self.child, 1);
                // nsDialogs positions its child after its creation callback.
                SetWindowPos(
                    self.child,
                    HWND_TOP,
                    0,
                    0,
                    self.scale.px(740),
                    self.scale.px(416),
                    SWP_NOACTIVATE,
                );
                self.hide_shell();
                if self.mode != Mode::Progress {
                    let default = if self.mode == Mode::Uninstall {
                        BACK
                    } else {
                        ACCEPT
                    };
                    SetFocus(GetDlgItem(self.child, default));
                }
            } else if self.mode == Mode::Progress
                && IsWindowEnabled(GetDlgItem(self.parent, IDCANCEL)) != 0
                && IsWindowEnabled(GetDlgItem(self.parent, IDOK)) == 0
            {
                // After Abort NSIS re-enables Cancel and waits for it before
                // .onInstFailed. Do not leave a failed, unclosable progress page.
                KillTimer(self.child, 2);
                self.failed.set(true);
                self.hide_shell();
                let close = GetDlgItem(self.child, ACCEPT);
                ShowWindow(close, SW_SHOW);
                ShowWindow(GetDlgItem(self.child, CLOSE), SW_SHOW);
                SetFocus(close);
                self.refresh_progress();
            } else if !self.bar.is_null() {
                let end = SendMessageW(self.bar, PBM_GETRANGE, 0, 0);
                let now = SendMessageW(self.bar, PBM_GETPOS, 0, 0);
                let value = (now.saturating_mul(100) / end.max(1)).clamp(0, 99) as i32;
                if value != self.progress.replace(value) {
                    self.refresh_progress();
                }
            }
        }
    }
}

unsafe extern "system" fn motion_observer(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    child: usize,
    _: usize,
) -> LRESULT {
    unsafe {
        if matches!(msg, WM_SHOWWINDOW | WM_SIZE | WM_SETTINGCHANGE) {
            // Inspect visibility after Windows has applied the new state.
            PostMessageW(child as HWND, SYNC_MOTION, 0, 0);
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}

fn hovered(button: HWND) -> bool {
    let mut rect = RECT::default();
    let mut pt = POINT::default();
    unsafe {
        GetWindowRect(button, &mut rect);
        GetCursorPos(&mut pt);
        PtInRect(&rect, pt) != 0 && IsWindowEnabled(button) != 0
    }
}

unsafe extern "system" fn control_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    unsafe {
        match msg {
            WM_SETCURSOR => {
                SetCursor(LoadCursorW(null_mut(), IDC_HAND));
                return 1;
            }
            WM_MOUSEMOVE => {
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                track.dwFlags = TME_QUERY;
                if TrackMouseEvent(&mut track) == 0 || track.dwFlags & TME_LEAVE == 0 {
                    track.dwFlags = TME_LEAVE;
                    track.hwndTrack = hwnd;
                    TrackMouseEvent(&mut track);
                    InvalidateRect(hwnd, null(), 0);
                }
            }
            WM_MOUSELEAVE | WM_SETFOCUS | WM_KILLFOCUS => {
                InvalidateRect(hwnd, null(), 0);
            }
            WM_NCDESTROY => {
                RemoveWindowSubclass(hwnd, Some(control_proc), 1);
            }
            _ => {}
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}

unsafe extern "system" fn page_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    data: usize,
) -> LRESULT {
    let ptr = data as *const Page;
    // SAFETY: the window owns one strong reference until WM_NCDESTROY.
    // Take a temporary reference because the picker can run a nested loop.
    unsafe {
        Rc::increment_strong_count(ptr);
        let page = Rc::from_raw(ptr);
        match msg {
            WM_SHOWWINDOW => {
                PostMessageW(hwnd, SYNC_MOTION, 0, 0);
            }
            SYNC_MOTION => {
                page.sync_motion();
                return 0;
            }
            WM_TIMER if w == MOTION_TIMER => {
                page.motion_frame();
                return 0;
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                // The compositor retains the layered image on exposure. Only
                // the fallback window needs its background painted again.
                if GetWindowLongW(page.parent, GWL_EXSTYLE) as u32 & WS_EX_LAYERED == 0
                    && let Some(mut c) = Canvas::new(&page, page.scale.rect([0, 0, 740, 416]))
                {
                    page.draw(&mut c);
                    c.present(dc);
                }
                EndPaint(hwnd, &ps);
                return 0;
            }
            WM_ERASEBKGND => return 1,
            WM_DRAWITEM if w >= MINIMIZE as usize && w <= ACCEPT as usize && l != 0 => {
                let item = &*(l as *const DRAWITEMSTRUCT);
                let mut rect = RECT::default();
                GetWindowRect(item.hwndItem, &mut rect);
                MapWindowPoints(null_mut(), hwnd, (&raw mut rect).cast(), 2);
                if let Some(mut c) = Canvas::new(&page, rect) {
                    let focus =
                        item.itemState & ODS_FOCUS != 0 && item.itemState & ODS_NOFOCUSRECT == 0;
                    page.draw_button(
                        &mut c,
                        w as i32,
                        focus,
                        hovered(item.hwndItem),
                        item.itemState & ODS_SELECTED != 0,
                    );
                    if let Some(mut layer) = page.layer.take() {
                        layer.update_button(rect, &mut c);
                        page.present_layer(Some(layer));
                    } else {
                        c.present(item.hDC);
                    }
                }
                return 1;
            }
            WM_COMMAND if (MINIMIZE..=ACCEPT).contains(&(w as i32)) => {
                page.command(w as i32);
                return 1;
            }
            WM_TIMER if w == 1 || w == 2 => {
                page.tick(w);
                return 0;
            }
            WM_LBUTTONDOWN => {
                ReleaseCapture();
                SendMessageW(page.parent, WM_NCLBUTTONDOWN, HTCAPTION as usize, 0);
                return 0;
            }
            WM_NCDESTROY => {
                page.stop_motion();
                RemoveWindowSubclass(page.parent, Some(motion_observer), hwnd as usize);
                RemoveWindowSubclass(hwnd, Some(page_proc), 1);
                drop(Rc::from_raw(ptr));
            }
            _ => {}
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}

/// # Safety
/// Called by Unicode NSIS with its pluginapi.h variable array and dialog
/// handles. /NOUNLOAD keeps the subclass procedures resident for the wizard.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Skin(
    parent: HWND,
    len: i32,
    variables: *mut u16,
    _stack: *mut c_void,
    _extra: *mut c_void,
) {
    if parent.is_null() || variables.is_null() || len <= 0 {
        return;
    }
    let vars = Vars {
        base: variables,
        len: len as usize,
    };
    let labels = std::array::from_fn(|i| vars.get(i));
    let mode = match labels[10].as_str() {
        "setup" => Mode::Setup,
        "update" => Mode::Update,
        "uninstall" => Mode::Uninstall,
        "progress" => Mode::Progress,
        "done" => Mode::Done,
        "removed" => Mode::Removed,
        _ => return,
    };
    let child = labels[11].parse::<isize>().unwrap_or(0) as HWND;
    if child.is_null() || unsafe { GetParent(child) } != parent {
        return;
    }
    let mut monitor = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let dpi = unsafe { GetDpiForWindow(parent) }.max(96) as i32;
    let mut scale = Scale(dpi);
    if unsafe {
        GetMonitorInfoW(
            MonitorFromWindow(parent, MONITOR_DEFAULTTONEAREST),
            &mut monitor,
        )
    } != 0
    {
        let r = monitor.rcWork;
        scale = Scale(
            dpi.min((r.right - r.left) * 96 / 740)
                .min((r.bottom - r.top) * 96 / 416)
                .max(72),
        );
    }
    let theme = theme::Theme::for_operation(&labels[6]);
    let page = Rc::new(Page {
        parent,
        child,
        scale,
        mode,
        art: theme.background(),
        palette: theme.palette(),
        vars,
        path: RefCell::new(vars.get(INSTDIR)),
        first: Cell::new(
            matches!(mode, Mode::Setup | Mode::Update | Mode::Done) && labels[0] == "1",
        ),
        second: Cell::new(false),
        progress: Cell::new(0),
        failed: Cell::new(false),
        layer: Cell::new(None),
        animating: Cell::new(false),
        bar: unsafe { FindWindowExW(child, null_mut(), w!("msctls_progress32"), null()) },
        labels,
    });
    let ptr = Rc::into_raw(page.clone());
    if unsafe { SetWindowSubclass(child, Some(page_proc), 1, ptr as usize) } == 0 {
        unsafe { drop(Rc::from_raw(ptr)) };
        return;
    }
    page.save();
    if page.show() {
        vars.set(4, "ready");
    }
}
