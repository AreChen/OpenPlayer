use std::{
    ffi::{OsStr, OsString},
    os::windows::ffi::OsStringExt,
    path::Path,
    ptr::null,
};

use windows_sys::{
    Win32::{
        Foundation::{E_POINTER, ERROR_NO_ASSOCIATION, S_FALSE, S_OK},
        UI::Shell::{
            ASSOCF_NOTRUNCATE, ASSOCSTR, ASSOCSTR_EXECUTABLE, ASSOCSTR_FRIENDLYAPPNAME,
            ASSOCSTR_PROGID, AssocQueryStringW,
        },
    },
    core::HRESULT,
};

use crate::media_paths::SUPPORTED_MEDIA_EXTENSIONS;

use super::{OPENPLAYER_PROG_ID, OPENPLAYER_REGISTERED_APP_NAME, wide_null};

const NO_ASSOCIATION: HRESULT = (0x8007_0000 | ERROR_NO_ASSOCIATION) as HRESULT;
const PLAYER_EXECUTABLE: &str = "openplayer-desktop.exe";
const OPENPLAYER_LEGACY_PROG_ID: &str = "OpenPlayer Media";
const OPENPLAYER_DIRECT_PROG_ID: &str = "Applications\\openplayer-desktop.exe";

#[derive(Debug)]
pub(super) enum DefaultApp {
    OpenPlayer,
    Other(Option<String>),
    Unassigned,
    Unknown,
}

#[derive(Debug, Default)]
pub(crate) struct ShellPreviewDefaultStatus {
    pub(crate) total_count: usize,
    pub(crate) openplayer_count: usize,
    pub(crate) other_count: usize,
    pub(crate) unassigned_count: usize,
    pub(crate) unknown_count: usize,
    // Indexed by the sorted media catalog. Rendering never calls Windows Shell.
    apps: Vec<DefaultApp>,
}

fn extension_index(extension: &str) -> Option<usize> {
    let extension = extension.strip_prefix('.').unwrap_or(extension);
    SUPPORTED_MEDIA_EXTENSIONS
        .binary_search_by(|known| {
            known
                .bytes()
                .cmp(extension.bytes().map(|b| b.to_ascii_lowercase()))
        })
        .ok()
}

impl ShellPreviewDefaultStatus {
    #[cfg(test)]
    pub(crate) fn fixture(ours: &[&str], other: &[&str]) -> Self {
        Self::collect(|ext| {
            if ours.contains(&ext) {
                DefaultApp::OpenPlayer
            } else if other.contains(&ext) {
                DefaultApp::Other(None)
            } else {
                DefaultApp::Unassigned
            }
        })
    }

    fn collect(lookup: impl Fn(&str) -> DefaultApp) -> Self {
        let mut status = Self {
            total_count: SUPPORTED_MEDIA_EXTENSIONS.len(),
            apps: Vec::with_capacity(SUPPORTED_MEDIA_EXTENSIONS.len()),
            ..Default::default()
        };
        for extension in SUPPORTED_MEDIA_EXTENSIONS {
            let app = lookup(extension);
            match app {
                DefaultApp::OpenPlayer => status.openplayer_count += 1,
                DefaultApp::Other(_) => status.other_count += 1,
                DefaultApp::Unassigned => status.unassigned_count += 1,
                DefaultApp::Unknown => status.unknown_count += 1,
            }
            status.apps.push(app);
        }
        status
    }

    pub(crate) fn is_default(&self, extension: &str) -> bool {
        matches!(
            extension_index(extension).and_then(|index| self.apps.get(index)),
            Some(DefaultApp::OpenPlayer)
        )
    }

    pub(crate) fn is_unassigned(&self, extension: &str) -> bool {
        matches!(
            extension_index(extension).and_then(|index| self.apps.get(index)),
            Some(DefaultApp::Unassigned)
        )
    }

    pub(crate) fn has_other_app(&self, extension: &str) -> bool {
        matches!(
            extension_index(extension).and_then(|index| self.apps.get(index)),
            Some(DefaultApp::Other(_))
        )
    }

    pub(crate) fn app_name(&self, extension: &str) -> Option<&str> {
        match self.apps.get(extension_index(extension)?)? {
            DefaultApp::OpenPlayer => Some(OPENPLAYER_REGISTERED_APP_NAME),
            DefaultApp::Other(name) => name.as_deref(),
            DefaultApp::Unassigned | DefaultApp::Unknown => None,
        }
    }
}

/// Read the effective Windows associations advertised by the OpenPlayer installer.
pub(crate) fn shell_preview_default_status() -> ShellPreviewDefaultStatus {
    ShellPreviewDefaultStatus::collect(|extension| resolve(extension, true))
}

pub(super) fn registration_status(extension: &str) -> DefaultApp {
    // Applying a selection needs no friendly names or unrelated file types.
    resolve(extension, false)
}

fn resolve(extension: &str, include_name: bool) -> DefaultApp {
    let extension = wide_null(&format!(".{extension}"));
    match query_association(&extension, ASSOCSTR_PROGID) {
        Ok(id) if id.eq_ignore_ascii_case(OsStr::new("Unknown")) => DefaultApp::Unassigned,
        Ok(id) if is_openplayer_prog_id(&id) => {
            match query_association(&extension, ASSOCSTR_EXECUTABLE) {
                Ok(executable) => {
                    let path = Path::new(&executable);
                    if path.file_name().is_some_and(|name| {
                        name.eq_ignore_ascii_case(OsStr::new(PLAYER_EXECUTABLE))
                    }) && path.is_file()
                    {
                        DefaultApp::OpenPlayer
                    } else {
                        DefaultApp::Unknown
                    }
                }
                Err(NO_ASSOCIATION) => DefaultApp::Unassigned,
                Err(_) => DefaultApp::Unknown,
            }
        }
        Ok(_) if include_name => DefaultApp::Other(other_app_name(&extension)),
        Ok(_) => DefaultApp::Other(None),
        Err(NO_ASSOCIATION) => DefaultApp::Unassigned,
        Err(_) => DefaultApp::Unknown,
    }
}

fn other_app_name(extension: &[u16]) -> Option<String> {
    if let Ok(name) = query_association(extension, ASSOCSTR_FRIENDLYAPPNAME) {
        let name = name.to_string_lossy();
        if !name.trim().is_empty() {
            return Some(name.trim().to_owned());
        }
    }
    let executable = query_association(extension, ASSOCSTR_EXECUTABLE).ok()?;
    Some(
        Path::new(&executable)
            .file_name()?
            .to_string_lossy()
            .into_owned(),
    )
}

fn is_openplayer_prog_id(prog_id: &OsStr) -> bool {
    [
        OPENPLAYER_PROG_ID,
        OPENPLAYER_LEGACY_PROG_ID,
        OPENPLAYER_DIRECT_PROG_ID,
    ]
    .iter()
    .any(|known| prog_id.eq_ignore_ascii_case(OsStr::new(known)))
}

fn query_association(extension: &[u16], property: ASSOCSTR) -> Result<OsString, HRESULT> {
    // Most ProgIDs, friendly names and paths fit in a single Shell lookup.
    let query = |buffer: &mut [u16]| {
        let mut length = buffer.len() as u32;
        let result = unsafe {
            AssocQueryStringW(
                ASSOCF_NOTRUNCATE,
                property,
                extension.as_ptr(),
                null(),
                buffer.as_mut_ptr(),
                &mut length,
            )
        };
        (result, length as usize)
    };
    let mut small = [0u16; 260];
    let mut large;
    let buffer = match query(&mut small) {
        (S_OK, _) => small.as_slice(),
        (E_POINTER | S_FALSE, length) if length > small.len() && length <= 32_768 => {
            large = vec![0; length];
            let (result, _) = query(&mut large);
            if result != S_OK {
                return Err(result);
            }
            &large
        }
        (result, _) => return Err(result),
    };
    let value = buffer.split(|&unit| unit == 0).next().unwrap_or_default();
    if value.is_empty() {
        return Err(NO_ASSOCIATION);
    }
    Ok(OsString::from_wide(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn per_format_status_and_totals_agree() {
        let status = ShellPreviewDefaultStatus::collect(|extension| match extension {
            "mp4" => DefaultApp::OpenPlayer,
            "mkv" => DefaultApp::Other(Some("播放器".into())),
            "flac" => DefaultApp::Other(None),
            "webm" => DefaultApp::Unknown,
            _ => DefaultApp::Unassigned,
        });
        assert!(status.is_default(".MP4"));
        assert_eq!(status.app_name("mp4"), Some("OpenPlayer"));
        assert!(!status.is_default("mkv"));
        assert_eq!(status.app_name(".MkV"), Some("播放器"));
        assert_eq!(status.app_name("flac"), None);
        assert_eq!(status.app_name("webm"), None);
        assert_eq!(status.app_name("mp3"), None);
        assert!(status.has_other_app("flac"));
        assert!(status.is_unassigned(".mp3"));
        assert!(!status.is_unassigned("webm"));
        assert!(!status.has_other_app("webm"));
        assert!(!status.is_unassigned("flac"));
        assert_eq!(status.openplayer_count, 1);
        assert_eq!(status.other_count, 2);
        assert_eq!(status.unknown_count, 1);
        assert_eq!(status.unassigned_count, status.total_count - 4);
    }

    #[test]
    fn single_format_checks_reject_unlisted_types_before_querying_windows() {
        for unsupported in ["", ".", "..mp4", "movie.mp4", "mp4\0.exe", ".exe"] {
            assert!(extension_index(unsupported).is_none());
        }
    }
}
