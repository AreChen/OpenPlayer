//! Best-effort navigation inside Windows Settings. Only invoke the requested
//! extension's row. The system owns the picker and the user's choice.
use std::{
    thread,
    time::{Duration, Instant},
};

use windows::{
    Win32::{
        Foundation::{CloseHandle, HWND},
        System::{
            Com::{
                CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
                CoUninitialize,
            },
            Threading::{
                OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
                QueryFullProcessImageNameW,
            },
            Variant::VARIANT,
        },
        UI::{
            Accessibility::{
                CUIAutomation8, IUIAutomation2, IUIAutomationElement, IUIAutomationInvokePattern,
                IUIAutomationScrollItemPattern, IUIAutomationScrollPattern, TreeScope_Descendants,
                UIA_AutomationIdPropertyId, UIA_ButtonControlTypeId, UIA_InvokePatternId,
                UIA_NamePropertyId, UIA_PROPERTY_ID, UIA_ScrollItemPatternId, UIA_ScrollPatternId,
            },
            WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId},
        },
    },
    core::PWSTR,
};
use windows_sys::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;

use super::{OPENPLAYER_REGISTERED_APP_NAME, settings::open_default_page};
use crate::media_paths::SUPPORTED_MEDIA_EXTENSIONS;

const LIST: &str = "SystemSettings_DefaultApps_DefaultApplicationAssociations_ListView";
const SETTINGS: &str = r"ImmersiveControlPanel\SystemSettings.exe";
const FRAME_HOST: &str = r"System32\ApplicationFrameHost.exe";
#[cfg(test)]
const OPEN_WITH: &str = r"System32\OpenWith.exe";

fn system_image(pid: u32, relative: &str) -> bool {
    let mut root = [0u16; 260];
    let mut path = [0u16; 1024];
    let mut len = path.len() as u32;
    unsafe {
        let n = GetSystemWindowsDirectoryW(root.as_mut_ptr(), root.len() as u32) as usize;
        if n == 0 || n >= root.len() {
            return false;
        }
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return false;
        };
        let result = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(process);
        result.is_ok()
            && String::from_utf16_lossy(&path[..len as usize]).eq_ignore_ascii_case(&format!(
                "{}\\{relative}",
                String::from_utf16_lossy(&root[..n])
            ))
    }
}

fn foreground() -> (HWND, u32) {
    let mut pid = 0;
    unsafe {
        let window = GetForegroundWindow();
        GetWindowThreadProcessId(window, Some(&mut pid));
        (window, pid)
    }
}

fn find(
    ui: &IUIAutomation2,
    parent: &IUIAutomationElement,
    property: UIA_PROPERTY_ID,
    value: &str,
) -> Option<IUIAutomationElement> {
    unsafe {
        let condition = ui
            .CreatePropertyCondition(property, &VARIANT::from(value))
            .ok()?;
        parent.FindFirst(TreeScope_Descendants, &condition).ok()
    }
}

fn settings_page(ui: &IUIAutomation2, window: HWND) -> Option<IUIAutomationElement> {
    unsafe {
        let root = ui.ElementFromHandle(window).ok()?;
        let list = find(ui, &root, UIA_AutomationIdPropertyId, LIST)?;
        if !system_image(list.CurrentProcessId().ok()? as u32, SETTINGS) {
            return None;
        }
        find(
            ui,
            &root,
            UIA_NamePropertyId,
            OPENPLAYER_REGISTERED_APP_NAME,
        )?;
        Some(root)
    }
}

fn position(extension: &str) -> Option<f64> {
    let index = SUPPORTED_MEDIA_EXTENSIONS.binary_search(&extension).ok()?;
    Some(100.0 * index as f64 / (SUPPORTED_MEDIA_EXTENSIONS.len() - 1) as f64)
}

fn row(
    ui: &IUIAutomation2,
    root: &IUIAutomationElement,
    extension: &str,
) -> Option<IUIAutomationElement> {
    let list = find(ui, root, UIA_AutomationIdPropertyId, LIST)?;
    ["DefaultAssociation", "ChooseDefault"].into_iter().find_map(|kind| {
        let id = format!("SystemSettings_DefaultApps_App_User_{OPENPLAYER_REGISTERED_APP_NAME}.{extension}{kind}_ButtonEntityItem");
        find(ui, &list, UIA_AutomationIdPropertyId, &id)
    })
}

fn open_picker(
    ui: &IUIAutomation2,
    window: HWND,
    root: &IUIAutomationElement,
    extension: &str,
) -> Option<()> {
    // Settings virtualizes this list. Seek near the sorted extension, then
    // resolve the exact automation ID again. Never click by index or coordinates.
    let key = UIA_AutomationIdPropertyId;
    let mut group = row(ui, root, extension);
    if group.is_none() {
        let panel = find(ui, root, key, "ItemsControlScrollViewer")?;
        let scroll: IUIAutomationScrollPattern =
            unsafe { panel.GetCurrentPatternAs(UIA_ScrollPatternId).ok()? };
        if foreground().0 != window {
            return None;
        }
        unsafe {
            scroll.SetScrollPercent(-1., position(extension)?).ok()?;
        }
        for _ in 0..10 {
            thread::sleep(Duration::from_millis(65));
            if foreground().0 != window {
                return None;
            }
            group = row(ui, root, extension);
            if group.is_some() {
                break;
            }
        }
    }
    let group = group?;
    let button = find(ui, &group, key, "EntityItemButton")?;
    unsafe {
        if button.CurrentIsOffscreen().ok()?.as_bool() {
            let item: IUIAutomationScrollItemPattern =
                button.GetCurrentPatternAs(UIA_ScrollItemPatternId).ok()?;
            if foreground().0 != window {
                return None;
            }
            item.ScrollIntoView().ok()?;
            thread::sleep(Duration::from_millis(120));
        }
        // Reacquire the row after scrolling, since recycled controls can refer to
        // another file type. Do not interact with any controls in OpenWith.exe.
        let group = row(ui, root, extension)?;
        let button = find(ui, &group, key, "EntityItemButton")?;
        if button.CurrentControlType().ok()? != UIA_ButtonControlTypeId
            || !button.CurrentIsEnabled().ok()?.as_bool()
            || button.CurrentIsOffscreen().ok()?.as_bool()
            || !system_image(button.CurrentProcessId().ok()? as u32, SETTINGS)
            || !button
                .CurrentName()
                .ok()?
                .to_string()
                .starts_with(&format!(".{extension},"))
        {
            return None;
        }
        let invoke: IUIAutomationInvokePattern =
            button.GetCurrentPatternAs(UIA_InvokePatternId).ok()?;
        if foreground().0 != window {
            return None;
        }
        invoke.Invoke().ok()
    }
}

fn guide(extension: &str) -> Option<()> {
    let ui: IUIAutomation2 =
        unsafe { CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).ok()? };
    unsafe {
        ui.SetConnectionTimeout(700).ok()?;
        ui.SetTransactionTimeout(700).ok()?;
    }
    let start = Instant::now();
    let (window, root) = loop {
        if start.elapsed() > Duration::from_secs(5) {
            return None;
        }
        thread::sleep(Duration::from_millis(100));
        let (window, pid) = foreground();
        if (system_image(pid, FRAME_HOST) || system_image(pid, SETTINGS))
            && let Some(root) = settings_page(&ui, window)
        {
            break (window, root);
        }
    };
    if foreground().0 != window {
        return None;
    }
    open_picker(&ui, window, &root, extension)
}

// One explicit action targets exactly one extension. There is no queued
// operation to continue after the user closes the Windows dialog.
pub(crate) fn choose_default_format(extension: &str) -> Result<bool, String> {
    if position(extension).is_none() {
        return Err("Unsupported file type".into());
    }
    if !open_default_page()? {
        return Ok(false);
    }
    // UI Automation requires a worker with a COM apartment, never the GPUI thread.
    unsafe {
        if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
            return Ok(false);
        }
        let result = guide(extension);
        CoUninitialize();
        Ok(result.is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "opens the Windows system picker without choosing an application"]
    fn show_system_picker() {
        let ext = std::env::var("OPENPLAYER_PICKER_TEST").unwrap_or_else(|_| "mkv".into());
        let ext = SUPPORTED_MEDIA_EXTENSIONS[SUPPORTED_MEDIA_EXTENSIONS
            .binary_search(&ext.as_str())
            .unwrap()];
        assert!(choose_default_format(ext).unwrap(), "fell back to Settings");
        for _ in 0..30 {
            thread::sleep(Duration::from_millis(100));
            if system_image(foreground().1, OPEN_WITH) {
                eprintln!("Windows picker opened for .{ext}");
                return;
            }
        }
        panic!("system picker did not come to the foreground");
    }
    #[test]
    fn settings_navigation_uses_only_known_extensions() {
        assert_eq!(position("3g2"), Some(0.0));
        assert_eq!(position("y4m"), Some(100.0));
        assert!(position("mp4").unwrap() > position("mp3").unwrap());
        for invalid in [
            "",
            ".mp4",
            "mp",
            "mp4DefaultAssociation_ButtonEntityItem",
            "exe",
        ] {
            assert!(position(invalid).is_none());
            assert!(choose_default_format(invalid).is_err());
        }
    }
}
