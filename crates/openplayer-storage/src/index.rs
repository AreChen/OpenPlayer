//! Host-owned persistent indexes for API 3 views. Each plugin has a dedicated
//! database. Collection and source IDs are always keys, never filesystem paths.
//! Both projections and the revision commit atomically with the source records.
mod read;
#[cfg(test)]
mod tests;
mod write;

use super::ordered;
use anyhow::{Context, Result, ensure};
use openplayer_catalog::order::Key;
pub use openplayer_catalog::order::Sort;
use redb::{Database, ReadableDatabase, ReadableTable, ReadableTableMetadata, TableDefinition};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const MAX_RECORDS: usize = 100_000;
pub const MAX_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_BATCH: usize = 256;
pub const MAX_PAGE: usize = 100;
pub const MAX_TITLE: usize = 512;
pub const MAX_TEXT: usize = 4096;
pub const MAX_TAGS: usize = 16;
pub const MAX_TAG: usize = 64;
pub const MAX_COLLECTION: usize = 64;
pub const MAX_SOURCE: usize = 64;
pub const MAX_ID: usize = 128;
pub const MAX_QUERY: usize = 256;
pub const MAX_CURSOR: usize = 2048;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Document {
    pub id: String,
    pub title: String,
    pub text: String,
    pub tags: Vec<String>,
    pub order: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    pub source: Option<String>,
    pub text: String,
    pub tag: Option<String>,
    pub sort: Sort,
    pub cursor: Option<String>,
    pub limit: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Hit {
    pub id: String,
    pub source: String,
    pub title: String,
    pub order: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Page {
    pub revision: u64,
    pub items: Vec<Hit>,
    pub cursor: Option<String>,
    pub stale: bool,
}

#[derive(Clone, Debug)]
pub struct Index {
    path: PathBuf,
    owner: String,
}

impl Index {
    pub fn new(path: PathBuf, owner: impl Into<String>) -> Self {
        Self {
            path,
            owner: owner.into(),
        }
    }

    fn check(&self, collection: &str, source: Option<&str>) -> Result<()> {
        ensure!(!self.owner.is_empty(), "Missing index owner");
        require_key(collection, MAX_COLLECTION)?;
        if let Some(source) = source {
            require_key(source, MAX_SOURCE)?;
        }
        Ok(())
    }
}

const VERSION: u32 = 1;
type Id<'a> = (&'a str, &'a str, &'a str);
const DOCS: TableDefinition<Id, &[u8]> = TableDefinition::new("documents");
const META: TableDefinition<&str, &[u8]> = TableDefinition::new("namespace");
const ORDER: ordered::Definition = TableDefinition::new("order");

#[derive(Serialize, Deserialize)]
struct Meta {
    owner: String,
    revision: u64,
    records: u64,
    bytes: u64,
    version: u32,
}

impl Meta {
    fn load(
        owner: &str,
        meta: &impl ReadableTable<&'static str, &'static [u8]>,
        docs: &impl ReadableTableMetadata,
    ) -> Result<Self> {
        let header = meta.get("header")?.context("Missing index header")?;
        let header: Self = serde_json::from_slice(header.value())?;
        ensure!(header.owner == owner, "Mismatched index owner");
        ensure!(
            header.records == docs.len()?
                && header.records <= MAX_RECORDS as u64
                && header.bytes <= MAX_BYTES as u64,
            "Invalid document snapshot"
        );
        Ok(header)
    }
}

fn require_label(key: &str, max: usize) -> Result<()> {
    ensure!(
        key.len() <= max && !key.trim().is_empty() && !key.chars().any(char::is_control),
        "Invalid index field"
    );
    Ok(())
}

fn require_key(key: &str, max: usize) -> Result<()> {
    require_label(key, max)?;
    ensure!(
        key.trim() == key && !matches!(key, "." | "..") && !key.contains(['/', '\\', ':']),
        "Invalid index key"
    );
    Ok(())
}

fn scope(collection: &str, sort: Sort) -> String {
    match sort {
        Sort::Newest => format!("n{collection}"),
        Sort::Title => format!("t{collection}"),
    }
}

impl Document {
    fn key<'a>(&'a self, scope: &'a str, sort: Sort, source: &'a str) -> Key<'a> {
        sort.key(scope, self.order, &self.title, &self.id, source)
    }

    fn decode(id: &str, value: &[u8]) -> Result<Self> {
        let document: Self = serde_json::from_slice(value)?;
        ensure!(document.id == id, "Mismatched index record");
        document.validate()?;
        Ok(document)
    }

    fn validate(&self) -> Result<()> {
        require_key(&self.id, MAX_ID)?;
        require_label(&self.title, MAX_TITLE)?;
        ensure!(
            self.text.len() <= MAX_TEXT && !self.text.contains('\0') && self.tags.len() <= MAX_TAGS,
            "Invalid index fields"
        );
        for tag in &self.tags {
            require_label(tag, MAX_TAG)?;
        }
        Ok(())
    }
}
