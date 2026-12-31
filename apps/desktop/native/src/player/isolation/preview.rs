use super::{
    Pipe, Role,
    input::{Input, Lease},
};
use crate::player::{
    frame_read::{FrameMeta, SoftwareDecoder},
    media_info::{MediaInfo, inspect_input},
};
use anyhow::{Context, Result, bail, ensure};
use openplayer_backend_mpv::SoftwareRotation;
use openplayer_isolation::Worker;
use serde::{Deserialize, Serialize};
use std::{
    ffi::{CStr, CString},
    io::{Read, Write},
    path::Path,
    sync::Mutex,
    time::{Duration, Instant},
};

#[derive(Serialize, Deserialize)]
enum Request {
    #[cfg(test)]
    Check(std::path::PathBuf),
    #[cfg(test)]
    Stall,
    Probe(Input),
    #[cfg(windows)]
    ShellThumbnail {
        bytes: u64,
        edge: usize,
    },
    Create(usize, usize),
    Filter(String),
    Begin(Input, String),
    Next {
        due_ms: u64,
    },
    Reset,
}

#[derive(Serialize, Deserialize)]
enum Frame {
    Pending,
    Failed,
    Ready(FrameMeta, i64),
}

// Three browser slots and one interactive slot at most when idle.
// Never reuse an mpv context across unrelated requests or cache a live input.
static IDLE: Mutex<Vec<Worker>> = Mutex::new(Vec::new());

#[cfg(target_os = "macos")]
static START_FAILED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[cfg(target_os = "macos")]
pub(in crate::player) fn take_start_failure() -> bool {
    START_FAILED.swap(false, std::sync::atomic::Ordering::Relaxed)
}

struct Slot(Option<Worker>);

impl Slot {
    fn acquire() -> Result<Self> {
        // Prefer reusing the warm worker for a lone hover. Leave the others
        // available for a burst of thumbnails, then release them promptly.
        while let Some(worker) = IDLE.lock().unwrap().pop() {
            worker.process.set_idle_deadline(None);
            if worker.process.running() {
                return Ok(Self(Some(worker)));
            }
        }
        let started = Worker::start(Role::Preview, cfg!(test));
        #[cfg(target_os = "macos")]
        if started.is_err() {
            START_FAILED.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        Ok(Self(Some(started?)))
    }

    fn worker(&self) -> &Worker {
        self.0.as_ref().unwrap()
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let Some(worker) = self.0.take() else { return };
        if worker.process.running() && matches!(worker.request::<bool>(&Request::Reset), Ok(true)) {
            let mut slots = IDLE.lock().unwrap();
            #[cfg(windows)]
            slots.retain(|slot| slot.process.running());
            if slots.len() < 4 {
                let now = Instant::now();
                #[cfg(windows)]
                if let Some(previous) = slots.last() {
                    previous
                        .process
                        .set_idle_deadline(Some(now + Duration::from_secs(1)));
                }
                worker
                    .process
                    .set_idle_deadline(Some(now + Duration::from_secs(5)));
                slots.push(worker);
            }
        }
    }
}

pub(in crate::player) fn probe(path: &Path) -> Result<MediaInfo> {
    let slot = Slot::acquire()?;
    let worker = slot.worker();
    let request = Request::Probe(Input::open(&worker.process, path)?);
    let info: Option<MediaInfo> = worker.request(&request)?;
    let info = info.context("No audio or video streams were found")?;
    ensure!(info.tracks.len() <= 1024, "invalid track count");
    Ok(info)
}

pub(in crate::player) struct Decoder {
    slot: Slot,
    pixels: Vec<u8>,
    pub(in crate::player) stride: usize,
}

impl Decoder {
    pub(in crate::player) fn new(width: usize, height: usize) -> Option<Self> {
        if !(1..=1920).contains(&width) || !(1..=1080).contains(&height) {
            return None;
        }
        let slot = Slot::acquire()
            .inspect_err(|error| eprintln!("Preview worker: {error:#}"))
            .ok()?;
        if !slot
            .worker()
            .request::<bool>(&Request::Create(width, height))
            .ok()?
        {
            return None;
        }
        let stride = (width * 4).next_multiple_of(64);
        Some(Self {
            slot,
            stride,
            pixels: vec![0; stride * height],
        })
    }

    pub(in crate::player) fn set_preview_filter(&self, filter: &str) -> bool {
        self.slot
            .worker()
            .request(&Request::Filter(filter.into()))
            .unwrap_or(false)
    }

    pub(in crate::player) fn begin(&mut self, path: &CStr, options: &CStr) -> bool {
        let worker = self.slot.worker();
        let (Ok(path), Ok(options)) = (path.to_str(), options.to_str()) else {
            return false;
        };
        let Ok(input) = Input::open(&worker.process, Path::new(path)) else {
            return false;
        };
        worker
            .request(&Request::Begin(input, options.into()))
            .unwrap_or(false)
    }

    pub(in crate::player) fn next_frame(
        &mut self,
        due: Instant,
        deadline: Instant,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(&[u8], FrameMeta, SoftwareRotation)> {
        let worker = self.slot.worker();
        while Instant::now() < deadline {
            ensure!(!cancelled(), "frame read cancelled");
            let due_ms = due.saturating_duration_since(Instant::now()).as_millis() as u64;
            let frame = worker.with_pipe(Duration::from_secs(3), |io| {
                io.send(&Request::Next { due_ms })?;
                let result = io.recv::<Frame>()?;
                if matches!(result, Frame::Ready(..)) {
                    io.input.read_exact(&mut self.pixels)?;
                }
                Ok(result)
            })?;
            match frame {
                Frame::Failed => bail!("no frame at requested time"),
                Frame::Pending => continue,
                Frame::Ready(meta, degrees) => {
                    return Ok((&self.pixels, meta, SoftwareRotation::from_degrees(degrees)));
                }
            }
        }
        bail!("frame read timed out")
    }
}

pub(super) fn serve(io: &mut Pipe) -> Result<()> {
    let mut decoder: Option<SoftwareDecoder> = None;
    let mut lease: Option<Lease> = None;
    loop {
        let request = match io.recv() {
            Err(e)
                if e.downcast_ref::<std::io::Error>()
                    .is_some_and(|io| io.kind() == std::io::ErrorKind::UnexpectedEof) =>
            {
                return Ok(());
            }
            other => other?,
        };
        match request {
            #[cfg(test)]
            Request::Check(path) => {
                io.send(&(
                    std::fs::File::open(path).is_err(),
                    std::env::var_os("OPENPLAYER_BENCH_MEDIA").is_none(),
                ))?;
            }
            #[cfg(test)]
            Request::Stall => std::thread::park(),
            Request::Probe(input) => {
                let source = input.receive()?;
                let info = inspect_input(&source.0, "protocol_whitelist=file").ok();
                io.send(&info)?;
            }
            #[cfg(windows)]
            Request::ShellThumbnail { bytes, edge } => {
                use openplayer_isolation::{AccessMode, access_mode, thumbnail};
                ensure!(
                    access_mode() == AccessMode::Sandbox && decoder.is_none() && lease.is_none(),
                    "Shell thumbnails require a fresh isolated worker"
                );
                thumbnail::validate(bytes, edge)?;
                let stream = thumbnail::Stream::new(io, bytes)?;
                let source = Lease::for_thumbnail(stream)?;
                // Shut down all demuxer callbacks before the final reply.
                let frame = crate::player::shell_thumbnail::sample(&source.0, edge)?;
                drop(source);
                return thumbnail::finish(io, edge, &frame);
            }
            Request::Create(w, h) => {
                decoder = SoftwareDecoder::new(w, h);
                io.send(&decoder.is_some())?;
            }
            Request::Filter(filter) => {
                io.send(
                    &decoder
                        .as_ref()
                        .is_some_and(|d| d.set_preview_filter(&filter)),
                )?;
            }
            Request::Begin(input, options) => {
                let source = input.receive()?;
                let options = CString::new(options)?;
                let ok = decoder
                    .as_mut()
                    .is_some_and(|d| d.begin(&source.0, &options));
                lease = Some(source);
                io.send(&ok)?;
            }
            Request::Next { due_ms } => {
                let now = Instant::now();
                let deadline = now + Duration::from_millis(24);
                let due = now + Duration::from_millis(due_ms.min(5000));
                let decoder = decoder.as_mut().context("missing preview decoder")?;
                match decoder.next_frame(due, deadline, &|| false) {
                    Ok((data, meta, rotation)) => {
                        let angle = match rotation {
                            SoftwareRotation::None => 0,
                            SoftwareRotation::Clockwise => 90,
                            SoftwareRotation::HalfTurn => 180,
                            SoftwareRotation::CounterClockwise => 270,
                        };
                        io.send(&Frame::Ready(meta, angle))?;
                        io.output.write_all(data)?;
                    }
                    Err(_) if Instant::now() >= deadline => io.send(&Frame::Pending)?,
                    Err(_) => io.send(&Frame::Failed)?,
                }
            }
            Request::Reset => {
                drop(decoder.take());
                drop(lease.take());
                io.send(&true)?;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use super::super::silent_wav;

    #[cfg(windows)]
    #[test]
    #[ignore = "measures real preview workers in an otherwise idle test process"]
    fn measure_preview_residency() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("synthetic.wav");
        silent_wav(&path)?;
        let slots: Vec<_> = (0..4).map(|_| Slot::acquire()).collect::<Result<_>>()?;
        let mut workers = Vec::new();
        for slot in &slots {
            let worker = slot.worker();
            let input = Input::open(&worker.process, &path)?;
            let info: Option<MediaInfo> = worker.request(&Request::Probe(input))?;
            assert!(info.is_some());
            workers.push(worker.process.clone());
        }
        drop(slots);
        let start = Instant::now();
        for (ms, expected) in [(0, 4), (1500, 1), (5500, 0)] {
            std::thread::sleep(Duration::from_millis(ms).saturating_sub(start.elapsed()));
            let live = workers.iter().filter(|p| p.running()).count();
            eprintln!("preview idle_ms={ms} live={live}");
            assert_eq!(live, expected);
        }
        Ok(())
    }

    #[test]
    #[cfg_attr(target_os = "linux", ignore = "run with OPENPLAYER_TEST_BWRAP=1")]
    fn worker_reads_only_the_granted_fixture_and_releases_on_timeout() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("synthetic.wav");
        silent_wav(&path)?;
        let worker = Worker::start(Role::Preview, true)?;
        assert_ne!(worker.process.id(), std::process::id());
        assert_eq!(
            worker.request::<(bool, bool)>(&Request::Check(path.clone()))?,
            (true, true)
        );
        let input = Input::open(&worker.process, &path)?;
        let info: Option<MediaInfo> = worker.request(&Request::Probe(input))?;
        assert_eq!(info.unwrap().audio.unwrap().sample_rate_hz, Some(8000));
        assert_eq!(
            worker.request::<(bool, bool)>(&Request::Check(path))?,
            (true, true)
        );
        let start = Instant::now();
        assert!(
            worker
                .with_pipe(Duration::from_millis(150), |io| {
                    io.send(&Request::Stall)?;
                    io.recv::<bool>()
                })
                .is_err()
        );
        assert!(start.elapsed() < Duration::from_secs(3));
        Ok(())
    }
}
