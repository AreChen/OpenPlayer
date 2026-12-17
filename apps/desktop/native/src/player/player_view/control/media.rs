use super::Policy;
use crate::{
    media_paths::is_supported_media_path,
    player::{frame_read, media_info},
};
use openplayer_control::Reply;
use openplayer_media_tools::{discover, extract};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub(super) fn is_background(name: &str) -> bool {
    matches!(
        name,
        "media_scan" | "media_probe" | "subtitle_tracks" | "subtitle_read" | "frame_read"
    )
}

impl Policy {
    pub(super) fn path(&self, raw: &str, directory: bool) -> Result<PathBuf, String> {
        let path = Path::new(raw);
        // Reject unapproved paths before filesystem access, including UNC probes.
        if !path.is_absolute()
            || !self.roots.iter().any(|root| path.starts_with(root))
            || path
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Err("Use a path returned by media_roots or media_scan".into());
        }
        let resolved = path.canonicalize().map_err(|_| "Path unavailable")?;
        if !self.roots.iter().any(|root| resolved.starts_with(root))
            || !(if directory {
                resolved.is_dir()
            } else {
                resolved.is_file() && is_supported_media_path(&resolved)
            })
        {
            return Err("Outside the approved media scope".into());
        }
        Ok(resolved)
    }
}

fn scan(folder: &Path, params: &Value, cancelled: &dyn Fn() -> bool) -> Reply {
    let offset = params["offset"].as_u64().unwrap_or(0) as usize;
    let limit = params["limit"].as_u64().unwrap_or(100).clamp(1, 256) as usize;
    let mut paths = vec![];
    let mut truncated = false;
    for (index, item) in fs::read_dir(folder)
        .map_err(|_| "Folder unavailable")?
        .enumerate()
    {
        if index >= 50_000 {
            truncated = true;
            break;
        }
        if cancelled() {
            return Err("Cancelled".into());
        }
        let entry = item.map_err(|_| "Directory changed")?;
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_symlink() || !kind.is_file() && !kind.is_dir() {
            continue;
        }
        let path = entry.path();
        if (kind.is_dir() || is_supported_media_path(&path))
            && path
                .canonicalize()
                .is_ok_and(|p| p.parent() == Some(folder))
        {
            paths.push((path, kind.is_dir()))
        }
    }
    paths.sort_unstable();
    let total = paths.len();
    use sha2::{Digest, Sha256};
    let items: Vec<_> = paths
        .into_iter()
        .skip(offset)
        .take(limit)
        .map(|(path, folder)| {
            let id = format!(
                "m{}",
                hex::encode(Sha256::digest(path.to_string_lossy().as_bytes()))
            );
            json!({"id":id,"path":path,"folder":folder})
        })
        .collect();
    Ok(
        json!({"items":items,"complete":!truncated,"total":total,"offset":offset,"more":offset.saturating_add(limit)<total}),
    )
}

pub(super) fn run(
    policy: &Policy,
    name: &str,
    mut args: Value,
    cancelled: &dyn Fn() -> bool,
) -> Reply {
    if cancelled() {
        return Err("Cancelled".into());
    }
    let path = policy.path(
        args["path"].take().as_str().ok_or("path required")?,
        name == "media_scan",
    )?;
    let result = match name {
        "media_scan" => scan(&path, &args, cancelled)?,
        "media_probe" => {
            json!({"media":media_info::probe_local(&path).map_err(|_|"Media probe failed")?})
        }
        "subtitle_tracks" if policy.allows("subtitles") => {
            let tracks = discover(&path, cancelled).map_err(|e| e.to_string())?;
            json!({"tracks":tracks,"missing":tracks.is_empty()})
        }
        "subtitle_read" if policy.allows("subtitles") => {
            let track = args["track"].as_str().ok_or("track required")?;
            let query =
                serde_json::from_value(args.get("query").cloned().unwrap_or_else(|| json!({})))
                    .map_err(|_| "Invalid subtitle query")?;
            let doc = extract(&path, track, cancelled).map_err(|e| e.to_string())?;
            json!(
                doc.page_with_cancel(&query, cancelled)
                    .map_err(|e| e.to_string())?
            )
        }
        "frame_read" if policy.allows("frames") => {
            args.as_object_mut().unwrap().remove("path");
            let request = serde_json::from_value(args).map_err(|_| "Invalid frame options")?;
            frame_read::read(&path, &request, cancelled).map_err(|e| e.to_string())?
        }
        _ => return Err("Content sharing permission required".into()),
    };
    if cancelled() {
        return Err("Cancelled".into());
    }
    Ok(result)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validates_scope_before_access_and_blocks_traversal() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let mut policy = Policy::default();
        let file = root.join("clip.mp4");
        fs::write(&file, []).unwrap();
        let args = json!({"path":file});
        assert!(run(&policy, "media_probe", args.clone(), &|| false).is_err());
        policy.roots.push(root.clone());
        assert!(
            policy
                .path(root.join("../clip.mp4").to_str().unwrap(), false)
                .is_err()
        );
        assert!(run(&policy, "frame_read", args.clone(), &|| false).is_err());
        assert!(run(&policy, "subtitle_tracks", args, &|| false).is_err());
        let data = run(&policy, "media_scan", json!({"path":root}), &|| false).unwrap();
        assert_eq!(data["items"][0]["path"], json!(file));
    }
}
