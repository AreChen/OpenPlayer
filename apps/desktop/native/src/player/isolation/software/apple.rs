//! Apple Silicon, isolated primary playback only. Reserve two slots for
//! the producer and its mailbox, even if a paused or hidden window holds frames.
use super::*;
use anyhow::Context;
use objc2_core_foundation::CFRetained;
use objc2_core_video::CVPixelBuffer;
use openplayer_renderer::cgl::Renderer;
use std::time::Instant;
use std::{
    ffi::{CString, c_char, c_void},
    ptr::NonNull,
    sync::{Mutex, mpsc as sync},
};
use tokio::sync::watch;

type Size = (u32, u32);
const PROBE: Size = (256, 128);
const MAX_PIXELS: u32 = 36 * 1024 * 1024 / 4;
const SETTLE: Duration = Duration::from_millis(140);
const SLOTS: u32 = 6;
// One outstanding transaction, one pending frame and one writer.
const MAX_LEASES: u32 = SLOTS - 3;
const LOCAL: u32 = SLOTS;

unsafe extern "C" {
    fn op_pool_create(name: *const c_char, w: u32, h: u32) -> *mut c_void;
    fn op_pool_retire(pool: *mut c_void);
    fn op_pool_release(pool: *mut c_void);
    fn op_pool_offer(pool: *mut c_void, pid: i32) -> bool;
    fn op_pool_busy(pool: *mut c_void) -> u32;
    fn op_pool_frame(pool: *mut c_void, slot: u32, w: u32, h: u32) -> *mut CVPixelBuffer;
    fn op_pool_copy(pool: *mut c_void, slot: u32, w: u32, h: u32, dst: *mut u8) -> bool;
    fn op_gl_join(name: *const c_char, w: u32, h: u32) -> *mut c_void;
    fn op_gl_replace(pool: *mut c_void, name: *const c_char, w: u32, h: u32) -> *mut c_void;
    fn op_gl_proc(ctx: *mut c_void, name: *const c_char) -> *mut c_void;
    fn op_gl_target(pool: *mut c_void, slot: u32, w: u32, h: u32) -> u32;
    fn op_gl_finish(pool: *mut c_void, slot: u32, w: u32, h: u32, pixels: *mut u8) -> bool;
}

struct Pool(NonNull<c_void>);
impl Drop for Pool {
    fn drop(&mut self) {
        // Both constructors return one retained reference. Worker pools
        // never leave the CGL thread, including on initialization failure.
        unsafe { op_pool_release(self.0.as_ptr()) }
    }
}

pub(in crate::player) struct Host {
    pool: Pool,
    capacity: Size,
    previous: Option<Pool>,
    requested: Size,
    retry: Option<Instant>,
    cooldown: Option<Instant>,
    changed: Option<Instant>,
    sampling: bool,
    presented: bool,
    retired: bool,
    #[cfg(test)]
    pub(super) shared_frames: usize,
    #[cfg(test)]
    pub(super) fail_next: bool,
    #[cfg(test)]
    reject_next: bool,
}

fn bytes((w, h): Size) -> Result<usize> {
    ensure!(
        w <= 16384 && h <= 16384 && w * h <= 128 * 1024 * 1024,
        "viewport too large"
    );
    Ok((w * h * 4) as usize)
}

fn fits((w, h): Size, capacity: Size) -> bool {
    w > 0 && h > 0 && w <= capacity.0 && h <= capacity.1
}

fn bucket((w, h): Size) -> Option<Size> {
    if !fits((w, h), (4096, 4096)) {
        return None;
    }
    // Aligned BGRA rows. Prefer resize headroom, tightening only near budget.
    for step in [128, 64] {
        let size = (w.next_multiple_of(step), h.next_multiple_of(step));
        if size.0 * size.1 <= MAX_PIXELS {
            return Some(size);
        }
    }
    None
}

fn create_pool((w, h): Size) -> Option<(Pool, String)> {
    let mut nonce = [0; 16];
    getrandom::fill(&mut nonce).ok()?;
    let name = format!("dev.openplayer.video.{:032x}", u128::from_ne_bytes(nonce));
    let service = CString::new(name.as_str()).ok()?;
    let pool = NonNull::new(unsafe { op_pool_create(service.as_ptr(), w, h) })?;
    Some((Pool(pool), name))
}

fn prepare() -> Option<(Host, String)> {
    if std::env::var("OPENPLAYER_MACOS_VIDEO").as_deref() == Ok("software") {
        return None;
    }
    let (pool, name) = create_pool(PROBE)?;
    Some((
        Host {
            pool,
            capacity: PROBE,
            requested: (0, 0),
            previous: None,
            retry: None,
            cooldown: None,
            changed: None,
            sampling: std::env::var("OPENPLAYER_MACOS_VIDEO").as_deref() != Ok("readback"),
            presented: false,
            retired: false,
            #[cfg(test)]
            shared_frames: 0,
            #[cfg(test)]
            fail_next: false,
            #[cfg(test)]
            reject_next: false,
        },
        name,
    ))
}

pub(super) fn connect(worker: &Worker, handle: usize) -> Result<Option<Host>> {
    let offer = prepare();
    worker.with_pipe(Duration::from_secs(10), |io| {
        io.send(&(handle, true))?;
        io.send(&offer.as_ref().map(|(_, name)| name))?;
        if let Some((host, _)) = offer {
            let ptr = host.pool.0.as_ptr();
            let sent = unsafe { op_pool_offer(ptr, worker.process.id().try_into()?) };
            if io.recv::<bool>()? {
                ensure!(sent, "unsolicited GPU acceptance");
                // The worker completed a 1x1 draw and is waiting for our
                // decision. Test the Metal command queue before loading media.
                let mut probe = [0u8; 4];
                let ready = unsafe { op_pool_copy(ptr, 0, 1, 1, probe.as_mut_ptr()) };
                io.send(&ready)?;
                if ready {
                    eprintln!("OpenPlayer: isolated CGL / IOSurface / Metal ready");
                    return Ok(Some(host));
                }
            }
            eprintln!("OpenPlayer: isolated CGL unavailable, using software");
        }
        io.recv::<()>()?;
        Ok(None)
    })
}

fn validate_reply(size: Size, slot: u32, capacity: Size) -> Result<()> {
    ensure!(
        size.0 > 0 && size.1 > 0 && (slot == LOCAL || (slot < SLOTS && fits(size, capacity))),
        "invalid frame slot"
    );
    Ok(())
}

pub(in crate::player) enum Pixels {
    Memory(Vec<u8>),
    Surface(Surface),
}

pub(in crate::player) struct Surface(pub(in crate::player) CFRetained<CVPixelBuffer>);
// SAFETY: the transport transfers an immutable, host-created CVPixelBuffer
// to the UI thread. The producer cannot reuse it before its last release.
unsafe impl Send for Surface {}

impl Host {
    #[cfg(test)]
    pub(super) fn pool_state(&self) -> (Size, bool) {
        (
            self.capacity,
            self.previous
                .as_ref()
                .is_some_and(|p| unsafe { op_pool_busy(p.0.as_ptr()) != 0 }),
        )
    }

    fn offer(&mut self, size: Size) -> Option<(Pool, String, Size)> {
        if self
            .previous
            .as_ref()
            .is_some_and(|p| unsafe { op_pool_busy(p.0.as_ptr()) == 0 })
        {
            self.previous = None;
        }
        let now = Instant::now();
        let changed = self.requested != size;
        self.requested = size;
        let settling = self.retry.is_some();
        if changed {
            self.retry = None;
        }
        if self.retired || self.retry.is_some_and(|at| now < at) {
            return None;
        }
        self.retry = None;
        let target = bucket(size)?;
        let shrink = fits(size, self.capacity);
        if shrink && target.0 * target.1 * 2 > self.capacity.0 * self.capacity.1 {
            return None;
        }
        if let Some(at) = self.cooldown
            && now < at
        {
            if changed {
                self.retry = Some(at);
            }
            return None;
        }
        // During a drag keep the old pool and render exact-size local frames.
        // One trailing wake also handles the final resize of a paused window.
        if changed
            && (settling || shrink || self.changed.is_some_and(|t| now.duration_since(t) < SETTLE))
        {
            self.retry = Some(now + SETTLE);
            return None;
        }
        if self.previous.is_some() {
            if changed || settling && self.cooldown.is_none() {
                self.retry = Some(now + SETTLE);
                self.cooldown = self.retry;
            }
            return None;
        }
        self.changed = Some(now);
        // One retry even on pause, then only retry on a real frame or resize.
        if self.cooldown.is_none() {
            self.retry = Some(now + Duration::from_secs(2));
        }
        self.cooldown = Some(now + Duration::from_secs(2));
        let Some((pool, name)) = create_pool(target) else {
            eprintln!("OpenPlayer: IOSurface allocation failed, retaining previous pool");
            return None;
        };
        Some((pool, name, target))
    }

    fn busy(&self) -> u32 {
        // SAFETY: the host owns the pool and only releases can race this load.
        unsafe { op_pool_busy(self.pool.0.as_ptr()) }
    }

    fn lease(&mut self, slot: u32, w: u32, h: u32) -> Option<Surface> {
        // Keep the spare writer and latest frame even with multiple consumers.
        if !self.sampling || self.busy().count_ones() >= MAX_LEASES {
            return None;
        }
        // SAFETY: only our pool and validated host rectangle are used. The
        // Create rule transfers one retain including the slot attachment.
        let ptr = unsafe { op_pool_frame(self.pool.0.as_ptr(), slot, w, h) };
        let Some(ptr) = NonNull::new(ptr) else {
            self.sampling = false;
            eprintln!("OpenPlayer: CVPixelBuffer unavailable, using Metal readback");
            return None;
        };
        if !self.presented {
            eprintln!("OpenPlayer: leasing BGRA IOSurface to GPUI");
            self.presented = true;
        }
        Some(Surface(unsafe { CFRetained::from_raw(ptr) }))
    }

    fn copy(&mut self, slot: u32, w: u32, h: u32, pixels: &mut [u8]) -> bool {
        #[cfg(test)]
        if std::mem::take(&mut self.fail_next) {
            return false;
        }
        // SAFETY: dimensions were checked against the current texture bounds
        // and this slice holds exactly w*h packed pixels, never a worker size.
        if bytes((w, h)).ok() != Some(pixels.len()) {
            return false;
        }
        unsafe { op_pool_copy(self.pool.0.as_ptr(), slot, w, h, pixels.as_mut_ptr()) }
    }

    pub(super) fn draw(&mut self, worker: &Worker, w: u32, h: u32) -> Result<Option<Vec<u8>>> {
        self.receive(worker, w, h, false).map(|frame| {
            frame.map(|pixels| match pixels {
                Pixels::Memory(bytes) => bytes,
                Pixels::Surface(_) => unreachable!("copy requested"),
            })
        })
    }

    fn receive(&mut self, worker: &Worker, w: u32, h: u32, sample: bool) -> Result<Option<Pixels>> {
        let len = bytes((w, h))?;
        let offer = self.offer((w, h));
        worker.with_pipe(Duration::from_secs(5), |io| {
            let request = offer.as_ref().map(|(_, name, cap)| (name, *cap));
            io.send(&Message::Render(((w, h), request)))?;
            if let Some((pool, _, capacity)) = offer {
                let pid = worker.process.id().try_into()?;
                #[cfg(test)]
                let pid = if std::mem::take(&mut self.reject_next) {
                    -1
                } else {
                    pid
                };
                let sent = unsafe { op_pool_offer(pool.0.as_ptr(), pid) };
                if io.recv::<bool>()? {
                    ensure!(sent, "unsolicited IOSurface replacement");
                    let old = std::mem::replace(&mut self.pool, pool);
                    // The CGL owner has deleted its old bindings. Outstanding
                    // CVPixelBuffers retain just their own storage until GPU completion.
                    unsafe { op_pool_retire(old.0.as_ptr()) };
                    self.previous = Some(old);
                    self.capacity = capacity;
                    self.cooldown = None;
                    self.retry = None;
                } else {
                    eprintln!("OpenPlayer: IOSurface resize rejected, retaining previous pool");
                }
            }
            let Some(slot) = io.recv::<Option<u32>>()? else {
                return Ok(None);
            };
            validate_reply((w, h), slot, self.capacity)?;
            let mut pixels;
            if slot == LOCAL {
                pixels = vec![0; len];
                io.input.read_exact(&mut pixels)?;
            } else {
                // The worker never supplies a size, stride, pointer or texture.
                // Both sides bound the copy; only an exact completion releases
                // the lease. A failed blit retires the entire pool for playback.
                ensure!(!self.retired, "retired IOSurface");
                ensure!(self.busy() & (1 << slot) == 0, "repeated IOSurface lease");
                if sample && let Some(frame) = self.lease(slot, w, h) {
                    // Only absent bits are ACKs. A racing final release may
                    // defer reuse by a frame but can never release early.
                    io.send(&Some(self.busy()))?;
                    return Ok(Some(Pixels::Surface(frame)));
                }
                pixels = vec![0; len];
                let ok = self.copy(slot, w, h, &mut pixels);
                io.send(&ok.then(|| self.busy()))?;
                if !ok {
                    self.retired = true;
                    eprintln!("OpenPlayer: Metal copy failed, switching to worker readback");
                    return Ok(None);
                }
                #[cfg(test)]
                {
                    self.shared_frames += 1;
                }
            }
            for pixel in pixels.as_chunks_mut::<4>().0 {
                pixel[3] = 255;
            }
            Ok(Some(Pixels::Memory(pixels)))
        })
    }
}

impl SoftwareRenderer {
    pub(in crate::player) fn resize_deadline(&self) -> Option<Instant> {
        match self {
            Self::Gpu(_, _, host) => host.retry,
            _ => None,
        }
    }

    pub(in crate::player) fn draw_for_window(&mut self, w: u32, h: u32) -> Result<Option<Pixels>> {
        match self {
            Self::Gpu(worker, _, host) => host.receive(worker, w, h, true),
            _ => self.draw(w, h).map(|frame| frame.map(Pixels::Memory)),
        }
    }
}

struct Frame {
    size: Size,
    slot: u32,
    pixels: Vec<u8>,
}

#[derive(Default)]
struct Mailbox {
    ready: Option<Result<Frame>>,
    held: u32,
}

impl Mailbox {
    fn writable(&self) -> u32 {
        let pending = self
            .ready
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .map(|f| f.slot);
        (0..SLOTS)
            .find(|&n| (self.held & (1 << n)) == 0 && Some(n) != pending)
            .unwrap()
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
struct View {
    size: Size,
    local: bool,
}

fn render(pool: &Pool, gl: &Renderer, slot: u32, size @ (w, h): Size) -> Result<Frame> {
    let len = bytes(size)?;
    let mut pixels = if slot == LOCAL {
        vec![0; len]
    } else {
        Vec::new()
    };
    let ptr = pool.0.as_ptr();
    let fbo = unsafe { op_gl_target(ptr, slot, w, h) };
    gl.draw(fbo, w, h)?;
    // CGL and Metal have separate command queues. Do not publish on enqueue.
    ensure!(
        unsafe { op_gl_finish(ptr, slot, w, h, pixels.as_mut_ptr()) },
        "CGL frame failed"
    );
    gl.report_swap();
    Ok(Frame { size, slot, pixels })
}

type Frames = Arc<Mutex<Mailbox>>;

struct Replacement {
    service: CString,
    capacity: Size,
    reply: sync::SyncSender<bool>,
}

fn run(
    mpv: Arc<Mpv>,
    name: CString,
    frames: Frames,
    mut viewport: watch::Receiver<View>,
    started: sync::SyncSender<()>,
    notification: sync::Receiver<Signal>,
    mut replacements: mpsc::Receiver<Replacement>,
) -> Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread().build()?;
    let mut capacity = PROBE;
    let mut pool = Pool(
        NonNull::new(unsafe { op_gl_join(name.as_ptr(), PROBE.0, PROBE.1) })
            .context("CGL import")?,
    );
    // Drop the libmpv context before its current CGL context.
    let (gl, mut updates) = unsafe { Renderer::new(mpv, op_gl_proc)? };
    render(&pool, &gl, 0, (1, 1))?;
    started.send(())?;
    let signal = notification.recv()?;
    runtime.block_on(async {
        let mut last = View::default();
        let mut failed = false;
        loop {
            tokio::select! {
                Some(request) = replacements.recv() => {
                    let (w, h) = request.capacity;
                    // Only this thread owns the current CGL context. No frame
                    // from the old generation may survive a successful switch.
                    let next = NonNull::new(unsafe {
                        op_gl_replace(pool.0.as_ptr(), request.service.as_ptr(), w, h)
                    });
                    if let Some(ptr) = next {
                        pool = Pool(ptr);
                        capacity = (w, h);
                        failed = false;
                        last = View::default();
                        *frames.lock().unwrap() = Mailbox::default();
                    }
                    request.reply.send(next.is_some())?;
                    continue;
                }
                change = viewport.changed() => if change.is_err() { break },
                update = updates.recv() => if update.is_none() { break },
            }
            let view = *viewport.borrow_and_update();
            let updated = gl.update();
            if !updated && view == last {
                continue;
            }
            last = view;
            if view.size.0 == 0 || view.size.1 == 0 {
                if updated {
                    gl.skip()?
                }
                continue;
            }
            let slot = if failed || view.local || !fits(view.size, capacity) {
                LOCAL
            } else {
                frames.lock().unwrap().writable()
            };
            let mut result = render(&pool, &gl, slot, view.size);
            if result.is_err() && slot != LOCAL {
                failed = true;
                result = render(&pool, &gl, LOCAL, view.size);
            }
            let fatal = result.is_err();
            frames.lock().unwrap().ready = Some(result);
            signal.wake();
            if fatal {
                break;
            }
        }
        Ok(())
    })
}

pub(super) fn serve(io: &mut Pipe, handle: usize, name: String) -> Result<bool> {
    let mpv = Arc::new(openplayer_backend_mpv::create_local_worker(false)?);
    let _ = mpv.set_property("options/hwdec-extra-frames", 6i64);
    let _ = mpv.set_property("options/cscale", "bilinear");
    let mut server = Server::new(mpv.clone())?;
    let frames = Frames::default();
    let (viewport, changes) = watch::channel(View::default());
    let (started, ready) = sync::sync_channel(1);
    let (send, signal) = sync::channel();
    let (replace, replacements) = mpsc::channel(1);
    let core = mpv.clone();
    let output = frames.clone();
    let name = CString::new(name)?;
    let thread = std::thread::Builder::new()
        .name("mpv-cgl".into())
        .spawn(move || {
            if let Err(e) = run(core, name, output, changes, started, signal, replacements) {
                eprintln!("OpenPlayer: CGL renderer: {e:#}");
            }
        });
    if thread.is_err() || ready.recv().is_err() {
        io.send(&false)?;
        return Ok(false);
    }
    io.send(&true)?;
    if !io.recv::<bool>()? {
        drop(send);
        if let Ok(thread) = thread {
            let _ = thread.join();
        }
        return Ok(false);
    }
    send.send(Signal::receive(handle)?)?;
    let mut scaler = super::super::scaler::PlaybackScaler::default();
    let mut view = View::default();
    while let Ok(request) = io.recv::<Message<(Size, Option<(String, Size)>)>>() {
        match request {
            Message::Control(request) => {
                let events = server.dispatch_with_events(request.with_videotoolbox(), io)?;
                scaler.observe(&mpv, &events);
            }
            Message::Render((size, offer)) => {
                bytes(size)?;
                let mut replaced = false;
                if let Some((name, capacity)) = offer {
                    ensure!(
                        !view.local && bucket(size) == Some(capacity),
                        "invalid IOSurface capacity"
                    );
                    let (reply, rx) = sync::sync_channel(1);
                    replace
                        .blocking_send(Replacement {
                            service: CString::new(name)?,
                            capacity,
                            reply,
                        })
                        .map_err(|_| anyhow::anyhow!("CGL stopped"))?;
                    replaced = rx.recv_timeout(Duration::from_secs(4))?;
                    io.send(&replaced)?;
                }
                if replaced || size != view.size {
                    scaler.resize(&mpv, size);
                    view.size = size;
                    viewport
                        .send(view)
                        .map_err(|_| anyhow::anyhow!("CGL stopped"))?;
                }
                let frame = {
                    let mut state = frames.lock().unwrap();
                    let frame = state
                        .ready
                        .take()
                        .transpose()?
                        .filter(|f| f.size == size && (!view.local || f.slot == LOCAL));
                    if let Some(frame) = &frame
                        && frame.slot != LOCAL
                    {
                        state.held |= 1 << frame.slot;
                    }
                    frame
                };
                io.send(&frame.as_ref().map(|f| f.slot))?;
                if let Some(frame) = frame {
                    if frame.slot == LOCAL {
                        io.output.write_all(&frame.pixels)?;
                    } else if let Some(held) = io.recv::<Option<u32>>()? {
                        let mut state = frames.lock().unwrap();
                        ensure!(
                            held & !state.held == 0 && held.count_ones() <= MAX_LEASES,
                            "invalid IOSurface acknowledgement"
                        );
                        state.held = held;
                    } else {
                        // A timed-out Metal command may still be reading. Never
                        // reuse this slot, even while a previous draw is in flight.
                        view.local = true;
                        viewport
                            .send(view)
                            .map_err(|_| anyhow::anyhow!("CGL stopped"))?;
                    }
                }
            }
        }
    }
    drop(viewport);
    if let Ok(thread) = thread {
        let _ = thread.join();
    }
    Ok(true)
}

#[test]
fn rejected_gpu_offer_keeps_the_same_worker() -> Result<()> {
    // A wrong audit PID must never receive rights. If Metal is absent the
    // missing service exercises the same import-failure path.
    let worker = Arc::new(Worker::start(Role::Playback, true)?);
    let (subscription, handle) = Subscription::new(&worker.process, || {})?;
    let pid = worker.process.id();
    let offer = prepare();
    let name = offer
        .as_ref()
        .map_or("dev.openplayer.video.absent", |(_, name)| name.as_str());
    worker.with_pipe(Duration::from_secs(8), |io| {
        io.send(&(handle, true))?;
        io.send(&Some(name))?;
        if let Some((host, _)) = &offer {
            assert!(!unsafe { op_pool_offer(host.pool.0.as_ptr(), -1) });
        }
        assert!(!io.recv::<bool>()?);
        io.recv::<()>()
    })?;
    let mut renderer = SoftwareRenderer::Worker(worker.clone(), subscription);
    renderer.draw(64, 48)?;
    assert!(worker.process.running());
    assert_eq!(worker.process.id(), pid);
    Ok(())
}

#[test]
fn only_host_bounded_frames_are_accepted() {
    for size in [
        (3024, 1964),
        (3456, 2234),
        (2234, 3456),
        (3840, 2160),
        (2160, 3840),
        (4096, 2304),
        (961, 541),
    ] {
        let cap = bucket(size).unwrap();
        assert!(fits(size, cap) && cap.0 % 64 == 0 && cap.0 * cap.1 <= MAX_PIXELS);
    }
    for size in [(0, 0), (4096, 2305), (u32::MAX, 1), (1, 4097)] {
        assert!(bucket(size).is_none());
    }
    assert!(bytes((u32::MAX, 1)).is_err());
    assert!(bytes((16384, 16384)).is_err());
    assert!(validate_reply((0, 1), 0, (1920, 1080)).is_err());
    assert!(validate_reply((1920, 1080), u32::MAX, (1920, 1080)).is_err());
    assert!(validate_reply((1921, 1080), 1, (1920, 1080)).is_err());
    assert!(validate_reply((3840, 2160), LOCAL, (1920, 1080)).is_ok());
    for reading in 0..SLOTS {
        for slot in 0..SLOTS {
            let state = Mailbox {
                held: 1 << reading,
                ready: Some(Ok(Frame {
                    slot,
                    size: (1, 1),
                    pixels: Vec::new(),
                })),
            };
            let free = state.writable();
            assert!(free < SLOTS && free != reading && free != slot);
        }
    }
}

#[test]
#[ignore = "requires Apple Silicon GPU and a generated silent clip"]
fn apple_resize_recovery() -> Result<()> {
    let mpv = super::super::playback::start()?;
    let (mut renderer, _) = SoftwareRenderer::new(mpv.clone())?;
    mpv.set_property("mute", true)?;
    mpv.set_property("pause", true)?;
    mpv.command("loadfile", &[&std::env::var("OPENPLAYER_CLIP_SOURCE")?])?;
    let SoftwareRenderer::Gpu(_, _, host) = &mut renderer else {
        anyhow::bail!("GPU required")
    };
    host.reject_next = true;
    // A burst crossing multiple allocation buckets must not allocate on
    // every change. The last target still gets one trailing wake.
    host.changed = Some(Instant::now());
    for width in (512..2048).step_by(17) {
        assert!(host.offer((width, 720)).is_none());
    }
    assert!(host.retry.is_some());
    host.retry = None;
    host.changed = None;
    let mut fallback = false;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(6) {
        if let Some(event) = mpv.wait_event(0.) {
            event?;
        }
        match renderer.draw_for_window(1280, 720)? {
            Some(Pixels::Surface(_)) => {
                ensure!(fallback, "rejected offer accepted");
                return Ok(());
            }
            Some(Pixels::Memory(_)) => fallback = true,
            None => {}
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    anyhow::bail!("no recovery after rejected resize")
}
