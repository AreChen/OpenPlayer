//! Media broker. Each process starts before GPUI and before the
//! single-instance, storage, extension and control services are initialized.
pub(super) use openplayer_backend_mpv::isolated::input;
#[cfg(windows)]
pub(super) mod effects;
#[cfg(any(windows, target_os = "macos"))]
pub(super) mod export;
#[cfg(windows)]
pub(super) mod playback;
#[cfg(target_os = "linux")]
#[path = "linux.rs"]
pub(super) mod playback;
#[cfg(target_os = "macos")]
pub(super) mod playback {
    use super::*;
    use openplayer_backend_mpv::Mpv;
    use openplayer_isolation::Worker;
    use std::sync::Arc;

    pub(in crate::player) fn start() -> Result<Arc<Mpv>> {
        let worker = Worker::start(Role::Playback, cfg!(test))?;
        Ok(Arc::new(Mpv::remote(Arc::new(worker))))
    }

    #[cfg(test)]
    pub(in crate::player) fn headless_worker() -> Result<(Mpv, Arc<Worker>)> {
        let worker = Arc::new(Worker::start(Role::Playback, true)?);
        worker.request::<()>(&(0usize, true))?;
        Ok((Mpv::remote(worker.clone()), worker))
    }
    #[cfg(test)]
    pub(in crate::player) fn headless() -> Result<Mpv> {
        Ok(headless_worker()?.0)
    }
}
pub(super) mod preview;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod scaler;
#[cfg(any(windows, target_os = "macos"))]
pub(super) mod software;

use anyhow::Result;
use openplayer_isolation::{Pipe, Role};

pub(super) fn serve() -> Result<()> {
    let (role, mut io) = Pipe::accept()?;
    match role {
        Role::Preview => preview::serve(&mut io),
        #[cfg(not(target_os = "macos"))]
        Role::Playback => playback::serve(&mut io),
        #[cfg(target_os = "macos")]
        Role::Playback => {
            let (handle, main) = io.recv()?;
            software::serve(&mut io, handle, main)
        }
        #[cfg(any(windows, target_os = "macos"))]
        Role::Export => export::serve(&mut io),
        #[cfg(windows)]
        Role::Effects => effects::serve(&mut io),
    }
}

#[test]
#[ignore = "IPC entry point for a media worker spawned by a test"]
fn worker_entry() {
    serve().unwrap();
}

#[cfg(test)]
fn silent_wav(path: &std::path::Path) -> Result<()> {
    let mut data = b"RIFF".to_vec();
    data.extend(16_036_u32.to_le_bytes());
    data.extend(b"WAVEfmt ");
    data.extend(16_u32.to_le_bytes());
    data.extend([1, 0, 1, 0]);
    data.extend(8000_u32.to_le_bytes());
    data.extend(16000_u32.to_le_bytes());
    data.extend([2, 0, 16, 0]);
    data.extend(b"data");
    data.extend(16000_u32.to_le_bytes());
    data.resize(16044, 0);
    std::fs::write(path, data)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use openplayer_backend_mpv::{CaptionSample, Mpv, caption_sample, loadfile};
    use std::time::{Duration, Instant};

    fn with_paused_audio(test: impl FnOnce(&Mpv)) -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("captions.wav");
        silent_wav(&path)?;
        let mpv = playback::headless()?;
        mpv.set_property("pause", true)?;
        loadfile(
            &mpv,
            &openplayer_media::Media::local(path.to_string_lossy().into_owned()),
            0.,
        )?;
        let deadline = Instant::now() + Duration::from_secs(5);
        while !matches!(
            caption_sample(&mpv, true),
            Some(CaptionSample {
                position: Some(_),
                track: 1
            })
        ) {
            anyhow::ensure!(Instant::now() < deadline, "missing audio clock");
            std::thread::sleep(Duration::from_millis(10));
        }
        test(&mpv);
        Ok(())
    }

    fn separate(mpv: &Mpv, speech: bool) -> Option<CaptionSample> {
        if mpv.get_property::<bool>("seeking").unwrap_or(false) {
            return None;
        }
        Some(CaptionSample {
            position: mpv.get_property("time-pos").ok(),
            track: mpv
                .get_property(if speech { "aid" } else { "sid" })
                .unwrap_or(0),
        })
    }

    #[test]
    #[cfg_attr(target_os = "linux", ignore = "run with OPENPLAYER_TEST_BWRAP=1")]
    fn live_caption_clock_matches_individual_queries() -> Result<()> {
        with_paused_audio(|mpv| {
            for (speech, track) in [(true, 1), (false, 0)] {
                let sample = caption_sample(mpv, speech);
                assert_eq!(sample, separate(mpv, speech));
                assert_eq!(sample.unwrap().track, track);
            }
        })
    }

    #[test]
    #[cfg(windows)]
    #[ignore = "supply a trusted synthetic input at least ten seconds long"]
    fn measure_demux_buffers() -> Result<()> {
        let path = std::env::var("OPENPLAYER_BENCH_MEDIA")?;
        let media = openplayer_media::Media::local(path);
        for donate in [true, false] {
            let mpv = playback::headless()?;
            mpv.set_property("demuxer-donate-buffer", donate)?;
            loadfile(&mpv, &media, 0.)?;
            let deadline = Instant::now() + Duration::from_secs(20);
            for at in [2., 4., 6., 8.] {
                while mpv.get_property::<f64>("time-pos").unwrap_or_default() < at {
                    anyhow::ensure!(Instant::now() < deadline, "playback did not advance");
                    std::thread::sleep(Duration::from_millis(10));
                }
                let state: serde_json::Value =
                    serde_json::from_str(&mpv.get_property::<String>("demuxer-cache-state")?)?;
                eprintln!(
                    "demux donate={donate} t={at} forward={} total={} seconds={}",
                    state["fw-bytes"], state["total-bytes"], state["cache-duration"]
                );
            }
        }
        Ok(())
    }

    #[test]
    #[ignore = "compares synchronous control transactions using an isolated media process"]
    fn measure_caption_ipc() -> Result<()> {
        with_paused_audio(|mpv| {
            for i in 0..6 {
                let batched = matches!(i, 1 | 2 | 5);
                let start = Instant::now();
                for _ in 0..1000 {
                    let sample = if batched {
                        caption_sample(mpv, true)
                    } else {
                        separate(mpv, true)
                    };
                    assert_eq!(sample.unwrap().track, 1);
                }
                eprintln!(
                    "caption batched={batched} us/tick={:.2}",
                    start.elapsed().as_secs_f64() * 1000.
                );
            }
        })
    }
}
