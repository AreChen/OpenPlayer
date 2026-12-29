//! Each PCM session and each encoder attempt owns its own process. A seek,
//! cancellation or failed decoder drops the job, including blocked writers.
use super::input::Input;
use crate::player::{
    capture::{self, Excerpt},
    player_view::plugins::speech,
};
use anyhow::{Result, ensure};
use openplayer_isolation::{Pipe, Role, Worker};
use serde::{Deserialize, Serialize};
use std::{
    io::Read,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

#[derive(Serialize, Deserialize)]
pub(in crate::player) struct Encode {
    pub output: String,
    pub encoder: String,
    pub quality: String,
    pub range: Option<(u64, u64)>,
}
#[derive(Serialize, Deserialize)]
enum Job {
    Audio(Input, u64, i64),
    Convert(Input, Encode),
    #[cfg(test)]
    Check,
}

pub(super) fn serve(io: &mut Pipe) -> Result<()> {
    match io.recv()? {
        #[cfg(test)]
        Job::Check => {
            io.send(&())?;
            while let Ok(path) = io.recv::<std::path::PathBuf>() {
                let writable = std::fs::OpenOptions::new().write(true).open(path).is_ok();
                io.send(&writable)?;
            }
            Ok(())
        }
        Job::Audio(input, start, aid) => {
            let lease = input.receive()?;
            speech::serve_audio(io, lease.0.to_str()?.to_owned(), start, aid)
        }
        Job::Convert(input, config) => {
            let lease = input.receive()?;
            let result = capture::serve_encode(io, lease.0.to_str()?, config);
            io.send(&result.map(|_| None::<u8>).map_err(|err| format!("{err:#}")))
        }
    }
}

#[cfg(windows)]
#[test]
fn export_grant_is_specific_temporary_and_non_inheritable() -> Result<()> {
    use openplayer_isolation::OutputFile;
    let dir = tempfile::tempdir()?;
    let output = dir.path().join("capture.mkv");
    let other = dir.path().join("private.mkv");
    std::fs::write(&other, b"unrelated")?;
    let grant = OutputFile::reserve(&output)?;
    assert!(OutputFile::reserve(&other).is_err());
    let worker = Worker::start(Role::Export, true)?;
    worker.request::<()>(&Job::Check)?;
    assert!(!worker.request::<bool>(&output)?);
    assert!(grant.allow(Role::Preview).is_err());
    grant.allow(Role::Playback)?;
    assert!(!worker.request::<bool>(&output)?);
    grant.allow(Role::Export)?;
    assert!(worker.request::<bool>(&output)?);
    assert!(!worker.request::<bool>(&other)?);
    grant.revoke()?;
    assert!(!worker.request::<bool>(&output)?);
    grant.allow(Role::Export)?;
    drop(grant);
    assert!(!worker.request::<bool>(&output)?);
    Ok(())
}

pub(in crate::player) struct Audio {
    worker: Worker,
    cursor: u64,
    aid: i64,
}

impl Audio {
    pub(in crate::player) fn read(
        session: &mut Option<Self>,
        path: &Path,
        start: u64,
        end: u64,
        aid: i64,
        cancel: &AtomicBool,
    ) -> Result<String> {
        ensure!(
            path.is_absolute() && (1..=15000).contains(&end.saturating_sub(start)),
            "invalid audio request"
        );
        if session
            .as_ref()
            .is_none_or(|s| s.cursor != start || s.aid != aid)
        {
            *session = None;
            let worker = Worker::start(Role::Export, cfg!(test))?;
            let source = Input::open(&worker.process, path)?;
            #[cfg(target_os = "macos")]
            let _pcm = std::fs::File::create_new(worker.process.pcm_path())?;
            worker.request::<()>(&Job::Audio(source, start, aid))?;
            *session = Some(Self {
                worker,
                cursor: start,
                aid,
            });
        }
        let current = session.as_mut().unwrap();
        let result = current.worker.with_pipe(Duration::from_secs(16), |io| {
            io.send(&end)?;
            let count = io.recv::<usize>()?;
            ensure!(
                count <= ((end - start) * 32) as usize && count.is_multiple_of(2),
                "invalid PCM size"
            );
            let mut bytes = vec![0; count];
            io.input.read_exact(&mut bytes)?;
            ensure!(!cancel.load(Ordering::Acquire), "cancelled audio request");
            Ok(hex::encode(bytes))
        });
        current.cursor = end;
        if result.is_err() {
            *session = None
        }
        result
    }
}

pub(in crate::player) fn encode(
    source: &Path,
    options: Encode,
    excerpt: Option<&Excerpt>,
    stopped: &AtomicBool,
) -> Result<()> {
    let worker = Worker::start(Role::Export, cfg!(test))?;
    #[cfg(target_os = "macos")]
    let (options, stage, target) = {
        let mut options = options;
        let stage = worker.process.reserve(Path::new(&options.output))?;
        let target = std::mem::replace(
            &mut options.output,
            stage.path().to_string_lossy().into_owned(),
        );
        (options, stage, target)
    };
    let input = Input::open(&worker.process, source)?;
    worker.with_pipe(Duration::from_secs(4), |io| {
        io.send(&Job::Convert(input, options))
    })?;
    loop {
        ensure!(!stopped.load(Ordering::Acquire), "encoding cancelled");
        let progress = worker
            .with_pipe(
                Duration::from_secs(31),
                Pipe::recv::<Result<Option<u8>, String>>,
            )?
            .map_err(anyhow::Error::msg)?;
        let Some(value) = progress else {
            #[cfg(target_os = "macos")]
            stage.collect(Path::new(&target))?;
            return Ok(());
        };
        if let Some(range) = excerpt {
            range.progress.store(value.min(99), Ordering::Release);
        }
    }
}
