use std::{
    collections::VecDeque,
    ffi::{CStr, CString},
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use super::cache::Slot;
use crate::player::frame_read::Decoder;
use gpui::RenderImage;
use image::{Frame, RgbaImage};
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
pub(super) const HOVER_INTERVAL: Duration = Duration::from_millis(180);
const SAMPLE_INTERVAL: Duration = Duration::from_millis(72);

pub(in crate::player::player_view) type PreviewFrames = Vec<Arc<RenderImage>>;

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
pub(in crate::player::player_view) struct PreviewWorker(Arc<PreviewSession>);

impl PreviewWorker {
    pub(in crate::player::player_view) fn new(private: PrivateCovers) -> Self {
        Self(Arc::new(PreviewSession {
            closed: Arc::default(),
            private,
        }))
    }

    pub(in crate::player::player_view) fn close(&self) {
        self.0.closed.store(true, Ordering::Relaxed);
    }

    pub(in crate::player::player_view) fn request(
        &self,
        path: PathBuf,
        animated: bool,
        cache: Option<PathBuf>,
    ) -> Option<oneshot::Receiver<PreviewFrames>> {
        if !supports_preview(&path) || self.0.closed.load(Ordering::Relaxed) {
            return None;
        }
        static LOOKUP: OnceLock<Arc<Queue>> = OnceLock::new();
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
        LOOKUP
            .get_or_init(|| Queue::new("OpenPlayer cover cache", 1, lookup))
            .push(request)
            .then_some(receiver)
    }
}

struct PreviewSession {
    closed: Arc<AtomicBool>,
    private: PrivateCovers,
}

impl Drop for PreviewSession {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Relaxed);
    }
}

pub(in crate::player::player_view) fn supports_preview(path: &Path) -> bool {
    #[cfg(windows)]
    let local = disk_letter(path).is_some();
    #[cfg(unix)]
    let local = path.is_absolute();
    local && is_video_file(path)
}

pub(in crate::player::player_view) fn is_video_file(path: &Path) -> bool {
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

pub(in crate::player::player_view) fn local_directory(path: &Path) -> bool {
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
struct Pending {
    requests: VecDeque<Request>,
    workers: usize,
    waiting: usize,
}

struct Queue {
    name: &'static str,
    limit: usize,
    run: fn(Request),
    pending: Mutex<Pending>,
    ready: Condvar,
    idle: Duration,
}

impl Queue {
    fn new(name: &'static str, limit: usize, run: fn(Request)) -> Arc<Self> {
        Arc::new(Self {
            name,
            limit,
            run,
            pending: Mutex::default(),
            ready: Condvar::new(),
            idle: Duration::from_secs(4),
        })
    }

    fn push(self: &Arc<Self>, request: Request) -> bool {
        let Ok(mut pending) = self.pending.lock() else {
            return false;
        };
        let queue = &mut pending.requests;
        queue.retain(|job| !job.is_cancelled());
        if request.animated {
            queue.retain(|job| {
                !job.animated || !Arc::ptr_eq(&job.session_closed, &request.session_closed)
            });
            queue.push_front(request);
        } else if queue.len() < MAX_PENDING + 1 {
            queue.push_back(request);
        } else {
            return false;
        }
        // Retirement and admission share a lock so a last worker cannot
        // time out between enqueueing a request and waking it.
        if pending.requests.len() > pending.waiting && pending.workers < self.limit {
            let queue = self.clone();
            if thread::Builder::new()
                .name(self.name.into())
                .spawn(move || queue.work())
                .is_ok()
            {
                pending.workers += 1;
            } else if pending.workers == 0 {
                pending.requests.clear();
                return false;
            }
        }
        self.ready.notify_one();
        true
    }

    fn work(&self) {
        while let Ok(mut pending) = self.pending.lock() {
            if pending.requests.is_empty() {
                pending.waiting += 1;
                let Ok((state, _)) = self
                    .ready
                    .wait_timeout_while(pending, self.idle, |p| p.requests.is_empty())
                else {
                    return;
                };
                pending = state;
                pending.waiting -= 1;
            }
            let Some(request) = pending.requests.pop_front() else {
                pending.workers -= 1;
                return;
            };
            drop(pending);
            if !request.is_cancelled() {
                (self.run)(request);
            }
        }
    }
}

// Cache hits never wait behind video seeks. Start software decoders only
// on a miss, and let both pools release their threads when the browser idles.
fn lookup(mut request: Request) {
    static DECODE: OnceLock<Arc<Queue>> = OnceLock::new();
    if !local_directory(&request.path) || !request.path.is_file() {
        let _ = request.reply.send(Vec::new());
    } else if let Some(image) = request.lookup() {
        let _ = request.reply.send(vec![image]);
    } else if !request.is_cancelled() {
        DECODE
            .get_or_init(|| {
                let limit =
                    thread::available_parallelism().map_or(2, |n| n.get().div_ceil(4).clamp(1, 3));
                Queue::new("OpenPlayer preview", limit, |request| {
                    let frames = request.decode();
                    let _ = request.reply.send(frames);
                })
            })
            .push(request);
    }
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
        let frames =
            Decoder::new(WIDTH, HEIGHT).map_or_else(Vec::new, |mut decoder| decoder.preview(self));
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

impl Decoder {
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
        if !self.begin(path, options) {
            return Vec::new();
        }
        let deadline = Instant::now() + FRAME_TIMEOUT + SAMPLE_INTERVAL * (count as u32 - 1);
        let mut frames = Vec::with_capacity(count);
        let mut next = Instant::now();
        while frames.len() < count {
            let Ok((pixels, _)) = self.next_frame(next, deadline, &|| request.is_cancelled())
            else {
                break;
            };
            let mut bgra = pixels.to_vec();
            // GPUI uploads BGRA directly. Make BGR0's undefined alpha opaque.
            for alpha in bgra[3..].iter_mut().step_by(4) {
                *alpha = 255;
            }
            let Some(buffer) = RgbaImage::from_raw(WIDTH as u32, HEIGHT as u32, bgra) else {
                break;
            };
            frames.push(Arc::new(RenderImage::new([Frame::new(buffer)])));
            next = Instant::now() + SAMPLE_INTERVAL;
        }
        frames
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

#[cfg(test)]
mod tests {
    use std::{fs, time::SystemTime};

    use super::*;

    #[test]
    fn preview_workers_restart_after_idle() {
        let mut queue = Queue::new("preview-idle-test", 1, |job| {
            let _ = job.reply.send(Vec::new());
        });
        Arc::get_mut(&mut queue).unwrap().idle = Duration::from_millis(10);
        for _ in 0..2 {
            let (reply, mut receiver) = oneshot::channel();
            assert!(queue.push(Request {
                path: PathBuf::new(),
                animated: false,
                cache: None,
                private: Default::default(),
                slot: None,
                reply,
                session_closed: Arc::default(),
            }));
            let start = Instant::now();
            while queue.pending.lock().unwrap().workers > 0 {
                assert!(start.elapsed() < Duration::from_secs(5));
                thread::sleep(Duration::from_millis(2));
            }
            assert!(receiver.try_recv().unwrap().is_empty());
        }
    }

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
