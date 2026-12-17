//! Preflight every file before committing a client update. Check the source again
//! at replacement and rollback so a concurrent editor's changes win.
use std::{
    fs, io,
    io::{Read, Write},
    path::{Path, PathBuf},
};

use super::{conflict, invalid};

pub(crate) struct Change {
    pub path: PathBuf,
    pub before: Option<String>,
    pub after: Option<String>,
}

pub(crate) fn read(path: &Path) -> io::Result<Option<String>> {
    const MAX: u64 = 16 * 1024 * 1024;
    match fs::symlink_metadata(path) {
        Ok(meta) if !meta.is_file() || meta.len() > MAX => return Err(conflict(path)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
        _ => {}
    }
    let mut contents = String::new();
    fs::File::open(path)?
        .take(MAX + 1)
        .read_to_string(&mut contents)?;
    if contents.len() as u64 > MAX {
        return Err(invalid());
    }
    Ok(Some(contents))
}

fn replace(path: &Path, expected: &Option<String>, contents: &Option<String>) -> io::Result<()> {
    let staged = if let Some(text) = contents {
        let parent = path.parent().ok_or_else(invalid)?;
        fs::create_dir_all(parent)?;
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        file.write_all(text.as_bytes())?;
        if expected.is_some() {
            file.as_file()
                .set_permissions(path.metadata()?.permissions())?;
        }
        file.as_file().sync_all()?;
        Some(file)
    } else {
        None
    };
    if &read(path)? != expected {
        return Err(conflict(path));
    }
    match staged {
        Some(file) if expected.is_none() => file
            .persist_noclobber(path)
            .map(|_| ())
            .map_err(|e| e.error),
        Some(file) => file.persist(path).map(|_| ()).map_err(|e| e.error),
        None => fs::remove_file(path),
    }
}

pub(crate) fn commit(mut changes: Vec<Change>) -> io::Result<()> {
    changes.retain(|c| c.before != c.after);
    for (i, item) in changes.iter().enumerate() {
        if let Err(error) = replace(&item.path, &item.before, &item.after) {
            let mut failure = error;
            for saved in changes[..i].iter().rev() {
                if let Err(rollback) = replace(&saved.path, &saved.after, &saved.before) {
                    failure = io::Error::other(format!(
                        "{failure}. Cannot restore {} ({rollback})",
                        saved.path.display()
                    ));
                }
            }
            return Err(failure);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rollback_after_concurrent_edit_restores_created_removed_and_replaced_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = |name: &str| dir.path().join(name);
        let item = |name, before: Option<&str>, after: Option<&str>| Change {
            path: path(name),
            before: before.map(str::to_owned),
            after: after.map(str::to_owned),
        };
        fs::write(path("config"), "old").unwrap();
        fs::write(path("guide"), "old").unwrap();
        fs::write(path("race"), "user").unwrap();
        let error = commit(vec![
            item("config", Some("old"), Some("new")),
            item("guide", Some("old"), None),
            item("new", None, Some("new")),
            item("race", None, Some("new")),
        ])
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(read(&path("config")).unwrap().as_deref(), Some("old"));
        assert_eq!(read(&path("guide")).unwrap().as_deref(), Some("old"));
        assert!(!path("new").exists());
        assert_eq!(read(&path("race")).unwrap().as_deref(), Some("user"));
    }
}
