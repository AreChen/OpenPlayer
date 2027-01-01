use super::*;
use std::{
    cell::Cell,
    fs,
    sync::atomic::{AtomicUsize, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "openplayer-index-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    fn index(&self) -> Index {
        Index::new(self.0.join("test.redb"), "example.glossary")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.0.join("test.redb"));
        let _ = fs::remove_dir(&self.0);
    }
}

fn term(id: &str, title: &str, order: u64) -> Document {
    Document {
        id: id.into(),
        title: title.into(),
        text: "海".into(),
        tags: vec!["词".into()],
        order,
    }
}

fn first() -> Query {
    Query {
        limit: 2,
        ..Default::default()
    }
}

fn query(index: &Index, q: &Query) -> Result<Page> {
    index.query("words", q, |s| s.contains(&q.text), || true)
}

#[test]
fn sparse_media_blocks_have_stable_boundaries_and_shrink_without_orphans() -> Result<()> {
    use crate::blocks;
    const PAGES: TableDefinition<u32, &[u8]> = TableDefinition::new("pages");
    let f = Fixture::new();
    let db = Database::create(f.index().path)?;
    let txn = db.begin_write()?;
    let mut pages = txn.open_table(PAGES)?;
    let rows = (0..300u32).collect::<Vec<_>>();
    blocks::replace(&mut pages, &rows)?;
    assert_eq!(pages.len()?, 3);
    assert_eq!(
        blocks::window::<u32>(&pages, 300, 127, 128)?,
        rows[127..255]
    );
    assert!(blocks::window::<u32>(&pages, 300, usize::MAX, 8)?.is_empty());
    assert!(blocks::window::<u32>(&pages, 300, 0, 129).is_err());
    blocks::replace(&mut pages, &rows[..135])?;
    assert_eq!(pages.len()?, 2);
    assert_eq!(blocks::window::<u32>(&pages, 135, 126, 30)?, rows[126..135]);
    pages.remove(1)?;
    assert!(blocks::window::<u32>(&pages, 135, 126, 30).is_err());
    blocks::replace(&mut pages, &rows[..0])?;
    assert!(pages.is_empty()?);
    Ok(())
}

#[test]
fn invalid_keys_and_controls_never_create_files() {
    let f = Fixture::new();
    let db = f.index();
    for id in ["../x", "a:b", " a", "..", "a\\b", "a\u{0}b"] {
        assert!(
            db.update("terms", "x", &[term(id, "a", 1)], &[], || true)
                .is_err()
        );
        assert!(db.clear_source("terms", id, || true).is_err());
        assert!(db.get(id, "a", "x").is_err());
    }
    let mut invalid = term("x", "a\nb", 1);
    assert!(
        db.update("words", "x", &[invalid.clone()], &[], || true)
            .is_err()
    );
    invalid.title = "valid".into();
    invalid.text = "a\0b".into();
    assert!(db.update("words", "x", &[invalid], &[], || true).is_err());
    assert!(!db.path.exists());
}

#[test]
fn exact_pages_keep_duplicate_titles_and_source_local_ids() -> Result<()> {
    let f = Fixture::new();
    let db = f.index();
    let terms = [
        term("b", "星", u64::MAX),
        term("a", "星", u64::MAX),
        term("c", "a", 0),
    ];
    for s in ["source-2", "source-1"] {
        db.update("words", s, &terms, &[], || true)?;
    }
    let mut q = first();
    let mut keys = Vec::new();
    loop {
        let page = query(&f.index(), &q)?;
        assert!(!page.stale);
        assert_eq!(page.items.len(), 2);
        for hit in page.items {
            keys.push(format!("{}:{}", hit.id, hit.source));
        }
        q.cursor = page.cursor;
        if q.cursor.is_none() {
            break;
        }
    }
    assert_eq!(
        keys,
        [
            "a:source-1",
            "a:source-2",
            "b:source-1",
            "b:source-2",
            "c:source-1",
            "c:source-2"
        ]
    );
    q.source = Some("source-2".into());
    q.sort = Sort::Title;
    q.text = "海".into();
    q.tag = Some("词".into());
    let title_order = query(&db, &q)?;
    assert_eq!(title_order.items[0].id, "c");
    q.tag = Some("other".into());
    assert!(query(&db, &q)?.items.is_empty());
    assert_eq!(db.get("words", "source-2", "b")?, Some(terms[0].clone()));
    assert_eq!(db.get("other", "source-2", "b")?, None);
    Ok(())
}

#[test]
fn expired_cursors_or_other_owners_do_not_share_results() -> Result<()> {
    let f = Fixture::new();
    let db = f.index();
    let rows = [
        term("c", "title", 1),
        term("a", "title", 2),
        term("b", "title", 2),
    ];
    let revision = db.update("words", "source", &rows, &[], || true)?;
    let page = query(&db, &first())?;
    let q = Query {
        cursor: page.cursor,
        ..first()
    };
    for changed in [
        Query {
            limit: 1,
            ..q.clone()
        },
        Query {
            sort: Sort::Title,
            ..q.clone()
        },
        Query {
            text: "x".into(),
            ..q.clone()
        },
        Query {
            source: Some("x".into()),
            ..q.clone()
        },
        Query {
            tag: Some("x".into()),
            ..q.clone()
        },
        Query {
            cursor: Some("bad".into()),
            ..q.clone()
        },
    ] {
        assert!(query(&db, &changed)?.stale);
    }
    assert!(db.query("other", &q, |_| true, || true)?.stale);
    let other = Index::new(db.path.clone(), "other.plugin");
    assert!(other.get("words", "source", "a").is_err());
    assert!(other.clear_source("words", "source", || true).is_err());
    assert!(query(&other, &q).is_err());
    assert_eq!(db.update("words", "source", &rows, &[], || true)?, revision);
    assert_eq!(query(&db, &q)?.items[0].id, "c");
    assert_eq!(
        db.update(
            "words",
            "source",
            &[term("c", "A", 9)],
            &["a".into()],
            || true
        )?,
        revision + 1
    );
    assert!(query(&db, &q)?.stale);
    let changed = query(&db, &first())?;
    assert_eq!(changed.items[0].id, "c");
    assert!(changed.cursor.is_none());
    Ok(())
}

#[test]
fn cancelled_or_invalid_batches_preserve_all_rows_and_revision() -> Result<()> {
    let f = Fixture::new();
    let db = f.index();
    let row = term("x", "title", 1);
    let rows = std::slice::from_ref(&row);
    assert!(db.update("words", "s", rows, &[], || false).is_err());
    assert!(!db.path.exists());
    let before = db.update("words", "s", rows, &[], || true)?;
    let deny = Cell::new(false);
    assert!(
        db.update("words", "s", &[term("y", "new", 2)], &["x".into()], || {
            !deny.replace(true)
        })
        .is_err()
    );
    assert!(
        db.update("words", "s", rows, &["x".into()], || true)
            .is_err()
    );
    assert!(
        db.update("words", "s", &vec![row.clone(); MAX_BATCH + 1], &[], || {
            true
        })
        .is_err()
    );
    assert!(
        db.update(
            "words",
            "s",
            &[term("x", &"a".repeat(MAX_TITLE + 1), 0)],
            &[],
            || true
        )
        .is_err()
    );
    let page = query(&f.index(), &first())?;
    assert_eq!(page.revision, before);
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].id, "x");
    assert!(db.query("words", &first(), |_| true, || false).is_err());
    Ok(())
}

#[test]
fn read_only_fallback_then_rollback_and_rebuild() -> Result<()> {
    let f = Fixture::new();
    let db = f.index();
    let rows = (0..MAX_BATCH)
        .map(|i| term(&i.to_string(), "均", i as u64))
        .collect::<Vec<_>>();
    db.update("words", "s", &rows, &[], || true)?;
    db.update("words", "s", &[term("last", "z", 0)], &[], || true)?;
    db.update("words", "other", &[term("last", "z", 0)], &[], || true)?;
    let expected = query(&db, &first())?;
    let q = Query {
        cursor: expected.cursor.clone(),
        ..first()
    };
    let expected_second = query(&db, &q)?;
    {
        let database = Database::open(&db.path)?;
        let tx = database.begin_write()?;
        tx.delete_table(ORDER)?;
        tx.commit()?;
    }
    let backup = fs::read(&db.path)?;
    assert_eq!(query(&f.index(), &first())?, expected);
    assert_eq!(query(&f.index(), &q)?, expected_second);
    assert_eq!(fs::read(&db.path)?, backup);
    let n = Cell::new(0);
    assert!(
        db.clear_source("words", "s", || {
            n.set(n.get() + 1);
            n.get() < 3
        })
        .is_err()
    );
    assert_eq!(query(&db, &first())?, expected);
    db.clear_source("words", "s", || true)?;
    let only = query(&db, &first())?;
    assert_eq!(only.items.len(), 1);
    assert_eq!(only.items[0].source, "other");
    let database = crate::read_database(&db.path)?;
    assert_eq!(database.begin_read()?.open_table(ORDER)?.len()?, 2);
    Ok(())
}
