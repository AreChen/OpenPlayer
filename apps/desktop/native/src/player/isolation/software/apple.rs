//! Apple Silicon, isolated primary playback only. A single control transaction
//! leases at most one slot. The other two hold the latest frame and the writer.
use super::*;
use anyhow::Context;
use openplayer_renderer::cgl::Renderer;
use std::{
    ffi::{CString, c_char, c_void},
    ptr::NonNull,
    sync::{Mutex, mpsc as sync},
};
use tokio::sync::watch;

type Size = (u32, u32);
const SLOTS: u32 = 3;
const LOCAL: u32 = SLOTS;

unsafe extern "C" {
    fn op_pool_create(name: *const c_char) -> *mut c_void;
    fn op_pool_release(pool: *mut c_void);
    fn op_pool_offer(pool: *mut c_void, pid: i32) -> bool;
    fn op_pool_copy(pool: *mut c_void, slot: u32, w: u32, h: u32, dst: *mut u8) -> bool;
    fn op_gl_join(name: *const c_char) -> *mut c_void;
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
    retired: bool,
    #[cfg(test)]
    pub(super) shared_frames: usize,
    #[cfg(test)]
    pub(super) fail_next: bool,
}

fn bytes((w, h): Size) -> Result<usize> {
    ensure!(
        w <= 16384 && h <= 16384 && w * h <= 128 * 1024 * 1024,
        "viewport too large"
    );
    Ok((w * h * 4) as usize)
}

fn fits((w, h): Size) -> bool {
    w > 0 && h > 0 && w <= 1920 && h <= 1080
}

fn prepare() -> Option<(Host, String)> {
    if std::env::var("OPENPLAYER_MACOS_VIDEO").as_deref() == Ok("software") {
        return None;
    }
    let mut nonce = [0; 16];
    getrandom::fill(&mut nonce).ok()?;
    let name = format!("dev.openplayer.video.{:032x}", u128::from_ne_bytes(nonce));
    let service = CString::new(name.as_str()).ok()?;
    let pool = NonNull::new(unsafe { op_pool_create(service.as_ptr()) })?;
    Some((
        Host {
            pool: Pool(pool),
            retired: false,
            #[cfg(test)]
            shared_frames: 0,
            #[cfg(test)]
            fail_next: false,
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

fn validate_reply(size: Size, slot: u32) -> Result<()> {
    ensure!(
        size.0 > 0 && size.1 > 0 && (slot == LOCAL || (slot < SLOTS && fits(size))),
        "invalid frame slot"
    );
    Ok(())
}

impl Host {
    fn copy(&mut self, slot: u32, w: u32, h: u32, pixels: &mut [u8]) -> bool {
        #[cfg(test)]
        if std::mem::take(&mut self.fail_next) {
            return false;
        }
        // SAFETY: dimensions were checked against the fixed texture bounds
        // and this slice holds exactly w*h packed pixels, never a worker size.
        if bytes((w, h)).ok() != Some(pixels.len()) {
            return false;
        }
        unsafe { op_pool_copy(self.pool.0.as_ptr(), slot, w, h, pixels.as_mut_ptr()) }
    }

    pub(super) fn draw(&mut self, worker: &Worker, w: u32, h: u32) -> Result<Option<Vec<u8>>> {
        let len = bytes((w, h))?;
        worker.with_pipe(Duration::from_secs(5), |io| {
            io.send(&Message::Render((w, h)))?;
            let Some(slot) = io.recv::<Option<u32>>()? else {
                return Ok(None);
            };
            validate_reply((w, h), slot)?;
            let mut pixels = vec![0; len];
            if slot == LOCAL {
                io.input.read_exact(&mut pixels)?;
            } else {
                // The worker never supplies a size, stride, pointer or texture.
                // Both sides bound the copy; only an exact completion releases
                // the lease. A failed blit retires the entire pool for playback.
                ensure!(!self.retired, "retired IOSurface");
                let ok = self.copy(slot, w, h, &mut pixels);
                io.send(&ok)?;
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
            Ok(Some(pixels))
        })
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
    reading: Option<u32>,
}

impl Mailbox {
    fn writable(&self) -> u32 {
        let pending = self
            .ready
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .map(|f| f.slot);
        (0..SLOTS)
            .find(|&n| Some(n) != self.reading && Some(n) != pending)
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

fn run(
    mpv: Arc<Mpv>,
    name: CString,
    frames: Frames,
    mut viewport: watch::Receiver<View>,
    started: sync::SyncSender<()>,
    notification: sync::Receiver<Signal>,
) -> Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread().build()?;
    let pool = Pool(NonNull::new(unsafe { op_gl_join(name.as_ptr()) }).context("CGL import")?);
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
            let slot = if failed || view.local || !fits(view.size) {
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
    let core = mpv.clone();
    let output = frames.clone();
    let name = CString::new(name)?;
    let thread = std::thread::Builder::new()
        .name("mpv-cgl".into())
        .spawn(move || {
            if let Err(e) = run(core, name, output, changes, started, signal) {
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
    while let Ok(request) = io.recv::<Message<Size>>() {
        match request {
            Message::Control(request) => {
                let events = server.dispatch_with_events(request.with_videotoolbox(), io)?;
                scaler.observe(&mpv, &events);
            }
            Message::Render(size) => {
                bytes(size)?;
                if size != view.size {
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
                    if !view.local {
                        state.reading = frame.as_ref().map(|f| f.slot);
                    }
                    frame
                };
                io.send(&frame.as_ref().map(|f| f.slot))?;
                if let Some(frame) = frame {
                    if frame.slot == LOCAL {
                        io.output.write_all(&frame.pixels)?;
                    } else if !io.recv::<bool>()? {
                        // A timed-out Metal command may still be reading. Never
                        // reuse this slot, even while a previous draw is in flight.
                        view.local = true;
                        viewport
                            .send(view)
                            .map_err(|_| anyhow::anyhow!("CGL stopped"))?;
                    }
                    if !view.local {
                        frames.lock().unwrap().reading = None;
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
    assert!(bytes((u32::MAX, 1)).is_err());
    assert!(bytes((16384, 16384)).is_err());
    assert!(validate_reply((0, 1), 0).is_err());
    assert!(validate_reply((1920, 1080), u32::MAX).is_err());
    assert!(validate_reply((1921, 1080), 1).is_err());
    assert!(validate_reply((3840, 2160), LOCAL).is_ok());
    for reading in 0..SLOTS {
        for slot in 0..SLOTS {
            let state = Mailbox {
                reading: Some(reading),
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
