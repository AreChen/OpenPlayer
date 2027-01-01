use super::*;
use crate::security::{Sid, wide};
use std::{
    ffi::{OsStr, OsString},
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::PathBuf,
    ptr::{self, null, null_mut},
};
use windows_sys::Win32::{
    Security::SECURITY_CAPABILITIES,
    System::{JobObjects::*, LibraryLoader::*, SystemInformation::GetWindowsDirectoryW},
};

fn ok(result: i32) -> io::Result<()> {
    if result == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

pub(super) fn duplicate(raw: HANDLE, target: HANDLE, inherit: bool) -> Result<HANDLE> {
    let mut copy = null_mut();
    ok(unsafe {
        DuplicateHandle(
            GetCurrentProcess(),
            raw,
            target,
            &mut copy,
            0,
            inherit.into(),
            DUPLICATE_SAME_ACCESS,
        )
    })?;
    Ok(copy)
}

fn inheritable(handle: BorrowedHandle<'_>) -> Result<OwnedHandle> {
    let copy = duplicate(handle.as_raw_handle(), unsafe { GetCurrentProcess() }, true)?;
    Ok(unsafe { OwnedHandle::from_raw_handle(copy) })
}

fn limits(role: Role) -> JOBOBJECT_EXTENDED_LIMIT_INFORMATION {
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION {
        BasicLimitInformation: JOBOBJECT_BASIC_LIMIT_INFORMATION {
            LimitFlags: JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
                | JOB_OBJECT_LIMIT_ACTIVE_PROCESS
                | JOB_OBJECT_LIMIT_PROCESS_MEMORY,
            ActiveProcessLimit: 1,
            ..Default::default()
        },
        ProcessMemoryLimit: match role {
            Role::Preview => 1024 << 20,
            Role::Playback | Role::Export => 4096 << 20,
            Role::Effects => 8192 << 20,
        },
        ..Default::default()
    }
}

fn job(role: Role) -> Result<OwnedHandle> {
    let job = unsafe { CreateJobObjectW(null(), null()) };
    if job.is_null() {
        return Err(io::Error::last_os_error().into());
    }
    let job = unsafe { OwnedHandle::from_raw_handle(job) };
    let limits = limits(role);
    ok(unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            ptr::from_ref(&limits).cast(),
            size_of_val(&limits) as u32,
        )
    })?;
    Ok(job)
}

/// An ordinary invocation of the executable has no media job. Require the
/// immediate job to match the role even for a non-AppContainer worker.
pub(super) fn verify_worker_job(role: Role) -> Result<()> {
    let mut actual = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    ok(unsafe {
        QueryInformationJobObject(
            null_mut(),
            JobObjectExtendedLimitInformation,
            ptr::from_mut(&mut actual).cast(),
            size_of_val(&actual) as u32,
            null_mut(),
        )
    })?;
    let expected = limits(role);
    let flags = expected.BasicLimitInformation.LimitFlags;
    ensure!(
        actual.BasicLimitInformation.LimitFlags & flags == flags
            && actual.BasicLimitInformation.ActiveProcessLimit == 1
            && actual.ProcessMemoryLimit == expected.ProcessMemoryLimit,
        "invalid media worker job"
    );
    Ok(())
}

struct Attributes(Vec<usize>);
impl Attributes {
    fn new() -> Result<Self> {
        let mut len = 0;
        unsafe { InitializeProcThreadAttributeList(null_mut(), 3, 0, &mut len) };
        ensure!(len != 0, "cannot size worker attributes");
        let mut words = vec![0usize; len.div_ceil(size_of::<usize>())];
        ok(unsafe {
            InitializeProcThreadAttributeList(words.as_mut_ptr().cast(), 3, 0, &mut len)
        })?;
        Ok(Self(words))
    }

    fn ptr(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.0.as_mut_ptr().cast()
    }

    // All referenced values live through CreateProcessW.
    fn add<T>(&mut self, key: u32, value: &T) -> Result<()> {
        ok(unsafe {
            UpdateProcThreadAttribute(
                self.ptr(),
                0,
                key as usize,
                ptr::from_ref(value).cast(),
                size_of_val(value),
                null_mut(),
                null(),
            )
        })?;
        Ok(())
    }
}

impl Drop for Attributes {
    fn drop(&mut self) {
        unsafe { DeleteProcThreadAttributeList(self.ptr()) }
    }
}

fn runtime() -> Result<PathBuf> {
    let mut buf = vec![0u16; 32768];
    let module = unsafe { GetModuleHandleW(windows_sys::w!("libmpv-2.dll")) };
    // This crate's test executable only exercises the broker, without libmpv.
    #[cfg(test)]
    if module.is_null() {
        return Ok(std::env::current_exe()?);
    }
    ensure!(!module.is_null(), "libmpv not loaded");
    let len = unsafe { GetModuleFileNameW(module, buf.as_mut_ptr(), buf.len() as u32) } as usize;
    ensure!((1..buf.len()).contains(&len), "libmpv path unavailable");
    Ok(OsString::from_wide(&buf[..len]).into())
}

fn environment(descriptor: &str, runtime: &Path) -> Result<(Vec<u16>, Vec<u16>)> {
    let mut windows = vec![0u16; 32768];
    let len = unsafe { GetWindowsDirectoryW(windows.as_mut_ptr(), windows.len() as u32) } as usize;
    ensure!(
        (1..windows.len()).contains(&len),
        "Windows directory unavailable"
    );
    windows.truncate(len + 1);
    let win = PathBuf::from(OsString::from_wide(&windows[..len]));
    let path = std::env::join_paths([runtime, &win.join("System32"), &win])?;
    let mut block = Vec::new();
    // No host secrets, debug flags, command hooks or user search paths.
    for key in [
        "ALLUSERSPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
        WORKER_ENV,
        "PATH",
        "ProgramData",
        "ProgramFiles",
        "SystemDrive",
        "SystemRoot",
        "TEMP",
        "TMP",
        "USERPROFILE",
        "WINDIR",
    ] {
        let Some(value) = (match key {
            WORKER_ENV => Some(OsString::from(descriptor)),
            "PATH" => Some(path.clone()),
            _ => std::env::var_os(key),
        }) else {
            continue;
        };
        block.extend(OsStr::new(key).encode_wide());
        block.push('=' as u16);
        block.extend(wide(&value));
    }
    block.push(0);
    Ok((block, windows))
}

pub(super) fn launch(
    role: Role,
    harness: bool,
    shell_root: Option<&Path>,
    input: BorrowedHandle<'_>,
    output: BorrowedHandle<'_>,
) -> Result<Process> {
    let (exe, dll) = if let Some(root) = shell_root {
        ensure!(
            root.is_absolute()
                && role == Role::Preview
                && !harness
                && access_mode() == AccessMode::Sandbox,
            "shell previews require the isolated preview role"
        );
        (
            root.join("openplayer-desktop.exe"),
            root.join("libmpv-2.dll"),
        )
    } else {
        (std::env::current_exe()?, runtime()?)
    };
    // Serialize ACL merges across concurrent preview decoders. Installed files
    // under Program Files may already be executable without WRITE_DAC.
    static READY: Mutex<Vec<Role>> = Mutex::new(Vec::new());
    let sid = if shell_root.is_some() {
        // Explorer only consumes the profile prepared by setup or the player.
        // A COM call may never grant permissions or change application files.
        Some(Sid::new(Role::Preview)?)
    } else if access_mode() == AccessMode::Sandbox {
        let mut done = READY.lock().unwrap();
        Some(if done.contains(&role) {
            Sid::new(role)?
        } else {
            let sid = Sid::ensure_profile(role)?;
            // MSIX image ACLs are managed by Windows. Never try to rewrite them.
            // The worker token and the job are still checked below.
            let mut len = 0;
            if unsafe {
                windows_sys::Win32::Storage::Packaging::Appx::GetCurrentPackageFullName(
                    &mut len,
                    null_mut(),
                )
            } == APPMODEL_ERROR_NO_PACKAGE
            {
                for image in [&exe, &dll] {
                    if let Err(e) = security::allow_image(image, &sid) {
                        eprintln!("Media image access for {role:?}: {e}");
                    }
                }
            }
            done.push(role);
            sid
        })
    } else {
        None
    };
    let args = if cfg!(test) && harness {
        "--exact tests::worker_entry --ignored --nocapture --test-threads=1"
    } else if harness {
        "--exact player::isolation::worker_entry --ignored --nocapture --test-threads=1"
    } else {
        WORKER_ARG
    };
    let command = wide(OsStr::new(&format!("openplayer-desktop.exe {args}")));
    let input = inheritable(input)?;
    let output = inheritable(output)?;
    let handles = [input.as_raw_handle(), output.as_raw_handle()];
    let descriptor = serde_json::to_string(&(role, handles[0] as usize, handles[1] as usize))?;
    let (env, cwd) = environment(&descriptor, dll.parent().context("libmpv location")?)?;
    Start {
        exe: &exe,
        role,
        sid,
        command,
        env,
        cwd,
        flags: 0,
    }
    .run(&handles, false)
}

struct Start<'a> {
    exe: &'a Path,
    role: Role,
    sid: Option<Sid>,
    command: Vec<u16>,
    env: Vec<u16>,
    cwd: Vec<u16>,
    flags: u32,
}

impl Start<'_> {
    fn run<const N: usize>(self, handles: &[HANDLE; N], stdio: bool) -> Result<Process> {
        let Start {
            exe,
            role,
            sid,
            mut command,
            env,
            cwd,
            flags,
        } = self;
        let application = wide(exe.as_os_str());
        let job = job(role)?;
        let capabilities;
        let mut reduced = None;
        let jobs = [job.as_raw_handle()];
        let mut attrs = Attributes::new()?;
        attrs.add(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, handles)?;
        match access_mode() {
            AccessMode::Sandbox => {
                capabilities = SECURITY_CAPABILITIES {
                    AppContainerSid: sid.as_ref().context("missing sandbox identity")?.0,
                    ..Default::default()
                };
                attrs.add(PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, &capabilities)?;
            }
            AccessMode::FullAccess => reduced = security::launch_token()?,
        }
        attrs.add(PROC_THREAD_ATTRIBUTE_JOB_LIST, &jobs)?;
        let mut startup = STARTUPINFOEXW::default();
        startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        if stdio {
            let [input, output, error] = handles.as_slice() else {
                anyhow::bail!("missing std handles")
            };
            startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
            startup.StartupInfo.hStdInput = *input;
            startup.StartupInfo.hStdOutput = *output;
            startup.StartupInfo.hStdError = *error;
        }
        startup.lpAttributeList = attrs.ptr();
        let mut child = PROCESS_INFORMATION::default();
        // The job, handle allowlist and token are applied atomically, before the
        // entry point and even the loader's DLL initializers run.
        let flags =
            EXTENDED_STARTUPINFO_PRESENT | CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT | flags;
        ok(unsafe {
            if let Some(reduced) = reduced {
                CreateProcessAsUserW(
                    reduced.as_raw_handle(),
                    application.as_ptr(),
                    command.as_mut_ptr(),
                    null(),
                    null(),
                    1,
                    flags,
                    env.as_ptr().cast(),
                    cwd.as_ptr(),
                    &startup.StartupInfo,
                    &mut child,
                )
            } else {
                CreateProcessW(
                    application.as_ptr(),
                    command.as_mut_ptr(),
                    null(),
                    null(),
                    1,
                    flags,
                    env.as_ptr().cast(),
                    cwd.as_ptr(),
                    &startup.StartupInfo,
                    &mut child,
                )
            }
        })
        .with_context(|| format!("launch {role:?} worker"))?;
        let process = unsafe { OwnedHandle::from_raw_handle(child.hProcess) };
        unsafe { CloseHandle(child.hThread) };
        ensure!(
            security::worker_mode(process.as_raw_handle(), role)? == access_mode(),
            "unexpected media worker token"
        );
        Ok(Process {
            process,
            _job: job,
            deadline: Mutex::new(None),
        })
    }
}

// Quote for the Windows C runtime. No shell is involved. Backslashes are
// doubled only at a quote or before the closing delimiter.
fn push_argument(line: &mut Vec<u16>, arg: &OsStr) -> Result<()> {
    const QUOTE: u16 = b'"' as u16;
    const ESC: u16 = b'\\' as u16;
    if !line.is_empty() {
        line.push(b' ' as u16)
    }
    line.push(QUOTE);
    let mut slashes = 0;
    for unit in arg.encode_wide() {
        ensure!(unit != 0, "embedded NUL in encoder argument");
        if unit == ESC {
            slashes += 1;
            continue;
        }
        let count = if unit == QUOTE {
            slashes * 2 + 1
        } else {
            slashes
        };
        line.extend(std::iter::repeat_n(ESC, count));
        line.push(unit);
        slashes = 0;
    }
    line.extend(std::iter::repeat_n(ESC, slashes * 2));
    line.push(QUOTE);
    ensure!(line.len() < 32767, "oversize encoder command");
    Ok(())
}

pub(super) fn filter(
    cmd: &std::process::Command,
    flags: u32,
    streams: [&File; 3],
) -> Result<Process> {
    let exe = Path::new(cmd.get_program());
    ensure!(
        exe.is_absolute()
            && exe
                .file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case("ffmpeg.exe")),
        "expected an absolute FFmpeg image"
    );
    ensure!(
        matches!(flags, 0 | IDLE_PRIORITY_CLASS | BELOW_NORMAL_PRIORITY_CLASS),
        "unexpected filter flags"
    );
    let role = Role::Export;
    let sid = match access_mode() {
        AccessMode::Sandbox => Some(Sid::ensure_profile(role)?),
        AccessMode::FullAccess => None,
    };
    // The encoder may be installed by another application. Never change its
    // permissions. CreateProcess maps the selected image in the broker.
    let mut command = Vec::new();
    push_argument(&mut command, exe.as_os_str())?;
    for arg in cmd.get_args() {
        push_argument(&mut command, arg)?;
    }
    command.push(0);
    let (env, mut cwd) = environment("", exe.parent().context("missing encoder directory")?)?;
    if let Some(dir) = cmd.get_current_dir() {
        ensure!(dir.is_absolute(), "invalid encoder working directory");
        cwd = wide(dir.as_os_str());
    }
    let [input, output, error] = streams.map(|f| inheritable(f.as_handle()));
    let owned = [input?, output?, error?];
    let handles = owned.each_ref().map(AsRawHandle::as_raw_handle);
    Start {
        exe,
        role,
        sid,
        command,
        env,
        cwd,
        flags,
    }
    .run(&handles, true)
}
