use super::*;
use openplayer_catalog::order::Sort;
use std::cmp::Reverse;

impl Store {
    /// Changing one row (a favorite, title or progress) shouldn't
    /// materialize the rest of a cold catalog. Edits that may move cards
    /// between groups still need the complete grouping input.
    pub(in super::super::super) fn update(
        &self,
        id: &str,
        op: impl FnOnce(&mut Record) -> Result<()>,
    ) -> Result<()> {
        self.update_with_options(id, |row, _| op(row))
    }

    pub(in super::super::super) fn update_with_options(
        &self,
        id: &str,
        op: impl FnOnce(&mut Record, &mut BTreeMap<String, String>) -> Result<()>,
    ) -> Result<()> {
        let guard = self
            .writer
            .lock()
            .map_err(|_| anyhow::anyhow!("Catalog unavailable"))?;
        let active = self.selection(Some(id))?;
        let Some((page, revision)) = active else {
            drop(guard);
            return self.change(|old, patch| {
                let mut next = old.entry(id)?.clone();
                op(&mut next, &mut patch.config.options)?;
                patch.put(next);
                Ok(())
            });
        };
        let previous = page.entry(id)?;
        let mut next = previous.clone();
        let mut patch = Changes {
            config: page.config.clone(),
            edits: HashMap::new(),
            shows: None,
        };
        op(&mut next, &mut patch.config.options)?;
        next.validate()?;
        ensure!(next.id == id, "Invalid catalog edit");
        if changes_cards(previous, &next) {
            let options = patch.config.options;
            drop(guard);
            return self.change(|index, patch| {
                ensure!(
                    index.entry(id)? == previous && index.config.options == page.config.options,
                    "Stale catalog page"
                );
                patch.config.options = options;
                patch.put(next);
                Ok(())
            });
        }
        let db = Database::open(&self.path)?;
        let tx = db.begin_write()?;
        if patch.config.options != page.config.options {
            tx.open_table(SETTINGS)?
                .insert("catalog", serde_json::to_vec(&patch.config)?.as_slice())?;
        }
        tx.open_table(RECORDS)?
            .insert(id, serde_json::to_vec(&next)?.as_slice())?;
        patch.put(next);
        write(&tx, &page, &patch, Build::Visible(revision))?;
        tx.commit()?;
        self.visible
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        Ok(())
    }
}

fn changes_cards(old: &Record, row: &Record) -> bool {
    old.added != row.added
        || old.name != row.name
        || old.source != row.source
        || old.missing != row.missing
        || old.series_key() != row.series_key()
        || old.meta.collection != row.meta.collection
        || old.meta.year != row.meta.year
        || old.meta.episode.is_some() != row.meta.episode.is_some()
        || old.meta.absolute_episode.is_some() != row.meta.absolute_episode.is_some()
        || cover_priority(old) != cover_priority(row)
}

fn shelf(table: &mut ordered::Table<'_>, row: &Record, remove: bool) -> Result<()> {
    let mut put = |scope, date, title: &str| -> Result<()> {
        let key = Sort::Newest.key(scope, date, title, &row.id, &row.source);
        if remove {
            table.remove(key)?;
        } else {
            table.insert(key, &[][..])?;
        }
        Ok(())
    };
    if row.in_progress() {
        // Equal last-played times preserve the underlying newest order.
        put(
            "playing",
            row.played,
            &format!("{:016x}{}", !row.added, row.name),
        )?;
    }
    if row.favorite {
        put("favorites", row.added, &row.name)?;
    }
    Ok(())
}

fn snapshot(old: &Index, patch: &Changes) -> Result<Header> {
    // Borrow the post-commit view, without publishing any edit to readers
    // before commit or cloning every media record during a scan.
    let config = &patch.config;
    let mut rows: Vec<_> = old
        .records
        .iter()
        .filter(|(id, _)| !patch.edits.contains_key(*id))
        .map(|(_, r)| r)
        .chain(patch.edits.values().flatten())
        .collect();
    let mut counts = BTreeMap::<String, u32>::new();
    for row in &rows {
        ensure!(config.sources.contains_key(&row.source), "Unknown source");
        if let Some(n) = counts.get_mut(&row.source) {
            *n += 1;
        } else {
            counts.insert(row.source.clone(), 1);
        }
    }
    rows.sort_unstable_by(|a, b| {
        (Reverse(a.added), &a.name, &a.id).cmp(&(Reverse(b.added), &b.name, &b.id))
    });
    let groups = config.collections_for(&rows, |id| match patch.edits.get(id) {
        Some(row) => row.as_ref().and_then(|r| r.meta.year),
        None => old.records.get(id).and_then(|r| r.meta.year),
    });
    let home = Home::from_rows(&rows, groups, usize::MAX);
    Ok(Header {
        version: VERSION,
        revision: 0,
        counts,
        browse: home.recent.len(),
        terms: 0,
        shelves: 0,
        shows: 0,
        home,
    })
}

#[derive(Clone, Copy)]
pub(in super::super) enum Build<'a, 's> {
    Changed,
    Repair(&'a Scan<'s>),
    Visible(u64),
}

pub(in super::super) fn write(
    tx: &redb::WriteTransaction,
    old: &Index,
    patch: &Changes,
    build: Build<'_, '_>,
) -> Result<()> {
    let mut settings = tx.open_table(SETTINGS)?;
    let prior = settings
        .get(HEADER)?
        .and_then(|v| serde_json::from_slice::<Header>(v.value()).ok());
    let revision = prior.as_ref().map_or(0, |h| h.revision);
    let records = match build {
        Build::Visible(expected) => {
            ensure!(expected == revision, "Stale catalog page");
            tx.open_table(RECORDS)?.len()?
        }
        _ => old.records.len() as u64,
    };
    let mut terms = tx.open_table(SEARCH)?;
    let mut pages = tx.open_table(BROWSE)?;
    let mut shelves = tx.open_table(SHELVES)?;
    let mut shows = tx.open_table(SHOWS)?;
    let mut header = match prior {
        Some(h)
            if !matches!(build, Build::Repair(_))
                && h.valid(
                    records,
                    terms.len()?,
                    pages.len()?,
                    shelves.len()?,
                    shows.len()?,
                ) =>
        {
            Some(h)
        }
        _ => None,
    };
    let reset = header.is_none();
    let mut regroup = reset
        || old.config.collections != patch.config.collections
        || old.config.sources.iter().any(|(id, source)| {
            patch
                .config
                .sources
                .get(id)
                .is_none_or(|s| s.category != source.category || s.label != source.label)
        });
    if reset {
        shelves.retain(|_, _| false)?;
        shows.retain(|_, _| false)?;
        for (n, row) in old.records.values().enumerate() {
            if let Build::Repair(scan) = build
                && n.is_multiple_of(256)
            {
                scan.checkpoint(n)?;
            }
            if !patch.edits.contains_key(&row.id) {
                shelf(&mut shelves, row, false)?;
            }
        }
    }
    search::update(&mut terms, old, patch, reset)?;
    for (id, edit) in &patch.edits {
        let previous = old.records.get(id).filter(|_| !reset);
        if let Some(row) = previous {
            shelf(&mut shelves, row, true)?;
        }
        if let Some(row) = edit {
            shelf(&mut shelves, row, false)?;
            regroup |= previous.is_none_or(|r| changes_cards(r, row));
        } else {
            regroup = true;
        }
    }
    // The source format stores shows as one JSON object per server. A separate
    // derived table lets a cold page load only the series that are visible.
    for source in old
        .shows
        .keys()
        .chain(patch.shows.iter().map(|(id, _)| id))
        .collect::<HashSet<_>>()
    {
        let changed = patch.shows.as_ref().filter(|(id, _)| id == source);
        if !reset && changed.is_none() && patch.config.sources.contains_key(source) {
            continue;
        }
        if !reset && let Some(entries) = old.shows.get(source) {
            for id in entries.keys() {
                shows.remove((source.as_str(), id.as_str()))?;
            }
        }
        if patch.config.sources.contains_key(source)
            && let Some(entries) = changed
                .map(|(_, entries)| entries)
                .or_else(|| old.shows.get(source))
        {
            for (id, data) in entries {
                shows.insert(
                    (source.as_str(), id.as_str()),
                    serde_json::to_vec(data)?.as_slice(),
                )?;
            }
        }
    }
    ensure!(
        !regroup || !matches!(build, Build::Visible(_)),
        "Stale catalog page"
    );
    if regroup {
        let rebuilt = snapshot(old, patch)?;
        blocks::replace(&mut pages, &rebuilt.home.recent)?;
        header = Some(rebuilt);
    }
    let mut header = header.context("Missing catalog projection")?;
    header.revision = revision
        .checked_add(1)
        .context("Catalog revision exhausted")?;
    header.shelves = shelves.len()?;
    header.shows = shows.len()?;
    header.terms = terms.len()?;
    ensure!(
        header.valid(
            tx.open_table(RECORDS)?.len()?,
            terms.len()?,
            pages.len()?,
            header.shelves,
            header.shows
        ),
        "Inconsistent catalog projection"
    );
    settings.insert(HEADER, serde_json::to_vec(&header)?.as_slice())?;
    Ok(())
}
