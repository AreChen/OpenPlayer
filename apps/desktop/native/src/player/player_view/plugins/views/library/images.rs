use super::*;
use futures_util::{StreamExt, stream};
use gpui::RenderImage;
use image::Frame;
use openplayer_metadata::{ArtworkCache, DEFAULT_DISK_BYTES, tmdb_image};

fn cache(store: &Store) -> Result<ArtworkCache> {
    let limit = store
        .read()?
        .config
        .options
        .get("cache")
        .and_then(|n| n.parse::<u64>().ok())
        .map(|gib| gib.min(16) * 1024 * 1024 * 1024)
        .unwrap_or(DEFAULT_DISK_BYTES);
    let mut slot = store.artwork.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((budget, cache)) = &*slot
        && limit == *budget
    {
        return Ok(cache.clone());
    }
    let cache = ArtworkCache::shared(store.path.with_extension("thumbnails"), limit);
    *slot = Some((limit, cache.clone()));
    Ok(cache)
}
impl bridge::Active {
    pub(in crate::player::player_view::plugins::views) fn release_artwork(&self) {
        let slot = self.store.artwork.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, cache)) = &*slot {
            cache.release_memory();
        }
    }
}
pub(super) fn clear(store: &Store) -> Result<()> {
    cache(store)?.clear()
}
pub(super) fn usage(store: &Store) -> Result<u64> {
    cache(store)?.usage()
}

enum Image {
    Loaded(Arc<RenderImage>),
    Frame(PathBuf),
}

fn show_art(
    provider: &dyn openplayer_sources::Provider,
    record: &Record,
    wide: bool,
) -> Result<Vec<u8>> {
    // Existing indexes may only know the episode ID. Resolve its parent on a
    // cache miss, never by matching the title or inspecting a playback stream.
    let parent;
    let (series, season) = if record.series_id.is_empty() {
        parent = provider.metadata(&record.locator)?;
        ensure!(
            parent.id == record.locator && parent.kind == "Episode",
            "Invalid episode"
        );
        (parent.series_id.as_str(), parent.season_id.as_str())
    } else {
        (record.series_id.as_str(), record.season_id.as_str())
    };
    if !series.is_empty() {
        if wide && let Ok(bytes) = provider.backdrop(series) {
            return Ok(bytes);
        }
        if let Ok(bytes) = provider.poster(series) {
            return Ok(bytes);
        }
    }
    ensure!(!season.is_empty(), "No series poster");
    Ok(provider.poster(season)?)
}

fn artwork_location(record: &Record, series: bool, wide: bool) -> &str {
    let meta = &record.meta;
    if series {
        if wide && !meta.series_backdrop.is_empty() {
            return &meta.series_backdrop;
        }
        if !meta.series_poster.is_empty() {
            return &meta.series_poster;
        }
    } else if wide && !meta.backdrop.is_empty() {
        return &meta.backdrop;
    }
    &meta.poster
}

fn load(catalog: &bridge::Active, id: &str) -> Result<Image> {
    let store = &catalog.store;
    let handle = id.strip_prefix('b').unwrap_or(id);
    let wide = id != handle;
    let key = handle.strip_prefix('s').unwrap_or(handle);
    let series = key != handle;
    let (source, record, tag) = {
        let data = store.read()?;
        let row = data.entry(key)?;
        let source = data.source(&row.source)?;
        ensure!(!series || !row.meta.series.is_empty(), "Invalid series");
        let tag = data
            .show(row)
            .map(|show| show.tag.clone())
            .unwrap_or_else(|| source.refreshed.to_string());
        (source.clone(), row.clone(), tag)
    };
    let custom = if wide && !record.custom_backdrop.is_empty() {
        &record.custom_backdrop
    } else {
        &record.custom_cover
    };
    let location = artwork_location(&record, series, wide);
    let cache_key = if series {
        store::key(
            'i',
            &[
                "series",
                &source.id,
                &record.group(),
                &tag,
                custom,
                location,
                if source.local() {
                    &record.signature
                } else {
                    ""
                },
                if wide { "backdrop" } else { "poster" },
            ],
        )
    } else {
        store::key(
            'i',
            &["art2", id, &record.signature, custom, location, &source.id],
        )
    };
    let width = if wide { 1080 } else { 300 };
    let result = cache(store)?.get_or_load(&cache_key, width, || {
        if !custom.is_empty() {
            return backup::artwork(store, custom);
        }
        if catalog.network && !source.endpoint.is_empty() {
            if series && source.protocol == "jellyfin" {
                if let Ok(bytes) = show_art(store.provider(&source)?.as_ref(), &record, wide) {
                    return Ok(bytes);
                }
            } else if matches!(
                source.protocol.as_str(),
                "jellyfin" | "openlist-media" | "plugin"
            ) {
                if wide
                    && record.meta.series.is_empty()
                    && source.protocol == "jellyfin"
                    && let Ok(bytes) = store.provider(&source)?.backdrop(&record.locator)
                {
                    return Ok(bytes);
                }
                if record.has_poster
                    && let Ok(bytes) = store.provider(&source)?.poster(&record.locator)
                {
                    return Ok(bytes);
                }
            } else if wide && !series && source.protocol == "openlist" && location.is_empty() {
                return Ok(store.provider(&source)?.backdrop(&record.locator)?);
            }
        }
        if location.starts_with("https://") && catalog.network {
            return tmdb_image(location);
        }
        if source.local() && !location.is_empty() && !source.root.is_empty() {
            let path = Path::new(location).canonicalize()?;
            ensure!(
                path.starts_with(&source.root)
                    && path.is_file()
                    && path.metadata()?.len() <= 16 * 1024 * 1024,
                "Invalid artwork"
            );
            return Ok(fs::read(path)?);
        }
        anyhow::bail!("No image")
    });
    if let Ok(rgba) = result {
        let mut bgra = Arc::unwrap_or_clone(rgba);
        for pixel in bgra.pixels_mut() {
            pixel.0.swap(0, 2);
        }
        return Ok(Image::Loaded(Arc::new(RenderImage::new([Frame::new(
            bgra,
        )]))));
    }
    ensure!(
        wide && !series
            && catalog.frames
            && source.local()
            && previews::local_directory(Path::new(&source.root)),
        "No preview"
    );
    Ok(Image::Frame(source.path(&record)?))
}

impl Session {
    pub(in crate::player::player_view::plugins::views) fn request_artwork(
        &mut self,
        private_cache: previews::PrivateCovers,
        private: bool,
        cx: &mut Context<PlayerView>,
    ) {
        let Some(catalog) = self.catalog.clone() else {
            return;
        };
        let mut ids = Vec::new();
        for c in &self.components {
            let items = match c {
                Component::Page { page } => page.items.as_slice(),
                Component::Shelf { items, .. } => items.as_slice(),
                Component::Spotlight { item, .. } => std::slice::from_ref(item),
                _ => continue,
            };
            for item in items {
                if let Some(id) = &item.image
                    && !ids.contains(id)
                    && ids.len() < 64
                {
                    ids.push(id.clone());
                }
            }
        }
        self.covers.retain(|id, image| {
            if ids.contains(id) {
                return true;
            }
            let image = image.clone();
            cx.defer(move |cx| cx.drop_image(image, None));
            false
        });
        self.cover_batch = Arc::new(());
        let batch = self.cover_batch.clone();
        ids.retain(|id| !self.covers.contains_key(id));
        if ids.is_empty() || private {
            return;
        }
        cx.spawn(async move |this, cx| {
            let worker = previews::PreviewWorker::new(private_cache);
            let executor = cx.background_executor().clone();
            let mut pending = stream::iter(ids)
                .map(|id| {
                    let handle = catalog.clone();
                    let active = Arc::downgrade(&batch);
                    executor.spawn(async move {
                        (active.strong_count() > 1).then(|| {
                            let result = load(&handle, &id);
                            (id, result)
                        })
                    })
                })
                .buffer_unordered(openplayer_tasks::BACKGROUND.load().artwork_workers());
            while let Some(Some((id, result))) = pending.next().await {
                if Arc::strong_count(&batch) < 2 {
                    break;
                }
                let image = match result {
                    Ok(Image::Loaded(img)) => img,
                    Ok(Image::Frame(path)) => {
                        let Some(reply) = worker.request(path, false, None) else {
                            continue;
                        };
                        let Some(frame) = reply.await.ok().and_then(|v| v.into_iter().next())
                        else {
                            continue;
                        };
                        frame
                    }
                    Err(_) => continue,
                };
                if this
                    .update(cx, |view, cx| {
                        if let Some(session) = view
                            .plugins
                            .view
                            .as_mut()
                            .filter(|s| Arc::ptr_eq(&s.cover_batch, &batch))
                        {
                            session.covers.insert(id, image);
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn series_art_never_uses_episode_stills() {
        let mut row = Record::default();
        row.meta.backdrop = "still.jpg".into();
        assert!(artwork_location(&row, true, false).is_empty());
        assert!(artwork_location(&row, true, true).is_empty());
        row.meta.poster = "season.jpg".into();
        assert_eq!(artwork_location(&row, true, false), "season.jpg");
        row.meta.series_poster = "poster.jpg".into();
        row.meta.series_backdrop = "backdrop.jpg".into();
        assert_eq!(artwork_location(&row, true, false), "poster.jpg");
        assert_eq!(artwork_location(&row, true, true), "backdrop.jpg");
        assert_eq!(artwork_location(&row, false, true), "still.jpg");
    }
}
