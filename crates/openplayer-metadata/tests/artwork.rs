use image::{DynamicImage, ImageFormat};
use openplayer_metadata::{ArtworkCache, DEFAULT_DISK_BYTES, DEFAULT_MEMORY_BYTES, tmdb_image};
use std::{fs, io::Cursor, sync::Arc};

fn sample() -> anyhow::Result<Vec<u8>> {
    let mut buf = Cursor::new(Vec::new());
    DynamicImage::new_rgb8(32, 16).write_to(&mut buf, ImageFormat::Png)?;
    Ok(buf.into_inner())
}

#[test]
fn lru_is_shared_between_clones() {
    let dir = tempfile::tempdir().unwrap();
    let cache = ArtworkCache::new(dir.path().into(), 2 * 16 * 8 * 4, 0);
    let first = cache.get_or_load("a", 16, sample).unwrap();
    assert_eq!(first.dimensions(), (16, 8));
    cache.get_or_load("b", 16, sample).unwrap();
    let hit = cache.clone().get_or_load("a", 16, || panic!()).unwrap();
    assert!(Arc::ptr_eq(&first, &hit));
    cache.get_or_load("c", 16, sample).unwrap();
    assert!(
        cache
            .get_or_load("b", 16, || anyhow::bail!("evicted"))
            .is_err()
    );
    assert_eq!(cache.memory_usage(), 2 * 16 * 8 * 4);
    assert_eq!(cache.usage().unwrap(), 0);
}

#[test]
fn disk_restart_trimming_and_manual_files() {
    let dir = tempfile::tempdir().unwrap();
    let manual = dir.path().join("custom.jpg");
    fs::write(&manual, b"manual").unwrap();
    let cache = ArtworkCache::new(dir.path().into(), DEFAULT_MEMORY_BYTES, DEFAULT_DISK_BYTES);
    cache.get_or_load("a", 16, sample).unwrap();
    let size = cache.usage().unwrap();
    assert!(size > 0);
    drop(cache);
    let cache = ArtworkCache::new(dir.path().into(), 0, size);
    assert_eq!(
        cache
            .get_or_load("a", 16, || panic!())
            .unwrap()
            .dimensions(),
        (16, 8)
    );
    cache.get_or_load("b", 16, sample).unwrap();
    assert_eq!(cache.usage().unwrap(), size);
    assert!(
        cache
            .get_or_load("a", 16, || anyhow::bail!("evicted"))
            .is_err()
    );
    let retained = dir
        .path()
        .join("openplayer-thumbnails-v1")
        .join("poster.jpg");
    fs::write(&retained, b"poster").unwrap();
    cache.clear().unwrap();
    assert_eq!(cache.usage().unwrap(), 0);
    assert_eq!(fs::read(&manual).unwrap(), b"manual");
    assert_eq!(fs::read(&retained).unwrap(), b"poster");
}

#[test]
fn rejects_untrusted_urls_and_malformed_sources() {
    for url in [
        "https://image.tmdb.org.evil.invalid/t/p/w500/a.jpg",
        "https://image.tmdb.org/t/p/w500/../a.jpg",
        "https://image.tmdb.org/t/p/w500/a.jpg?token=redacted",
        "http://image.tmdb.org/t/p/w500/a.jpg",
        "file:///a.jpg",
    ] {
        assert!(tmdb_image(url).is_err());
    }
    let dir = tempfile::tempdir().unwrap();
    let cache = ArtworkCache::new(dir.path().into(), DEFAULT_MEMORY_BYTES, DEFAULT_DISK_BYTES);
    assert!(cache.get_or_load("x", 0, || panic!()).is_err());
    assert!(
        cache
            .get_or_load("x", 16, || Ok(vec![0; 17 * 1024 * 1024]))
            .is_err()
    );
    assert!(
        cache
            .get_or_load("x", 16, || Ok(b"not an image".to_vec()))
            .is_err()
    );
    assert_eq!(cache.usage().unwrap(), 0);
}

#[test]
fn clear_cancels_pending_writes() {
    let dir = tempfile::tempdir().unwrap();
    let cache = ArtworkCache::new(dir.path().into(), DEFAULT_MEMORY_BYTES, DEFAULT_DISK_BYTES);
    cache
        .get_or_load("x", 16, || {
            cache.clear()?;
            sample()
        })
        .unwrap();
    assert_eq!(cache.usage().unwrap(), 0);
    assert_eq!(cache.memory_usage(), 0);
}

#[test]
fn shared_cache_separates_owners_and_releases_only_closed_library() {
    let dir = tempfile::tempdir().unwrap();
    let a = ArtworkCache::shared(dir.path().join("a"), DEFAULT_DISK_BYTES);
    let b = ArtworkCache::shared(dir.path().join("b"), 0);
    let first = a.get_or_load("same", 16, sample).unwrap();
    assert!(
        b.get_or_load("same", 16, || anyhow::bail!("unrelated"))
            .is_err()
    );
    let second = b.get_or_load("same", 16, sample).unwrap();
    assert!(!Arc::ptr_eq(&first, &second));
    a.release_memory();
    assert_eq!(a.memory_usage(), 0);
    assert_eq!(b.memory_usage(), 16 * 8 * 4);
    assert!(
        a.get_or_load("same", 16, || panic!("disk copy lost"))
            .is_ok()
    );
    a.get_or_load("pending", 16, || {
        a.release_memory();
        sample()
    })
    .unwrap();
    assert_eq!(a.memory_usage(), 0);
    assert!(Arc::ptr_eq(
        &second,
        &b.get_or_load("same", 16, || panic!()).unwrap()
    ));
}
