//! Local FFmpeg receives a regular, seekable, read-only file descriptor.
//! Do not copy the movie or grant a directory to make seeking work. The
//! separate authenticated loopback transport retains its existing policy.
use anyhow::{Context, Result, ensure};
use openplayer_isolation::Process;
use std::{
    ffi::OsStr,
    fs::File,
    io,
    os::windows::io::OwnedHandle,
    path::Path,
    process::{Command, ExitStatus},
};

enum Owner {
    Isolated(Process),
    Relay(std::process::Child),
}

pub(super) struct Child {
    owner: Owner,
    pub stdin: Option<File>,
    pub stdout: Option<File>,
    pub stderr: Option<File>,
}

impl Child {
    pub fn id(&self) -> u32 {
        match &self.owner {
            Owner::Isolated(p) => p.id(),
            Owner::Relay(c) => c.id(),
        }
    }
    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        match &mut self.owner {
            Owner::Isolated(p) => p.exit_status(false),
            Owner::Relay(c) => c.try_wait(),
        }
    }
    pub fn wait(&mut self) -> io::Result<ExitStatus> {
        self.stdin = None;
        match &mut self.owner {
            Owner::Isolated(p) => p
                .exit_status(true)?
                .ok_or_else(|| io::Error::other("encoder did not exit")),
            Owner::Relay(c) => c.wait(),
        }
    }
    pub fn kill(&mut self) -> io::Result<()> {
        match &mut self.owner {
            Owner::Isolated(p) => {
                p.terminate();
                Ok(())
            }
            Owner::Relay(c) => c.kill(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Encode,
    Decode,
    Realtime,
    Probe,
    Mux,
}

impl Drop for Child {
    fn drop(&mut self) {
        if matches!(self.owner, Owner::Relay(_)) {
            let _ = self.kill();
            let _ = self.wait();
        }
    }
}

fn pipe() -> io::Result<(File, File)> {
    let (r, w) = io::pipe()?;
    Ok((OwnedHandle::from(r).into(), OwnedHandle::from(w).into()))
}

pub(super) fn spawn(
    command: &mut Command,
    mode: Mode,
    raw: Option<File>,
    flags: u32,
) -> Result<Child> {
    let args: Vec<_> = command.get_args().collect();
    let inputs: Vec<_> = args
        .windows(2)
        .enumerate()
        .filter(|(_, pair)| pair[0] == "-i")
        .map(|(index, pair)| (index + 1, pair[1]))
        .collect();
    if inputs.iter().any(|(_, s)| {
        s.to_str()
            .is_some_and(|u| u.starts_with("http://127.0.0.1:"))
    }) {
        if let Some(pipe) = raw {
            command.stdin(pipe);
        }
        let mut child = command.spawn()?;
        return Ok(Child {
            stdin: child.stdin.take().map(|v| OwnedHandle::from(v).into()),
            stdout: child.stdout.take().map(|v| OwnedHandle::from(v).into()),
            stderr: child.stderr.take().map(|v| OwnedHandle::from(v).into()),
            owner: Owner::Relay(child),
        });
    }
    let mut filter = Command::new(command.get_program());
    if let Some(directory) = command.get_current_dir() {
        filter.current_dir(directory);
    }
    let mut stdin = None;
    let mut stdout = None;
    let mut stderr = None;
    let mut input = raw;
    let mut err = None;
    let source = inputs
        .iter()
        .rev()
        .find(|(_, arg)| Path::new(arg).is_absolute())
        .copied();
    if matches!(mode, Mode::Decode | Mode::Encode) {
        ensure!(source.is_some(), "missing local media input");
    }
    if let Some((index, source)) = source {
        let file = File::open(source).context("open local encoding input")?;
        ensure!(file.metadata()?.is_file(), "regular file required");
        let alternate = input.is_some();
        if alternate {
            // The offline GPU pipeline owns stdin. fd 2 is read-only in this
            // case and receives the original audio/track source. No log sink
            // can write to this descriptor.
            ensure!(mode == Mode::Encode, "unexpected second encoder input");
            err = Some(file);
        } else {
            input = Some(file);
        }
        let start = inputs
            .iter()
            .rev()
            .find(|(i, _)| *i < index)
            .map_or(0, |(i, _)| i + 1);
        let whitelist = (start..index)
            .find(|&i| args[i] == "-protocol_whitelist")
            .context("missing input protocol restriction")?
            + 1;
        ensure!(args[whitelist] == "file", "unexpected local protocol");
        for (i, &arg) in args.iter().enumerate() {
            if i == index - 1 && alternate {
                filter.args(["-fd", "2"]);
            }
            let arg = if i == index {
                OsStr::new("fd:")
            } else if i == whitelist {
                OsStr::new("fd")
            } else {
                arg
            };
            filter.arg(arg);
        }
    } else {
        filter.args(args);
    }
    if mode == Mode::Realtime {
        let (read, write) = pipe()?;
        input = Some(read);
        stdin = Some(write);
    }
    let child_out = if matches!(mode, Mode::Encode | Mode::Decode) {
        let (read, write) = pipe()?;
        stdout = Some(read);
        write
    } else {
        File::create("NUL")?
    };
    let child_err = if mode == Mode::Decode {
        let (read, write) = pipe()?;
        stderr = Some(read);
        write
    } else if let Some(file) = err {
        file
    } else {
        File::create("NUL")?
    };
    let child_in = if let Some(file) = input {
        file
    } else {
        File::open("NUL")?
    };
    let process = Process::filter(&filter, flags, [&child_in, &child_out, &child_err])?;
    Ok(Child {
        owner: Owner::Isolated(process),
        stdin,
        stdout,
        stderr,
    })
}
