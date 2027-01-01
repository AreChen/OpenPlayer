//! Derived tables are transactional, disposable and versioned independently of
//! the media records. None of these keys or locators are sent to a guest.
mod read;
mod search;
mod write;
pub(super) use write::{Build, write};

use super::super::query::{Home, Reference, cover_priority};
use super::*;
use openplayer_storage::{blocks, ordered};

const VERSION: u32 = 1;
const HEADER: &str = "index.header";
const SEARCH: TableDefinition<u16, search::Bucket> = TableDefinition::new("index.terms");
const BROWSE: TableDefinition<u32, &[u8]> = TableDefinition::new("index.cards");
const SHOWS: TableDefinition<(&str, &str), &[u8]> = TableDefinition::new("index.shows");
const SHELVES: ordered::Definition = TableDefinition::new("index.shelves");

#[derive(Serialize, Deserialize)]
struct Header {
    version: u32,
    revision: u64,
    counts: BTreeMap<String, u32>,
    browse: usize,
    terms: u64,
    shelves: u64,
    shows: u64,
    home: Home,
}

impl Header {
    fn valid(&self, records: u64, terms: u64, pages: u64, shelves: u64, shows: u64) -> bool {
        self.version == VERSION
            && u64::from(self.home.total) == records
            && self.counts.values().map(|&n| u64::from(n)).sum::<u64>() == records
            && self.browse <= records as usize
            && terms == self.terms
            && self.terms <= records
            && (self.terms == 0) == (records == 0)
            && pages == blocks::count(self.browse)
            && self.shelves == shelves
            && self.shows == shows
    }
}

pub(super) struct Window {
    index: Arc<Index>,
    header: Header,
    shape: Shape,
}

enum Shape {
    Sources,
    Home,
    Browse(u32, u16, Vec<Reference>),
    Search(String),
}

#[cfg(test)]
impl Store {
    pub(in super::super) fn remove_projection(&self, rollback: bool) -> Result<()> {
        let db = Database::open(&self.path)?;
        let tx = db.begin_write()?;
        tx.delete_table(BROWSE)?;
        tx.delete_table(SEARCH)?;
        tx.delete_table(SHELVES)?;
        tx.delete_table(SHOWS)?;
        tx.open_table(SETTINGS)?.remove(HEADER)?;
        if rollback {
            tx.abort()?;
        } else {
            tx.commit()?;
        }
        Ok(())
    }

    pub(in super::super) fn index_bytes(&self) -> Result<u64> {
        let db = openplayer_storage::read_database(&self.path)?;
        let tx = db.begin_read()?;
        let tables = [
            tx.open_table(BROWSE)?.stats()?,
            tx.open_table(SHELVES)?.stats()?,
            tx.open_table(SEARCH)?.stats()?,
            tx.open_table(SHOWS)?.stats()?,
        ];
        let header = tx
            .open_table(SETTINGS)?
            .get(HEADER)?
            .context("Missing header")?
            .value()
            .len();
        Ok(header as u64
            + tables
                .iter()
                .map(|t| t.stored_bytes() + t.metadata_bytes() + t.fragmented_bytes())
                .sum::<u64>())
    }
}
