use super::super::{
    Record, Scan, Source, previews,
    store::{Show, Shows, clean, key, now},
};
use anyhow::{Result, ensure};
use openplayer_metadata::{Kind, Metadata, parse_filename};
use openplayer_sources::{Error, Item, Page, Provider};
use std::{
    collections::{HashSet, VecDeque},
    path::Path,
    sync::atomic::Ordering,
};

const PAGE: usize = 128;

/// Request the selected Jellyfin scope once, including all playable descendants.
/// Walking collections separately would request the same titles many times.
struct Folder {
    id: String,
    offset: usize,
    expected: Option<usize>,
    flat: bool,
    timed_out: bool,
    ids: HashSet<String>,
    limit: usize,
    buffered: VecDeque<(usize, openplayer_sources::Result<Page>)>,
}
impl Folder {
    fn new(id: String, flat: bool) -> Self {
        Self {
            id,
            buffered: VecDeque::new(),
            offset: 0,
            expected: None,
            flat,
            timed_out: false,
            ids: HashSet::new(),
            limit: if flat { 512 } else { PAGE },
        }
    }

    fn recursive_page(&mut self, provider: &dyn Provider) -> openplayer_sources::Result<Page> {
        if let Some((offset, result)) = self.buffered.pop_front() {
            if offset == self.offset {
                return result;
            }
            // Servers may cap the page size below the requested limit.
            self.buffered.clear();
        }
        let limit = self.limit;
        let id = &self.id;
        let start = self.offset;
        let end = self.expected.unwrap_or(0);
        let workers = openplayer_tasks::BACKGROUND.load().preview_workers(3);
        if self.timed_out || workers == 1 || start + limit >= end || !start.is_multiple_of(limit) {
            return provider.list_recursive(id, start, limit);
        }
        // Bound both network pressure and decoded metadata. Consume pages in
        // order and join the workers before returning control to the scanner.
        std::thread::scope(|scope| {
            let later = (start + limit..end)
                .step_by(limit)
                .take(workers - 1)
                .filter_map(|offset| {
                    std::thread::Builder::new()
                        .spawn_scoped(scope, move || provider.list_recursive(id, offset, limit))
                        .ok()
                        .map(|job| (offset, job))
                })
                .collect::<Vec<_>>();
            let page = provider.list_recursive(id, start, limit);
            for (offset, job) in later {
                self.buffered
                    .push_back((offset, job.join().unwrap_or(Err(Error::InvalidResponse))));
            }
            page
        })
    }

    fn load(&mut self, provider: &dyn Provider) -> openplayer_sources::Result<Page> {
        while self.flat {
            match self.recursive_page(provider) {
                // Never discard a known library on an empty or unsupported
                // recursive query. Check its direct children on that server.
                Ok(page)
                    if self.offset == 0
                        && (page.total == 0
                            || page.items.iter().any(|i| i.is_folder && i.kind != "Series")) => {}
                Err(Error::Unsupported | Error::Http(400 | 405 | 501)) if self.offset == 0 => {}
                // Some servers cannot build a large page before the HTTP deadline.
                // Retry that offset once with a smaller sequential request.
                Err(Error::Timeout) if !self.timed_out && self.limit > PAGE => {
                    self.timed_out = true;
                    self.buffered.clear();
                    self.limit = PAGE;
                    continue;
                }
                Err(Error::TooLarge) if self.limit > 1 => {
                    self.buffered.clear();
                    self.limit /= 2;
                    continue;
                }
                result => return result,
            }
            self.flat = false;
            self.limit = PAGE;
        }
        provider.list(&self.id, self.offset, self.limit)
    }
}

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
        let flatten = source.protocol == "jellyfin" && source.recursive;
        let mut directories = HashSet::from([source.root.clone()]);
        let mut queue = VecDeque::from([Folder::new(source.root.clone(), flatten)]);

        let mut seen = HashSet::new();
        let mut updates = Vec::new();
        let mut shows =
            matches!(source.protocol.as_str(), "jellyfin" | "openlist-media").then(Shows::new);
        let mut processed = 0;
        let stamp = now();
        while let Some(mut folder) = queue.pop_front() {
            self.checkpoint(0)?;
            let page = match folder.load(provider.as_ref()) {
                Err(Error::Unauthorized) if !retried => {
                    retried = true;
                    folder.buffered.clear();
                    self.store.forget_session(&source.account);
                    provider = self.store.provider(source)?;
                    queue.push_front(folder);
                    continue;
                }
                result => result?,
            };
            ensure!(
                page.total <= 1_000_000 && page.items.len() <= folder.limit,
                "Invalid remote page"
            );
            if folder.flat {
                // A short or shifting result must not tombstone unseen
                // episodes. Publish only after the full scan is complete.
                ensure!(
                    folder.expected.is_none_or(|n| n == page.total)
                        && folder.offset + page.items.len() <= page.total,
                    "Jellyfin library changed during scan"
                );
                folder.expected = Some(page.total);
            }
            // OpenList's experimental Media API may filter hidden rows after pagination.
            if source.protocol == "openlist-media" {
                folder.offset += folder.limit;
            } else {
                ensure!(
                    !page.items.is_empty() || folder.offset >= page.total,
                    "Incomplete remote listing"
                );
                folder.offset += page.items.len();
            }
            for mut item in page.items {
                processed += 1;
                self.checkpoint(processed)?;
                ensure!(
                    processed <= 1_000_000 && item.id.len() <= 8192 && !item.id.contains('\0'),
                    "Remote library too large"
                );
                if folder.flat {
                    ensure!(
                        !item.is_folder || item.kind == "Series",
                        "Unexpected folder in recursive listing"
                    );
                    ensure!(
                        folder.ids.insert(item.id.clone()),
                        "Duplicate row in recursive listing"
                    );
                }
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
                    if source.recursive && !folder.flat && directories.insert(item.id.clone()) {
                        queue.push_back(Folder::new(item.id, false));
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
            let progress = if folder.flat {
                90 * folder.offset / page.total.max(1)
            } else {
                90 * (directories.len() - queue.len() - usize::from(folder.offset < page.total))
                    / directories.len()
            };
            if folder.offset < page.total {
                queue.push_front(folder);
            }
            self.progress.fetch_max(progress as u8, Ordering::Relaxed);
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
