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
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};

pub const DEFAULT_MEMORY_BYTES: u64 = 128 * 1024 * 1024;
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
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    memory: HashMap<String, (u64, Arc<RgbaImage>)>,
    used: u64,
    clock: u64,
    generation: u64,
    disk: Option<Disk>,
}

impl State {
    fn hit(&mut self, key: &str) -> Option<Arc<RgbaImage>> {
        let (last, image) = self.memory.get_mut(key)?;
        self.clock += 1;
        *last = self.clock;
        Some(image.clone())
    }

    fn remember(&mut self, key: String, image: Arc<RgbaImage>, budget: u64) {
        let size = image.len() as u64;
        if size > budget {
            return;
        }
        while self.used + size > budget {
            let Some(oldest) = self
                .memory
                .iter()
                .min_by_key(|(_, (last, _))| last)
                .map(|(key, _)| key.clone())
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

    fn read(&mut self, dir: &Path, name: &str, width: u32) -> Option<DynamicImage> {
        let (last, _) = self.entries.get_mut(name)?;
        let path = dir.join(name);
        if !fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
            return None;
        }
        let file = File::open(path).ok()?;
        let bytes = bounded(&file).ok()?;
        let image = decode(&bytes, width).ok()?;
        *last = SystemTime::now();
        let _ = file.set_modified(*last);
        Some(image)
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
        self.trim(dir, budget - size)?;
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        temp.write_all(jpeg)?;
        temp.persist_noclobber(dir.join(name))?;
        self.entries.insert(name.into(), (SystemTime::now(), size));
        self.used += size;
        Ok(())
    }
}

impl Cache {
    fn disk<'a>(&self, state: &'a mut State) -> Result<&'a mut Disk> {
        if state.disk.is_none() {
            let mut disk = Disk::scan(&self.dir)?;
            disk.trim(&self.dir, self.disk_bytes)?;
            state.disk = Some(disk);
        } else {
            check_directory(&self.dir)?;
        }
        Ok(state.disk.as_mut().unwrap())
    }
}

impl ArtworkCache {
    /// The directory is a parent for a private thumbnail namespace. A zero
    /// budget disables the corresponding tier. No I/O occurs in this constructor.
    pub fn new(dir: PathBuf, memory_bytes: u64, disk_bytes: u64) -> Self {
        Self {
            inner: Arc::new(Cache {
                dir: dir.join(SUBDIR),
                memory_bytes,
                disk_bytes,
                workers: Default::default(),
                state: Default::default(),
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
        let name = format!("{}.jpg", hex::encode(hash));
        if let Some(image) = cache.state.lock().hit(&name) {
            return Ok(image);
        }
        let _worker = cache.workers[hash[0] as usize % cache.workers.len()].lock();
        let (generation, cached) = {
            let mut state = cache.state.lock();
            if let Some(image) = state.hit(&name) {
                return Ok(image);
            }
            let image = if cache.disk_bytes > 0 {
                cache
                    .disk(&mut state)
                    .ok()
                    .and_then(|d| d.read(&cache.dir, &name, width))
            } else {
                None
            };
            (state.generation, image)
        };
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
        let mut state = cache.state.lock();
        if generation == state.generation {
            if !jpeg.is_empty()
                && let Ok(disk) = cache.disk(&mut state)
            {
                let _ = disk.save(&cache.dir, &name, &jpeg, cache.disk_bytes);
            }
            state.remember(name, pixels.clone(), cache.memory_bytes);
        }
        Ok(pixels)
    }

    /// Recount on disk and honor the current budget after a restart.
    pub fn usage(&self) -> Result<u64> {
        let mut state = self.inner.state.lock();
        state.disk = None;
        Ok(self.inner.disk(&mut state)?.used)
    }

    /// Decoded RGBA bytes retained by the cache. Callers may hold other Arcs.
    pub fn memory_usage(&self) -> u64 {
        self.inner.state.lock().used
    }

    pub fn clear(&self) -> Result<()> {
        let mut state = self.inner.state.lock();
        state.memory.clear();
        state.used = 0;
        state.generation += 1;
        state.disk = None;
        Disk::scan(&self.inner.dir)?.trim(&self.inner.dir, 0)
    }
}
