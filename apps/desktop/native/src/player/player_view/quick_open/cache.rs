//! Disposable, profile-local cache. Directory listings use fixed slots;
//! covers use a full path digest and share a separate byte budget.
mod covers;
mod managed;
pub(in crate::player) use managed::browser_cache_bytes;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};

use super::{Entry, EntryKind, Filter, Listing, Sort, previews};
use crate::player::browser_options::SortBy;

const DIRECTORY_BYTES: usize = 4 * 1024 * 1024;
const MIN_ENTRIES: usize = 256;
const COVER_SHARDS: u8 = 32;
const LEGACY_COVERS: u16 = 256;
const LISTINGS: u16 = 8;

pub(super) struct Slot {
    file: PathBuf,
    key: [u8; 32],
    limit: usize,
    previous: Option<PathBuf>,
}

impl Slot {
    fn new(
        root: &Path,
        kind: &str,
        path: &Path,
        stamp: SystemTime,
        size: u64,
        limit: usize,
        slots: u16,
    ) -> Option<Self> {
        let digest = Sha256::new()
            .chain_update(path.as_os_str().as_encoded_bytes())
            .finalize();
        let slot = u16::from_le_bytes([digest[0], digest[1]]) % slots;
        let key = Sha256::new()
            .chain_update(digest)
            .chain_update(
                stamp
                    .duration_since(SystemTime::UNIX_EPOCH)
                    .ok()?
                    .as_nanos()
                    .to_le_bytes(),
            )
            .chain_update(size.to_le_bytes())
            .finalize()
            .into();
        Some(Self {
            file: root.join(format!("{kind}-{slot}")),
            key,
            limit,
            previous: None,
        })
    }

    #[cfg(test)]
    pub(super) fn cover(root: &Path, path: &Path) -> Option<Self> {
        Self::cover_from_metadata(root, path, &fs::metadata(path).ok()?)
    }

    pub(super) fn cover_from_metadata(
        root: &Path,
        path: &Path,
        metadata: &fs::Metadata,
    ) -> Option<Self> {
        if !metadata.is_file() {
            return None;
        }
        let mut slot = Self::new(
            root,
            "cover",
            path,
            metadata.modified().ok()?,
            metadata.len(),
            previews::BYTES,
            LEGACY_COVERS,
        )?;
        // Old v2 covers remain readable until replaced. Never accept a cover
        // from the shared decoder, even if its path and timestamp still match.
        let digest = Sha256::digest(path.as_os_str().as_encoded_bytes());
        slot.previous = Some(slot.file);
        slot.file = root
            .join("covers")
            .join((digest[0] % COVER_SHARDS).to_string())
            .join(hex::encode(digest));
        slot.key = Sha256::new()
            .chain_update(b"cover-v2")
            .chain_update(slot.key)
            .finalize()
            .into();
        Some(slot)
    }

    pub(super) fn key(&self) -> [u8; 32] {
        self.key
    }

    fn read(&self) -> Option<Vec<u8>> {
        self.read_from(&self.file)
    }

    fn read_from(&self, path: &Path) -> Option<Vec<u8>> {
        let mut file = fs::File::open(path).ok()?;
        let mut expected = [0u8; 32];
        file.read_exact(&mut expected).ok()?;
        let mut data = Vec::new();
        file.take(self.limit as u64 + 1)
            .read_to_end(&mut data)
            .ok()?;
        if data.len() > self.limit || self.checksum(&data) != expected {
            return None;
        }
        Some(data)
    }

    fn checksum(&self, data: &[u8]) -> [u8; 32] {
        Sha256::new()
            .chain_update(self.key)
            .chain_update(data)
            .finalize()
            .into()
    }

    fn write(&self, data: &[u8]) -> std::io::Result<()> {
        if data.len() > self.limit {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        let root = self.file.parent().unwrap();
        fs::create_dir_all(root)?;
        let mut temp = tempfile::NamedTempFile::new_in(root)?;
        temp.write_all(&self.checksum(data))?;
        temp.write_all(data)?;
        temp.persist(&self.file)?;
        Ok(())
    }
}

pub(super) fn needs_metadata(sort: Sort) -> bool {
    matches!(sort.by, SortBy::Modified | SortBy::Size)
}

pub(super) struct DirectoryCache {
    slot: Slot,
    stamp: SystemTime,
}

impl DirectoryCache {
    pub(super) fn open(root: &Path, directory: &Path, sort: Sort) -> Option<Self> {
        // File contents can change without touching the parent directory.
        if needs_metadata(sort) || !previews::local_directory(directory) {
            return None;
        }
        let stamp = fs::metadata(directory).ok()?.modified().ok()?;
        let slot = Slot::new(
            root,
            "listing",
            directory,
            stamp,
            0,
            DIRECTORY_BYTES,
            LISTINGS,
        )?;
        Some(Self { slot, stamp })
    }

    pub(super) fn read(&self, directory: &Path, sort: Sort, filter: Filter) -> Option<Listing> {
        let data = self.slot.read()?;
        let (saved, rows): (Sort, Vec<(String, EntryKind)>) = serde_json::from_slice(&data).ok()?;
        // Opening a directory iterator checks listing access without walking its children.
        fs::read_dir(directory).ok()?;
        let entries = rows
            .into_iter()
            .map(|(name, kind)| {
                let child = Path::new(&name);
                if child.file_name()? != child.as_os_str() {
                    return None;
                }
                Some(Entry::new(directory.join(child), kind, None))
            })
            .collect::<Option<Vec<_>>>()?;
        if fs::metadata(directory).ok()?.modified().ok()? != self.stamp {
            return None;
        }
        Some(Listing::cached(entries, saved, sort, filter))
    }

    pub(super) fn save(&self, directory: &Path, listing: &Listing, sort: Sort) -> Option<()> {
        let entries = listing.all();
        if entries.len() < MIN_ENTRIES
            || fs::metadata(directory).ok()?.modified().ok()? != self.stamp
        {
            return None;
        }
        let rows = entries
            .iter()
            .map(|entry| Some((entry.path.file_name()?.to_str()?, entry.kind)))
            .collect::<Option<Vec<_>>>()?;
        let data = serde_json::to_vec(&(sort, rows)).ok()?;
        self.slot.write(&data).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::super::{BrowserOptions, QuickOpenMode, scan_directory};
    use super::*;

    #[test]
    fn folder_picker_and_file_picker_share_the_full_listing_only() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("media");
        let root = temp.path().join("cache");
        fs::create_dir_all(dir.join("series")).unwrap();
        fs::create_dir(dir.join(".hidden")).unwrap();
        fs::write(dir.join("film.mp4"), []).unwrap();
        fs::write(dir.join("song.wav"), []).unwrap();
        for n in 0..MIN_ENTRIES {
            fs::write(dir.join(format!("notes-{n}.txt")), []).unwrap();
        }
        let scan = |mode| {
            let filter = Filter::new(mode, BrowserOptions::default());
            scan_directory(&dir, Sort::default(), filter, Some(&root)).unwrap()
        };
        for cached in [false, true] {
            let folders = scan(QuickOpenMode::AppendFolder);
            assert_eq!(folders.from_cache, cached);
            assert_eq!(
                folders
                    .range(0, folders.len())
                    .map(|e| e.name.as_ref())
                    .collect::<Vec<_>>(),
                ["series", "film.mp4", "song.wav"]
            );
            assert_eq!(folders.media_indices().count(), 0);
            let files = scan(QuickOpenMode::Open);
            assert!(files.from_cache);
            assert_eq!(files.len(), MIN_ENTRIES + 3);
            assert_eq!(files.media_indices().count(), 2);
        }
    }

    #[test]
    fn warm_listing_reapplies_filters_and_rejects_changed_or_broken_data() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("media");
        let root = temp.path().join("cache");
        fs::create_dir(&dir).unwrap();
        for n in 0..MIN_ENTRIES {
            fs::write(dir.join(format!("Clip-{n}.mp4")), []).unwrap();
        }
        fs::create_dir(dir.join(".hidden")).unwrap();
        fs::create_dir(dir.join("folder")).unwrap();
        let filter = Filter::new(QuickOpenMode::Open, BrowserOptions::default());
        let sort = Sort::default();
        let scan = |filter| scan_directory(&dir, sort, filter, Some(&root)).unwrap();
        let first = scan(filter);
        assert_eq!(first.len(), MIN_ENTRIES + 1);
        let cache = DirectoryCache::open(&root, &dir, sort).unwrap();
        let warm = cache
            .read(
                &dir,
                sort,
                Filter {
                    only_media: true,
                    ..filter
                },
            )
            .unwrap();
        assert_eq!(warm.len(), MIN_ENTRIES);
        assert_eq!(warm.get(2).unwrap().name.as_ref(), "Clip-2.mp4");
        assert!(warm.needs_rescan(Sort {
            by: SortBy::Size,
            ..sort
        }));
        assert!(
            DirectoryCache::open(
                &root,
                &dir,
                Sort {
                    by: SortBy::Modified,
                    ..sort
                }
            )
            .is_none()
        );
        assert_eq!(
            scan(Filter {
                show_dot_folders: true,
                ..filter
            })
            .len(),
            MIN_ENTRIES + 2
        );
        fs::write(&cache.slot.file, [0; 45]).unwrap();
        assert!(cache.read(&dir, sort, filter).is_none());
        assert_eq!(scan(filter).len(), MIN_ENTRIES + 1);
        fs::rename(dir.join("Clip-1.mp4"), dir.join("new.wav")).unwrap();
        // Even if the filesystem timestamps have coarse granularity, reject a changed stamp.
        let fresh = DirectoryCache::open(&root, &dir, sort).unwrap();
        if fresh.stamp != cache.stamp {
            let refreshed = scan(filter);
            assert!(!refreshed.from_cache);
            assert!(
                refreshed
                    .all()
                    .iter()
                    .any(|entry| entry.name.as_ref() == "new.wav")
            );
        }
        let mut stale = fresh;
        stale.stamp = SystemTime::UNIX_EPOCH;
        assert!(stale.read(&dir, sort, filter).is_none());
    }

    #[test]
    fn covers_survive_legacy_collisions() {
        let dir = tempfile::tempdir().unwrap();
        let mut slots = std::collections::HashMap::new();
        let mut collision = false;
        for n in 0..=256 {
            let path = dir.path().join(format!("{n}.mp4"));
            fs::write(&path, []).unwrap();
            let slot = Slot::cover(dir.path(), &path).unwrap();
            if let Some(other) = slots.insert(slot.previous.clone().unwrap(), path.clone()) {
                let first = Slot::cover(dir.path(), &other).unwrap();
                first.write(b"one").unwrap();
                slot.write(b"two").unwrap();
                assert_eq!(
                    Slot::cover(dir.path(), &other).unwrap().read().unwrap(),
                    b"one"
                );
                assert_eq!(
                    Slot::cover(dir.path(), &path).unwrap().read().unwrap(),
                    b"two"
                );
                collision = true;
                break;
            }
        }
        assert!(collision);
    }

    #[test]
    fn cover_key_changes_on_replacement_and_bad_data_is_a_miss() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("video.mp4");
        fs::write(&path, [0; 4]).unwrap();
        let slot = || Slot::cover(temp.path(), &path).unwrap();
        slot().write(b"cover").unwrap();
        assert_eq!(slot().read().as_deref(), Some(&b"cover"[..]));
        fs::write(&path, [1; 8]).unwrap();
        assert!(slot().read().is_none());
        slot().write(b"new").unwrap();
        fs::write(slot().file, [1; 70]).unwrap();
        assert!(slot().read().is_none());
    }

    #[test]
    #[ignore = "time a synthetic large directory in separate test processes"]
    fn measure_large_directory() {
        let base =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../target/benchmarks/folder-open");
        let dir = base.join("fixture");
        if !dir.exists() {
            fs::create_dir_all(&dir).unwrap();
            for n in 1..=10_000 {
                fs::File::create_new(
                    dir.join(format!("OpenPlayer 2.1 - sample clip {n} 2026-12-13.mp4")),
                )
                .unwrap();
            }
        }
        let dir = dir.canonicalize().unwrap();
        let root = base.join("cache");
        let filter = Filter::new(QuickOpenMode::Open, BrowserOptions::default());
        let start = std::time::Instant::now();
        let listing = scan_directory(&dir, Sort::default(), filter, Some(&root)).unwrap();
        eprintln!(
            "{} entries, cached={}, elapsed={:?}",
            listing.len(),
            listing.from_cache,
            start.elapsed()
        );
        assert_eq!(listing.len(), 10000);
    }
}
