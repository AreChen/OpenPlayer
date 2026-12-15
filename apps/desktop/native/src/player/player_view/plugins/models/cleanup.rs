//! Only delete known speech assets, never traverse the user's model tree.
use super::{Digest, MODELS, Path, Result, Sha256};
use std::{fs, io};

fn regular(path: &Path, dir: bool) -> io::Result<bool> {
    let meta = match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        other => other?,
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Ok(false);
        }
    }
    Ok(if dir { meta.is_dir() } else { meta.is_file() })
}

fn remove_verified(path: &Path, expected: &str) -> Result<()> {
    if regular(path, false)? {
        let mut hash = Sha256::new();
        use io::Read;
        let mut reader = fs::File::open(path)?;
        let mut buf = vec![0; 256 * 1024];
        loop {
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hash.update(&buf[..n]);
        }
        drop(reader);
        if hex::encode(hash.finalize()) == expected {
            fs::remove_file(path)?;
        }
    }
    Ok(())
}

pub(in crate::player::player_view::plugins) fn purge(root: &Path) -> Result<()> {
    if !regular(root, true)? {
        return Ok(());
    }
    for (name, _, hash) in MODELS {
        remove_verified(&root.join(name), hash)?;
    }
    remove_verified(
        &root.join("model-license"),
        &hex::encode(Sha256::digest(include_bytes!("model-license.txt"))),
    )?;
    for backend in ["cpu", "cpu-b5907", "cuda-b5907"] {
        let dir = root.join(backend);
        if !regular(&dir, true)? {
            continue;
        }
        for line in include_str!("runtime.sha256").lines() {
            let (hash, file) = line.split_once(' ').expect("runtime digest");
            remove_verified(&dir.join(file), hash)?;
        }
        if fs::read_dir(&dir)?.next().is_none() {
            fs::remove_dir(&dir)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_unknown_files_and_modified_models() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let dir = root.join("cpu-b5907");
        fs::create_dir(&dir)?;
        let known = dir.join("runtime-license");
        fs::write(&known, include_bytes!("whisper-license.txt"))?;
        fs::write(dir.join("custom.dll"), b"user")?;
        fs::write(root.join(MODELS[0].0), b"replacement")?;
        fs::write(root.join("ggml-other.bin"), b"user")?;
        purge(root)?;
        assert!(!known.exists());
        assert!(dir.join("custom.dll").exists());
        assert!(root.join(MODELS[0].0).exists());
        assert!(root.join("ggml-other.bin").exists());
        Ok(())
    }
}
