//! Host-managed recreatable data. The caller selects a namespace, never a disk path.
use anyhow::{Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

pub struct Cache {
    dir: PathBuf,
    budget: u64,
    ttl: Duration,
}
fn safe(path: &Path, dir: bool) -> bool {
    let Ok(m) = path.symlink_metadata() else {
        return false;
    };
    #[cfg(windows)]
    if std::os::windows::fs::MetadataExt::file_attributes(&m) & 0x400 != 0 {
        return false;
    }
    if dir { m.is_dir() } else { m.is_file() }
}
fn hash(key: &str) -> String {
    hex::encode(Sha256::digest(key))
}
impl Cache {
    pub fn plugin(root: &Path, id: &str) -> Self {
        Self {
            dir: root.join(hash(id)),
            budget: 16 << 20,
            ttl: Duration::from_secs(30 * 86400),
        }
    }
    pub(crate) fn market(root: &Path) -> Self {
        Self {
            dir: root.join("market-v6"),
            budget: 64 << 20,
            ttl: Duration::from_secs(30 * 86400),
        }
    }
    pub fn maintain(plugins: &Path, market: &Path) {
        if safe(market, true) && safe(&market.join("market-v6"), true) {
            let _ = Self::market(market).usage();
        }
        if !safe(plugins, true) {
            return;
        }
        let Ok(dirs) = plugins.read_dir() else { return };
        for dir in dirs.flatten() {
            if dir
                .file_name()
                .to_str()
                .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                && safe(&dir.path(), true)
            {
                let cache = Self {
                    dir: dir.path(),
                    ..Self::plugin(plugins, "")
                };
                let _ = cache.usage();
            }
        }
    }
    fn acquire(&self) -> Result<File> {
        let parent = self.dir.parent().expect("namespaced cache");
        fs::create_dir_all(parent)?;
        ensure!(safe(parent, true), "Invalid cache root");
        fs::create_dir_all(&self.dir)?;
        ensure!(safe(&self.dir, true), "Invalid cache directory");
        let lock = self.dir.join(".lock");
        ensure!(
            lock.symlink_metadata().is_err() || safe(&lock, false),
            "Invalid cache lock"
        );
        let guard = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(lock)?;
        guard.try_lock()?;
        Ok(guard)
    }
    pub fn get(&self, key: &str) -> Result<Option<Vec<u8>>> {
        let _guard = self.acquire()?;
        let path = self.dir.join(hash(key));
        if !safe(&path, false) {
            return Ok(None);
        }
        let file = File::options().read(true).write(true).open(&path)?;
        let meta = file.metadata()?;
        if meta.len() > self.budget || meta.modified()?.elapsed().unwrap_or_default() > self.ttl {
            drop(file);
            fs::remove_file(path)?;
            return Ok(None);
        }
        let _ = file.set_modified(SystemTime::now());
        let mut data = Vec::new();
        file.take(self.budget + 1).read_to_end(&mut data)?;
        ensure!(data.len() as u64 <= self.budget, "Cache overflow");
        Ok(Some(data))
    }
    pub fn put(&self, key: &str, data: &[u8]) -> Result<()> {
        ensure!(
            data.len() <= 1024 * 1024 && (data.len() as u64) <= self.budget,
            "Cache item too large"
        );
        let _guard = self.acquire()?;
        let path = self.dir.join(hash(key));
        let mut temp = tempfile::NamedTempFile::new_in(&self.dir)?;
        temp.write_all(data)?;
        self.prune(self.budget - data.len() as u64, Some(&path))?;
        temp.persist(path)?;
        Ok(())
    }
    pub fn remove(&self, key: &str) -> Result<()> {
        let _guard = self.acquire()?;
        let path = self.dir.join(hash(key));
        if safe(&path, false) {
            fs::remove_file(path)?
        }
        Ok(())
    }
    pub fn clear(&self) -> Result<()> {
        let _guard = self.acquire()?;
        self.prune(0, None)?;
        Ok(())
    }
    pub fn usage(&self) -> Result<u64> {
        let _guard = self.acquire()?;
        self.prune(self.budget, None)
    }
    fn prune(&self, limit: u64, replaced: Option<&Path>) -> Result<u64> {
        let mut entries = Vec::new();
        let mut total = 0u64;
        for item in self.dir.read_dir()?.flatten() {
            let path = item.path();
            if !item
                .file_name()
                .to_str()
                .is_some_and(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()))
                || !safe(&path, false)
                || replaced == Some(path.as_path())
            {
                continue;
            }
            let meta = item.metadata()?;
            let time = meta.modified()?;
            if limit == 0 || time.elapsed().unwrap_or_default() > self.ttl {
                fs::remove_file(path)?;
                continue;
            }
            total = total.saturating_add(meta.len());
            entries.push((time, meta.len(), path));
        }
        entries.sort_unstable();
        let mut count = entries.len();
        for (_, len, path) in entries {
            if total <= limit && count <= 1024 - usize::from(replaced.is_some()) {
                break;
            }
            fs::remove_file(path)?;
            count -= 1;
            total -= len;
        }
        Ok(total)
    }
}
#[test]
fn isolated_bounded_and_non_recursive() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut a = Cache::plugin(tmp.path(), "a");
    let b = Cache::plugin(tmp.path(), "b");
    a.budget = 5;
    a.put("../x", b"1234")?;
    a.put("b", b"abc")?;
    assert!(a.get("../x")?.is_none());
    assert_eq!(a.usage()?, 3);
    b.put("b", b"def")?;
    fs::write(a.dir.join("other"), b"mine")?;
    a.clear()?;
    assert!(a.dir.join("other").exists());
    assert_eq!(b.get("b")?.unwrap(), b"def");
    let stale = b.dir.join(hash("b"));
    File::options()
        .write(true)
        .open(&stale)?
        .set_modified(SystemTime::now() - Duration::from_secs(31 * 86400))?;
    Cache::maintain(tmp.path(), tmp.path());
    assert!(!stale.exists());
    assert!(a.dir.join("other").exists());
    assert_eq!(a.usage()?, 0);
    Ok(())
}
