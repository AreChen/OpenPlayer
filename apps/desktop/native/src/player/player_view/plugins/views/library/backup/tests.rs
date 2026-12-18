use super::*;

fn sample_root() -> Result<(tempfile::TempDir, Arc<Store>, Source, Record)> {
    let dir = tempfile::tempdir()?;
    let store = Store::get(&dir.path().join("plugins"), "library");
    let source = Source {
        id: key('s', &["local", "test"]),
        protocol: "local".into(),
        root: dir.path().join("original").to_string_lossy().into_owned(),
        label: "Films".into(),
        ..Default::default()
    };
    let locator = Path::new("Season 01")
        .join("episode.mkv")
        .to_string_lossy()
        .into_owned();
    let row = Record {
        id: key('m', &[&source.id, &locator]),
        source: source.id.clone(),
        locator,
        manual_title: Some("A local edit".into()),
        manual_notes: Some("Manual".into()),
        duration: 10_000,
        position: 7_000,
        played: 121,
        favorite: true,
        watched: true,
        ..Default::default()
    };
    let mut row = row;
    row.meta.poster = dir
        .path()
        .join("original/poster.jpg")
        .to_string_lossy()
        .into_owned();
    row.meta.backdrop = "https://cdn.invalid/temporary?token=temporary".into();
    store.change(|_, patch| {
        patch.config.options.insert("tmdb".into(), "on".into());
        patch
            .config
            .options
            .insert("share".into(), "private".into());
        patch.config.options.insert("layout".into(), "list".into());
        patch
            .config
            .sources
            .insert(source.id.clone(), source.clone());
        patch
            .config
            .collections
            .insert("Keep".into(), vec![row.id.clone()]);
        patch.put(row.clone());
        Ok(())
    })?;
    Ok((dir, store, source, row))
}

fn picture(dir: &Path) -> Result<PathBuf> {
    let filename = dir.join("cover.png");
    image::DynamicImage::new_rgb8(8, 12).save(&filename)?;
    Ok(filename)
}

fn write_archive(
    store: &Store,
    dir: &Path,
    history: bool,
    images: bool,
    servers: bool,
) -> Result<PathBuf> {
    fs::create_dir(dir)?;
    export(store, dir, history, images, servers)?;
    Ok(fs::read_dir(dir)?.next().unwrap()?.path())
}

#[test]
fn optional_fields_and_untrusted_artwork_paths_are_excluded() -> Result<()> {
    let (dir, store, _, row) = sample_root()?;
    execute(
        &store,
        &CatalogAction::Picture {
            id: row.id.clone(),
            backdrop: false,
        },
        &picture(dir.path())?,
    )?;
    let mut server = Source {
        protocol: "jellyfin".into(),
        declaration: "jellyfin".into(),
        endpoint: "https://server.invalid/".into(),
        username: "sample-user".into(),
        authenticated: true,
        sync: true,
        ..Default::default()
    };
    server.id = key(
        's',
        &[
            &server.declaration,
            &server.protocol,
            &server.endpoint,
            &server.username,
        ],
    );
    store.change(|_, patch| {
        patch
            .config
            .sources
            .insert(server.id.clone(), server.clone());
        Ok(())
    })?;
    let path = write_archive(&store, &dir.path().join("plain"), false, false, false)?;
    let raw = fs::read_to_string(path)?;
    for marker in [
        "server.invalid",
        "sample-user",
        "?token=",
        "private",
        "poster.jpg",
    ] {
        assert!(!raw.contains(marker));
    }
    let archive: Archive = serde_json::from_str(&raw)?;
    let plain = &archive.records[0];
    assert!(plain.custom_cover.is_empty() && archive.artwork.is_empty());
    assert_eq!((plain.position, plain.duration, plain.played), (0, 0, 0));
    assert!(
        !plain.favorite
            && !plain.watched
            && plain.meta.poster.is_empty()
            && plain.meta.backdrop.is_empty()
    );
    assert!(
        !archive.config.options.contains_key("tmdb")
            && !archive.config.options.contains_key("share")
    );
    assert!(archive.config.sources[&row.source].root.is_empty());
    let full = write_archive(&store, &dir.path().join("full"), true, true, true)?;
    let target = Store::get(&dir.path().join("plugins"), "new");
    let mut altered: Archive = serde_json::from_slice(&fs::read(&full)?)?;
    let source = altered.config.sources.get_mut(&server.id).unwrap();
    source.authenticated = true;
    source.sync = true;
    let forged = dir.path().join("forged.oplibrary");
    fs::write(&forged, serde_json::to_vec(&altered)?)?;
    restore(&target, &forged)?;
    altered.config.sources.get_mut(&server.id).unwrap().endpoint = "https://other.invalid/".into();
    fs::write(&forged, serde_json::to_vec(&altered)?)?;
    assert!(restore(&target, &forged).is_err());
    restore(&target, &full)?;
    let read = target.read()?;
    let restored = read.entry(&row.id)?;
    assert_eq!(restored.position, 7000);
    assert!(restored.favorite && restored.watched);
    assert_eq!(
        artwork(&target, &restored.custom_cover)?,
        fs::read(dir.path().join("cover.png"))?
    );
    let account = read.source(&server.id)?;
    assert_eq!(account.endpoint, server.endpoint);
    assert!(!account.sync && !account.authenticated);
    assert_eq!(account.status, "Reconnect");
    Ok(())
}

#[test]
fn reauthorization_and_merge_keep_manual_data() -> Result<()> {
    let (dir, store, source, row) = sample_root()?;
    let path = write_archive(&store, &dir.path().join("save"), true, false, false)?;
    let target = Store::get(&dir.path().join("plugins"), "new");
    restore(&target, &path)?;
    assert!(target.read()?.source(&source.id)?.root.is_empty());
    assert!(target.read()?.entry(&row.id)?.missing);
    let media = dir.path().join("newroot");
    fs::create_dir_all(media.join("Season 01"))?;
    relocate(&target, &source.id, &media)?;
    assert!(target.read()?.entry(&row.id)?.missing);
    fs::write(media.join(&row.locator), [])?;
    relocate(&target, &source.id, &media)?;
    let current = target.read()?.entry(&row.id)?.clone();
    assert!(!current.missing);
    assert_eq!(
        target.read()?.source(&source.id)?.path(&current)?,
        media.join(&row.locator).canonicalize()?
    );
    target.update(&row.id, |current| {
        current.manual_title = Some("Keep me".into());
        current.position = 8000;
        Ok(())
    })?;
    target.change(|_, patch| {
        patch
            .config
            .options
            .insert("layout".into(), "posters".into());
        Ok(())
    })?;
    restore(&target, &path)?;
    drop(target);
    let target = Store::get(&dir.path().join("plugins"), "new");
    let index = target.read()?;
    assert_eq!(index.entry(&row.id)?.title(), "Keep me");
    assert_eq!(index.entry(&row.id)?.position, 8000);
    assert_eq!(index.config.collections["Keep"].len(), 1);
    assert_eq!(index.config.options["layout"], "posters");
    assert_eq!(
        index.source(&source.id)?.root,
        media.canonicalize()?.to_string_lossy()
    );
    Ok(())
}

#[test]
fn unsafe_locators_and_credential_bearing_endpoints_are_rejected() -> Result<()> {
    let (dir, store, source, _) = sample_root()?;
    let path = write_archive(&store, &dir.path().join("save"), false, false, false)?;
    let original = fs::read(&path)?;
    let target = Store::get(&dir.path().join("plugins"), "new");
    for locator in [
        "../other.mkv",
        r"..\other.mkv",
        "/absolute.mkv",
        r"C:\private.mkv",
        r"\\host\file.mkv",
        "valid.mkv:stream.mkv",
        "notvideo.txt",
    ] {
        let mut archive: Archive = serde_json::from_slice(&original)?;
        let row = &mut archive.records[0];
        row.locator = locator.into();
        row.id = key('m', &[&row.source, &row.locator]);
        archive.config.collections.clear();
        fs::write(&path, serde_json::to_vec(&archive)?)?;
        assert!(restore(&target, &path).is_err(), "{locator}");
    }
    for endpoint in [
        "https://user:pass@server.invalid",
        "https://server.invalid/?api_key=x",
        "file:///private",
    ] {
        let mut remote = Source {
            protocol: "jellyfin".into(),
            endpoint: endpoint.into(),
            ..Default::default()
        };
        assert!(portable_source(&mut remote, true).is_err());
    }
    assert!(target.read()?.records.is_empty());
    assert!(!target.read()?.config.sources.contains_key(&source.id));
    Ok(())
}

#[test]
fn failed_image_validation_does_not_publish_records() -> Result<()> {
    let (dir, store, _, row) = sample_root()?;
    let target = Store::get(&dir.path().join("plugins"), "new");
    let path = write_archive(&store, &dir.path().join("save"), false, false, false)?;
    let mut archive: Archive = serde_json::from_slice(&fs::read(&path)?)?;
    let bytes = fs::read(picture(dir.path())?)?;
    let hash = hex::encode(Sha256::digest(&bytes));
    archive.records[0].custom_cover = hash.clone();
    let check = |archive: &Archive| -> Result<()> {
        fs::write(&path, serde_json::to_vec(archive)?)?;
        assert!(restore(&target, &path).is_err());
        assert!(target.read()?.entry(&row.id).is_err());
        assert!(!directory(&target)?.join(&hash).exists());
        Ok(())
    };
    check(&archive)?;
    archive
        .artwork
        .insert(hash.clone(), STANDARD.encode(b"wrong hash"));
    check(&archive)?;
    archive.artwork.insert(hash.clone(), STANDARD.encode(bytes));
    let fake = b"not a valid picture";
    let bad = hex::encode(Sha256::digest(fake));
    archive.records[0].custom_backdrop = bad.clone();
    archive.artwork.insert(bad, STANDARD.encode(fake));
    check(&archive)?;
    assert!(fs::read_dir(directory(&target)?)?.next().is_none());
    Ok(())
}
