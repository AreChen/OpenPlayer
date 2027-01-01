// The strict snap cannot nest bubblewrap. Constrain the child before its first file grant.
use crate::Role;
use anyhow::{Context, Result, ensure};
use rustix::fs::{Mode, OFlags, open};
use std::{env, path::PathBuf, process::Command};
use std::{
    io,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    path::Path,
};

// linux/landlock.h. Only the original 8-byte filesystem ruleset is needed.
const ALL_FS_V3: u64 = (1 << 15) - 1;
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

fn limit_files(root: &Path, output: Option<&Path>) -> Result<()> {
    let access = ALL_FS_V3;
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
    let read = |path: &Path| {
        if path.exists() {
            allow(&rules, path, READ | if path.is_dir() { 1 << 3 } else { 0 })?;
        }
        Ok::<_, io::Error>(())
    };
    read(&root.join("usr/lib"))?;
    read(&root.join("usr/share"))?;
    for path in [
        "/usr/lib",
        "/usr/share/fonts",
        "/usr/share/fontconfig",
        "/etc/fonts",
        "/var/cache/fontconfig",
        "/proc/cpuinfo",
        "/proc/meminfo",
        "/dev/random",
        "/dev/urandom",
        "/dev/zero",
    ] {
        read(Path::new(path))?;
    }
    allow(&rules, Path::new("/dev/null"), READ | WRITE)?;
    if let Some(dir) = output {
        // Only update the capture files pre-created by the broker.
        allow(&rules, dir, READ | WRITE | TRUNCATE)?;
        read(&root.join("gpu-2404"))?;
        for path in [
            "/sys/dev/char",
            "/sys/devices",
            "/sys/class/drm",
            "/sys/bus/pci",
            "/usr/share/vulkan",
            "/etc/vulkan",
            "/etc/pulse/client.conf",
        ] {
            read(Path::new(path))?;
        }
        for path in crate::bubblewrap::render_nodes() {
            if path.exists() {
                allow(&rules, &path, READ | WRITE)?;
            }
        }
    }
    // SAFETY: The descriptor is live, both syscalls modify only this worker.
    if unsafe {
        libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) < 0
            || libc::syscall(libc::SYS_landlock_restrict_self, rules.as_raw_fd(), 0) < 0
    } {
        return Err(io::Error::last_os_error().into());
    }
    Ok(())
}

const OUTPUT: &str = "OPENPLAYER_CAPTURE_DIR";

fn snap_root(exe: &Path) -> Result<&Path> {
    let root = exe.ancestors().nth(3).context("missing snap root")?;
    ensure!(
        root.parent() == Some(Path::new("/snap/openplayer-ai"))
            && exe == root.join("usr/bin/openplayer-desktop"),
        "unexpected snap installation"
    );
    Ok(root)
}

pub(super) fn launch(exe: &Path, role: Role) -> Result<(Command, Option<tempfile::TempDir>)> {
    let root = snap_root(exe)?;
    let mut cmd = Command::new(exe);
    cmd.env_clear()
        .current_dir("/")
        .env("LANG", "C.UTF-8")
        .env("HOME", "/nonexistent");
    // Retain only library/driver locations selected by the Store GPU wrapper.
    for name in [
        "LD_LIBRARY_PATH",
        "XDG_DATA_DIRS",
        "LIBVA_DRIVERS_PATH",
        "LIBGL_DRIVERS_PATH",
        "VK_DRIVER_FILES",
        "VK_ICD_FILENAMES",
        "__EGL_VENDOR_LIBRARY_DIRS",
    ] {
        if let Some(value) = env::var_os(name) {
            let paths = env::split_paths(&value).filter(|p| {
                p.starts_with(root)
                    || p.starts_with("/usr/")
                    || p.starts_with("/var/lib/snapd/lib/")
            });
            cmd.env(name, env::join_paths(paths)?);
        }
    }
    let output = if role == Role::Playback {
        let scratch = tempfile::Builder::new()
            .prefix("openplayer-output-")
            .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
            .tempdir_in("/tmp")?;
        cmd.env(OUTPUT, scratch.path());
        // SAFETY: getuid takes no arguments.
        let uid = unsafe { libc::getuid() };
        cmd.env("PULSE_SERVER", format!("unix:/run/user/{uid}/pulse/native"));
        Some(scratch)
    } else {
        None
    };
    Ok((cmd, output))
}

pub(super) fn restrict(role: Role) -> Result<()> {
    let exe = env::current_exe()?;
    let root = snap_root(&exe)?;
    let output = if role == Role::Playback {
        let path = PathBuf::from(env::var_os(OUTPUT).context("missing capture directory")?);
        ensure!(
            path.parent() == Some(Path::new("/tmp")) && path.is_dir() && !path.is_symlink(),
            "invalid capture directory"
        );
        Some(path)
    } else {
        None
    };
    // Landlock is per-thread. No media, audio or renderer threads may exist yet.
    ensure!(
        std::fs::read_dir("/proc/self/task")?.count() == 1,
        "media worker already threaded"
    );
    limit_files(root, output.as_deref()).context("Snap media file policy")?;
    limit_sockets(role).context("Snap media syscall policy")
}

// libseccomp is part of core24. Resolve architecture-specific syscall ids
// via libc and let libseccomp validate the architecture of each call.
#[repr(C)]
struct Compare {
    arg: libc::c_uint,
    op: libc::c_int,
    a: u64,
    b: u64,
}
type Filter = *mut libc::c_void;
#[link(name = "libseccomp.so.2", kind = "dylib", modifiers = "+verbatim")]
unsafe extern "C" {
    fn seccomp_init(default: u32) -> Filter;
    fn seccomp_rule_add_array(
        ctx: Filter,
        action: u32,
        syscall: i32,
        count: u32,
        args: *const Compare,
    ) -> i32;
    fn seccomp_load(ctx: Filter) -> i32;
    fn seccomp_release(ctx: Filter);
}

fn limit_sockets(role: Role) -> Result<()> {
    const ALLOW: u32 = 0x7fff0000;
    const DENY: u32 = 0x00050000 | libc::EPERM as u32;
    const NE: i32 = 1;
    // SAFETY: This scope owns the context until release. The comparison array
    // and its length are kept together and are only borrowed during rule_add.
    unsafe {
        let ctx = seccomp_init(ALLOW);
        ensure!(!ctx.is_null(), "cannot allocate filter");
        let rule = |sys: libc::c_long, args: &[Compare]| -> Result<()> {
            let rc =
                seccomp_rule_add_array(ctx, DENY, sys as i32, args.len() as u32, args.as_ptr());
            ensure!(rc == 0, "cannot install syscall rule {sys}: {rc}");
            Ok(())
        };
        let result = (|| {
            for sys in [
                libc::SYS_execve,
                libc::SYS_execveat,
                libc::SYS_ptrace,
                libc::SYS_process_vm_readv,
                libc::SYS_process_vm_writev,
                libc::SYS_pidfd_getfd,
                libc::SYS_io_uring_setup,
                libc::SYS_kill,
                libc::SYS_pidfd_send_signal,
                libc::SYS_bind,
                libc::SYS_listen,
            ] {
                rule(sys, &[])?;
            }
            // Playback needs a local audio socket. Previews use only the
            // inherited broker descriptors. Snap still governs Unix IPC.
            if role == Role::Playback {
                rule(
                    libc::SYS_socket,
                    &[Compare {
                        arg: 0,
                        op: NE,
                        a: libc::AF_UNIX as u64,
                        b: 0,
                    }],
                )?;
            } else {
                rule(libc::SYS_socket, &[])?;
                rule(libc::SYS_connect, &[])?;
            }
            let rc = seccomp_load(ctx);
            ensure!(rc == 0, "cannot activate filter: {rc}");
            Ok(())
        })();
        seccomp_release(ctx);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs::File, io::Read, net::TcpListener};

    #[test]
    fn only_revision_installations() {
        for revision in ["x1", "2"] {
            let root = PathBuf::from(format!("/snap/openplayer-ai/{revision}"));
            assert_eq!(
                snap_root(&root.join("usr/bin/openplayer-desktop")).unwrap(),
                root
            );
        }
        assert!(snap_root(Path::new("/usr/bin/openplayer-desktop")).is_err());
    }

    // Run in a disposable process. Each policy is irreversible on its thread.
    #[test]
    #[ignore = "requires Landlock ABI 3, libseccomp and a disposable test process"]
    fn grant_only() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let input = temp.path().join("media");
        let output = temp.path().join("output");
        let capture = output.join("frame");
        std::fs::create_dir(&output)?;
        std::fs::write(&input, b"clip")?;
        std::fs::write(&capture, b"")?;
        for role in [Role::Playback, Role::Preview] {
            let mut grant = File::open(&input)?;
            let root = env::var_os("SNAP")
                .map(PathBuf::from)
                .unwrap_or_else(|| temp.path().to_owned());
            let (input, output, capture) = (input.clone(), output.clone(), capture.clone());
            std::thread::spawn(move || -> Result<()> {
                let can_capture = role == Role::Playback;
                limit_files(&root, can_capture.then_some(output.as_path()))?;
                limit_sockets(role)?;
                let mut bytes = Vec::new();
                grant.read_to_end(&mut bytes)?;
                assert_eq!(bytes, b"clip");
                assert!(File::open(&input).is_err());
                assert!(File::create(&input).is_err());
                assert!(File::create(output.join("other")).is_err());
                assert_eq!(File::create(&capture).is_ok(), can_capture);
                assert_eq!(
                    TcpListener::bind("127.0.0.1:0").unwrap_err().kind(),
                    io::ErrorKind::PermissionDenied
                );
                assert!(std::net::UdpSocket::bind("[::1]:0").is_err());
                Ok(())
            })
            .join()
            .expect("policy assertion failed")?;
        }
        Ok(())
    }
}
