//! Linux media worker policy. Only the broker opens a media path. Never bind a
//! user's media directory, profile, session bus or display server into a worker.
use crate::{AccessMode, Role};
use anyhow::{Context, Result, ensure};
use std::{env, os::unix::fs::FileTypeExt, path::Path, process::Command};

pub(super) fn command(
    role: Role,
    mode: AccessMode,
    harness: bool,
) -> Result<(Command, Option<tempfile::TempDir>)> {
    let exe = env::current_exe()?;
    // Ordinary Rust tests also run on builders without user namespaces. The
    // desktop always passes false. The separate isolation tests require bwrap.
    if mode == AccessMode::FullAccess || (harness && env::var_os("OPENPLAYER_TEST_BWRAP").is_none())
    {
        return Ok((Command::new(exe), None));
    }
    let launcher = Path::new("/usr/bin/bwrap");
    ensure!(
        launcher.is_file(),
        "Linux media sandbox requires bubblewrap"
    );
    let mut cmd = Command::new(launcher);
    cmd.env_clear().current_dir("/").args([
        "--unshare-all",
        "--unshare-user",
        "--disable-userns",
        "--die-with-parent",
        "--new-session",
        "--cap-drop",
        "ALL",
        "--dev",
        "/dev",
        "--tmpfs",
        "/tmp",
        "--dir",
        "/tmp/home",
        "--setenv",
        "HOME",
        "/tmp/home",
        "--setenv",
        "LANG",
        "C.UTF-8",
        "--chdir",
        "/tmp",
    ]);
    for path in [
        "/usr/lib",
        "/usr/lib64",
        "/lib",
        "/lib64",
        "/etc/ld.so.cache",
        // Debian's system FFmpeg resolves these DSOs through alternatives.
        "/etc/alternatives/libblas.so.3-x86_64-linux-gnu",
        "/etc/alternatives/liblapack.so.3-x86_64-linux-gnu",
        "/etc/alternatives/libblas.so.3-aarch64-linux-gnu",
        "/etc/alternatives/liblapack.so.3-aarch64-linux-gnu",
        "/etc/localtime",
        "/proc/cpuinfo",
        "/proc/meminfo",
        "/etc/fonts",
        "/usr/share/fontconfig",
        "/usr/share/fonts",
        "/var/cache/fontconfig",
    ] {
        cmd.args(["--ro-bind-try", path, path]);
    }
    // AppImage mounts its binaries in usr/bin and its private DSOs in usr/lib.
    // Portable builds may have lib next to the binary. Never forward arbitrary
    // host loader paths or expose the rest of the executable's directory.
    let bin = exe.parent().context("missing application directory")?;
    let package = if bin.ends_with("bin") {
        bin.parent().unwrap_or(bin)
    } else {
        bin
    };
    let libs = package.join("lib");
    if libs.join("libmpv.so.2").is_file() && !libs.starts_with("/usr") {
        cmd.arg("--ro-bind").arg(&libs).arg("/app/lib");
        let search = if role == Role::Playback && bind_va_runtime(&mut cmd, &libs) {
            "/app/va:/app/lib"
        } else {
            "/app/lib"
        };
        cmd.args(["--setenv", "LD_LIBRARY_PATH", search]);
    }
    let mut output = None;
    if role == Role::Playback {
        playback_devices(&mut cmd);
        // mpv reopens screenshots and recordings by filename. Give it a
        // fresh per-worker directory, never the user's destination folder.
        // The host only imports data via descriptors it created itself.
        let scratch = tempfile::Builder::new()
            .prefix("openplayer-output-")
            .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
            .tempdir()?;
        cmd.arg("--bind")
            .arg(scratch.path())
            .arg("/run/openplayer-output");
        output = Some(scratch);
    }
    cmd.arg("--ro-bind")
        .arg(exe)
        .args(["/app/worker", "--", "/app/worker"]);
    Ok((cmd, output))
}

// A bundled Debian libva may not know the host's DRI path or Mesa's driver
// entry point. Prefer the matching system VA libraries as a set. Expose only
// these SONAMEs from directories already mounted read-only, never the host's
// LD_LIBRARY_PATH or driver overrides. Incomplete installations use the bundle.
fn bind_va_runtime(cmd: &mut Command, libs: &Path) -> bool {
    const VA: [&str; 4] = [
        "libva.so.2",
        "libva-drm.so.2",
        "libva-x11.so.2",
        "libva-wayland.so.2",
    ];
    if !libs.join(VA[0]).is_file() {
        return false;
    }
    let needed = VA.map(|name| (name, libs.join(name).is_file()));
    // Never select the 32-bit /usr/lib on a multilib Fedora installation.
    let paths = [
        #[cfg(target_arch = "x86_64")]
        "/usr/lib/x86_64-linux-gnu",
        #[cfg(target_arch = "aarch64")]
        "/usr/lib/aarch64-linux-gnu",
        "/usr/lib64",
        "/usr/lib",
    ];
    for dir in paths.map(Path::new) {
        if (dir == Path::new("/usr/lib") && Path::new("/usr/lib64/dri").is_dir())
            || !dir.join("dri").is_dir()
            || !needed
                .iter()
                .all(|(name, required)| !required || dir.join(name).is_file())
        {
            continue;
        }
        for (name, required) in needed {
            if required {
                cmd.arg("--ro-bind")
                    .arg(dir.join(name))
                    .arg(Path::new("/app/va").join(name));
            }
        }
        return true;
    }
    false
}

fn playback_devices(cmd: &mut Command) {
    // Keep the audio server private to the playback worker. Do not forward
    // XDG_RUNTIME_DIR itself, the session bus or the user's Pulse config.
    if let Some(runtime) = env::var_os("XDG_RUNTIME_DIR") {
        let socket = Path::new(&runtime).join("pulse/native");
        if socket.is_absolute()
            && socket
                .symlink_metadata()
                .is_ok_and(|m| m.file_type().is_socket())
        {
            cmd.arg("--ro-bind").arg(socket).args([
                "/run/pulse/native",
                "--setenv",
                "PULSE_SERVER",
                "unix:/run/pulse/native",
            ]);
        }
    }
    for path in [
        "/sys/dev/char",
        "/sys/devices",
        "/sys/class/drm",
        "/sys/bus/pci",
        "/usr/share/drirc.d",
        "/usr/share/libdrm",
        "/usr/share/glvnd",
        "/usr/share/vulkan",
        "/etc/vulkan",
        "/etc/pulse/client.conf",
    ] {
        cmd.args(["--ro-bind-try", path, path]);
    }
    // Render nodes are enough for VA-API. Do not grant modesetting or input.
    for (dir, prefix) in [("/dev/dri", "renderD"), ("/dev", "nvidia")] {
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                if name
                    .to_str()
                    .and_then(|n| n.strip_prefix(prefix))
                    .is_some_and(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()))
                {
                    cmd.arg("--dev-bind-try")
                        .arg(entry.path())
                        .arg(entry.path());
                }
            }
        }
    }
    for path in ["/dev/nvidiactl", "/dev/nvidia-uvm"] {
        cmd.args(["--dev-bind-try", path, path]);
    }
}
