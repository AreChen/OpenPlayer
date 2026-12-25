use gpui::Window;
use image::RgbaImage;

#[cfg(any(windows, target_os = "macos"))]
fn png(input: RgbaImage) -> Option<Vec<u8>> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    input.write_to(&mut bytes, image::ImageFormat::Png).ok()?;
    Some(bytes.into_inner())
}

#[derive(Default)]
pub(super) struct Native {
    #[cfg(windows)]
    owned: [isize; 2],
}

#[cfg(windows)]
fn shortcut_icon(icon: &RgbaImage) -> Option<Vec<u8>> {
    // A single 256px PNG entry, centered without distorting non-square artwork.
    let mut square = RgbaImage::new(256, 256);
    let scaled = image::imageops::thumbnail(icon, 256, 256);
    image::imageops::overlay(
        &mut square,
        &scaled,
        (128 - scaled.width() / 2) as i64,
        (128 - scaled.height() / 2) as i64,
    );
    let data = png(square)?;
    let mut ico = vec![0, 0, 1, 0, 1, 0, 0, 0, 0, 0, 1, 0, 32, 0];
    ico.extend((data.len() as u32).to_le_bytes());
    ico.extend(22u32.to_le_bytes());
    ico.extend(data);
    Some(ico)
}

#[cfg(windows)]
pub(super) fn sync_shortcut(image: Option<&RgbaImage>) -> Option<()> {
    use std::{io::Write, os::windows::ffi::OsStrExt};
    use windows_sys::Win32::UI::Shell::{SHCNE_UPDATEITEM, SHCNF_PATHW, SHChangeNotify};
    let file = std::env::current_exe()
        .ok()?
        .with_file_name("openplayer-shortcut.ico");
    let info = std::fs::symlink_metadata(&file).ok()?;
    if !info.is_file() || info.len() > 1024 * 1024 {
        return None;
    }
    let bytes = match image {
        Some(icon) => shortcut_icon(icon)?,
        None => include_bytes!("../../../icons/icon.ico").to_vec(),
    };
    if info.len() == bytes.len() as u64 && std::fs::read(&file).ok()? == bytes {
        return Some(());
    }
    let mut staged = tempfile::NamedTempFile::new_in(file.parent()?).ok()?;
    staged.write_all(&bytes).ok()?;
    staged.persist(&file).ok()?;
    let path: Vec<u16> = file.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        SHChangeNotify(
            SHCNE_UPDATEITEM as i32,
            SHCNF_PATHW,
            path.as_ptr().cast(),
            std::ptr::null(),
        );
    }
    Some(())
}

#[cfg(all(test, windows))]
#[test]
fn shortcut_ico_has_a_valid_square_png() {
    let bytes = shortcut_icon(&RgbaImage::new(40, 25)).unwrap();
    assert_eq!(&bytes[..6], &[0, 0, 1, 0, 1, 0]);
    assert_eq!(
        u32::from_le_bytes(bytes[14..18].try_into().unwrap()) as usize,
        bytes.len() - 22
    );
    let decoded = image::load_from_memory(&bytes[22..]).unwrap();
    assert_eq!((decoded.width(), decoded.height()), (256, 256));
}

#[cfg(windows)]
impl Native {
    pub(super) fn apply(&mut self, window: &Window, image: Option<RgbaImage>) {
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        let Ok(hwnd) = crate::player::hwnd(window) else {
            return;
        };
        let data = image.and_then(png);
        for (idx, (slot, side)) in [(ICON_SMALL, 32), (ICON_BIG, 128)].into_iter().enumerate() {
            // Each slot owns a separate HICON. Never destroy a class/GPUI handle.
            unsafe {
                let next = if let Some(bytes) = &data {
                    let handle = CreateIconFromResourceEx(
                        bytes.as_ptr(),
                        bytes.len() as u32,
                        1,
                        0x30000,
                        side,
                        side,
                        0,
                    );
                    if handle.is_null() {
                        continue;
                    }
                    handle as isize
                } else {
                    0
                };
                if next == 0 && self.owned[idx] == 0 {
                    continue;
                }
                SendMessageW(hwnd as _, WM_SETICON, slot as usize, next);
                let old = std::mem::replace(&mut self.owned[idx], next);
                if old != 0 {
                    DestroyIcon(old as _);
                }
            }
        }
    }
}
#[cfg(windows)]
impl Drop for Native {
    fn drop(&mut self) {
        for handle in self.owned {
            if handle != 0 {
                unsafe {
                    windows_sys::Win32::UI::WindowsAndMessaging::DestroyIcon(handle as _);
                }
            }
        }
    }
}

#[cfg(target_os = "linux")]
impl Native {
    pub(super) fn apply(&mut self, window: &Window, image: Option<RgbaImage>) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use x11rb::{
            connection::Connection,
            protocol::xproto::{AtomEnum, ConnectionExt, PropMode},
            wrapper::ConnectionExt as _,
        };
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return;
        };
        let xid = match handle.as_raw() {
            RawWindowHandle::Xcb(h) => h.window.get(),
            RawWindowHandle::Xlib(h) => h.window as u32,
            _ => return,
        };
        let _ = (|| -> anyhow::Result<()> {
            let (conn, _) = x11rb::connect(None)?;
            let atom = conn.intern_atom(false, b"_NET_WM_ICON")?.reply()?.atom;
            if let Some(icon) = image {
                let icon = image::imageops::thumbnail(&icon, 128, 128);
                let mut values = vec![icon.width(), icon.height()];
                values.extend(
                    icon.pixels()
                        .map(|p| u32::from_be_bytes([p[3], p[0], p[1], p[2]])),
                );
                conn.change_property32(PropMode::REPLACE, xid, atom, AtomEnum::CARDINAL, &values)?
                    .check()?;
            } else {
                conn.delete_property(xid, atom)?.check()?;
            }
            conn.flush()?;
            Ok(())
        })();
    }
}

#[cfg(target_os = "macos")]
impl Native {
    pub(super) fn apply(&mut self, _: &Window, image: Option<RgbaImage>) {
        use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};
        let data = image.and_then(png);
        // AppKit on the main thread, with NSImage owned until setApplicationIconImage returns.
        unsafe {
            let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
            let Some(app) = app.as_ref() else { return };
            let icon: Option<Retained<AnyObject>> = data.and_then(|bytes| {
                let nsdata: *mut AnyObject = msg_send![
                    class!(NSData),
                    dataWithBytes: bytes.as_ptr().cast::<std::ffi::c_void>(),
                    length: bytes.len()
                ];
                let alloc: *mut AnyObject = msg_send![class!(NSImage), alloc];
                let icon: *mut AnyObject = msg_send![alloc, initWithData: nsdata];
                Retained::from_raw(icon)
            });
            let _: () = msg_send![app,setApplicationIconImage:icon.as_deref()];
        }
    }
}
