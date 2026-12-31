//! Prepare an index permutation off the UI thread. Never reorder the source
//! array while probing. Missing values stay at the end in either direction.
use std::{
    collections::HashMap,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::SystemTime,
};

use super::media_info::{MusicTags, probe_local};
use crate::media_paths::{
    local_disk_path,
    sort::{NaturalName, episode_key, natural_name_key, pinyin_key, smart_name_key},
};
use openplayer_media::Media;
pub(super) use openplayer_plugin_sdk::QueueSort;

pub(super) trait QueueSortLabel {
    fn label(self) -> &'static str;
}

impl QueueSortLabel for QueueSort {
    fn label(self) -> &'static str {
        match self {
            Self::Smart => "queueSort.smart",
            Self::Episode => "queueSort.episode",
            Self::Name => "queueSort.name",
            Self::Pinyin => "queueSort.pinyin",
            Self::Music => "queueSort.music",
            Self::Added => "queueSort.added",
            Self::Modified => "queueSort.modified",
            Self::Size => "queueSort.size",
            Self::Duration => "queueSort.duration",
            Self::Resolution => "queueSort.resolution",
            Self::Fps => "queueSort.fps",
            Self::Type => "queueSort.type",
            Self::Recent => "queueSort.recent",
            Self::Unplayed => "queueSort.unplayed",
            Self::Shuffle => "queueSort.shuffle",
        }
    }
}

#[derive(Default)]
pub(super) struct Sorting {
    pub job: Option<Job>,
    pub cache: Arc<Mutex<Cache>>,
}

pub(super) struct Job {
    pub revision: u64,
    pub progress: Arc<Progress>,
    pub total: usize,
}

#[derive(Default)]
pub(super) struct Progress {
    pub done: AtomicUsize,
    pub cancelled: AtomicBool,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.progress.cancelled.store(true, Ordering::Release)
    }
}
impl Sorting {
    pub(super) fn invalidate(&mut self, revision: u64, privacy_changed: bool) {
        if privacy_changed {
            *self = Self::default();
        } else if self.job.as_ref().is_some_and(|j| j.revision != revision) {
            self.job = None;
        }
    }
}

#[derive(Default)]
pub(super) struct Cache(HashMap<String, (u64, SystemTime, Arc<Headers>)>);

struct Headers {
    duration: Option<u64>,
    resolution: Option<u64>,
    fps: Option<u64>,
    music: MusicTags,
}

fn headers(path: &Path, cache: &Mutex<Cache>) -> Option<Arc<Headers>> {
    let meta = path.metadata().ok()?;
    let source = path.to_str()?;
    let modified = meta.modified().ok();
    if let Some(time) = modified
        && let Some((size, date, h)) = cache.lock().ok()?.0.get(source)
        && *size == meta.len()
        && *date == time
    {
        return Some(h.clone());
    }
    // Use the same isolated local-file probe as the properties panel.
    let info = probe_local(path).ok()?;
    let video = info.video.as_ref();
    let h = Arc::new(Headers {
        duration: info.duration_seconds.map(|s| (s * 1000.).round() as u64),
        resolution: video.and_then(|v| Some(u64::from(v.width?) * u64::from(v.height?))),
        fps: video
            .and_then(|v| v.fps)
            .map(|f| (f * 1000.).round() as u64),
        music: info.music,
    });
    if let Some(time) = modified {
        let mut guard = cache.lock().ok()?;
        if guard.0.len() >= 4096 {
            guard.0.clear()
        }
        guard
            .0
            .insert(source.to_owned(), (meta.len(), time, h.clone()));
    }
    Some(h)
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Number(u64),
    Name(NaturalName),
    Episode((u32, u32), NaturalName),
    Music(NaturalName, NaturalName, u32, u32),
    Date(SystemTime),
    History(usize),
    Unplayed(bool),
}

fn key(
    by: QueueSort,
    media: &Media,
    id: u64,
    history: &HashMap<String, usize>,
    cache: &Mutex<Cache>,
) -> Option<Key> {
    use QueueSort::*;
    let name = &media.name;
    let path = Path::new(&media.source);
    Some(match by {
        Smart => Key::Name(smart_name_key(name)),
        Name => Key::Name(natural_name_key(name)),
        Pinyin => Key::Name(pinyin_key(name)),
        Episode => Key::Episode(episode_key(name)?, smart_name_key(name)),
        Added => Key::Number(id),
        Type => Key::Name(natural_name_key(path.extension()?.to_str()?)),
        Recent => Key::History(*history.get(&media.source)?),
        Unplayed => Key::Unplayed(history.contains_key(&media.source)),
        Shuffle => return None,
        _ if media.network || !local_disk_path(path) => return None,
        Modified => Key::Date(path.metadata().ok()?.modified().ok()?),
        Size => Key::Number(path.metadata().ok()?.len()),
        Duration => Key::Number(headers(path, cache)?.duration?),
        Resolution => Key::Number(headers(path, cache)?.resolution?),
        Fps => Key::Number(headers(path, cache)?.fps?),
        Music => {
            let h = headers(path, cache)?;
            let m = &h.music;
            if m.artist.is_none() && m.album.is_none() && m.track.is_none() && m.disc.is_none() {
                return None;
            }
            Key::Music(
                natural_name_key(m.artist.as_deref().unwrap_or("")),
                natural_name_key(m.album.as_deref().unwrap_or("")),
                m.disc.unwrap_or(1),
                m.track.unwrap_or(u32::MAX),
            )
        }
    })
}

pub(super) struct Request {
    pub entries: Vec<Media>,
    pub ids: Vec<u64>,
    pub by: QueueSort,
    pub descending: bool,
    pub cache: Arc<Mutex<Cache>>,
    pub progress: Arc<Progress>,
    pub revoked: Arc<AtomicBool>,
}

impl Request {
    pub fn run(self, history: HashMap<String, usize>) -> Option<Vec<usize>> {
        let mut order: Vec<usize> = (0..self.entries.len()).collect();
        if self.by == QueueSort::Shuffle {
            fastrand::shuffle(&mut order);
            return Some(order);
        }
        let mut keys = Vec::with_capacity(order.len());
        for (i, item) in self.entries.iter().enumerate() {
            if self.progress.cancelled.load(Ordering::Acquire)
                || self.revoked.load(Ordering::Acquire)
            {
                return None;
            }
            keys.push(key(self.by, item, self.ids[i], &history, &self.cache));
            self.progress.done.store(i + 1, Ordering::Relaxed);
        }
        order.sort_by(|&a, &b| match (&keys[a], &keys[b]) {
            (Some(a), Some(b)) if self.descending => b.cmp(a),
            (a, b) => a.is_none().cmp(&b.is_none()).then_with(|| a.cmp(b)),
        });
        Some(order)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn request(by: QueueSort, descending: bool) -> Request {
        let entries = [
            "Show.S02E10",
            "Other",
            "Show.S02E2",
            "Show.S01E8",
            "Special",
        ]
        .into_iter()
        .map(|s| Media {
            name: s.into(),
            source: s.into(),
            network: true,
        })
        .collect();
        Request {
            entries,
            ids: vec![2, 1, 4, 3, 5],
            by,
            descending,
            cache: Default::default(),
            progress: Default::default(),
            revoked: Default::default(),
        }
    }
    #[test]
    fn stable_missing_last_and_no_network_probe() {
        assert_eq!(
            request(QueueSort::Episode, false)
                .run(Default::default())
                .unwrap(),
            [3, 2, 0, 1, 4]
        );
        assert_eq!(
            request(QueueSort::Episode, true)
                .run(Default::default())
                .unwrap(),
            [0, 2, 3, 1, 4]
        );
        assert_eq!(
            request(QueueSort::Duration, true)
                .run(Default::default())
                .unwrap(),
            [0, 1, 2, 3, 4]
        );
        assert_eq!(
            request(QueueSort::Added, false)
                .run(Default::default())
                .unwrap(),
            [1, 0, 3, 2, 4]
        );
        let h = HashMap::from([("Special".into(), 0), ("Other".into(), 1)]);
        assert_eq!(
            request(QueueSort::Recent, false).run(h.clone()).unwrap(),
            [4, 1, 0, 2, 3]
        );
        assert_eq!(
            request(QueueSort::Unplayed, false).run(h).unwrap(),
            [0, 2, 3, 1, 4]
        );
    }
    #[test]
    #[ignore = "requires ffmpeg and the isolated metadata worker"]
    fn tagged_album_and_header_cache() -> anyhow::Result<()> {
        let folder = tempfile::tempdir()?;
        let file = folder.path().join("音轨.m4a");
        let status = std::process::Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "anullsrc",
                "-t",
                "1",
                "-metadata",
                "artist=Artist",
                "-metadata",
                "album=Album",
                "-metadata",
                "track=03/12",
                "-metadata",
                "disc=1/2",
                "-c:a",
                "aac",
            ])
            .arg(&file)
            .status()?;
        assert!(status.success());
        let cache = Mutex::new(Cache::default());
        let data = headers(&file, &cache).expect("isolated audio tags");
        assert_eq!(data.music.artist.as_deref(), Some("Artist"));
        assert_eq!(data.music.album.as_deref(), Some("Album"));
        assert_eq!((data.music.disc, data.music.track), (Some(1), Some(3)));
        assert!(Arc::ptr_eq(&data, &headers(&file, &cache).unwrap()));
        Ok(())
    }
    #[test]
    fn stale_and_revoked_sorts_are_cancelled() {
        let req = request(QueueSort::Size, false);
        let mut state = Sorting {
            job: Some(Job {
                progress: req.progress.clone(),
                revision: 1,
                total: 5,
            }),
            ..Default::default()
        };
        state.invalidate(2, false);
        assert!(req.run(Default::default()).is_none());
        let req = request(QueueSort::Music, false);
        req.revoked.store(true, Ordering::Release);
        assert!(req.run(Default::default()).is_none());
    }
}
