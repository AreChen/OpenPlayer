use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};

#[cfg(target_os = "linux")]
use crate::player::isolation::playback::SoftwareRenderer as Decoder;
#[cfg(target_os = "macos")]
use crate::player::isolation::software::SoftwareRenderer as Decoder;
use anyhow::{Context, Result};
use openplayer_backend_mpv::Mpv;
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
use openplayer_renderer::SoftwareRenderer as Decoder;
use tokio::sync::{mpsc as async_mpsc, watch};

type Size = (u32, u32);
type Frame = Result<(Size, Vec<u8>)>;

// mpv waits for render acknowledgements. Running the software render API on
// the UI thread can block it behind a window paint or a property request.
// Only the latest packed frame crosses threads. GPUI owns all image handles.
pub(in crate::player) struct SoftwareRenderer {
    size: watch::Sender<Option<Size>>,
    latest: Arc<Mutex<Option<Frame>>>,
    worker: Option<JoinHandle<()>>,
}

impl SoftwareRenderer {
    pub(in crate::player) fn new(mpv: Arc<Mpv>) -> Result<(Self, async_mpsc::Receiver<()>)> {
        let (size, mut viewport) = watch::channel(Some((0, 0)));
        let (notify, updates) = async_mpsc::channel(1);
        let (ready, started) = mpsc::sync_channel(1);
        let latest = Arc::new(Mutex::new(None));
        let output = latest.clone();
        let worker = thread::Builder::new()
            .name("mpv-software".into())
            .spawn(move || {
                let init = || -> Result<_> {
                    let runtime = tokio::runtime::Builder::new_current_thread().build()?;
                    let (render, events) = Decoder::new(mpv)?;
                    Ok((runtime, render, events))
                };
                let (runtime, mut render, mut events) = match init() {
                    Ok(value) => value,
                    Err(error) => {
                        let _ = ready.send(Err(error));
                        return;
                    }
                };
                if ready.send(Ok(())).is_err() {
                    return;
                }
                runtime.block_on(async {
                    loop {
                        tokio::select! {
                            change = viewport.changed() => if change.is_err() { break },
                            update = events.recv() => if update.is_none() { break },
                        }
                        let Some(size @ (width, height)) = *viewport.borrow_and_update() else {
                            break;
                        };
                        let frame = match render.draw(width, height) {
                            Ok(None) => continue,
                            Ok(Some(pixels)) => {
                                render.report_swap();
                                Ok((size, pixels))
                            }
                            Err(error) => Err(error),
                        };
                        let failed = frame.is_err();
                        *output.lock().unwrap() = Some(frame);
                        let _ = notify.try_send(());
                        if failed {
                            break;
                        }
                    }
                });
            })?;
        started.recv().context("start software video renderer")??;
        Ok((
            Self {
                size,
                latest,
                worker: Some(worker),
            },
            updates,
        ))
    }

    pub(in crate::player) fn draw(&mut self, width: u32, height: u32) -> Result<Option<Vec<u8>>> {
        let size = (width, height);
        self.size.send_if_modified(|old| {
            if *old == Some(size) {
                return false;
            }
            *old = Some(size);
            true
        });
        Ok(self
            .latest
            .lock()
            .unwrap()
            .take()
            .transpose()?
            .and_then(|(rendered, pixels)| (rendered == size).then_some(pixels)))
    }
}

impl Drop for SoftwareRenderer {
    fn drop(&mut self) {
        let _ = self.size.send(None);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "requires native macOS audio output and a generated H.264 + AAC fixture"]
fn isolated_av_playback() -> Result<()> {
    use std::time::{Duration, Instant};
    let path = std::env::var("OPENPLAYER_CLIP_SOURCE")?;
    let (mpv, mut renderer, _updates) = {
        let mpv = crate::player::isolation::playback::start()?;
        let (renderer, updates) = super::VideoRenderer::new(mpv.clone(), None)?;
        (mpv, renderer, updates)
    };
    mpv.set_property("hwdec", openplayer_backend_mpv::AUTO_HWDEC)?;
    mpv.command("loadfile", &[&path])?;
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut frames = 0;
    while Instant::now() < deadline {
        if renderer.render.draw(640, 360)?.is_some() {
            frames += 1;
        }
        if frames > 8 && mpv.get_property::<f64>("time-pos").is_ok_and(|t| t >= 1.0) {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    let ao = mpv.get_property::<String>("current-ao")?;
    let hwdec = mpv.get_property::<String>("hwdec-current")?;
    let time = mpv.get_property::<f64>("time-pos")?;
    eprintln!("ao={ao}, hwdec={hwdec}, frames={frames}, time={time}");
    assert!(
        matches!(
            ao.as_str(),
            "avfoundation" | "coreaudio" | "coreaudio_exclusive"
        ) && hwdec.starts_with("videotoolbox")
    );
    assert!(frames > 8 && time >= 1.0);
    Ok(())
}

#[test]
fn pending_frames_follow_resize_and_release_the_mpv_core() -> Result<()> {
    use std::time::{Duration, Instant};
    let mpv = Arc::new(openplayer_backend_mpv::create_player()?);
    let (mut renderer, _updates) = SoftwareRenderer::new(mpv.clone())?;
    // Even with no consumer draining notifications, a resize must replace
    // the stale frame and teardown must never wait for another UI paint.
    for (width, height) in [(65, 48), (127, 73), (64, 32)] {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if let Some(bytes) = renderer.draw(width, height)? {
                assert_eq!(bytes.len(), (width * height * 4) as usize);
                break;
            }
            assert!(Instant::now() < deadline, "no frame at {width}x{height}");
            thread::sleep(Duration::from_millis(5));
        }
    }
    drop(renderer);
    assert_eq!(Arc::strong_count(&mpv), 1);
    Ok(())
}
