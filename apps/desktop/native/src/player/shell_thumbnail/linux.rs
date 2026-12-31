//! Explicit per-user opt-in. Never change desktop associations or another
//! thumbnailer's entry. The actual decoder always runs in a preview sandbox.
use crate::unix_package::InstalledPackage;
use anyhow::{Context, Result, bail, ensure};
use std::{ffi::OsString, fs, io::Write, path::Path};

const NAME: &str = "dev.openplayer.app.thumbnailer";
const TEMPLATE: &str = include_str!("../../../dev.openplayer.app.thumbnailer");

pub(super) fn configure(mut args: impl Iterator<Item = OsString>) -> Result<()> {
    let install = match (args.next().as_deref().and_then(|v| v.to_str()), args.next()) {
        (Some("install"), None) => true,
        (Some("remove"), None) => false,
        _ => bail!("expected --openplayer-thumbnailer install|remove"),
    };
    let exe = if std::env::var_os("APPIMAGE").is_some() {
        // current_exe() points to a temporary mount in an AppImage.
        let Some(InstalledPackage::AppImage { path, .. }) = InstalledPackage::detect() else {
            bail!("could not locate the installed AppImage");
        };
        path
    } else {
        std::env::current_exe()?
    };
    let dir = dirs::data_dir()
        .context("missing XDG data directory")?
        .join("thumbnailers");
    register(&dir, &exe, install)?;
    println!("{}", dir.join(NAME).display());
    Ok(())
}

fn register(dir: &Path, exe: &Path, install: bool) -> Result<()> {
    let program = exe.to_str().context("expected a UTF-8 executable path")?;
    // The key file reader, field substitution and argv parser all process
    // escapes. Decline ambiguous executable paths rather than invoke a shell.
    ensure!(
        exe.is_absolute()
            && !program.contains(['\'', '\\', '%'])
            && !program.contains(char::is_control),
        "choose an absolute executable path without apostrophes, escapes or percent signs"
    );
    let contents = TEMPLATE.replace("openplayer-desktop", program);
    let entry = dir.join(NAME);
    match entry.symlink_metadata() {
        Ok(meta) => {
            ensure!(
                meta.is_file()
                    && meta.len() == contents.len() as u64
                    && fs::read(&entry)? == contents.as_bytes(),
                "preserving an existing or edited thumbnailer at {}",
                entry.display()
            );
            if !install {
                fs::remove_file(entry)?;
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if install {
                fs::create_dir_all(dir)?;
                let mut file = tempfile::NamedTempFile::new_in(dir)?;
                file.write_all(contents.as_bytes())?;
                file.persist_noclobber(entry)?;
            }
        }
        Err(e) => return Err(e.into()),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumbnailer_is_opt_in_idempotent_and_respects_existing_entries() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let exe = Path::new("/path with spaces/播放器.AppImage");
        let dir = folder.path();
        let entry = dir.join(NAME);
        register(dir, exe, true)?;
        register(dir, exe, true)?;
        let contents = fs::read_to_string(&entry)?;
        assert!(
            contents.contains(
                "Exec='/path with spaces/播放器.AppImage' --openplayer-thumbnail %i %o %s"
            )
        );
        register(dir, exe, false)?;
        assert!(!entry.exists());
        for bad in ["/a%b", "/file\nExec=bad", "relative", "/invalid'"] {
            assert!(register(dir, Path::new(bad), true).is_err());
        }
        fs::write(&entry, "edited")?;
        assert!(register(dir, exe, true).is_err());
        assert!(register(dir, exe, false).is_err());
        assert_eq!(fs::read_to_string(entry)?, "edited");
        Ok(())
    }
}
