//! A derived ordered table inside the same transaction as its owner records.
//! Scope, order keys and value encoding belong to the caller. Never expose
//! this table, a transaction or a database handle to the guest.

use openplayer_catalog::order::{Key, first};
use redb::{ReadableTable, TableDefinition};
use std::ops::Bound;

pub type Definition = TableDefinition<'static, Key<'static>, &'static [u8]>;
pub type Table<'t> = redb::Table<'t, Key<'static>, &'static [u8]>;

/// Seek directly past a previously returned key or to the start of a scope.
/// A visitor returning false stops the scan without materializing a result set.
pub fn visit(
    table: &impl ReadableTable<Key<'static>, &'static [u8]>,
    scope: &str,
    after: Option<Key<'_>>,
    mut visitor: impl FnMut(Key<'_>, &[u8]) -> anyhow::Result<bool>,
) -> anyhow::Result<()> {
    let start = match after {
        Some(key) => {
            anyhow::ensure!(key.0 == scope, "Mismatched index scope");
            Bound::Excluded(key)
        }
        None => Bound::Included(first(scope)),
    };
    for entry in table.range((start, Bound::Unbounded))? {
        let (key, value) = entry?;
        let key = key.value();
        if key.0 != scope || !visitor(key, value.value())? {
            break;
        }
    }
    Ok(())
}
