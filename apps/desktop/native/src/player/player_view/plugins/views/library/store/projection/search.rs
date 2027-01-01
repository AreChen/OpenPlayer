//! Keep normalized strings for nearby hashes together. A 100k catalog has
//! about 98 entries per bucket. This avoids a database lookup and page lock
//! on every title while retaining local updates for a single changed item.
use super::*;
use crate::player::search::Query;
use std::sync::atomic::AtomicUsize;

pub(super) type Bucket = Vec<(&'static str, &'static str, &'static str, &'static str)>;
const MAX_CANDIDATES: usize = 1024;

fn bucket(id: &str) -> Result<u16> {
    // IDs are m followed by a hexadecimal digest. Use its high ten bits.
    Ok(u16::from_str_radix(id.get(1..4).context("Invalid record ID")?, 16)? >> 2)
}

pub(super) fn update(
    terms: &mut redb::Table<'_, u16, Bucket>,
    old: &Index,
    patch: &Changes,
    reset: bool,
) -> Result<()> {
    let mut changes = BTreeMap::<u16, Vec<&Record>>::new();
    if reset {
        terms.retain(|_, _| false)?;
        for row in old.records.values() {
            if !patch.edits.contains_key(&row.id) {
                changes.entry(bucket(&row.id)?).or_default().push(row);
            }
        }
    } else if patch.edits.iter().all(|(id, edit)| {
        matches!((old.records.get(id), edit), (Some(a), Some(b)) if a.search == b.search)
    }) {
        return Ok(());
    }
    for (id, edit) in &patch.edits {
        let group = changes.entry(bucket(id)?).or_default();
        if let Some(row) = edit {
            group.push(row);
        }
    }
    for (key, edits) in changes {
        // Copy only unaffected entries of a touched bucket. A changed item
        // may be a one-row edit against a partially loaded catalog.
        let mut keep = Vec::new();
        if !reset && let Some(block) = terms.get(key)? {
            for (id, text, full, initials) in block.value() {
                if !patch.edits.contains_key(id) {
                    keep.push((
                        id.to_owned(),
                        text.to_owned(),
                        full.to_owned(),
                        initials.to_owned(),
                    ));
                }
            }
        }
        let mut rows: Vec<_> = edits
            .into_iter()
            .map(|row| {
                let (literal, full, initials) = row.search.forms();
                (row.id.as_str(), literal, full, initials)
            })
            .collect();
        rows.extend(keep.iter().map(|(id, text, full, initials)| {
            (id.as_str(), text.as_str(), full.as_str(), initials.as_str())
        }));
        if rows.is_empty() {
            terms.remove(key)?;
        } else {
            terms.insert(key, &rows)?;
        }
    }
    Ok(())
}

pub(super) fn candidates(
    terms: &redb::ReadOnlyTable<u16, Bucket>,
    query: &Query,
    scan: &Scan<'_>,
    count: u32,
) -> Result<Option<Vec<String>>> {
    let cores =
        if count >= 8192 && openplayer_tasks::BACKGROUND.load() == openplayer_tasks::Load::Idle {
            std::thread::available_parallelism().map_or(1, usize::from)
        } else {
            1
        };
    let ranges = if cores >= 8 && count >= 32768 {
        vec![
            terms.range(..256)?,
            terms.range(256..512)?,
            terms.range(512..768)?,
            terms.range(768..)?,
        ]
    } else if cores >= 4 {
        vec![terms.range(..512)?, terms.range(512..)?]
    } else {
        vec![terms.iter()?]
    };
    let total = AtomicUsize::new(0);
    let scanned = AtomicUsize::new(0);
    let find = |range: redb::Range<'_, u16, Bucket>| -> Result<Vec<String>> {
        let mut found = Vec::new();
        let mut processed = 0;
        for (n, pair) in range.enumerate() {
            if n.is_multiple_of(32) {
                scan.checkpoint(n * 64)?;
                if total.load(Ordering::Relaxed) > MAX_CANDIDATES {
                    break;
                }
            }
            let (_, block) = pair?;
            for (id, literal, full, initials) in block.value() {
                processed += 1;
                if query.matches_forms(literal, full, initials) {
                    if total.fetch_add(1, Ordering::Relaxed) >= MAX_CANDIDATES {
                        break;
                    }
                    found.push(id.to_owned());
                }
            }
        }
        scanned.fetch_add(processed, Ordering::Relaxed);
        Ok(found)
    };
    let mut ranges = ranges.into_iter();
    let first = ranges.next().expect("at least one range");
    let ids = std::thread::scope(|scope| -> Result<Vec<String>> {
        let workers = ranges
            .map(|r| scope.spawn(move || find(r)))
            .collect::<Vec<_>>();
        let mut ids = find(first)?;
        for worker in workers {
            ids.extend(
                worker
                    .join()
                    .map_err(|_| anyhow::anyhow!("Failed catalog search"))??,
            );
        }
        Ok(ids)
    })?;
    if total.into_inner() > MAX_CANDIDATES {
        return Ok(None);
    }
    ensure!(
        scanned.into_inner() == count as usize,
        "Incomplete search projection"
    );
    Ok(Some(ids))
}
