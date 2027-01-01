//! Decide who may replace the application. This does not grant plugin or media access.
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Distribution {
    Direct,
    #[cfg(all(target_os = "linux", feature = "snap-store"))]
    Snap,
    #[cfg(any(windows, test))]
    Store,
    #[cfg(any(windows, test))]
    MsixTest,
    #[cfg(any(windows, test))]
    Unknown,
}

pub(crate) fn current() -> Distribution {
    static SOURCE: OnceLock<Distribution> = OnceLock::new();
    *SOURCE.get_or_init(detect)
}

impl Distribution {
    pub(crate) fn direct(self) -> bool {
        self == Self::Direct
    }

    pub(crate) fn instructions(self) -> Option<&'static str> {
        match self {
            Self::Direct => None,
            #[cfg(all(target_os = "linux", feature = "snap-store"))]
            Self::Snap => Some("settings.about.snapUpdates"),
            #[cfg(any(windows, test))]
            Self::Store => Some("settings.about.storeUpdates"),
            #[cfg(any(windows, test))]
            Self::MsixTest => Some("settings.about.msixUpdates"),
            #[cfg(any(windows, test))]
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
    };
    let local = std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    Some(local.join("Packages").join(family).join("LocalState"))
}

#[cfg(all(target_os = "linux", feature = "snap-store"))]
fn detect() -> Distribution {
    Distribution::Snap
}

#[cfg(not(any(windows, all(target_os = "linux", feature = "snap-store"))))]
fn detect() -> Distribution {
    Distribution::Direct
}

#[cfg(test)]
mod tests {
    use super::*;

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
            Distribution::Unknown,
        ] {
            assert!(!source.direct());
            assert!(source.instructions().is_some());
        }
        assert!(Distribution::Direct.direct());
        assert!(Distribution::Direct.instructions().is_none());
    }
}
