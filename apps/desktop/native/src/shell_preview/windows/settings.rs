use std::{
    io,
    mem::size_of,
    ptr::{null, null_mut},
};

use windows_sys::Win32::Foundation::RPC_E_CHANGED_MODE;
use windows_sys::Win32::System::{
    Com::{COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize},
    Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW},
    SystemInformation::{GetVersionExW, OSVERSIONINFOW},
};
use windows_sys::Win32::UI::Shell::{SEE_MASK_FLAG_NO_UI, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use super::{OPENPLAYER_CAPABILITIES_KEY, OPENPLAYER_REGISTERED_APP_NAME, wide_null};

pub(in crate::shell_preview) fn open_default_apps_settings() -> Result<(), String> {
    open_default_page().map(|_| ())
}

/// True only when Windows accepted the per-user application link.
pub(super) fn open_default_page() -> Result<bool, String> {
    if crate::distribution::current().direct()
        && supports_app_settings_link()
        && is_openplayer_registered()
        && SettingsPage::OpenPlayer.launch().is_ok()
    {
        return Ok(true);
    }
    SettingsPage::DefaultApps.launch().map(|()| false)
}

fn supports_app_settings_link() -> bool {
    // The executable manifest declares Windows 10 and later compatibility.
    let mut version = OSVERSIONINFOW {
        dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    unsafe { GetVersionExW(&mut version) != 0 && version.dwBuildNumber >= 22000 }
}

fn is_openplayer_registered() -> bool {
    let registrations = wide_null("Software\\RegisteredApplications");
    let app = wide_null(OPENPLAYER_REGISTERED_APP_NAME);
    let expected = wide_null(OPENPLAYER_CAPABILITIES_KEY);
    let mut value = vec![0u16; expected.len()];
    let mut length = (value.len() * size_of::<u16>()) as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            registrations.as_ptr(),
            app.as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            value.as_mut_ptr().cast(),
            &mut length,
        )
    };
    result == 0 && value == expected
}

enum SettingsPage {
    OpenPlayer,
    DefaultApps,
}

impl SettingsPage {
    fn uri(&self) -> String {
        match self {
            Self::OpenPlayer => {
                format!(
                    "ms-settings:defaultapps?registeredAppUser={OPENPLAYER_REGISTERED_APP_NAME}"
                )
            }
            Self::DefaultApps => "ms-settings:defaultapps".into(),
        }
    }

    fn launch(self) -> Result<(), String> {
        let operation = wide_null("open");
        let target = wide_null(&self.uri());
        let mut info = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            // The settings panel reports dispatch errors inline.
            fMask: SEE_MASK_FLAG_NO_UI,
            lpVerb: operation.as_ptr(),
            lpFile: target.as_ptr(),
            nShow: SW_SHOWNORMAL,
            ..Default::default()
        };
        let flags = (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32;
        let hr = unsafe { CoInitializeEx(null(), flags) };
        if hr < 0 && hr != RPC_E_CHANGED_MODE {
            return Err(format!("CoInitializeEx (0x{hr:08X})"));
        }
        let result = if unsafe { ShellExecuteExW(&mut info) } == 0 {
            Err(io::Error::last_os_error().to_string())
        } else {
            Ok(())
        };
        // Balance S_OK and S_FALSE before the picker initializes its MTA.
        // RPC_E_CHANGED_MODE leaves the caller's existing apartment untouched.
        if hr >= 0 {
            unsafe { CoUninitialize() };
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_targets_are_fixed_windows_uris() {
        assert_eq!(
            SettingsPage::OpenPlayer.uri(),
            "ms-settings:defaultapps?registeredAppUser=OpenPlayer"
        );
        assert_eq!(SettingsPage::DefaultApps.uri(), "ms-settings:defaultapps");
    }
}
