mod collect;
mod extensions;

#[cfg(windows)]
pub(crate) use extensions::SUPPORTED_MEDIA_EXTENSIONS;
pub(crate) use extensions::is_supported_media_path;
pub(crate) mod sort;
pub(crate) use sort::natural_name_key;
#[cfg(test)]
mod startup;
mod subtitles;

pub(crate) use collect::{collect_media_files_cancellable, collect_media_files_from_paths};
pub(crate) use subtitles::discover_sidecar_subtitles;

#[cfg(test)]
mod tests;

#[cfg(windows)]
pub(crate) fn disk_letter(path: &std::path::Path) -> Option<u8> {
    use std::path::{Component, Prefix};
    if !path.is_absolute() {
        return None;
    }
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return None;
    };
    match prefix.kind() {
        Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => Some(letter),
        _ => None,
    }
}

#[cfg(windows)]
fn is_local_disk(letter: u8) -> bool {
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
    let root = [u16::from(letter), b':' as u16, b'\\' as u16, 0];
    // Removable or fixed disk. Mapped network drives still browse and play normally.
    matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 2 | 3)
}

pub(crate) fn local_disk_path(path: &std::path::Path) -> bool {
    #[cfg(windows)]
    {
        disk_letter(path).is_some_and(is_local_disk)
    }
    #[cfg(unix)]
    {
        path.is_absolute()
    }
}
