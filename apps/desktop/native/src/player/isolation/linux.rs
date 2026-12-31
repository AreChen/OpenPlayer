//! The desktop owns the display. A local media worker only needs a decoder,
//! an audio endpoint and bounded, host-sized video surfaces.
use anyhow::{Context, Result, ensure};
use openplayer_backend_mpv::{
    Mpv,
    isolated::{Message, Server, VulkanDecoder},
};
use openplayer_isolation::{Pipe, Role, Signal, Subscription, Worker};
use openplayer_renderer::SoftwareRenderer as Direct;
use openplayer_renderer::vulkan::{DeviceId, Renderer as Vulkan};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{Read, Write},
    os::{
        fd::{AsFd, BorrowedFd, FromRawFd},
        unix::net::UnixStream,
    },
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::sync::mpsc::{self, Receiver};

#[path = "linux/adapter.rs"]
mod adapter;
#[path = "linux/vulkan.rs"]
mod vulkan;

#[derive(Serialize, Deserialize)]
enum Start {
    Playback(usize, usize),
    Vulkan(usize, usize, Preference),
    Viewport(usize, usize),
    #[cfg(test)]
    Headless,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
enum Preference {
    Automatic,
    VaApi,
    VulkanVideo,
    Explicit(adapter::Selection),
}

fn preference(
    value: Option<&str>,
    uuid: Option<&str>,
    detect: impl FnOnce() -> bool,
) -> Option<Preference> {
    match value {
        Some("vulkan") => Some(Preference::VaApi),
        Some("vulkan-video") => Some(Preference::VulkanVideo),
        Some("vulkan-amd") => {
            adapter::Selection::new(adapter::Vendor::Amd, uuid).map(Preference::Explicit)
        }
        Some("vulkan-intel") => {
            adapter::Selection::new(adapter::Vendor::Intel, uuid).map(Preference::Explicit)
        }
        Some("vulkan-nvidia") => {
            adapter::Selection::new(adapter::Vendor::Nvidia, uuid).map(Preference::Explicit)
        }
        None if detect() => Some(Preference::Automatic),
        _ => None,
    }
}

fn bundled_amd_renderer() -> bool {
    // The deb and plugin viewports must never probe the private AppImage API.
    // Avoid loading another GPU stack on hybrid systems. The worker checks
    // the actual driver before accepting the automatic path.
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    if !exe
        .parent()
        .is_some_and(|bin| bin.join("../lib/openplayer-vulkan-v1").is_file())
    {
        return false;
    }
    let Ok(entries) = std::fs::read_dir("/sys/class/drm") else {
        return false;
    };
    let mut nodes = entries
        .flatten()
        .filter(|e| e.file_name().as_encoded_bytes().starts_with(b"renderD"));
    let Some(node) = nodes.next() else {
        return false;
    };
    nodes.next().is_none()
        && std::fs::read_to_string(node.path().join("device/vendor"))
            .is_ok_and(|v| v.trim() == "0x1002")
}

#[derive(Debug, PartialEq)]
struct Draw {
    width: u32,
    height: u32,
    surface: Option<usize>,
    slot: Option<u8>,
}

pub(in crate::player) fn start() -> Result<Arc<Mpv>> {
    let worker = Arc::new(Worker::start(Role::Playback, cfg!(test))?);
    Ok(Arc::new(Mpv::remote(worker)))
}

pub(in crate::player) enum SoftwareRenderer {
    Local(Direct),
    Remote {
        worker: Arc<Worker>,
        _updates: Subscription,
        render: UnixStream,
        surface: Option<(File, usize)>,
        vulkan: Option<DeviceId>,
    },
}

impl SoftwareRenderer {
    pub(in crate::player) fn new(mpv: Arc<Mpv>) -> Result<(Self, Receiver<()>)> {
        if let Some(worker) = mpv.worker() {
            let init = |signal, channel| match preference(
                std::env::var("OPENPLAYER_LINUX_VIDEO").ok().as_deref(),
                std::env::var_os("OPENPLAYER_LINUX_VULKAN_UUID")
                    .as_deref()
                    .map(|s| s.to_str().unwrap_or_default()),
                bundled_amd_renderer,
            ) {
                Some(mode) => Start::Vulkan(signal, channel, mode),
                None => Start::Playback(signal, channel),
            };
            return Self::connect(worker, init).context(crate::player::video::WorkerUnavailable);
        }
        let (render, updates) = Direct::new(mpv)?;
        Ok((Self::Local(render), updates))
    }

    pub(in crate::player) fn isolated() -> Result<(Arc<Mpv>, Self, Receiver<()>)> {
        let worker = Arc::new(Worker::start(Role::Playback, cfg!(test))?);
        let (render, updates) = Self::connect(worker.clone(), Start::Viewport)?;
        Ok((Arc::new(Mpv::remote(worker)), render, updates))
    }

    fn connect(
        worker: Arc<Worker>,
        init: fn(usize, usize) -> Start,
    ) -> Result<(Self, Receiver<()>)> {
        let (tx, rx) = mpsc::channel(1);
        let (notice, handle) = Subscription::new(&worker.process, move || {
            let _ = tx.try_send(());
        })?;
        // mpv can wait for a frame while answering a synchronous property
        // request. Never put that frame behind the same control pipe lock.
        let (render, peer) = UnixStream::pair()?;
        let timeout = Some(Duration::from_secs(5));
        render.set_write_timeout(timeout)?;
        render.set_read_timeout(timeout)?;
        let ticket = worker.process.duplicate_fd(peer.as_fd())?;
        let startup = init(handle, ticket);
        let vulkan = worker.request::<Option<DeviceId>>(&startup)?;
        if matches!(startup, Start::Vulkan(..)) && vulkan.is_none() {
            eprintln!("OpenPlayer: Vulkan render API unavailable, using software video");
        }
        Ok((
            Self::Remote {
                worker,
                _updates: notice,
                render,
                surface: None,
                vulkan,
            },
            rx,
        ))
    }

    pub(in crate::player) fn device_id(&self) -> Option<DeviceId> {
        match self {
            Self::Remote { vulkan, .. } => *vulkan,
            Self::Local(_) => None,
        }
    }

    pub(in crate::player) fn draw_shared(
        &mut self,
        width: u32,
        height: u32,
        slot: u8,
        fd: Option<BorrowedFd<'_>>,
    ) -> Result<SharedResult> {
        let Self::Remote {
            worker,
            render,
            vulkan: Some(_),
            ..
        } = self
        else {
            return Ok(SharedResult::Unsupported);
        };
        let request = Draw {
            width,
            height,
            surface: fd.map(|fd| worker.process.duplicate_fd(fd)).transpose()?,
            slot: Some(slot),
        };
        exchange(render, &request).inspect_err(|_| worker.process.terminate())
    }

    pub(in crate::player) fn draw(&mut self, width: u32, height: u32) -> Result<Option<Vec<u8>>> {
        match self {
            Self::Local(renderer) => renderer.draw(width, height),
            Self::Remote {
                worker,
                surface,
                render,
                ..
            } => {
                ensure!(
                    width <= 16384 && height <= 16384 && width * height <= 128 * 1024 * 1024,
                    "video surface too large"
                );
                let size = (width * height * 4) as usize;
                let mut request = Draw {
                    width,
                    height,
                    surface: None,
                    slot: None,
                };
                if size > 0
                    && surface
                        .as_ref()
                        .is_none_or(|(_, capacity)| *capacity < size)
                {
                    // Reuse across smaller sizes. Only grant a new fd on growth.
                    let file = surface_file(size)?;
                    request.surface = Some(worker.process.duplicate_fd(file.as_fd())?);
                    *surface = Some((file, size));
                }
                let frame =
                    request_frame(render, &request).inspect_err(|_| worker.process.terminate())?;
                if !frame {
                    return Ok(None);
                }
                ensure!(size > 0, "unexpected empty video frame");
                let (file, _) = surface.as_ref().context("missing video surface")?;
                Ok(Some(openplayer_isolation::read_surface(file, size)?))
            }
        }
    }

    pub(in crate::player) fn report_swap(&self) {
        if let Self::Local(render) = self {
            render.report_swap();
        }
    }
}

// The host sends one fixed-size request at a time. Zero is never a valid
// descriptor ticket. Pixels stay in the shared buffer. A closed stream wakes
// the host immediately, including when the renderer fails mid-request.
impl Draw {
    const LEN: usize = 17;

    fn packet(&self) -> [u8; Self::LEN] {
        let mut data = [0; Self::LEN];
        data[..4].copy_from_slice(&self.width.to_le_bytes());
        data[4..8].copy_from_slice(&self.height.to_le_bytes());
        data[8..16].copy_from_slice(&(self.surface.unwrap_or_default() as u64).to_le_bytes());
        data[16] = self.slot.unwrap_or(u8::MAX);
        data
    }

    fn receive(socket: &mut UnixStream) -> Result<Option<Self>> {
        let mut data = [0; Self::LEN];
        // Closing the player disconnects the channel between requests.
        let n = socket.read(&mut data)?;
        if n == 0 {
            return Ok(None);
        }
        socket.read_exact(&mut data[n..])?;
        Self::decode(data).map(Some)
    }

    fn decode(data: [u8; Self::LEN]) -> Result<Self> {
        let ticket = usize::try_from(u64::from_le_bytes(data[8..16].try_into()?))?;
        ensure!(matches!(data[16], 0 | 1 | u8::MAX), "invalid render target");
        Ok(Self {
            width: u32::from_le_bytes(data[..4].try_into()?),
            height: u32::from_le_bytes(data[4..8].try_into()?),
            surface: (ticket != 0).then_some(ticket),
            slot: (data[16] != u8::MAX).then_some(data[16]),
        })
    }
}

pub(in crate::player) enum SharedResult {
    Pending,
    Ready,
    Unsupported,
}

fn exchange(render: &mut UnixStream, request: &Draw) -> Result<SharedResult> {
    render.write_all(&request.packet())?;
    let mut reply = [0];
    render.read_exact(&mut reply)?;
    match reply[0] {
        0 => Ok(SharedResult::Pending),
        1 => Ok(SharedResult::Ready),
        3 if request.slot.is_some() => Ok(SharedResult::Unsupported),
        _ => anyhow::bail!("invalid draw response"),
    }
}

fn request_frame(render: &mut UnixStream, request: &Draw) -> Result<bool> {
    Ok(matches!(exchange(render, request)?, SharedResult::Ready))
}

fn surface_file(bytes: usize) -> Result<File> {
    // SAFETY: fixed NUL-terminated name. Own the newly created fd exactly once.
    let fd = unsafe {
        libc::memfd_create(
            c"openplayer-frame".as_ptr(),
            libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING,
        )
    };
    if fd < 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let file = unsafe { File::from_raw_fd(fd) };
    file.set_len(bytes as u64)?;
    let seals = libc::F_SEAL_SHRINK | libc::F_SEAL_GROW | libc::F_SEAL_SEAL;
    // SAFETY: fd is live and F_ADD_SEALS takes a bitmask.
    if unsafe { libc::fcntl(fd, libc::F_ADD_SEALS, seals) } < 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(file)
}

pub(super) fn serve(io: &mut Pipe) -> Result<()> {
    let startup = io.recv()?;
    let preference = match startup {
        Start::Vulkan(_, _, mode) => Some(mode),
        _ => None,
    };
    let (handle, channel, mpv, main) = match startup {
        Start::Playback(handle, channel) | Start::Vulkan(handle, channel, _) => (
            handle,
            channel,
            openplayer_backend_mpv::create_local_worker(false)?,
            true,
        ),
        Start::Viewport(handle, channel) => {
            let mpv = openplayer_backend_mpv::create_viewport(false)?;
            mpv.set_property("video-rotate", "no")?;
            (handle, channel, mpv, false)
        }
        #[cfg(test)]
        Start::Headless => return serve_headless(io),
    };
    let signal = Signal::receive(handle)?;
    let mpv = Arc::new(mpv);
    if preference.is_some() {
        // Keep high precision luma scaling. Bilinear chroma matches the
        // chroma filter used by the existing UHD bicublin software path.
        let _ = mpv.set_property("cscale", "bilinear");
    }
    let mut server = Server::new(mpv.clone())?;
    // Keep synchronous mpv property changes off the render thread. It must
    // still be able to acknowledge a frame while a control request blocks.
    let size = Arc::new(AtomicU64::new(0));
    let render_size = size.clone();
    let render_mpv = mpv.clone();
    let socket = UnixStream::from(openplayer_isolation::receive_fd(channel)?);
    let (ready, started) = std::sync::mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("mpv-render".into())
        .spawn(move || {
            if let Err(err) =
                serve_render(socket, render_mpv, signal, ready, render_size, preference)
            {
                eprintln!("Media render worker stopped: {err:#}");
            }
        })?;
    let vulkan = started.recv().context("initialize media renderer")?;
    if vulkan.is_some() {
        // mpv configures hardware frame threading separately from software
        // decoding. Limit pictures in flight before loading the first stream,
        // without reducing the codec's reference-frame requirements.
        let _ = mpv.set_property("hwdec-threads", 2_i64);
    }
    io.send(&vulkan)?;
    let decoder = match preference {
        Some(Preference::VulkanVideo) => VulkanDecoder::Native,
        Some(Preference::Explicit(selection)) => selection.decoder(),
        _ => VulkanDecoder::VaApi,
    };
    let mut scaler = super::scaler::PlaybackScaler::default();
    while let Ok(Message::Control(request)) = io.recv::<Message<()>>() {
        if vulkan.is_some() {
            server.dispatch(request.with_vulkan_decode(decoder), io)?;
        } else if main {
            let packed = size.load(Ordering::Relaxed);
            scaler.resize(&mpv, ((packed >> 32) as u32, packed as u32));
            let events = server.dispatch_with_events(request, io)?;
            scaler.observe(&mpv, &events);
        } else {
            server.dispatch(request, io)?;
        }
    }
    Ok(())
}

fn serve_render(
    mut socket: UnixStream,
    mpv: Arc<Mpv>,
    signal: Signal,
    ready: std::sync::mpsc::SyncSender<Option<DeviceId>>,
    size: Arc<AtomicU64>,
    preference: Option<Preference>,
) -> Result<()> {
    if let Some(mode) = preference {
        let setup = match mode {
            Preference::Explicit(selection) => selection.open(mpv.clone()),
            _ => Vulkan::new(mpv.clone(), mode == Preference::Automatic),
        };
        match setup {
            Ok((gpu, updates)) => return vulkan::serve(socket, gpu, updates, signal, ready),
            Err(err) => eprintln!("OpenPlayer: could not initialize Vulkan renderer: {err:#}"),
        }
    }
    let (mut render, mut updates) = Direct::new(mpv)?;
    std::thread::Builder::new()
        .name("render-notify".into())
        .spawn(move || {
            while updates.blocking_recv().is_some() {
                signal.wake();
            }
        })?;
    let mut output = None;
    ready.send(None)?;
    while let Some(Draw {
        width,
        height,
        surface,
        slot,
    }) = Draw::receive(&mut socket)?
    {
        // Both dimensions are a single value. No frame data is protected by it.
        size.store(
            (u64::from(width) << 32) | u64::from(height),
            Ordering::Relaxed,
        );
        ensure!(slot.is_none(), "unexpected DMA-BUF");
        let frame = render.draw_into(width, height, surface_pixels(&mut output, surface)?)?;
        if frame {
            render.report_swap();
        }
        socket.write_all(&[u8::from(frame)])?;
    }
    Ok(())
}

fn surface_pixels(
    output: &mut Option<memmap2::MmapMut>,
    surface: Option<usize>,
) -> Result<&mut [u8]> {
    if let Some(ticket) = surface {
        let file = File::from(openplayer_isolation::receive_fd(ticket)?);
        // SAFETY: the broker seals the size and only reads its own copy
        // after our acknowledgement. This thread is the sole writer.
        *output = Some(unsafe { memmap2::MmapMut::map_mut(&file)? });
    }
    Ok(output.as_deref_mut().unwrap_or_default())
}

#[cfg(test)]
pub(in crate::player) fn headless_worker() -> Result<(Mpv, Arc<Worker>)> {
    let worker = Arc::new(Worker::start(Role::Playback, true)?);
    worker.request::<()>(&Start::Headless)?;
    Ok((Mpv::remote(worker.clone()), worker))
}

#[cfg(test)]
pub(in crate::player) fn headless() -> Result<Mpv> {
    Ok(headless_worker()?.0)
}

#[cfg(test)]
fn serve_headless(io: &mut Pipe) -> Result<()> {
    let mpv = Mpv::with_initializer(|init| {
        init.set_option("vo", "null")?;
        init.set_option("ao", "null")?;
        init.set_option("sub-auto", "no")?;
        init.set_option("keep-open", true)
    })?;
    let mut server = Server::new(Arc::new(mpv))?;
    io.send(&())?;
    while let Ok(Message::Control(request)) = io.recv::<Message<()>>() {
        server.dispatch(request, io)?;
    }
    Ok(())
}

// Run each mode in a fresh test process. The full-access comparison still
// uses the worker and shared surface. Direct is an in-process reference.
#[cfg(test)]
#[test]
#[ignore = "requires a locally generated silent clip and a Linux desktop"]
fn measure_linux_playback() -> Result<()> {
    use std::time::Instant;
    let clip = std::env::var("OPENPLAYER_CLIP_SOURCE")?;
    let mode = std::env::var("OPENPLAYER_BENCH_MODE").unwrap_or_else(|_| "sandbox".into());
    let width: u32 = std::env::var("OPENPLAYER_BENCH_WIDTH")
        .unwrap_or_else(|_| "1920".into())
        .parse()?;
    ensure!((64..=3840).contains(&width), "invalid output size");
    let height = width * 9 / 16;
    let started = Instant::now();
    let mpv = match mode.as_str() {
        "sandbox" => {
            ensure!(
                std::env::var("OPENPLAYER_TEST_BWRAP").as_deref() == Ok("1"),
                "set OPENPLAYER_TEST_BWRAP=1"
            );
            start()?
        }
        "full" => {
            openplayer_isolation::configure_access(openplayer_isolation::AccessMode::FullAccess)?;
            start()?
        }
        "direct" => Arc::new(openplayer_backend_mpv::create_local_worker(false)?),
        _ => anyhow::bail!("expected sandbox, full or direct"),
    };
    let (mut renderer, mut updates) = SoftwareRenderer::new(mpv.clone())?;
    let init_time = started.elapsed();
    mpv.set_property("hwdec", openplayer_backend_mpv::AUTO_HWDEC)?;
    mpv.set_property("mute", true)?;
    openplayer_backend_mpv::loadfile(&mpv, &openplayer_media::Media::local(clip), 0.)?;
    let mut times = Vec::new();
    let mut costs = Vec::new();
    let mut first = None;
    let mut startup_drops = None;
    let mut next_poll = Duration::ZERO;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()?;
    while started.elapsed() < Duration::from_secs(13) {
        runtime
            .block_on(async { tokio::time::timeout(Duration::from_secs(3), updates.recv()).await })?
            .context("render channel closed")?;
        let before = Instant::now();
        if let Some(bytes) = renderer.draw(width, height)? {
            renderer.report_swap();
            ensure!(
                bytes.len() == (width * height * 4) as usize,
                "invalid frame"
            );
            let now = Instant::now();
            // Exercise the controller's event path for track and scaler changes.
            if now.duration_since(started) >= next_poll {
                for _ in 0..48 {
                    if mpv.wait_event(0.).is_none() {
                        break;
                    }
                }
                next_poll = now.duration_since(started) + Duration::from_millis(100);
            }
            let elapsed = now.duration_since(*first.get_or_insert(now)).as_secs_f64();
            if elapsed >= 1.0 {
                if startup_drops.is_none() {
                    startup_drops = Some(mpv.get_property::<i64>("frame-drop-count")?);
                }
                times.push(elapsed);
                costs.push(now.duration_since(before).as_secs_f64() * 1000.);
            }
            if elapsed >= 9.0 {
                break;
            }
        }
    }
    ensure!(
        times.len() > 2 && *times.last().unwrap() >= 9.0,
        "expected at least ten seconds of video"
    );
    let mut gaps: Vec<_> = times.windows(2).map(|v| (v[1] - v[0]) * 1000.).collect();
    gaps.sort_by(f64::total_cmp);
    costs.sort_by(f64::total_cmp);
    let rate = gaps.len() as f64 / (times.last().unwrap() - times[0]);
    let drops = mpv.get_property::<i64>("frame-drop-count")?;
    let hw = mpv
        .get_property::<String>("hwdec-current")
        .unwrap_or_default();
    let position = mpv.get_property::<f64>("time-pos")?;
    ensure!(position > 8., "clock did not advance");
    let state = mpv.get_property::<String>("demuxer-cache-state")?;
    let scaler = mpv.get_property::<String>("sws-scaler")?;
    let startup = startup_drops.context("missing startup sample")?;
    let steady = drops - startup;
    let rendering = if renderer.device_id().is_some() {
        "vulkan"
    } else {
        "sw"
    };
    eprintln!("CACHE {state}");
    eprintln!(
        "LINUX mode={mode} width={width} hw={hw} renderer={rendering} sws={scaler} init_ms={:.2} first_callback_ms={:.2} fps={rate:.2} draw_ms={:.2} p95_ms={:.2} dropped={drops} startup={startup} steady={steady} pos={position:.2}",
        init_time.as_secs_f64() * 1000.,
        first.unwrap().duration_since(started).as_secs_f64() * 1000.,
        costs[costs.len() / 2],
        gaps[gaps.len() * 95 / 100]
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use openplayer_isolation::{AccessMode, access_mode};
    use std::time::{Duration, Instant};

    #[test]
    fn automatic_vulkan_is_package_and_device_specific() {
        assert_eq!(preference(None, None, || false), None);
        assert_eq!(preference(None, None, || true), Some(Preference::Automatic));
        for (key, expected) in [
            ("software", None),
            ("invalid", None),
            ("vulkan", Some(Preference::VaApi)),
            ("vulkan-video", Some(Preference::VulkanVideo)),
        ] {
            assert_eq!(preference(Some(key), None, || unreachable!()), expected);
        }
        for (key, brand) in [
            ("vulkan-amd", adapter::Vendor::Amd),
            ("vulkan-intel", adapter::Vendor::Intel),
            ("vulkan-nvidia", adapter::Vendor::Nvidia),
        ] {
            let selection = adapter::Selection::new(brand, None).unwrap();
            assert_eq!(
                preference(Some(key), None, || unreachable!()),
                Some(Preference::Explicit(selection))
            );
            match brand {
                adapter::Vendor::Amd | adapter::Vendor::Intel => {
                    assert!(matches!(selection.decoder(), VulkanDecoder::VaApi));
                }
                adapter::Vendor::Nvidia => {
                    assert!(matches!(selection.decoder(), VulkanDecoder::Nvdec));
                }
            }
            assert_eq!(preference(Some(key), Some("bad"), || unreachable!()), None);
        }
    }

    #[test]
    fn render_channel_exchanges_sizes_and_rejects_invalid_replies() -> Result<()> {
        let (mut host, mut peer) = UnixStream::pair()?;
        for (byte, surface) in [(0, None), (1, Some(usize::MAX)), (2, None), (3, None)] {
            let request = Draw {
                width: 1440,
                height: 810,
                surface,
                slot: None,
            };
            peer.write_all(&[byte])?;
            let response = request_frame(&mut host, &request);
            assert_eq!(Draw::receive(&mut peer)?, Some(request));
            match byte {
                0 | 1 => assert_eq!(response?, byte == 1),
                _ => assert!(response.is_err()),
            }
        }
        Ok(())
    }

    #[test]
    fn shared_slot_tickets_round_trip_and_import_errors_are_recoverable() -> Result<()> {
        let (mut host, mut peer) = UnixStream::pair()?;
        for slot in [0, 1] {
            for surface in [Some(42), None] {
                let request = Draw {
                    width: 721,
                    height: 405,
                    slot: Some(slot),
                    surface,
                };
                peer.write_all(&[3])?;
                assert!(matches!(
                    exchange(&mut host, &request)?,
                    SharedResult::Unsupported
                ));
                assert_eq!(Draw::receive(&mut peer)?, Some(request));
            }
        }
        let mut invalid = [0; Draw::LEN];
        invalid[16] = 2;
        assert!(Draw::decode(invalid).is_err());
        host.write_all(&invalid[..Draw::LEN - 1])?;
        drop(host);
        assert!(Draw::receive(&mut peer).is_err());
        Ok(())
    }

    #[test]
    fn renderer_exit_mid_request_reports_eof_without_waiting_for_timeout() -> Result<()> {
        let (mut host, mut peer) = UnixStream::pair()?;
        host.set_read_timeout(Some(Duration::from_secs(2)))?;
        let renderer = std::thread::spawn(move || Draw::receive(&mut peer));
        let request = Draw {
            width: 640,
            height: 360,
            surface: None,
            slot: None,
        };
        let error = request_frame(&mut host, &request).unwrap_err();
        assert_eq!(renderer.join().unwrap()?, Some(request));
        assert_eq!(
            error.downcast::<std::io::Error>()?.kind(),
            std::io::ErrorKind::UnexpectedEof
        );
        Ok(())
    }

    fn center_blue(frame: &[u8], width: u32, height: u32) -> u8 {
        assert_eq!(frame.len(), (width * height * 4) as usize);
        let center = ((height / 2 * width + width / 2) * 4) as usize;
        assert_eq!(frame[center + 3], 255);
        frame[center]
    }

    #[test]
    fn playback_scaler_follows_render_socket_and_track_changes() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mpv = start()?;
        let (mut renderer, mut updates) = SoftwareRenderer::new(mpv.clone())?;
        mpv.set_property("pause", true)?;
        for (fps, expected) in [(60, "bicublin"), (30, "lanczos")] {
            let path = dir.path().join(format!("test-{fps}.y4m"));
            let mut data =
                format!("YUV4MPEG2 W3840 H2160 F{fps}:1 Ip A1:1 C420jpeg\nFRAME\n").into_bytes();
            data.resize(data.len() + 3840 * 2160 * 3 / 2, 128);
            std::fs::write(&path, data)?;
            mpv.command("loadfile", &[path.to_str().unwrap()])?;
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                if updates.try_recv().is_ok() {
                    renderer.draw(640, 360)?;
                }
                if let Some(event) = mpv.wait_event(0.)
                    && matches!(event?, libmpv2::events::Event::PlaybackRestart)
                {
                    break;
                }
                ensure!(Instant::now() < deadline, "playback did not restart");
                std::thread::sleep(Duration::from_millis(3));
            }
            for (w, h, scaler) in [
                (640, 360, expected),
                (3840, 1080, "lanczos"),
                (721, 405, expected),
            ] {
                renderer.draw(w, h)?;
                assert_eq!(mpv.get_property::<String>("sws-scaler")?, scaler);
                assert!(mpv.get_property::<bool>("sws-fast")?);
            }
        }
        Ok(())
    }

    fn wait_for_frame(
        renderer: &mut SoftwareRenderer,
        updates: &mut Receiver<()>,
        expected: std::ops::RangeInclusive<u8>,
    ) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut last = None;
        while Instant::now() < deadline {
            if updates.try_recv().is_ok()
                && let Some(frame) = renderer.draw(64, 48)?
            {
                let blue = center_blue(&frame, 64, 48);
                if expected.contains(&blue) {
                    return Ok(());
                }
                last = Some(blue);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        anyhow::bail!("timed out waiting for a frame in {expected:?}, last sample {last:?}")
    }

    // An SPS change must be able to grow the session again. A correctly
    // sized player window alone cannot prove the new pictures were decoded.
    #[test]
    #[ignore = "requires the requested hardware decoder for H.264 and HEVC, bubblewrap, libx264 and 10-bit libx265"]
    fn vulkan_video_renegotiates_coded_size() -> Result<()> {
        ensure!(std::env::var("OPENPLAYER_TEST_BWRAP").as_deref() == Ok("1"));
        let decoder = match std::env::var("OPENPLAYER_LINUX_VIDEO")?.as_str() {
            "vulkan-video" => "vulkan",
            "vulkan-amd" | "vulkan-intel" => "vaapi",
            "vulkan-nvidia" => "nvdec",
            _ => anyhow::bail!("explicit Vulkan video decoder required"),
        };
        assert_eq!(access_mode(), AccessMode::Sandbox);
        let dir = tempfile::tempdir()?;
        let segments = [
            ("640x360", "blue"),
            ("1920x1080", "red"),
            ("720x1280", "blue"),
            ("3840x2160", "red"),
            ("854x480", "blue"),
        ];
        for encoder in ["libx264", "libx265"] {
            let path = dir.path().join(format!("{encoder}.ts"));
            let video = std::fs::File::create(&path)?;
            for (i, (size, color)) in segments.iter().enumerate() {
                let mut cmd = std::process::Command::new("ffmpeg");
                cmd.args(["-nostdin", "-v", "error", "-f", "lavfi", "-i"])
                    .arg(format!("color=c={color}:s={size}:r=30:d=1"))
                    .args(["-c:v", encoder, "-preset", "ultrafast", "-bf", "0"]);
                if encoder == "libx265" {
                    cmd.args([
                        "-pix_fmt",
                        "yuv420p10le",
                        "-x265-params",
                        "pools=4:log-level=error",
                    ]);
                }
                let status = cmd
                    .args(["-muxdelay", "0", "-output_ts_offset", &i.to_string()])
                    .args(["-f", "mpegts", "pipe:1"])
                    .stdout(video.try_clone()?)
                    .status()?;
                ensure!(status.success(), "generating {encoder} {size}");
            }
            drop(video);
            let mpv = start()?;
            let (mut renderer, mut updates) = SoftwareRenderer::new(mpv.clone())?;
            ensure!(renderer.device_id().is_some(), "missing Vulkan renderer");
            assert_eq!(mpv.get_property::<i64>("hwdec-threads")?, 2);
            mpv.set_property("hwdec", openplayer_backend_mpv::AUTO_HWDEC)?;
            mpv.command("loadfile", &[path.to_str().context("non-UTF8 test path")?])?;
            for (size, color) in segments {
                let blue = if color == "blue" { 190..=255 } else { 0..=60 };
                wait_for_frame(&mut renderer, &mut updates, blue)?;
                assert_eq!(
                    mpv.get_property::<String>("hwdec-current")?,
                    decoder,
                    "{encoder} {size}"
                );
            }
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires OPENPLAYER_TEST_BWRAP=1, bubblewrap and user namespaces"]
    fn sandboxed_playback_resizes_and_seeks_while_paused() -> Result<()> {
        ensure!(
            std::env::var_os("OPENPLAYER_TEST_BWRAP").as_deref() == Some(std::ffi::OsStr::new("1")),
            "set OPENPLAYER_TEST_BWRAP=1 to exercise the real sandbox"
        );
        assert_eq!(access_mode(), AccessMode::Sandbox);
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("授权 video.y4m");
        let mut video = b"YUV4MPEG2 W64 H48 F10:1 Ip A1:1 C420jpeg\n".to_vec();
        for i in 0..40 {
            video.extend_from_slice(b"FRAME\n");
            video.extend([if i < 20 { 200 } else { 64 }; 64 * 48]);
            video.extend([128; 64 * 48 / 2]);
        }
        std::fs::write(&path, video)?;

        let mpv = start()?;
        assert!(mpv.isolated());
        let (mut renderer, mut updates) = SoftwareRenderer::new(mpv.clone())?;
        mpv.set_property("pause", true)?;
        mpv.command(
            "loadfile",
            &[path.to_str().context("non-UTF8 test path")?, "replace"],
        )?;
        // The broker granted an open fd. No later operation needs the host path.
        std::fs::remove_file(&path)?;
        wait_for_frame(&mut renderer, &mut updates, 160..=255)?;

        // A blocking control transaction must not keep the render thread
        // from acknowledging a frame. The watchdog bounds a regression.
        let worker = mpv.worker().context("missing isolated worker")?;
        let (locked, ready) = std::sync::mpsc::channel();
        let (done, wait) = std::sync::mpsc::channel();
        let control = std::thread::spawn(move || {
            worker.with_pipe(Duration::from_secs(5), |_| {
                locked.send(())?;
                wait.recv_timeout(Duration::from_secs(3))?;
                Ok(())
            })
        });
        ready.recv_timeout(Duration::from_secs(5))?;
        let frame = renderer
            .draw(320, 240)?
            .context("missing concurrent frame")?;
        done.send(())?;
        control.join().unwrap()?;
        assert!(center_blue(&frame, 320, 240) >= 160);

        if renderer.device_id().is_some() {
            // Model an unavailable shared slot. With no further playback
            // tick, the same size must still redraw into the existing memfd.
            assert!(matches!(
                renderer.draw_shared(320, 240, 0, None)?,
                SharedResult::Unsupported
            ));
            let retry = renderer
                .draw(320, 240)?
                .context("no paused frame after DMA-BUF fallback")?;
            assert_eq!(retry.len(), frame.len());
            assert!(center_blue(&retry, 320, 240) >= 160);
        }

        // No playback tick is needed to redraw at a new size. Exercise both
        // larger surface grants and smaller views of a previously granted fd.
        for (width, height) in [(328, 246), (128, 96), (513, 385), (512, 384), (64, 48)] {
            let frame = renderer
                .draw(width, height)?
                .context("missing resized frame")?;
            assert_eq!(frame.len(), (width * height * 4) as usize);
            assert!(frame.as_chunks::<4>().0.iter().all(|px| px[3] == 255));
            assert!(center_blue(&frame, width, height) >= 160);
        }
        assert!(mpv.get_property::<bool>("pause")?);
        mpv.command("seek", &["2.5", "absolute+exact"])?;
        wait_for_frame(&mut renderer, &mut updates, 24..=100)?;
        assert!(mpv.get_property::<bool>("pause")?);
        if renderer.device_id().is_some() {
            // No draw loop services the receiver here. Advanced control
            // must still process a synchronous screenshot while paused.
            let saved = crate::player::capture::Screenshot { subtitles: false }.save(
                &mpv,
                path.to_str().unwrap(),
                temp.path(),
                openplayer_plugin_sdk::ImageFormat::Png,
            )?;
            assert_eq!(image::image_dimensions(saved)?, (64, 48));
        }
        Ok(())
    }
}
