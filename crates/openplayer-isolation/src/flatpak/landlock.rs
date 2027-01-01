//! Flatpak includes procfs. Restrict path-based opens (including procfs links
//! to inherited media descriptors) before the first grant. Landlock ABI 3
//! covers both writing and truncation. Older kernels fail closed.
use anyhow::Result;
use rustix::fs::{Mode, OFlags, open};
use std::{
    io,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    path::Path,
};

// linux/landlock.h. Only the original 8-byte filesystem ruleset is needed.
const EXECUTE: u64 = 1;
const WRITE: u64 = 1 << 1;
const READ: u64 = 1 << 2;
const TRUNCATE: u64 = 1 << 14;
const PATH_BENEATH: libc::c_int = 1;
#[repr(C, packed)]
struct PathRule {
    access: u64,
    parent: libc::c_int,
}

fn allow(rules: &OwnedFd, path: &Path, access: u64) -> io::Result<()> {
    let fd = open(path, OFlags::PATH | OFlags::CLOEXEC, Mode::empty())?;
    let rule = PathRule {
        access,
        parent: fd.as_raw_fd(),
    };
    // SAFETY: Both file descriptors and the packed UAPI structure are live
    // for the entire call. Landlock copies the rule, retaining the inode.
    if unsafe {
        libc::syscall(
            libc::SYS_landlock_add_rule,
            rules.as_raw_fd(),
            PATH_BENEATH,
            &raw const rule,
            0,
        )
    } < 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub(super) fn restrict(output: Option<&Path>) -> Result<()> {
    let access = EXECUTE | READ | WRITE | TRUNCATE;
    // SAFETY: Pass exactly the initialized first field of landlock_ruleset_attr.
    let fd = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            &raw const access,
            size_of::<u64>(),
            0,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error().into());
    }
    // SAFETY: The successful syscall returned a fresh ruleset descriptor.
    let rules = unsafe { OwnedFd::from_raw_fd(fd as _) };
    for path in [
        "/app",
        "/usr",
        "/etc",
        "/proc",
        "/sys",
        "/var/cache",
        "/run/host/fonts",
        "/run/host/local-fonts",
        "/dev/random",
        "/dev/urandom",
        "/dev/zero",
    ]
    .map(Path::new)
    {
        if path.try_exists()? {
            allow(&rules, path, READ)?;
        }
    }
    allow(&rules, Path::new("/dev/null"), READ | WRITE)?;
    // --sandbox has a private /tmp. Never allow the parent's temporary tree.
    allow(&rules, Path::new("/tmp"), READ | WRITE | TRUNCATE)?;
    if let Some(dir) = output {
        allow(&rules, dir, READ | WRITE | TRUNCATE)?;
        for path in crate::bubblewrap::render_nodes() {
            if path.try_exists()? {
                allow(&rules, &path, READ | WRITE)?;
            }
        }
    }
    // SAFETY: No pointers. This applies only to the worker and its future
    // threads. The broker never changes its own privileges.
    if unsafe {
        libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) < 0
            || libc::syscall(libc::SYS_landlock_restrict_self, rules.as_raw_fd(), 0) < 0
    } {
        return Err(io::Error::last_os_error().into());
    }
    Ok(())
}
