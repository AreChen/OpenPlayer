//! Page a compact, sorted projection by offset without scanning earlier pages.
//! Keep this table in the same redb transaction as the owner's source records.
use anyhow::{Context, Result, ensure};
use redb::{ReadableTable, Table};
use serde::{Serialize, de::DeserializeOwned};

const ROWS: usize = 128;

pub fn count(total: usize) -> u64 {
    total.div_ceil(ROWS) as u64
}

pub fn replace<T: Serialize>(table: &mut Table<'_, u32, &'static [u8]>, rows: &[T]) -> Result<()> {
    for (n, block) in rows.chunks(ROWS).enumerate() {
        let n = u32::try_from(n)?;
        let bytes = serde_json::to_vec(block)?;
        if table.get(n)?.is_none_or(|value| value.value() != bytes) {
            table.insert(n, bytes.as_slice())?;
        }
    }
    let first_removed = u32::try_from(count(rows.len()))?;
    table.retain_in(first_removed.., |_, _| false)?;
    Ok(())
}

pub fn window<T: DeserializeOwned>(
    table: &impl ReadableTable<u32, &'static [u8]>,
    total: usize,
    mut offset: usize,
    limit: usize,
) -> Result<Vec<T>> {
    ensure!(limit <= ROWS, "Page too large");
    let end = offset.saturating_add(limit).min(total);
    let mut out = Vec::with_capacity(end.saturating_sub(offset));
    while offset < end {
        let n = offset / ROWS;
        let data = table
            .get(u32::try_from(n)?)?
            .context("Missing index block")?;
        let block: Vec<T> = serde_json::from_slice(data.value())?;
        ensure!(
            block.len() == (total - n * ROWS).min(ROWS),
            "Invalid index block"
        );
        let count = (end - offset).min(ROWS - offset % ROWS);
        out.extend(block.into_iter().skip(offset % ROWS).take(count));
        offset += count;
    }
    Ok(out)
}
