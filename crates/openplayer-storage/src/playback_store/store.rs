use std::{fs, path::PathBuf};

use super::{
    HISTORY_BY_PATH, HISTORY_BY_UPDATED, MEDIA_SETTINGS_BY_PATH, NETWORK_STREAMS_BY_UPDATED,
    NETWORK_STREAMS_BY_URL, PLAYBACK_SETTINGS, PlaybackStore, helpers::create_database_with_retry,
};

const TABLES: &[redb::TableDefinition<&str, &str>] = &[
    HISTORY_BY_PATH,
    HISTORY_BY_UPDATED,
    PLAYBACK_SETTINGS,
    MEDIA_SETTINGS_BY_PATH,
    NETWORK_STREAMS_BY_URL,
    NETWORK_STREAMS_BY_UPDATED,
];

impl PlaybackStore {
    /// Never block speculative decoder startup on another writer.
    pub fn probe_resume(path: &std::path::Path, source: &str) -> Option<f64> {
        let database = redb::ReadOnlyDatabase::open(path).ok()?;
        PlaybackStore { database }.resume_position(source).ok()
    }

    /// Prefer a short shared read. Release it before initializing legacy tables.
    pub fn open_read(
        path: &std::path::Path,
    ) -> Result<PlaybackStore<redb::ReadOnlyDatabase>, String> {
        let read = || {
            crate::read_database(path).map_err(|e| format!("failed to read playback database: {e}"))
        };
        let mut database = read()?;
        if !crate::store_schema::has_string_tables(&database, TABLES)? {
            drop(database);
            drop(Self::open(path.to_owned())?);
            database = read()?;
        }
        Ok(PlaybackStore { database })
    }

    pub fn open(path: PathBuf) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("failed to create playback history directory: {error}"))?;
        }

        let database = create_database_with_retry(&path, "playback history")?;
        let store = Self { database };
        store.initialize()?;
        Ok(store)
    }

    pub(super) fn initialize(&self) -> Result<(), String> {
        crate::store_schema::ensure_string_tables(&self.database, TABLES)
            .map(|_| ())
            .map_err(|error| format!("failed to initialize store schema: {error}"))
    }
}
