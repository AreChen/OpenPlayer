use std::{fs, path::Path};

use super::{extensions::is_supported_media_path, sort::sort_media_paths};

pub(crate) fn collect_media_files_from_paths(paths: &[String]) -> Result<Vec<String>, String> {
    collect_media_files_cancellable(paths, || false)
}

/// A superseded scan yields no items, never a partial playlist. The caller
/// must still check that the request is current before replacing playback.
pub(crate) fn collect_media_files_cancellable(
    paths: &[String],
    cancelled: impl Fn() -> bool,
) -> Result<Vec<String>, String> {
    let mut media = Vec::new();
    for raw in paths {
        if cancelled() {
            return Ok(Vec::new());
        }
        let text = raw.trim();
        if text.is_empty() {
            continue;
        }

        let path = Path::new(text);
        let Ok(metadata) = path.metadata() else {
            continue;
        };
        if metadata.is_dir() {
            let entries = fs::read_dir(path)
                .map_err(|error| format!("failed to read media directory: {error}"))?;
            for entry in entries {
                if cancelled() {
                    return Ok(Vec::new());
                }
                let entry = entry
                    .map_err(|error| format!("failed to read media directory entry: {error}"))?;
                let path = entry.path();
                if !is_supported_media_path(&path) {
                    continue;
                }
                // Windows directory enumeration already supplies the file type.
                // Follow links just as Path::is_file did for explicit paths.
                let file = match entry.file_type() {
                    Ok(kind) if !kind.is_symlink() => kind.is_file(),
                    _ => path.is_file(),
                };
                if file {
                    media.push(
                        path.into_os_string()
                            .into_string()
                            .unwrap_or_else(|name| name.to_string_lossy().into_owned()),
                    );
                }
            }
        } else if metadata.is_file() && is_supported_media_path(path) {
            media.push(text.to_owned());
        }
    }

    if cancelled() {
        return Ok(Vec::new());
    }
    if media.len() > 1 {
        sort_media_paths(&mut media);
        // Folded full paths break filename ties. All case-insensitive
        // duplicates are adjacent, with the first input spelling first.
        media.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        if cancelled() {
            return Ok(Vec::new());
        }
    }
    Ok(media)
}
