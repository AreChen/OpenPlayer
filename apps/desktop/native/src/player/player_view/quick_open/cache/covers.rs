//! JPEG is a disk representation only. GPUI and the private cache keep BGRA.
use std::{
    fs,
    io::{self, Cursor},
    path::{Path, PathBuf},
    sync::Mutex,
    time::SystemTime,
};

use image::{
    ColorType, ExtendedColorType, ImageDecoder, ImageEncoder,
    codecs::jpeg::{JpegDecoder, JpegEncoder},
};

use super::{
    COVER_SHARDS, Slot,
    previews::{BYTES, CoverInfo, HEIGHT, WIDTH},
};

const BUDGET: u64 = 64 * 1024 * 1024;
const LEGACY_HEADER: &[u8] = b"OPJ1";
const HEADER: &[u8] = b"OPJ2";
const QUALITY: u8 = 85;
const DIMENSIONS: (u32, u32) = (WIDTH as u32, HEIGHT as u32);

impl Slot {
    #[cfg(test)]
    pub(in super::super) fn disk_bytes(&self) -> u64 {
        fs::metadata(&self.file).unwrap().len()
    }

    pub(in super::super) fn read_cover(&self, with_duration: bool) -> Option<(Vec<u8>, CoverInfo)> {
        let previous = self.previous.as_deref()?;
        let (data, legacy_slot) = match self.read() {
            Some(data) => (data, false),
            None if with_duration => return None,
            None => (self.read_from(previous)?, true),
        };
        if let Some(data) = data.strip_prefix(HEADER) {
            let (info, jpeg) = data.split_first_chunk::<13>()?;
            let info = CoverInfo::decode(info)?;
            return Some((decode(jpeg)?, info));
        }
        // Upgrade pre-duration covers only as their cards become visible.
        // A zero duration in the new format means unknown, never a cache miss.
        if with_duration {
            return None;
        }
        // The slot checksum already binds the v2 decoder, path and source metadata.
        // Both previous layouts stored exactly one opaque BGRA frame.
        if data.len() == BYTES && data.as_chunks::<4>().0.iter().all(|p| p[3] == 255) {
            if self.store_cover(&data, None).is_ok() && legacy_slot {
                let _ = fs::remove_file(previous);
            }
            return Some((data, CoverInfo::default()));
        }
        Some((
            decode(data.strip_prefix(LEGACY_HEADER)?)?,
            CoverInfo::default(),
        ))
    }

    pub(in super::super) fn write_cover(&self, pixels: &[u8], info: CoverInfo) -> io::Result<()> {
        self.store_cover(pixels, Some(info))
    }

    fn store_cover(&self, pixels: &[u8], info: Option<CoverInfo>) -> io::Result<()> {
        let root = self
            .previous
            .as_deref()
            .and_then(Path::parent)
            .ok_or(io::ErrorKind::InvalidInput)?;
        let data = encode(pixels, info)?;
        // Encoding can run in parallel. Serialize only publication and accounting.
        static USAGE: Mutex<Option<Usage>> = Mutex::new(None);
        let mut usage = USAGE.lock().unwrap_or_else(|e| e.into_inner());
        self.write(&data)?;
        // Count the SHA-256 stored before the payload too. Replacements are
        // deliberately over-counted until the next exact measurement.
        let written = data.len() as u64 + 32;
        if let Some(state) = usage.as_mut()
            && state.root == root
            && state.bytes.saturating_add(written) <= BUDGET
            && state.writes < 256
        {
            state.bytes += written;
            state.writes += 1;
        } else {
            *usage = Some(Usage {
                root: root.to_owned(),
                bytes: trim(root, BUDGET),
                writes: 0,
            });
        }
        Ok(())
    }
}

fn encode(pixels: &[u8], info: Option<CoverInfo>) -> io::Result<Vec<u8>> {
    if pixels.len() != BYTES {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    // Collect whole pixels so the exact output length is known up front.
    let rgb = pixels
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&[b, g, r, _]| [r, g, b])
        .collect::<Vec<_>>()
        .into_flattened();
    let mut data = match info {
        Some(info) => [HEADER, &info.encode()].concat(),
        None => LEGACY_HEADER.to_vec(),
    };
    JpegEncoder::new_with_quality(&mut data, QUALITY)
        .write_image(&rgb, DIMENSIONS.0, DIMENSIONS.1, ExtendedColorType::Rgb8)
        .map_err(io::Error::other)?;
    Ok(data)
}

fn decode(data: &[u8]) -> Option<Vec<u8>> {
    let decoder = JpegDecoder::new(Cursor::new(data)).ok()?;
    if decoder.dimensions() != DIMENSIONS || decoder.color_type() != ColorType::Rgb8 {
        return None;
    }
    let mut rgb = vec![0; WIDTH * HEIGHT * 3];
    decoder.read_image(&mut rgb).ok()?;
    let bgra = rgb
        .as_chunks::<3>()
        .0
        .iter()
        .map(|&[r, g, b]| [b, g, r, 255])
        .collect::<Vec<_>>()
        .into_flattened();
    Some(bgra)
}

struct Usage {
    root: PathBuf,
    bytes: u64,
    writes: usize,
}

// Reconcile on the first write, periodically for other player instances and
// when near capacity. Leave headroom after eviction to avoid scanning per write.
fn trim(root: &Path, budget: u64) -> u64 {
    if !super::managed::directory(root).unwrap_or(false) {
        return 0;
    }
    let mut total = 0u64;
    let mut files = Vec::new();
    let mut collect = |dir: &Path, legacy: bool| {
        if !legacy && !super::managed::directory(dir).unwrap_or(false) {
            return;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if super::managed::cover(name, legacy)
                && let Ok(meta) = entry.metadata()
                && meta.is_file()
            {
                total = total.saturating_add(meta.len());
                files.push((
                    meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                    meta.len(),
                    entry.path(),
                ));
            }
        }
    };
    collect(root, true);
    let covers = root.join("covers");
    if super::managed::directory(&covers).unwrap_or(false) {
        for shard in 0..COVER_SHARDS {
            collect(&covers.join(shard.to_string()), false);
        }
    }
    if total > budget {
        files.sort_unstable_by_key(|f| f.0);
        for (_, size, file) in files {
            if total <= budget - budget / 16 {
                break;
            }
            if fs::remove_file(file).is_ok() {
                total = total.saturating_sub(size);
            }
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrates_both_bgra_layouts_and_restores_opaque_bgra() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let path = root.join("clip.mp4");
        fs::write(&path, []).unwrap();
        let pixels = [18u8, 93, 230, 255].repeat(WIDTH * HEIGHT);
        for old_layout in [true, false] {
            let slot = Slot::cover(root, &path).unwrap();
            let previous = slot.previous.as_ref().unwrap();
            if old_layout {
                let mut old = Slot::cover(root, &path).unwrap();
                old.file = previous.clone();
                old.write(&pixels).unwrap();
            } else {
                slot.write(&pixels).unwrap();
            }
            assert_eq!(slot.read_cover(false).unwrap().0, pixels);
            assert!(!previous.exists());
            let data = slot.read().unwrap();
            assert!(data.starts_with(b"OPJ1\xff\xd8"));
            assert!(data.len() < BYTES);
            let (loaded, _) = slot.read_cover(false).unwrap();
            assert_eq!(loaded.len(), BYTES);
            assert!(loaded.as_chunks::<4>().0.iter().all(|p| p[3] == 255
                && p[0].abs_diff(18) < 4
                && p[1].abs_diff(93) < 4
                && p[2].abs_diff(230) < 4));
            assert_eq!(slot.read().unwrap(), data, "hits must not re-encode JPEG");
            assert!(slot.read_cover(true).is_none());
            for duration in [Some(90_024), None] {
                let mut info = CoverInfo::default();
                info.duration_ms = duration;
                slot.write_cover(&loaded, info).unwrap();
                assert_eq!(slot.read_cover(true).unwrap().1, info);
            }
        }
    }

    #[test]
    fn damaged_wrong_size_or_replaced_covers_are_misses() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("clip.mp4");
        fs::write(&path, []).unwrap();
        let slot = Slot::cover(temp.path(), &path).unwrap();
        slot.write(b"OPJ1broken").unwrap();
        assert!(slot.read_cover(false).is_none());
        slot.write(b"OPJ2short").unwrap();
        assert!(slot.read_cover(true).is_none());
        let mut tiny = [HEADER, &[0; 13]].concat();
        JpegEncoder::new(&mut tiny)
            .write_image(&[0; 3], 1, 1, ExtendedColorType::Rgb8)
            .unwrap();
        slot.write(&tiny).unwrap();
        assert!(slot.read_cover(false).is_none());
        slot.write_cover(&[1, 2, 3, 255].repeat(WIDTH * HEIGHT), CoverInfo::default())
            .unwrap();
        fs::write(&path, [1]).unwrap();
        assert!(
            Slot::cover(temp.path(), &path)
                .unwrap()
                .read_cover(false)
                .is_none()
        );
    }

    #[test]
    fn byte_budget_spans_shards_and_legacy_without_deleting_other_files() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let old = root.join("cover-12");
        let keep = root.join("covers/1").join("a".repeat(64));
        let latest = root.join("covers/30").join("b".repeat(64));
        for (i, path) in [&old, &keep, &latest].into_iter().enumerate() {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            let f = fs::File::create(path).unwrap();
            f.set_len([600, 240, 180][i]).unwrap();
            f.set_modified(
                SystemTime::UNIX_EPOCH
                    + std::time::Duration::from_secs(1_600_000_000 + 10 * i as u64),
            )
            .unwrap();
        }
        let unrelated = [
            root.join("listing-1"),
            root.join("covers/1/keep.tmp"),
            root.join("cover-256"),
        ];
        for path in &unrelated {
            fs::write(path, [0; 512]).unwrap();
        }
        assert_eq!(trim(root, 1020), 1020);
        assert!(old.exists());
        assert_eq!(trim(root, 1000), 420);
        assert!(!old.exists());
        assert!(keep.exists() && latest.exists() && unrelated.iter().all(|p| p.exists()));
    }
}
