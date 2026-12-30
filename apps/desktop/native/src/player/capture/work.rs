//! An encoder needs a path with a real extension. Only publish that file after
//! validation. The companion lock is held across mpv/FFmpeg reopening the path.
use anyhow::{Context, Result};
use std::{
    ffi::OsStr,
    fs::{self, File},
    io::{Read, Write},
    ops::Deref,
    path::{Path, PathBuf},
};
use tempfile::{NamedTempFile, TempPath};

const PREFIX: &str = ".openplayer-work-";
const MAGIC: &[u8] = b"OpenPlayer pending capture 1\n";

pub(super) struct WorkingFile {
    #[cfg(windows)]
    access: openplayer_isolation::OutputFile,
    #[cfg(unix)]
    destination: File,
    #[cfg(unix)]
    staging: Option<super::linux_output::Staging>,
    path: TempPath,
    target: PathBuf,
    _lease: NamedTempFile,
}

impl Deref for WorkingFile {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.path
    }
}
impl AsRef<Path> for WorkingFile {
    fn as_ref(&self) -> &Path {
        self
    }
}
impl AsRef<OsStr> for WorkingFile {
    fn as_ref(&self) -> &OsStr {
        self.as_os_str()
    }
}
impl WorkingFile {
    #[cfg(target_os = "linux")]
    pub(super) fn remux_target(&self) -> std::io::Result<File> {
        self.destination.try_clone()
    }

    /// Prepare the name visible to the active mpv instance. The host's
    /// validation and publication paths always stay in the target directory.
    pub(super) fn playback_path(&mut self, _mpv: &openplayer_backend_mpv::Mpv) -> Result<&str> {
        #[cfg(windows)]
        if _mpv.isolated() {
            self.access.allow(openplayer_isolation::Role::Playback)?;
        }
        #[cfg(unix)]
        if let Some(worker) = _mpv.worker()
            && let Some(dir) = worker.process.output_directory()
        {
            let extension = self
                .path
                .extension()
                .and_then(OsStr::to_str)
                .context("Missing output extension")?;
            let staging = self
                .staging
                .insert(super::linux_output::Staging::new(dir, extension)?);
            return Ok(staging.path());
        }
        super::file_path(self)
    }

    /// Run on the capture or recording writer thread, never during stop().
    pub(super) fn collect_playback(&mut self) -> Result<()> {
        #[cfg(unix)]
        if let Some(staging) = &mut self.staging {
            staging.copy_to(&mut self.destination)?;
        }
        Ok(())
    }

    #[cfg(windows)]
    pub(super) fn allow_export(&self) -> Result<()> {
        self.access.allow(openplayer_isolation::Role::Export)
    }
    pub(super) fn keep(self) -> Result<PathBuf> {
        #[cfg(windows)]
        {
            self.access.revoke()?;
            drop(self.access);
        }
        self.path.persist_noclobber(&self.target)?;
        Ok(self.target)
    }
}

pub(super) fn reserve_file(directory: &Path, prefix: &str, extension: &str) -> Result<WorkingFile> {
    fs::create_dir_all(directory).with_context(|| directory.display().to_string())?;
    let mut lease = tempfile::Builder::new()
        .prefix(PREFIX)
        .rand_bytes(12)
        .suffix(&format!(".{extension}.lock"))
        .tempfile_in(directory)?;
    lease.as_file().try_lock()?;
    let payload = lease.path().with_extension("");
    let nonce = payload
        .file_stem()
        .and_then(OsStr::to_str)
        .and_then(|n| n.strip_prefix(PREFIX))
        .context("Invalid capture name")?;
    let target = directory.join(format!("{prefix}{nonce}.{extension}"));
    // Create exclusively. Never turn an existing file into a cleanup candidate.
    #[cfg(unix)]
    let destination = File::create_new(&payload)?;
    #[cfg(not(any(windows, unix)))]
    drop(File::create_new(&payload)?);
    #[cfg(windows)]
    let access = openplayer_isolation::OutputFile::reserve(&payload)?;
    let path = TempPath::try_from_path(payload)?;
    lease.write_all(MAGIC)?;
    Ok(WorkingFile {
        #[cfg(windows)]
        access,
        #[cfg(unix)]
        destination,
        #[cfg(unix)]
        staging: None,
        path,
        target,
        _lease: lease,
    })
}

pub(in crate::player) fn cleanup(directory: &Path) {
    let Ok(entries) = directory.read_dir() else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(key) = name
            .to_str()
            .and_then(|n| n.strip_prefix(PREFIX))
            .and_then(|n| n.strip_suffix(".lock"))
        else {
            continue;
        };
        let Some((nonce, ext)) = key.split_once('.') else {
            continue;
        };
        if nonce.len() != 12
            || !nonce.bytes().all(|b| b.is_ascii_alphanumeric())
            || !matches!(
                ext,
                "mkv" | "mp4" | "ts" | "gif" | "webp" | "png" | "jpg" | "jpeg" | "ass"
            )
            || !entry.file_type().is_ok_and(|t| t.is_file())
        {
            continue;
        }
        let marker = entry.path();
        let Ok(mut file) = File::options().read(true).write(true).open(&marker) else {
            continue;
        };
        let mut header = [0; MAGIC.len()];
        if file.try_lock().is_err()
            || file.metadata().map(|m| m.len()).ok() != Some(MAGIC.len() as u64)
            || file.read_exact(&mut header).is_err()
            || header != MAGIC
        {
            continue;
        }
        let payload = marker.with_extension("");
        match payload.symlink_metadata() {
            Ok(m) if m.is_file() => {
                if fs::remove_file(payload).is_err() {
                    continue;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            _ => continue,
        }
        drop(file);
        let _ = fs::remove_file(marker);
    }
}

#[test]
fn export_cleanup_only_reaps_abandoned_work() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let active = reserve_file(dir.path(), "OpenPlayer-export-", "mp4")?;
    let stale = reserve_file(dir.path(), "OpenPlayer-stream-", "mkv")?;
    let path = stale.path.keep()?;
    let (lease, _) = stale._lease.keep()?;
    // A concurrent fork can briefly retain the open file description until
    // exec. Make the abandoned fixture unlocked before invoking cleanup.
    #[cfg(target_os = "macos")]
    lease.unlock()?;
    drop(lease);
    let unknown = dir.path().join(".openplayer-work-123456789012.mp4.lock");
    fs::write(&unknown, b"user")?;
    cleanup(dir.path());
    assert!(!path.exists());
    assert!(unknown.is_file() && active.is_file());
    let saved = active.keep()?;
    cleanup(dir.path());
    assert!(saved.is_file());
    let collision = reserve_file(dir.path(), "OpenPlayer-export-", "mp4")?;
    let destination = collision.target.clone();
    fs::write(&destination, b"original")?;
    assert!(collision.keep().is_err());
    assert_eq!(fs::read(&destination)?, b"original");
    Ok(())
}
