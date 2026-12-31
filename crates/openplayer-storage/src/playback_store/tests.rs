use super::helpers::*;
use super::*;
use std::fs;

#[test]
#[ignore = "compare synchronous history writes to the new foreground queue on an isolated profile"]
fn measure_history_submission() -> Result<(), String> {
    use std::time::Instant;

    let directory = std::env::temp_dir().join(format!(
        "openplayer-history-timing-{}-{}",
        std::process::id(),
        now_millis()
    ));
    let path = directory.join("history.redb");
    let update = |i: usize| PlaybackHistoryUpdate {
        path: format!("clip-{i}.mp4"),
        name: None,
        position: 10.,
        duration: 100.,
        updated_at: Some(i as i64),
    };
    let mut db = PlaybackStore::open(path.clone())?;
    db.remember_entries((0..HISTORY_LIST_LIMIT).map(|i| normalize_update(update(i)).unwrap()))?;
    let mut recent = db.list()?;
    assert_eq!(db.list_all_history()?.len(), HISTORY_LIST_LIMIT + 1);
    drop(db);

    let mut writer = HistoryWriter::new(path.clone());
    let mut sync = Vec::new();
    let mut queued = Vec::new();
    let mut drained = Vec::new();
    for i in 0..55 {
        // Alternate order. Each operation ends with a closed database before
        // the next one begins. Even the queue pays for a cold worker start.
        for asynchronous in [i % 2 == 0, i % 2 != 0] {
            let mut item = update(HISTORY_LIST_LIMIT - 1);
            item.position = 10. + i as f64 + if asynchronous { 0.5 } else { 0. };
            let started = Instant::now();
            if asynchronous {
                writer.remember(&mut recent, item)?;
                let foreground = started.elapsed();
                writer.flush();
                let total = started.elapsed();
                if i >= 5 {
                    queued.push(foreground);
                    drained.push(total);
                }
            } else {
                recent = PlaybackStore::open(path.clone())?.remember(item)?;
                if i >= 5 {
                    sync.push(started.elapsed());
                }
            }
        }
    }
    assert_eq!(PlaybackStore::open(path)?.list()?, recent);
    for (label, mut samples) in [
        ("sync", sync),
        ("queued", queued),
        ("including flush", drained),
    ] {
        samples.sort_unstable();
        eprintln!(
            "history {label} n={} p50={:?} p95={:?}",
            samples.len(),
            samples[24],
            samples[47]
        );
    }
    fs::remove_dir_all(directory).unwrap();
    Ok(())
}

#[test]
fn short_shared_reads_preserve_data_and_allow_later_writes() -> Result<(), String> {
    let directory = std::env::temp_dir().join(format!(
        "openplayer-shared-{}-{}",
        std::process::id(),
        now_millis()
    ));
    let path = directory.join("history.redb");
    assert_eq!(PlaybackStore::probe_resume(&path, "old.mp4"), None);
    assert!(!path.exists());

    let mut writer = PlaybackStore::open(path.clone())?;
    writer.remember(PlaybackHistoryUpdate {
        path: "old.mp4".into(),
        name: None,
        position: 35.,
        duration: 100.,
        updated_at: Some(1),
    })?;
    assert_eq!(PlaybackStore::probe_resume(&path, "old.mp4"), None);
    drop(writer);

    // A pre-upgrade store may lack newer tables.
    let database = redb::Database::open(&path).unwrap();
    let transaction = database.begin_write().unwrap();
    transaction.delete_table(NETWORK_STREAMS_BY_URL).unwrap();
    transaction.commit().unwrap();
    drop(database);

    let reader = PlaybackStore::open_read(&path)?;
    assert!(reader.network_stream_history()?.is_empty());
    assert_eq!(reader.list()?.len(), 1);
    assert_eq!(PlaybackStore::probe_resume(&path, "old.mp4"), Some(35.));
    assert_eq!(PlaybackStore::probe_resume(&path, "missing.mp4"), Some(0.));
    let concurrent = PlaybackStore::open_read(&path)?;
    assert_eq!(concurrent.resume_position("old.mp4")?, 35.);
    drop((reader, concurrent));
    drop(PlaybackStore::open(path)?);
    fs::remove_dir_all(directory).unwrap();
    Ok(())
}

#[test]
fn queued_history_keeps_latest_progress_and_resumes_beyond_recent_entries() -> Result<(), String> {
    let directory = std::env::temp_dir().join(format!(
        "openplayer-history-queue-{}-{}",
        std::process::id(),
        now_millis()
    ));
    let path = directory.join("history.redb");
    let update = |path: String, position: f64, stamp| PlaybackHistoryUpdate {
        path,
        name: None,
        position,
        duration: 100.,
        updated_at: Some(stamp),
    };
    let mut writer = HistoryWriter::new(path.clone());
    let mut db = PlaybackStore::open(path.clone())?;
    db.remember_entries(
        (0..=HISTORY_LIST_LIMIT)
            .map(|i| normalize_update(update(format!("older{i}.mp4"), 41., i as i64)).unwrap()),
    )?;
    let mut recent = db.list()?;

    assert_eq!(
        HistoryWriter::cached_resume_position(&[], "new.mp4"),
        Some(0.)
    );
    assert_eq!(
        HistoryWriter::cached_resume_position(&recent, "older0.mp4"),
        None
    );
    assert_eq!(
        HistoryWriter::cached_resume_position(&recent, "older1.mp4"),
        Some(41.)
    );

    // While this handle holds the database, submission and same-file resume
    // must be satisfied by the cache, independent of the writer's progress.
    for i in 1..=20 {
        writer.remember(
            &mut recent,
            update(r"C:\Media\A.mp4".into(), i as f64, 200 + i),
        )?;
    }
    writer.remember(&mut recent, update("b.mp4".into(), 32., 230))?;
    writer.remember(&mut recent, update("c:/MEDIA/a.mp4".into(), 9., 240))?;
    assert_eq!(writer.resume_position(&recent, r"\\?\C:\media\a.mp4")?, 9.);
    assert_eq!(recent.len(), HISTORY_LIST_LIMIT);
    assert_eq!(recent[1].path, "b.mp4");
    drop(db);

    // An old item outside of the visible page still uses persistent resume.
    assert_eq!(writer.resume_position(&recent, "older0.mp4")?, 41.);
    assert_eq!(PlaybackStore::open(path.clone())?.list()?, recent);
    writer.remember(&mut recent, update("b.mp4".into(), 96., 250))?;
    assert_eq!(writer.resume_position(&recent, "b.mp4")?, 0.);
    writer.flush();
    assert_eq!(PlaybackStore::open_read(&path)?.list()?, recent);
    fs::remove_file(&path).unwrap();
    assert_eq!(writer.resume_position(&recent, "older0.mp4")?, 0.);
    assert!(!path.exists());
    fs::remove_dir_all(directory).unwrap();
    Ok(())
}

#[test]
fn resume_position_uses_duration_ratios() {
    assert_eq!(resume_position_for_entry(0.5, 2.0), 0.5);
    assert_eq!(resume_position_for_entry(2.0, 400.0), 0.0);
    assert_eq!(resume_position_for_entry(96.0, 100.0), 0.0);
}

#[test]
fn redb_store_updates_existing_paths_and_lists_newest_first() {
    let directory = std::env::temp_dir().join(format!(
        "openplayer-history-{}-{}",
        std::process::id(),
        now_millis()
    ));
    fs::create_dir_all(&directory).expect("temp history directory should be created");
    let database_path = directory.join("history.redb");
    let mut store = PlaybackStore::open(database_path).expect("redb store should open");

    store
        .remember(PlaybackHistoryUpdate {
            path: "E:\\Media\\first.mp4".to_string(),
            name: Some("first.mp4".to_string()),
            position: 40.0,
            duration: 100.0,
            updated_at: Some(10),
        })
        .expect("first entry should be written");
    store
        .remember(PlaybackHistoryUpdate {
            path: "E:\\Media\\second.mp4".to_string(),
            name: Some("second.mp4".to_string()),
            position: 80.0,
            duration: 100.0,
            updated_at: Some(20),
        })
        .expect("second entry should be written");
    store
        .remember(PlaybackHistoryUpdate {
            path: "E:\\Media\\first.mp4".to_string(),
            name: Some("first.mp4".to_string()),
            position: 50.0,
            duration: 100.0,
            updated_at: Some(30),
        })
        .expect("first entry should be updated");

    let entries = store.list().expect("history should be readable");
    let _ = fs::remove_dir_all(&directory);

    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].path, "E:\\Media\\first.mp4");
    assert_eq!(entries[0].position, 50.0);
    assert_eq!(entries[1].path, "E:\\Media\\second.mp4");
}

#[test]
fn redb_store_clears_history_and_resume_positions() {
    let directory = std::env::temp_dir().join(format!(
        "openplayer-history-clear-{}-{}",
        std::process::id(),
        now_millis()
    ));
    fs::create_dir_all(&directory).expect("temp history directory should be created");
    let database_path = directory.join("history.redb");
    let mut store = PlaybackStore::open(database_path).expect("redb store should open");

    store
        .remember(PlaybackHistoryUpdate {
            path: "E:\\Media\\first.mp4".to_string(),
            name: Some("first.mp4".to_string()),
            position: 40.0,
            duration: 100.0,
            updated_at: Some(10),
        })
        .expect("entry should be written");

    let entries = store.clear().expect("history should clear");
    let resume = store
        .resume_position("E:\\Media\\first.mp4")
        .expect("resume lookup should still work");
    let _ = fs::remove_dir_all(&directory);

    assert!(entries.is_empty());
    assert_eq!(resume, 0.0);
}

#[test]
fn redb_store_matches_windows_history_paths_case_insensitively() {
    let directory = std::env::temp_dir().join(format!(
        "openplayer-history-windows-key-{}-{}",
        std::process::id(),
        now_millis()
    ));
    fs::create_dir_all(&directory).expect("temp history directory should be created");
    let database_path = directory.join("history.redb");
    let mut store = PlaybackStore::open(database_path).expect("redb store should open");

    store
        .remember(PlaybackHistoryUpdate {
            path: "F:\\PP\\292MY-1051\\hhd800.com@292MY-1051.mp4".to_string(),
            name: None,
            position: 120.0,
            duration: 600.0,
            updated_at: Some(10),
        })
        .expect("entry should be written");

    let resume = store
        .resume_position("\\\\?\\f:\\pp\\292my-1051\\hhd800.com@292my-1051.mp4")
        .expect("resume lookup should normalize Windows paths");
    let _ = fs::remove_dir_all(&directory);

    assert_eq!(resume, 120.0);
}

#[test]
fn legacy_stop_is_preserved_and_only_new_profiles_play_through() {
    let settings = super::helpers::decode_settings(
        r#"{"volume":50,"loopMode":"off","hwdecMode":"hardware","playbackSpeed":1.0,"videoFill":false,"timeDisplayMode":"frames"}"#,
    ).unwrap();
    assert_eq!(settings.loop_mode, "off");
    assert!(!settings.shuffle);
    assert_eq!(PlaybackSettings::default().loop_mode, "through");
}

#[test]
fn redb_store_persists_global_and_media_playback_settings() {
    let directory = std::env::temp_dir().join(format!(
        "openplayer-playback-settings-{}-{}",
        std::process::id(),
        now_millis()
    ));
    fs::create_dir_all(&directory).expect("temp settings directory should be created");
    let database_path = directory.join("history.redb");
    let mut store = PlaybackStore::open(database_path).expect("redb store should open");

    store
        .update_settings(PlaybackSettingsUpdate {
            volume: Some(64.0),
            loop_mode: Some("all".to_string()),
            shuffle: Some(true),
            hwdec_mode: Some("software".to_string()),
            playback_speed: Some(1.25),
            video_fill: Some(true),
            time_display_mode: Some("frames".to_string()),
        })
        .expect("settings should be written");
    store
        .update_media_settings(
            "F:\\PP\\292MY-1051\\hhd800.com@292MY-1051.mp4",
            MediaPlaybackSettingsUpdate {
                subtitle_track_id: Some(Some(3)),
            },
        )
        .expect("media settings should be written");

    drop(store);
    let store =
        PlaybackStore::open(directory.join("history.redb")).expect("redb store should reopen");
    let settings = store.settings().expect("settings should be readable");
    let media_settings = store
        .media_settings("\\\\?\\f:\\pp\\292my-1051\\hhd800.com@292my-1051.mp4")
        .expect("media settings should be readable");
    let _ = fs::remove_dir_all(&directory);

    assert_eq!(settings.volume, 64.0);
    assert_eq!(settings.loop_mode, "all");
    assert!(settings.shuffle);
    assert_eq!(settings.hwdec_mode, "software");
    assert_eq!(settings.playback_speed, 1.25);
    assert!(settings.video_fill);
    assert_eq!(settings.time_display_mode, "frames");
    assert_eq!(media_settings.subtitle_track_id, Some(3));
}

#[test]
fn redb_store_persists_network_stream_history_newest_first() {
    let directory = std::env::temp_dir().join(format!(
        "openplayer-network-streams-{}-{}",
        std::process::id(),
        now_millis()
    ));
    fs::create_dir_all(&directory).expect("temp stream directory should be created");
    let database_path = directory.join("history.redb");
    let mut store = PlaybackStore::open(database_path).expect("redb store should open");

    store
        .remember_network_stream(NetworkStreamHistoryUpdate {
            url: "rtsp://camera.local/live".to_string(),
            name: None,
            updated_at: Some(10),
        })
        .expect("rtsp stream should be stored");
    store
        .remember_network_stream(NetworkStreamHistoryUpdate {
            url: "https://example.com/live/channel.m3u8".to_string(),
            name: Some("Example Live".to_string()),
            updated_at: Some(20),
        })
        .expect("https stream should be stored");
    store
        .remember_network_stream(NetworkStreamHistoryUpdate {
            url: "RTSP://camera.local/live".to_string(),
            name: Some("Front Door".to_string()),
            updated_at: Some(30),
        })
        .expect("same rtsp stream should update after protocol normalization");

    let entries = store
        .network_stream_history()
        .expect("network stream history should be readable");
    let _ = fs::remove_dir_all(&directory);

    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].url, "rtsp://camera.local/live");
    assert_eq!(entries[0].name, "Front Door");
    assert_eq!(entries[0].scheme, "rtsp");
    assert_eq!(entries[1].url, "https://example.com/live/channel.m3u8");
    assert_eq!(entries[1].name, "Example Live");
}

#[test]
fn redb_store_clears_network_stream_history() {
    let directory = std::env::temp_dir().join(format!(
        "openplayer-network-streams-clear-{}-{}",
        std::process::id(),
        now_millis()
    ));
    fs::create_dir_all(&directory).expect("temp stream directory should be created");
    let database_path = directory.join("history.redb");
    let mut store = PlaybackStore::open(database_path).expect("redb store should open");

    store
        .remember_network_stream(NetworkStreamHistoryUpdate {
            url: "rtmp://example.com/live".to_string(),
            name: None,
            updated_at: Some(10),
        })
        .expect("rtmp stream should be stored");

    let entries = store
        .clear_network_stream_history()
        .expect("network stream history should clear");
    let after_clear = store
        .network_stream_history()
        .expect("network stream history should be readable");
    let _ = fs::remove_dir_all(&directory);

    assert!(entries.is_empty());
    assert!(after_clear.is_empty());
}

#[test]
fn network_stream_history_rejects_unsupported_protocols() {
    let error = normalize_network_stream_update(NetworkStreamHistoryUpdate {
        url: "file:///C:/secret.mp4".to_string(),
        name: None,
        updated_at: Some(10),
    })
    .expect_err("local file urls should not be accepted as network streams");

    assert!(error.contains("unsupported network stream protocol"));
}
