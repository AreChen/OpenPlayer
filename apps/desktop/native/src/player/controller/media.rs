use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

use openplayer_backend_mpv::Mpv;

use crate::{media_paths::discover_sidecar_subtitles, playback_store::PlaybackStore};
use openplayer_backend_mpv::track_count;

// Windows canonical paths have an extended prefix that libmpv removes when
// reporting the active source. Use its spelling for queue and history keys.
#[cfg(windows)]
pub(super) fn mpv_path(path: String) -> String {
    if let Some(unc) = path.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{unc}");
    }
    if let Some(disk) = path.strip_prefix(r"\\?\")
        && disk.as_bytes().get(1..3) == Some(br":\")
    {
        return disk.to_owned();
    }
    path
}

pub(super) fn same_local_path(left: &Path, right: &Path) -> bool {
    left == right || path_key(left) == path_key(right)
}

// Keep the persisted order and duplicates intact. Only build the lookup
// sets on first use by the browser, never when just starting playback.
#[derive(Default)]
pub(super) struct Favorites {
    paths: Vec<PathBuf>,
    index: OnceLock<FavoriteIndex>,
}

struct FavoriteIndex {
    exact: HashSet<PathBuf>,
    aliases: HashSet<String>,
}

impl FavoriteIndex {
    fn from_paths(paths: impl IntoIterator<Item = PathBuf>) -> Self {
        let exact: HashSet<_> = paths.into_iter().collect();
        let aliases = exact.iter().map(|p| path_key(p)).collect();
        Self { exact, aliases }
    }

    fn contains(&self, path: &Path) -> bool {
        self.exact.contains(path) || self.aliases.contains(&path_key(path))
    }
}

impl Favorites {
    /// Apply the whole gesture before invalidating the cached lookup. An item
    /// may appear more than once in a playlist, but is only favorited once.
    pub(super) fn set_many(&mut self, paths: Vec<PathBuf>, favorite: bool) -> bool {
        let paths = paths.into_iter().filter(|path| {
            path.is_absolute()
                && path.to_str().is_some()
                && crate::media_paths::is_supported_media_path(path)
        });
        let before = self.paths.len();
        if favorite {
            let mut index = self
                .index
                .take()
                .unwrap_or_else(|| FavoriteIndex::from_paths(self.paths.iter().cloned()));
            for path in paths {
                if !index.exact.contains(&path) && index.aliases.insert(path_key(&path)) {
                    index.exact.insert(path.clone());
                    self.paths.push(path);
                }
            }
            self.index = OnceLock::from(index);
        } else {
            let removed = FavoriteIndex::from_paths(paths);
            self.paths.retain(|p| !removed.contains(p));
            if self.paths.len() != before {
                self.index.take();
            }
        }
        self.paths.len() != before
    }

    /// Replace exactly the reviewed favorites. Reject the entire edit if a
    /// source disappeared or a target now collides with another favorite.
    pub(super) fn relocate(&mut self, changes: &[(PathBuf, PathBuf)]) -> bool {
        let mut edits = HashMap::new();
        let mut targets = HashSet::new();
        for (from, to) in changes {
            if !to.is_absolute()
                || to.to_str().is_none()
                || !crate::media_paths::is_supported_media_path(to)
                || self.contains(to)
                || !targets.insert(path_key(to))
                || edits.insert(from, Some(to)).is_some()
            {
                return false;
            }
        }
        if edits.is_empty() {
            return false;
        }
        let mut remaining = edits.len();
        let mut paths = Vec::with_capacity(self.paths.len());
        for path in &self.paths {
            if let Some(target) = edits.get_mut(path) {
                // Legacy profiles may contain duplicate source entries.
                if let Some(replacement) = target.take() {
                    paths.push(replacement.clone());
                    remaining -= 1;
                }
            } else {
                paths.push(path.clone());
            }
        }
        if remaining != 0 {
            return false;
        }
        *self.paths_mut() = paths;
        true
    }

    pub(super) fn paths(&self) -> &[PathBuf] {
        &self.paths
    }

    pub(super) fn paths_mut(&mut self) -> &mut Vec<PathBuf> {
        self.index.take();
        &mut self.paths
    }

    pub(super) fn contains(&self, path: &Path) -> bool {
        if self.paths.is_empty() {
            return false;
        }
        // Path equality and mpv's normalized key are separate conditions
        // in same_local_path (e.g. redundant trailing directory separators).
        self.index
            .get_or_init(|| FavoriteIndex::from_paths(self.paths.iter().cloned()))
            .contains(path)
    }
}

/// A slow disk may still be finishing the previous read. Keep one scan in
/// flight and replace the queued request on each subsequent media change.
#[derive(Default)]
pub(super) struct Sidecars {
    state: Arc<Mutex<ScanState>>,
    cancellation: Option<Arc<AtomicBool>>,
}

#[derive(Default)]
struct ScanState {
    running: bool,
    next: Option<Request>,
    ready: Option<Discovered>,
}

struct Request {
    generation: u64,
    path: String,
    store: Option<PathBuf>,
    cancelled: Arc<AtomicBool>,
}

pub(super) struct Discovered {
    generation: u64,
    pub paths: Vec<PathBuf>,
    pub saved: Option<Option<i64>>,
}

impl Sidecars {
    pub fn request(&mut self, generation: u64, path: String, store: Option<PathBuf>) {
        self.cancel();
        let cancelled = Arc::new(AtomicBool::new(false));
        self.cancellation = Some(cancelled.clone());
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.next = Some(Request {
            generation,
            path,
            store,
            cancelled,
        });
        if !state.running {
            let shared = self.state.clone();
            match std::thread::Builder::new()
                .name("subtitle-discovery".into())
                .spawn(move || scan(shared))
            {
                Ok(_) => state.running = true,
                Err(err) => {
                    state.next = None;
                    self.cancellation = None;
                    eprintln!("OpenPlayer subtitle discovery: {err}");
                }
            }
        }
    }

    pub fn pending(&self) -> bool {
        self.cancellation.is_some()
    }

    pub fn take(&mut self, generation: u64) -> Option<Discovered> {
        self.cancellation.as_ref()?;
        let result = self
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .ready
            .take()?;
        self.cancellation = None;
        (result.generation == generation).then_some(result)
    }

    pub fn cancel(&mut self) {
        if let Some(token) = self.cancellation.take() {
            token.store(true, Ordering::Release);
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            state.next = None;
            state.ready = None;
        }
    }
}

impl Drop for Sidecars {
    fn drop(&mut self) {
        self.cancel();
    }
}

fn scan(shared: Arc<Mutex<ScanState>>) {
    loop {
        let request = {
            let mut state = shared.lock().unwrap_or_else(|e| e.into_inner());
            let Some(request) = state.next.take() else {
                state.running = false;
                return;
            };
            request
        };
        let cancelled = || request.cancelled.load(Ordering::Acquire);
        let paths = std::path::absolute(&request.path)
            .map(|path| discover_sidecar_subtitles(&path, cancelled))
            .unwrap_or_default();
        let saved = request
            .store
            .filter(|path| !cancelled() && path.is_file())
            .and_then(|path| PlaybackStore::open_read(&path).ok())
            .and_then(|db| db.media_settings(&request.path).ok())
            .filter(|saved| saved.has_subtitle_track_selection)
            .map(|saved| saved.subtitle_track_id);
        let mut state = shared.lock().unwrap_or_else(|e| e.into_inner());
        if !cancelled() {
            state.ready = Some(Discovered {
                generation: request.generation,
                paths,
                saved,
            });
        }
    }
}

pub(super) fn load_sidecar_subtitles(mpv: &Mpv, sidecars: &[PathBuf]) -> Vec<i64> {
    if sidecars.is_empty() {
        return Vec::new();
    }

    let mut tracks = external_subtitles(mpv);
    // Keep IDs mpv assigned to existing tracks so remembered selections still resolve.
    let mut added = false;
    for path in sidecars {
        if !tracks.contains_key(&path_key(path)) {
            added |= mpv
                .command("sub-add", &[&path.to_string_lossy(), "auto"])
                .is_ok();
        }
    }
    if added {
        tracks = external_subtitles(mpv);
    }

    sidecars
        .iter()
        .filter_map(|path| tracks.get(&path_key(path)).copied())
        .collect()
}

pub(super) fn has_subtitle_track(mpv: &Mpv, id: i64) -> bool {
    subtitle_tracks(mpv).any(|(_, track_id)| track_id == id)
}

fn subtitle_tracks(mpv: &Mpv) -> impl Iterator<Item = (String, i64)> + '_ {
    (0..track_count(mpv)).filter_map(|index| {
        let track = format!("track-list/{index}");
        let subtitle = mpv
            .get_property::<String>(&format!("{track}/type"))
            .is_ok_and(|kind| kind == "sub");
        if !subtitle {
            return None;
        }
        let id = mpv.get_property::<i64>(&format!("{track}/id")).ok()?;
        Some((track, id))
    })
}

fn external_subtitles(mpv: &Mpv) -> HashMap<String, i64> {
    subtitle_tracks(mpv)
        .filter_map(|(track, id)| {
            let path = mpv
                .get_property::<String>(&format!("{track}/external-filename"))
                .ok()?;
            Some((path_key(Path::new(&path)), id))
        })
        .collect()
}

fn path_key(path: &Path) -> String {
    std::path::absolute(path)
        .as_deref()
        .unwrap_or(path)
        .to_string_lossy()
        .replace('/', "\\")
        .to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    use libmpv2::events::Event;
    use openplayer_backend_mpv::loadfile;
    use openplayer_media::Media;

    use super::*;

    #[test]
    fn favorite_lookup_preserves_path_and_alias_equality_including_duplicates() {
        let root = std::env::temp_dir();
        let movie = root.join("Show").join("第一集.mp4");
        let mut favorites = Favorites::default();
        favorites.paths_mut().extend([movie.clone(), movie.clone()]);
        let paths = [
            movie.clone(),
            movie.join(""),
            root.join("Show").join(".").join("第一集.mp4"),
            root.join("show").join("第一集.MP4"),
            root.join("show").join("第二集.MP4"),
            #[cfg(windows)]
            PathBuf::from(movie.to_string_lossy().replace('\\', "/")),
        ];
        for _ in 0..2 {
            for path in &paths {
                assert_eq!(favorites.contains(path), same_local_path(&movie, path));
            }
            favorites.paths_mut().pop();
        }
        assert!(!favorites.contains(&movie));
    }

    #[test]
    #[ignore = "Compare visible-card lookups against the original linear search"]
    fn measure_browser_favorites() {
        use std::hint::black_box;
        let root = std::env::temp_dir().join("归档 2026");
        let movie = |i: usize| root.join(format!("playback-demo-{i:04}-long-name-1080p.mp4"));
        let visible: Vec<_> = (0..20).map(movie).collect();
        for count in [100, 500] {
            let mut favorites = Favorites::default();
            favorites.paths_mut().extend((20..20 + count).map(movie));
            let start = Instant::now();
            assert!(!favorites.contains(&visible[0]));
            let first_lookup = start.elapsed();
            let mut times = [Vec::new(), Vec::new()];
            for round in 0..23 {
                for mode in [round % 2, 1 - round % 2] {
                    let start = Instant::now();
                    let hits = black_box(&visible)
                        .iter()
                        .filter(|p| {
                            if mode == 0 {
                                favorites.paths().iter().any(|f| same_local_path(f, p))
                            } else {
                                favorites.contains(p)
                            }
                        })
                        .count();
                    let elapsed = start.elapsed();
                    assert_eq!(hits, 0);
                    if round >= 3 {
                        times[mode].push(elapsed);
                    }
                }
            }
            let [linear, indexed] = times.map(|mut v| {
                v.sort_unstable();
                v[v.len() / 2]
            });
            eprintln!(
                "browser favorites={count} visible=20 first_lookup={first_lookup:?} linear_median={linear:?} indexed_median={indexed:?}"
            );
        }
    }

    #[test]
    fn only_current_media_can_deliver_sidecar_results() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("video.mp4").to_string_lossy().into_owned();
        let subtitle = temp.path().join("video.srt");
        fs::write(&subtitle, []).unwrap();
        let mut loader = Sidecars::default();
        loader.request(1, file.clone(), None);
        let deadline = Instant::now() + Duration::from_secs(5);
        while loader.pending() {
            assert!(Instant::now() < deadline);
            assert!(loader.take(2).is_none(), "stale request must be ignored");
            std::thread::sleep(Duration::from_millis(5));
        }
        for generation in 2..=20 {
            loader.request(generation, file.clone(), None);
        }
        loop {
            if let Some(current) = loader.take(20) {
                assert_eq!(current.paths, [subtitle]);
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!loader.pending());
    }

    #[test]
    #[cfg(windows)]
    fn playback_path_matches_mpv() {
        assert_eq!(
            mpv_path(r"\\?\C:\test\movie.mkv".into()),
            r"C:\test\movie.mkv"
        );
        assert_eq!(
            mpv_path(r"\\?\UNC\server\show\part.mp4".into()),
            r"\\server\show\part.mp4"
        );
    }

    #[test]
    fn adds_missing_sidecars_in_order_without_duplicating_autoloaded_tracks() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "openplayer-sidecars-{}-{stamp}",
            std::process::id()
        ));
        fs::create_dir(&directory).unwrap();
        let video = directory.join("节目.y4m");
        let frame = b"FRAME\n\x50\x50\x50\x50\x80\x80";
        let mut video_bytes = b"YUV4MPEG2 W2 H2 F1:1 Ip A1:1 C420jpeg\n".to_vec();
        video_bytes.extend(frame.repeat(4));
        fs::write(&video, video_bytes).unwrap();
        let names = [
            "节目.srt",
            "节目-commentary.srt",
            "节目.eng.srt",
            "节目_alt.srt",
        ];
        for name in names.into_iter().chain(["节目2.srt"]) {
            fs::write(
                directory.join(name),
                b"1\n00:00:00,000 --> 00:00:02,000\nHello\n",
            )
            .unwrap();
        }

        let mpv = Mpv::with_initializer(|init| {
            init.set_option("vo", "null")?;
            init.set_option("ao", "null")?;
            init.set_option("pause", true)?;
            Ok(())
        })
        .unwrap();
        loadfile(
            &mpv,
            &Media::local(video.to_string_lossy().into_owned()),
            0.,
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            assert!(Instant::now() < deadline, "headless fixture did not load");
            if matches!(mpv.wait_event(0.1), Some(Ok(Event::FileLoaded))) {
                break;
            }
        }
        assert_eq!(
            mpv.get_property::<String>("demuxer-seekable-cache")
                .unwrap(),
            "yes"
        );

        let existing = external_subtitles(&mpv);
        assert!(
            !existing.is_empty(),
            "mpv should already have one of the exact matches"
        );
        let paths = discover_sidecar_subtitles(&video, || false);
        let ordered = load_sidecar_subtitles(&mpv, &paths);
        let tracks = external_subtitles(&mpv);
        let expected: Vec<_> = names
            .into_iter()
            .map(|name| tracks[&path_key(&directory.join(name))])
            .collect();
        assert_eq!(ordered, expected);
        assert_eq!(subtitle_tracks(&mpv).count(), names.len());
        for (path, id) in existing {
            assert_eq!(tracks[&path], id);
        }
        assert_eq!(load_sidecar_subtitles(&mpv, &paths), ordered);
        assert_eq!(subtitle_tracks(&mpv).count(), names.len());

        drop(mpv);
        fs::remove_file(video).unwrap();
        for name in names.into_iter().chain(["节目2.srt"]) {
            fs::remove_file(directory.join(name)).unwrap();
        }
        fs::remove_dir(directory).unwrap();
    }
}
