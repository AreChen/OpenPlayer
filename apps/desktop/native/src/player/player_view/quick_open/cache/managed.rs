//! Cache cleanup shares file ownership rules with automatic eviction.
//! Scans visit fixed locations in this profile and never traverse links.
use super::{COVER_SHARDS, LEGACY_COVERS, LISTINGS};
use std::{fs, io, path::Path};

pub(super) fn directory(dir: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(dir) {
        Ok(meta) => {
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if meta.file_attributes() & 0x400 != 0 {
                    return Ok(false);
                }
            }
            Ok(meta.is_dir() && !meta.is_symlink())
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

fn slot(n: &str, count: u16) -> bool {
    n.parse::<u16>()
        .is_ok_and(|i| i < count && n == i.to_string())
}

pub(super) fn cover(name: &str, legacy: bool) -> bool {
    if legacy {
        name.strip_prefix("cover-")
            .is_some_and(|n| slot(n, LEGACY_COVERS))
    } else {
        name.len() == 64 && name.bytes().all(|c| c.is_ascii_hexdigit())
    }
}

pub(in crate::player) fn browser_cache_bytes(root: &Path, purge: bool) -> io::Result<u64> {
    if !directory(root)? {
        return Ok(0);
    }
    let mut count = 0u64;
    let mut visit = |entry: fs::DirEntry| -> io::Result<()> {
        if !entry.file_type()?.is_file() {
            return Ok(());
        }
        let result = if purge {
            fs::remove_file(entry.path())
        } else {
            entry
                .metadata()
                .map(|m| count = count.saturating_add(m.len()))
        };
        result.or_else(|e| {
            if e.kind() == io::ErrorKind::NotFound {
                Ok(())
            } else {
                Err(e)
            }
        })
    };
    for file in fs::read_dir(root)? {
        let file = file?;
        if file.file_name().to_str().is_some_and(|name| {
            cover(name, true)
                || name
                    .strip_prefix("listing-")
                    .is_some_and(|n| slot(n, LISTINGS))
        }) {
            visit(file)?;
        }
    }
    let covers = root.join("covers");
    if directory(&covers)? {
        for i in 0..COVER_SHARDS {
            let shard = covers.join(i.to_string());
            if !directory(&shard)? {
                continue;
            }
            for file in fs::read_dir(shard)? {
                let file = file?;
                if file
                    .file_name()
                    .to_str()
                    .is_some_and(|name| cover(name, false))
                {
                    visit(file)?;
                }
            }
        }
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    #[test]
    fn linked_shard_is_never_inspected_or_removed() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let name = outside.path().join("f".repeat(64));
        fs::write(&name, b"must stay").unwrap();
        let root = dir.path();
        fs::create_dir(root.join("covers")).unwrap();
        std::os::unix::fs::symlink(outside.path(), root.join("covers/0")).unwrap();
        assert_eq!(browser_cache_bytes(root, false).unwrap(), 0);
        browser_cache_bytes(root, true).unwrap();
        assert!(name.exists());
    }

    #[test]
    fn purge_only_visits_managed_files() {
        let folder = tempfile::tempdir().unwrap();
        let tmp = folder.path().to_owned();
        let shard = tmp.join("covers").join("7");
        fs::create_dir_all(&shard).unwrap();
        for name in ["cover-2", "listing-5", "cover-256", "listing-08", "unknown"] {
            fs::write(tmp.join(name), b"123").unwrap();
        }
        fs::write(shard.join("a".repeat(64)), b"1234").unwrap();
        fs::write(shard.join("notes"), b"keep").unwrap();
        assert_eq!(browser_cache_bytes(&tmp, false).unwrap(), 10);
        browser_cache_bytes(&tmp, true).unwrap();
        assert_eq!(browser_cache_bytes(&tmp, false).unwrap(), 0);
        for name in ["cover-256", "listing-08", "unknown", "covers/7/notes"] {
            assert!(tmp.join(name).exists());
        }
    }
}
