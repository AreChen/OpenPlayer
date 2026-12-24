use super::{store::*, *};
use crate::player::search::{Query, SearchIndex};
use openplayer_catalog::{Card, cards};
use openplayer_plugin_sdk::{CatalogItem as Item, CatalogPage, CatalogQuery, Section};
use std::collections::{BTreeSet, HashMap, HashSet};

impl Record {
    pub fn display(&self, source: &Source, reveal: bool, detail: bool) -> Item {
        let m = &self.meta;
        let hidden = !reveal
            && !self.course()
            && !self.done()
            && (m.episode.is_some() || m.absolute_episode.is_some());
        let number = m
            .episode
            .or(m.absolute_episode)
            .map(|n| match m.season {
                Some(s) => format!("S{s:02}E{n:02}"),
                None => format!("E{n:02}"),
            })
            .unwrap_or_default();
        let title = if hidden {
            format!("{} {}", m.series, number)
        } else {
            self.title().to_owned()
        };
        let mut subtitle = Vec::new();
        if !number.is_empty() && !hidden {
            subtitle.push(number);
        }
        if let Some(year) = m.year {
            subtitle.push(year.to_string());
        }
        if let Some(score) = m.rating {
            subtitle.push(format!("★ {score:.1}"));
        }
        subtitle.push(source.label.clone());
        let badge = if self.missing {
            "!"
        } else if self.done() {
            "✓"
        } else if self.favorite {
            "♥"
        } else {
            ""
        };
        Item {
            id: self.id.clone(),
            title: clean(&title, 384),
            subtitle: clean(&subtitle.join(" · "), 512),
            source: source.label.clone(),
            category: source.category.clone(),
            series: clean(&m.series, 256),
            original: if hidden {
                String::new()
            } else {
                clean(&m.original_title, 256)
            },
            description: if hidden {
                String::new()
            } else if detail {
                overview(self.summary())
            } else {
                clean(self.summary(), 240)
            },
            position: self.position,
            duration: self
                .duration
                .max(m.runtime_minutes.unwrap_or(0) as u64 * 60000),
            year: m.year,
            rating: m.rating.map(|n| format!("{n:.1}")).unwrap_or_default(),
            season: m.season,
            episode: m.episode.or(m.absolute_episode),
            cast: if detail {
                clean(&m.cast.join(" · "), 512)
            } else {
                String::new()
            },
            genres: clean(&m.genres.join(" · "), 160),
            tmdb: m.tmdb_id,
            group: self.group(),
            watched: self.done(),
            favorite: self.favorite,
            hidden,
            protected: self.manual_title.is_some()
                || self.manual_notes.is_some()
                || self.manual_series,
            unavailable: self.missing,
            has_notes: !self.summary().is_empty(),
            badge: badge.into(),
            // Only show-level handles are safe while episode details are hidden.
            image: if !m.series.is_empty() {
                format!("s{}", self.id)
            } else if hidden {
                String::new()
            } else {
                self.id.clone()
            },
            backdrop: if !m.series.is_empty() && (hidden || detail) {
                format!("bs{}", self.id)
            } else if hidden {
                String::new()
            } else {
                format!("b{}", self.id)
            },
            folder: false,
        }
    }
}

impl Index {
    pub fn entry(&self, id: &str) -> Result<&Record> {
        self.records.get(id).context("Unknown media item")
    }
    pub fn source(&self, id: &str) -> Result<&Source> {
        self.config.sources.get(id).context("Unknown source")
    }
    pub fn display(&self, row: &Record, reveal: bool, detail: bool) -> Item {
        row.display(&self.config.sources[&row.source], reveal, detail)
    }
    pub fn show(&self, row: &Record) -> Option<&Show> {
        self.shows.get(&row.source)?.get(&row.series_id)
    }

    fn genres<'a>(&'a self, row: &'a Record) -> &'a [String] {
        self.show(row)
            .filter(|s| !s.meta.genres.is_empty())
            .map_or(&row.meta.genres, |show| &show.meta.genres)
    }

    fn series_card(&self, row: &Record, count: u32, unit: &str) -> Item {
        let source = &self.config.sources[&row.source];
        let title = clean(&row.meta.series, 256);
        let group = row.group();
        // Never inherit a representative episode's spoiler flag, playhead,
        // synopsis or artwork. The image handle resolves only inside the host.
        let mut card = Item {
            id: group.clone(),
            group,
            title: title.clone(),
            series: title,
            source: source.label.clone(),
            category: source.category.clone(),
            folder: true,
            image: format!("s{}", row.id),
            backdrop: format!("bs{}", row.id),
            ..Default::default()
        };
        let mut subtitle = vec![format!("{count} {unit}")];
        if let Some(show) = self.show(row) {
            let meta = &show.meta;
            card.original = clean(&meta.original_title, 256);
            card.description = clean(&meta.overview, 240);
            card.year = meta.year;
            card.genres = clean(&meta.genres.join(" · "), 160);
            card.tmdb = meta.tmdb_id;
            if let Some(year) = card.year {
                subtitle.push(year.to_string());
            }
            if let Some(score) = meta.rating {
                card.rating = format!("{score:.1}");
                subtitle.push(format!("★ {score:.1}"));
            }
        }
        subtitle.push(source.label.clone());
        card.subtitle = clean(&subtitle.join(" · "), 512);
        card
    }

    pub fn matches_source(&self, q: &CatalogQuery, row: &Record) -> bool {
        let source = &self.config.sources[&row.source];
        (q.source.is_empty() || q.source == source.id || q.source == source.account)
            && (q.library.is_empty() || q.library == source.label)
            && (q.category.is_empty() || q.category == source.category)
    }
    pub fn collections(&self, rows: &[&Record]) -> BTreeMap<String, (String, Vec<String>)> {
        let mut groups: BTreeMap<String, (String, Vec<String>)> = BTreeMap::new();
        if !self.config.collections.is_empty() {
            let eligible: HashSet<_> = rows.iter().map(|r| r.id.as_str()).collect();
            for (name, ids) in &self.config.collections {
                let members = ids
                    .iter()
                    .filter(|id| eligible.contains(id.as_str()))
                    .cloned()
                    .collect();
                groups.insert(key('c', &[name]), (name.clone(), members));
            }
        }
        for row in rows {
            let auto = &row.meta.collection;
            if !auto.is_empty() {
                let group = key('a', &[&row.source, auto]);
                groups
                    .entry(group)
                    .or_insert_with(|| (auto.clone(), vec![]))
                    .1
                    .push(row.id.clone());
            }
            if matches!(
                self.config.sources[&row.source].category.as_str(),
                "collection" | "合集" | "Collection"
            ) {
                groups
                    .entry(key('d', &[&row.source]))
                    .or_insert_with(|| (self.config.sources[&row.source].label.clone(), vec![]))
                    .1
                    .push(row.id.clone());
            }
        }
        for (group, (_, ids)) in &mut groups {
            if !group.starts_with('c') {
                ids.sort_by_key(|id| self.records[id].meta.year);
            }
        }
        groups
    }

    pub fn queue(&self, q: &CatalogQuery, shuffle: bool) -> Result<Vec<String>> {
        ensure!(!q.group.is_empty(), "Choose a collection or series");
        let mut rows = self
            .newest
            .iter()
            .map(|id| &self.records[id])
            .filter(|r| !r.missing && self.matches_source(q, r))
            .collect::<Vec<_>>();
        let mut ids = match q.section {
            Section::Episodes => {
                rows.retain(|r| {
                    r.group() == q.group && q.season.is_none_or(|s| r.meta.season == Some(s))
                });
                rows.sort_by_key(|r| {
                    (
                        r.meta.season,
                        r.meta.episode.or(r.meta.absolute_episode),
                        &r.name,
                    )
                });
                rows.into_iter().map(|r| r.id.clone()).collect()
            }
            Section::Collections => {
                self.collections(&rows)
                    .remove(&q.group)
                    .context("Missing collection")?
                    .1
            }
            _ => anyhow::bail!("Invalid group"),
        };
        ensure!(
            !ids.is_empty() && ids.len() <= 10000,
            "Choose 1 to 10000 available items"
        );
        if shuffle {
            let mut random = vec![0u8; ids.len() * 8];
            getrandom::fill(&mut random).map_err(|_| anyhow::anyhow!("Randomness unavailable"))?;
            for (i, bytes) in random.as_chunks::<8>().0.iter().enumerate() {
                let index = u64::from_ne_bytes(*bytes) as usize % (i + 1);
                ids.swap(i, index);
            }
        }
        Ok(ids)
    }

    pub fn page(&self, q: &CatalogQuery, lang: &'static str) -> Result<CatalogPage> {
        let reveal = q.reveal
            || self
                .config
                .options
                .get("spoilers")
                .is_some_and(|s| s == "show");
        let offset = q.offset as usize;
        let limit = if q.limit == 0 {
            36
        } else {
            q.limit.min(128) as usize
        };
        let mut page = CatalogPage {
            options: self
                .config
                .options
                .iter()
                .filter(|(k, _)| !k.contains('.'))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
            ..Default::default()
        };
        let unit = crate::player::locale::label(lang, "library.episodes");
        let mut counts = BTreeMap::<_, u32>::new();
        for source in self
            .config
            .sources
            .values()
            .filter(|s| !s.account.is_empty())
        {
            let imported = self.newest.count(&source.id);
            *counts.entry(&source.account).or_default() += imported;
        }
        for s in self.config.sources.values() {
            let count = self.newest.count(&s.id) + counts.get(&s.id).copied().unwrap_or_default();
            page.sources.push(Item {
                id: s.id.clone(),
                title: s.label.clone(),
                subtitle: clean(
                    &format!(
                        "{} · {} {}  {}",
                        if s.protocol == "jellyfin" {
                            "Jellyfin"
                        } else {
                            &s.protocol
                        },
                        crate::player::locale::label(lang, "library.indexed"),
                        count,
                        s.status
                    ),
                    512,
                ),
                group: s.account.clone(),
                category: s.category.clone(),
                original: s.protocol.clone(),
                folder: s.connection(),
                favorite: s.sync,
                watched: s.transcode,
                unavailable: !s.status.is_empty(),
                ..Default::default()
            });
        }
        if matches!(
            q.section,
            Section::Sources | Section::Settings | Section::Remote | Section::Tasks
        ) {
            page.total = page.sources.len() as u32;
            return Ok(page);
        }
        if q.section == Section::Browse {
            // Hold one bounded-by-record-count projection. Locale, privacy
            // and spoiler visibility are evaluated on the requested page.
            let shape = CatalogQuery {
                offset: 0,
                limit: 0,
                reveal: false,
                ..q.clone()
            };
            let (total, window) = self.pages.window(shape, offset, limit, || self.browse(q));
            page.total = total as u32;
            page.items = window
                .into_iter()
                .map(|card| {
                    let row = &self.records[self.newest.id_at(card.position)];
                    if card.count > 0 {
                        self.series_card(row, card.count, unit)
                    } else {
                        self.display(row, reveal, false)
                    }
                })
                .collect();
            return Ok(page);
        }
        if q.section == Section::Detail {
            let item = self.entry(&q.item)?;
            let mut feature = self.display(item, reveal, true);
            let own_group = item.series_key();

            let mut candidates: Vec<_> = self
                .newest
                .iter()
                .map(|id| &self.records[id])
                .filter(|other| {
                    other.id != item.id
                        && other.source == item.source
                        && !other.missing
                        && (own_group.is_none() || own_group != other.series_key())
                })
                .collect();
            let groups = group_series(&mut candidates);
            let mut related: Vec<_> = candidates
                .iter()
                .copied()
                .filter(|other| {
                    (!item.meta.collection.is_empty()
                        && item.meta.collection == other.meta.collection)
                        || self
                            .genres(item)
                            .iter()
                            .any(|g| self.genres(other).contains(g))
                })
                .take(8)
                .map(|row| self.card(row, &groups, reveal, unit))
                .collect();
            let label = if related.is_empty() {
                related.extend(
                    candidates
                        .into_iter()
                        .take(8)
                        .map(|row| self.card(row, &groups, reveal, unit)),
                );
                crate::player::locale::label(lang, "library.same")
            } else {
                crate::player::locale::label(lang, "library.related")
            };
            if !related.is_empty() {
                page.shelves.push((label.into(), related));
            }
            if feature.title.is_empty() {
                feature.title = item.name.clone();
            }
            page.options.insert(
                "location".into(),
                self.source(&item.source)?.protocol.clone(),
            );
            for marker in ["intro", "end"] {
                if let Some(value) = self
                    .config
                    .options
                    .get(&format!("{}.{marker}", item.group()))
                {
                    page.options.insert(
                        marker.into(),
                        (value.parse::<u64>().unwrap_or_default() / 1000).to_string(),
                    );
                }
            }
            page.feature = Some(feature);
            return Ok(page);
        }
        let needle = Query::new(&q.text);
        let mut rows: Vec<&Record> = self
            .newest
            .iter()
            .map(|id| &self.records[id])
            .filter(|r| self.matches_source(q, r))
            .filter(|r| needle.matches_index(&r.search))
            .filter(|r| match q.section {
                Section::Continue => r.position > 0 && !r.done(),
                Section::Favorites => r.favorite,
                Section::Unmatched => r.meta.tmdb_id.is_none() && !r.course(),
                Section::Maintenance => {
                    r.missing
                        || (r.custom_cover.is_empty() && !r.has_poster && r.meta.poster.is_empty())
                }
                Section::Episodes => r.group() == q.group,
                _ => true,
            })
            .collect();
        if q.section == Section::Episodes {
            page.seasons = rows
                .iter()
                .filter_map(|r| r.meta.season)
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
        }
        if let Some(season) = q.season {
            rows.retain(|r| r.meta.season == Some(season));
        }
        if q.section == Section::Collections || q.section == Section::Home {
            let groups = self.collections(&rows);
            if !q.group.is_empty() && q.section == Section::Collections {
                let (title, ids) = groups.get(&q.group).context("Unknown collection")?;
                page.options
                    .insert("collectionTitle".into(), clean(title, 128));
                page.message = clean(title, 256);
                rows = ids.iter().filter_map(|id| self.records.get(id)).collect();
            } else {
                let mut groups = groups
                    .into_iter()
                    .map(|(id, (title, ids))| {
                        let mut item = ids
                            .first()
                            .and_then(|v| self.records.get(v))
                            .map(|r| self.display(r, reveal, false))
                            .unwrap_or_default();
                        item.title = clean(&title, 256);
                        item.subtitle = format!(
                            "{} {}",
                            ids.len(),
                            crate::player::locale::label(lang, "library.items")
                        );
                        item.id = id;
                        item.folder = true;
                        item
                    })
                    .collect::<Vec<_>>();
                groups.sort_by(|a, b| a.title.cmp(&b.title));
                if q.section == Section::Collections {
                    page.total = groups.len() as u32;
                    page.items = groups.into_iter().skip(offset).take(limit).collect();
                    return Ok(page);
                }
                if !groups.is_empty() {
                    groups.truncate(10);
                    page.shelves.push((
                        crate::player::locale::label(lang, "library.collections").into(),
                        groups,
                    ));
                }
            }
        }
        if q.section == Section::Home {
            let mut playing = rows
                .iter()
                .copied()
                .filter(|r| r.position > 0 && !r.done() && !r.missing)
                .collect::<Vec<_>>();
            playing.sort_by_key(|r| std::cmp::Reverse(r.played));
            let feature = playing.first().or_else(|| rows.iter().find(|r| !r.missing));
            page.feature = feature.map(|r| self.display(r, reveal, true));
            let mut recent = rows.clone();
            let groups = group_series(&mut recent);
            for (label, selection) in [
                (
                    crate::player::locale::label(lang, "library.resume"),
                    playing
                        .into_iter()
                        .take(10)
                        .map(|r| self.display(r, reveal, false))
                        .collect::<Vec<_>>(),
                ),
                (
                    crate::player::locale::label(lang, "library.added"),
                    recent
                        .iter()
                        .take(12)
                        .map(|r| self.card(r, &groups, reveal, unit))
                        .collect(),
                ),
                (
                    crate::player::locale::label(lang, "library.newEpisodes"),
                    recent
                        .iter()
                        .filter(|r| r.meta.episode.is_some() || r.meta.absolute_episode.is_some())
                        .take(10)
                        .map(|r| self.display(r, reveal, false))
                        .collect(),
                ),
                (
                    crate::player::locale::label(lang, "library.favorites"),
                    rows.iter()
                        .copied()
                        .filter(|r| r.favorite)
                        .take(10)
                        .map(|r| self.display(r, reveal, false))
                        .collect(),
                ),
            ] {
                if !selection.is_empty() {
                    page.shelves.push((label.into(), selection));
                }
            }
            page.total = rows.len() as u32;
            return Ok(page);
        }
        self.sort_rows(q, &mut rows, |r| r);
        page.total = rows.len() as u32;
        page.items = rows
            .into_iter()
            .skip(offset)
            .take(limit)
            .map(|r| self.display(r, reveal, false))
            .collect();
        Ok(page)
    }

    fn sort_rows<'a, T>(&self, q: &CatalogQuery, rows: &mut [T], row: impl Fn(&T) -> &'a Record) {
        let grouped = q.section == Section::Browse && q.order != "flat" && q.season.is_none();
        let sort_meta = |item: &T| {
            let r = row(item);
            if grouped && let Some(show) = self.show(r) {
                return (show.meta.year, show.meta.rating);
            }
            (r.meta.year, r.meta.rating)
        };
        if q.section == Section::Episodes || q.order == "episode" {
            rows.sort_by_key(|item| {
                let r = row(item);
                (
                    r.meta.season,
                    r.meta.episode.or(r.meta.absolute_episode),
                    &r.name,
                )
            });
        } else if q.section == Section::Continue {
            rows.sort_by_key(|item| std::cmp::Reverse(row(item).played));
        } else {
            match q.order.as_str() {
                "name" => rows.sort_by_key(|item| {
                    let r = row(item);
                    if grouped && !r.meta.series.is_empty() {
                        r.meta.series.as_str()
                    } else {
                        r.title()
                    }
                }),
                "year" => rows.sort_by_key(|item| sort_meta(item).0),
                "rating" => rows.sort_by(|a, b| {
                    sort_meta(b)
                        .1
                        .partial_cmp(&sort_meta(a).1)
                        .unwrap_or(std::cmp::Ordering::Equal)
                }),
                _ => (),
            }
        }
    }

    fn browse<'a>(&'a self, q: &CatalogQuery) -> Vec<Card> {
        let needle = Query::new(&q.text);
        let scoped = !(q.source.is_empty() && q.library.is_empty() && q.category.is_empty());
        let grouped = q.order != "flat" && q.season.is_none();
        let rows = self.newest.iter().enumerate().filter_map(|(position, id)| {
            let r = &self.records[id];
            ((!scoped || self.matches_source(q, r))
                && q.season.is_none_or(|season| r.meta.season == Some(season))
                && (needle.is_empty() || needle.matches_index(&r.search)))
            .then_some((position, r))
        });
        let mut matched = HashMap::new();
        let group = |row: &'a Record| {
            if !grouped {
                return None;
            }
            let key = row.series_key()?;
            let series = row.meta.series.as_str();
            // Episode-specific hits stay playable, series matches become folders.
            if !needle.is_empty()
                && !*matched
                    .entry((series, &row.meta.genres))
                    .or_insert_with(|| {
                        needle.matches(series)
                            || needle.matches_index(&SearchIndex::new(
                                &[series, &row.meta.genres.join(" ")],
                                "",
                            ))
                    })
            {
                return None;
            }
            Some((key, cover_priority(row)))
        };
        if matches!(q.order.as_str(), "episode" | "name" | "year" | "rating") {
            let mut rows = rows.collect::<Vec<_>>();
            self.sort_rows(q, &mut rows, |(_, row)| row);
            cards(rows, group)
        } else {
            cards(rows, group)
        }
    }

    fn card(&self, row: &Record, groups: &SeriesGroups<'_>, reveal: bool, unit: &str) -> Item {
        if !groups.is_empty()
            && let Some(key) = row.series_key()
            && let Some(&(count, cover)) = groups.get(&key)
        {
            return self.series_card(cover, count, unit);
        }
        self.display(row, reveal, false)
    }
}

type SeriesGroups<'a> = HashMap<SeriesKey<'a>, (u32, &'a Record)>;

fn group_series<'a>(rows: &mut Vec<&'a Record>) -> SeriesGroups<'a> {
    let mut groups = HashMap::new();
    rows.retain(|&row| {
        let Some(key) = row.series_key() else {
            return true;
        };
        // A match or a manual cover may exist on just one episode.
        // Preserve sort order while choosing the best available artwork.
        let (count, cover) = groups.entry(key).or_insert((0, row));
        *count += 1;
        if cover_priority(row) > cover_priority(cover) {
            *cover = row;
        }
        *count == 1
    });
    groups
}

fn cover_priority(row: &Record) -> (bool, bool, bool, bool) {
    (
        !row.custom_cover.is_empty(),
        !row.meta.series_poster.is_empty(),
        !row.meta.poster.is_empty(),
        row.has_poster,
    )
}
