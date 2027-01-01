//! Explorer sends the complete ordered selection once. Never load media, run
//! plugins or infer paths by splitting a command line in the shell process.
use super::Lifetime;
use std::{
    cell::RefCell,
    collections::HashSet,
    ffi::c_void,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use windows::{
    Win32::{
        Foundation::*,
        System::{
            Com::CoTaskMemFree,
            LibraryLoader::{
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
                GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW,
                GetModuleHandleExW,
            },
        },
        UI::Shell::{
            ASSOCF_NOTRUNCATE, ASSOCSTR_PROGID, AssocQueryStringW, ECS_ENABLED, ECS_HIDDEN,
            IExecuteCommand, IExecuteCommand_Impl, IExplorerCommandState,
            IExplorerCommandState_Impl, IObjectWithSelection, IObjectWithSelection_Impl,
            IShellItemArray, SIGDN_FILESYSPATH,
        },
    },
    core::{BOOL, GUID, HSTRING, Interface, PCWSTR, PWSTR, Ref, Result, implement},
};

// Keep in sync with openplayer-windows.nsi and shell_preview/windows/play_verb.rs.
pub(super) const PLAY: GUID = GUID::from_u128(0x438adabf_166d_4289_b6ac_1316fa9e9826);
pub(super) const APPEND: GUID = GUID::from_u128(0x72127eda_71db_4a95_8870_3be4dc042abb);
const MAX_BYTES: usize = 1024 * 1024 - 1024;

pub(super) fn command(append: bool) -> IExecuteCommand {
    Selection {
        items: Default::default(),
        append,
        _alive: Lifetime::new(),
    }
    .into()
}

#[implement(
    IExecuteCommand,
    IObjectWithSelection,
    IExplorerCommandState,
    Agile = false
)]
struct Selection {
    items: RefCell<Option<IShellItemArray>>,
    append: bool,
    _alive: Lifetime,
}

impl IObjectWithSelection_Impl for Selection_Impl {
    fn SetSelection(&self, items: Ref<IShellItemArray>) -> Result<()> {
        let old = self.items.replace(items.cloned());
        drop(old);
        Ok(())
    }
    fn GetSelection(&self, iid: *const GUID, out: *mut *mut c_void) -> Result<()> {
        if iid.is_null() || out.is_null() {
            return Err(E_POINTER.into());
        }
        // SAFETY: COM provides an output pointer and an IID for QueryInterface.
        unsafe {
            *out = std::ptr::null_mut();
            let items = self.items.borrow().clone().ok_or(E_FAIL)?;
            items.query(iid, out).ok()
        }
    }
}

impl IExecuteCommand_Impl for Selection_Impl {
    fn SetKeyState(&self, _: u32) -> Result<()> {
        Ok(())
    }
    fn SetParameters(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn SetPosition(&self, _: &POINT) -> Result<()> {
        Ok(())
    }
    fn SetShowWindow(&self, _: i32) -> Result<()> {
        Ok(())
    }
    fn SetNoShowUI(&self, _: BOOL) -> Result<()> {
        Ok(())
    }
    fn SetDirectory(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn Execute(&self) -> Result<()> {
        let items = self.items.borrow().clone().ok_or(E_INVALIDARG)?;
        let data = encode(&items)?;
        launch(&player_path()?, self.append, &data).map_err(|_| E_FAIL.into())
    }
}

fn path_at(items: &IShellItemArray, index: u32) -> Result<String> {
    // SAFETY: The name belongs to the caller, including on conversion failure.
    unsafe {
        let name = items.GetItemAt(index)?.GetDisplayName(SIGDN_FILESYSPATH)?;
        if name.is_null() {
            return Err(E_INVALIDARG.into());
        }
        let result = name.to_string();
        CoTaskMemFree(Some(name.0.cast()));
        result.map_err(|_| E_INVALIDARG.into())
    }
}

fn encode(items: &IShellItemArray) -> Result<Vec<u8>> {
    let count = unsafe { items.GetCount()? };
    if count == 0 || count > 16384 {
        return Err(E_INVALIDARG.into());
    }
    let mut data = vec![b'['];
    for i in 0..count {
        if i != 0 {
            data.push(b',');
        }
        serde_json::to_writer(&mut data, &path_at(items, i)?).map_err(|_| E_FAIL)?;
        if data.len() >= MAX_BYTES {
            return Err(E_INVALIDARG.into());
        }
    }
    data.push(b']');
    Ok(data)
}

fn player_path() -> Result<PathBuf> {
    // The bundled, hash-versioned DLL lives in <install>\shell. Ignore
    // Explorer's current directory, registry command lines and PATH.
    let mut file = vec![0u16; 32768];
    let mut module = HMODULE::default();
    // SAFETY: This function is executing in the module being queried. COM
    // holds a live Selection object through this call.
    let size = unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            PCWSTR(player_path as *const () as *const u16),
            &mut module,
        )?;
        GetModuleFileNameW(Some(module), &mut file) as usize
    };
    if size == 0 || size >= file.len() {
        return Err(E_FAIL.into());
    }
    let file = PathBuf::from(String::from_utf16(&file[..size]).map_err(|_| E_FAIL)?);
    let shell = file.parent().ok_or(E_FAIL)?;
    if !shell
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("shell"))
    {
        return Err(E_FAIL.into());
    }
    Ok(shell.parent().ok_or(E_FAIL)?.join("openplayer-desktop.exe"))
}

fn launch(player: &Path, append: bool, data: &[u8]) -> std::io::Result<()> {
    // Bounded private stdin avoids command injection, MAX_PATH and Windows'
    // 32K command line limit. No file names are written to disk.
    let mut child = Command::new(player)
        .arg(if append {
            "--explorer-append"
        } else {
            "--explorer-open"
        })
        .current_dir(player.parent().ok_or(std::io::ErrorKind::InvalidInput)?)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    child
        .stdin
        .take()
        .ok_or(std::io::ErrorKind::BrokenPipe)?
        .write_all(data)
}

// This state handler belongs only to the secondary Play verb. The default
// ProgID open verb and Append remain available. Resolve each extension once
// per selection so changing the Windows default takes effect immediately.
impl IExplorerCommandState_Impl for Selection_Impl {
    fn GetState(&self, items: Ref<IShellItemArray>, slow: BOOL) -> Result<u32> {
        if self.append {
            return Ok(ECS_ENABLED.0 as u32);
        }
        let Some(items) = items.as_ref() else {
            return Ok(ECS_ENABLED.0 as u32);
        };
        let count = unsafe { items.GetCount()? };
        if count > 16 && !slow.as_bool() {
            return Err(windows::core::HRESULT(0x8000_000au32 as i32).into()); // E_PENDING
        }
        let mut seen = HashSet::new();
        for index in 0..count {
            let path = path_at(items, index)?;
            let Some(ext) = Path::new(&path).extension().and_then(|v| v.to_str()) else {
                return Ok(ECS_ENABLED.0 as u32);
            };
            if seen.insert(ext.to_ascii_lowercase()) && !is_default(ext) {
                return Ok(ECS_ENABLED.0 as u32);
            }
        }
        Ok(ECS_HIDDEN.0 as u32)
    }
}

fn is_default(ext: &str) -> bool {
    let key = HSTRING::from(format!(".{ext}"));
    let mut result = [0u16; 256];
    let mut length = result.len() as u32;
    let hr = unsafe {
        AssocQueryStringW(
            ASSOCF_NOTRUNCATE,
            ASSOCSTR_PROGID,
            &key,
            PCWSTR::null(),
            Some(PWSTR(result.as_mut_ptr())),
            &mut length,
        )
    };
    if hr != S_OK || length == 0 || length as usize > result.len() {
        return false;
    }
    let prog_id = String::from_utf16_lossy(&result[..length as usize - 1]);
    [
        "OpenPlayer.Media",
        "OpenPlayer Media",
        r"Applications\openplayer-desktop.exe",
    ]
    .iter()
    .any(|name| prog_id.eq_ignore_ascii_case(name))
}

#[cfg(test)]
pub(super) fn test_selection() -> Result<()> {
    use std::ptr::null_mut;
    use windows::Win32::{
        System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize, IClassFactory},
        UI::Shell::{SHCreateShellItemArrayFromIDLists, SHParseDisplayName},
    };
    // Use real Shell arrays with independent files and a directory. Do not
    // register COM, invoke a player, or read any of the media contents.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let base = std::env::temp_dir().join(format!("op-select-{}", std::process::id()));
        std::fs::create_dir(&base).unwrap();
        let mut files = ["02 & 空格.mp4", "01.mkv", "03.flac", "05.MOV", "04.webm"]
            .map(|file| base.join(file))
            .to_vec();
        for file in &files {
            std::fs::write(file, []).unwrap();
        }
        files.push(base.clone());
        let mut ids = Vec::new();
        for path in &files {
            let mut id = null_mut();
            SHParseDisplayName(&HSTRING::from(path.as_os_str()), None, &mut id, 0, None)?;
            ids.push(id.cast_const());
        }
        let items = SHCreateShellItemArrayFromIDLists(&ids)?;
        for id in ids {
            CoTaskMemFree(Some(id.cast()));
        }
        for class in [PLAY, APPEND] {
            let mut out = null_mut();
            super::DllGetClassObject(&class, &IClassFactory::IID, &mut out).ok()?;
            let factory = IClassFactory::from_raw(out);
            let command: IExecuteCommand = factory.CreateInstance(None)?;
            assert!(command.Execute().is_err());
            let target: IObjectWithSelection = command.cast()?;
            target.SetSelection(&items)?;
            let state: IExplorerCommandState = command.cast()?;
            // The folder has no extension, so this selection cannot already
            // have a shared default Open verb.
            assert_eq!(state.GetState(&items, true)?, ECS_ENABLED.0 as u32);
            let passed: IShellItemArray = target.GetSelection()?;
            let paths = serde_json::from_slice::<Vec<PathBuf>>(&encode(&passed)?).unwrap();
            // Explorer expands 8.3 aliases in TEMP. Check each selected target
            // in order while still requiring absolute paths and exact names.
            assert_eq!(paths.len(), files.len());
            for (actual, expected) in paths.iter().zip(&files) {
                assert!(actual.is_absolute());
                assert_eq!(actual.file_name(), expected.file_name());
                assert_eq!(
                    actual.canonicalize().unwrap(),
                    expected.canonicalize().unwrap()
                );
            }
            target.SetSelection(None)?;
            assert!(target.GetSelection::<IShellItemArray>().is_err());
        }
        drop(items);
        for path in &files[..5] {
            std::fs::remove_file(path).unwrap();
        }
        std::fs::remove_dir(&base).unwrap();
        CoUninitialize();
    }
    Ok(())
}
