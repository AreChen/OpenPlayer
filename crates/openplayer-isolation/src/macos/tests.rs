use super::*;
use std::{
    net::{SocketAddr, TcpListener, TcpStream},
    path::PathBuf,
};

#[test]
#[ignore = "child entry only"]
fn worker_entry() -> Result<()> {
    let (_, mut pipe) = Pipe::accept()?;
    let (id, input, peer, out, addr): (usize, PathBuf, PathBuf, Option<PathBuf>, SocketAddr) =
        pipe.recv()?;
    let mut f = receive_file(id)?;
    let mut data = String::new();
    f.read_to_string(&mut data)?;
    let write_grant = f.write_all(b"X").is_ok();
    let named = File::open(&input).is_ok();
    let adjacent = File::open(&peer).is_ok();
    let write_peer = File::options().write(true).open(&peer).is_ok();
    let create = File::create_new(peer.with_extension("new")).is_ok();
    let network = TcpStream::connect_timeout(&addr, Duration::from_secs(1)).is_ok();
    let output = out.is_some_and(|p| std::fs::write(p, b"out").is_ok());
    pipe.send(&(
        data,
        write_grant,
        named,
        adjacent,
        write_peer,
        create,
        network,
        output,
    ))?;
    std::thread::park();
    Ok(())
}

fn check(full: bool) -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    for role in [Role::Preview, Role::Playback, Role::Export] {
        let dir = tempfile::tempdir()?;
        let input = dir.path().join("input");
        let peer = dir.path().join("peer");
        std::fs::write(&input, b"authorized")?;
        std::fs::write(&peer, b"private")?;
        let w = Worker::start(role, true)?;
        let id = w.process.open_input(&input)?;
        let out = w.process.reserve(Path::new("test.png")).ok();
        let answer: (String, bool, bool, bool, bool, bool, bool, bool) = w.request(&(
            id,
            input,
            peer,
            out.as_ref().map(Output::path),
            listener.local_addr()?,
        ))?;
        eprintln!("{role:?}: {answer:?}");
        assert_eq!(
            answer,
            (
                "authorized".into(),
                false,
                full,
                full,
                full,
                full,
                full,
                role != Role::Preview
            )
        );
    }
    Ok(())
}

#[test]
fn sandbox_workers() -> Result<()> {
    check(false)
}

#[test]
#[ignore = "requires its own process because access is immutable"]
fn full_access_workers() -> Result<()> {
    configure_access(AccessMode::FullAccess)?;
    assert!(configure_access(AccessMode::Sandbox).is_err());
    check(true)
}
