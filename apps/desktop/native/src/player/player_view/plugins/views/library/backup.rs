use super::{store::*, *};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use image::{ImageDecoder, ImageFormat, ImageReader, Limits};
use std::{
    collections::HashSet,
    io::{Cursor, Read, Write},
};

#[cfg(test)]
mod tests;

const FORMAT: &str = "openplayer.library.1";
const MAX_IMAGE: usize = 16 * 1024 * 1024;
const MAX_ARCHIVE: u64 = 512 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Archive {
    format: String,
    config: Config,
    records: Vec<Record>,
    artwork: BTreeMap<String, String>,
}

fn directory(store: &Store) -> Result<PathBuf> {
    let dir = store.path.with_extension("artwork");
    fs::create_dir_all(&dir)?;
    ensure!(
        fs::symlink_metadata(&dir)?.is_dir()
            && dir.canonicalize()?.parent()
                == Some(
                    store
                        .path
                        .parent()
                        .context("Invalid storage")?
                        .canonicalize()?
                        .as_path()
                ),
        "Invalid artwork directory"
    );
    Ok(dir)
}

fn file(path: &Path, limit: u64) -> Result<fs::File> {
    let metadata = fs::symlink_metadata(path)?;
    ensure!(
        metadata.is_file() && metadata.len() <= limit,
        "Invalid file or size"
    );
    Ok(fs::File::open(path)?)
}

fn image_bytes(path: &Path) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file(path, MAX_IMAGE as u64)?
        .take(MAX_IMAGE as u64 + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= MAX_IMAGE, "Image too large");
    Ok(bytes)
}

fn validate_image(bytes: &[u8]) -> Result<()> {
    ensure!(bytes.len() <= MAX_IMAGE, "Image too large");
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
    let decoder = reader.into_decoder()?;
    let (w, h) = decoder.dimensions();
    ensure!(
        w > 0 && h > 0 && u64::from(w) * u64::from(h) <= 16_777_216,
        "Image dimensions out of range"
    );
    image::DynamicImage::from_decoder(decoder)?;
    Ok(())
}

pub(super) fn artwork(store: &Store, id: &str) -> Result<Vec<u8>> {
    ensure!(
        id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()),
        "Invalid image"
    );
    let bytes = image_bytes(&directory(store)?.join(id))?;
    ensure!(hex::encode(Sha256::digest(&bytes)) == id, "Image changed");
    Ok(bytes)
}

// Stage checked files under the same directory for atomic, no-overwrite publication.
fn stage_image(store: &Store, id: &str, bytes: &[u8]) -> Result<Option<tempfile::NamedTempFile>> {
    ensure!(
        hex::encode(Sha256::digest(bytes)) == id,
        "Invalid image hash"
    );
    validate_image(bytes)?;
    let dir = directory(store)?;
    if dir.join(id).try_exists()? {
        artwork(store, id)?;
        return Ok(None);
    }
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    temp.write_all(bytes)?;
    Ok(Some(temp))
}

fn valid_reference(locator: &str, source: &Source) -> bool {
    if locator.is_empty() || locator.len() > 32768 || locator.chars().any(char::is_control) {
        return false;
    }
    if source.local() {
        // Reject both platforms' roots, traversal and Windows alternate streams
        // before the media root is known, even when restoring on another OS.
        return locator.split(['/', '\\']).all(|part| {
            !matches!(part, "" | "." | "..") && !part.contains(':') && !part.ends_with([' ', '.'])
        }) && previews::is_video_file(Path::new(locator));
    }
    if source.protocol == "openlist-media" {
        let mut parts = locator.split(':');
        return parts
            .next()
            .is_some_and(|s| s.parse::<u64>().is_ok_and(|v| v > 0))
            && parts
                .next()
                .is_none_or(|s| s.parse::<u32>().is_ok_and(|v| v > 0))
            && parts.next().is_none();
    }
    !locator.contains([':', '\\', '?', '#'])
        && !locator.starts_with("//")
        && !locator.split('/').any(|part| matches!(part, "." | ".."))
}

fn portable_options(config: &mut Config) {
    config.options.retain(|key, value| {
        matches!(
            key.as_str(),
            "density" | "layout" | "language" | "home" | "sort" | "spoilers" | "autoplay" | "skip"
        ) && value.len() <= 128
            && value
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_-,".contains(&c))
    });
    config.excluded.clear();
}

fn portable_source(source: &mut Source, servers: bool) -> Result<()> {
    source.status.clear();
    source.authenticated = false;
    source.sync = false;
    if source.local() {
        source.root.clear();
        ensure!(source.account.is_empty(), "Invalid local source");
    } else {
        ensure!(
            matches!(
                source.protocol.as_str(),
                "jellyfin" | "openlist" | "openlist-media" | "webdav" | "plugin"
            ) && (source.root.is_empty() || valid_reference(&source.root, source)),
            "Invalid remote source"
        );
    }
    if source.local() || !servers || source.endpoint.is_empty() {
        source.endpoint.clear();
        source.username.clear();
    } else {
        openplayer_sources::endpoint(&source.endpoint)?;
        if source.connection() {
            ensure!(
                source.id
                    == key(
                        's',
                        &[
                            &source.declaration,
                            &source.protocol,
                            &source.endpoint,
                            &source.username
                        ]
                    ),
                "Invalid connection identity"
            );
        }
    }
    Ok(())
}

fn portable_record(row: &mut Record) {
    // Sidecar paths belong to the old root. Resolve them again after remapping.
    // The image loader accepts only validated TMDB URLs for downloaded art.
    for location in [
        &mut row.meta.poster,
        &mut row.meta.backdrop,
        &mut row.meta.series_poster,
        &mut row.meta.series_backdrop,
    ] {
        let allowed = location
            .strip_prefix("https://image.tmdb.org/t/p/")
            .and_then(|path| path.split_once('/'))
            .is_some_and(|(size, file)| {
                matches!(size, "w500" | "w1280" | "original")
                    && file
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            });
        if !allowed {
            location.clear();
        }
    }
    row.meta.seasons.clear();
    row.meta.episodes.clear();
    row.signature.clear();
    row.has_poster = false;
    row.series_id.clear();
    row.season_id.clear();
}

fn export(store: &Store, folder: &Path, history: bool, images: bool, servers: bool) -> Result<()> {
    let mut archive = {
        let data = store.read()?;
        Archive {
            format: FORMAT.into(),
            config: data.config.clone(),
            records: data.records.values().cloned().collect(),
            artwork: Default::default(),
        }
    };
    portable_options(&mut archive.config);
    for source in archive.config.sources.values_mut() {
        portable_source(source, servers)?;
    }
    let mut image_bytes = 0u64;
    for row in &mut archive.records {
        let source = archive
            .config
            .sources
            .get(&row.source)
            .context("Missing source")?;
        ensure!(
            valid_reference(&row.locator, source),
            "Invalid media reference"
        );
        portable_record(row);
        if !history {
            row.played = 0;
            row.duration = 0;
            row.position = 0;
            row.watched = false;
            row.favorite = false;
        }
        for id in [&mut row.custom_cover, &mut row.custom_backdrop] {
            if !images {
                id.clear();
            } else if !id.is_empty() && !archive.artwork.contains_key(id) {
                let bytes = artwork(store, id)?;
                validate_image(&bytes)?;
                let data = STANDARD.encode(bytes);
                image_bytes += data.len() as u64;
                ensure!(image_bytes <= MAX_ARCHIVE, "Archive too large");
                archive.artwork.insert(id.clone(), data);
            }
        }
    }
    let file = folder.join(format!("OpenPlayer-{}.oplibrary", now()));
    let mut temp = tempfile::NamedTempFile::new_in(folder)?;
    {
        let mut writer = std::io::BufWriter::new(&mut temp);
        serde_json::to_writer(&mut writer, &archive)?;
        writer.flush()?;
    }
    ensure!(
        temp.as_file().metadata()?.len() <= MAX_ARCHIVE,
        "Archive too large"
    );
    temp.as_file().sync_all()?;
    temp.persist_noclobber(file)?;
    Ok(())
}

impl Archive {
    fn validate(&mut self) -> Result<()> {
        ensure!(
            self.format == FORMAT && self.config.sources.len() <= 1024,
            "Unsupported archive"
        );
        portable_options(&mut self.config);
        for (id, source) in &mut self.config.sources {
            ensure!(
                source.id == *id
                    && id.len() == 33
                    && id.starts_with('s')
                    && id[1..].bytes().all(|b| b.is_ascii_hexdigit()),
                "Invalid source"
            );
            portable_source(source, true)?;
            source.status = "Reconnect".into();
        }
        for child in self
            .config
            .sources
            .values()
            .filter(|s| !s.account.is_empty())
        {
            let account = self
                .config
                .sources
                .get(&child.account)
                .context("Missing account")?;
            ensure!(
                account.connection()
                    && account.protocol == child.protocol
                    && account.declaration == child.declaration
                    && account.endpoint == child.endpoint
                    && account.username == child.username
                    && child.id == key('s', &[&child.account, &child.root]),
                "Invalid account binding"
            );
        }
        let mut records = HashSet::new();
        let mut images = HashSet::new();
        for row in &mut self.records {
            row.validate()?;
            ensure!(records.insert(row.id.clone()), "Duplicate media record");
            let source = self
                .config
                .sources
                .get(&row.source)
                .context("Missing source")?;
            ensure!(
                valid_reference(&row.locator, source),
                "Unsafe file reference"
            );
            row.missing = true;
            portable_record(row);
            for id in [&row.custom_cover, &row.custom_backdrop] {
                if !id.is_empty() {
                    ensure!(self.artwork.contains_key(id), "Missing custom image");
                    images.insert(id);
                }
            }
        }
        ensure!(self.artwork.len() == images.len(), "Unexpected artwork");
        for (name, ids) in &self.config.collections {
            ensure!(
                !name.trim().is_empty()
                    && name.len() <= 128
                    && ids.iter().all(|id| records.contains(id)),
                "Invalid collection"
            );
        }
        Ok(())
    }
}

fn restore(store: &Store, path: &Path) -> Result<()> {
    ensure!(
        path.extension().is_some_and(|e| e == "oplibrary"),
        "Select a supported .oplibrary file"
    );
    let reader = std::io::BufReader::new(file(path, MAX_ARCHIVE)?.take(MAX_ARCHIVE + 1));
    let mut archive: Archive = serde_json::from_reader(reader)?;
    archive.validate()?;
    let mut staged = Vec::new();
    for (id, data) in archive.artwork {
        ensure!(data.len() <= MAX_IMAGE.div_ceil(3) * 4, "Image too large");
        if let Some(file) = stage_image(store, &id, &STANDARD.decode(data)?)? {
            staged.push((id, file.into_temp_path()));
        }
    }
    store.change(|old, patch| {
        for (id, source) in archive.config.sources {
            if let Some(current) = old.config.sources.get(&id) {
                ensure!(
                    current.protocol == source.protocol
                        && current.account == source.account
                        && current.declaration == source.declaration,
                    "Source identity conflict"
                );
                continue;
            }
            patch.config.sources.insert(id, source);
        }
        for row in archive.records {
            if !old.records.contains_key(&row.id) && !old.config.excluded.contains(&row.id) {
                patch.put(row);
            }
        }
        for (name, members) in archive.config.collections {
            let group = patch.config.collections.entry(name).or_default();
            let mut seen = group.iter().cloned().collect::<HashSet<_>>();
            group.extend(
                members
                    .into_iter()
                    .filter(|id| !old.config.excluded.contains(id) && seen.insert(id.clone())),
            );
        }
        for (name, value) in archive.config.options {
            patch.config.options.entry(name).or_insert(value);
        }
        let needed = patch
            .edits
            .values()
            .flatten()
            .flat_map(|r| [&r.custom_cover, &r.custom_backdrop])
            .collect::<HashSet<_>>();
        for (id, file) in staged {
            if needed.contains(&id) {
                file.persist_noclobber(directory(store)?.join(id))?;
            }
        }
        Ok(())
    })
}

fn relocate(store: &Store, id: &str, path: &Path) -> Result<()> {
    let root = path.canonicalize()?;
    ensure!(root.is_dir(), "Select a folder");
    let (mut source, records) = {
        let index = store.read()?;
        let source = index.source(id)?.clone();
        ensure!(source.local(), "Local media only");
        let rows = index
            .records
            .values()
            .filter(|r| r.source == id)
            .map(|row| (row.id.clone(), row.locator.clone()))
            .collect::<Vec<_>>();
        (source, rows)
    };
    let previous = source.root.clone();
    source.root = root.to_str().context("Invalid path")?.into();
    let mut states = Vec::with_capacity(records.len());
    for (id, locator) in records {
        let row = Record {
            source: source.id.clone(),
            locator,
            ..Default::default()
        };
        ensure!(
            valid_reference(&row.locator, &source),
            "Unsafe file reference"
        );
        states.push((id, source.path(&row).is_err()));
    }
    store.change(|old, patch| {
        ensure!(old.source(id)?.root == previous, "Source changed");
        let current = patch.config.sources.get_mut(id).context("Missing source")?;
        current.root = source.root;
        current.status.clear();
        for (id, missing) in states {
            if let Some(current) = old.records.get(&id) {
                let mut row = current.clone();
                row.missing = missing;
                portable_record(&mut row);
                patch.put(row);
            }
        }
        Ok(())
    })
}

pub(super) fn execute(store: &Store, action: &CatalogAction, path: &Path) -> Result<()> {
    match action {
        CatalogAction::Picture { id, backdrop } => {
            let bytes = image_bytes(path)?;
            let name = hex::encode(Sha256::digest(&bytes));
            let staged = stage_image(store, &name, &bytes)?;
            store.update(id, |r| {
                if let Some(file) = staged {
                    file.persist_noclobber(directory(store)?.join(&name))?;
                }
                if *backdrop {
                    r.custom_backdrop = name
                } else {
                    r.custom_cover = name
                }
                Ok(())
            })
        }
        CatalogAction::Export {
            history,
            artwork,
            servers,
        } => export(store, path, *history, *artwork, *servers),
        CatalogAction::Restore => restore(store, path),
        CatalogAction::Relocate { source } => relocate(store, source, path),
        _ => anyhow::bail!("Unexpected operation"),
    }
}
