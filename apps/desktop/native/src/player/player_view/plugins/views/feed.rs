//! Each viewport owns its decoder, render context and network waits on one
//! worker. A watch channel collapses rapid layout changes and seeks. GPUI
//! attaches a swap chain once, or consumes only the latest software frame.
//! Dropping the last sender closes the worker.
#[cfg(target_os = "linux")]
use crate::player::isolation::playback::SoftwareRenderer;
#[cfg(any(windows, target_os = "macos"))]
use crate::player::isolation::software::SoftwareRenderer;
#[cfg(windows)]
use crate::player::video::Viewport;
use anyhow::Result;
use gpui::RenderImage;
use image::{Frame, RgbaImage};
use libmpv2::events::Event;
use openplayer_backend_mpv::Mpv;
use openplayer_plugin_sdk::{VideoSession, VideoState};
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
use openplayer_renderer::SoftwareRenderer;
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, watch};
#[cfg(windows)]
use windows::Win32::Graphics::Dxgi::IDXGISwapChain1;

// Render notifications and control changes wake the owning viewport thread.
// An occasional timeout drains mpv events even if no video frames arrive.
struct WorkerWake(std::thread::Thread);
impl std::task::Wake for WorkerWake {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
    fn wake_by_ref(self: &Arc<Self>) {
        self.0.unpark();
    }
}

#[derive(Clone, Default)]
pub(super) struct Desired {
    #[cfg(windows)]
    pub software: bool,
    pub size: (u32, u32),
    pub audible: bool,
    pub volume: Option<u8>,
    pub paused: bool,
    pub retry: u64,
    pub seek: Option<(u64, u64)>,
    // Cumulative seconds since the last absolute seek. A watch channel can
    // coalesce several key repeats before the decoder consumes them.
    pub seek_offset: i64,
}

#[derive(Clone, Default)]
pub(super) struct Stats {
    pub decoder: String,
    pub gpu: bool,
    pub submitted: f64,
    pub drops: i64,
    pub decode_error: bool,
}
struct Latest {
    stats: Stats,
    #[cfg(windows)]
    chain: Option<IDXGISwapChain1>,
    #[cfg(all(test, windows))]
    bright: bool,
    #[cfg(all(test, windows))]
    drawn: u64,
    image: Option<Arc<RenderImage>>,
    session: VideoSession,
}

pub(super) struct Feed {
    pub id: u32,
    pub title: Option<String>,
    pub network: bool,
    pub tx: watch::Sender<Desired>,
    latest: Arc<Mutex<Latest>>,
}
impl Feed {
    pub fn start(
        id: u32,
        source: String,
        network: bool,
        audible: bool,
        #[cfg(windows)] adapter: Option<u32>,
        wake: mpsc::Sender<()>,
    ) -> Result<Self> {
        let (tx, rx) = watch::channel(Desired {
            audible,
            ..Default::default()
        });
        let latest = Arc::new(Mutex::new(Latest {
            #[cfg(all(test, windows))]
            drawn: 0,
            stats: Default::default(),
            #[cfg(windows)]
            chain: None,
            #[cfg(all(test, windows))]
            bright: false,
            image: None,
            session: VideoSession {
                id,
                state: VideoState::Connecting,
                audible,
                position_ms: 0,
                width: 0,
                height: 0,
                fps: 0,
                bitrate: 0,
                buffered_ms: 0,
            },
        }));
        let title = if network {
            None
        } else {
            std::path::Path::new(&source)
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
        };
        let output = latest.clone();
        std::thread::Builder::new()
            .name(format!("viewport-{id}"))
            .spawn(move || {
                let mut worker = Worker {
                    #[cfg(windows)]
                    adapter,
                    #[cfg(windows)]
                    device_failed: false,
                    source,
                    network,
                    rx,
                    output,
                    wake,
                };
                worker.run();
            })?;
        Ok(Self {
            id,
            title,
            network,
            tx,
            latest,
        })
    }
    #[cfg(windows)]
    pub fn chain(&self) -> Option<IDXGISwapChain1> {
        self.latest.lock().unwrap().chain.clone()
    }
    #[cfg(all(test, windows))]
    pub fn bright(&self) -> bool {
        self.latest.lock().unwrap().bright
    }
    pub fn frame(&self) -> Option<Arc<RenderImage>> {
        self.latest.lock().unwrap().image.take()
    }
    #[cfg(all(test, windows))]
    pub fn drawn(&self) -> u64 {
        self.latest.lock().unwrap().drawn
    }
    #[cfg(all(test, windows))]
    pub fn lifetime(&self) -> impl Fn() -> bool + use<> {
        let weak = Arc::downgrade(&self.latest);
        move || weak.strong_count() > 0
    }
    pub fn stats(&self) -> Stats {
        self.latest.lock().unwrap().stats.clone()
    }
    pub fn seek_by(&self, seconds: i64) {
        self.tx.send_modify(|s| s.seek_offset += seconds);
    }
    pub fn adjust_volume(&self, delta: i16) {
        self.tx.send_modify(|s| {
            s.volume = Some((i16::from(s.volume.unwrap_or(100)) + delta).clamp(0, 100) as u8);
        });
    }
    pub fn playing(&self) -> bool {
        if self.tx.borrow().paused {
            return false;
        }
        self.latest.lock().unwrap().session.state == VideoState::Playing
    }
    pub fn snapshot(&self) -> VideoSession {
        let mut s = self.latest.lock().unwrap().session.clone();
        s.audible = self.tx.borrow().audible;
        s
    }
}

enum Renderer {
    #[cfg(windows)]
    Native(Viewport),
    Software(SoftwareRenderer),
}

#[test]
fn rotated_movies_in_software_viewports_are_upright() -> Result<()> {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/left-white-90.mov"
    );
    let (wake, _rx) = mpsc::channel(1);
    let feed = Feed::start(
        1,
        path.into(),
        false,
        false,
        #[cfg(windows)]
        None,
        wake,
    )?;
    feed.tx.send_modify(|s| {
        s.size = (128, 128);
        #[cfg(windows)]
        {
            s.software = true;
            s.retry += 1;
        }
    });
    let deadline = Instant::now() + Duration::from_secs(6);
    while Instant::now() < deadline {
        if let Some(frame) = feed.frame() {
            let bytes = frame.as_bytes(0).unwrap();
            if bytes[4 * (128 * 32 + 64)] < 32 && bytes[4 * (128 * 96 + 64)] > 220 {
                return Ok(());
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    anyhow::bail!(
        "expected a black upper half and a white lower half, got {:?}",
        feed.snapshot()
    )
}

struct Worker {
    #[cfg(windows)]
    device_failed: bool,
    #[cfg(windows)]
    adapter: Option<u32>,
    source: String,
    network: bool,
    rx: watch::Receiver<Desired>,
    output: Arc<Mutex<Latest>>,
    wake: mpsc::Sender<()>,
}
impl Worker {
    fn status(&self, state: VideoState) {
        self.output.lock().unwrap().session.state = state;
        let _ = self.wake.try_send(());
    }
    fn run(&mut self) {
        let mut failures = 0;
        while self.rx.has_changed().is_ok() {
            let retry = self.rx.borrow().retry;
            {
                let mut out = self.output.lock().unwrap();
                if out.session.state == VideoState::Ended {
                    out.session.position_ms = 0;
                }
                out.stats = Stats::default();
            }
            self.status(VideoState::Connecting);
            let start = Instant::now();
            #[cfg(windows)]
            let previously_failed = self.device_failed;
            let result = self.play(retry);
            #[cfg(windows)]
            {
                self.output.lock().unwrap().chain = None;
                if self.device_failed && !previously_failed {
                    // Retry a presentation failure once with a fresh software
                    // renderer, independently of network reconnection.
                    continue;
                }
            }
            if self.rx.has_changed().is_err() {
                break;
            }
            if self.rx.borrow().retry != retry {
                failures = 0;
                continue;
            }
            if start.elapsed() > Duration::from_secs(30) {
                failures = 0;
            }
            let again = self.network && failures < 6;
            self.status(if again {
                VideoState::Reconnecting
            } else if result.is_ok() {
                VideoState::Ended
            } else {
                VideoState::Failed
            });
            let delay = Duration::from_secs(1 << failures.min(4));
            let now = Instant::now();
            while self.rx.has_changed().is_ok()
                && self.rx.borrow().retry == retry
                && (!again || now.elapsed() < delay)
            {
                std::thread::sleep(Duration::from_millis(80));
            }
            failures = if self.rx.borrow().retry == retry {
                failures + 1
            } else {
                0
            };
        }
    }
    fn renderer(&self) -> Result<(Arc<Mpv>, Renderer, mpsc::Receiver<()>)> {
        #[cfg(windows)]
        if !self.device_failed && !self.rx.borrow().software {
            match Viewport::new(self.network, self.adapter) {
                Ok((mpv, native, rx)) => {
                    mpv.set_property("hwdec", openplayer_backend_mpv::AUTO_HWDEC)?;
                    return Ok((mpv, Renderer::Native(native), rx));
                }
                Err(e) => eprintln!("Viewport device unavailable, using software: {e:#}"),
            }
        }
        // A Windows viewport can fall back to software after a device error.
        // Only that path needs manual rotation, before the first loadfile.
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        if !self.network {
            let (mpv, sw, rx) = SoftwareRenderer::isolated()?;
            return Ok((mpv, Renderer::Software(sw), rx));
        }
        let mpv = Arc::new(openplayer_backend_mpv::create_viewport(self.network)?);
        mpv.set_property("video-rotate", "no")?;
        let _ = mpv.set_property("sws-allow-zimg", false);
        let (sw, rx) = SoftwareRenderer::new(mpv.clone())?;
        Ok((mpv, Renderer::Software(sw), rx))
    }

    fn play(&mut self, retry: u64) -> Result<()> {
        // The non-Send renderer never leaves this thread and drops before mpv.
        let (mpv, mut render, mut updates) = self.renderer()?;
        let mut rotation = openplayer_backend_mpv::SoftwareRotation::default();
        mpv.command("loadfile", &[&self.source, "replace"])?;
        let mut active = Desired::default();
        let mut resume = if self.network {
            0
        } else {
            self.output.lock().unwrap().session.position_ms
        };
        // Reopening a viewport must not replay old keyboard input.
        let mut applied_offset = if resume > 0 || retry != 0 || self.network {
            self.rx.borrow().seek_offset
        } else {
            0
        };
        if resume > 0 {
            active.seek = self.rx.borrow().seek;
        }
        #[cfg(windows)]
        let mut attached = false;
        let mut submitted = 0_u32;
        let mut period = Instant::now();
        let mut rate = 0.;
        #[cfg(windows)]
        let gpu = matches!(&render, Renderer::Native(_));
        #[cfg(not(windows))]
        let gpu = false;
        let mut loaded = false;
        let mut last_sample = None;
        let mut redraw = true;
        let waker = std::task::Waker::from(Arc::new(WorkerWake(std::thread::current())));
        let mut context = std::task::Context::from_waker(&waker);
        loop {
            #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
            anyhow::ensure!(mpv.alive(), "viewport decoder stopped");
            if self.rx.has_changed().is_err() {
                return Ok(());
            }
            let next = self.rx.borrow_and_update().clone();
            if next.retry != retry {
                return Ok(());
            }
            if active.volume != next.volume {
                mpv.set_property("volume", f64::from(next.volume.unwrap_or(100)))?;
            }
            if active.audible != next.audible {
                mpv.set_property("mute", !next.audible)?;
            }
            if active.paused != next.paused {
                mpv.set_property("pause", next.paused)?;
            }
            if loaded {
                if active.seek != next.seek
                    && let Some((_, ms)) = next.seek
                {
                    let target = (ms as f64 / 1000. + next.seek_offset as f64).max(0.);
                    mpv.command("seek", &[&target.to_string(), "absolute+exact"])?;
                } else {
                    let delta = next.seek_offset - applied_offset;
                    if delta != 0 && mpv.get_property::<bool>("seekable").unwrap_or(false) {
                        mpv.command("seek", &[&delta.to_string(), "relative+exact"])?;
                    }
                }
                applied_offset = next.seek_offset;
            }
            redraw |= next.size != active.size;
            active = next;
            if !loaded && resume == 0 {
                active.seek = None;
            }
            if !redraw {
                if updates.poll_recv(&mut context).is_ready() {
                    redraw = true;
                } else {
                    let mut changed = std::pin::pin!(self.rx.changed());
                    if changed.as_mut().poll(&mut context).is_pending() {
                        std::thread::park_timeout(Duration::from_millis(if loaded {
                            50
                        } else {
                            10
                        }));
                    }
                }
            }
            match mpv.wait_event(0.) {
                Some(Ok(Event::VideoReconfig)) if !gpu => rotation.sync(&mpv)?,
                Some(Ok(Event::FileLoaded)) => {
                    if !gpu {
                        rotation.sync(&mpv)?;
                    }
                    loaded = true;
                    if resume > 0 {
                        if !mpv.get_property::<bool>("seekable").unwrap_or(false) {
                            resume = 0;
                        }
                        if resume > 0 {
                            mpv.command(
                                "seek",
                                &[&(resume as f64 / 1000.).to_string(), "absolute+exact"],
                            )?;
                            resume = 0;
                        }
                    }
                    redraw = true;
                }
                Some(Ok(Event::EndFile(reason)))
                    if reason == libmpv2_sys::mpv_end_file_reason_MPV_END_FILE_REASON_EOF =>
                {
                    return Ok(());
                }
                Some(Ok(Event::EndFile(_) | Event::Shutdown)) | Some(Err(_)) => {
                    self.output.lock().unwrap().stats.decode_error = loaded && !self.network;
                    anyhow::bail!("source unavailable")
                }
                _ => {}
            }
            redraw |= updates.try_recv().is_ok();
            let (w, h) = active.size;
            if redraw {
                redraw = false;
                match &mut render {
                    #[cfg(windows)]
                    Renderer::Native(native) => {
                        let presented = native.draw(active.size).inspect_err(|e| {
                            eprintln!("Viewport presentation failed, using software: {e:#}");
                            self.device_failed = true;
                        })?;
                        if presented {
                            submitted += 1;
                            // Production does not lock the UI snapshot per frame.
                            if !attached || cfg!(test) {
                                let mut out = self.output.lock().unwrap();
                                #[cfg(test)]
                                {
                                    out.drawn += 1;
                                    out.bright = native.bright;
                                }
                                if !attached {
                                    out.chain = Some(native.chain());
                                    attached = true;
                                    let _ = self.wake.try_send(());
                                }
                            }
                        }
                    }
                    Renderer::Software(sw) => {
                        if let Some(bytes) = sw.draw(w, h)? {
                            if let Some(buffer) = RgbaImage::from_raw(w, h, bytes) {
                                let frame = Arc::new(RenderImage::new([Frame::new(buffer)]));
                                self.output.lock().unwrap().image = Some(frame);
                                let _ = self.wake.try_send(());
                            }
                            submitted += 1;
                            sw.report_swap();
                            #[cfg(all(test, windows))]
                            {
                                self.output.lock().unwrap().drawn += 1;
                            }
                        }
                    }
                }
            }
            if loaded
                && last_sample.is_none_or(|at: Instant| at.elapsed() >= Duration::from_millis(500))
            {
                #[cfg(all(test, windows))]
                if last_sample.is_some() && self.output.lock().unwrap().session.position_ms == 0 {
                    eprintln!(
                        "viewport hwdec={:?} size={w}x{h}",
                        mpv.get_property::<String>("hwdec-current")
                    );
                }
                last_sample = Some(Instant::now());
                let seconds = |name| (mpv.get_property::<f64>(name).unwrap_or(0.) * 1000.) as u64;
                let state = if mpv.get_property::<bool>("eof-reached").unwrap_or(false) {
                    VideoState::Ended
                } else if active.paused {
                    VideoState::Paused
                } else {
                    VideoState::Playing
                };
                let id = self.output.lock().unwrap().session.id;
                let sample = VideoSession {
                    id,
                    state,
                    audible: active.audible,
                    position_ms: seconds("time-pos"),
                    buffered_ms: seconds("demuxer-cache-duration"),
                    width: mpv.get_property::<i64>("width").unwrap_or(0) as u32,
                    height: mpv.get_property::<i64>("height").unwrap_or(0) as u32,
                    fps: mpv
                        .get_property::<f64>("container-fps")
                        .unwrap_or(0.)
                        .round() as u32,
                    bitrate: mpv.get_property::<f64>("video-bitrate").unwrap_or(0.) as u64,
                };
                if period.elapsed() >= Duration::from_secs(1) {
                    rate = f64::from(submitted) / period.elapsed().as_secs_f64();
                    submitted = 0;
                    period = Instant::now();
                }
                let decoder = mpv
                    .get_property::<String>("hwdec-current")
                    .unwrap_or_default();
                let stats = Stats {
                    decoder: if decoder == "no" || decoder.is_empty() {
                        "CPU".into()
                    } else {
                        decoder.to_uppercase()
                    },
                    gpu,
                    submitted: if state == VideoState::Playing {
                        rate
                    } else {
                        0.
                    },
                    drops: mpv.get_property::<i64>("frame-drop-count").unwrap_or(0)
                        + mpv
                            .get_property::<i64>("decoder-frame-drop-count")
                            .unwrap_or(0),
                    decode_error: false,
                };
                let mut out = self.output.lock().unwrap();
                out.stats = stats;
                let changed = out.session.state != state;
                out.session = sample;
                if changed || (state == VideoState::Playing && active.size != (0, 0)) {
                    let _ = self.wake.try_send(());
                }
            }
        }
    }
}
