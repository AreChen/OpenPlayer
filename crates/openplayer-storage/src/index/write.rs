use super::*;
use std::{collections::HashSet, fs};

impl Index {
    /// A transaction applies all edits or none. The host must recheck the
    /// initiating view and its current write grant in the guard.
    pub fn update(
        &self,
        collection: &str,
        source: &str,
        upserts: &[Document],
        removals: &[String],
        guard: impl Fn() -> bool,
    ) -> Result<u64> {
        ensure!(
            (1..=MAX_BATCH).contains(&upserts.len().saturating_add(removals.len())),
            "Invalid batch size"
        );
        let mut ids = HashSet::new();
        for row in upserts {
            row.validate()?;
            ensure!(ids.insert(&row.id), "Duplicate index key");
        }
        for id in removals {
            require_key(id, MAX_ID)?;
            ensure!(ids.insert(id), "Duplicate index key");
        }
        self.mutate(collection, source, guard, |batch| {
            for id in removals {
                batch.remove(id)?;
            }
            for row in upserts {
                let key = (collection, source, row.id.as_str());
                let bytes = serde_json::to_vec(row)?;
                if let Some(previous) = batch.docs.get(key)? {
                    if previous.value() == bytes {
                        continue;
                    }
                    batch.order.remove(key, previous.value())?;
                }
                batch.order.insert(key, row, bytes.len())?;
                batch.docs.insert(key, bytes.as_slice())?;
            }
            Ok(())
        })
    }

    pub fn clear_source(
        &self,
        collection: &str,
        source: &str,
        guard: impl Fn() -> bool,
    ) -> Result<u64> {
        self.mutate(collection, source, &guard, |batch| {
            // The source is a contiguous prefix. Retain at most one batch
            // of keys in memory, while the entire clear is one atomic revision.
            loop {
                ensure!(guard(), "Index operation cancelled");
                let mut ids = Vec::new();
                for entry in batch
                    .docs
                    .range((collection, source, "")..)?
                    .take(MAX_BATCH)
                {
                    let (key, _) = entry?;
                    let (c, s, id) = key.value();
                    if (c, s) != (collection, source) {
                        break;
                    }
                    ids.push(id.to_string());
                }
                for id in &ids {
                    batch.remove(id)?;
                }
                if ids.len() < MAX_BATCH {
                    break;
                }
            }
            Ok(())
        })
    }

    fn mutate(
        &self,
        collection: &str,
        source: &str,
        guard: impl Fn() -> bool,
        apply: impl FnOnce(&mut Batch<'_, '_>) -> Result<()>,
    ) -> Result<u64> {
        self.check(collection, Some(source))?;
        ensure!(guard(), "Index operation cancelled");
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let db = Database::create(&self.path)?;
        let transaction = db.begin_write()?;
        let revision = {
            let mut namespace = transaction.open_table(META)?;
            let docs = transaction.open_table(DOCS)?;
            let header = if namespace.is_empty()? && docs.is_empty()? {
                Meta {
                    owner: self.owner.clone(),
                    version: VERSION,
                    records: 0,
                    bytes: 0,
                    revision: 0,
                }
            } else {
                Meta::load(&self.owner, &namespace, &docs)?
            };
            let order = transaction.open_table(ORDER)?;
            let stale = header.version != VERSION || order.len()? != header.records * 2;
            let mut batch = Batch {
                collection,
                source,
                docs,
                order: Projection {
                    table: order,
                    meta: header,
                    changed: false,
                    stale,
                },
            };
            apply(&mut batch)?;
            let mut projection = batch.order;
            let meta = &mut projection.meta;
            ensure!(
                meta.records <= MAX_RECORDS as u64 && meta.bytes <= MAX_BYTES as u64,
                "Plugin index quota exceeded"
            );
            if projection.changed {
                meta.revision = meta
                    .revision
                    .checked_add(1)
                    .context("Index revision exhausted")?;
            }
            if projection.stale || projection.table.len()? != meta.records * 2 {
                // A missing, incompatible or incomplete projection never becomes
                // the source of truth. Drop and repopulate it from this snapshot.
                drop(projection.table);
                transaction.delete_table(ORDER)?;
                let mut order = transaction.open_table(ORDER)?;
                for (n, entry) in batch.docs.iter()?.enumerate() {
                    if n % MAX_BATCH == 0 {
                        ensure!(guard(), "Index operation cancelled");
                    }
                    let (key, value) = entry?;
                    let key = key.value();
                    let row = Document::decode(key.2, value.value())?;
                    insert_keys(&mut order, key, &row)?;
                }
                meta.version = VERSION;
            }
            namespace.insert("header", serde_json::to_vec(meta)?.as_slice())?;
            meta.revision
        };
        ensure!(guard(), "Index operation cancelled");
        transaction.commit()?;
        Ok(revision)
    }
}

struct Batch<'t, 'a> {
    collection: &'a str,
    source: &'a str,
    docs: redb::Table<'t, Id<'static>, &'static [u8]>,
    order: Projection<'t>,
}

impl Batch<'_, '_> {
    fn remove(&mut self, id: &str) -> Result<()> {
        let key = (self.collection, self.source, id);
        if let Some(old) = self.docs.remove(key)? {
            self.order.remove(key, old.value())?;
        }
        Ok(())
    }
}

struct Projection<'t> {
    table: ordered::Table<'t>,
    meta: Meta,
    changed: bool,
    stale: bool,
}

fn insert_keys(order: &mut ordered::Table<'_>, key: Id<'_>, row: &Document) -> Result<()> {
    for sort in [Sort::Newest, Sort::Title] {
        let scope = scope(key.0, sort);
        order.insert(row.key(&scope, sort, key.1), &[][..])?;
    }
    Ok(())
}

fn size(key: Id<'_>, bytes: usize) -> u64 {
    (key.0.len() + key.1.len() + key.2.len() + bytes) as u64
}

impl Projection<'_> {
    fn insert(&mut self, key: Id<'_>, row: &Document, bytes: usize) -> Result<()> {
        if !self.stale {
            insert_keys(&mut self.table, key, row)?;
        }
        self.meta.records += 1;
        self.meta.bytes += size(key, bytes);
        self.changed = true;
        Ok(())
    }

    fn remove(&mut self, key: Id<'_>, bytes: &[u8]) -> Result<()> {
        let row = Document::decode(key.2, bytes)?;
        if !self.stale {
            for sort in [Sort::Newest, Sort::Title] {
                let scope = scope(key.0, sort);
                self.stale |= self.table.remove(row.key(&scope, sort, key.1))?.is_none();
            }
        }
        self.meta.records = self
            .meta
            .records
            .checked_sub(1)
            .context("Invalid record count")?;
        self.meta.bytes = self
            .meta
            .bytes
            .checked_sub(size(key, bytes.len()))
            .context("Invalid quota")?;
        self.changed = true;
        Ok(())
    }
}
