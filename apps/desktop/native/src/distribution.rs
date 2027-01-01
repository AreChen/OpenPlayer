//! Decide who may replace the application. This does not grant plugin or media access.
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Distribution {
    Direct,
    #[cfg(any(windows, test))]
    Store,
    #[cfg(any(windows, test))]
    MsixTest,
    #[cfg(any(target_os = "linux", test))]
    Flatpak,
    #[cfg(any(windows, target_os = "linux", test))]
    Unknown,
}

pub(crate) fn current() -> Distribution {
    static SOURCE: OnceLock<Distribution> = OnceLock::new();
    *SOURCE.get_or_init(detect)
}

impl Distribution {
    pub(crate) fn requires_media_sandbox(self) -> bool {
        #[cfg(target_os = "linux")]
        return !self.direct();
        #[cfg(not(target_os = "linux"))]
        false
    }

    pub(crate) fn direct(self) -> bool {
        self == Self::Direct
    }

    pub(crate) fn instructions(self) -> Option<&'static str> {
        match self {
            Self::Direct => None,
            #[cfg(any(windows, test))]
            Self::Store => Some("settings.about.storeUpdates"),
            #[cfg(any(windows, test))]
            Self::MsixTest => Some("settings.about.msixUpdates"),
            #[cfg(any(target_os = "linux", test))]
            Self::Flatpak => Some("settings.about.flatpakUpdates"),
            #[cfg(any(windows, target_os = "linux", test))]
            Self::Unknown => Some("settings.about.unknownUpdates"),
        }
    }
}

// A family name binds the package name to the publisher ID and survives updates.
#[cfg(any(windows, test))]
const STORE: &str = "ARECHEN.OpenPlayer-AINativeMediaPlayer_z9y7p1t2w11pe";
#[cfg(any(windows, test))]
const MSIX_TEST: &str = "OpenPlayer.Development_esns24hxpmzgy";

#[cfg(any(windows, test))]
fn windows_package(family: &str) -> Distribution {
    match family {
        STORE => Distribution::Store,
        MSIX_TEST => Distribution::MsixTest,
        _ => Distribution::Unknown,
    }
}

#[cfg(windows)]
fn detect() -> Distribution {
    use windows_sys::Win32::{
        Foundation::{APPMODEL_ERROR_NO_PACKAGE, ERROR_SUCCESS},
        Storage::Packaging::Appx::GetCurrentPackageFamilyName,
    };
    let mut buf = [0u16; 128];
    let mut len = buf.len() as u32;
    // SAFETY: len is in UTF-16 code units including the terminator.
    match unsafe { GetCurrentPackageFamilyName(&mut len, buf.as_mut_ptr()) } {
        APPMODEL_ERROR_NO_PACKAGE => Distribution::Direct,
        ERROR_SUCCESS if (2..=buf.len() as u32).contains(&len) => {
            windows_package(&String::from_utf16_lossy(&buf[..len as usize - 1]))
        }
        _ => Distribution::Unknown,
    }
}

#[cfg(windows)]
pub(crate) fn package_data() -> Option<std::path::PathBuf> {
    let family = match current() {
        Distribution::Direct => return None,
        Distribution::Store => STORE,
        Distribution::MsixTest => MSIX_TEST,
        Distribution::Unknown => return Some(std::env::temp_dir().join("OpenPlayer-Unverified")),
        #[cfg(test)]
        Distribution::Flatpak => unreachable!(),
    };
    let local = std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    Some(local.join("Packages").join(family).join("LocalState"))
}

#[cfg(any(target_os = "linux", test))]
fn flatpak(info: &str, env_id: Option<&str>) -> Distribution {
    let mut application = false;
    let mut name = None;
    for line in info.lines().map(str::trim) {
        if line.starts_with('[') {
            application = line == "[Application]";
        } else if application
            && let Some(id) = line.strip_prefix("name=")
            && name.replace(id).is_some()
        {
            return Distribution::Unknown;
        }
    }
    match name {
        Some("io.github.AreChen.OpenPlayerLab" | "io.github.AreChen.OpenPlayer")
            if name == env_id =>
        {
            Distribution::Flatpak
        }
        _ => Distribution::Unknown,
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn desktop_id() -> String {
    if current() == Distribution::Flatpak
        && let Ok(id) = std::env::var("FLATPAK_ID")
    {
        return id;
    }
    "dev.openplayer.app".to_owned()
}

#[cfg(target_os = "linux")]
fn detect() -> Distribution {
    let id = std::env::var_os("FLATPAK_ID");
    match std::fs::read_to_string("/.flatpak-info") {
        Ok(info) => flatpak(&info, id.as_deref().and_then(std::ffi::OsStr::to_str)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && id.is_none() => Distribution::Direct,
        Err(_) => Distribution::Unknown,
    }
}

#[cfg(target_os = "macos")]
fn detect() -> Distribution {
    Distribution::Direct
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "run inside the private Flatpak"]
    fn packaged_flatpak_detects_source() {
        assert_eq!(current(), Distribution::Flatpak);
        assert!(!current().direct());
        assert!(current().requires_media_sandbox());
        assert_eq!(desktop_id(), std::env::var("FLATPAK_ID").unwrap());
    }

    #[test]
    fn managed_installs_never_use_the_direct_updater() {
        assert_eq!(windows_package(STORE), Distribution::Store);
        assert_eq!(windows_package(MSIX_TEST), Distribution::MsixTest);
        assert_eq!(
            windows_package("ARECHEN.OpenPlayer-AINativeMediaPlayer_other"),
            Distribution::Unknown
        );
        for source in [
            Distribution::MsixTest,
            Distribution::Store,
            Distribution::Flatpak,
            Distribution::Unknown,
        ] {
            assert!(!source.direct());
            assert!(source.instructions().is_some());
        }
        assert!(Distribution::Direct.direct());
        assert!(Distribution::Direct.instructions().is_none());
    }

    #[test]
    fn require_matching_flatpak_identity_in_the_application_section() {
        let id = "io.github.AreChen.OpenPlayerLab";
        let info = format!("[Application]\nname={id}\n[Instance]\nname=ignored");
        assert_eq!(flatpak(&info, Some(id)), Distribution::Flatpak);
        assert_eq!(flatpak(&info, None), Distribution::Unknown);
        assert_eq!(flatpak(&info, Some("other")), Distribution::Unknown);
        assert_eq!(
            flatpak(&format!("[Instance]\nname={id}"), Some(id)),
            Distribution::Unknown
        );
        assert_eq!(
            flatpak(&format!("[Application]\nname=unknown\nname={id}"), Some(id)),
            Distribution::Unknown
        );
    }
}
