//! Worker-side thumbnail cache. Cache keys must include the caller's source,
//! account and image revision. Original and manual image files are never inputs
//! to disk eviction.
use anyhow::{Result, ensure};
use image::{
    DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, RgbaImage,
    codecs::jpeg::JpegEncoder,
};
use parking_lot::Mutex;
use reqwest::{blocking::Client, redirect::Policy};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{Cursor, Read},
    path::{Path, PathBuf},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};

pub const DEFAULT_MEMORY_BYTES: u64 = 64 * 1024 * 1024;
pub const DEFAULT_DISK_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_BYTES: u64 = 16 * 1024 * 1024;
const MAX_PIXELS: u64 = 16_777_216;
const MAX_EDGE: u32 = 4096;
const SUBDIR: &str = "openplayer-thumbnails-v1";

/// Only accept the CDN paths produced by the metadata client. Validate before
/// sending, with no redirects, no credentials and no caller-supplied headers.
pub fn tmdb_image(url: &str) -> Result<Vec<u8>> {
    let allowed = url
        .strip_prefix("https://image.tmdb.org/t/p/")
        .and_then(|path| path.split_once('/'))
        .is_some_and(|(size, file)| {
            matches!(
                size,
                "w185" | "w342" | "w500" | "w780" | "w1280" | "original"
            ) && file.split_once('.').is_some_and(|(stem, ext)| {
                matches!(ext, "jpg" | "png" | "webp" | "jpeg")
                    && !stem.is_empty()
                    && stem.len() <= 128
                    && stem
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
            })
        });
    ensure!(allowed, "Invalid TMDB image URL");
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    {
        let mut last = LAST.lock();
        if let Some(instant) = *last {
            std::thread::sleep(Duration::from_millis(100).saturating_sub(instant.elapsed()));
        }
        *last = Some(Instant::now());
    }
    let client = Client::builder()
        .timeout(Duration::from_secs(15))
        .connect_timeout(Duration::from_secs(5))
        .redirect(Policy::none())
        .build()?;
    let response = client.get(url).send()?;
    ensure!(
        response.status().as_u16() == 200,
        "TMDB image HTTP {}",
        response.status()
    );
    bounded(response)
}

fn bounded(data: impl Read) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    data.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= MAX_BYTES, "Image exceeds size limit");
    Ok(bytes)
}

fn decode(bytes: &[u8], width: u32) -> Result<DynamicImage> {
    ensure!(bytes.len() as u64 <= MAX_BYTES, "Image exceeds size limit");
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    ensure!(
        matches!(
            reader.format(),
            Some(ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP)
        ),
        "Unsupported image"
    );
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    let (w, h) = decoder.dimensions();
    ensure!(
        w > 0 && h > 0 && u64::from(w) * u64::from(h) <= MAX_PIXELS,
        "Image exceeds pixel limit"
    );
    let orientation = decoder.orientation()?;
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    if image.width() > width || image.height() > MAX_EDGE {
        image = image.thumbnail(width, MAX_EDGE);
    }
    Ok(image)
}

#[derive(Clone)]
pub struct ArtworkCache {
    inner: Arc<Cache>,
}

struct Cache {
    dir: PathBuf,
    memory_bytes: u64,
    disk_bytes: u64,
    // Limit concurrent decodes and coalesce repeated requests for one key.
    workers: [Mutex<()>; 4],
    id: u64,
    memory: Arc<Mutex<Memory>>,
    disk: Mutex<Option<Disk>>,
    generation: AtomicU64,
}

// The hash alone is not a namespace. Two libraries can share a budget
// without ever sharing an image or clearing one another's entries.
type ImageKey = (u64, [u8; 32]);

#[derive(Default)]
struct Memory {
    memory: HashMap<ImageKey, (u64, Arc<RgbaImage>)>,
    used: u64,
    clock: u64,
}

impl Memory {
    fn release(&mut self, id: u64) {
        self.memory.retain(|(owner, _), (_, image)| {
            if *owner != id {
                return true;
            }
            self.used -= image.len() as u64;
            false
        });
    }

    fn hit(&mut self, key: &ImageKey) -> Option<Arc<RgbaImage>> {
        let (last, image) = self.memory.get_mut(key)?;
        self.clock += 1;
        *last = self.clock;
        Some(image.clone())
    }

    fn remember(&mut self, key: ImageKey, image: Arc<RgbaImage>, budget: u64) {
        let size = image.len() as u64;
        if size > budget || self.memory.contains_key(&key) {
            return;
        }
        while self.used + size > budget {
            let Some(oldest) = self
                .memory
                .iter()
                .min_by_key(|(_, (last, _))| last)
                .map(|(key, _)| *key)
            else {
                break;
            };
            if let Some((_, old)) = self.memory.remove(&oldest) {
                self.used -= old.len() as u64;
            }
        }
        self.used += size;
        self.clock += 1;
        self.memory.insert(key, (self.clock, image));
    }
}

#[derive(Default)]
struct Disk {
    entries: HashMap<String, (SystemTime, u64)>,
    used: u64,
}

fn check_directory(dir: &Path) -> Result<()> {
    fs::create_dir_all(dir)?;
    ensure!(
        fs::symlink_metadata(dir)?.is_dir()
            && dir.canonicalize()?.parent()
                == Some(dir.parent().unwrap().canonicalize()?.as_path()),
        "Invalid thumbnail directory"
    );
    Ok(())
}

impl Disk {
    fn scan(dir: &Path) -> Result<Self> {
        check_directory(dir)?;
        let mut disk = Self::default();
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(hash) = name.to_str().and_then(|s| s.strip_suffix(".jpg")) else {
                continue;
            };
            if hash.len() != 64
                || !hash.bytes().all(|b| b.is_ascii_hexdigit())
                || !entry.file_type()?.is_file()
            {
                continue;
            }
            let meta = entry.metadata()?;
            disk.entries.insert(
                name.to_string_lossy().into_owned(),
                (meta.modified()?, meta.len()),
            );
            disk.used += meta.len();
        }
        Ok(disk)
    }

    fn trim(&mut self, dir: &Path, budget: u64) -> Result<()> {
        if self.used <= budget && budget > 0 {
            return Ok(());
        }
        let mut oldest: Vec<_> = self
            .entries
            .iter()
            .map(|(key, (last, _))| (*last, key.clone()))
            .collect();
        oldest.sort_unstable();
        for (_, name) in oldest {
            if budget > 0 && self.used <= budget {
                break;
            }
            self.remove(dir, &name)?;
        }
        Ok(())
    }

    fn remove(&mut self, dir: &Path, name: &str) -> Result<()> {
        if let Err(error) = fs::remove_file(dir.join(name))
            && error.kind() != std::io::ErrorKind::NotFound
        {
            return Err(error.into());
        }
        if let Some((_, size)) = self.entries.remove(name) {
            self.used -= size;
        }
        Ok(())
    }

    fn read(dir: &Path, name: &str, width: u32) -> Option<DynamicImage> {
        let path = dir.join(name);
        if !fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
            return None;
        }
        let file = File::open(path).ok()?;
        let bytes = bounded(&file).ok()?;
        let _ = file.set_modified(SystemTime::now());
        drop(file);
        decode(&bytes, width).ok()
    }

    fn save(&mut self, dir: &Path, name: &str, jpeg: &[u8], budget: u64) -> Result<()> {
        use std::io::Write;
        let size = jpeg.len() as u64;
        if size > budget || size > MAX_BYTES {
            return Ok(());
        }
        if self.entries.contains_key(name) {
            self.remove(dir, name)?;
        }
        // Amortize the directory-wide LRU sort over multiple cache misses.
        if self.used > budget - size {
            self.trim(dir, (budget - size).saturating_sub(budget / 20))?;
        }
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        temp.write_all(jpeg)?;
        temp.persist_noclobber(dir.join(name))?;
        self.entries.insert(name.into(), (SystemTime::now(), size));
        self.used += size;
        Ok(())
    }
}

impl Cache {
    fn disk<'a>(&self, slot: &'a mut Option<Disk>) -> Result<&'a mut Disk> {
        if slot.is_none() {
            let mut disk = Disk::scan(&self.dir)?;
            disk.trim(&self.dir, self.disk_bytes)?;
            *slot = Some(disk);
        } else {
            check_directory(&self.dir)?;
        }
        Ok(slot.as_mut().unwrap())
    }

    fn read(&self, name: &str, width: u32) -> Option<DynamicImage> {
        if self.disk_bytes == 0 {
            return None;
        }
        {
            let mut slot = self.disk.lock();
            let disk = self.disk(&mut slot).ok()?;
            let (last, _) = disk.entries.get_mut(name)?;
            *last = SystemTime::now();
        }
        // Concurrent eviction is just a miss. Never hold the LRU or disk
        // index lock over a file read or a JPEG decode.
        Disk::read(&self.dir, name, width)
    }
}

impl Drop for Cache {
    fn drop(&mut self) {
        self.memory.lock().release(self.id);
    }
}

impl ArtworkCache {
    /// The directory is a parent for a private thumbnail namespace. A zero
    /// budget disables the corresponding tier. No I/O occurs in this constructor.
    pub fn new(dir: PathBuf, memory_bytes: u64, disk_bytes: u64) -> Self {
        Self::with_pool(dir, memory_bytes, disk_bytes, Arc::default())
    }

    /// Share a single decoded-image budget across all desktop libraries.
    pub fn shared(dir: PathBuf, disk_bytes: u64) -> Self {
        static POOL: OnceLock<Arc<Mutex<Memory>>> = OnceLock::new();
        Self::with_pool(
            dir,
            DEFAULT_MEMORY_BYTES,
            disk_bytes,
            POOL.get_or_init(Arc::default).clone(),
        )
    }

    fn with_pool(
        dir: PathBuf,
        memory_bytes: u64,
        disk_bytes: u64,
        memory: Arc<Mutex<Memory>>,
    ) -> Self {
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        Self {
            inner: Arc::new(Cache {
                dir: dir.join(SUBDIR),
                memory_bytes,
                disk_bytes,
                workers: Default::default(),
                id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
                memory,
                disk: Mutex::default(),
                generation: AtomicU64::default(),
            }),
        }
    }

    /// Run on a worker. The loader should read one bounded source without
    /// re-entering this cache. Disk failures still allow in-memory display.
    pub fn get_or_load(
        &self,
        key: &str,
        width: u32,
        load: impl FnOnce() -> Result<Vec<u8>>,
    ) -> Result<Arc<RgbaImage>> {
        ensure!(
            !key.is_empty() && (1..=MAX_EDGE).contains(&width),
            "Invalid artwork key or width"
        );
        let cache = &self.inner;
        let hash = Sha256::new()
            .chain_update(width.to_le_bytes())
            .chain_update(key)
            .finalize();
        let key = (cache.id, <[u8; 32]>::from(hash));
        let generation = cache.generation.load(Ordering::Acquire);
        if let Some(image) = cache.memory.lock().hit(&key) {
            return Ok(image);
        }
        let _worker = cache.workers[key.1[0] as usize % cache.workers.len()].lock();
        if let Some(image) = cache.memory.lock().hit(&key) {
            return Ok(image);
        }
        let name = format!("{}.jpg", hex::encode(key.1));
        let cached = cache.read(&name, width);
        let mut jpeg = Vec::new();
        let image = if let Some(image) = cached {
            image
        } else {
            let image = decode(&load()?, width)?;
            if cache.disk_bytes > 0 {
                JpegEncoder::new_with_quality(&mut jpeg, 86).encode_image(&image.to_rgb8())?;
            }
            image
        };
        let pixels = Arc::new(image.into_rgba8());
        if !jpeg.is_empty() {
            let mut slot = cache.disk.lock();
            if generation == cache.generation.load(Ordering::Acquire)
                && let Ok(disk) = cache.disk(&mut slot)
            {
                let _ = disk.save(&cache.dir, &name, &jpeg, cache.disk_bytes);
            }
        }
        let mut memory = cache.memory.lock();
        if generation == cache.generation.load(Ordering::Acquire) {
            memory.remember(key, pixels.clone(), cache.memory_bytes);
        }
        Ok(pixels)
    }

    /// Recount on disk and honor the current budget after a restart.
    pub fn usage(&self) -> Result<u64> {
        let mut slot = self.inner.disk.lock();
        *slot = None;
        Ok(self.inner.disk(&mut slot)?.used)
    }

    /// Decoded RGBA bytes retained for this library. Callers may hold other Arcs.
    pub fn memory_usage(&self) -> u64 {
        self.inner
            .memory
            .lock()
            .memory
            .iter()
            .filter(|((id, _), _)| *id == self.inner.id)
            .map(|(_, (_, image))| image.len() as u64)
            .sum()
    }

    /// Discard decoded images and invalidate pending loads without disk I/O.
    pub fn release_memory(&self) {
        let mut memory = self.inner.memory.lock();
        self.inner.generation.fetch_add(1, Ordering::AcqRel);
        memory.release(self.inner.id);
    }

    pub fn clear(&self) -> Result<()> {
        let mut slot = self.inner.disk.lock();
        self.release_memory();
        *slot = None;
        Disk::scan(&self.inner.dir)?.trim(&self.inner.dir, 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oldest_owner_yields_space_at_combined_budget() {
        let mut pool = Memory::default();
        let image = Arc::new(RgbaImage::new(8, 8));
        let budget = image.len() as u64;
        pool.remember((1, [0; 32]), image.clone(), budget);
        pool.remember((2, [0; 32]), image, budget);
        assert!(pool.hit(&(1, [0; 32])).is_none());
        assert!(pool.hit(&(2, [0; 32])).is_some());
        assert_eq!(pool.used, budget);
    }
}
