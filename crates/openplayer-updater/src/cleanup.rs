//! Only reclaim staging files owned by this updater. Never recurse through a user directory.
use std::{
    fs::{self, File},
    path::Path,
    time::Duration,
};
const WEEK: Duration = Duration::from_secs(7 * 86400);
fn ordinary(path: &Path, dir: bool) -> bool {
    let Ok(m) = path.symlink_metadata() else {
        return false;
    };
    #[cfg(windows)]
    if std::os::windows::fs::MetadataExt::file_attributes(&m) & 0x400 != 0 {
        return false;
    }
    if dir { m.is_dir() } else { m.is_file() }
}
fn known(name: &str) -> bool {
    let Some((version, asset)) = name
        .strip_prefix("OpenPlayer_")
        .and_then(|s| s.split_once('_'))
    else {
        return false;
    };
    version.split('.').count() == 3
        && version.split('.').all(|p| p.parse::<u64>().is_ok())
        && (matches!(
            asset,
            "x64-setup.exe" | "arm64.dmg" | "x64.dmg" | "amd64.deb" | "amd64.AppImage"
        ) || asset
            .strip_prefix("x64-update-")
            .and_then(|v| v.strip_suffix(".exe"))
            .is_some_and(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit())))
}
pub fn clean_staging(root: &Path) {
    if !ordinary(root, true) {
        return;
    }
    let Ok(items) = root.read_dir() else { return };
    for entry in items.flatten() {
        let path = entry.path();
        if !entry.file_name().to_string_lossy().starts_with("download-") || !ordinary(&path, true) {
            continue;
        }
        let marker = path.join(".owner");
        if !ordinary(&marker, false) {
            continue;
        }
        let Ok(file) = File::options().read(true).write(true).open(&marker) else {
            continue;
        };
        if file.try_lock().is_err() || !file.metadata().is_ok_and(|m| m.len() <= 256) {
            continue;
        }
        let Ok(name) = std::io::read_to_string(std::io::Read::take(&file, 257)) else {
            continue;
        };
        if !known(&name) {
            continue;
        }
        let package = path.join(&name);
        let installed = name.starts_with(concat!("OpenPlayer_", env!("CARGO_PKG_VERSION"), "_"));
        let stale = file
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age >= WEEK);
        if !installed && !stale {
            continue;
        }
        if !ordinary(&package, false) || fs::remove_file(package).is_err() {
            continue;
        }
        drop(file);
        if fs::remove_file(marker).is_ok() {
            let _ = fs::remove_dir(path);
        }
    }
}
#[test]
fn leaves_live_unknown_and_unowned_files_alone() {
    assert!(!known("OpenPlayer_3.8.0_user-data"));
    assert!(known("OpenPlayer_3.8.0_amd64.AppImage"));
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("download-test");
    fs::create_dir(&dir).unwrap();
    let name = concat!("OpenPlayer_", env!("CARGO_PKG_VERSION"), "_x64-setup.exe");
    fs::write(dir.join(name), b"").unwrap();
    fs::write(dir.join("mine"), b"private").unwrap();
    clean_staging(root.path());
    assert!(dir.join(name).exists());
    fs::write(dir.join(".owner"), name).unwrap();
    let lock = File::open(dir.join(".owner")).unwrap();
    lock.try_lock().unwrap();
    clean_staging(root.path());
    assert!(dir.join(name).exists());
    drop(lock);
    clean_staging(root.path());
    assert!(!dir.join(name).exists());
    assert!(dir.join("mine").exists());
}
