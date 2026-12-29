//! The desktop process never enters Seatbelt. Only this freshly launched child
//! loads the profile, before accepting any media descriptor or decoding request.
use super::*;
use anyhow::Context;
use nix::sys::socket::{ControlMessage, ControlMessageOwned, MsgFlags, recvmsg, sendmsg};
use std::{
    collections::HashMap,
    ffi::{CStr, CString, c_char},
    io::{IoSlice, IoSliceMut},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::{
            fs::OpenOptionsExt,
            net::{UnixDatagram, UnixStream},
        },
    },
    path::Path,
    process::{Child, Command, Stdio},
    sync::{
        LazyLock,
        atomic::{AtomicUsize, Ordering},
    },
};
use tempfile::TempDir;

#[link(name = "sandbox")]
unsafe extern "C" {
    fn sandbox_init(profile: *const c_char, flags: u64, error: *mut *mut c_char) -> i32;
    fn sandbox_free_error(error: *mut c_char);
}

fn restrict(spool: &str, role: Role) -> Result<()> {
    ensure!(
        spool.starts_with('/') && !spool.contains(['"', '\\', '\n', '\r']),
        "invalid workspace"
    );
    let output = if role == Role::Preview {
        String::new()
    } else {
        format!(r#"(allow file-read-data file-write-data (subpath "{spool}"))"#)
    };
    let profile = CString::new(format!(
        r#"(version 1)
(deny default)
(allow file-read-metadata sysctl-read mach-lookup iokit-open ipc-posix-shm*)
(allow signal (target self))
(allow file-read* (subpath "/System/Library") (subpath "/usr/lib") (subpath "/usr/share")
 (subpath "/Library/Fonts") (literal "/dev/random") (literal "/dev/urandom") (literal "/dev/null"))
{output}
"#
    ))?;
    let mut error = std::ptr::null_mut();
    // SAFETY: both pointers live through the call; the library owns the diagnostic.
    if unsafe { sandbox_init(profile.as_ptr(), 0, &mut error) } != 0 {
        if error.is_null() {
            anyhow::bail!("Seatbelt unavailable")
        }
        let detail = unsafe { CStr::from_ptr(error) }
            .to_string_lossy()
            .into_owned();
        unsafe { sandbox_free_error(error) };
        anyhow::bail!("Seatbelt: {detail}")
    }
    Ok(())
}

/// A pre-created file. The sandbox grants data writes but not create, rename
/// or unlink. The host reads back from the original descriptor, never a path
/// supplied by a worker.
pub struct Output(tempfile::NamedTempFile);
impl Output {
    pub fn path(&self) -> &Path {
        self.0.path()
    }
    pub fn collect(&self, target: &Path) -> Result<()> {
        use std::io::Seek;
        let mut file = self.0.as_file();
        file.rewind()?;
        let mut dest = File::options()
            .custom_flags(libc::O_NOFOLLOW)
            .write(true)
            .truncate(true)
            .open(target)?;
        std::io::copy(&mut file, &mut dest)?;
        Ok(())
    }
}
pub struct Process {
    child: Mutex<Child>,
    grants: UnixDatagram,
    next: AtomicUsize,
    pub(super) deadline: Mutex<Option<Instant>>,
    spool: Option<TempDir>,
}

pub(super) fn launch(role: Role, harness: bool) -> Result<Worker> {
    let spool = (role != Role::Preview)
        .then(|| {
            tempfile::Builder::new()
                .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
                .prefix("openplayer-")
                .tempdir_in("/private/tmp")
        })
        .transpose()?;
    let root = spool
        .as_ref()
        .map_or(Path::new("/var/empty"), TempDir::path);
    let (host, child) = UnixStream::pair()?;
    if role == Role::Playback {
        // macOS defaults to 8 KiB. A single 1080p frame would otherwise need
        // over a thousand wakeups. This tuning is not a policy requirement.
        use nix::sys::socket::{setsockopt, sockopt};
        let _ = setsockopt(&child, sockopt::SndBuf, &(512 * 1024));
        let _ = setsockopt(&host, sockopt::RcvBuf, &(512 * 1024));
    }
    let (grants, receiver) = UnixDatagram::pair()?;
    grants.set_write_timeout(Some(Duration::from_secs(2)))?;
    let mut cmd = Command::new(std::env::current_exe()?);
    cmd.current_dir(root)
        .env_clear()
        .env("OPENPLAYER_WORKSPACE", root)
        .env("HOME", root)
        .env("TMPDIR", root)
        .env(
            "OPENPLAYER_POLICY",
            serde_json::to_string(&(role, access_mode()))?,
        )
        .stdin(Stdio::from(OwnedFd::from(child)))
        .stdout(Stdio::from(OwnedFd::from(receiver)));
    if harness {
        // Surface startup and Seatbelt errors on test runners. Otherwise the
        // broker only sees EOF when the worker exits before its handshake.
        cmd.stderr(Stdio::inherit());
        let entry = if cfg!(test) {
            "macos::tests::worker_entry"
        } else {
            "player::isolation::worker_entry"
        };
        cmd.args(["--exact", entry, "--ignored", "--nocapture"]);
    } else {
        cmd.arg(WORKER_ARG).stderr(Stdio::null());
    }
    let input = File::from(OwnedFd::from(host));
    let output = input.try_clone()?;
    let child = cmd.spawn()?;
    Ok(Worker {
        process: Arc::new(Process {
            child: Mutex::new(child),
            grants,
            next: AtomicUsize::new(1),
            deadline: Mutex::default(),
            spool,
        }),
        pipe: Mutex::new(Pipe { input, output }),
    })
}

impl Pipe {
    pub fn accept() -> Result<(Role, Self)> {
        // Keep stdout out of the grant channel (in particular libtest's final report).
        use std::os::fd::AsFd;
        let grants = std::io::stdout().as_fd().try_clone_to_owned()?;
        ensure!(
            unsafe { libc::dup2(libc::STDERR_FILENO, libc::STDOUT_FILENO) } >= 0,
            "redirect worker output"
        );
        ensure!(GRANTS.set(grants).is_ok(), "worker already started");
        let expected: (Role, AccessMode) =
            serde_json::from_str(&std::env::var("OPENPLAYER_POLICY")?)?;
        if expected.1 == AccessMode::Sandbox {
            // mpv 0.42 can initialize libcurl even for local files. Let the
            // system TLS library load its configuration before Seatbelt,
            // without granting the decoder access to the configuration file.
            #[link(name = "curl")]
            unsafe extern "C" {
                fn curl_global_init(flags: libc::c_long) -> libc::c_int;
            }
            const CURL_GLOBAL_DEFAULT: libc::c_long = 3;
            // SAFETY: One initialization per fresh worker, before libmpv
            // starts its threads or the broker sends any media descriptors.
            ensure!(
                unsafe { curl_global_init(CURL_GLOBAL_DEFAULT) } == 0,
                "could not initialize system libcurl"
            );
            restrict(&std::env::var("OPENPLAYER_WORKSPACE")?, expected.0)?;
        }
        configure_access(expected.1)?;
        let input = File::from(std::io::stdin().as_fd().try_clone_to_owned()?);
        let output = input.try_clone()?;
        let mut io = Self { input, output };
        ensure!(
            io.recv::<(Role, AccessMode)>()? == expected,
            "worker policy mismatch"
        );
        io.send(&expected)?;
        Ok((expected.0, io))
    }
}

impl Process {
    pub fn output_directory(&self) -> Option<&Path> {
        self.spool.as_ref().map(TempDir::path)
    }
    pub fn pcm_path(&self) -> std::path::PathBuf {
        self.spool
            .as_ref()
            .expect("export workspace")
            .path()
            .join("audio.pcm")
    }
    pub fn reserve(&self, path: &Path) -> Result<Output> {
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .context("missing output extension")?;
        Ok(Output(
            tempfile::Builder::new()
                .suffix(&format!(".{ext}"))
                .tempfile_in(self.spool.as_ref().context("no writable workspace")?.path())?,
        ))
    }
    pub fn id(&self) -> u32 {
        self.child.lock().unwrap().id()
    }
    pub fn exit_status(&self, wait: bool) -> std::io::Result<Option<std::process::ExitStatus>> {
        let mut child = self.child.lock().unwrap();
        if wait {
            child.wait().map(Some)
        } else {
            child.try_wait()
        }
    }
    pub fn running(&self) -> bool {
        matches!(self.child.lock().unwrap().try_wait(), Ok(None))
    }
    pub fn terminate(&self) {
        let mut child = self.child.lock().unwrap();
        let _ = child.kill();
        let _ = child.wait();
    }
    pub fn open_input(&self, path: &Path) -> Result<usize> {
        let f = File::options()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path)?;
        ensure!(f.metadata()?.is_file(), "expected a regular media file");
        self.transfer(&f)
    }
    fn transfer(&self, f: &impl AsRawFd) -> Result<usize> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let bytes = id.to_ne_bytes();
        ensure!(
            sendmsg::<()>(
                self.grants.as_raw_fd(),
                &[IoSlice::new(&bytes)],
                &[ControlMessage::ScmRights(&[f.as_raw_fd()])],
                MsgFlags::empty(),
                None
            )? == bytes.len(),
            "short file grant"
        );
        Ok(id)
    }
}
impl Drop for Process {
    fn drop(&mut self) {
        self.terminate()
    }
}

static GRANTS: OnceLock<OwnedFd> = OnceLock::new();
// Grant creation can race across clients before their control transactions
// acquire the shared pipe. Never associate a descriptor by arrival order.
pub fn receive_file(id: usize) -> Result<File> {
    static PENDING: LazyLock<Mutex<HashMap<usize, File>>> = LazyLock::new(Default::default);
    let mut pending = PENDING.lock().unwrap();
    loop {
        if let Some(f) = pending.remove(&id) {
            return Ok(f);
        }
        ensure!(pending.len() < 64, "too many pending grants");
        let mut tag = [0; size_of::<usize>()];
        let mut space = nix::cmsg_space!([i32; 1]);
        let mut data = [IoSliceMut::new(&mut tag)];
        let msg = recvmsg::<()>(
            GRANTS.get().context("missing file channel")?.as_raw_fd(),
            &mut data,
            Some(&mut space),
            MsgFlags::empty(),
        )?;
        let Some(ControlMessageOwned::ScmRights(fds)) = msg.cmsgs()?.next() else {
            anyhow::bail!("missing descriptor")
        };
        // SAFETY: SCM_RIGHTS installs a new descriptor owned by this process.
        let mut files = fds
            .into_iter()
            .map(|fd| unsafe { File::from_raw_fd(fd) })
            .collect::<Vec<_>>();
        ensure!(
            files.len() == 1 && msg.bytes == size_of::<usize>(),
            "invalid descriptor"
        );
        pending.insert(usize::from_ne_bytes(tag), files.remove(0));
    }
}

pub struct Subscription(UnixStream);
impl Subscription {
    pub fn new(process: &Process, wake: impl Fn() + Send + 'static) -> Result<(Self, usize)> {
        let (mut read, write) = UnixStream::pair()?;
        write.set_nonblocking(true)?;
        let handle = process.transfer(&write)?;
        let sub = Self(read.try_clone()?);
        std::thread::Builder::new()
            .name("media-notify".into())
            .spawn(move || {
                while let Ok(1..) = read.read(&mut [0; 256]) {
                    wake()
                }
            })?;
        Ok((sub, handle))
    }
}
impl Drop for Subscription {
    fn drop(&mut self) {
        let _ = self.0.shutdown(std::net::Shutdown::Both);
    }
}
pub struct Signal(UnixStream);
#[cfg(test)]
mod tests;
impl Signal {
    pub fn receive(handle: usize) -> Result<Self> {
        Ok(Self(UnixStream::from(OwnedFd::from(receive_file(handle)?))))
    }
    pub fn wake(&self) {
        let _ = (&self.0).write(&[1]);
    }
}
