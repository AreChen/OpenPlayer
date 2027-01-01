//! Host-managed, plugin-private indexes for API 3 views on OpenPlayer 4.4+.
//! IDs are keys in the calling package's namespace. No operation opens media.
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// Bounds are UTF-8 bytes except for record, batch, page and tag counts.
/// The host enforces RECORDS and BYTES across all collections of one plugin.
pub mod index_limits {
    pub const RECORDS: usize = 100_000;
    pub const BYTES: usize = 64 * 1024 * 1024;
    pub const BATCH: usize = 256;
    pub const PAGE: usize = 100;
    pub const TITLE: usize = 512;
    pub const TEXT: usize = 4096;
    pub const TAGS: usize = 16;
    pub const TAG: usize = 64;
    pub const COLLECTION: usize = 64;
    pub const SOURCE: usize = 64;
    pub const ID: usize = 128;
    pub const QUERY: usize = 256;
    pub const CURSOR: usize = 2048;
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct IndexDocument {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub tags: Vec<String>,
    /// Larger numbers come first when sorting by Newest.
    #[serde(default)]
    pub order: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum IndexSort {
    #[default]
    Newest,
    Title,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct IndexQuery {
    pub source: Option<String>,
    pub text: String,
    pub tag: Option<String>,
    pub sort: IndexSort,
    /// Pass back unchanged only with the original query.
    pub cursor: Option<String>,
    pub limit: u16,
}

impl Default for IndexQuery {
    fn default() -> Self {
        Self {
            source: None,
            text: String::new(),
            tag: None,
            sort: IndexSort::default(),
            cursor: None,
            limit: 20,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum IndexRequest {
    /// Replace and remove source-local IDs in one transaction.
    Patch {
        collection: String,
        source: String,
        #[serde(default)]
        upserts: Vec<IndexDocument>,
        #[serde(default)]
        removals: Vec<String>,
    },
    ClearSource {
        collection: String,
        source: String,
    },
    /// A read-only first page may also be requested on Open.
    Query {
        collection: String,
        #[serde(default)]
        query: IndexQuery,
    },
    Get {
        collection: String,
        source: String,
        id: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct IndexHit {
    pub source: String,
    pub id: String,
    pub title: String,
    pub order: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum IndexResult {
    Updated {
        revision: u64,
    },
    Page {
        revision: u64,
        items: Vec<IndexHit>,
        cursor: Option<String>,
        /// Discard the old cursor and request the first page.
        stale: bool,
    },
    Record {
        record: Option<IndexDocument>,
    },
}

fn key(text: &str, max: usize) -> bool {
    crate::manifest::human_text(text, max)
        && text.trim() == text
        && !matches!(text, "." | "..")
        && !text.contains(['/', '\\', ':'])
}

impl IndexRequest {
    /// Validate shapes before crossing the Wasm boundary. The host also checks
    /// permissions, user gesture, policy, source ownership and remaining quota.
    pub fn validate(&self) -> Result<(), String> {
        use crate::manifest::human_text;
        use index_limits as max;
        let (collection, source) = match self {
            Self::Patch {
                collection,
                source,
                upserts,
                removals,
            } => {
                if !(1..=max::BATCH).contains(&(upserts.len() + removals.len())) {
                    return Err("invalid index batch size".into());
                }
                let mut ids = HashSet::new();
                if upserts
                    .iter()
                    .map(|d| &d.id)
                    .chain(removals)
                    .any(|id| !key(id, max::ID) || !ids.insert(id))
                {
                    return Err("invalid or repeated index ID".into());
                }
                for doc in upserts {
                    if !human_text(&doc.title, max::TITLE)
                        || doc.text.len() > max::TEXT
                        || doc.text.contains('\0')
                        || doc.tags.len() > max::TAGS
                        || doc.tags.iter().any(|tag| !human_text(tag, max::TAG))
                    {
                        return Err("invalid index document".into());
                    }
                }
                (collection, Some(source))
            }
            Self::ClearSource { collection, source } => (collection, Some(source)),
            Self::Get {
                collection,
                source,
                id,
            } => {
                if !key(id, max::ID) {
                    return Err("invalid index ID".into());
                }
                (collection, Some(source))
            }
            Self::Query { collection, query } => {
                if !(1..=max::PAGE).contains(&usize::from(query.limit))
                    || query.text.len() > max::QUERY
                    || query.text.chars().any(char::is_control)
                    || query.tag.as_ref().is_some_and(|v| !human_text(v, max::TAG))
                    || query
                        .cursor
                        .as_ref()
                        .is_some_and(|v| !human_text(v, max::CURSOR))
                {
                    return Err("invalid index query".into());
                }
                (collection, query.source.as_ref())
            }
        };
        if !key(collection, max::COLLECTION) || source.is_some_and(|v| !key(v, max::SOURCE)) {
            return Err("invalid index collection or source".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
