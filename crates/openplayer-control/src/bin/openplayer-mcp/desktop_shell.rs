//! Let the interactive desktop open the player as a standalone application.
//! A stdio host can terminate its entire Windows job when it disconnects.
use std::{env, path::Path};
use windows::{
    Win32::{
        System::{
            Com::{
                CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
                CoTaskMemFree, CoUninitialize, IDispatch, IServiceProvider,
            },
            Variant::VARIANT,
        },
        UI::Shell::{
            FOLDERID_RoamingAppData, IShellBrowser, IShellDispatch2, IShellFolderViewDual,
            IShellWindows, KF_FLAG_DONT_VERIFY, SHGetKnownFolderPath, SID_STopLevelBrowser,
            SVGIO_BACKGROUND, SWC_DESKTOP, SWFO_NEEDDISPATCH, ShellWindows,
        },
    },
    core::{BSTR, Interface},
};

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

pub(super) fn launch(profile: &Path) -> Result<Option<String>, String> {
    // Explorer uses the signed-in user's environment. A relocated test
    // profile must instead inherit the launching process's environment.
    let root = unsafe {
        let path = SHGetKnownFolderPath(&FOLDERID_RoamingAppData, KF_FLAG_DONT_VERIFY, None)
            .map_err(|_| "Cannot locate the Windows user profile")?;
        let value = path.to_string();
        CoTaskMemFree(Some(path.0.cast()));
        value.map_err(|_| "Invalid Windows profile path")?
    };
    let Some(folder) = profile
        .parent()
        .and_then(Path::file_name)
        .and_then(|s| s.to_str())
    else {
        return Ok(None);
    };
    if folder != "dev.openplayer.app" && openplayer_control::smoke_suffix(folder).is_none() {
        return Ok(None);
    }
    let expected = Path::new(&root).join(folder).join("storage");
    if profile != expected {
        return Ok(None);
    }
    let desktop = env::current_exe()
        .map_err(|_| "Cannot locate OpenPlayer")?
        .with_file_name("openplayer-desktop.exe");
    if !desktop.is_file() {
        return Err("Missing OpenPlayer desktop. Check the installation.".into());
    }
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(|_| "Cannot create launch request")?;
    let request = hex::encode(bytes);
    let args = format!(
        r#"--mcp-launch "{}" --mcp-request {request}"#,
        expected.display()
    );
    // No shell command, media or client-supplied arguments. COM objects stay
    // on this blocking thread and are released before its apartment closes.
    dispatch(&desktop, &args).map_err(|e| format!(
        "Windows Explorer could not open OpenPlayer ({:#x}). Check player_instances before retrying.", e.code().0
    ))?;
    Ok(Some(request))
}

fn dispatch(desktop: &Path, args: &str) -> windows::core::Result<()> {
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let _apartment = Apartment;
        let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)?;
        let empty = VARIANT::default();
        let mut hwnd = 0;
        let provider: IServiceProvider = windows
            .FindWindowSW(&empty, &empty, SWC_DESKTOP, &mut hwnd, SWFO_NEEDDISPATCH)?
            .cast()?;
        let browser: IShellBrowser = provider.QueryService(&SID_STopLevelBrowser)?;
        let folder: IShellFolderViewDual = browser
            .QueryActiveShellView()?
            .GetItemObject::<IDispatch>(SVGIO_BACKGROUND)?
            .cast()?;
        let shell: IShellDispatch2 = folder.Application()?.cast()?;
        shell.ShellExecute(
            &BSTR::from(desktop.to_string_lossy().as_ref()),
            &VARIANT::from(args),
            &VARIANT::from(desktop.parent().unwrap().to_string_lossy().as_ref()),
            &VARIANT::from("open"),
            &VARIANT::from(1i32),
        )
    }
}
