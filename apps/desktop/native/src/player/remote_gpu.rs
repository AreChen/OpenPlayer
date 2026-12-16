//! DXGI enumerates the Basic Render Driver first in some remote sessions.
//! GPUI picks its adapter before the video renderer sees --adapter.
use windows_registry::{CURRENT_USER, Key};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_REMOTESESSION};

const HIGH_PERFORMANCE: &str = "GpuPreference=2;";

pub(super) struct Preference {
    key: Key,
    path: String,
}

impl Preference {
    pub(super) fn for_remote_session() -> Option<Self> {
        // No system-wide policy changes. Let DXGI fall back on software-only hosts.
        if unsafe { GetSystemMetrics(SM_REMOTESESSION) } == 0 {
            return None;
        }
        let path = std::env::current_exe()
            .ok()?
            .into_os_string()
            .into_string()
            .ok()?;
        let key = CURRENT_USER
            .create(r"Software\Microsoft\DirectX\UserGpuPreferences")
            .ok()?;
        // Respect explicit user settings, including power saving or automatic.
        match key.get_type(&path) {
            Err(e) if e.code().0 == 0x80070002_u32 as i32 => {}
            _ => return None,
        }
        key.set_string(&path, HIGH_PERFORMANCE).ok()?;
        Some(Self { key, path })
    }
}

impl Drop for Preference {
    fn drop(&mut self) {
        if self.key.get_string(&self.path).ok().as_deref() == Some(HIGH_PERFORMANCE) {
            let _ = self.key.remove_value(&self.path);
        }
    }
}
