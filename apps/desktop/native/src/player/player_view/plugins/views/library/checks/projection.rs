use super::*;

const PLUGIN: &str = "test.indexed-library";

fn seed(root: &Path) -> Result<()> {
    let store = Store::get(root, PLUGIN);
    store.change(|_, patch| {
        patch.config = populated_catalog().config;
        patch.config.sources.insert(
            "local".into(),
            Source {
                id: "local".into(),
                protocol: "local".into(),
                root: "denied".into(),
                label: "Other".into(),
                category: "Collection".into(),
                ..Default::default()
            },
        );
        let mut shows = Shows::default();
        let mut manual = Vec::new();
        for n in 0..560u32 {
            let source = if n % 2 == 0 { "local" } else { "library" };
            let name = format!("Episode {:03}", n / 2);
            let id = key('m', &[source, &name]);
            let mut row = Record {
                id: id.clone(),
                source: source.into(),
                name: name.clone(),
                locator: name,
                played: u64::from(n % 7),
                added: u64::from(n / 10),
                favorite: n % 5 == 0,
                watched: n % 11 == 0,
                position: n as u64,
                missing: n % 13 == 0,
                ..Default::default()
            };
            row.meta.title = format!("影片 {n:04}");
            row.meta.year = Some(2010 + n % 10);
            if n % 3 == 0 {
                row.meta.collection = "Collection".into();
                manual.push(id);
            }
            if n % 8 < 4 {
                row.meta.series = format!("动画 {}", n / 8);
                row.meta.episode = Some(n % 8);
                if n % 8 > 1 {
                    row.has_poster = true;
                }
                if source == "library" {
                    row.series_id = format!("s{}", n / 8);
                    let mut show = Show {
                        meta: Default::default(),
                        tag: n.to_string(),
                    };
                    show.meta.original_title = format!("Series {}", n / 8);
                    show.meta.overview = "Series summary only.".into();
                    shows.insert(row.series_id.clone(), show);
                }
            }
            patch.put(row);
        }
        manual.reverse();
        patch.config.collections.insert("Manual".into(), manual);
        patch.shows = Some(("library".into(), shows));
        Ok(())
    })
}

fn compare(root: &Path) -> Result<()> {
    let store = Store::get(root, PLUGIN);
    let work = Work::default();
    let request = context(&store, &work);
    let mut queries = vec![CatalogQuery::default()];
    for section in [Section::Sources, Section::Tasks, Section::Settings] {
        queries.push(CatalogQuery {
            section,
            ..Default::default()
        });
    }
    for (offset, text) in [
        (0, ""),
        (127, ""),
        (256, ""),
        (405, ""),
        (u32::MAX, ""),
        (0, "yp 0012"),
        (0, "donghua 1"),
        (0, "dh"),
        (0, "No result"),
    ] {
        queries.push(CatalogQuery {
            section: Section::Browse,
            limit: 128,
            offset,
            text: text.into(),
            ..Default::default()
        });
    }
    let mut snapshots = Vec::new();
    for lang in ["zh-CN", "en-US"] {
        for query in &queries {
            let mut q = query.clone();
            q.reveal = lang == "en-US";
            let page = store.page(&q, lang, &request.scan, false)?;
            if q.section == Section::Home {
                assert!(
                    store.decoded() <= 53,
                    "home {lang} decoded {} of {}",
                    store.decoded(),
                    page.total
                );
                let feature = &page.feature.as_ref().unwrap().id;
                assert_eq!(store.visible(Some(feature))?.entry(feature)?.id, *feature);
            } else if q.text.is_empty() {
                assert_eq!(store.decoded(), page.items.len());
                let id = key('m', &["local", "Episode 000"]);
                let lookup = store.visible(Some(&id))?;
                assert_eq!(lookup.entry(&id)?.locator, "Episode 000");
                assert!(lookup.records.len() <= 128);
            }
            snapshots.push((q, lang, page));
        }
    }
    let full = store.read()?;
    for (q, lang, page) in snapshots {
        assert_eq!(page, full.page(&q, lang)?, "{q:?}");
    }
    Ok(())
}

#[test]
fn reopened_home_browse_and_phonetics_match_after_edits_and_removal() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let plugins = dir.path().join("plugins");
    let root = plugins.as_path();
    seed(root)?;
    compare(root)?;
    {
        let store = Store::get(root, PLUGIN);
        let work = Work::default();
        let request = context(&store, &work);
        let mut q = CatalogRequest::default();
        let first = request.run(&q)?.feature.unwrap();
        q.action = CatalogAction::Favorite {
            id: first.id.clone(),
            value: !first.favorite,
        };
        let page = request.run(&q)?;
        assert!(store.decoded() <= 53);
        assert_ne!(page.feature.unwrap().favorite, first.favorite);
        store.update(&first.id, |row| {
            row.manual_title = Some("Éclair".into());
            row.position = 0;
            Ok(())
        })?;
        let query = CatalogQuery {
            section: Section::Browse,
            text: "eclair".into(),
            ..Default::default()
        };
        assert_eq!(store.page(&query, "zh-CN", &request.scan, false)?.total, 1);
        assert_eq!(store.decoded(), 1);
        store.update(&first.id, |row| {
            row.meta.series = "Another".into();
            row.manual_series = true;
            row.added = u64::MAX;
            Ok(())
        })?;
    }
    compare(root)?;
    {
        let store = Store::get(root, PLUGIN);
        store.change(|old, patch| {
            for row in old.records.values().filter(|r| r.source == "library") {
                patch.remove(&row.id);
            }
            patch.config.sources.remove("library");
            Ok(())
        })?;
    }
    compare(root)?;
    Ok(())
}

#[test]
fn legacy_and_interrupted_projection_repair_obeys_privacy_and_scope() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let plugins = dir.path().join("plugins");
    let root = plugins.as_path();
    seed(root)?;
    Store::get(root, PLUGIN).remove_projection(true)?;
    compare(root)?;
    let store = Store::get(root, PLUGIN);
    store.remove_projection(false)?;
    let before = fs::read(&store.path)?;
    let work = Work::default();
    let mut request = context(&store, &work);
    request.private = true;
    let saved = request.run(&CatalogRequest::default())?;
    assert_eq!(saved.total, 560);
    assert_eq!(fs::read(&store.path)?, before);
    request.roots = Some(&[]);
    assert!(request.run(&CatalogRequest::default()).is_err());
    drop(store);

    let store = Store::get(root, PLUGIN);
    let work = Work::default();
    let request = context(&store, &work);
    work.cancelled.store(true, Ordering::Release);
    assert!(request.run(&CatalogRequest::default()).is_err());
    assert_eq!(fs::read(&store.path)?, before);
    work.cancelled.store(false, Ordering::Release);
    assert_eq!(request.run(&CatalogRequest::default())?, saved);
    assert!(store.index_bytes()? > 0);
    drop(store);
    compare(root)
}

#[test]
fn cancellation_after_index_changes_rolls_back_the_record_and_shelves() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("plugins");
    seed(&root)?;
    let store = Store::get(&root, PLUGIN);
    let work = Work::default();
    let request = context(&store, &work);
    let expected = request.run(&CatalogRequest::default())?;
    let before = expected.feature.as_ref().unwrap();
    let checkpoints = std::cell::Cell::new(0);
    let result = store.change_checked(
        || {
            checkpoints.set(checkpoints.get() + 1);
            ensure!(checkpoints.get() < 2, "Cancelled");
            Ok(())
        },
        |old, patch| {
            patch.remove(&old.entry(&before.id)?.id);
            Ok(())
        },
    );
    assert!(result.is_err());
    assert_eq!(checkpoints.get(), 2);
    assert_eq!(request.run(&CatalogRequest::default())?, expected);
    drop(store);
    let store = Store::get(&root, PLUGIN);
    assert_eq!(
        context(&store, &work).run(&CatalogRequest::default())?,
        expected
    );
    assert!(store.decoded() <= 53);
    Ok(())
}
