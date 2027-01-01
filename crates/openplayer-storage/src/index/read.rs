use super::*;
use sha2::{Digest, Sha256};

type Docs = redb::ReadOnlyTable<Id<'static>, &'static [u8]>;

impl Index {
    fn read<T>(
        &self,
        inspect: impl FnOnce(&redb::ReadTransaction, &Meta, &Docs) -> Result<T>,
    ) -> Result<Option<T>> {
        if !self.path.try_exists()? {
            return Ok(None);
        }
        let database = crate::read_database(&self.path)?;
        let transaction = database.begin_read()?;
        let metadata = match transaction.open_table(META) {
            Ok(table) => table,
            // A first write may have been cancelled before commit.
            Err(redb::TableError::TableDoesNotExist(_)) => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let docs = transaction.open_table(DOCS)?;
        let meta = Meta::load(&self.owner, &metadata, &docs)?;
        inspect(&transaction, &meta, &docs).map(Some)
    }

    pub fn get(&self, collection: &str, source: &str, id: &str) -> Result<Option<Document>> {
        self.check(collection, Some(source))?;
        require_key(id, MAX_ID)?;
        self.read(|_, _, docs| load(docs, (collection, source, id)))
            .map(Option::flatten)
    }

    /// Each query reads a coherent snapshot and supplies a matcher using the
    /// same text normalization as the rest of the application. Cursors only
    /// locate a key. They are never evidence of access to a namespace.
    pub fn query(
        &self,
        collection: &str,
        query: &Query,
        mut matches: impl FnMut(&str) -> bool,
        guard: impl Fn() -> bool,
    ) -> Result<Page> {
        self.check(collection, query.source.as_deref())?;
        if let Some(tag) = &query.tag {
            require_label(tag, MAX_TAG)?;
        }
        if let Some(cursor) = &query.cursor {
            require_label(cursor, MAX_CURSOR)?;
        }
        ensure!(
            (1..=MAX_PAGE).contains(&query.limit)
                && query.text.len() <= MAX_QUERY
                && !query.text.chars().any(char::is_control),
            "Invalid index query"
        );
        ensure!(guard(), "Index operation cancelled");
        let stale = |revision| Page {
            revision,
            stale: true,
            ..Default::default()
        };
        let result = self.read(|txn, meta, docs| {
            let revision = meta.revision;
            let scope = scope(collection, query.sort);
            let cursor = if let Some(value) = &query.cursor {
                let Ok((source, id, check)) =
                    serde_json::from_str::<(String, String, [u8; 32])>(value)
                else {
                    return Ok(stale(revision));
                };
                if check != meta.binding(collection, query, &source, &id)?
                    || require_key(&source, MAX_SOURCE).is_err()
                    || require_key(&id, MAX_ID).is_err()
                {
                    return Ok(stale(revision));
                }
                let Some(row) = load(docs, (collection, &source, &id))? else {
                    return Ok(stale(revision));
                };
                Some(Hit::from_row(&source, row))
            } else {
                None
            };
            let after = cursor.as_ref().map(|h| h.key(&scope, query.sort));
            let mut items = Vec::with_capacity(query.limit + 1);
            let mut scratch = String::new();
            let mut select = |row: &Document| {
                if let Some(tag) = &query.tag
                    && !row.tags.contains(tag)
                {
                    return false;
                }
                if query.text.trim().is_empty() {
                    return true;
                }
                scratch.clear();
                scratch.push_str(&row.title);
                scratch.push(' ');
                scratch.push_str(&row.text);
                for tag in &row.tags {
                    scratch.push(' ');
                    scratch.push_str(tag);
                }
                matches(&scratch)
            };
            let mut scanned = 0;
            let mut checkpoint = || -> Result<()> {
                scanned += 1;
                ensure!(
                    scanned % MAX_BATCH != 0 || guard(),
                    "Index operation cancelled"
                );
                Ok(())
            };
            let mut healthy = false;
            if meta.version == VERSION
                && let Ok(order) = txn.open_table(ORDER)
                && order.len()? == meta.records * 2
            {
                healthy = true;
                ordered::visit(&order, &scope, after, |key, _| {
                    checkpoint()?;
                    let (_, _, _, id, source) = key;
                    if query.source.as_deref().is_some_and(|s| source != s) {
                        return Ok(true);
                    }
                    let Some(row) = load(docs, (collection, source, id))? else {
                        healthy = false;
                        return Ok(false);
                    };
                    if row.key(&scope, query.sort, source) != key {
                        healthy = false;
                        return Ok(false);
                    }
                    if select(&row) {
                        items.push(Hit::from_row(source, row));
                    }
                    Ok(items.len() <= query.limit)
                })?;
            }
            if !healthy {
                // Even a private session can read a library with a missing
                // projection without repairing it. Retain one page plus a
                // lookahead. The next authorized edit restores the index.
                items.clear();
                for entry in docs.range((collection, "", "")..)? {
                    checkpoint()?;
                    let (key, bytes) = entry?;
                    let (c, source, id) = key.value();
                    if c != collection {
                        break;
                    }
                    if query.source.as_deref().is_some_and(|s| source != s) {
                        continue;
                    }
                    let row = Document::decode(id, bytes.value())?;
                    let key = row.key(&scope, query.sort, source);
                    if after.is_some_and(|k| key <= k) || !select(&row) {
                        continue;
                    }
                    let at = items.partition_point(|h| h.key(&scope, query.sort) < key);
                    if at <= query.limit {
                        items.insert(at, Hit::from_row(source, row));
                        items.truncate(query.limit + 1);
                    }
                }
            }
            let cursor = if items.len() > query.limit {
                items.truncate(query.limit);
                let last = &items[query.limit - 1];
                Some(serde_json::to_string(&(
                    &last.source,
                    &last.id,
                    meta.binding(collection, query, &last.source, &last.id)?,
                ))?)
            } else {
                None
            };
            Ok(Page {
                revision,
                items,
                cursor,
                stale: false,
            })
        })?;
        ensure!(guard(), "Index operation cancelled");
        Ok(result.unwrap_or_else(|| {
            if query.cursor.is_some() {
                stale(0)
            } else {
                Page::default()
            }
        }))
    }
}

fn load(docs: &Docs, key: Id<'_>) -> Result<Option<Document>> {
    docs.get(key)?
        .map(|v| Document::decode(key.2, v.value()))
        .transpose()
}

impl Hit {
    fn from_row(source: &str, row: Document) -> Self {
        Self {
            source: source.to_owned(),
            id: row.id,
            title: row.title,
            order: row.order,
        }
    }

    fn key<'a>(&'a self, scope: &'a str, sort: Sort) -> Key<'a> {
        sort.key(scope, self.order, &self.title, &self.id, &self.source)
    }
}

impl Meta {
    fn binding(&self, collection: &str, q: &Query, source: &str, id: &str) -> Result<[u8; 32]> {
        let canonical = serde_json::to_vec(&(
            self.version,
            &self.owner,
            self.revision,
            collection,
            &q.source,
            &q.text,
            &q.tag,
            q.sort == Sort::Title,
            q.limit,
            source,
            id,
        ))?;
        Ok(Sha256::digest(canonical).into())
    }
}
