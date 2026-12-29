//! The only possible source for a reduced primary token is this process.
use super::*;
use windows_sys::Win32::System::SystemServices::{
    SE_GROUP_ENABLED, SE_GROUP_INTEGRITY, SE_GROUP_LOGON_ID, SE_GROUP_USE_FOR_DENY_ONLY,
};

fn groups(token: &OwnedHandle) -> Result<Vec<usize>> {
    let mut bytes = 0;
    unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenGroups,
            ptr::null_mut(),
            0,
            &mut bytes,
        );
    }
    ensure!(
        (size_of::<TOKEN_GROUPS>()..=1024 * 1024).contains(&(bytes as usize)),
        "invalid group list size"
    );
    let mut out = vec![0usize; (bytes as usize).div_ceil(size_of::<usize>())];
    if unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenGroups,
            out.as_mut_ptr().cast(),
            bytes,
            &mut bytes,
        )
    } == 0
    {
        return Err(io::Error::last_os_error().into());
    }
    Ok(out)
}

fn entries(data: &[usize]) -> Result<&[SID_AND_ATTRIBUTES]> {
    ensure!(
        size_of_val(data) >= size_of::<TOKEN_GROUPS>(),
        "short group list"
    );
    let start = std::mem::offset_of!(TOKEN_GROUPS, Groups);
    let count = unsafe { (*data.as_ptr().cast::<TOKEN_GROUPS>()).GroupCount } as usize;
    ensure!(
        count <= (size_of_val(data) - start) / size_of::<SID_AND_ATTRIBUTES>(),
        "invalid group count"
    );
    // SAFETY: GetTokenInformation wrote a TOKEN_GROUPS followed by the SIDs.
    // The caller keeps this aligned allocation alive during all SID queries.
    Ok(unsafe { std::slice::from_raw_parts(data.as_ptr().byte_add(start).cast(), count) })
}

fn has(sid: PSID, kind: WELL_KNOWN_SID_TYPE) -> bool {
    unsafe { IsWellKnownSid(sid, kind) != 0 }
}

fn account(token: &OwnedHandle, data: &mut [usize; 32]) -> Result<PSID> {
    let mut len = 0;
    // The leading pointer in TOKEN_USER refers to a SID inside data. Callers
    // keep that storage alive until they finish using the pointer.
    ensure!(
        unsafe {
            GetTokenInformation(
                token.as_raw_handle(),
                TokenUser,
                data.as_mut_ptr().cast(),
                size_of_val(data) as u32,
                &mut len,
            )
        } != 0
            && len as usize >= size_of::<TOKEN_USER>()
            && data[0] != 0,
        "missing desktop account"
    );
    let sid = data[0] as PSID;
    ensure!(
        ![WinLocalSystemSid, WinLocalServiceSid, WinNetworkServiceSid]
            .into_iter()
            .any(|s| has(sid, s)),
        "system account not allowed"
    );
    Ok(sid)
}

fn require_level(token: &OwnedHandle, level: WELL_KNOWN_SID_TYPE) -> Result<()> {
    let mut data = [0usize; 32];
    let mut len = 0;
    ensure!(
        unsafe {
            GetTokenInformation(
                token.as_raw_handle(),
                TokenIntegrityLevel,
                data.as_mut_ptr().cast(),
                size_of_val(&data) as u32,
                &mut len,
            )
        } != 0
            && len as usize >= size_of::<TOKEN_MANDATORY_LABEL>()
            && data[0] != 0
            && has(data[0] as PSID, level),
        "unexpected media worker integrity level"
    );
    Ok(())
}

fn interactive(groups: &[SID_AND_ATTRIBUTES]) -> Result<()> {
    ensure!(
        groups
            .iter()
            .any(|g| g.Attributes & SE_GROUP_ENABLED as u32 != 0 && has(g.Sid, WinInteractiveSid)),
        "desktop user required"
    );
    Ok(())
}

pub(super) fn verify(token: &OwnedHandle) -> Result<()> {
    ensure!(!token_flag(token, TokenElevation)?, "elevated media worker");
    account(token, &mut [0; 32])?;
    require_level(token, WinMediumLabelSid)?;
    let data = groups(token)?;
    let groups = entries(&data)?;
    interactive(groups)?;
    ensure!(
        groups
            .iter()
            .all(|g| !has(g.Sid, WinBuiltinAdministratorsSid)
                || (g.Attributes & SE_GROUP_USE_FOR_DENY_ONLY as u32 != 0
                    && g.Attributes & SE_GROUP_ENABLED as u32 == 0)),
        "administrator worker"
    );
    Ok(())
}

fn reduce(current: &OwnedHandle) -> Result<OwnedHandle> {
    // Do not transform service/system tokens or raise low-integrity tokens.
    account(current, &mut [0; 32])?;
    require_level(current, WinHighLabelSid)?;
    let data = groups(current)?;
    let groups = entries(&data)?;
    interactive(groups)?;
    // Keep only ordinary desktop identities. Custom and domain groups can
    // also convey administrative rights, so retain those for denies only.
    let disabled: Vec<_> = groups
        .iter()
        .filter(|g| {
            g.Attributes & (SE_GROUP_INTEGRITY | SE_GROUP_USE_FOR_DENY_ONLY) as u32 == 0
                && g.Attributes & SE_GROUP_LOGON_ID as u32 != SE_GROUP_LOGON_ID as u32
                && ![
                    WinWorldSid,
                    WinBuiltinUsersSid,
                    WinAuthenticatedUserSid,
                    WinLocalSid,
                    WinInteractiveSid,
                    WinConsoleLogonSid,
                    WinRemoteLogonIdSid,
                ]
                .into_iter()
                .any(|sid| has(g.Sid, sid))
        })
        .map(|g| SID_AND_ATTRIBUTES {
            Sid: g.Sid,
            Attributes: 0,
        })
        .collect();
    let mut raw = ptr::null_mut();
    if unsafe {
        CreateRestrictedToken(
            current.as_raw_handle(),
            DISABLE_MAX_PRIVILEGE,
            disabled.len() as u32,
            disabled.as_ptr(),
            0,
            ptr::null(),
            0,
            ptr::null(),
            &mut raw,
        )
    } == 0
    {
        return Err(io::Error::last_os_error()).context("restrict media process token");
    }
    let reduced = unsafe { OwnedHandle::from_raw_handle(raw) };
    lower_integrity(&reduced)?;
    default_owner(&reduced)?;
    verify(&reduced)?;
    Ok(reduced)
}

fn lower_integrity(reduced: &OwnedHandle) -> Result<()> {
    #[repr(C)]
    #[derive(Default)]
    struct Label {
        label: TOKEN_MANDATORY_LABEL,
        sid: [u32; SECURITY_MAX_SID_SIZE as usize / 4],
    }
    let mut info = Label::default();
    let sid = info.sid.as_mut_ptr().cast();
    let mut len = SECURITY_MAX_SID_SIZE;
    if unsafe { CreateWellKnownSid(WinMediumLabelSid, ptr::null_mut(), sid, &mut len) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    info.label.Label = SID_AND_ATTRIBUTES {
        Sid: sid,
        Attributes: SE_GROUP_INTEGRITY as u32,
    };
    if unsafe {
        SetTokenInformation(
            reduced.as_raw_handle(),
            TokenIntegrityLevel,
            ptr::from_ref(&info).cast(),
            size_of::<TOKEN_MANDATORY_LABEL>() as u32 + len,
        )
    } == 0
    {
        return Err(io::Error::last_os_error()).context("set medium integrity");
    }
    Ok(())
}

// An elevated token may default to an Administrators-only ACL, which would
// prevent the worker from using its own new objects during DLL initialization.
// Set defaults only on the private reduced token, leaving existing ACLs alone.
fn default_owner(reduced: &OwnedHandle) -> Result<()> {
    let mut data = [0usize; 32];
    let owner = TOKEN_OWNER {
        Owner: account(reduced, &mut data)?,
    };
    if unsafe {
        SetTokenInformation(
            reduced.as_raw_handle(),
            TokenOwner,
            ptr::from_ref(&owner).cast(),
            size_of_val(&owner) as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error()).context("set user owner");
    }
    let mut acl_store = [0usize; 48];
    let acl = acl_store.as_mut_ptr().cast();
    ensure!(
        unsafe { InitializeAcl(acl, size_of_val(&acl_store) as u32, ACL_REVISION) } != 0
            && unsafe { AddAccessAllowedAce(acl, ACL_REVISION, GENERIC_ALL, owner.Owner) } != 0,
        "user default acl"
    );
    let defaults = TOKEN_DEFAULT_DACL { DefaultDacl: acl };
    if unsafe {
        SetTokenInformation(
            reduced.as_raw_handle(),
            TokenDefaultDacl,
            ptr::from_ref(&defaults).cast(),
            size_of_val(&defaults) as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error()).context("set user default ACL");
    }
    Ok(())
}

pub(crate) fn launch_token() -> Result<Option<OwnedHandle>> {
    let process = unsafe { GetCurrentProcess() };
    let current = token(process, 0)?;
    ensure!(
        !token_flag(&current, TokenIsAppContainer)?,
        "desktop process required"
    );
    if token_flag(&current, TokenElevation)? {
        // CreateRestrictedToken returns a handle with the same access mask.
        // Only that reduced token is adjusted and passed to process creation.
        return reduce(&token(
            process,
            TOKEN_DUPLICATE | TOKEN_ADJUST_DEFAULT | TOKEN_ASSIGN_PRIMARY,
        )?)
        .map(Some);
    }
    verify(&current)?;
    Ok(None)
}

#[cfg(test)]
#[test]
#[ignore = "requires an elevated interactive desktop"]
fn elevated_host_can_only_launch_reduced_workers() -> Result<()> {
    let original = token(unsafe { GetCurrentProcess() }, 0)?;
    ensure!(token_flag(&original, TokenElevation)?, "not elevated");
    ensure!(verify(&original).is_err(), "accepted elevated worker");
    let reduced = launch_token()?.context("not elevated")?;
    verify(&reduced)?;
    let (mut host, mut worker) = ([0; 32], [0; 32]);
    let host_sid = account(&original, &mut host)?;
    let worker_sid = account(&reduced, &mut worker)?;
    assert_ne!(unsafe { EqualSid(host_sid, worker_sid) }, 0);
    Ok(())
}
