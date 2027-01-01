//! In-memory media catalog indexing, independent of any window or media backend.
//! Only the host holds records. The secondary indexes retain IDs and compact
//! card positions, never copies of descriptions, media URLs or credentials.

use std::{cmp::Reverse, collections::HashMap, hash::Hash, sync::Mutex};

pub mod order;

pub trait Entry {
    fn source(&self) -> &str;
    fn added(&self) -> u64;
    fn name(&self) -> &str;
}

fn order<'a>(id: &'a str, row: &'a impl Entry) -> (Reverse<u64>, &'a str, &'a str) {
    (Reverse(row.added()), row.name(), id)
}

fn reorders<R: Entry>(id: &str, old: Option<&R>, new: Option<&R>) -> bool {
    match (old, new) {
        (Some(old), Some(new)) => order(id, old) != order(id, new) || old.source() != new.source(),
        (None, None) => false,
        _ => true,
    }
}

/// Newest entries first, with deterministic ties even across independent sources.
#[derive(Default)]
pub struct Newest {
    ids: Vec<String>,
    counts: HashMap<String, u32>,
}

impl Newest {
    pub fn iter(&self) -> std::slice::Iter<'_, String> {
        self.ids.iter()
    }

    pub fn id_at(&self, position: usize) -> &str {
        &self.ids[position]
    }

    pub fn count(&self, source: &str) -> u32 {
        self.counts.get(source).copied().unwrap_or_default()
    }

    pub fn build<R: Entry>(records: &HashMap<String, R>) -> Self {
        let mut counts = HashMap::new();
        let mut rows = Vec::with_capacity(records.len());
        for (id, row) in records {
            *counts.entry(row.source()).or_default() += 1;
            // Cache borrowed keys only for the sort. Looking up both rows
            // through the full records map on each comparison is expensive.
            rows.push(order(id, row));
        }
        rows.sort_unstable();
        Self {
            ids: rows.into_iter().map(|(_, _, id)| id.to_owned()).collect(),
            counts: counts.into_iter().map(|(k, v)| (k.to_owned(), v)).collect(),
        }
    }

    /// Apply a committed patch under the owner's exclusive lock. Small changes
    /// only splice affected IDs. Progress updates do not move existing IDs.
    pub fn apply<R: Entry>(
        &mut self,
        records: &mut HashMap<String, R>,
        edits: HashMap<String, Option<R>>,
    ) {
        // Many splices are quadratic. Sort once for a bulk import or removal.
        if edits
            .iter()
            .filter(|(id, edit)| reorders(id, records.get(*id), edit.as_ref()))
            .nth(32)
            .is_some()
        {
            records.reserve(edits.len().saturating_sub(records.len()));
            for (id, edit) in edits {
                if let Some(row) = edit {
                    records.insert(id, row);
                } else {
                    records.remove(&id);
                }
            }
            *self = Self::build(records);
            return;
        }
        for (id, edit) in edits {
            let old = records.get(&id);
            if !reorders(&id, old, edit.as_ref()) {
                if let Some(row) = edit {
                    records.insert(id, row);
                }
                continue;
            }
            if let Some(row) = old {
                let position = self
                    .ids
                    .binary_search_by(|key| order(key, &records[key]).cmp(&order(&id, row)))
                    .expect("committed record must be indexed");
                self.ids.remove(position);
                let count = self.counts.get_mut(row.source()).expect("indexed source");
                *count -= 1;
                if *count == 0 {
                    self.counts.remove(row.source());
                }
            }
            if let Some(new) = edit {
                let position = self
                    .ids
                    .partition_point(|key| order(key, &records[key]) < order(&id, &new));
                self.ids.insert(position, id.clone());
                *self.counts.entry(new.source().to_owned()).or_default() += 1;
                records.insert(id, new);
            } else {
                records.remove(&id);
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Card {
    /// Position in the stable newest order, not a plugin-visible item ID.
    pub position: usize,
    /// A count of zero represents a playable item rather than a folder.
    pub count: u32,
}

/// Collapse the sorted matches into cards. The first appearance fixes a
/// group's position, but later entries can provide better cover art.
pub fn cards<T, G: Eq + Hash, P: Ord>(
    rows: impl IntoIterator<Item = (usize, T)>,
    mut group: impl FnMut(T) -> Option<(G, P)>,
) -> Vec<Card> {
    let mut grouped = HashMap::new();
    let mut cards = Vec::<Card>::new();
    for (position, row) in rows {
        if let Some((key, priority)) = group(row) {
            let (slot, best) = grouped.entry(key).or_insert_with(|| {
                let slot = cards.len();
                cards.push(Card { position, count: 0 });
                (slot, None)
            });
            let card = &mut cards[*slot];
            card.count += 1;
            if best.as_ref().is_none_or(|p| &priority > p) {
                *best = Some(priority);
                card.position = position;
            }
        } else {
            cards.push(Card { position, count: 0 });
        }
    }
    cards
}

/// Hold only the active ordered result. A different filter replaces it.
/// The caller invalidates it before publishing new records or settings.
#[derive(Default)]
pub struct Pages<K>(Mutex<Option<(K, Vec<Card>)>>);

impl<K: Eq> Pages<K> {
    pub fn clear(&mut self) {
        self.0.get_mut().unwrap_or_else(|e| e.into_inner()).take();
    }

    pub fn window(
        &self,
        key: K,
        offset: usize,
        limit: usize,
        build: impl FnOnce() -> Vec<Card>,
    ) -> (usize, Vec<Card>) {
        let select = |rows: &[Card]| {
            let first = offset.min(rows.len());
            let end = first.saturating_add(limit).min(rows.len());
            (rows.len(), rows[first..end].to_vec())
        };
        {
            let last = self.0.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((k, rows)) = last.as_ref()
                && *k == key
            {
                return select(rows);
            }
        }
        // A concurrent reader must not wait for an unrelated full search.
        let rows = build();
        let result = select(&rows);
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Some((key, rows));
        result
    }
}

#[cfg(test)]
mod tests;
