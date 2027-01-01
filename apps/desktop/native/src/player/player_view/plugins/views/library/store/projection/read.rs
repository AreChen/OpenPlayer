use super::*;
use crate::player::search::Query;
use std::ops::Deref;

pub(in super::super::super) enum View<'a> {
    Full(RwLockReadGuard<'a, Index>),
    Window(Arc<Index>),
}

impl Deref for View<'_> {
    type Target = Index;
    fn deref(&self) -> &Index {
        match self {
            Self::Full(index) => index,
            Self::Window(index) => index,
        }
    }
}

struct Rows {
    records: redb::ReadOnlyTable<&'static str, &'static [u8]>,
    shows: redb::ReadOnlyTable<(&'static str, &'static str), &'static [u8]>,
    pages: redb::ReadOnlyTable<u32, &'static [u8]>,
    terms: redb::ReadOnlyTable<u16, search::Bucket>,
    shelves: redb::ReadOnlyTable<openplayer_catalog::order::Key<'static>, &'static [u8]>,
}

impl Rows {
    fn open(tx: &redb::ReadTransaction) -> Result<(Self, Index, Header)> {
        let settings = tx.open_table(SETTINGS)?;
        let header: Header = serde_json::from_slice(
            settings
                .get(HEADER)?
                .context("No catalog projection")?
                .value(),
        )?;
        let mut index = Index::default();
        if let Some(data) = settings.get("catalog")? {
            index.config = serde_json::from_slice(data.value())?;
        }
        let rows = Self {
            records: tx.open_table(RECORDS)?,
            shows: tx.open_table(SHOWS)?,
            pages: tx.open_table(BROWSE)?,
            terms: tx.open_table(SEARCH)?,
            shelves: tx.open_table(SHELVES)?,
        };
        ensure!(
            header.valid(
                rows.records.len()?,
                rows.terms.len()?,
                rows.pages.len()?,
                rows.shelves.len()?,
                rows.shows.len()?
            ),
            "Stale catalog projection"
        );
        Ok((rows, index, header))
    }

    fn load(&self, index: &mut Index, id: &str, search: Option<&Query>) -> Result<()> {
        if index.records.contains_key(id) {
            return Ok(());
        }
        let record = self.records.get(id)?.context("Missing catalog entry")?;
        let mut row = Index::decode(&index.config, id, record.value())?;
        // Keep the exact same record representation as the full load. A
        // progress-only edit must not look like a change to search terms.
        row.rebuild();
        if let Some(query) = search {
            ensure!(
                query.matches_index(&row.search),
                "Invalid search projection"
            );
        }
        if !row.series_id.is_empty() {
            let set = index.shows.entry(row.source.clone()).or_default();
            if !set.contains_key(&row.series_id)
                && let Some(show) = self
                    .shows
                    .get((row.source.as_str(), row.series_id.as_str()))?
            {
                set.insert(row.series_id.clone(), serde_json::from_slice(show.value())?);
            }
        }
        index.records.insert(row.id.clone(), row);
        Ok(())
    }
}

impl Store {
    fn cached(&self, id: Option<&str>) -> Option<(Arc<Index>, u64)> {
        let active = self.visible.lock().unwrap_or_else(|e| e.into_inner());
        let window = active.as_ref()?;
        if id.is_some_and(|id| !window.index.records.contains_key(id)) {
            return None;
        }
        Some((window.index.clone(), window.header.revision))
    }

    /// Called with the writer guard. A late artwork request or a progress
    /// report after changing pages must not force a full catalog load.
    pub(super) fn selection(&self, id: Option<&str>) -> Result<Option<(Arc<Index>, u64)>> {
        if self.index.get().is_some() || !self.path.try_exists()? {
            return Ok(None);
        }
        if let Some(active) = self.cached(id) {
            return Ok(Some(active));
        }
        let db = openplayer_storage::read_database(&self.path)?;
        let tx = db.begin_read()?;
        let Ok((rows, mut index, header)) = Rows::open(&tx) else {
            return Ok(None);
        };
        if let Some(id) = id {
            rows.load(&mut index, id, None)?;
        }
        Ok(Some((Arc::new(index), header.revision)))
    }

    /// A partially materialized catalog is only good for configuration and
    /// single-item lookups, never for an operation enumerating all records.
    pub(in super::super::super) fn visible(&self, id: Option<&str>) -> Result<View<'_>> {
        if self.index.get().is_none() {
            if let Some((page, _)) = self.cached(id) {
                return Ok(View::Window(page));
            }
            let _guard = self
                .writer
                .lock()
                .map_err(|_| anyhow::anyhow!("Catalog unavailable"))?;
            if let Some((page, _)) = self.selection(id)? {
                return Ok(View::Window(page));
            }
        }
        self.read().map(View::Full)
    }

    pub(in super::super::super) fn page(
        &self,
        q: &CatalogQuery,
        lang: &'static str,
        scan: &Scan<'_>,
        private: bool,
    ) -> Result<CatalogPage> {
        if self.index.get().is_some() || !self.path.try_exists()? || !supported(q) {
            return self.read()?.page(q, lang);
        }
        let guard = self
            .writer
            .lock()
            .map_err(|_| anyhow::anyhow!("Catalog unavailable"))?;
        if self.index.get().is_some() {
            drop(guard);
            return self.read()?.page(q, lang);
        }
        let projected = self.project(q, lang, scan);
        scan.checkpoint(0)?;
        if let Ok(Some(page)) = projected {
            return Ok(page);
        }
        // A legacy, missing or malformed projection cannot make the original
        // library unreadable. A broad search may also need the original path.
        let index = Index::load(&self.path)?;
        scan.checkpoint(0)?;
        if projected.is_err() && !private {
            // Best effort: a read-only volume or an interrupted write leaves
            // the old single source of truth intact for a later retry.
            let _ = self.repair(&index, scan);
            scan.checkpoint(0)?;
        }
        self.visible
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        self.index.get_or_init(|| RwLock::new(index));
        drop(guard);
        self.read()?.page(q, lang)
    }

    fn repair(&self, index: &Index, scan: &Scan<'_>) -> Result<()> {
        let db = Database::open(&self.path)?;
        let txn = db.begin_write()?;
        let patch = Changes {
            config: index.config.clone(),
            edits: HashMap::new(),
            shows: None,
        };
        write(&txn, index, &patch, Build::Repair(scan))?;
        scan.checkpoint(0)?;
        txn.commit()?;
        Ok(())
    }

    fn project(
        &self,
        q: &CatalogQuery,
        lang: &'static str,
        scan: &Scan<'_>,
    ) -> Result<Option<CatalogPage>> {
        // Like the full Index's Pages cache, keep a single materialized
        // selection. Every committed write invalidates this window. Reapply
        // the locale, spoiler settings and query scope on every request.
        if let Some(window) = self
            .visible
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            && window.matches(q)
        {
            return window.render(q, lang).map(Some);
        }
        let db = openplayer_storage::read_database(&self.path)?;
        let tx = db.begin_read()?;
        let (rows, mut index, mut header) = Rows::open(&tx)?;
        let query = Query::new(&q.text);
        let filtered = q.section == Section::Browse && !query.is_empty();
        let mut load = |id: &str| rows.load(&mut index, id, filtered.then_some(&query));
        let shape = if sources_only(q) {
            Shape::Sources
        } else if filtered {
            // Large or unselective searches use the existing in-memory path.
            // The fast path has a hard upper bound on materialized results.
            let Some(matched) = search::candidates(&rows.terms, &query, scan, header.home.total)?
            else {
                return Ok(None);
            };
            for id in matched {
                load(&id)?;
            }
            index.newest = Newest::build(&index.records);
            Shape::Search(q.text.clone())
        } else if q.section == Section::Browse {
            let limit = if q.limit == 0 {
                36
            } else {
                q.limit.min(128) as usize
            };
            let cards: Vec<Reference> =
                blocks::window(&rows.pages, header.browse, q.offset as usize, limit)?;
            for r in &cards {
                load(&r.0)?;
            }
            Shape::Browse(q.offset, q.limit, cards)
        } else {
            let home = &mut header.home;
            home.recent = blocks::window(&rows.pages, header.browse, 0, 12)?;
            for (name, ids) in [
                ("playing", &mut home.playing),
                ("favorites", &mut home.favorites),
            ] {
                ordered::visit(&rows.shelves, name, None, |key, _| {
                    ids.push(key.3.to_owned());
                    Ok(ids.len() < 10)
                })?;
            }
            ensure!(home.ids().count() <= 53, "Invalid catalog shelves");
            for id in home.ids() {
                load(id)?;
            }
            Shape::Home
        };
        let window = Window {
            index: Arc::new(index),
            header,
            shape,
        };
        let page = window.render(q, lang)?;
        *self.visible.lock().unwrap_or_else(|e| e.into_inner()) = Some(window);
        Ok(Some(page))
    }

    #[cfg(test)]
    pub(in super::super::super) fn decoded(&self) -> usize {
        self.visible(None).unwrap().records.len()
    }
}

impl Window {
    fn matches(&self, q: &CatalogQuery) -> bool {
        match &self.shape {
            Shape::Sources => sources_only(q),
            Shape::Home => q.section == Section::Home,
            Shape::Browse(offset, limit, _) => {
                q.section == Section::Browse
                    && q.text.is_empty()
                    && q.offset == *offset
                    && q.limit == *limit
            }
            Shape::Search(text) => q.section == Section::Browse && q.text == *text,
        }
    }

    fn render(&self, q: &CatalogQuery, lang: &'static str) -> Result<CatalogPage> {
        let index = &self.index;
        let mut page = index.header(lang, |id| self.header.counts.get(id).copied().unwrap_or(0));
        let reveal = index.reveal(q);
        match &self.shape {
            Shape::Sources => {
                page.total = page.sources.len() as u32;
                Ok(page)
            }
            Shape::Home => self.header.home.render(index, page, reveal, lang),
            Shape::Browse(_, _, cards) => {
                page.total = self.header.browse as u32;
                let unit = crate::player::locale::label(lang, "library.episodes");
                page.items = cards
                    .iter()
                    .map(|r| r.render(index, reveal, unit))
                    .collect::<Result<_>>()?;
                Ok(page)
            }
            Shape::Search(_) => {
                let mut results = index.page(q, lang)?;
                results.sources = page.sources;
                Ok(results)
            }
        }
    }
}

fn sources_only(q: &CatalogQuery) -> bool {
    matches!(
        q.section,
        Section::Sources | Section::Settings | Section::Remote | Section::Tasks
    )
}

fn supported(q: &CatalogQuery) -> bool {
    let all =
        q.source.is_empty() && q.category.is_empty() && q.library.is_empty() && q.season.is_none();
    match q.section {
        Section::Home => all && q.text.is_empty(),
        Section::Browse => {
            !Query::new(&q.text).is_empty()
                || (all
                    && !matches!(
                        q.order.as_str(),
                        "name" | "rating" | "episode" | "year" | "flat"
                    ))
        }
        _ => sources_only(q),
    }
}
