//! Exercise OS-enforced access with harmless temporary files. This protocol
//! exists only in the Rust test harness, never in a shipped worker.
use super::*;
use std::fs::OpenOptions;
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;

#[derive(Serialize, Deserialize)]
enum Check {
    Input {
        handle: usize,
        directory: PathBuf,
        listener: SocketAddr,
    },
    Output(PathBuf),
    Finish,
}

#[derive(Debug, Serialize, Deserialize)]
struct Observed {
    mode: AccessMode,
    role: Role,
    input_write: Option<i32>,
    reopen_input: Option<i32>,
    neighbor_read: Option<i32>,
    neighbor_write: Option<i32>,
    create: Option<i32>,
    loopback: Option<String>,
}

fn status<T>(result: io::Result<T>) -> Option<i32> {
    result.err().map(|e| e.raw_os_error().unwrap_or(-1))
}

pub(super) fn serve(role: Role, pipe: &mut Pipe) -> Result<()> {
    process::verify_worker_job(role)?;
    loop {
        match pipe.recv()? {
            Check::Input {
                handle,
                directory,
                listener,
            } => {
                // SAFETY: open_input duplicates this read-only handle once for this worker.
                let mut file = unsafe { File::from_raw_handle(handle as HANDLE) };
                let mut bytes = [0; 5];
                file.read_exact(&mut bytes)?;
                ensure!(bytes == *b"media");
                let neighbor = directory.join("neighbor");
                let result = Observed {
                    mode: access_mode(),
                    role,
                    input_write: status(file.write_all(b"!")),
                    reopen_input: status(File::open(directory.join("source"))),
                    neighbor_read: status(File::open(&neighbor)),
                    neighbor_write: status(OpenOptions::new().write(true).open(&neighbor)),
                    create: status(File::create_new(directory.join("new-file"))),
                    loopback: TcpStream::connect_timeout(&listener, Duration::from_millis(450))
                        .err()
                        .map(|error| format!("{:?}", error.kind())),
                };
                pipe.send(&result)?;
            }
            Check::Output(path) => {
                let written = OpenOptions::new()
                    .write(true)
                    .open(path)
                    .and_then(|mut file| file.write_all(b"output"));
                pipe.send(&status(written))?;
            }
            Check::Finish => return pipe.send(&()),
        }
    }
}

pub(super) fn check(mode: AccessMode) -> Result<()> {
    let denied = Some(ERROR_ACCESS_DENIED as i32);
    let expected = (mode == AccessMode::Sandbox).then_some(ERROR_ACCESS_DENIED as i32);
    for role in [Role::Playback, Role::Preview, Role::Export, Role::Effects] {
        let dir = tempfile::tempdir()?;
        let source = dir.path().join("source");
        std::fs::write(&source, b"media")?;
        std::fs::write(dir.path().join("neighbor"), b"private")?;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let address = listener.local_addr()?;
        drop(TcpStream::connect_timeout(
            &address,
            Duration::from_secs(1),
        )?);
        drop(listener.accept()?);
        let worker = Worker::start(role, true)?;
        let observed: Observed = worker.request(&Check::Input {
            handle: worker.process.open_input(&source)?,
            directory: dir.path().to_owned(),
            listener: address,
        })?;
        // Loopback exceptions are machine policy. Record actual behavior without
        // equating a timeout (or a developer exemption) with an access check.
        eprintln!("{observed:?}");
        assert_eq!((observed.role, observed.mode), (role, mode));
        assert_eq!(observed.input_write, denied);
        assert_eq!(std::fs::read(&source)?, b"media");
        assert_eq!(observed.reopen_input, expected);
        assert_eq!(observed.neighbor_read, expected);
        assert_eq!(observed.neighbor_write, expected);
        assert_eq!(observed.create, expected);
        if mode == AccessMode::Sandbox && matches!(role, Role::Playback | Role::Export) {
            let path = dir.path().join("output");
            let grant = OutputFile::reserve(&path)?;
            let attempt = || worker.request::<Option<i32>>(&Check::Output(path.clone()));
            assert_eq!(attempt()?, denied);
            grant.allow(role)?;
            assert_eq!(attempt()?, None);
            grant.revoke()?;
            assert_eq!(attempt()?, denied);
            assert_eq!(std::fs::read(&path)?, b"output");
            eprintln!("{role:?}: output denied, allowed, denied after revoke");
        }
        worker.request::<()>(&Check::Finish)?;
    }
    Ok(())
}

#[test]
#[ignore = "requires Windows AppContainer and a private user temp directory"]
fn sandbox_workers() -> Result<()> {
    configure_access(AccessMode::Sandbox)?;
    check(AccessMode::Sandbox)
}
