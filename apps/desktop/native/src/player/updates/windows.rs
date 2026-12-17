use super::{InstallResult, SmokeAction, UpdateSmoke};
use crate::updater::{self, DownloadedUpdate, Target, Update};
use anyhow::{Context, Result, ensure};
use std::{
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    process::{Child, Command},
    ptr::null_mut,
};
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6464KEY, RegGetValueW,
};
const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\OpenPlayer";
const PLAYER_EXE: &str = "openplayer-desktop.exe";

pub(in crate::player) fn check() -> Result<updater::Offers> {
    installed_executable()?;
    updater::check_offers(Target::WindowsNsis)
}

pub(in crate::player) fn download(
    update: &Update,
    progress: impl FnMut(u64),
) -> Result<DownloadedUpdate> {
    let data = std::env::var_os("LOCALAPPDATA").context("Windows local app data is unavailable")?;
    updater::download_with_progress(
        update,
        &PathBuf::from(data).join("OpenPlayer").join("updates"),
        progress,
    )
}

fn launch(installer: &DownloadedUpdate, smoke: Option<&UpdateSmoke>) -> Result<Child> {
    installed_executable()?;
    let path = installer.path();
    installer.verify(path)?;
    let mut command = Command::new(path);
    command.current_dir(path.parent().context("missing installer directory")?);
    command.args(setup_arguments(smoke.map(|s| s.action)));
    command.spawn().context("could not start OpenPlayer Setup")
}

fn setup_arguments(smoke: Option<SmokeAction>) -> &'static [&'static str] {
    match smoke {
        None => &["/UPDATE", "/S", "/RELAUNCH"],
        Some(SmokeAction::InstallSilent) => &["/UPDATE", "/S"],
        Some(_) => &["/UPDATE"],
    }
}

fn installed_executable() -> Result<()> {
    let key = wide(UNINSTALL_KEY);
    let field = wide("InstallLocation");
    let mut value = vec![0u16; 32_768];
    let mut size = (value.len() * size_of::<u16>()) as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            field.as_ptr(),
            RRF_RT_REG_SZ | RRF_SUBKEY_WOW6464KEY,
            null_mut(),
            value.as_mut_ptr().cast(),
            &mut size,
        )
    };
    ensure!(
        result == 0,
        "OpenPlayer is not registered as an installed application"
    );
    let value = &value[..size as usize / size_of::<u16>()];
    let directory = PathBuf::from(OsString::from_wide(
        value.strip_suffix(&[0]).unwrap_or(value),
    ));
    ensure!(
        directory.is_absolute(),
        "OpenPlayer has an invalid installation path"
    );
    // A development or portable copy must not replace a separate registered installation.
    let installed = directory.join(PLAYER_EXE).canonicalize()?;
    let current = std::env::current_exe()?.canonicalize()?;
    ensure!(
        current == installed,
        "the running copy of OpenPlayer is not registered for updates"
    );
    Ok(())
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

pub(in crate::player) fn install(
    installer: &DownloadedUpdate,
    _: &str,
    smoke: Option<&UpdateSmoke>,
) -> Result<InstallResult> {
    let mut process = launch(installer, smoke)?;
    if let Some(s) = smoke {
        s.record(&format!("installer:{}", process.id()));
    }
    let status = process
        .wait()
        .context("could not wait for OpenPlayer Setup")?;
    if let Some(s) = smoke {
        s.record(&format!("installer-exit:{}", status.code().unwrap_or(-1)));
    }
    // Lite setup detected a changed or missing runtime before closing the player.
    if status.code() == Some(23)
        && let Some(full) = installer.full_package.clone()
    {
        return Ok(InstallResult::NeedsFull(full));
    }
    ensure!(
        status.success() || (smoke.is_some() && status.code() == Some(1)),
        "OpenPlayer Setup exited with {status}"
    );
    Ok(InstallResult::Ready)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_user_initiated_updates_relaunch() {
        assert_eq!(setup_arguments(None), ["/UPDATE", "/S", "/RELAUNCH"]);
        assert_eq!(setup_arguments(Some(SmokeAction::Install)), ["/UPDATE"]);
        assert_eq!(
            setup_arguments(Some(SmokeAction::InstallSilent)),
            ["/UPDATE", "/S"]
        );
    }
}
