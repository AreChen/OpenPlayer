//! Optional Windows presentation check for a synthetic FFmpeg testsrc2 clip.
//! Count matching bars only on the visible test window, without saving pixels.
use super::*;

pub(super) async fn check(window: WindowHandle<PlayerView>, cx: &mut AsyncApp) -> Result<()> {
    if std::env::var_os("OPENPLAYER_TEST_COLOR_BARS").is_none() {
        return Ok(());
    }
    // The rapid-switch and loop tests draw the performance overlay on top
    // of three bars. Finish sampling the counters before clearing it.
    let hwnd = window.update(cx, |view, window, cx| {
        if view.monitor {
            view.monitor = false;
            cx.notify();
        }
        crate::player::hwnd(window)
    })??;
    // Show only this opt-in probe's own test window without taking focus.
    use windows::Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{
            HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
        },
    };
    unsafe {
        SetWindowPos(
            HWND(hwnd as *mut _),
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
        )?;
    }
    // A provider can produce perfectly valid recordings and increment its
    // counters while the desktop visual is disconnected and entirely black.
    let mut matches = 0;
    for _ in 0..3 {
        cx.background_executor()
            .timer(Duration::from_millis(120))
            .await;
        matches += usize::from(sample_bars(hwnd)? >= 4);
    }
    ensure!(matches >= 2, "missing on-screen color bars ({matches}/3)");
    eprintln!("CADENCE on-screen color bars {matches}/3");
    Ok(())
}

fn sample_bars(hwnd: isize) -> Result<usize> {
    use windows_sys::Win32::{
        Foundation::{POINT, RECT},
        Graphics::Gdi::{ClientToScreen, GetDC, GetPixel, ReleaseDC},
        UI::WindowsAndMessaging::{GetClientRect, GetWindowThreadProcessId, WindowFromPoint},
    };
    let hwnd = hwnd as _;
    let mut pid = 0;
    let mut bounds = RECT::default();
    let mut origin = POINT::default();
    let mut seen = 0;
    let mut matched = 0;
    // SAFETY: the test owns this HWND. Use screen coordinates only at points
    // covered by this window and release the desktop DC on the same thread.
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid);
        ensure!(
            pid == std::process::id()
                && GetClientRect(hwnd, &mut bounds) != 0
                && ClientToScreen(hwnd, &mut origin) != 0,
            "missing test window"
        );
        let desktop = std::ptr::null_mut();
        let dc = GetDC(desktop);
        ensure!(!dc.is_null(), "missing desktop DC");
        for bar in 0..6 {
            let p = POINT {
                x: origin.x + (2 * bar + 1) * bounds.right / 12,
                y: origin.y + bounds.bottom * 39 / 100,
            };
            if WindowFromPoint(p) != hwnd {
                continue;
            }
            let rgb = GetPixel(dc, p.x, p.y);
            if rgb == u32::MAX {
                continue;
            }
            seen += 1;
            // Red, green, yellow, blue, magenta, cyan. Allow for the moving
            // marker and color conversion on one or two samples.
            let mask = (0..3).fold(0, |channels, i| {
                channels | (i32::from((rgb >> (i * 8)) & 255 > 122) << i)
            });
            matched += usize::from(mask == bar + 1);
        }
        ReleaseDC(desktop, dc);
    }
    ensure!(
        seen >= 5,
        "test window obscured, cannot verify presentation"
    );
    Ok(matched)
}
