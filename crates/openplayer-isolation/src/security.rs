use super::*;
mod user;
use std::{
    ffi::OsStr,
    fs::OpenOptions,
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt},
    ptr,
};
pub(super) use user::launch_token;
use windows_sys::Win32::{
    Security::{Authorization::*, Isolation::*, *},
    Storage::FileSystem::{
        FILE_GENERIC_EXECUTE, FILE_GENERIC_READ, FILE_GENERIC_WRITE, READ_CONTROL, WRITE_DAC,
    },
};

pub(super) fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain([0]).collect()
}

pub(super) struct Sid(pub PSID);

impl Sid {
    pub fn ensure_profile(role: Role) -> Result<Self> {
        let name = Self::name(role);
        let mut sid = ptr::null_mut();
        let label = windows_sys::w!("OpenPlayer media worker");
        let create = |sid: &mut PSID| unsafe {
            CreateAppContainerProfile(name.as_ptr(), label, label, ptr::null(), 0, sid)
        };
        let mut hr = create(&mut sid);
        // Concurrent player processes can transiently receive E_UNEXPECTED
        // for the same profile. Retry creation once, never bypass isolation.
        if hr == E_UNEXPECTED && sid.is_null() {
            std::thread::sleep(std::time::Duration::from_millis(20));
            hr = create(&mut sid);
        }
        if hr as u32 == 0x800700b7 {
            return Self::new(role);
        }
        ensure!(
            hr >= 0 && !sid.is_null(),
            "create AppContainer profile {hr:#x}"
        );
        Ok(Self(sid))
    }

    fn name(role: Role) -> Vec<u16> {
        wide(OsStr::new(match role {
            Role::Preview => "OpenPlayer.Media.Preview",
            Role::Playback => "OpenPlayer.Media.Playback",
            Role::Export => "OpenPlayer.Media.Export",
            Role::Effects => "OpenPlayer.Media.Effects",
        }))
    }

    pub fn new(role: Role) -> Result<Self> {
        let name = Self::name(role);
        let mut sid = ptr::null_mut();
        let hr = unsafe { DeriveAppContainerSidFromAppContainerName(name.as_ptr(), &mut sid) };
        ensure!(hr >= 0 && !sid.is_null(), "AppContainer SID {hr:#x}");
        Ok(Self(sid))
    }
}

impl Drop for Sid {
    fn drop(&mut self) {
        unsafe { FreeSid(self.0) };
    }
}

fn token(process: HANDLE, access: TOKEN_ACCESS_MASK) -> Result<OwnedHandle> {
    let mut token = ptr::null_mut();
    if unsafe { OpenProcessToken(process, TOKEN_QUERY | access, &mut token) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(unsafe { OwnedHandle::from_raw_handle(token) })
}

// TokenIsAppContainer returns a DWORD; TOKEN_ELEVATION contains a single DWORD.
fn token_flag(token: &OwnedHandle, kind: TOKEN_INFORMATION_CLASS) -> Result<bool> {
    let mut value = 0u32;
    let mut len = 0;
    if unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            kind,
            ptr::from_mut(&mut value).cast(),
            size_of::<u32>() as u32,
            &mut len,
        )
    } == 0
    {
        return Err(io::Error::last_os_error().into());
    }
    ensure!(len as usize == size_of::<u32>(), "invalid token flag");
    Ok(value != 0)
}

pub(super) fn worker_mode(process: HANDLE, role: Role) -> Result<AccessMode> {
    let token = token(process, 0)?;
    if !token_flag(&token, TokenIsAppContainer)? {
        user::verify(&token)?;
        return Ok(AccessMode::FullAccess);
    }
    let expected = Sid::new(role)?;
    let mut len = 0;
    let mut data = [0usize; 64];
    // TOKEN_APPCONTAINER_INFORMATION starts with a pointer into the same buffer.
    ensure!(
        unsafe {
            GetTokenInformation(
                token.as_raw_handle(),
                TokenAppContainerSid,
                data.as_mut_ptr().cast(),
                size_of_val(&data) as u32,
                &mut len,
            )
        } != 0
            && len as usize >= size_of::<TOKEN_APPCONTAINER_INFORMATION>()
            && data[0] != 0
            && unsafe { EqualSid(data[0] as PSID, expected.0) } != 0,
        "worker lacks the required AppContainer token"
    );
    Ok(AccessMode::Sandbox)
}

fn check(code: u32) -> io::Result<()> {
    if code == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code as i32))
    }
}

// SAFETY: the ACL points into the live descriptor from GetSecurityInfo. Look
// only for our own explicit grant, not any access a user or group might have.
unsafe fn has_grant(acl: *mut ACL, sid: &Sid, access: u32) -> bool {
    use windows_sys::Win32::System::SystemServices::ACCESS_ALLOWED_ACE_TYPE;
    for i in 0..unsafe { (*acl).AceCount } {
        let mut ptr = ptr::null_mut();
        if unsafe { GetAce(acl, i.into(), &mut ptr) } == 0 || ptr.is_null() {
            return false;
        }
        let header = unsafe { &*ptr.cast::<ACE_HEADER>() };
        if u32::from(header.AceType) != ACCESS_ALLOWED_ACE_TYPE
            || header.AceFlags != 0
            || usize::from(header.AceSize) < size_of::<ACCESS_ALLOWED_ACE>()
        {
            continue;
        }
        let ace = unsafe { &*ptr.cast::<ACCESS_ALLOWED_ACE>() };
        let target = ptr::from_ref(&ace.SidStart).cast_mut().cast();
        if ace.Mask & access == access && unsafe { EqualSid(target, sid.0) } != 0 {
            return true;
        }
    }
    false
}

// Set an explicit, non-inheritable ACE on an already opened regular file.
// Never assign rights to a selected input, a directory or ALL APPLICATION PACKAGES.
pub(crate) fn grant(file: &File, sid: &Sid, access: u32) -> Result<()> {
    ensure!(file.metadata()?.is_file(), "file access only");
    merge(file, sid, access)
}
fn merge(file: &File, sid: &Sid, access: u32) -> Result<()> {
    // Avoid lost updates if preview and playback prepare the same image.
    static WRITE: Mutex<()> = Mutex::new(());
    let _lock = WRITE.lock().unwrap();
    let mut dacl = ptr::null_mut();
    let mut descriptor = ptr::null_mut();
    let mut updated = ptr::null_mut();
    let null = ptr::null_mut();
    let ace = EXPLICIT_ACCESS_W {
        grfAccessPermissions: access,
        grfAccessMode: if access == 0 {
            REVOKE_ACCESS
        } else {
            GRANT_ACCESS
        },
        Trustee: TRUSTEE_W {
            TrusteeForm: TRUSTEE_IS_SID,
            ptstrName: sid.0.cast(),
            ..Default::default()
        },
        ..Default::default()
    };
    let handle = file.as_raw_handle();
    // SAFETY: GetSecurityInfo owns the DACL until LocalFree. Both output
    // buffers are freed even if the ACL merge or the file update fails.
    unsafe {
        check(GetSecurityInfo(
            handle,
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            null,
            null,
            &mut dacl,
            ptr::null_mut(),
            &mut descriptor,
        ))?;
        let result = if dacl.is_null() {
            Err(io::Error::other("missing access control list"))
        } else if access != 0 && has_grant(dacl, sid, access) {
            Ok(())
        } else {
            check(SetEntriesInAclW(1, &ace, dacl, &mut updated)).and_then(|_| {
                check(SetSecurityInfo(
                    handle,
                    SE_FILE_OBJECT,
                    DACL_SECURITY_INFORMATION,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    updated,
                    ptr::null(),
                ))
            })
        };
        LocalFree(updated.cast());
        LocalFree(descriptor);
        result?;
    }
    Ok(())
}

pub(super) fn allow_image(path: &Path, sid: &Sid) -> Result<()> {
    let file = OpenOptions::new()
        .access_mode(READ_CONTROL | WRITE_DAC)
        .open(path)?;
    grant(&file, sid, FILE_GENERIC_READ | FILE_GENERIC_EXECUTE)
}

/// Only the broker may register DLLs from an approved provider's cache
/// and dedicated runtime directory.
pub fn allow_gpu_image(path: &Path) -> Result<()> {
    ensure!(
        path.is_absolute()
            && path
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("dll"))
            && path.symlink_metadata()?.is_file()
            && path.canonicalize()? == path,
        "invalid GPU library"
    );
    if access_mode() == AccessMode::FullAccess {
        return Ok(());
    }
    allow_image(path, &Sid::new(Role::Effects)?)
}

/// Existing providers canonicalize the exact runtime folder. Allow querying
/// its attributes, without inheriting any access to files underneath it.
pub fn allow_gpu_directory(path: &Path) -> Result<()> {
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, SYNCHRONIZE,
    };
    ensure!(
        path.is_absolute() && path.canonicalize()? == path && path.symlink_metadata()?.is_dir(),
        "invalid GPU runtime directory"
    );
    if access_mode() == AccessMode::FullAccess {
        return Ok(());
    }
    let dir = OpenOptions::new()
        .access_mode(READ_CONTROL | WRITE_DAC)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    ensure!(dir.metadata()?.is_dir(), "invalid GPU runtime directory");
    merge(
        &dir,
        &Sid::new(Role::Effects)?,
        FILE_READ_ATTRIBUTES | SYNCHRONIZE,
    )
}

/// Short-lived grants are only possible on a newly-created regular file.
/// The file stays pinned by handle through the grant and its revocation.
/// In particular, opening a source by name can never change its ACL.
pub struct OutputFile {
    file: File,
    granted: Mutex<Vec<Role>>,
}
impl OutputFile {
    pub fn reserve(path: &Path) -> Result<Self> {
        let mut options = OpenOptions::new();
        if access_mode() == AccessMode::Sandbox {
            options.access_mode(READ_CONTROL | WRITE_DAC | FILE_GENERIC_WRITE);
        }
        let file = options.create_new(true).write(true).open(path)?;
        Ok(Self {
            file,
            granted: Mutex::default(),
        })
    }
    pub fn allow(&self, role: Role) -> Result<()> {
        ensure!(
            matches!(role, Role::Playback | Role::Export),
            "invalid capture role"
        );
        if access_mode() == AccessMode::FullAccess {
            return Ok(());
        }
        let mut granted = self.granted.lock().unwrap();
        if !granted.contains(&role) {
            grant(
                &self.file,
                &Sid::new(role)?,
                FILE_GENERIC_READ | FILE_GENERIC_WRITE,
            )?;
            granted.push(role);
        }
        Ok(())
    }
    pub fn revoke(&self) -> Result<()> {
        let mut granted = self.granted.lock().unwrap();
        while let Some(role) = granted.last() {
            grant(&self.file, &Sid::new(*role)?, 0)?;
            granted.pop();
        }
        Ok(())
    }
}
impl Drop for OutputFile {
    fn drop(&mut self) {
        let _ = self.revoke();
    }
}
