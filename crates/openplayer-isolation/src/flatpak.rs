//! Run an immutable /app executable through the Flatpak Spawn portal. The
//! portal forwards our two Unix sockets as descriptors 0 and 1. No media path
//! or user destination is passed in the environment or on the command line.
use crate::{AccessMode, Role, access_mode};
use anyhow::{Context, Result, ensure};
use std::{
    env, fs,
    os::unix::{fs::PermissionsExt, process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::TempDir;

mod landlock;
#[cfg(test)]
pub(super) mod tests;

const INFO: &str = "/.flatpak-info";
const OUTPUT_PREFIX: &str = "openplayer-output-";
const OUTPUT_VAR: &str = "OPENPLAYER_PRIVATE_OUTPUT";

pub(super) fn active() -> Result<bool> {
    Ok(Path::new(INFO).try_exists()?)
}

fn instance_sandbox() -> Result<PathBuf> {
    let home = PathBuf::from(env::var_os("HOME").context("Missing Flatpak home")?);
    let app = env::var("FLATPAK_ID")?;
    ensure!(
        home.is_absolute()
            && !app.is_empty()
            && !app.starts_with('.')
            && app
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)),
        "Invalid Flatpak instance"
    );
    Ok(home.join(".var/app").join(app).join("sandbox"))
}

pub(super) fn check_output(dir: &Path) -> Result<()> {
    ensure!(
        dir.parent() == Some(instance_sandbox()?.as_path())
            && dir
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(OUTPUT_PREFIX))
            && dir.symlink_metadata()?.is_dir(),
        "Invalid Flatpak staging directory"
    );
    Ok(())
}

pub(super) fn command(role: Role) -> Result<(Command, Option<TempDir>)> {
    ensure!(
        access_mode() == AccessMode::Sandbox,
        "Flatpak requires media isolation"
    );
    let executable = env::current_exe()?;
    ensure!(
        executable.starts_with("/app"),
        "Expected a packaged Flatpak worker"
    );
    let mut cmd = Command::new("/usr/bin/flatpak-spawn");
    cmd.env_clear().current_dir("/");
    // --watch-bus tracks the helper, not the player. Tie it to our persistent
    // media-launcher thread even if the broker is abruptly terminated.
    let parent = std::process::id();
    // SAFETY: This pre-exec hook only calls Linux syscalls and reads errno.
    unsafe {
        cmd.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            if libc::getppid() as u32 != parent {
                return Err(std::io::ErrorKind::Interrupted.into());
            }
            Ok(())
        });
    }
    for key in ["DBUS_SESSION_BUS_ADDRESS", "XDG_RUNTIME_DIR", "HOME"] {
        if let Some(value) = env::var_os(key) {
            cmd.env(key, value);
        }
    }
    cmd.args([
        "--sandbox",
        "--no-network",
        "--watch-bus",
        "--directory=/tmp",
    ]);
    let output = if role == Role::Playback {
        cmd.args(["--sandbox-flag=share-sound", "--sandbox-flag=share-gpu"]);
        let root = instance_sandbox()?;
        fs::create_dir_all(&root)?;
        ensure!(
            root.symlink_metadata()?.is_dir(),
            "Invalid Flatpak sandbox root"
        );
        let dir = tempfile::Builder::new()
            .prefix(OUTPUT_PREFIX)
            .rand_bytes(16)
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in(root)?;
        check_output(dir.path())?;
        let name = dir
            .path()
            .file_name()
            .and_then(|n| n.to_str())
            .context("Invalid Flatpak staging name")?;
        cmd.arg(format!("--sandbox-expose={name}"));
        Some(dir)
    } else {
        None
    };
    // --clear-env clears the portal's own flatpak run environment, breaking
    // user installations. Clear the environment *inside* the subsandbox.
    cmd.args([
        "--",
        "/usr/bin/env",
        "-i",
        "LANG=C.UTF-8",
        "PATH=/app/bin:/usr/bin",
        "XDG_DATA_DIRS=/app/share:/usr/share",
    ]);
    for key in ["HOME", "FLATPAK_ID", "XDG_RUNTIME_DIR"] {
        cmd.arg(format!("{key}={}", env::var(key)?));
    }
    if let Some(dir) = &output {
        cmd.arg("PULSE_SERVER=unix:/run/flatpak/pulse/native");
        cmd.arg(format!(
            "{OUTPUT_VAR}={}",
            dir.path().to_str().context("Invalid Flatpak output")?
        ));
    }
    cmd.arg(executable);
    Ok((cmd, output))
}

pub(super) fn restrict(role: Role) -> Result<()> {
    // Check the immutable instance metadata before acknowledging the policy.
    let info = fs::read_to_string(INFO)?;
    ensure!(
        info.lines()
            .skip_while(|line| *line != "[Instance]")
            .skip(1)
            .take_while(|line| !line.starts_with('['))
            .any(|line| line == "sandbox=true"),
        "Expected a Flatpak subsandbox"
    );
    let output = env::var_os(OUTPUT_VAR).map(PathBuf::from);
    ensure!(
        output.is_some() == (role == Role::Playback),
        "Invalid Flatpak role"
    );
    if let Some(dir) = &output {
        check_output(dir)?;
    }
    landlock::restrict(output.as_deref()).context("Flatpak media file protections unavailable")
}
