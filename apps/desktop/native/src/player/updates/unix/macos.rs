use anyhow::{Context, Result, ensure};
use std::{
    ffi::CString,
    fs,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    process::Command,
};

/// Only update a writable installation. Launching from a DMG or a protected
/// Applications folder keeps the verified drag-and-drop installer available.
pub(super) fn replace_bundle(dmg: &Path, version: &str) -> Result<Option<PathBuf>> {
    let exe = std::env::current_exe()?;
    let bundle = exe
        .ancestors()
        .nth(3)
        .context("missing application bundle")?;
    let parent = bundle.parent().context("missing Applications directory")?;
    if !bundle.ends_with("OpenPlayer.app") || bundle.starts_with("/Volumes") {
        return Ok(None);
    }
    let Ok(stage) = tempfile::Builder::new()
        .prefix(".openplayer-")
        .tempdir_in(parent)
    else {
        return Ok(None);
    };
    let replacement = stage.path().join("OpenPlayer.app");
    copy_from_image(dmg, &replacement)?;
    let plist = replacement.join("Contents/Info.plist");
    for (key, expected) in [
        ("CFBundleIdentifier", "dev.openplayer.desktop"),
        ("CFBundleExecutable", "openplayer-desktop"),
        ("CFBundleShortVersionString", version),
    ] {
        let value = Command::new("/usr/libexec/PlistBuddy")
            .args(["-c", &format!("Print :{key}")])
            .arg(&plist)
            .output()?;
        ensure!(
            value.status.success() && String::from_utf8_lossy(&value.stdout).trim() == expected,
            "unexpected {key} in update"
        );
    }
    ensure!(
        Command::new("/usr/bin/codesign")
            .args(["--verify", "--deep", "--strict"])
            .arg(&replacement)
            .status()?
            .success(),
        "application signature check failed"
    );
    ensure!(
        fs::canonicalize(bundle.join("Contents/MacOS/openplayer-desktop"))? == exe,
        "running application moved during the update"
    );

    let old = CString::new(bundle.as_os_str().as_bytes())?;
    let new = CString::new(replacement.as_os_str().as_bytes())?;
    // Swap on the same volume. On failure the original is intact. On success
    // the temporary directory owns the old bundle, never the new application.
    if unsafe { libc::renamex_np(old.as_ptr(), new.as_ptr(), libc::RENAME_SWAP) } != 0 {
        return Ok(None);
    }
    Ok(Some(bundle.to_owned()))
}

fn copy_from_image(dmg: &Path, destination: &Path) -> Result<()> {
    let mount = tempfile::tempdir()?;
    ensure!(
        Command::new("/usr/bin/hdiutil")
            .args([
                "attach",
                "-readonly",
                "-nobrowse",
                "-noautoopen",
                "-mountpoint"
            ])
            .arg(mount.path())
            .arg(dmg)
            .status()?
            .success(),
        "failed to mount update"
    );
    let copy = Command::new("/usr/bin/ditto")
        .arg(mount.path().join("OpenPlayer.app"))
        .arg(destination)
        .status();
    let detached = Command::new("/usr/bin/hdiutil")
        .arg("detach")
        .arg(mount.path())
        .status();
    if !detached.is_ok_and(|status| status.success()) {
        // Never attempt recursive cleanup across a live mount point.
        let _ = mount.keep();
        anyhow::bail!("could not unmount update");
    }
    ensure!(copy?.success(), "failed to stage updated application");
    Ok(())
}
