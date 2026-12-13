//! Persistent data shared by playback and the desktop. Keep the database open
//! only for the duration of a read or transaction.
pub mod playback_store;
mod store_schema;

use redb::{Database, ReadableDatabase, ReadableTable, TableDefinition};
use std::{collections::BTreeMap, fs, path::Path};

const SETTINGS: TableDefinition<&str, &str> = TableDefinition::new("settings_kv");

pub fn settings(
    path: &Path,
    keys: impl IntoIterator<Item = &'static str>,
) -> anyhow::Result<BTreeMap<&'static str, String>> {
    if !path.is_file() {
        return Ok(BTreeMap::new());
    }
    let database = Database::open(path)?;
    let transaction = database.begin_read()?;
    let table = match transaction.open_table(SETTINGS) {
        Ok(table) => table,
        Err(redb::TableError::TableDoesNotExist(_)) => return Ok(BTreeMap::new()),
        Err(error) => return Err(error.into()),
    };
    let mut values = BTreeMap::new();
    for key in keys {
        if let Some(value) = table.get(key)? {
            values.insert(key, value.value().to_owned());
        }
    }
    Ok(values)
}

pub fn insert_if_missing(path: &Path, key: &str, value: &str) -> anyhow::Result<Option<String>> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let database = Database::create(path)?;
    let transaction = database.begin_write()?;
    {
        let mut table = transaction.open_table(SETTINGS)?;
        let existing = table.get(key)?.map(|value| value.value().to_owned());
        if let Some(value) = existing {
            return Ok(Some(value));
        }
        table.insert(key, value)?;
    }
    transaction.commit()?;
    Ok(None)
}

pub fn write_settings(
    path: &Path,
    pending: &mut BTreeMap<&'static str, Option<String>>,
) -> anyhow::Result<()> {
    if pending.is_empty() {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let database = Database::create(path)?;
    let transaction = database.begin_write()?;
    {
        let mut table = transaction.open_table(SETTINGS)?;
        for (&key, value) in pending.iter() {
            if let Some(value) = value {
                table.insert(key, value.as_str())?;
            } else {
                table.remove(key)?;
            }
        }
    }
    transaction.commit()?;
    pending.clear();
    Ok(())
}
