use super::*;
use openplayer_sources::{Item, Page, Stream};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

pub(super) struct Fixture {
    disconnected: AtomicBool,
    empty: AtomicBool,
}

impl Provider for Fixture {
    fn list(&self, parent: &str, offset: usize, _limit: usize) -> openplayer_sources::Result<Page> {
        if self.disconnected.load(Ordering::Relaxed) {
            return Err(Error::Offline);
        }
        if self.empty.load(Ordering::Relaxed) {
            return Ok(Page::default());
        }
        let (item, total) = match (parent, offset) {
            ("", 0) => (
                Item {
                    id: "library-internal".into(),
                    name: "Library".into(),
                    is_folder: true,
                    ..Default::default()
                },
                1,
            ),
            ("library-internal", 0) => (
                Item {
                    id: "nested".into(),
                    name: "Show".into(),
                    kind: "Series".into(),
                    overview: "Series summary".into(),
                    rating: Some(8.6),
                    year: Some(2011),
                    primary_tag: "cover-v1".into(),
                    is_folder: true,
                    ..Default::default()
                },
                2,
            ),
            ("library-internal", 1) => (
                Item {
                    id: "movie".into(),
                    name: "Movie".into(),
                    kind: "Movie".into(),
                    favorite: true,
                    position_ms: 1234,
                    ..Default::default()
                },
                2,
            ),
            ("nested", 0) => (
                Item {
                    id: "episode".into(),
                    name: "Episode".into(),
                    kind: "Episode".into(),
                    series: "Show".into(),
                    series_id: "nested".into(),
                    overview: "Spoiler".into(),
                    season: Some(0),
                    episode: Some(1),
                    ..Default::default()
                },
                1,
            ),
            _ => return Err(Error::Missing),
        };
        Ok(Page {
            items: vec![item],
            total,
        })
    }

    fn metadata(&self, id: &str) -> openplayer_sources::Result<Item> {
        if id == "movie" {
            return self
                .list("library-internal", 1, 1)?
                .items
                .pop()
                .ok_or(Error::Missing);
        }
        Err(Error::Missing)
    }
    fn resolve(&self, _: &str, _: bool) -> openplayer_sources::Result<Stream> {
        panic!("No playback during scans")
    }
}

#[test]
fn direct_play_respects_account_directory_and_private_mode() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let store = Store::get(&temp.path().join("plugins"), "direct");
    let (a, fixture) = add_account(&store, "first")?;
    let (b, _) = add_account(&store, "second")?;
    let root = store.navigation(&a, fixture.list("", 0, 1)?, false)?;
    let page = store.navigation(&a, fixture.list("library-internal", 1, 1)?, false)?;
    let token = &page.items[0].id;
    assert!(
        store
            .resolve_remote(&a.id, &root.items[0].id, false)
            .is_err()
    );
    assert!(store.folder(&a.id, token).is_err());
    assert!(store.resolve_remote(&b.id, token, false).is_err());
    let (_, temporary) = store.resolve_remote(&a.id, token, true)?;
    assert_eq!(temporary.position, 1234);
    assert!(store.read()?.records.is_empty());
    let (_, saved) = store.resolve_remote(&a.id, token, false)?;
    assert_eq!(saved.id, temporary.id);
    assert_eq!(store.read()?.records.len(), 1);
    store.remove_source(&a.id)?;
    assert!(store.resolve_remote(&a.id, token, false).is_err());
    assert!(store.read()?.records.is_empty());
    assert!(store.read()?.source(&b.id).is_ok());
    Ok(())
}

pub(super) fn add_account(store: &Store, username: &str) -> Result<(Source, Arc<Fixture>)> {
    let mut account = Source {
        declaration: "third-party".into(),
        protocol: "jellyfin".into(),
        endpoint: "https://example.invalid/".into(),
        username: username.into(),
        label: "Server".into(),
        sync: true,
        ..Default::default()
    };
    account.id = account_key(&account);
    store.change(|_, changes| {
        changes
            .config
            .sources
            .insert(account.id.clone(), account.clone());
        Ok(())
    })?;
    let provider = Arc::new(Fixture {
        disconnected: AtomicBool::new(false),
        empty: AtomicBool::new(false),
    });
    store
        .sessions
        .lock()
        .unwrap()
        .insert(account.id.clone(), provider.clone());
    Ok((account, provider))
}

#[test]
fn opaque_navigation_incremental_refresh_and_removal_are_account_scoped() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let store = Store::get(&temp.path().join("plugins"), "test");
    let cancelled = AtomicBool::new(false);
    let progress = AtomicU8::new(0);
    let scan = Scan {
        store: &store,
        cancelled: &cancelled,
        progress: &progress,
        history: &[],
        playing: false,
    };
    let (a, fixture) = add_account(&store, "first-user")?;
    let (b, _) = add_account(&store, "second-user")?;
    let mut sources = Vec::new();
    for account in [&a, &b] {
        let mut request = CatalogRequest {
            query: CatalogQuery {
                section: Section::Remote,
                source: account.id.clone(),
                ..Default::default()
            },
            ..Default::default()
        };
        let result = handle(&scan, &request, None, false)?;
        let wire = serde_json::to_string(&result)?;
        for hidden in [
            "library-internal",
            "example.invalid",
            "first-user",
            "second-user",
        ] {
            assert!(!wire.contains(hidden));
        }
        let folder = result.items[0].id.clone();
        if account.id == a.id {
            assert!(store.folder(&b.id, &folder).is_err());
        }
        request.action = CatalogAction::ImportRemote {
            source: account.id.clone(),
            parent: folder,
            label: "Videos".into(),
            category: String::new(),
        };
        let response = handle(&scan, &request, None, false)?;
        sources.push(
            store
                .read()?
                .source(&response.options["activeSource"])?
                .clone(),
        );
    }
    assert_eq!(store.read()?.records.len(), 4);
    let first = &sources[0];
    let movie = key('m', &[&first.id, "movie"]);
    store.change(|old, changes| {
        let mut record = old.entry(&movie)?.clone();
        assert!(record.favorite && record.position == 1234);
        record.manual_title = Some("Edited".into());
        changes.put(record);
        Ok(())
    })?;
    assert_eq!(scan.remote(first.clone())?, 2);
    assert_eq!(store.read()?.entry(&movie)?.title(), "Edited");
    fixture.disconnected.store(true, Ordering::Relaxed);
    assert!(scan.remote(first.clone()).is_err());
    assert!(!store.read()?.entry(&movie)?.missing);
    fixture.disconnected.store(false, Ordering::Relaxed);
    fixture.empty.store(true, Ordering::Relaxed);
    cancelled.store(true, Ordering::Release);
    assert!(scan.remote(first.clone()).is_err());
    assert!(!store.read()?.entry(&movie)?.missing);
    cancelled.store(false, Ordering::Release);
    assert_eq!(scan.remote(first.clone())?, 0);
    assert!(store.read()?.entry(&movie)?.missing);
    store.remove_source(&first.id)?;
    assert!(store.read()?.source(&first.id).is_err());
    assert_eq!(store.read()?.records.len(), 2);
    assert!(
        store
            .read()?
            .records
            .values()
            .all(|r| r.source == sources[1].id && !r.missing)
    );
    Ok(())
}

#[test]
fn jellyfin_groups_keep_show_art_and_metadata_separate_from_episodes() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("plugins");
    let store = Store::get(&root, "shows");
    let (account, _) = add_account(&store, "preview")?;
    let source = Source {
        id: key('s', &[&account.id, ""]),
        account: account.id.clone(),
        recursive: true,
        ..account
    };
    let scan = Scan {
        store: &store,
        cancelled: &AtomicBool::new(false),
        progress: &AtomicU8::new(0),
        history: &[],
        playing: false,
    };
    assert_eq!(scan.remote(source.clone())?, 2);
    drop(store);
    let store = Store::get(&root, "shows");
    let browse = CatalogQuery {
        section: Section::Browse,
        ..Default::default()
    };
    let page = store.read()?.page(&browse, false)?;
    let show = page.items.iter().find(|i| i.folder).unwrap();
    assert_eq!(show.title, "Show");
    assert_eq!(show.description, "Series summary");
    assert_eq!(show.rating, "8.6");
    assert_eq!(show.year, Some(2011));
    assert!(!show.hidden && show.episode.is_none() && show.position == 0);
    assert!(show.image.starts_with("sm") && show.backdrop.starts_with("bsm"));
    assert!(!serde_json::to_string(&page)?.contains("nested"));
    let episodes = store.read()?.page(
        &CatalogQuery {
            section: Section::Episodes,
            group: show.group.clone(),
            ..Default::default()
        },
        false,
    )?;
    assert_eq!(episodes.total, 1);
    assert!(episodes.items[0].hidden && episodes.items[0].description.is_empty());
    assert!(episodes.items[0].backdrop.starts_with("bsm"));
    store.remove_source(&source.id)?;
    assert!(store.read()?.shows.is_empty());
    Ok(())
}
