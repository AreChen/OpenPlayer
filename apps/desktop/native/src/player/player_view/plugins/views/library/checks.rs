use super::{store::*, *};
use std::time::Instant;

mod projection;
mod scaling;

fn context<'a>(store: &'a Store, job: &'a Work) -> engine::Request<'a> {
    engine::Request {
        scan: Scan {
            store,
            cancelled: &job.cancelled,
            progress: &job.progress,
            history: &[],
        },
        private: false,
        lang: "zh-CN",
        picked: None,
        secret: None,
        roots: None,
        network: false,
    }
}

#[test]
fn incremental_scan_preserves_manual_fields_and_keeps_offline_records() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::get(&dir.path().join("plugins"), "test.library");
    let media = dir.path().join("video");
    fs::create_dir_all(media.join("Course"))?;
    let file = media.join("Course").join("Moon S01E02.mkv");
    fs::write(&file, [])?;
    let job = Work::default();
    let ctx = context(&store, &job);
    let source = scan::local_source(&media, "Local", "series", true)?;
    ctx.scan.local(source.clone())?;
    let id = store.read()?.newest.id_at(0).to_owned();
    store.update(&id, |r| {
        r.manual_title = Some("Edited".into());
        r.favorite = true;
        r.manual_series = true;
        r.meta.season = Some(9);
        Ok(())
    })?;
    fs::write(&file, [1, 2])?;
    ctx.scan.local(source.clone())?;
    assert_eq!(store.read()?.entry(&id)?.meta.season, Some(9));
    let first = store.read()?.entry(&id)?.clone();
    ctx.scan.local(source.clone())?;
    assert!(&first == store.read()?.entry(&id)?);
    assert_eq!(first.title(), "Edited");
    assert!(first.favorite);
    fs::remove_file(&file)?;
    ctx.scan.local(source.clone())?;
    assert!(store.read()?.entry(&id)?.missing);
    fs::write(&file, [1])?;
    job.cancelled.store(true, Ordering::Release);
    assert!(ctx.scan.local(source.clone()).is_err());
    assert!(store.read()?.entry(&id)?.missing);
    job.cancelled.store(false, Ordering::Release);
    ctx.scan.local(source)?;
    assert!(!store.read()?.entry(&id)?.missing);
    Ok(())
}

#[test]
fn ten_thousand_entries_are_isolated_paged_and_persisted() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("plugins");
    let store = Store::get(&root, "test.catalog");
    let start = Instant::now();
    store.change(|_, patch| {
        for account in ["one", "two"] {
            let id = key('s', &[account]);
            patch.config.sources.insert(
                id.clone(),
                Source {
                    id: id.clone(),
                    label: account.into(),
                    protocol: "local".into(),
                    ..Default::default()
                },
            );
            for n in 0..5000 {
                let name = format!("Video {n:04}");
                let mut record = Record {
                    id: key('m', &[&id, &name]),
                    locator: name.clone(),
                    name,
                    source: id.clone(),
                    ..Default::default()
                };
                record.meta.tmdb_id = Some(123);
                record.meta.collection = "Same collection".into();
                record.favorite = account == "one";
                patch.put(record);
            }
        }
        Ok(())
    })?;
    eprintln!("10k insert {:?}", start.elapsed());
    let q = CatalogQuery {
        section: Section::Browse,
        limit: 36,
        offset: 9972,
        ..Default::default()
    };
    let window = store.read()?.page(&q, "en-US")?;
    assert_eq!(window.total, 10000);
    assert_eq!(window.items.len(), 28);
    assert!(serde_json::to_vec(&window)?.len() < 65536);
    let groups = store.read()?.page(
        &CatalogQuery {
            section: Section::Collections,
            ..Default::default()
        },
        "zh-CN",
    )?;
    assert_eq!(groups.total, 2);
    let clock = Instant::now();
    let found = store.read()?.page(
        &CatalogQuery {
            text: "Video 4852".into(),
            offset: 0,
            ..q.clone()
        },
        "zh-CN",
    )?;
    assert_eq!(found.items.len(), 2);
    assert_ne!(found.items[0].favorite, found.items[1].favorite);
    assert_ne!(found.items[0].id, found.items[1].id);
    eprintln!("10k search {:?}", clock.elapsed());
    let home = store.read()?.page(&CatalogQuery::default(), "zh-CN")?;
    assert!(serde_json::to_vec(&home)?.len() < 65536);
    drop(store);
    let clock = Instant::now();
    let store = Store::get(&root, "test.catalog");
    assert_eq!(store.read()?.page(&q, "zh-CN")?.total, 10000);
    eprintln!("10k reopen and query {:?}", clock.elapsed());
    drop(store);
    purge(&root, "test.catalog")?;
    assert!(Store::get(&root, "test.catalog").read()?.records.is_empty());
    Ok(())
}

#[test]
fn browse_reuses_positions_but_never_stale_display_or_edited_results() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::get(&dir.path().join("plugins"), "test.pages");
    let source = key('s', &["local"]);
    let episode = key('m', &[&source, "episode"]);
    store.change(|_, patch| {
        patch.config.sources.insert(
            source.clone(),
            Source {
                id: source.clone(),
                protocol: "local".into(),
                ..Default::default()
            },
        );
        for (n, name) in ["episode", "movie"].into_iter().enumerate() {
            let mut record = Record {
                id: key('m', &[&source, name]),
                locator: name.into(),
                name: name.into(),
                source: source.clone(),
                ..Default::default()
            };
            record.meta.year = Some(2020 - n as u32);
            if n == 0 {
                record.meta.series = "Series".into();
                record.meta.episode = Some(1);
            }
            patch.put(record);
        }
        Ok(())
    })?;
    let mut q = CatalogQuery {
        section: Section::Browse,
        order: "flat".into(),
        limit: 1,
        ..Default::default()
    };
    let first = store.read()?.page(&q, "en-US")?;
    assert_eq!(first.total, 2);
    assert!(first.items[0].hidden);
    q.reveal = true;
    let revealed = store.read()?.page(&q, "zh-CN")?;
    assert_eq!(revealed.items[0].title, "episode");
    assert!(!revealed.items[0].hidden);
    q.order = "year".into();
    assert_eq!(store.read()?.page(&q, "en-US")?.items[0].title, "movie");
    q.offset = 1;
    assert!(store.read()?.page(&q, "en-US")?.items[0].folder);
    q.offset = 0;
    q.text = "corrected".into();
    assert_eq!(store.read()?.page(&q, "en-US")?.total, 0);
    store.update(&episode, |row| {
        row.manual_title = Some("Corrected".into());
        Ok(())
    })?;
    let corrected = store.read()?.page(&q, "en-US")?;
    assert_eq!(corrected.total, 1);
    assert_eq!(corrected.items[0].title, "Corrected");
    store.change(|_, patch| {
        patch.remove(&episode);
        Ok(())
    })?;
    let removed = store.read()?.page(&q, "en-US")?;
    assert_eq!(removed.total, 0);
    assert!(removed.sources[0].subtitle.contains("Indexed 1"));
    Ok(())
}

#[test]
fn task_registration_cancels_and_releases_the_slot() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("plugins");
    let store = Store::get(&root, "test.jobs");
    let job = Arc::new(Work::default());
    let guard = tasks::register(&store, &CatalogAction::PickFolder, &job)?;
    tasks::control(&store, "scan", "pause")?;
    assert!(tasks::list(&store)[0].watched);
    cancel_jobs(&root, "test.jobs");
    assert!(context(&store, &job).scan.checkpoint(1).is_err());
    drop(guard);
    assert!(tasks::list(&store).is_empty());
    Ok(())
}

#[test]
#[ignore = "seed a new isolated development profile for local testing"]
fn seed_independent_catalog_preview() -> Result<()> {
    use crate::plugins::PluginRegistry;
    use openplayer_plugin_runtime::catalog::LocalPackage;
    let app = PathBuf::from(
        std::env::var_os("OPENPLAYER_PREVIEW_DIRECTORY").context("Missing preview directory")?,
    )
    .canonicalize()?;
    ensure!(app.starts_with(std::env::current_dir()?.join("target").canonicalize()?));
    let root = app.join("profile/dev.openplayer.gpui-smoke-library310/storage");
    ensure!(!root.exists(), "Refusing to change an existing profile");
    let plugins = root.join("plugins");
    let package = LocalPackage::read(&app.join("media-library.opplugin"))?;
    let id = package.manifest().id.clone();
    ensure!(id == "dev.openplayer.media.library");
    PluginRegistry::default().install_local(&plugins, package)?;
    let registry = PluginRegistry::load(&plugins);
    let approval = registry.approval_key(&id).context("Missing approval")?;
    let mut settings = BTreeMap::from([
        (
            "nativePluginEnablement",
            Some(json!({(approval):true}).to_string()),
        ),
        (
            "nativePluginPreferences",
            Some(json!({"workspace.start":format!("{id}:library")}).to_string()),
        ),
        ("languageMode", Some("zh-CN".into())),
    ]);
    Store::get(&plugins, &id).change(|_, patch| {
        patch
            .config
            .options
            .insert("start".into(), "library".into());
        Ok(())
    })?;
    openplayer_storage::write_settings(&root.join("openplayer-settings.redb"), &mut settings)
}

#[test]
fn all_sources_use_a_matched_cover_even_if_first_episode_is_hidden() -> Result<()> {
    let mut index = Index::default();
    for protocol in ["local", "openlist", "openlist-media", "webdav", "jellyfin"] {
        let source = key('s', &[protocol]);
        index.config.sources.insert(
            source.clone(),
            Source {
                id: source.clone(),
                protocol: protocol.into(),
                ..Default::default()
            },
        );
        for n in 1..=2 {
            let id = key('m', &[&source, &n.to_string()]);
            let mut row = Record {
                id: id.clone(),
                source: source.clone(),
                ..Default::default()
            };
            row.meta.series = "Show".into();
            row.meta.episode = Some(n);
            if n == 2 {
                row.meta.series_poster = "poster.jpg".into();
            }
            index.records.insert(id, row);
        }
        index.newest = openplayer_catalog::Newest::build(&index.records);
        let query = CatalogQuery {
            section: Section::Browse,
            source: source.clone(),
            ..Default::default()
        };
        let page = index.page(&query, "en-US")?;
        assert_eq!(page.total, 1);
        let item = &page.items[0];
        assert!(!item.hidden && item.folder);
        assert_eq!(item.image, format!("s{}", key('m', &[&source, "2"])));
        assert_eq!(item.backdrop, format!("b{}", item.image));
    }
    Ok(())
}

fn populated_catalog() -> Index {
    let mut index = Index::default();
    for (id, account) in [("server", ""), ("library", "server")] {
        index.config.sources.insert(
            id.into(),
            Source {
                id: id.into(),
                account: account.into(),
                protocol: "jellyfin".into(),
                label: "AA".into(),
                ..Default::default()
            },
        );
    }
    for (n, series) in ["蜡笔小新", "蜡笔小新", "哆啦A梦"].into_iter().enumerate() {
        let id = format!("m{n}");
        let mut row = Record {
            id: id.clone(),
            source: "library".into(),
            name: format!("episode{n}"),
            ..Default::default()
        };
        row.meta.series = series.into();
        row.meta.episode = Some(n as _);
        row.meta.genres.push("动画".into());
        row.position = 500;
        row.rebuild();
        index.records.insert(id, row);
    }
    index.newest = openplayer_catalog::Newest::build(&index.records);
    index
}

#[test]
fn catalog_search_and_home_keep_series_distinct_and_episode_art_safe() -> Result<()> {
    let index = populated_catalog();
    let mut query = CatalogQuery {
        section: Section::Browse,
        ..Default::default()
    };
    for (text, title) in [
        ("lbxx", "蜡笔小新"),
        ("LABIXIAOXIN", "蜡笔小新"),
        ("dLAm", "哆啦A梦"),
        ("lbxx 动画", "蜡笔小新"),
    ] {
        query.text = text.into();
        let page = index.page(&query, "zh-CN")?;
        assert_eq!(page.total, 1, "{text}");
        assert_eq!(page.items[0].title, title);
    }
    query.text = "lbxx episode1".into();
    let episode = &index.page(&query, "zh-CN")?.items[0];
    assert!(episode.hidden && !episode.folder);
    assert_eq!((&*episode.image, &*episode.backdrop), ("sm1", "bsm1"));
    let home = index.page(
        &CatalogQuery {
            section: Section::Home,
            ..Default::default()
        },
        "zh-CN",
    )?;
    assert!(home.sources.iter().all(|s| s.subtitle.contains("已索引 3")));
    assert_eq!(
        home.shelves
            .iter()
            .find(|(t, _)| t == openplayer_plugin_sdk::catalog_shelf::RECENT)
            .unwrap()
            .1
            .len(),
        2
    );
    let detail = index.page(
        &CatalogQuery {
            section: Section::Detail,
            item: "m1".into(),
            ..Default::default()
        },
        "zh-CN",
    )?;
    assert_eq!(detail.feature.unwrap().backdrop, "bsm1");
    assert_eq!(detail.shelves[0].1.len(), 1);
    assert_eq!(detail.shelves[0].1[0].title, "哆啦A梦");

    Ok(())
}

#[test]
fn populated_catalog_uses_stable_shelf_ids_in_every_locale() -> Result<()> {
    use openplayer_plugin_sdk::catalog_shelf;

    // A single shelf never exposes collisions between localized headings.
    let mut index = populated_catalog();
    let episode = index.records.get_mut("m1").unwrap();
    episode.favorite = true;
    episode.meta.collection = "动画".into();
    let detail = CatalogQuery {
        section: Section::Detail,
        item: "m1".into(),
        ..Default::default()
    };
    for lang in crate::player::locale::LANGUAGES {
        let home = index.page(&CatalogQuery::default(), lang)?;
        let ids: Vec<_> = home.shelves.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(
            ids,
            [
                catalog_shelf::COLLECTIONS,
                catalog_shelf::CONTINUE,
                catalog_shelf::RECENT,
                catalog_shelf::NEW_EPISODES,
                catalog_shelf::FAVORITES,
            ],
            "{lang}"
        );
        let page = index.page(&detail, lang)?;
        assert_eq!(page.shelves[0].0, catalog_shelf::RELATED, "{lang}");
    }
    index.records.get_mut("m2").unwrap().meta.genres.clear();
    for lang in crate::player::locale::LANGUAGES {
        let page = index.page(&detail, lang)?;
        assert_eq!(page.shelves[0].0, catalog_shelf::SAME_LIBRARY, "{lang}");
    }
    Ok(())
}
