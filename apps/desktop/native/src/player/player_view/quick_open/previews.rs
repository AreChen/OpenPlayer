use std::{
    collections::VecDeque,
    ffi::{CStr, CString, c_void},
    path::{Path, PathBuf},
    ptr::{self, NonNull},
    sync::{
        Arc, Condvar, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use super::cache::Slot;
use gpui::RenderImage;
use image::{Frame, RgbaImage};
use libmpv2::Mpv;
use libmpv2_sys as sys;
#[cfg(windows)]
use std::path::{Component, Prefix};
use tokio::sync::oneshot;
#[cfg(windows)]
use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;

pub(super) const WIDTH: usize = 256;
pub(super) const HEIGHT: usize = 144;
const STRIDE: usize = WIDTH * 4;
pub(super) const BYTES: usize = STRIDE * HEIGHT;
pub(super) const MAX_PENDING: usize = 32;
const PRIVATE_COVERS: usize = 48;
const HOVER_FRAME_COUNT: usize = 5;
const FRAME_TIMEOUT: Duration = Duration::from_millis(1200);
const POLL: Duration = Duration::from_millis(12);
pub(super) const HOVER_INTERVAL: Duration = Duration::from_millis(180);
const SAMPLE_INTERVAL: Duration = Duration::from_millis(72);

pub(super) type PreviewFrames = Vec<Arc<RenderImage>>;

type Cover = ([u8; 32], Arc<RenderImage>);

// Retain only hashes and pixels, never paths or decoder state. Owned by one
// player window and discarded on a privacy change or when that window closes.
#[derive(Default, Clone)]
pub(in crate::player::player_view) struct PrivateCovers(Arc<Mutex<VecDeque<Cover>>>);

impl PrivateCovers {
    fn get(&self, key: [u8; 32]) -> Option<Arc<RenderImage>> {
        let mut entries = self.0.lock().ok()?;
        let index = entries.iter().position(|(id, _)| *id == key)?;
        let item = entries.remove(index)?;
        let image = item.1.clone();
        entries.push_back(item);
        Some(image)
    }

    fn put(&self, key: [u8; 32], image: Arc<RenderImage>) {
        if let Ok(mut entries) = self.0.lock() {
            entries.retain(|(id, _)| *id != key);
            if entries.len() >= PRIVATE_COVERS {
                entries.pop_front();
            }
            entries.push_back((key, image));
        }
    }
}

#[derive(Clone)]
pub(super) struct PreviewWorker(Arc<PreviewSession>);

impl PreviewWorker {
    pub(super) fn new(private: PrivateCovers) -> Self {
        static POOL: OnceLock<Option<Pool>> = OnceLock::new();
        Self(Arc::new(PreviewSession {
            pool: POOL.get_or_init(start_worker).as_ref(),
            closed: Arc::default(),
            private,
        }))
    }

    pub(super) fn close(&self) {
        self.0.closed.store(true, Ordering::Relaxed);
    }

    pub(super) fn request(
        &self,
        path: PathBuf,
        animated: bool,
        cache: Option<PathBuf>,
    ) -> Option<oneshot::Receiver<PreviewFrames>> {
        if !supports_preview(&path) || self.0.closed.load(Ordering::Relaxed) {
            return None;
        }
        let pool = self.0.pool?;
        let (reply, receiver) = oneshot::channel();
        let request = Request {
            path,
            animated,
            cache,
            private: self.0.private.clone(),
            slot: None,
            reply,
            session_closed: self.0.closed.clone(),
        };
        pool.lookup.push(request).then_some(receiver)
    }
}

struct PreviewSession {
    pool: Option<&'static Pool>,
    closed: Arc<AtomicBool>,
    private: PrivateCovers,
}

impl Drop for PreviewSession {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Relaxed);
    }
}

pub(super) fn supports_preview(path: &Path) -> bool {
    #[cfg(windows)]
    let local = disk_letter(path).is_some();
    #[cfg(unix)]
    let local = path.is_absolute();
    local && is_video_file(path)
}

pub(super) fn is_video_file(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "3g2"
                    | "3gp"
                    | "3gp2"
                    | "3gpp"
                    | "asf"
                    | "avi"
                    | "divx"
                    | "dv"
                    | "dvr-ms"
                    | "f4v"
                    | "flv"
                    | "h264"
                    | "h265"
                    | "hevc"
                    | "m1v"
                    | "m2t"
                    | "m2ts"
                    | "m2v"
                    | "m4v"
                    | "mk3d"
                    | "mkv"
                    | "mov"
                    | "mp4"
                    | "mp4v"
                    | "mpe"
                    | "mpeg"
                    | "mpg"
                    | "mpv"
                    | "mts"
                    | "mxf"
                    | "nsv"
                    | "nut"
                    | "ogm"
                    | "ogv"
                    | "qt"
                    | "rm"
                    | "rmvb"
                    | "roq"
                    | "tod"
                    | "trp"
                    | "ts"
                    | "vob"
                    | "webm"
                    | "wm"
                    | "wmv"
                    | "y4m"
            )
        })
}

#[cfg(windows)]
fn disk_letter(path: &Path) -> Option<u8> {
    if !path.is_absolute() {
        return None;
    }
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return None;
    };
    match prefix.kind() {
        Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => Some(letter),
        _ => None,
    }
}

#[cfg(windows)]
fn is_local_disk(letter: u8) -> bool {
    let root = [u16::from(letter), b':' as u16, b'\\' as u16, 0];
    // Removable or fixed disk. Mapped network drives still browse and play normally.
    matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 2 | 3)
}

pub(super) fn local_directory(path: &Path) -> bool {
    #[cfg(windows)]
    {
        disk_letter(path).is_some_and(is_local_disk)
    }
    #[cfg(unix)]
    {
        path.is_absolute()
    }
}

struct Request {
    path: PathBuf,
    animated: bool,
    cache: Option<PathBuf>,
    private: PrivateCovers,
    slot: Option<Slot>,
    reply: oneshot::Sender<PreviewFrames>,
    session_closed: Arc<AtomicBool>,
}

impl Request {
    fn is_cancelled(&self) -> bool {
        self.session_closed.load(Ordering::Relaxed) || self.reply.is_closed()
    }
}

#[derive(Default)]
struct Queue {
    pending: Mutex<VecDeque<Request>>,
    ready: Condvar,
}

impl Queue {
    fn push(&self, request: Request) -> bool {
        let Ok(mut pending) = self.pending.lock() else {
            return false;
        };
        pending.retain(|job| !job.is_cancelled());
        if request.animated {
            pending.retain(|job| {
                !job.animated || !Arc::ptr_eq(&job.session_closed, &request.session_closed)
            });
            pending.push_front(request);
        } else if pending.len() < MAX_PENDING + 1 {
            pending.push_back(request);
        } else {
            return false;
        }
        self.ready.notify_one();
        true
    }

    fn take(&self) -> Option<Request> {
        let pending = self.pending.lock().ok()?;
        self.ready
            .wait_while(pending, |q| q.is_empty())
            .ok()?
            .pop_front()
    }
}

struct Pool {
    lookup: Arc<Queue>,
}

fn start_worker() -> Option<Pool> {
    let lookup = Arc::new(Queue::default());
    let decode = Arc::new(Queue::default());
    // Limit independent software decoders, each of which uses two codec threads.
    let threads = thread::available_parallelism().map_or(2, |n| n.get().div_ceil(4).clamp(1, 3));
    for n in 0..threads {
        let queue = decode.clone();
        if thread::Builder::new()
            .name(format!("OpenPlayer preview {n}"))
            .spawn(move || {
                while let Some(request) = queue.take() {
                    if !request.is_cancelled() {
                        let frames = request.decode();
                        let _ = request.reply.send(frames);
                    }
                }
            })
            .is_err()
            && n == 0
        {
            return None;
        }
    }
    // Cache hits must not wait behind a seek into a slow video.
    let queue = lookup.clone();
    thread::Builder::new()
        .name("OpenPlayer cover cache".into())
        .spawn(move || {
            while let Some(mut request) = queue.take() {
                if request.is_cancelled() {
                    continue;
                }
                if !local_directory(&request.path) || !request.path.is_file() {
                    let _ = request.reply.send(Vec::new());
                } else if let Some(image) = request.lookup() {
                    let _ = request.reply.send(vec![image]);
                } else if !request.is_cancelled() {
                    decode.push(request);
                }
            }
        })
        .ok()?;
    Some(Pool { lookup })
}

impl Request {
    fn lookup(&mut self) -> Option<Arc<RenderImage>> {
        self.slot = None;
        if self.animated {
            return None;
        }
        let root = self.cache.as_deref().unwrap_or_else(|| Path::new(""));
        self.slot = Slot::cover(root, &self.path);
        let slot = self.slot.as_ref()?;
        if self.cache.is_none() {
            return self.private.get(slot.key());
        }
        let bytes = slot.read_cover()?;
        let buffer = RgbaImage::from_raw(WIDTH as u32, HEIGHT as u32, bytes)?;
        Some(Arc::new(RenderImage::new([Frame::new(buffer)])))
    }

    fn decode(&self) -> PreviewFrames {
        // Never share an mpv render context between different videos.
        let frames = Decoder::new().map_or_else(Vec::new, |mut decoder| decoder.preview(self));
        if !self.is_cancelled()
            && let Some(slot) = &self.slot
            && let Some(image) = frames.first()
        {
            if self.cache.is_none() {
                self.private.put(slot.key(), image.clone());
            } else if let Some(data) = image.as_bytes(0) {
                let _ = slot.write_cover(data);
            }
        }
        frames
    }
}

// Field order releases the software render context before its owning mpv core.
struct Decoder {
    render: SoftwareRender,
    mpv: Mpv,
    pixels: Box<PixelBuffer>,
}

impl Decoder {
    fn new() -> Option<Self> {
        let mpv = Mpv::with_initializer(|init| {
            for (key, value) in [
                ("vo", "libmpv"),
                ("hwdec", "no"),
                ("aid", "no"),
                ("sid", "no"),
                ("audio-display", "no"),
                ("sub-auto", "no"),
                ("audio-file-auto", "no"),
                ("load-scripts", "no"),
                ("access-references", "no"),
                ("osd-level", "0"),
                ("cache", "no"),
                ("demuxer-max-bytes", "8MiB"),
                ("demuxer-max-back-bytes", "0"),
                ("demuxer-readahead-secs", "0.25"),
                ("vd-lavc-threads", "2"),
                ("vd-lavc-dr", "no"),
                ("sws-fast", "yes"),
                // mpv's zimg repacker can abort on unaligned chroma widths.
                ("sws-allow-zimg", "no"),
            ] {
                init.set_option(key, value)?;
            }
            Ok(())
        })
        .ok()?;
        let render = SoftwareRender::new(&mpv)?;
        Some(Self {
            render,
            mpv,
            pixels: Box::new(PixelBuffer([0; BYTES])),
        })
    }

    fn preview(&mut self, request: &Request) -> PreviewFrames {
        if request.is_cancelled() {
            return Vec::new();
        }
        let Some(path) = request
            .path
            .to_str()
            .and_then(|path| CString::new(path).ok())
        else {
            return Vec::new();
        };
        let desired = if request.animated {
            HOVER_FRAME_COUNT
        } else {
            1
        };
        let options = if request.animated {
            // A short silent sample runs at 2.5× in the decoder; the browser
            // displays frames at their original timing.
            c"start=12%,pause=no,speed=2.5"
        } else {
            c"start=12%,pause=yes"
        };
        let mut frames = self.load(&path, options, desired, request);
        // A short fade at the start should not leave a black cover for the entire file.
        if !request.animated
            && frames.first().is_some_and(|frame| near_black(frame))
            && !request.is_cancelled()
        {
            let alternative = self.load(&path, c"start=36%,pause=yes", 1, request);
            if alternative.first().is_some_and(|frame| !near_black(frame)) {
                frames = alternative;
            }
        }
        frames
    }

    fn load(
        &mut self,
        path: &CStr,
        options: &CStr,
        count: usize,
        request: &Request,
    ) -> PreviewFrames {
        while self.event().event_id != sys::mpv_event_id_MPV_EVENT_NONE {}
        let load = if openplayer_backend_mpv::loadfile_has_playlist_index() {
            self.command(1, &[c"loadfile", path, c"replace", c"-1", options])
        } else {
            self.command(1, &[c"loadfile", path, c"replace", options])
        };
        if !load {
            return Vec::new();
        }
        self.collect(count, request)
    }

    fn collect(&mut self, count: usize, request: &Request) -> PreviewFrames {
        let deadline = Instant::now() + FRAME_TIMEOUT + SAMPLE_INTERVAL * (count as u32 - 1);
        let mut frames = Vec::with_capacity(count);
        let mut next_frame = Instant::now();
        let mut started = false;
        let mut loaded = false;
        while !request.is_cancelled() && Instant::now() < deadline {
            loop {
                let event = self.event();
                match event.event_id {
                    sys::mpv_event_id_MPV_EVENT_NONE => break,
                    sys::mpv_event_id_MPV_EVENT_START_FILE => started = true,
                    sys::mpv_event_id_MPV_EVENT_FILE_LOADED if started => loaded = true,
                    sys::mpv_event_id_MPV_EVENT_END_FILE if started => return frames,
                    sys::mpv_event_id_MPV_EVENT_COMMAND_REPLY
                        if event.reply_userdata == 1 && event.error < 0 =>
                    {
                        return frames;
                    }
                    _ => {}
                }
            }
            if self.render.updated() {
                let due = loaded && self.render.frame_ready() && Instant::now() >= next_frame;
                if let Some(frame) = self.render.draw(&mut self.pixels, due) {
                    frames.push(frame);
                    if frames.len() == count {
                        break;
                    }
                    next_frame = Instant::now() + SAMPLE_INTERVAL;
                }
            }
            thread::sleep(POLL);
        }
        frames
    }

    fn command(&self, id: u64, args: &[&CStr]) -> bool {
        let mut args: Vec<_> = args
            .iter()
            .map(|arg| arg.as_ptr())
            .chain([ptr::null()])
            .collect();
        // The asynchronous API copies the arguments before returning and does not
        // block waiting for the renderer to acknowledge a pending frame.
        unsafe { sys::mpv_command_async(self.mpv.ctx.as_ptr(), id, args.as_mut_ptr()) >= 0 }
    }

    fn event(&self) -> sys::mpv_event {
        // A zero timeout makes polling safe on the renderer thread. The event
        // address remains valid only through the next call to mpv_wait_event.
        unsafe { *sys::mpv_wait_event(self.mpv.ctx.as_ptr(), 0.0) }
    }
}

fn near_black(frame: &RenderImage) -> bool {
    frame.as_bytes(0).is_some_and(|bytes| {
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .step_by(97)
            .all(|pixel| pixel[..3].iter().all(|channel| *channel < 28))
    })
}

#[repr(align(64))]
struct PixelBuffer([u8; BYTES]);

struct SoftwareRender(NonNull<sys::mpv_render_context>);

impl SoftwareRender {
    fn new(mpv: &Mpv) -> Option<Self> {
        let mut context = ptr::null_mut();
        let mut params = [
            param(
                sys::mpv_render_param_type_MPV_RENDER_PARAM_API_TYPE,
                c"sw".as_ptr().cast_mut().cast(),
            ),
            param(0, ptr::null_mut()),
        ];
        let status = unsafe {
            sys::mpv_render_context_create(&mut context, mpv.ctx.as_ptr(), params.as_mut_ptr())
        };
        if status < 0 {
            return None;
        }
        NonNull::new(context).map(Self)
    }

    fn updated(&self) -> bool {
        let update = unsafe { sys::mpv_render_context_update(self.0.as_ptr()) };
        update & u64::from(sys::mpv_render_update_flag_MPV_RENDER_UPDATE_FRAME) != 0
    }

    fn frame_ready(&self) -> bool {
        let mut info = sys::mpv_render_frame_info {
            flags: 0,
            target_time: 0,
        };
        let code = unsafe {
            sys::mpv_render_context_get_info(
                self.0.as_ptr(),
                param(
                    sys::mpv_render_param_type_MPV_RENDER_PARAM_NEXT_FRAME_INFO,
                    ptr::from_mut(&mut info).cast(),
                ),
            )
        };
        code >= 0
            && info.flags & u64::from(sys::mpv_render_frame_info_flag_MPV_RENDER_FRAME_INFO_PRESENT)
                != 0
    }

    fn draw(&self, pixels: &mut PixelBuffer, capture: bool) -> Option<Arc<RenderImage>> {
        let mut size = [WIDTH as i32, HEIGHT as i32];
        let mut stride = STRIDE;
        let mut timed = 0i32;
        let mut skip = i32::from(!capture);
        let mut params = [
            param(
                sys::mpv_render_param_type_MPV_RENDER_PARAM_SW_SIZE,
                size.as_mut_ptr().cast(),
            ),
            param(
                sys::mpv_render_param_type_MPV_RENDER_PARAM_SW_FORMAT,
                c"bgr0".as_ptr().cast_mut().cast(),
            ),
            param(
                sys::mpv_render_param_type_MPV_RENDER_PARAM_SW_STRIDE,
                ptr::from_mut(&mut stride).cast(),
            ),
            param(
                sys::mpv_render_param_type_MPV_RENDER_PARAM_SW_POINTER,
                pixels.0.as_mut_ptr().cast(),
            ),
            param(
                sys::mpv_render_param_type_MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME,
                ptr::from_mut(&mut timed).cast(),
            ),
            param(
                sys::mpv_render_param_type_MPV_RENDER_PARAM_SKIP_RENDERING,
                ptr::from_mut(&mut skip).cast(),
            ),
            param(0, ptr::null_mut()),
        ];
        // The aligned surface and stride remain valid for this synchronous render.
        let status =
            unsafe { sys::mpv_render_context_render(self.0.as_ptr(), params.as_mut_ptr()) };
        if status < 0 || !capture {
            return None;
        }
        let mut bgra = pixels.0.to_vec();
        // GPUI uploads BGRA directly to its Windows texture atlas. The BGR0
        // renderer leaves the fourth byte undefined, so make every pixel opaque.
        for alpha in bgra[3..].iter_mut().step_by(4) {
            *alpha = 255;
        }
        let buffer = RgbaImage::from_raw(WIDTH as u32, HEIGHT as u32, bgra)?;
        Some(Arc::new(RenderImage::new([Frame::new(buffer)])))
    }
}

impl Drop for SoftwareRender {
    fn drop(&mut self) {
        unsafe { sys::mpv_render_context_free(self.0.as_ptr()) };
    }
}

fn param(kind: sys::mpv_render_param_type, data: *mut c_void) -> sys::mpv_render_param {
    sys::mpv_render_param { type_: kind, data }
}

#[cfg(test)]
mod tests {
    use std::{fs, time::SystemTime};

    use super::*;

    fn assert_similar(original: &[u8], decoded: &[u8]) {
        assert_eq!(decoded.len(), BYTES);
        assert!(decoded.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
        let error = original
            .iter()
            .zip(decoded)
            .map(|(a, b)| a.abs_diff(*b) as usize)
            .sum::<usize>();
        assert!(
            error < WIDTH * HEIGHT * 3 * 10,
            "excessive JPEG color error"
        );
    }

    #[test]
    #[ignore = "compare a local set of videos with OPENPLAYER_COVER_SAMPLES"]
    fn measure_cover_loading() {
        let root = std::env::var_os("OPENPLAYER_COVER_SAMPLES").unwrap();
        let mut files: Vec<_> = fs::read_dir(root)
            .unwrap()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| supports_preview(path) && path.is_file())
            .collect();
        files.sort_by_cached_key(|path| std::cmp::Reverse(path.metadata().unwrap().len()));
        files.truncate(10);
        assert!(!files.is_empty());
        let disk = tempfile::tempdir().unwrap();
        let private = PrivateCovers::default();
        let mut baseline = Vec::new();
        for mode in ["serial", "parallel", "session", "disk_cold", "disk_warm"] {
            let worker = PreviewWorker::new(if matches!(mode, "parallel" | "session") {
                private.clone()
            } else {
                PrivateCovers::default()
            });
            let cache = mode.starts_with("disk").then(|| disk.path().to_owned());
            let start = Instant::now();
            let mut pending = Vec::new();
            let mut frames = Vec::new();
            for path in &files {
                let rx = worker.request(path.clone(), false, cache.clone()).unwrap();
                if mode == "serial" {
                    frames.push(rx.blocking_recv().unwrap());
                } else {
                    pending.push(rx);
                }
            }
            frames.extend(pending.into_iter().map(|rx| rx.blocking_recv().unwrap()));
            eprintln!("{mode} {} covers in {:?}", frames.len(), start.elapsed());
            worker.close();
            if baseline.is_empty() {
                baseline = frames;
            } else {
                for (i, (original, current)) in baseline.iter().zip(&frames).enumerate() {
                    assert!(
                        !original.is_empty() && !current.is_empty(),
                        "missing image {i}"
                    );
                    let original = original[0].as_bytes(0).unwrap();
                    let current = current[0].as_bytes(0).unwrap();
                    if mode == "disk_warm" {
                        let slot = Slot::cover(disk.path(), &files[i]).unwrap();
                        assert!(
                            slot.read_cover().as_deref() == Some(current),
                            "cache miss {i}"
                        );
                        assert_similar(original, current);
                    } else {
                        assert!(original == current, "different image {i}");
                    }
                }
            }
            if mode == "disk_cold" {
                let bytes: u64 = files
                    .iter()
                    .map(|path| Slot::cover(disk.path(), path).unwrap().disk_bytes())
                    .sum();
                eprintln!(
                    "JPEG {bytes} bytes, BGRA {} bytes",
                    files.len() * (BYTES + 32)
                );
            }
            if mode == "session" {
                assert_eq!(private.0.lock().unwrap().len(), files.len());
            }
        }
    }

    #[test]
    fn sequential_covers_and_hover_frames_belong_to_the_requested_file() {
        let temp = tempfile::tempdir().unwrap();
        let worker = PreviewWorker::new(PrivateCovers::default());
        for i in 0..10 {
            // Use self-contained Y4M contents under a browser-supported extension.
            let path = temp.path().join(format!("sample {i}.mp4"));
            let bright = i % 2 == 0;
            let mut video = b"YUV4MPEG2 W64 H48 F24:1 Ip A1:1 C420jpeg\n".to_vec();
            for _ in 0..32 {
                video.extend_from_slice(b"FRAME\n");
                video.extend(std::iter::repeat_n(if bright { 220 } else { 58 }, 64 * 48));
                video.extend(std::iter::repeat_n(128, 64 * 48 / 2));
            }
            fs::write(&path, video).unwrap();
            let frames = worker
                .request(path, i == 4, Some(temp.path().to_owned()))
                .unwrap()
                .blocking_recv()
                .unwrap();
            assert!(!frames.is_empty(), "no preview for {i}");
            for frame in frames {
                let pixel = frame.as_bytes(0).unwrap()[STRIDE * HEIGHT / 2 + WIDTH * 2];
                assert_eq!(pixel > 128, bright, "wrong frame for {i}: {pixel}");
            }
        }
        worker.close();
    }

    #[test]
    fn renders_thumbnail_from_odd_sized_chroma_subsampled_video() {
        const SOURCE_WIDTH: usize = 97;
        const SOURCE_HEIGHT: usize = 55;
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "openplayer-preview-{}-{nonce}.y4m",
            std::process::id()
        ));
        let mut video =
            format!("YUV4MPEG2 W{SOURCE_WIDTH} H{SOURCE_HEIGHT} F24:1 Ip A1:1 C420jpeg\n")
                .into_bytes();
        let chroma_samples = SOURCE_WIDTH.div_ceil(2) * SOURCE_HEIGHT.div_ceil(2);
        for _ in 0..12 {
            video.extend_from_slice(b"FRAME\n");
            video.extend(std::iter::repeat_n(80, SOURCE_WIDTH * SOURCE_HEIGHT));
            video.extend(std::iter::repeat_n(200, chroma_samples));
            video.extend(std::iter::repeat_n(100, chroma_samples));
        }
        fs::write(&path, video).unwrap();
        let (reply, _receiver) = oneshot::channel();
        let cache = tempfile::tempdir().unwrap();
        let mut request = Request {
            path,
            private: PrivateCovers::default(),
            slot: None,
            animated: false,
            cache: Some(cache.path().to_owned()),
            reply,
            session_closed: Arc::default(),
        };
        assert!(request.lookup().is_none());
        let frames = request.decode();
        assert_similar(
            frames[0].as_bytes(0).unwrap(),
            request.lookup().unwrap().as_bytes(0).unwrap(),
        );
        request.animated = true;
        assert!(request.lookup().is_none());
        request.animated = false;
        request.cache = None;
        assert!(request.lookup().is_none());
        let private_frames = request.decode();
        let cached = request.lookup().unwrap();
        assert!(Arc::ptr_eq(&cached, &private_frames[0]));
        request.private = PrivateCovers::default();
        assert!(request.lookup().is_none());
        let _ = fs::remove_file(request.path);
        let bytes = frames.first().unwrap().as_bytes(0).unwrap();
        assert_eq!(bytes.len(), BYTES);
        assert!(bytes.as_chunks::<4>().0.iter().any(|pixel| pixel[0] > 100));
    }
}
