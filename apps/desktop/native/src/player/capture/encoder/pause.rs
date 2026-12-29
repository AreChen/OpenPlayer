//! Only pause the dedicated child owned by this export. Keep handles, never
//! look up old thread IDs when resuming. Dropping the guard balances a pause.
#[cfg(windows)]
use super::filter::Child;
#[cfg(unix)]
use std::process::Child;

#[cfg(unix)]
pub(super) struct Pause(libc::pid_t);

#[cfg(unix)]
impl Pause {
    pub(super) fn start(child: &Child) -> std::io::Result<Self> {
        let pid = child.id() as libc::pid_t;
        // SAFETY: the owner cannot reap this child until the guard is dropped.
        if unsafe { libc::kill(pid, libc::SIGSTOP) } == 0 {
            Ok(Self(pid))
        } else {
            Err(std::io::Error::last_os_error())
        }
    }
}

#[cfg(unix)]
impl Drop for Pause {
    fn drop(&mut self) {
        unsafe {
            libc::kill(self.0, libc::SIGCONT);
        }
    }
}

#[cfg(windows)]
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE},
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
        },
        Threading::{
            GetProcessIdOfThread, OpenThread, ResumeThread, SuspendThread,
            THREAD_QUERY_LIMITED_INFORMATION, THREAD_SUSPEND_RESUME,
        },
    },
};

#[cfg(windows)]
pub(super) struct Pause(Vec<HANDLE>);

#[cfg(windows)]
impl Pause {
    pub(super) fn start(child: &Child) -> std::io::Result<Self> {
        let mut guard = Self(Vec::new());
        // SAFETY: the snapshot is closed below. The child handle is still live.
        // Recheck ownership after OpenThread to exclude recycled IDs.
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
            if snapshot == INVALID_HANDLE_VALUE {
                return Err(std::io::Error::last_os_error());
            }
            let mut entry: THREADENTRY32 = std::mem::zeroed();
            entry.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
            let mut next = Thread32First(snapshot, &mut entry);
            while next != 0 {
                if entry.th32OwnerProcessID == child.id() {
                    let thread = OpenThread(
                        THREAD_QUERY_LIMITED_INFORMATION | THREAD_SUSPEND_RESUME,
                        0,
                        entry.th32ThreadID,
                    );
                    if !thread.is_null() {
                        if GetProcessIdOfThread(thread) == child.id()
                            && SuspendThread(thread) != u32::MAX
                        {
                            guard.0.push(thread);
                        } else {
                            CloseHandle(thread);
                        }
                    }
                }
                next = Thread32Next(snapshot, &mut entry);
            }
            CloseHandle(snapshot);
        }
        if guard.0.is_empty() {
            return Err(std::io::Error::other("Cannot pause encoder"));
        }
        Ok(guard)
    }
}

#[cfg(windows)]
impl Drop for Pause {
    fn drop(&mut self) {
        for thread in self.0.drain(..) {
            // SAFETY: each retained handle has exactly one successful suspend.
            unsafe {
                ResumeThread(thread);
                CloseHandle(thread);
            }
        }
    }
}
