use gpui::Window;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

#[cfg(target_os = "macos")]
pub(super) fn video_corners() -> impl gpui::IntoElement {
    use gpui::{Bounds, BoxShadow, ContentMask, Styled, canvas, point, px, size};
    use objc2_foundation::NSProcessInfo;

    // Leave the window mask, shadow and resize handles to AppKit. Soften
    // only the four small patches where bright video meets the native curve.
    static CORNER: std::sync::LazyLock<f32> = std::sync::LazyLock::new(|| {
        if NSProcessInfo::processInfo()
            .operatingSystemVersion()
            .majorVersion
            >= 26
        {
            20.
        } else {
            10.
        }
    });
    canvas(
        |_, _, _| (),
        |bounds, _, window, _| {
            // AppKit uses a continuous curve. Place the circular fade
            // outside the straight sides so there is no second outline.
            let reach = px(*CORNER);
            let radius = reach + px(4.);
            let edge = BoxShadow::new(px(0.), px(0.), gpui::rgba(0x0000009a).into())
                .spread_radius(px(1.25))
                .blur_radius(px(1.))
                .inset();
            for x in [bounds.left(), bounds.right() - reach] {
                for y in [bounds.top(), bounds.bottom() - reach] {
                    let mask = ContentMask {
                        bounds: Bounds::new(point(x, y), size(reach, reach)),
                    };
                    window.with_content_mask(Some(mask), |window| {
                        window.paint_inset_shadows(
                            bounds.dilate(px(3.)),
                            radius.into(),
                            std::slice::from_ref(&edge),
                        );
                    });
                }
            }
        },
    )
    .absolute()
    .inset_0()
}

pub(super) fn set_above(window: &Window, above: bool) -> anyhow::Result<()> {
    let handle = HasWindowHandle::window_handle(window)
        .map_err(|error| anyhow::anyhow!("OpenPlayer window handle is unavailable: {error}"))?
        .as_raw();
    set_level(handle, above)
}

#[cfg(target_os = "macos")]
fn set_level(handle: RawWindowHandle, above: bool) -> anyhow::Result<()> {
    use objc2::{msg_send, runtime::AnyObject};
    let RawWindowHandle::AppKit(native) = handle else {
        anyhow::bail!("missing AppKit window")
    };
    // GPUI's NSView and its owning NSWindow are used only on the UI thread.
    unsafe {
        let window: *mut AnyObject = msg_send![native.ns_view.cast::<AnyObject>().as_ref(), window];
        let window = window
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("view has no window"))?;
        let level: isize = if above { 3 } else { 0 }; // NSFloatingWindowLevel / NSNormalWindowLevel
        let _: () = msg_send![window, setLevel: level];
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn set_level(handle: RawWindowHandle, above: bool) -> anyhow::Result<()> {
    use x11rb::{
        connection::Connection,
        protocol::xproto::{ClientMessageEvent, ConnectionExt, EventMask},
    };
    let xid = match handle {
        RawWindowHandle::Xcb(h) => h.window.get(),
        RawWindowHandle::Xlib(h) => u32::try_from(h.window)?,
        _ => anyhow::bail!("this compositor manages window stacking"),
    };
    let (conn, screen) = x11rb::connect(None)?;
    let root = conn.setup().roots[screen].root;
    let state = conn.intern_atom(false, b"_NET_WM_STATE")?.reply()?.atom;
    let above_atom = conn
        .intern_atom(false, b"_NET_WM_STATE_ABOVE")?
        .reply()?
        .atom;
    let message = ClientMessageEvent::new(32, xid, state, [u32::from(above), above_atom, 0, 1, 0]);
    conn.send_event(
        false,
        root,
        EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
        message,
    )?
    .check()?;
    conn.flush()?;
    Ok(())
}

#[cfg(target_os = "linux")]
fn x11_id(window: &Window) -> anyhow::Result<Option<u32>> {
    Ok(match HasWindowHandle::window_handle(window)?.as_raw() {
        RawWindowHandle::Xcb(h) => Some(h.window.get()),
        RawWindowHandle::Xlib(h) => Some(u32::try_from(h.window)?),
        _ => None,
    })
}

#[cfg(target_os = "linux")]
pub(super) fn place(window: &Window, x: f32, y: f32, _height: f32) -> anyhow::Result<()> {
    use x11rb::{
        connection::Connection,
        properties::{WmSizeHints, WmSizeHintsSpecification},
        protocol::xproto::{ConfigureWindowAux, ConnectionExt},
    };
    let Some(xid) = x11_id(window)? else {
        return Ok(());
    };
    let (conn, _) = x11rb::connect(None)?;
    let scale = window.scale_factor();
    let (x, y) = ((x * scale).round() as i32, (y * scale).round() as i32);
    // Window managers such as GNOME's place a new window themselves unless its size hints say
    // the position was chosen. Keep the other hints (minimum and maximum size) as they are.
    let mut hints = WmSizeHints::get_normal_hints(&conn, xid)?
        .reply()?
        .unwrap_or_default();
    hints.position = Some((WmSizeHintsSpecification::UserSpecified, x, y));
    hints.set_normal_hints(&conn, xid)?.check()?;
    conn.configure_window(xid, &ConfigureWindowAux::new().x(x).y(y))?
        .check()?;
    conn.flush()?;
    Ok(())
}

/// Where the window is on the screen. Under a window manager that puts a frame around each
/// window, GPUI's origin for an X11 window is relative to that frame, not to the screen.
#[cfg(target_os = "linux")]
pub(super) fn origin(window: &Window) -> anyhow::Result<Option<(f32, f32)>> {
    use x11rb::{connection::Connection, protocol::xproto::ConnectionExt};
    let Some(xid) = x11_id(window)? else {
        return Ok(None);
    };
    let (conn, screen) = x11rb::connect(None)?;
    let root = conn.setup().roots[screen].root;
    let at = conn.translate_coordinates(xid, root, 0, 0)?.reply()?;
    let scale = window.scale_factor();
    Ok(Some((
        f32::from(at.dst_x) / scale,
        f32::from(at.dst_y) / scale,
    )))
}

#[cfg(target_os = "macos")]
pub(super) fn place(window: &Window, x: f32, y: f32, _height: f32) -> anyhow::Result<()> {
    use objc2::{class, msg_send, runtime::AnyObject};
    use objc2_core_foundation::{CGPoint, CGRect};
    let handle = HasWindowHandle::window_handle(window)
        .map_err(|error| anyhow::anyhow!("OpenPlayer window handle is unavailable: {error}"))?;
    let RawWindowHandle::AppKit(view) = handle.as_raw() else {
        anyhow::bail!("Missing AppKit window")
    };
    // GPUI's top-left is relative to the primary display, AppKit uses its bottom-left.
    unsafe {
        let native: *mut AnyObject = msg_send![view.ns_view.cast::<AnyObject>().as_ref(), window];
        let window = native
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Missing NSWindow"))?;
        let screens: *mut AnyObject = msg_send![class!(NSScreen), screens];
        let primary: *mut AnyObject = msg_send![screens, firstObject];
        let frame: CGRect = msg_send![primary, frame];
        let _: () = msg_send![window,setFrameTopLeftPoint:CGPoint::new(x as f64,frame.size.height-y as f64)];
    }
    Ok(())
}
