use super::*;
use crate::{Worker, configure_access, output_path, receive_file, recording_remux};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    os::fd::AsRawFd,
    time::Duration,
};

#[derive(Serialize, Deserialize)]
pub(crate) struct Probe {
    ticket: usize,
    input: PathBuf,
    neighbor: PathBuf,
    config: PathBuf,
    output: String,
    listener: SocketAddr,
}

impl Probe {
    pub(crate) fn check(self, role: Role) -> Result<String> {
        let mut grant = receive_file(self.ticket)?;
        let mut text = String::new();
        grant.read_to_string(&mut text)?;
        ensure!(grant.write_all(b"X").is_err());
        // The original fd and the procfs view must both remain read-only.
        let alias = format!("/proc/self/fd/{}", grant.as_raw_fd());
        for path in [&self.input, &self.neighbor, &self.config, Path::new(&alias)] {
            ensure!(
                File::open(path).is_err(),
                "unexpected read access: {path:?}"
            );
            ensure!(
                File::options().write(true).open(path).is_err(),
                "unexpected write access: {path:?}"
            );
        }
        ensure!(File::create_new(self.neighbor.with_extension("new")).is_err());
        ensure!(TcpStream::connect_timeout(&self.listener, Duration::from_secs(1)).is_err());
        ensure!(env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none());
        ensure!(env::var_os("DISPLAY").is_none() && env::var_os("WAYLAND_DISPLAY").is_none());
        if role == Role::Preview {
            ensure!(env::var_os("PULSE_SERVER").is_none());
            ensure!(!Path::new("/run/flatpak/pulse/native").exists());
            ensure!(
                !crate::bubblewrap::render_nodes()
                    .iter()
                    .any(|path| path.exists())
            );
            ensure!(fs::write(self.output, b"unauthorized").is_err());
        } else {
            fs::write(self.output, b"capture")?;
        }
        Ok(text)
    }
}

pub(crate) fn check<Q: Serialize>(request: fn(Probe) -> Q) -> Result<()> {
    ensure!(active()?, "This test requires an installed Flatpak");
    ensure!(configure_access(AccessMode::FullAccess).is_err());
    ensure!(recording_remux().is_err());
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let media = tempfile::tempdir()?;
    let profile = tempfile::tempdir_in(instance_sandbox()?.parent().unwrap())?;
    let input = media.path().join("source");
    let neighbor = media.path().join("neighbor");
    let config = profile.path().join("config");
    fs::write(&input, b"authorized")?;
    fs::write(&neighbor, b"private")?;
    fs::write(&config, b"private")?;
    let playback = Worker::start(Role::Playback, true)?;
    let staging = playback.process.output_directory().unwrap().to_owned();
    let destination = tempfile::NamedTempFile::new_in(&staging)?;
    let preview = Worker::start(Role::Preview, true)?;
    ensure!(preview.process.output_directory().is_none());
    for worker in [&preview, &playback] {
        let text: String = worker.request(&request(Probe {
            ticket: worker.process.open_input(&input)?,
            input: input.clone(),
            neighbor: neighbor.clone(),
            config: config.clone(),
            output: output_path(destination.path())?,
            listener: listener.local_addr()?,
        }))?;
        ensure!(text == "authorized");
        ensure!(worker.process.exit_status(true)?.unwrap().success());
    }
    ensure!(fs::read(destination.path())? == b"capture");
    drop((destination, preview, playback));
    ensure!(!staging.exists());
    Ok(())
}
