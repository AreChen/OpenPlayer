//! Only this staging directory is writable by the sandbox. A worker may
//! replace any directory entry there, so never reopen or publish its path.
use anyhow::{Context, Result, ensure};
use std::{
    fs::File,
    io::{self, Read, Seek},
    os::unix::fs::FileExt,
    path::Path,
    time::SystemTime,
};
use tempfile::NamedTempFile;

pub(super) struct Staging {
    source: NamedTempFile,
    guest: String,
    snapshot: Option<(u64, SystemTime)>,
}

impl Staging {
    pub(super) fn new(directory: &Path, extension: &str) -> Result<Self> {
        let source = tempfile::Builder::new()
            .prefix("capture-")
            .rand_bytes(12)
            .suffix(&format!(".{extension}"))
            .tempfile_in(directory)?;
        #[cfg(all(target_os = "linux", not(feature = "snap-store")))]
        let name = source
            .path()
            .file_name()
            .and_then(|n| n.to_str())
            .context("Invalid staging name")?;
        #[cfg(any(target_os = "macos", all(target_os = "linux", feature = "snap-store")))]
        let guest = source
            .path()
            .to_str()
            .context("Invalid staging path")?
            .to_owned();
        #[cfg(all(target_os = "linux", not(feature = "snap-store")))]
        let guest = format!("/run/openplayer-output/{name}");
        Ok(Self {
            source,
            guest,
            snapshot: None,
        })
    }

    pub(super) fn path(&self) -> &str {
        &self.guest
    }

    pub(super) fn copy_to(&mut self, destination: &mut File) -> Result<()> {
        let source = self.source.as_file_mut();
        let meta = source.metadata()?;
        ensure!(meta.is_file(), "Invalid staged capture");
        let snapshot = (meta.len(), meta.modified()?);
        // A live muxer can add its trailer after stopping. Do not copy a long
        // stream again on every probe while waiting for that change.
        if self.snapshot == Some(snapshot) {
            return Ok(());
        }
        source.rewind()?;
        destination.rewind()?;
        destination.set_len(0)?;
        // Limit the copy to the observed size even if a worker keeps writing.
        let bytes = io::copy(&mut source.take(meta.len()), destination)?;
        ensure!(bytes == meta.len(), "Incomplete staged capture");
        // Recordings are validated through the isolated media probe. Check
        // screenshot signatures on the private copy, never on worker data.
        let extension = self.guest.rsplit('.').next().unwrap_or_default();
        if matches!(extension, "png" | "jpg" | "jpeg" | "webp") {
            let mut header = [0; 12];
            destination.read_exact_at(&mut header, 0)?;
            let valid = match extension {
                "png" => header.starts_with(b"\x89PNG\r\n\x1a\n"),
                "webp" => header.starts_with(b"RIFF") && &header[8..] == b"WEBP",
                _ => header.starts_with(b"\xff\xd8\xff"),
            };
            ensure!(valid, "Invalid screenshot");
        }
        self.snapshot = Some(snapshot);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn imports_only_the_original_fd_and_publishes_an_independent_copy() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let mut staged = Staging::new(directory.path(), "mkv")?;
        let mut output = tempfile::tempfile()?;
        let writer = File::options().write(true).open(staged.source.path())?;
        writer.write_all_at(b"first", 0)?;
        fs::remove_file(staged.source.path())?;
        fs::write(staged.source.path(), b"replacement")?;
        staged.copy_to(&mut output)?;
        writer.write_all_at(b"later", 0)?;
        let mut bytes = [0; 5];
        output.read_exact_at(&mut bytes, 0)?;
        assert_eq!(&bytes, b"first");
        Ok(())
    }

    #[test]
    fn rejects_invalid_screenshot_bytes() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let mut staged = Staging::new(directory.path(), "png")?;
        fs::write(staged.source.path(), b"unrecognized contents")?;
        assert!(staged.copy_to(&mut tempfile::tempfile()?).is_err());
        Ok(())
    }
}
