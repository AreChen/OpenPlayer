//! Host-side time only. No network, image decoding, plugin dispatch or GPUI.
//! Reopen drops the searchable index but does not flush the OS file cache.
use super::*;

#[test]
#[ignore = "measure browsing synthetic catalogs up to 100k records in release mode"]
fn measure_catalog_scaling() -> Result<()> {
    for size in [10_000u32, 50_000, 100_000] {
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
        drop(store);
        let start = Instant::now();
        let store = Store::get(&root, "test.scaling");
        let home = store.read()?.page(&CatalogQuery::default(), "en-US")?;
        let reopen_home = start.elapsed();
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
                let page = store.read()?.page(query, "en-US")?;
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
        eprintln!("catalog {size} insert={insert:?} reopen_home={reopen_home:?}");
        measure("browse", &browse, total)?;
        measure("near_end", &last, total)?;
        measure("search", &search, 2)?;
    }
    Ok(())
}
