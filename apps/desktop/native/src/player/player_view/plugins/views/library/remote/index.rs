use super::super::{
    Record, Scan, Source, previews,
    store::{Show, Shows, clean, key, now},
};
use anyhow::{Result, ensure};
use openplayer_metadata::{Kind, Metadata, parse_filename};
use openplayer_sources::{Error, Item};
use std::{collections::HashSet, path::Path, sync::atomic::Ordering};

const PAGE: usize = 128;

impl Scan<'_> {
    pub fn remote(&self, source: Source) -> Result<usize> {
        self.checkpoint(0)?;
        if source.connection() {
            let children: Vec<_> = self
                .store
                .read()?
                .config
                .sources
                .values()
                .filter(|s| s.account == source.id && !s.local())
                .cloned()
                .collect();
            if children.is_empty() {
                self.store.provider(&source)?.test()?;
            }
            let mut count = 0;
            for child in children {
                count += self.remote(child)?;
            }
            return Ok(count);
        }
        let result = self.scan_folder(&source);
        if let Err(error) = &result
            && let Some(kind) = error.downcast_ref::<Error>()
        {
            // A failed enumeration is not evidence of deletions.
            self.store.change(|_, patch| {
                if let Some(saved) = patch.config.sources.get_mut(&source.id) {
                    saved.status = kind.to_string();
                }
                Ok(())
            })?;
        }
        result
    }

    fn scan_folder(&self, source: &Source) -> Result<usize> {
        ensure!(
            !source.local() && source.id == key('s', &[&source.account, &source.root]),
            "Invalid library source"
        );
        let mut provider = self.store.provider(source)?;
        let mut retried = false;
        let mut queue = vec![source.root.clone()];
        let mut directories = HashSet::new();
        let mut seen = HashSet::new();
        let mut updates = Vec::new();
        let mut shows =
            matches!(source.protocol.as_str(), "jellyfin" | "openlist-media").then(Shows::new);
        let mut processed = 0;
        let stamp = now();
        while let Some(folder) = queue.pop() {
            if !directories.insert(folder.clone()) {
                continue;
            }
            let mut offset = 0;
            loop {
                self.checkpoint(processed)?;
                let page = match provider.list(&folder, offset, PAGE) {
                    Err(Error::Unauthorized) if !retried => {
                        retried = true;
                        self.store.forget_session(&source.account);
                        provider = self.store.provider(source)?;
                        continue;
                    }
                    result => result?,
                };
                ensure!(
                    page.total <= 1_000_000 && page.items.len() <= PAGE,
                    "Invalid remote page"
                );
                // OpenList's experimental Media API may filter hidden rows after pagination.
                if source.protocol == "openlist-media" {
                    offset += PAGE;
                } else {
                    ensure!(
                        !page.items.is_empty() || offset >= page.total,
                        "Incomplete remote listing"
                    );
                    offset += page.items.len();
                }
                for mut item in page.items {
                    processed += 1;
                    self.checkpoint(processed)?;
                    ensure!(
                        processed <= 1_000_000 && item.id.len() <= 8192 && !item.id.contains('\0'),
                        "Remote library too large"
                    );
                    if item.is_folder {
                        if item.kind == "Series"
                            && let Some(shows) = &mut shows
                        {
                            shows.insert(
                                item.id.clone(),
                                Show {
                                    meta: details(source, &item),
                                    tag: key(
                                        'i',
                                        &[&item.primary_tag, &item.backdrop_tag, &item.modified],
                                    ),
                                },
                            );
                        }
                        if source.recursive && !directories.contains(&item.id) {
                            queue.push(item.id);
                        }
                        continue;
                    }
                    if !playable(source, &item) {
                        continue;
                    }
                    let id = key('m', &[&source.id, &item.id]);
                    if !seen.insert(id.clone()) {
                        continue;
                    }
                    // A remote playhead update must not replace a corrected series,
                    // episode number or other local metadata.
                    let position = std::mem::take(&mut item.position_ms);
                    let favorite = std::mem::take(&mut item.favorite);
                    let watched = std::mem::take(&mut item.watched);
                    let sync = source.sync && source.protocol == "jellyfin";
                    let signature = key('v', &[&source.category, &serde_json::to_string(&item)?]);
                    let existing = {
                        let data = self.store.read()?;
                        if data.config.excluded.contains(&id) {
                            continue;
                        }
                        let previous = data.records.get(&id);
                        if previous.is_some_and(|row| {
                            !row.missing
                                && row.signature == signature
                                && (!sync
                                    || (row.position == position
                                        && row.favorite == favorite
                                        && row.watched == watched))
                        }) {
                            continue;
                        }
                        previous.cloned()
                    };
                    let mut row = existing.unwrap_or_else(|| Record {
                        id,
                        source: source.id.clone(),
                        locator: item.id.clone(),
                        added: stamp,
                        ..Default::default()
                    });
                    if row.signature != signature {
                        row.name = clean(&item.name, 512);
                        let mut meta = details(source, &item);
                        if row.meta.tmdb_id.is_some() {
                            meta.fill_missing(&row.meta);
                        }
                        row.meta = meta;
                        row.has_poster = item.has_poster;
                        row.series_id = item.series_id;
                        row.season_id = item.season_id;
                        row.signature = signature;
                    }
                    if let Some(duration) = item.duration_ms {
                        row.duration = duration;
                    }
                    if sync {
                        row.favorite = favorite;
                        row.watched = watched;
                        row.position = position;
                        if row.played == 0 && (row.position > 0 || row.watched) {
                            row.played = stamp;
                        }
                    }
                    row.missing = false;
                    updates.push(row);
                }
                let done = directories.len();
                self.progress.store(
                    (90 * done / (done + queue.len() + usize::from(offset < page.total))) as u8,
                    Ordering::Relaxed,
                );
                if offset >= page.total {
                    break;
                }
            }
        }
        let count = seen.len();
        self.commit(source.clone(), seen, updates, shows)?;
        Ok(count)
    }
}

pub(super) fn playable(source: &Source, item: &Item) -> bool {
    match source.protocol.as_str() {
        "jellyfin" | "openlist-media" | "plugin" => matches!(
            item.kind.as_str(),
            "Movie" | "Episode" | "Video" | "MusicVideo" | "Trailer"
        ),
        _ => previews::is_video_file(Path::new(&item.name)),
    }
}

pub(super) fn details(source: &Source, item: &Item) -> Metadata {
    let mut meta = if item.kind == "File" {
        parse_filename(&item.name)
    } else {
        Metadata {
            kind: match item.kind.as_str() {
                "Episode" => Kind::Episode,
                "Movie" => Kind::Movie,
                _ => Kind::Unknown,
            },
            title: clean(&item.name, 512),
            original_title: clean(&item.original_title, 512),
            cast: item
                .cast
                .iter()
                .take(32)
                .map(|actor| clean(actor, 128))
                .collect(),
            genres: item
                .genres
                .iter()
                .take(32)
                .map(|genre| clean(genre, 128))
                .collect(),
            rating: item.rating.filter(|r| (0.0..=10.0).contains(r)),
            overview: clean(&item.overview, 8192),
            year: item.year,
            series: clean(&item.series, 512),
            season: item.season,
            episode: item.episode,
            // Jellyfin episode IDs identify an episode, not the TV series.
            tmdb_id: if matches!(item.kind.as_str(), "Movie" | "Series") {
                item.tmdb_id
            } else {
                None
            },
            ..Default::default()
        }
    };
    if matches!(source.category.as_str(), "course" | "课程") {
        meta.kind = Kind::Course;
        if meta.series.is_empty() {
            meta.series.clone_from(&source.label);
        }
    }
    meta
}
