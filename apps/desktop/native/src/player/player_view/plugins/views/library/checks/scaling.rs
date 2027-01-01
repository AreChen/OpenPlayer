//! Host-side time only. No network, image decoding, plugin dispatch or GPUI.
//! Reopen drops the searchable index but does not flush the OS file cache.
use super::*;

#[cfg(windows)]
fn memory(size: u32, phase: &str) -> Result<()> {
    use windows_sys::Win32::System::{
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX2},
        Threading::GetCurrentProcess,
    };
    let n = size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
    let mut stats = PROCESS_MEMORY_COUNTERS_EX2 {
        cb: n,
        ..Default::default()
    };
    // SAFETY: the pseudo-handle is the calling process. EX2 embeds the base
    // counters and stays valid for this synchronous call.
    ensure!(
        unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut stats).cast(), n) } != 0
    );
    eprintln!(
        "catalog {size} {phase} working_set={} peak={} private_working_set={}",
        stats.WorkingSetSize, stats.PeakWorkingSetSize, stats.PrivateWorkingSetSize
    );
    Ok(())
}

#[cfg(not(windows))]
fn memory(_: u32, _: &str) -> Result<()> {
    Ok(())
}

fn measure_glossary(root: &Path, size: u32) -> Result<()> {
    use openplayer_storage::index::{Document, Index, MAX_BATCH, MAX_RECORDS, Query};
    let path = root.join("benchmark-glossary.redb");
    let open = || Index::new(path.clone(), "example.glossary");
    let glossary = open();
    let start = Instant::now();
    for n in (0..size).step_by(MAX_BATCH) {
        let terms: Vec<_> = (n..size.min(n + MAX_BATCH as u32))
            .map(|n| Document {
                id: n.to_string(),
                title: format!("术语 {n:06}"),
                text: format!("Term {n}"),
                tags: vec!["example".into()],
                order: n as u64,
            })
            .collect();
        glossary.update("words", "local", &terms, &[], || true)?;
    }
    let insert = start.elapsed();
    drop(glossary);
    let start = Instant::now();
    let page = open().query(
        "words",
        &Query {
            limit: 36,
            ..Default::default()
        },
        |_| true,
        || true,
    )?;
    let reopen = start.elapsed();
    assert_eq!(page.items.len(), 36);
    assert_eq!(page.items[0].id, (size - 1).to_string());
    assert!(page.cursor.is_some());
    eprintln!(
        "glossary {size} insert={insert:?} reopen={reopen:?} file={}",
        path.metadata()?.len()
    );
    if size as usize == MAX_RECORDS {
        let extra = Document {
            id: "one-more".into(),
            title: "Outside owner quota".into(),
            ..Default::default()
        };
        // The quota belongs to the plugin, even across collections.
        assert!(
            open()
                .update("other", "new", &[extra], &[], || true)
                .is_err()
        );
        assert!(open().get("other", "new", "one-more")?.is_none());
    }
    Ok(())
}

#[test]
#[ignore = "measure browsing synthetic catalogs up to 100k records in release mode"]
fn measure_catalog_scaling() -> Result<()> {
    for size in [10_000u32, 50_000, 100_000] {
        if let Ok(selected) = std::env::var("OPENPLAYER_CATALOG_SIZE")
            && size != selected.parse::<u32>()?
        {
            continue;
        }
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("plugins");
        let store = Store::get(&root, "test.scaling");
        let start = Instant::now();
        store.change(|_, patch| {
            for label in ["one", "two"] {
                let source = key('s', &[label]);
                patch.config.sources.insert(
                    source.clone(),
                    Source {
                        id: source.clone(),
                        label: label.into(),
                        protocol: "local".into(),
                        ..Default::default()
                    },
                );
                for n in 0..size / 2 {
                    let name = format!("Video {n:05}.mkv");
                    let mut row = Record {
                        id: key('m', &[&source, &name]),
                        locator: name.clone(),
                        name,
                        source: source.clone(),
                        added: u64::from(n / 100),
                        favorite: n % 37 == 0,
                        ..Default::default()
                    };
                    row.meta.title = format!("影片 {n:05}");
                    row.meta.year = Some(2000 + n % 25);
                    if n % 20 < 10 {
                        row.meta.series = format!("剧集 {}", n / 20);
                        row.meta.episode = Some(n % 20 + 1);
                    }
                    patch.put(row);
                }
            }
            Ok(())
        })?;
        let insert = start.elapsed();
        memory(size, "inserted")?;
        let bytes = store.index_bytes()?;
        let file = store.path.metadata()?.len();
        drop(store);
        let start = Instant::now();
        let store = Store::get(&root, "test.scaling");
        let work = Work::default();
        let request = context(&store, &work);
        let home = store.page(&CatalogQuery::default(), "en-US", &request.scan, false)?;
        let reopen_home = start.elapsed();
        let decoded = store.decoded();
        assert!(decoded <= 53);
        memory(size, "opened")?;
        assert_eq!(home.total, size);
        assert!(home.feature.is_some());
        let browse = CatalogQuery {
            section: Section::Browse,
            limit: 36,
            ..Default::default()
        };
        let total = size / 20 * 11;
        let last = CatalogQuery {
            offset: total - 28,
            ..browse.clone()
        };
        let search = CatalogQuery {
            text: "yp 04852".into(),
            ..browse.clone()
        };
        let measure = |label: &str, query: &CatalogQuery, expected: u32| -> Result<()> {
            let mut samples = Vec::new();
            for _ in 0..21 {
                let t = Instant::now();
                let page = store.page(query, "en-US", &request.scan, false)?;
                samples.push(t.elapsed());
                assert_eq!(page.total, expected);
                assert_eq!(page.items.len(), (expected - query.offset).min(36) as usize);
            }
            let first = samples.remove(0);
            samples.sort_unstable();
            eprintln!(
                "catalog {size} {label} first={first:?} p50={:?} p95={:?}",
                samples[9], samples[18]
            );
            Ok(())
        };
        eprintln!(
            "catalog {size} insert={insert:?} reopen_home={reopen_home:?} decoded={decoded} file={file} index={bytes}"
        );
        measure("browse", &browse, total)?;
        measure("near_end", &last, total)?;
        measure("search", &search, 2)?;
        let row = key('m', &[&key('s', &["one"]), "Video 04852.mkv"]);
        let start = Instant::now();
        store.update(&row, |row| {
            row.favorite = true;
            row.manual_title = Some("Changed".into());
            row.position = 123;
            row.played = 123;
            Ok(())
        })?;
        let edited = start.elapsed();
        let start = Instant::now();
        let updated = store.page(&CatalogQuery::default(), "en-US", &request.scan, false)?;
        let after_edit = start.elapsed();
        assert_eq!(updated.feature.as_ref().unwrap().id, row);
        assert!(store.decoded() <= 53);
        store.remove_projection(false)?;
        drop(store);
        let store = Store::get(&root, "test.scaling");
        let request = context(&store, &work);
        let start = Instant::now();
        let rebuilt = store.page(&CatalogQuery::default(), "en-US", &request.scan, false)?;
        let rebuild = start.elapsed();
        assert_eq!(rebuilt, updated);
        assert!(store.index_bytes()? > 0);
        memory(size, "rebuilt")?;
        drop(store);
        let start = Instant::now();
        let store = Store::get(&root, "test.scaling");
        let served = context(&store, &work).run(&CatalogRequest::default())?;
        let json = serde_json::to_vec(&served)?;
        let dispatch = start.elapsed();
        assert_eq!(served.total, size);
        assert!(store.decoded() <= 53);
        eprintln!(
            "catalog {size} edited={edited:?} after_edit={after_edit:?} rebuild={rebuild:?} dispatch={dispatch:?} json={}",
            json.len()
        );
        drop(store);
        measure_glossary(dir.path(), size)?;
    }
    Ok(())
}
