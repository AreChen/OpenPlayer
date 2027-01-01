//! Private media broker. Both access modes use explicit file grants and the
//! same bounded control channel. The platform launcher applies isolation.
#![cfg(any(windows, target_os = "linux", target_os = "macos"))]
#[cfg(target_os = "linux")]
mod bubblewrap;
#[cfg(target_os = "linux")]
mod flatpak;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::{Output, Process, Signal, Subscription, receive_file};
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::{
    Process, Signal, Subscription, output_path, read_surface, receive_fd, receive_file,
    recording_remux,
};
#[cfg(windows)]
mod notice;
#[cfg(windows)]
mod process;
#[cfg(windows)]
mod resident;
#[cfg(windows)]
pub use resident::{ProcessMemory, process_memory};
#[cfg(windows)]
mod security;
#[cfg(windows)]
pub mod thumbnail;
#[cfg(windows)]
pub use notice::{Signal, Subscription};
#[cfg(windows)]
pub use security::{OutputFile, allow_gpu_directory, allow_gpu_image};

#[cfg(not(target_os = "macos"))]
use anyhow::Context;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
#[cfg(windows)]
use std::os::windows::io::{AsHandle, AsRawHandle, BorrowedHandle, FromRawHandle, OwnedHandle};
use std::{
    fs::File,
    io::{Read, Write},
    sync::{Arc, Mutex, OnceLock, Weak},
    time::{Duration, Instant},
};
#[cfg(not(target_os = "macos"))]
use std::{io, path::Path};
#[cfg(windows)]
use windows_sys::Win32::{
    Foundation::*,
    Storage::FileSystem::{FILE_TYPE_DISK, FILE_TYPE_PIPE, GetFileType},
    System::Threading::*,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Role {
    Preview,
    Playback,
    #[cfg(any(windows, target_os = "macos"))]
    Export,
    #[cfg(windows)]
    Effects,
}

/// Fixed by the desktop host before any worker or file grant is prepared.
/// Unconfigured hosts and callers that read the policy early lock in Sandbox.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AccessMode {
    #[default]
    Sandbox,
    FullAccess,
}

static ACCESS: OnceLock<AccessMode> = OnceLock::new();

pub fn access_mode() -> AccessMode {
    *ACCESS.get_or_init(AccessMode::default)
}

/// A change requires a new host. If a standard user worker cannot be prepared,
/// lock in Sandbox rather than letting a worker inherit elevated privileges.
pub fn configure_access(mode: AccessMode) -> Result<()> {
    let active = ACCESS.get_or_init(|| {
        #[cfg(windows)]
        if mode == AccessMode::FullAccess && security::launch_token().is_err() {
            return AccessMode::Sandbox;
        }
        // The store package must not inherit an unrestricted worker setting
        // from a profile imported from a direct installation.
        #[cfg(target_os = "linux")]
        if mode == AccessMode::FullAccess && flatpak::active().unwrap_or(true) {
            return AccessMode::Sandbox;
        }
        mode
    });
    ensure!(*active == mode, "requested media access mode unavailable");
    Ok(())
}

/// Binary buffers are sent separately. The host determines their exact size.
const MAX_CONTROL: usize = 1024 * 1024;
#[cfg(windows)]
const WORKER_ENV: &str = "OPENPLAYER_WORKER_PIPES";
pub const WORKER_ARG: &str = "--openplayer-isolated";

pub struct Pipe {
    pub input: File,
    pub output: File,
}

impl Pipe {
    pub fn send(&mut self, message: &impl Serialize) -> Result<()> {
        let data = serde_json::to_vec(message)?;
        ensure!(data.len() <= MAX_CONTROL, "oversize worker request");
        let mut packet = Vec::with_capacity(4 + data.len());
        packet.extend_from_slice(&(data.len() as u32).to_le_bytes());
        packet.extend_from_slice(&data);
        self.output.write_all(&packet)?;
        Ok(())
    }

    pub fn recv<T: DeserializeOwned>(&mut self) -> Result<T> {
        let mut len = [0; 4];
        self.input.read_exact(&mut len)?;
        let len = u32::from_le_bytes(len) as usize;
        ensure!(
            (1..=MAX_CONTROL).contains(&len),
            "invalid worker reply length"
        );
        let mut data = vec![0; len];
        self.input.read_exact(&mut data)?;
        Ok(serde_json::from_slice(&data)?)
    }

    /// Called only by the child before starting any desktop services.
    #[cfg(windows)]
    pub fn accept() -> Result<(Role, Self)> {
        let descriptor = std::env::var(WORKER_ENV)?;
        let (role, read, write): (Role, usize, usize) = serde_json::from_str(&descriptor)?;
        // The environment describes only the two pipes and the requested role.
        // Determine privileges independently from our own OS token and job.
        let mode = security::worker_mode(unsafe { GetCurrentProcess() }, role)?;
        if mode == AccessMode::FullAccess {
            process::verify_worker_job(role)?;
        }
        configure_access(mode)?;
        ensure!(read != write, "duplicate pipe");
        let pipe = |value: usize| -> Result<File> {
            let raw = value as HANDLE;
            ensure!(
                unsafe { GetFileType(raw) } == FILE_TYPE_PIPE,
                "expected worker pipe"
            );
            // SAFETY: the launcher transfers precisely these two handles when
            // starting a fresh process. They are distinct from the std handles.
            Ok(unsafe { File::from_raw_handle(raw) })
        };
        let mut channel = Self {
            input: pipe(read)?,
            output: pipe(write)?,
        };
        let expected = (role, mode);
        ensure!(
            channel.recv::<(Role, AccessMode)>()? == expected,
            "wrong media broker policy"
        );
        channel.send(&expected)?;
        Ok((role, channel))
    }
}

/// Use the process handle, never a PID, for cancellation and handle transfers.
#[cfg(windows)]
pub struct Process {
    process: OwnedHandle,
    _job: OwnedHandle,
    deadline: Mutex<Option<Instant>>,
}

#[cfg(windows)]
impl Process {
    /// Start the separately installed FFmpeg under the same token and job
    /// restrictions as the in-package encoder, with only three standard handles.
    pub fn filter(cmd: &std::process::Command, flags: u32, streams: [&File; 3]) -> Result<Self> {
        process::filter(cmd, flags, streams)
    }

    pub fn exit_status(&self, wait: bool) -> io::Result<Option<std::process::ExitStatus>> {
        use std::os::windows::process::ExitStatusExt;
        let handle = self.process.as_raw_handle();
        let result = unsafe { WaitForSingleObject(handle, if wait { INFINITE } else { 0 }) };
        if result == WAIT_TIMEOUT {
            return Ok(None);
        }
        let mut exit = 0;
        if result != WAIT_OBJECT_0 || unsafe { GetExitCodeProcess(handle, &mut exit) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Some(std::process::ExitStatus::from_raw(exit)))
    }

    pub fn terminate(&self) {
        unsafe { TerminateProcess(self.process.as_raw_handle(), 125) };
    }

    pub fn running(&self) -> bool {
        unsafe { WaitForSingleObject(self.process.as_raw_handle(), 0) == WAIT_TIMEOUT }
    }

    pub fn id(&self) -> u32 {
        unsafe { GetProcessId(self.process.as_raw_handle()) }
    }

    /// Only grant a handle created for this worker. No access rights are added.
    pub fn duplicate(&self, hand: BorrowedHandle<'_>) -> Result<usize> {
        process::duplicate(hand.as_raw_handle(), self.process.as_raw_handle(), false)
            .map(|h| h as usize)
    }

    pub fn open_input(&self, path: &Path) -> Result<usize> {
        let file = File::open(path).context("cannot open media input")?;
        ensure!(
            unsafe { GetFileType(file.as_raw_handle()) } == FILE_TYPE_DISK
                && file.metadata()?.is_file(),
            "expected a regular media file"
        );
        self.duplicate(file.as_handle())
    }
}

static WATCH: OnceLock<Mutex<Vec<Weak<Process>>>> = OnceLock::new();

impl Process {
    /// Bound idle residency for cached workers. Reserve a worker again by
    /// clearing this deadline before issuing another request.
    pub fn set_idle_deadline(&self, deadline: Option<Instant>) {
        *self.deadline.lock().unwrap() = deadline;
    }

    fn supervise(self: &Arc<Self>) -> Result<()> {
        // One sleeping watchdog for all roles. Termination also releases
        // blocked reads and writes on the control channel.
        let entries = WATCH.get_or_init(Default::default);
        let mut list = entries.lock().unwrap();
        if list.is_empty() {
            std::thread::Builder::new()
                .name("media-watchdog".into())
                .spawn(move || {
                    loop {
                        std::thread::sleep(Duration::from_millis(100));
                        let mut list = entries.lock().unwrap();
                        list.retain(|weak| {
                            let Some(process) = weak.upgrade() else {
                                return false;
                            };
                            // Hold the reservation until termination so an
                            // idle slot cannot be re-leased between these steps.
                            let deadline = process.deadline.lock().unwrap();
                            if deadline.is_some_and(|t| t <= Instant::now()) {
                                process.terminate();
                                #[cfg(any(windows, target_os = "macos"))]
                                return false;
                            }
                            // Cached Unix workers can outlive their child. Reap
                            // it without blocking deadlines for any other role.
                            #[cfg(target_os = "linux")]
                            if process.stopping() {
                                return matches!(process.exit_status(false), Ok(None));
                            }
                            true
                        });
                        if list.is_empty() {
                            break;
                        }
                    }
                })?;
        }
        list.push(Arc::downgrade(self));
        Ok(())
    }
}

pub struct Worker {
    pub process: Arc<Process>,
    pipe: Mutex<Pipe>,
}

impl Worker {
    #[cfg(windows)]
    fn launch(role: Role, harness: bool, shell_root: Option<&Path>) -> Result<Self> {
        let (input, child_out) = io::pipe()?;
        let (child_in, output) = io::pipe()?;
        let process = Arc::new(process::launch(
            role,
            harness,
            shell_root,
            child_in.as_handle(),
            child_out.as_handle(),
        )?);
        drop((child_in, child_out));
        Ok(Self {
            process,
            pipe: Mutex::new(Pipe {
                input: OwnedHandle::from(input).into(),
                output: OwnedHandle::from(output).into(),
            }),
        })
    }

    /// The unit-test harness uses the same IPC implementation as the
    /// product, with an exact libtest entry point in place of main().
    pub fn start(role: Role, harness: bool) -> Result<Self> {
        #[cfg(target_os = "macos")]
        let worker = macos::launch(role, harness)?;
        #[cfg(target_os = "linux")]
        let worker = Self::launch(role, harness)?;
        #[cfg(windows)]
        let worker = Self::launch(role, harness, None)?;
        worker.process.supervise()?;
        let hello = worker.handshake(role);
        #[cfg(target_os = "linux")]
        let hello = hello.map_err(|error| {
            if flatpak::active().unwrap_or(false) {
                error.context(format!(
                    "Flatpak {role:?} isolation failed (requires the Spawn portal and Landlock ABI 3)"
                ))
            } else {
                error
            }
        });
        hello?;
        Ok(worker)
    }

    fn handshake(&self, role: Role) -> Result<()> {
        let expected = (role, access_mode());
        self.with_pipe(Duration::from_secs(10), |io| {
            io.send(&expected)?;
            ensure!(
                io.recv::<(Role, AccessMode)>()? == expected,
                "wrong media worker policy"
            );
            Ok(())
        })
    }

    /// Serialize whole transactions. A framing error invalidates the connection.
    pub fn with_pipe<T>(
        &self,
        timeout: Duration,
        f: impl FnOnce(&mut Pipe) -> Result<T>,
    ) -> Result<T> {
        let mut pipe = self
            .pipe
            .lock()
            .map_err(|_| anyhow::anyhow!("media worker unavailable"))?;
        let mut deadline = self.process.deadline.lock().unwrap();
        *deadline = Some(Instant::now() + timeout);
        drop(deadline);
        let result = f(&mut pipe);
        *self.process.deadline.lock().unwrap() = None;
        if result.is_err() {
            self.process.terminate();
        }
        result
    }

    pub fn request<T: DeserializeOwned>(&self, request: &impl Serialize) -> Result<T> {
        self.with_pipe(Duration::from_secs(5), |channel| {
            channel.send(request)?;
            channel.recv()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    mod permissions;

    #[test]
    fn default_read_locks_sandbox() -> Result<()> {
        assert_eq!(access_mode(), AccessMode::Sandbox);
        configure_access(AccessMode::Sandbox)?;
        assert!(configure_access(AccessMode::FullAccess).is_err());
        assert_eq!(access_mode(), AccessMode::Sandbox);
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "private test worker, launched by the broker only"]
    fn worker_entry() -> Result<()> {
        let (role, mut io) = Pipe::accept()?;
        permissions::serve(role, &mut io)
    }

    // Run this test alone in a desktop process. Tests must not share the
    // one-time policy setting across access modes.
    #[cfg(windows)]
    #[test]
    #[ignore = "requires a fresh interactive desktop process"]
    fn full_access_workers() -> Result<()> {
        configure_access(AccessMode::FullAccess)?;
        if security::launch_token()?.is_some() {
            assert!(security::worker_mode(unsafe { GetCurrentProcess() }, Role::Playback).is_err());
        }
        assert!(configure_access(AccessMode::Sandbox).is_err());
        permissions::check(AccessMode::FullAccess)
    }
}
