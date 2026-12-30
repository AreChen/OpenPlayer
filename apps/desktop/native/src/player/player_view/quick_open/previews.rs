use std::{
    collections::VecDeque,
    ffi::{CStr, CString},
    fs::Metadata,
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use super::cache::Slot;
#[cfg(windows)]
use crate::media_paths::disk_letter;
pub(in crate::player::player_view) use crate::media_paths::local_disk_path as local_directory;
use crate::player::frame_read::Decoder;
use gpui::RenderImage;
use image::{Frame, RgbaImage};
use tokio::sync::{mpsc, oneshot};

pub(super) const WIDTH: usize = 256;
pub(super) const HEIGHT: usize = 144;
const STRIDE: usize = WIDTH * 4;
pub(super) const BYTES: usize = STRIDE * HEIGHT;
pub(super) const MAX_PENDING: usize = 32;
const PRIVATE_COVERS: usize = 48;
pub(super) const HOVER_FRAME_COUNT: usize = 5;
const FRAME_TIMEOUT: Duration = Duration::from_millis(1200);
pub(super) const HOVER_INTERVAL: Duration = Duration::from_millis(180);
const SAMPLE_INTERVAL: Duration = Duration::from_millis(72);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::player::player_view) enum SeekMode {
    Keyframe,
    Exact,
}

fn interactive_threads() -> usize {
    use openplayer_tasks::Load;
    let budget = match openplayer_tasks::BACKGROUND.load() {
        Load::Idle => 6,
        Load::Playing => 4,
        Load::Contended => 2,
    };
    thread::available_parallelism().map_or(2, |n| (n.get() / 4).clamp(1, budget))
}

pub(in crate::player::player_view) type PreviewFrames = Vec<Arc<RenderImage>>;

mod composition;

#[derive(Clone)]
pub(in crate::player::player_view) struct VideoCover {
    pub image: Arc<RenderImage>,
    pub info: CoverInfo,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(in crate::player::player_view) struct CoverInfo {
    pub duration_ms: Option<u64>,
    // Index into the bounded set of sample positions, not a user seek.
    start: u8,
    layout: composition::Layout,
}

impl CoverInfo {
    pub(super) fn encode(self) -> [u8; 13] {
        let mut bytes = [0; 13];
        bytes[..8].copy_from_slice(&self.duration_ms.unwrap_or_default().to_le_bytes());
        bytes[8] = self.start;
        bytes[9..].copy_from_slice(&self.layout.encode());
        bytes
    }

    pub(super) fn decode(bytes: &[u8; 13]) -> Option<Self> {
        let duration = u64::from_le_bytes(bytes[..8].try_into().ok()?);
        if bytes[8] > 2 {
            return None;
        }
        Some(Self {
            duration_ms: (duration > 0).then_some(duration),
            start: bytes[8],
            layout: composition::Layout::decode(bytes[9..].try_into().ok()?)?,
        })
    }
}

type Cover = ([u8; 32], VideoCover);

// Retain only hashes and pixels, never paths or decoder state. Owned by one
// player window and discarded on a privacy change or when that window closes.
#[derive(Default, Clone)]
pub(in crate::player::player_view) struct PrivateCovers(Arc<Mutex<VecDeque<Cover>>>);

impl PrivateCovers {
    fn get(&self, key: [u8; 32]) -> Option<VideoCover> {
        let mut entries = self.0.lock().ok()?;
        let index = entries.iter().position(|(id, _)| *id == key)?;
        let item = entries.remove(index)?;
        let image = item.1.clone();
        entries.push_back(item);
        Some(image)
    }

    fn put(&self, key: [u8; 32], image: VideoCover) {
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
        let (reply, receiver) = oneshot::channel();
        self.enqueue(path, animated, cache, Reply::Batch(reply))
            .then_some(receiver)
    }

    pub(super) fn cover(
        &self,
        path: PathBuf,
        cache: Option<PathBuf>,
    ) -> Option<oneshot::Receiver<Option<VideoCover>>> {
        let (reply, receiver) = oneshot::channel();
        self.enqueue(path, false, cache, Reply::Cover(reply))
            .then_some(receiver)
    }

    pub(in crate::player::player_view) fn scrub(
        &self,
        path: PathBuf,
        fraction: f64,
        mode: SeekMode,
    ) -> Option<oneshot::Receiver<Option<VideoCover>>> {
        if !fraction.is_finite() {
            return None;
        }
        let (reply, receiver) = oneshot::channel();
        self.enqueue(
            path,
            true,
            None,
            Reply::Scrub(reply, fraction.clamp(0.0, 0.999999), mode),
        )
        .then_some(receiver)
    }

    pub(in crate::player::player_view) fn strip(
        &self,
        path: PathBuf,
        times: Vec<u64>,
        info: CoverInfo,
    ) -> Option<mpsc::Receiver<Arc<RenderImage>>> {
        if !(1..=5).contains(&times.len()) || !times.windows(2).all(|pair| pair[0] < pair[1]) {
            return None;
        }
        let (reply, receiver) = mpsc::channel(times.len());
        self.enqueue(path, true, None, Reply::Strip(reply, times, info))
            .then_some(receiver)
    }

    pub(super) fn hover(
        &self,
        path: PathBuf,
        info: CoverInfo,
    ) -> Option<mpsc::Receiver<Arc<RenderImage>>> {
        let (reply, receiver) = mpsc::channel(HOVER_FRAME_COUNT);
        self.enqueue(path, true, None, Reply::Hover(reply, info))
            .then_some(receiver)
    }

    fn enqueue(&self, path: PathBuf, animated: bool, cache: Option<PathBuf>, reply: Reply) -> bool {
        if !supports_preview(&path) || self.0.closed.load(Ordering::Relaxed) {
            return false;
        }
        static LOOKUP: OnceLock<Arc<Queue>> = OnceLock::new();
        let request = Request {
            path,
            animated,
            cache,
            private: self.0.private.clone(),
            slot: None,
            reply,
            session_closed: self.0.closed.clone(),
        };
        // One on-demand worker for the pointer. A cold folder may already
        // have all cover workers seeking through long GOPs.
        if animated {
            static INTERACTIVE: OnceLock<Arc<Queue>> = OnceLock::new();
            return INTERACTIVE
                .get_or_init(|| {
                    Queue::new("OpenPlayer hover", 1, |request| {
                        if local_directory(&request.path)
                            && request.path.is_file()
                            && !request.is_cancelled()
                        {
                            request.run();
                        }
                    })
                })
                .push(request);
        }
        LOOKUP
            .get_or_init(|| Queue::new("OpenPlayer cover cache", 2, lookup))
            .push(request)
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

enum Reply {
    Batch(oneshot::Sender<PreviewFrames>),
    Cover(oneshot::Sender<Option<VideoCover>>),
    Scrub(oneshot::Sender<Option<VideoCover>>, f64, SeekMode),
    Strip(mpsc::Sender<Arc<RenderImage>>, Vec<u64>, CoverInfo),
    Hover(mpsc::Sender<Arc<RenderImage>>, CoverInfo),
}

impl Reply {
    fn finish(self, frames: PreviewFrames, info: CoverInfo) -> bool {
        match self {
            Self::Batch(reply) => reply.send(frames).is_ok(),
            Self::Cover(reply) | Self::Scrub(reply, ..) => reply
                .send(
                    frames
                        .into_iter()
                        .next()
                        .map(|image| VideoCover { image, info }),
                )
                .is_ok(),
            Self::Hover(..) | Self::Strip(..) => false,
        }
    }
}

struct Request {
    path: PathBuf,
    animated: bool,
    cache: Option<PathBuf>,
    private: PrivateCovers,
    slot: Option<Slot>,
    reply: Reply,
    session_closed: Arc<AtomicBool>,
}

impl Request {
    fn is_cancelled(&self) -> bool {
        self.session_closed.load(Ordering::Relaxed)
            || match &self.reply {
                Reply::Batch(reply) => reply.is_closed(),
                Reply::Cover(reply) | Reply::Scrub(reply, ..) => reply.is_closed(),
                Reply::Hover(reply, _) | Reply::Strip(reply, ..) => reply.is_closed(),
            }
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
        if pending.requests.len() > pending.waiting
            && pending.workers
                < openplayer_tasks::BACKGROUND
                    .load()
                    .preview_workers(self.limit)
        {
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
            // Finish current decodes, then retire excess workers without losing queued requests.
            if pending.workers
                > openplayer_tasks::BACKGROUND
                    .load()
                    .preview_workers(self.limit)
            {
                pending.workers -= 1;
                return;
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
    // Check locality before touching the file. One fresh stat also identifies
    // the current revision, including replacements since the directory scan.
    let Some(metadata) = local_directory(&request.path)
        .then(|| request.path.metadata())
        .and_then(Result::ok)
        .filter(Metadata::is_file)
    else {
        request.reply.finish(Vec::new(), CoverInfo::default());
        return;
    };
    if let Some(cover) = request.lookup(&metadata) {
        request.reply.finish(vec![cover.image], cover.info);
    } else if !request.is_cancelled() {
        DECODE
            .get_or_init(|| {
                let limit =
                    thread::available_parallelism().map_or(2, |n| n.get().div_ceil(4).clamp(1, 3));
                Queue::new("OpenPlayer preview", limit, Request::run)
            })
            .push(request);
    }
}

impl Request {
    fn run(self) {
        // Each request owns its decoder. Deliver pixels before the synchronous
        // worker reset, JPEG encoding and cache eviction. Keep that work on
        // the same bounded queue so it cannot accumulate during rapid scrolls.
        let mut decoder = Decoder::new(WIDTH, HEIGHT);
        let (frames, info) = decoder
            .as_mut()
            .map_or_else(Default::default, |d| d.preview(&self));
        let store = self.publish(frames, info);
        drop(decoder);
        if let Some(store) = store {
            store();
        }
    }

    fn lookup(&mut self, metadata: &Metadata) -> Option<VideoCover> {
        self.slot = None;
        if self.animated {
            return None;
        }
        let root = self.cache.as_deref().unwrap_or_else(|| Path::new(""));
        self.slot = Slot::cover_from_metadata(root, &self.path, metadata);
        let slot = self.slot.as_ref()?;
        if self.cache.is_none() {
            return self.private.get(slot.key());
        }
        let (bytes, info) = slot.read_cover(matches!(self.reply, Reply::Cover(_)))?;
        let buffer = RgbaImage::from_raw(WIDTH as u32, HEIGHT as u32, bytes)?;
        Some(VideoCover {
            image: Arc::new(RenderImage::new([Frame::new(buffer)])),
            info,
        })
    }

    fn publish(self, frames: PreviewFrames, info: CoverInfo) -> Option<impl FnOnce()> {
        let image = self.slot.as_ref().and_then(|_| frames.first().cloned());
        if self.is_cancelled() || !self.reply.finish(frames, info) {
            return None;
        }
        let image = image?;
        let slot = self.slot?;
        Some(move || {
            if self.session_closed.load(Ordering::Relaxed) {
                return;
            }
            let Some(root) = self.cache else {
                self.private.put(slot.key(), VideoCover { image, info });
                return;
            };
            // A newer revision could already be queued for this cache path.
            if let Some(data) = image.as_bytes(0)
                && let Ok(metadata) = self.path.metadata()
                && Slot::cover_from_metadata(&root, &self.path, &metadata)
                    .is_some_and(|current| current.key() == slot.key())
                && !self.session_closed.load(Ordering::Relaxed)
            {
                let _ = slot.write_cover(data, info);
            }
        })
    }
}

impl Decoder {
    fn preview(&mut self, request: &Request) -> (PreviewFrames, CoverInfo) {
        let Some(path) = request.path.to_str().and_then(|s| CString::new(s).ok()) else {
            return Default::default();
        };
        let deadline = Instant::now() + FRAME_TIMEOUT;
        if let Reply::Strip(_, times, _) = &request.reply {
            // Decode a short span once, selecting the first presentation
            // timestamp at or after each target. Reuse the draft layout so
            // no synchronous property reads stall the running render loop.
            let targets = times
                .iter()
                .enumerate()
                .map(|(i, ms)| format!(r"{ms}*eq(selected_n\,{i})"))
                .collect::<Vec<_>>()
                .join("+");
            let filter = format!(r"lavfi=[select=gte(t\,({targets})/1000)]");
            if !self.set_preview_filter(&filter) {
                return Default::default();
            }
            // With untimed output mpv can signal EOF before the software
            // renderer collects its last frame. Leave one frame of headroom
            // and stop sampling at the requested count, including single seeks.
            let start = CString::new(format!(
                "start={:.3},pause=no,hr-seek=yes,untimed=yes,framedrop=no,frames={},vd-lavc-threads={}",
                times[0].saturating_sub(50) as f64 / 1000., times.len() + 1, interactive_threads()
            )).unwrap();
            let (frames, _, _) = self.sample(&path, &start, times.len(), request, deadline);
            return (frames, CoverInfo::default());
        }
        if let Reply::Scrub(_, position, mode) = &request.reply {
            let accurate = if *mode == SeekMode::Exact {
                "yes"
            } else {
                "no"
            };
            // Only the single interactive worker expands its decode budget.
            // The first keyframe and background covers stay on two threads.
            let threads = if *mode == SeekMode::Exact {
                interactive_threads()
            } else {
                2
            };
            let start = CString::new(format!(
                "start={:.6}%,pause=yes,hr-seek={accurate},vd-lavc-threads={threads}",
                position * 100.0
            ))
            .unwrap();
            let (frames, info, _) = self.sample(&path, &start, 1, request, deadline);
            return (frames, info);
        }
        if request.animated {
            let start = match &request.reply {
                Reply::Hover(_, info) => info.start,
                _ => 0,
            };
            let options = match start {
                1 => c"start=36%,pause=no,speed=2.5",
                2 => c"start=64%,pause=no,speed=2.5",
                _ => c"start=12%,pause=no,speed=2.5",
            };
            let (frames, _, _) = self.sample(
                &path,
                options,
                HOVER_FRAME_COUNT,
                request,
                deadline + SAMPLE_INTERVAL * (HOVER_FRAME_COUNT as u32 - 1),
            );
            return (frames, CoverInfo::default());
        }
        // Use the first detailed frame. Only a fade, a flat slate or a
        // failed read needs another position. All attempts share a deadline.
        let mut best = (Vec::new(), CoverInfo::default(), 0);
        for (index, options) in [
            c"start=12%,pause=yes",
            c"start=36%,pause=yes",
            c"start=64%,pause=yes",
        ]
        .into_iter()
        .enumerate()
        {
            if Instant::now() >= deadline || request.is_cancelled() {
                break;
            }
            let sample = self.sample(&path, options, 1, request, deadline);
            if best.0.is_empty() || sample.2 > best.2 {
                best = sample;
                best.1.start = index as u8;
            }
            if best.2 >= composition::GOOD_FRAME {
                break;
            }
        }
        (best.0, best.1)
    }

    fn sample(
        &mut self,
        path: &CStr,
        options: &CStr,
        count: usize,
        request: &Request,
        deadline: Instant,
    ) -> (PreviewFrames, CoverInfo, u32) {
        if request.is_cancelled() || !self.begin(path, options) {
            return Default::default();
        }
        let mut frames = Vec::with_capacity(count);
        let mut next = Instant::now();
        let mut info = CoverInfo::default();
        let mut score = 0;
        while frames.len() < count {
            let Ok((pixels, metadata, rotation)) =
                self.next_frame(next, deadline, &|| request.is_cancelled())
            else {
                break;
            };
            if frames.is_empty() {
                // Property requests on the running render thread can block
                // behind the next frame. Only query a paused decoder.
                info.layout = match &request.reply {
                    Reply::Hover(_, cached) | Reply::Strip(_, _, cached) => cached.layout,
                    Reply::Batch(_) if request.animated => composition::Layout::default(),
                    _ => composition::Layout::read(metadata.margins, rotation),
                };
                if !request.animated {
                    info.duration_ms = metadata
                        .duration
                        .filter(|s| s.is_finite() && *s > 0.0)
                        .map(|s| (s * 1000.0).round() as u64);
                    score = composition::detail(pixels, info.layout);
                }
            }
            let bgra = info.layout.card(pixels);
            let Some(buffer) = RgbaImage::from_raw(WIDTH as u32, HEIGHT as u32, bgra) else {
                break;
            };
            let frame = Arc::new(RenderImage::new([Frame::new(buffer)]));
            if let Reply::Hover(reply, _) | Reply::Strip(reply, ..) = &request.reply
                && reply.try_send(frame.clone()).is_err()
            {
                break;
            }
            if frames.is_empty() {
                next = Instant::now();
            }
            frames.push(frame);
            // Keep the clip cadence anchored to its first frame rather than
            // accumulating decode and frame-quantization delay on every step.
            if !matches!(request.reply, Reply::Strip(..)) {
                next += SAMPLE_INTERVAL;
            }
        }
        (frames, info, score)
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, time::SystemTime};

    use super::*;

    fn batch(
        path: &Path,
        cache: Option<&Path>,
        private: &PrivateCovers,
    ) -> (Request, oneshot::Receiver<PreviewFrames>) {
        let (reply, receiver) = oneshot::channel();
        (
            Request {
                path: path.to_owned(),
                private: private.clone(),
                slot: None,
                animated: false,
                cache: cache.map(Path::to_owned),
                reply: Reply::Batch(reply),
                session_closed: Arc::default(),
            },
            receiver,
        )
    }

    #[test]
    fn cover_is_ready_before_storage_and_stale_results_are_discarded() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("cover.mp4");
        let root = Some(temp.path());
        let private = PrivateCovers::default();
        fs::write(&path, b"original").unwrap();
        let metadata = path.metadata().unwrap();
        let frames = || {
            vec![Arc::new(RenderImage::new([Frame::new(RgbaImage::new(
                WIDTH as u32,
                HEIGHT as u32,
            ))]))]
        };
        let (mut request, receiver) = batch(&path, root, &private);
        assert!(request.lookup(&metadata).is_none());
        drop(receiver);
        assert!(request.publish(frames(), CoverInfo::default()).is_none());

        let slot = Slot::cover(temp.path(), &path).unwrap();
        for close in [true, false] {
            let (mut request, mut receiver) = batch(&path, root, &private);
            let closed = request.session_closed.clone();
            assert!(request.lookup(&metadata).is_none());
            let store = request.publish(frames(), CoverInfo::default()).unwrap();
            assert_eq!(receiver.try_recv().unwrap().len(), 1);
            assert!(slot.read_cover(true).is_none());
            if close {
                closed.store(true, Ordering::Relaxed);
            } else {
                fs::write(&path, b"replacement").unwrap();
            }
            store();
            assert!(slot.read_cover(true).is_none());
        }
        assert!(private.0.lock().unwrap().is_empty());
    }

    #[test]
    #[ignore = "Compare time to publish a cold cover with completion after reset and disk cache"]
    fn measure_browser_cover_publication() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("cover.y4m");
        let mut video = b"YUV4MPEG2 W320 H180 F24:1 Ip A1:1 C420jpeg\n".to_vec();
        for _ in 0..24 {
            video.extend_from_slice(b"FRAME\n");
            video.extend((0..320 * 180).map(|i| (i % 220 + 16) as u8));
            video.extend(std::iter::repeat_n(128, 320 * 180 / 2));
        }
        fs::write(&path, video).unwrap();
        let metadata = path.metadata().unwrap();
        let mut ready = Vec::new();
        let mut drained = Vec::new();
        for round in 0..13 {
            let disk = tempfile::tempdir().unwrap();
            let (mut request, mut receiver) =
                batch(&path, Some(disk.path()), &PrivateCovers::default());
            assert!(request.lookup(&metadata).is_none());
            let t = Instant::now();
            let mut decoder = Decoder::new(WIDTH, HEIGHT).unwrap();
            let (frames, info) = decoder.preview(&request);
            let store = request.publish(frames, info).unwrap();
            let published = receiver.try_recv().unwrap();
            let published_after = t.elapsed();
            drop(decoder);
            store();
            let drained_after = t.elapsed();
            assert_eq!(published.len(), 1);
            assert!(
                Slot::cover(disk.path(), &path)
                    .unwrap()
                    .read_cover(true)
                    .is_some()
            );
            if round >= 2 {
                ready.push(published_after);
                drained.push(drained_after);
            }
        }
        ready.sort_unstable();
        drained.sort_unstable();
        eprintln!(
            "browser cold cover runs=11 ready_median={:?} after_cache_median={:?}",
            ready[5], drained[5]
        );
    }

    #[test]
    fn rotated_movies_keep_portrait_layout_across_covers_and_timeline_frames() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/left-white-90.mov");
        let worker = PreviewWorker::new(PrivateCovers::default());
        let check = |frame: &RenderImage| {
            // In the upright 16:9 card, the white left half is now at the bottom.
            let pixels = frame.as_bytes(0).unwrap();
            let sample = |x, y| pixels[STRIDE * y + 4usize * x];
            assert!(sample(WIDTH / 2, HEIGHT / 4) < 32);
            assert!(sample(WIDTH / 2, HEIGHT * 3 / 4) > 220);
            assert!(sample(WIDTH / 4, HEIGHT * 3 / 4) < 128);
        };
        let cover = worker
            .cover(path.clone(), None)
            .unwrap()
            .blocking_recv()
            .unwrap()
            .unwrap();
        check(&cover.image);
        let [left, right, top, _] = cover.info.layout.encode();
        assert!(left.abs_diff(92) <= 1 && right.abs_diff(92) <= 1 && top == 0);
        let preview = worker
            .scrub(path.clone(), 0.25, SeekMode::Exact)
            .unwrap()
            .blocking_recv()
            .unwrap()
            .unwrap();
        check(&preview.image);
        let mut strip = worker
            .strip(path, vec![200, 500, 800, 1100, 1400], preview.info)
            .unwrap();
        for _ in 0..5 {
            check(&strip.blocking_recv().unwrap());
        }
    }

    #[test]
    fn timeline_strip_samples_five_distinct_times_without_caching_them() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("levels.y4m");
        let mut video = b"YUV4MPEG2 W64 H48 F12:1 Ip A1:1 C420jpeg\n".to_vec();
        for i in 0..96 {
            video.extend_from_slice(b"FRAME\n");
            video.extend(std::iter::repeat_n(24 + i / 12 * 28, 64 * 48));
            video.extend(std::iter::repeat_n(128, 64 * 48 / 2));
        }
        fs::write(&path, video).unwrap();
        let private = PrivateCovers::default();
        let worker = PreviewWorker::new(private.clone());
        let info = worker
            .scrub(path.clone(), 0.40, SeekMode::Keyframe)
            .unwrap()
            .blocking_recv()
            .unwrap()
            .unwrap()
            .info;
        let mut stream = worker
            .strip(path.clone(), vec![1250, 2250, 3250, 4250, 5250], info)
            .unwrap();
        let frames = std::iter::from_fn(|| stream.blocking_recv()).collect::<Vec<_>>();
        assert_eq!(frames.len(), 5);
        for (i, frame) in frames.iter().enumerate() {
            let pixel = frame.as_bytes(0).unwrap()[STRIDE * HEIGHT / 2 + WIDTH * 2];
            assert!(
                (i32::from(pixel) - (42 + 33 * i as i32)).abs() < 8,
                "{i}: {pixel}"
            );
        }
        let mut stream = worker
            .strip(path, vec![1250, 2250, 4250, 5250], info)
            .unwrap();
        for i in [0, 1, 3, 4] {
            let neighbor = stream.blocking_recv().unwrap();
            let pixel = neighbor.as_bytes(0).unwrap()[STRIDE * HEIGHT / 2 + WIDTH * 2];
            assert!(
                (i32::from(pixel) - (42 + 33 * i)).abs() < 8,
                "neighbor {i}: {pixel}"
            );
        }
        assert!(stream.blocking_recv().is_none());
        let mut single = worker
            .strip(dir.path().join("levels.y4m"), vec![3250], info)
            .unwrap();
        let center = single.blocking_recv().unwrap();
        assert!(
            (i32::from(center.as_bytes(0).unwrap()[STRIDE * HEIGHT / 2 + WIDTH * 2]) - 108).abs()
                < 8
        );
        assert!(single.blocking_recv().is_none());
        assert!(private.0.lock().unwrap().is_empty());
    }

    #[test]
    fn dropping_hover_stream_cancels_its_decoder_without_closing_the_session() {
        let (tx, rx) = mpsc::channel(HOVER_FRAME_COUNT);
        let request = Request {
            path: PathBuf::new(),
            private: PrivateCovers::default(),
            slot: None,
            animated: true,
            cache: None,
            reply: Reply::Hover(tx, CoverInfo::default()),
            session_closed: Arc::default(),
        };
        assert!(!request.is_cancelled());
        drop(rx);
        assert!(request.is_cancelled());
        assert!(!request.session_closed.load(Ordering::Relaxed));
    }

    #[test]
    fn preview_workers_restart_after_idle() {
        let mut queue = Queue::new("preview-idle-test", 1, |job| {
            job.reply.finish(Vec::new(), CoverInfo::default());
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
                reply: Reply::Batch(reply),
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
            // Publishing is independent of teardown and cache writes. Wait
            // outside the measured UI path before measuring the warm reads.
            if matches!(mode, "parallel" | "disk_cold") {
                let start_wait = Instant::now();
                loop {
                    let stored = if mode == "parallel" {
                        private.0.lock().unwrap().len() == files.len()
                    } else {
                        files.iter().all(|path| {
                            Slot::cover(disk.path(), path)
                                .unwrap()
                                .read_cover(true)
                                .is_some()
                        })
                    };
                    if stored {
                        break;
                    }
                    assert!(start_wait.elapsed() < Duration::from_secs(15));
                    thread::sleep(Duration::from_millis(5));
                }
            }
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
                            slot.read_cover(true).unwrap().0 == current,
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
        // Isolate the decoder from the intentional hover delay and UI animation timer.
        let worker = PreviewWorker::new(PrivateCovers::default());
        for path in files {
            let start = Instant::now();
            let mut stream = worker.hover(path, CoverInfo::default()).unwrap();
            assert!(stream.blocking_recv().is_some());
            let first = start.elapsed();
            let count = 1 + std::iter::from_fn(|| stream.blocking_recv()).count();
            eprintln!(
                "hover {count} frames: first {first:?}, complete {:?}",
                start.elapsed()
            );
        }
        worker.close();
    }

    #[test]
    fn skips_flat_intro_and_keeps_duration_when_serving_cached_covers() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("intro.y4m");
        let mut video = b"YUV4MPEG2 W96 H160 F10:1 Ip A1:1 C420jpeg\n".to_vec();
        for frame in 0..40 {
            video.extend_from_slice(b"FRAME\n");
            for y in 0..160 {
                let level = if frame < 20 {
                    100
                } else if y < 80 {
                    205
                } else {
                    55
                };
                video.extend(std::iter::repeat_n(level, 96));
            }
            video.extend(std::iter::repeat_n(128, 96 * 160 / 2));
        }
        fs::write(&path, video).unwrap();
        let worker = PreviewWorker::new(PrivateCovers::default());
        for root in [None, Some(temp.path().to_owned())] {
            for _ in 0..2 {
                let cover = worker
                    .cover(path.clone(), root.clone())
                    .unwrap()
                    .blocking_recv()
                    .unwrap()
                    .unwrap();
                let pixels = cover.image.as_bytes(0).unwrap();
                assert!(cover.info.duration_ms.unwrap().abs_diff(4000) < 100);
                assert_eq!(cover.info.start, 2);
                assert!(pixels[STRIDE * 32 + WIDTH * 2] > 175);
                assert!(pixels[STRIDE * 96 + WIDTH * 2] < 75);
                assert!(pixels[STRIDE * 32] > 20, "portrait backdrop missing");
            }
        }
        let sample = |fraction| {
            let frame = worker
                .scrub(path.clone(), fraction, SeekMode::Exact)
                .unwrap()
                .blocking_recv()
                .unwrap()
                .unwrap();
            frame.image.as_bytes(0).unwrap()[STRIDE * 32 + WIDTH * 2]
        };
        assert!(sample(0.12) < 140);
        assert!(sample(0.72) > 175);
        assert!(worker.scrub(path, f64::NAN, SeekMode::Exact).is_none());
    }

    #[test]
    #[ignore = "inspect previews for videos in OPENPLAYER_COVER_SAMPLES"]
    fn inspect_sampled_previews() {
        let root = PathBuf::from(std::env::var_os("OPENPLAYER_COVER_SAMPLES").unwrap());
        let output = PathBuf::from(std::env::var_os("OPENPLAYER_COVER_OUTPUT").unwrap());
        fs::create_dir_all(&output).unwrap();
        let worker = PreviewWorker::new(PrivateCovers::default());
        for path in fs::read_dir(root)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| supports_preview(p))
        {
            let name = path.file_name().unwrap().to_string_lossy();
            let start = Instant::now();
            let cover = worker
                .cover(path.clone(), None)
                .unwrap()
                .blocking_recv()
                .unwrap()
                .unwrap();
            eprintln!(
                "{name} {:?} ms cover {:?}",
                cover.info.duration_ms,
                start.elapsed()
            );
            for (id, frame) in [
                (0, cover.image),
                (11, scrub(&worker, &path, 0.12, SeekMode::Keyframe)),
                (12, scrub(&worker, &path, 0.12, SeekMode::Exact)),
                (75, scrub(&worker, &path, 0.76, SeekMode::Keyframe)),
                (76, scrub(&worker, &path, 0.76, SeekMode::Exact)),
            ] {
                let mut pixels = frame.as_bytes(0).unwrap().to_owned();
                for pixel in pixels.as_chunks_mut::<4>().0 {
                    pixel.swap(0, 2);
                }
                image::save_buffer(
                    output.join(format!("{name}-{id}.png")),
                    &pixels,
                    WIDTH as u32,
                    HEIGHT as u32,
                    image::ColorType::Rgba8,
                )
                .unwrap();
            }
        }
        fn scrub(worker: &PreviewWorker, path: &Path, t: f64, mode: SeekMode) -> Arc<RenderImage> {
            let start = Instant::now();
            let frame = worker
                .scrub(path.to_owned(), t, mode)
                .unwrap()
                .blocking_recv()
                .unwrap()
                .unwrap()
                .image;
            eprintln!("scrub {t} {mode:?} {:?}", start.elapsed());
            frame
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
            let frames = if i == 4 {
                let mut stream = worker.hover(path, CoverInfo::default()).unwrap();
                std::iter::from_fn(|| stream.blocking_recv()).collect()
            } else {
                worker
                    .request(path, false, Some(temp.path().to_owned()))
                    .unwrap()
                    .blocking_recv()
                    .unwrap()
            };
            assert!(!frames.is_empty(), "no preview for {i}");
            assert!(frames.len() <= HOVER_FRAME_COUNT);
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
        let cache = tempfile::tempdir().unwrap();
        let private = PrivateCovers::default();
        let (mut request, receiver) = batch(&path, Some(cache.path()), &private);
        let metadata = path.metadata().unwrap();
        assert!(request.lookup(&metadata).is_none());
        request.run();
        let frames = receiver.blocking_recv().unwrap();
        let (mut request, receiver) = batch(&path, Some(cache.path()), &private);
        assert_similar(
            frames[0].as_bytes(0).unwrap(),
            request
                .lookup(&metadata)
                .unwrap()
                .image
                .as_bytes(0)
                .unwrap(),
        );
        request.animated = true;
        assert!(request.lookup(&metadata).is_none());
        request.animated = false;
        request.cache = None;
        assert!(request.lookup(&metadata).is_none());
        request.run();
        let private_frames = receiver.blocking_recv().unwrap();
        let (mut request, _receiver) = batch(&path, None, &private);
        let cached = request.lookup(&metadata).unwrap();
        assert!(Arc::ptr_eq(&cached.image, &private_frames[0]));
        request.private = PrivateCovers::default();
        assert!(request.lookup(&metadata).is_none());
        let _ = fs::remove_file(path);
        let bytes = frames.first().unwrap().as_bytes(0).unwrap();
        assert_eq!(bytes.len(), BYTES);
        assert!(bytes.as_chunks::<4>().0.iter().any(|pixel| pixel[0] > 100));
    }
}
