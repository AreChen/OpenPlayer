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
#[cfg(target_os = "linux")]
use super::dmabuf::{Connection, Pixels, Pool};
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub(super) use crate::player::isolation::software::apple::Pixels;
#[cfg(not(any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64"))))]
type Pixels = Vec<u8>;
type Frame = Result<(Size, Pixels)>;

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[path = "apple_mailbox.rs"]
mod apple_mailbox;
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
use apple_mailbox::Mailbox;
#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
#[derive(Default)]
struct Mailbox {
    latest: Option<Frame>,
    overwritten: u64,
}

#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
impl Mailbox {
    fn replace(&mut self, frame: Frame) {
        if self.latest.replace(frame).is_some_and(|v| v.is_ok()) {
            self.overwritten = self.overwritten.saturating_add(1);
        }
    }

    #[cfg(target_os = "linux")]
    fn release_slot(&mut self) {
        if self.latest.take().is_some_and(|v| v.is_ok()) {
            self.overwritten = self.overwritten.saturating_add(1);
        }
    }
}

// mpv waits for render acknowledgements. Running the software render API on
// the UI thread can block it behind a window paint or a property request.
// Only pending frames cross threads. GPUI owns all image handles.
pub(in crate::player) struct SoftwareRenderer {
    size: watch::Sender<Option<Size>>,
    latest: Arc<Mutex<Mailbox>>,
    /// Producer count copied during the existing frame pickup. No extra locking.
    pub(super) overwritten: u64,
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub(super) more_pending: bool,
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub(super) timeline: Option<u64>,
    worker: Option<JoinHandle<()>>,
    #[cfg(target_os = "linux")]
    connection: Arc<Connection>,
}

impl SoftwareRenderer {
    pub(in crate::player) fn new(
        mpv: Arc<Mpv>,
        #[cfg(target_os = "linux")] display: super::DisplayAdapter,
    ) -> Result<(Self, async_mpsc::Receiver<()>)> {
        let (size, mut viewport) = watch::channel(Some((0, 0)));
        let (notify, updates) = async_mpsc::channel(1);
        let (ready, started) = mpsc::sync_channel(1);
        let latest = Arc::new(Mutex::new(Mailbox::default()));
        let output = latest.clone();
        let worker = thread::Builder::new()
            .name("mpv-software".into())
            .spawn(move || {
                let init = || -> Result<_> {
                    let mut builder = tokio::runtime::Builder::new_current_thread();
                    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
                    builder.enable_time();
                    let runtime = builder.build()?;
                    #[cfg(target_os = "linux")]
                    let (render, events) = Decoder::new_on(mpv, display)?;
                    #[cfg(not(target_os = "linux"))]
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
                #[cfg(target_os = "linux")]
                let link = Arc::new(Connection::new(
                    render.device_id(),
                    render.can_import_dma_buf(),
                ));
                #[cfg(target_os = "linux")]
                let started = ready.send(Ok(link.clone()));
                #[cfg(not(target_os = "linux"))]
                let started = ready.send(Ok(()));
                if started.is_err() {
                    return;
                }
                runtime.block_on(async {
                    #[cfg(target_os = "linux")]
                    let mut pool = Pool::default();
                    loop {
                        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
                        let resize = async {
                            if let Some(at) = render.resize_deadline() {
                                tokio::time::sleep_until(at.into()).await;
                            } else {
                                std::future::pending::<()>().await;
                            }
                        };
                        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
                        tokio::select! {
                            _ = resize => {},
                            change = viewport.changed() => if change.is_err() { break },
                            update = events.recv() => if update.is_none() { break },
                        }
                        #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
                        tokio::select! {
                            change = viewport.changed() => if change.is_err() { break },
                            update = events.recv() => if update.is_none() { break },
                        }
                        let Some(size @ (width, height)) = *viewport.borrow_and_update() else {
                            break;
                        };
                        // One slot is being presented while the other can be
                        // waiting, unsent, in this mailbox. Only replace the
                        // unsent frame. Never wait for a GUI paint on resize.
                        #[cfg(target_os = "linux")]
                        if pool.busy() {
                            output.lock().unwrap().release_slot();
                        }
                        #[cfg(target_os = "linux")]
                        let result = pool.draw(&mut render, &link, width, height);
                        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
                        output.lock().unwrap().before_render();
                        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
                        let result = render.draw_for_window(width, height);
                        #[cfg(not(any(
                            target_os = "linux",
                            all(target_os = "macos", target_arch = "aarch64")
                        )))]
                        let result = render.draw(width, height);
                        let frame = match result {
                            Ok(None) => continue,
                            Ok(Some(pixels)) => {
                                render.report_swap();
                                Ok((size, pixels))
                            }
                            Err(error) => Err(error),
                        };
                        let failed = frame.is_err();
                        output.lock().unwrap().replace(frame);
                        let _ = notify.try_send(());
                        if failed {
                            break;
                        }
                    }
                });
            })?;
        let ready = started.recv().context("start video renderer")?;
        #[cfg(target_os = "linux")]
        let connection = ready?;
        #[cfg(not(target_os = "linux"))]
        ready?;
        Ok((
            Self {
                size,
                latest,
                overwritten: 0,
                #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
                more_pending: false,
                #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
                timeline: None,
                worker: Some(worker),
                #[cfg(target_os = "linux")]
                connection,
            },
            updates,
        ))
    }

    #[cfg(target_os = "linux")]
    pub(in crate::player) fn uses_vulkan(&self) -> bool {
        self.connection.device.is_some()
    }

    #[cfg(target_os = "linux")]
    pub(super) fn fallback(&self, err: anyhow::Error) {
        self.connection.disable(err);
        self.size.send_modify(|_| {});
    }

    pub(in crate::player) fn draw(&mut self, width: u32, height: u32) -> Result<Option<Pixels>> {
        #[cfg(target_os = "linux")]
        self.connection.attach();
        let size = (width, height);
        self.size.send_if_modified(|old| {
            if *old == Some(size) {
                return false;
            }
            *old = Some(size);
            true
        });
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        let frame = {
            let mut mailbox = self.latest.lock().unwrap();
            let (frame, more) = mailbox.take_for(size, self.timeline);
            self.overwritten = mailbox.overwritten;
            self.more_pending = more;
            frame
        };
        #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
        let frame = {
            let mut mailbox = self.latest.lock().unwrap();
            self.overwritten = mailbox.overwritten;
            mailbox.latest.take()
        };
        Ok(frame
            .transpose()?
            .and_then(|(rendered, pixels)| (rendered == size).then_some(pixels)))
    }
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn replacement_counts_each_unconsumed_frame_once() {
    let mut queue = Mailbox::default();
    let picture = || Ok(((1, 1), Pixels::Memory(vec![0; 4])));
    queue.replace(picture());
    queue.replace(picture());
    assert_eq!(queue.overwritten, 1);
    queue.release_slot();
    queue.release_slot();
    assert_eq!(queue.overwritten, 2);
    queue.replace(picture());
    let _ = queue.latest.take();
    queue.replace(picture());
    assert_eq!(queue.overwritten, 2);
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
    let (mut renderer, _updates) = SoftwareRenderer::new(
        mpv.clone(),
        #[cfg(target_os = "linux")]
        None,
    )?;
    // Even with no consumer draining notifications, a resize must replace
    // the stale frame and teardown must never wait for another UI paint.
    for (width, height) in [(65, 48), (127, 73), (64, 32)] {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if let Some(bytes) = renderer.draw(width, height)? {
                #[cfg(any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64")))]
                let Pixels::Memory(bytes) = bytes else {
                    panic!("unexpected shared frame without a GPUI window");
                };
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
