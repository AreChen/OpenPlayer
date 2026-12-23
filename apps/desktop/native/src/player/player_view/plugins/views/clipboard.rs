//! User-click-only clipboard writes. No file names enter the command protocol.
use super::super::exports::Queue;
use anyhow::{Context, Result, ensure};
use base64::prelude::*;
use gpui::{App, ClipboardItem, Image, ImageFormat};
use openplayer_plugin_sdk::ClipboardContent;
use std::path::Path;

pub(super) fn write(
    content: ClipboardContent,
    plugin: &str,
    queue: &Queue,
    cx: &mut App,
) -> Result<()> {
    match content {
        ClipboardContent::Text { text } => cx.write_to_clipboard(ClipboardItem::new_string(text)),
        ClipboardContent::Png { base64 } => {
            let bytes = BASE64_STANDARD.decode(base64)?;
            let mut input = image::ImageReader::with_format(
                std::io::Cursor::new(bytes),
                image::ImageFormat::Png,
            );
            let mut limits = image::Limits::default();
            limits.max_image_width = Some(2048);
            limits.max_image_height = Some(2048);
            limits.max_alloc = Some(24 * 1024 * 1024);
            input.limits(limits);
            let frame = input.decode()?.into_rgba8();
            let mut png = std::io::Cursor::new(Vec::new());
            frame.write_to(&mut png, image::ImageFormat::Png)?;
            cx.write_to_clipboard(ClipboardItem::new_image(&Image::from_bytes(
                ImageFormat::Png,
                png.into_inner(),
            )));
        }
        ClipboardContent::Files { export_ids } => {
            let files = export_ids
                .iter()
                .map(|id| {
                    let path = queue
                        .list(plugin, false)
                        .find(|e| e.id == *id)
                        .and_then(|e| e.output.as_deref())
                        .context("Export is unavailable")?;
                    ensure!(
                        path.is_absolute() && path.symlink_metadata()?.is_file(),
                        "Missing export"
                    );
                    Ok(path)
                })
                .collect::<Result<Vec<_>>>()?;
            files_to_clipboard(&files)?;
        }
    }
    Ok(())
}

#[cfg(not(windows))]
fn files_to_clipboard(_: &[&Path]) -> Result<()> {
    anyhow::bail!("This platform cannot write file lists yet")
}

#[cfg(windows)]
fn file_drop(paths: &[&Path]) -> Vec<u8> {
    use std::os::windows::ffi::OsStrExt;
    // DROPFILES, zero pt and fNC, followed by a UTF-16 double-NUL list.
    let mut bytes = vec![0u8; 20];
    bytes[0] = 20;
    bytes[16] = 1;
    for path in paths {
        for unit in path.as_os_str().encode_wide().chain([0]) {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
    }
    bytes.extend_from_slice(&[0, 0]);
    bytes
}

#[cfg(windows)]
fn files_to_clipboard(paths: &[&Path]) -> Result<()> {
    use windows_sys::Win32::{
        Foundation::GlobalFree,
        System::{
            DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
            Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
        },
        UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId},
    };
    const CF_HDROP: u32 = 15;
    let bytes = file_drop(paths);
    // SAFETY: use an active window owned by this process. Windows takes
    // ownership of the unlocked allocation only on a successful transfer.
    unsafe {
        let hwnd = GetForegroundWindow();
        let mut owner = 0;
        GetWindowThreadProcessId(hwnd, &mut owner);
        ensure!(
            !hwnd.is_null() && owner == std::process::id(),
            "Player lost focus"
        );
        let handle = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
        ensure!(!handle.is_null(), "Cannot allocate clipboard item");
        let ptr = GlobalLock(handle);
        if ptr.is_null() {
            GlobalFree(handle);
            anyhow::bail!("Cannot lock clipboard item");
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr.cast::<u8>(), bytes.len());
        GlobalUnlock(handle);
        let mut sent = false;
        if OpenClipboard(hwnd) != 0 {
            sent = EmptyClipboard() != 0 && !SetClipboardData(CF_HDROP, handle).is_null();
            CloseClipboard();
        }
        if !sent {
            GlobalFree(handle);
            anyhow::bail!("Cannot write clipboard");
        }
    }
    Ok(())
}

#[cfg(all(windows, test))]
#[test]
fn export_files_use_wide_paths_and_a_double_terminator() {
    let bytes = file_drop(&[Path::new(r"C:\中文.mp4"), Path::new(r"C:\b.gif")]);
    assert_eq!(bytes[0], 20);
    assert_eq!(bytes[16], 1);
    let units = bytes[20..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .collect::<Vec<_>>();
    assert_eq!(
        String::from_utf16(&units).unwrap(),
        "C:\\中文.mp4\0C:\\b.gif\0\0"
    );
}
