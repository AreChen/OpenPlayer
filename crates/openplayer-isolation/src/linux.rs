//! FD 0 carries the regular, duplex control protocol. FD 1 is a separate
//! datagram socket for grants, so libtest output cannot corrupt a reply.
use super::*;
use rustix::{
    fs::{OFlags, fcntl_getfl},
    io::retry_on_intr,
    net::{
        AddressFamily, RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, ReturnFlags,
        SendAncillaryBuffer, SendAncillaryMessage, SendFlags, SocketType, recvmsg, send, sendmsg,
        sockopt::{socket_domain, socket_type},
    },
    stdio,
};
use std::{
    collections::HashMap,
    io::{IoSlice, IoSliceMut},
    mem::MaybeUninit,
    net::Shutdown,
    os::{
        fd::{AsFd, BorrowedFd, OwnedFd},
        unix::net::{UnixDatagram, UnixStream},
    },
    process::{Child, Command, ExitStatus},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
};

/// Copy only the host-requested frame prefix. A worker can still change the
/// shared file, so never present mapped bytes to the UI as an immutable slice.
/// pread initializes the vector directly, without clearing an entire frame first.
pub fn read_surface(file: &File, bytes: usize) -> io::Result<Vec<u8>> {
    let mut pixels = Vec::with_capacity(bytes);
    while pixels.len() < bytes {
        let offset = pixels.len() as u64;
        let n = retry_on_intr(|| {
            rustix::io::pread(file, rustix::buffer::spare_capacity(&mut pixels), offset)
        })?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
    }
    pixels.truncate(bytes);
    Ok(pixels)
}

#[test]
fn surface_reads_are_bounded_and_reject_truncation() -> io::Result<()> {
    let mut file = tempfile::tempfile()?;
    file.write_all(&[9, 8, 7, 6])?;
    assert!(read_surface(&file, 0)?.is_empty());
    assert_eq!(read_surface(&file, 2)?, [9, 8]);
    assert_eq!(read_surface(&file, 4)?, [9, 8, 7, 6]);
    assert_eq!(
        read_surface(&file, 5).unwrap_err().kind(),
        io::ErrorKind::UnexpectedEof
    );
    Ok(())
}

struct Launch {
    command: Command,
    reply: mpsc::SyncSender<io::Result<Child>>,
}

// Bubblewrap's --die-with-parent follows the Linux thread that created the
// process. Keep that thread alive even when a short-lived preloader exits.
// Only spawn is serialized; handshakes and all later IPC stay on the caller.
fn spawn_worker(command: Command) -> Result<Child> {
    static LAUNCHER: Mutex<Option<mpsc::Sender<Launch>>> = Mutex::new(None);
    let (reply, result) = mpsc::sync_channel(1);
    let mut launcher = LAUNCHER.lock().unwrap();
    if launcher.is_none() {
        let (tx, queue) = mpsc::channel::<Launch>();
        std::thread::Builder::new()
            .name("media-launcher".into())
            .spawn(move || {
                for Launch { mut command, reply } in queue {
                    let child = command.spawn();
                    drop(command); // Release the launcher's copies of the peer sockets.
                    if let Err(mpsc::SendError(Ok(mut orphan))) = reply.send(child) {
                        let _ = orphan.kill();
                        let _ = orphan.wait();
                    }
                }
            })?;
        *launcher = Some(tx);
    }
    launcher
        .as_ref()
        .unwrap()
        .send(Launch { command, reply })
        .map_err(|_| anyhow::anyhow!("media launcher stopped"))?;
    drop(launcher);
    Ok(result.recv().context("media launcher stopped")??)
}

pub struct Process {
    child: Mutex<Child>,
    output: Option<tempfile::TempDir>,
    control: UnixStream,
    grants: UnixDatagram,
    next: AtomicUsize,
    stopping: AtomicBool,
    pub(super) deadline: Mutex<Option<Instant>>,
}

impl Worker {
    pub(super) fn launch(role: Role, harness: bool) -> Result<Self> {
        let (control, peer) = UnixStream::pair()?;
        let (grants, inbox) = UnixDatagram::pair()?;
        let input = File::from(control.as_fd().try_clone_to_owned()?);
        let output = input.try_clone()?;
        let (mut command, scratch) = if flatpak::active()? {
            flatpak::command(role)?
        } else {
            bubblewrap::command(role, access_mode(), harness)?
        };
        if harness {
            let entry = if cfg!(test) {
                "linux::tests::worker_entry"
            } else {
                "player::isolation::worker_entry"
            };
            command.args([
                "--exact",
                entry,
                "--ignored",
                "--nocapture",
                "--test-threads=1",
            ]);
        } else {
            command.arg(WORKER_ARG);
        }
        command
            .stdin(OwnedFd::from(peer))
            .stdout(OwnedFd::from(inbox));
        let child = spawn_worker(command).with_context(|| format!("launch {role:?} worker"))?;
        Ok(Self {
            process: Arc::new(Process {
                child: Mutex::new(child),
                output: scratch,
                control,
                grants,
                next: AtomicUsize::new(1),
                stopping: AtomicBool::new(false),
                deadline: Mutex::new(None),
            }),
            pipe: Mutex::new(Pipe { input, output }),
        })
    }
}

fn check_socket(fd: BorrowedFd<'_>, kind: SocketType) -> Result<()> {
    ensure!(
        socket_domain(fd)? == AddressFamily::UNIX && socket_type(fd)? == kind,
        "invalid broker socket"
    );
    Ok(())
}

impl Pipe {
    /// Take private copies before starting any libraries that might touch stdio.
    pub fn accept() -> Result<(Role, Self)> {
        check_socket(stdio::stdin(), SocketType::STREAM)?;
        check_socket(stdio::stdout(), SocketType::DGRAM)?;
        let input = File::from(stdio::stdin().try_clone_to_owned()?);
        let socket = UnixDatagram::from(stdio::stdout().try_clone_to_owned()?);
        let null = File::options().read(true).write(true).open("/dev/null")?;
        stdio::dup2_stdin(&null)?;
        stdio::dup2_stdout(&null)?;
        let mut io = Self {
            output: input.try_clone()?,
            input,
        };
        let (role, mode) = io.recv::<(Role, AccessMode)>()?;
        configure_access(mode)?;
        if flatpak::active()? {
            flatpak::restrict(role).inspect_err(|e| eprintln!("Flatpak media worker: {e:#}"))?;
        }
        let inbox = Inbox {
            socket,
            pending: HashMap::new(),
        };
        ensure!(
            INBOX.set(Mutex::new(inbox)).is_ok(),
            "duplicate media broker"
        );
        io.send(&(role, mode))?;
        Ok((role, io))
    }
}

/// Only broker-created staging files may be referenced by the playback worker.
/// Flatpak exposes that private directory at its original path.
pub fn output_path(source: &Path) -> Result<String> {
    let name = source
        .file_name()
        .and_then(|n| n.to_str())
        .context("Invalid staging name")?;
    if flatpak::active()? {
        flatpak::check_output(source.parent().context("Invalid staging path")?)?;
        Ok(source.to_str().context("Invalid staging path")?.to_owned())
    } else {
        Ok(format!("/run/openplayer-output/{name}"))
    }
}

/// Remuxing is optional. Never try to run an unconfined ffmpeg on the host.
pub fn recording_remux() -> Result<Command> {
    ensure!(
        !flatpak::active()?,
        "Flatpak recording recovery is unavailable"
    );
    bubblewrap::recording_remux()
}

impl Process {
    /// Only sandboxed playback has a writable staging area. These names
    /// must never be used to reopen worker-controlled files on the host.
    pub fn output_directory(&self) -> Option<&Path> {
        self.output.as_ref().map(tempfile::TempDir::path)
    }

    pub(super) fn stopping(&self) -> bool {
        self.stopping.load(Ordering::Acquire)
    }

    pub fn terminate(&self) {
        if self.stopping.swap(true, Ordering::AcqRel) {
            return;
        }
        // A launcher may still own the peer endpoint. Release both directions
        // immediately, including any other thread waiting for a frame.
        let _ = self.control.shutdown(Shutdown::Both);
        let _ = self.child.lock().unwrap().kill();
    }

    pub fn exit_status(&self, wait: bool) -> io::Result<Option<ExitStatus>> {
        loop {
            // Never block the watchdog behind a thread waiting on this child.
            let status = self.child.lock().unwrap().try_wait()?;
            if !wait || status.is_some() {
                return Ok(status);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    pub fn running(&self) -> bool {
        !self.stopping() && matches!(self.exit_status(false), Ok(None))
    }

    pub fn id(&self) -> u32 {
        self.child.lock().unwrap().id()
    }

    pub fn open_input(&self, path: &Path) -> Result<usize> {
        self.grant_input(path).map(|(ticket, _)| ticket)
    }

    /// Let the broker retain the same inode for a later, user-requested clip.
    /// Never resolve a path reported by a media worker a second time.
    pub fn grant_input(&self, path: &Path) -> Result<(usize, File)> {
        // Opening a FIFO must not hang the host before the regular-file check.
        let file = File::from(
            rustix::fs::open(
                path,
                OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK | OFlags::NOCTTY,
                rustix::fs::Mode::empty(),
            )
            .context("cannot open media input")?,
        );
        ensure!(file.metadata()?.is_file(), "expected a regular media file");
        Ok((self.duplicate_fd(file.as_fd())?, file))
    }

    /// Send the descriptor before publishing its ticket on the control pipe.
    /// The nonblocking datagram is atomic, even for concurrent host threads.
    pub fn duplicate_fd(&self, fd: BorrowedFd<'_>) -> Result<usize> {
        let ticket = self
            .next
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .map_err(|_| anyhow::anyhow!("exhausted file grants"))?;
        let bytes = ticket.to_le_bytes();
        let fds = [fd];
        let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
        let mut control = SendAncillaryBuffer::new(&mut space);
        ensure!(
            control.push(SendAncillaryMessage::ScmRights(&fds)),
            "invalid grant buffer"
        );
        let n = retry_on_intr(|| {
            sendmsg(
                &self.grants,
                &[IoSlice::new(&bytes)],
                &mut control,
                SendFlags::NOSIGNAL | SendFlags::DONTWAIT,
            )
        })?;
        ensure!(n == bytes.len(), "incomplete file grant");
        Ok(ticket)
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let child = self.child.get_mut().unwrap();
        let _ = child.kill();
        let _ = child.wait();
    }
}

struct Inbox {
    socket: UnixDatagram,
    pending: HashMap<usize, OwnedFd>,
}

static INBOX: OnceLock<Mutex<Inbox>> = OnceLock::new();

impl Inbox {
    fn next(&self) -> Result<(usize, OwnedFd)> {
        let mut bytes = [0; size_of::<usize>()];
        let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
        let mut control = RecvAncillaryBuffer::new(&mut space);
        // The matching datagram was enqueued before the request could be sent.
        // A missing or replayed ticket must fail immediately, never stall mpv.
        let msg = retry_on_intr(|| {
            recvmsg(
                &self.socket,
                &mut [IoSliceMut::new(&mut bytes)],
                &mut control,
                RecvFlags::CMSG_CLOEXEC | RecvFlags::DONTWAIT,
            )
        })?;
        ensure!(
            msg.bytes == bytes.len()
                && !msg
                    .flags
                    .intersects(ReturnFlags::CTRUNC | ReturnFlags::TRUNC),
            "truncated file grant"
        );
        let mut messages = control.drain();
        let Some(RecvAncillaryMessage::ScmRights(mut fds)) = messages.next() else {
            anyhow::bail!("missing file grant")
        };
        let fd = fds.next().context("empty file grant")?;
        ensure!(
            fds.next().is_none() && messages.next().is_none(),
            "unexpected file grants"
        );
        Ok((usize::from_le_bytes(bytes), fd))
    }

    fn take(&mut self, ticket: usize) -> Result<OwnedFd> {
        ensure!(ticket != 0, "invalid file ticket");
        if let Some(fd) = self.pending.remove(&ticket) {
            return Ok(fd);
        }
        loop {
            let (id, fd) = self.next()?;
            if id == ticket {
                return Ok(fd);
            }
            // Concurrent callers may acquire the request lock in a different
            // order. Bound the number of grants retained for later requests.
            ensure!(
                self.pending.len() < 64 && !self.pending.contains_key(&id),
                "unexpected file ticket"
            );
            self.pending.insert(id, fd);
        }
    }
}

/// Consume a single host-granted descriptor in the worker.
pub fn receive_fd(ticket: usize) -> Result<OwnedFd> {
    INBOX
        .get()
        .context("missing media broker")?
        .lock()
        .unwrap()
        .take(ticket)
}

pub fn receive_file(ticket: usize) -> Result<File> {
    let file = File::from(receive_fd(ticket)?);
    let flags = fcntl_getfl(&file)?;
    ensure!(
        flags & (OFlags::ACCMODE | OFlags::PATH) == OFlags::RDONLY && file.metadata()?.is_file(),
        "expected a read-only media file"
    );
    Ok(file)
}

pub struct Signal(UnixStream);

impl Signal {
    pub fn receive(ticket: usize) -> Result<Self> {
        let fd = receive_fd(ticket)?;
        check_socket(fd.as_fd(), SocketType::STREAM)?;
        Ok(Self(fd.into()))
    }

    /// A full buffer already contains a wakeup. Never block a libmpv callback.
    pub fn wake(&self) {
        let _ = retry_on_intr(|| send(&self.0, &[1], SendFlags::DONTWAIT | SendFlags::NOSIGNAL));
    }
}

pub struct Subscription {
    socket: UnixStream,
    closed: Arc<AtomicBool>,
}

impl Subscription {
    pub fn new(process: &Process, wake: impl Fn() + Send + 'static) -> Result<(Self, usize)> {
        let (socket, peer) = UnixStream::pair()?;
        let mut reader = socket.try_clone()?;
        let ticket = process.duplicate_fd(peer.as_fd())?;
        let closed = Arc::new(AtomicBool::new(false));
        let stopped = closed.clone();
        std::thread::Builder::new()
            .name("media-notify".into())
            .spawn(move || {
                let mut events = [0; 4096];
                loop {
                    let result = reader.read(&mut events);
                    if stopped.load(Ordering::Acquire) {
                        break;
                    }
                    match result {
                        Ok(0) => break,
                        Ok(_) => wake(),
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    }
                }
                if !stopped.load(Ordering::Acquire) {
                    wake();
                }
            })?;
        Ok((Self { socket, closed }, ticket))
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Release);
        let _ = self.socket.shutdown(Shutdown::Both);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Serialize, Deserialize)]
    enum Request {
        Ping(u32),
        Stall,
        Grants(usize, usize, usize, usize),
        Policy(flatpak::tests::Probe),
    }

    #[test]
    #[ignore = "private worker, launched by the broker only"]
    fn worker_entry() -> Result<()> {
        let (role, mut io) = Pipe::accept()?;
        match (role, io.recv::<Request>()?) {
            (Role::Preview, Request::Grants(first, second, writable, notify)) => {
                let signal = Signal::receive(notify)?;
                ensure!(receive_file(writable).is_err(), "accepted a writable file");
                let b = io::read_to_string(receive_file(second)?)?;
                let a = io::read_to_string(receive_file(first)?)?;
                ensure!(receive_file(first).is_err(), "replayed a file ticket");
                signal.wake();
                io.send(&(a, b))?;
                // Keep the peer open until the host sees a real wakeup, not EOF.
                io.recv::<()>()?;
            }
            (Role::Playback, Request::Ping(value)) => io.send(&value)?,
            (Role::Playback, Request::Stall) => loop {
                std::thread::park();
            },
            (_, Request::Policy(probe)) => io.send(&probe.check(role)?)?,
            _ => anyhow::bail!("unexpected request for {role:?}"),
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires an installed Flatpak with its Spawn portal"]
    fn flatpak_sandbox_workers() -> Result<()> {
        flatpak::tests::check(Request::Policy)
    }

    #[test]
    fn grants_are_one_shot_and_may_be_received_out_of_order() -> Result<()> {
        let worker = Worker::start(Role::Preview, true)?;
        let dir = tempfile::tempdir()?;
        let open = |name: &str| -> Result<usize> {
            let path = dir.path().join(name);
            std::fs::write(&path, name)?;
            let ticket = worker.process.open_input(&path)?;
            std::fs::remove_file(path)?;
            Ok(ticket)
        };
        ensure!(
            worker.process.open_input(dir.path()).is_err(),
            "accepted a directory"
        );
        let first = open("first")?;
        let second = open("second")?;
        let writable = worker.process.duplicate_fd(tempfile::tempfile()?.as_fd())?;
        let (tx, rx) = std::sync::mpsc::channel();
        let (listener, notify) = Subscription::new(&worker.process, move || {
            let _ = tx.send(());
        })?;
        let reply: (String, String) =
            worker.request(&Request::Grants(first, second, writable, notify))?;
        assert_eq!(reply, ("first".into(), "second".into()));
        rx.recv_timeout(Duration::from_secs(2))?;
        drop(listener);
        worker.with_pipe(Duration::from_secs(2), |io| io.send(&()))?;
        assert!(worker.process.exit_status(true)?.unwrap().success());
        Ok(())
    }

    #[test]
    fn worker_survives_the_thread_that_requested_it() -> Result<()> {
        let worker = std::thread::spawn(|| Worker::start(Role::Playback, true))
            .join()
            .expect("preloader panicked")?;
        let reply: u32 = worker.request(&Request::Ping(42))?;
        assert_eq!(reply, 42);
        assert!(worker.process.exit_status(true)?.unwrap().success());
        Ok(())
    }

    #[test]
    fn deadline_terminates_a_blocked_worker() -> Result<()> {
        let worker = Worker::start(Role::Playback, true)?;
        let stalled: Result<()> = worker.with_pipe(Duration::from_millis(150), |io| {
            io.send(&Request::Stall)?;
            io.recv()
        });
        assert!(stalled.is_err());
        assert!(!worker.process.exit_status(true)?.unwrap().success());
        assert!(!worker.process.running());
        Ok(())
    }

    #[test]
    fn expired_idle_worker_cannot_be_reserved_again() -> Result<()> {
        let worker = Worker::start(Role::Playback, true)?;
        worker.with_pipe(Duration::from_secs(2), |io| io.send(&Request::Stall))?;
        worker.process.set_idle_deadline(Some(Instant::now()));
        let limit = Instant::now() + Duration::from_secs(3);
        while !worker.process.stopping() {
            ensure!(Instant::now() < limit, "idle timeout did not fire");
            std::thread::sleep(Duration::from_millis(10));
        }
        worker.process.set_idle_deadline(None);
        assert!(!worker.process.running());
        assert!(!worker.process.exit_status(true)?.unwrap().success());
        Ok(())
    }
}
