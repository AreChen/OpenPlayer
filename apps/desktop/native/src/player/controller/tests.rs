use std::fs;

use serde_json::json;

use super::*;

const PUBLIC_STREAM: &str = "https://example.com/public.m3u8";
const PRIVATE_STREAM: &str = "https://example.com/private.m3u8";

fn test_controller(directory: &Path) -> Result<Controller> {
    let mut preferences = Preferences::new(directory.join("openplayer-settings.redb"));
    preferences.set(preferences::SHORTCUTS, Some("{}".into()));
    preferences.flush()?;
    Ok(Controller::with_storage(directory.to_owned(), Vec::new()))
}

#[test]
fn overlay_only_shows_the_loaded_local_video_basename() {
    let mut state = super::super::ui_state::UiState {
        media: Some(named_item(&Media::local(
            "private/folder/第 9 集.mp4".into(),
        ))),
        show_filename: true,
        ..Default::default()
    };
    assert!(state.video_filename().is_none());
    state.loaded = true;
    assert_eq!(state.video_filename().as_deref(), Some("第 9 集.mp4"));
    state.show_filename = false;
    assert!(state.video_filename().is_none());
    state.show_filename = true;
    state.audio_only = true;
    assert!(state.video_filename().is_none());
    state.audio_only = false;
    state.media = Some(named_item(&Media::stream(
        PRIVATE_STREAM.into(),
        PRIVATE_STREAM.into(),
    )));
    assert!(state.video_filename().is_none());
}

#[test]
fn media_favorite_index_follows_toggles_and_profile_reload() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let root = profile.path();
    let a = root.join("第一集.mp4");
    let b = root.join("Clip.mkv");
    let alias = root.join("CLIP.MKV");
    let mut player = test_controller(root)?;
    assert!(!player.is_media_favorite(&a));
    player.toggle_favorite_media(a.clone());
    assert!(player.is_media_favorite(&a));
    player.toggle_favorite_media(b.clone());
    assert!(player.is_media_favorite(&alias));
    assert_eq!(player.favorite_media(), [a.clone(), b.clone()]);
    drop(player);
    let mut player = test_controller(root)?;
    assert_eq!(player.favorite_media(), [a.clone(), b.clone()]);
    assert!(player.is_media_favorite(&alias));
    player.toggle_favorite_media(alias.clone());
    assert!(!player.is_media_favorite(&b));
    player.toggle_favorite_directory(root.to_owned());
    assert!(player.is_media_favorite(&a));
    player.toggle_favorite_media(a.clone());
    assert!(player.favorite_media().is_empty());
    assert!(!player.is_media_favorite(&a));
    Ok(())
}

#[test]
fn bulk_favorites_preserve_visible_order_and_ignore_duplicate_queue_entries() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let root = profile.path();
    let [a, b, c] = ["3.mp4", "12.mkv", "8.webm"].map(|name| root.join(name));
    let mut player = test_controller(root)?;
    player.set_media_favorites(vec![c.clone()], true);
    assert!(player.is_media_favorite(&c));
    player.set_media_favorites(
        vec![
            b.clone(),
            c.clone(),
            b.clone(),
            a.clone(),
            root.join("note.txt"),
            "relative.mp4".into(),
        ],
        true,
    );
    assert_eq!(player.favorite_media(), [c.clone(), b.clone(), a.clone()]);
    assert!(player.is_media_favorite(&a));
    player.set_media_favorites(vec![b.clone(), c, b.clone()], false);
    assert!(!player.is_media_favorite(&b));
    drop(player);
    assert_eq!(test_controller(root)?.favorite_media(), [a]);
    Ok(())
}

#[test]
fn favorite_relocation_is_atomic_and_preserves_order_after_reload() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let root = profile.path();
    let [a, b, c, d, e] =
        ["a.mp4", "offline.mkv", "c.wav", "new.mov", "new.wav"].map(|name| root.join(name));
    let mut player = test_controller(root)?;
    let saved = vec![a.clone(), b.clone(), c.clone()];
    player.set_media_favorites(saved.clone(), true);
    for conflict in [
        root.join("OFFLINE.MKV"),
        root.join("new.MOV"),
        root.join("notes.txt"),
    ] {
        assert!(!player.relocate_media_favorites(&[(a.clone(), d.clone()), (c.clone(), conflict)]));
    }
    assert!(
        !player.relocate_media_favorites(&[
            (a.clone(), d.clone()),
            (root.join("gone.wav"), e.clone())
        ])
    );
    assert_eq!(player.favorite_media(), saved);
    assert!(player.relocate_media_favorites(&[(c.clone(), e.clone()), (a.clone(), d.clone())]));
    assert!(!player.is_media_favorite(&a));
    assert!(!player.is_media_favorite(&c));
    assert!(player.is_media_favorite(&d));
    drop(player);
    assert_eq!(test_controller(root)?.favorite_media(), [d, b, e]);
    Ok(())
}

#[test]
fn media_errors_show_localized_guidance_instead_of_raw_mpv_codes() -> Result<()> {
    use crate::player::locale::{LANGUAGES, label};
    use libmpv2::{Error::Raw, mpv_error};

    let profile = tempfile::tempdir()?;
    let mut c = test_controller(profile.path())?;
    for &language in LANGUAGES {
        c.ui.language = language.into();
        for (code, key) in [
            (mpv_error::UnknownFormat, "media.unplayable"),
            (mpv_error::Unsupported, "media.unplayable"),
            (mpv_error::NothingToPlay, "media.unplayable"),
            (mpv_error::LoadingFailed, "media.openFailed"),
        ] {
            c.report_error(anyhow::Error::new(Raw(code)).context("loadfile"));
            let expected = label(language, key);
            assert!(!expected.is_empty());
            assert_eq!(c.ui.error.as_deref(), Some(expected));
        }
    }
    c.report_error(anyhow::anyhow!("other error"));
    assert_eq!(c.ui.error.as_deref(), Some("other error"));
    Ok(())
}

#[test]
fn mouse_and_idle_preferences_are_independent_of_keyboard_shortcuts() -> Result<()> {
    use crate::player::interaction::{Gesture, MouseAction, MouseBindings};
    let profile = tempfile::tempdir()?;
    let mut c = test_controller(profile.path())?;
    let keyboard = c.ui.shortcut_bindings.clone();
    assert_eq!(c.ui.hide_delay, 3);
    assert_eq!(c.ui.mouse.get(Gesture::Single), MouseAction::Off);
    assert_eq!(c.ui.mouse.get(Gesture::Double), MouseAction::PlayPause);
    assert_eq!(c.ui.mouse.get(Gesture::Right), MouseAction::Menu);
    assert_eq!(c.ui.mouse.get(Gesture::Middle), MouseAction::Fullscreen);
    c.action("assignMouse", json!(["single", "playPause"]))?;
    c.action("assignMouse", json!(["double", "fullscreen"]))?;
    c.action("assignMouse", json!(["wheel", "seek"]))?;
    c.action("assignMouse", json!(["single", "volume"]))?;
    c.action("assignMouse", json!(["wheel", "playPause"]))?;
    c.action("controlsIdle", json!(0))?;
    c.action("controlsIdle", json!(999))?;
    assert_eq!(c.ui.shortcut_bindings, keyboard);
    drop(c);
    let mut c = test_controller(profile.path())?;
    assert_eq!(c.ui.mouse.get(Gesture::Single), MouseAction::PlayPause);
    assert_eq!(c.ui.mouse.get(Gesture::Double), MouseAction::Fullscreen);
    assert_eq!(c.ui.mouse.get(Gesture::Wheel), MouseAction::Seek);
    assert_eq!(c.ui.hide_delay, 0);
    c.action("resetShortcuts", Value::Null)?;
    drop(c);
    let c = test_controller(profile.path())?;
    assert_eq!(c.ui.mouse, MouseBindings::default());
    assert_eq!(c.ui.hide_delay, 0);
    Ok(())
}

#[cfg(windows)]
#[test]
fn replacement_requires_load_and_restart_but_never_hides_errors_or_timeout() {
    let now = Instant::now();
    let mut pending = Replacement::default();
    assert!(!pending.waiting(now));
    pending.deadline = Some(now + Duration::from_millis(300));
    pending.events.file_ended = true;
    pending.events.restarted = true;
    assert!(pending.waiting(now));
    pending.events.restarted = false;
    pending.events.load = Some(Ok(()));
    assert!(pending.waiting(now));
    assert!(!pending.waiting(now + Duration::from_millis(300)));
    pending.events.restarted = true;
    assert!(!pending.waiting(now));
    pending.events.restarted = false;
    pending.events.load = Some(Err(libmpv2::Error::Raw(-1)));
    assert!(!pending.waiting(now));
}

#[cfg(windows)]
#[test]
fn initial_video_clock_releases_on_present_timeout_or_audio_and_respects_pause() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let mut player = test_controller(profile.path())?;
    let mpv = Arc::new(Mpv::with_initializer(|init| {
        init.set_option("vo", "null")?;
        init.set_option("ao", "null")
    })?);
    player.current = Some(Media::local("movie.mp4".to_owned()));
    player.mpv = Some(mpv.clone());
    player.ui.loaded = true;

    player.prepare_first_frame(&mpv)?;
    assert!(mpv.get_property::<bool>("pause")? && player.needs_poll());
    player.release_startup_clock();
    assert!(!mpv.get_property::<bool>("pause")?);

    player.prepare_first_frame(&mpv)?;
    player.execute(PlaybackCommand::TogglePlayback)?;
    player.release_startup_clock();
    assert!(mpv.get_property::<bool>("pause")?);
    player.prepare_first_frame(&mpv)?;
    player.execute(PlaybackCommand::SetPaused(true))?;
    player.release_startup_clock();
    assert!(mpv.get_property::<bool>("pause")?);

    player.prepare_first_frame(&mpv)?;
    player.ui.loaded = false;
    player.refresh(player.first_frame_deadline.unwrap())?;
    assert!(!mpv.get_property::<bool>("pause")?);
    player.prepare_first_frame(&mpv)?;
    player.ui.audio_only = true;
    player.refresh(Instant::now())?;
    assert!(!mpv.get_property::<bool>("pause")?);
    player.prepare_first_frame(&mpv)?;
    player.execute(PlaybackCommand::Stop)?;
    assert!(player.first_frame_deadline.is_none());
    player.detach_playback_core();
    player.current = Some(Media::stream(PUBLIC_STREAM.into(), "Live".into()));
    player.prepare_first_frame(&mpv)?;
    assert!(player.first_frame_deadline.is_none());
    Ok(())
}

#[test]
fn pending_history_resumes_immediately_and_cannot_refill_a_cleared_list() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let mut controller = test_controller(profile.path())?;
    let movie = profile.path().join("saved.mp4");
    fs::write(&movie, [])?;
    let paths = vec![movie.to_string_lossy().into_owned()];
    controller.execute(PlaybackCommand::Open(paths.clone()))?;
    controller.ui.loaded = true;
    controller.ui.duration = 100.;
    controller.ui.position = 14.;
    controller.persist_history();
    let before = controller.plugin_history();
    controller.ui.position = 46.;
    controller.execute(PlaybackCommand::Open(paths))?;
    assert_eq!(before[0].position, 14.);
    assert_eq!(controller.pending_resume, Some(46.));
    assert_eq!(controller.ui.history[0].position, 46.);
    controller.ui.loaded = true;
    controller.ui.duration = 100.;
    controller.ui.position = 48.;
    controller.persist_history();
    controller.action("clearHistory", Value::Null)?;
    assert!(controller.plugin_history().is_empty());
    drop(controller);
    let restored = test_controller(profile.path())?;
    assert!(restored.ui.history.is_empty());
    Ok(())
}

fn headless() -> Result<Mpv> {
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    return crate::player::isolation::playback::headless();
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    Ok(Mpv::with_initializer(|init| {
        init.set_option("vo", "null")?;
        init.set_option("ao", "null")?;
        init.set_option("sub-auto", "no")?;
        init.set_option("keep-open", true)
    })?)
}

#[test]
fn late_subtitle_discovery_keeps_manual_selection_and_cancels_on_stop() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let file = profile.path().join("scene.y4m");
    let mut data = b"YUV4MPEG2 W16 H16 F5:1 Ip A1:1 C420jpeg\n".to_vec();
    for _ in 0..40 {
        data.extend_from_slice(b"FRAME\n");
        data.extend([80; 384]);
    }
    fs::write(&file, data)?;
    let mut controller = Controller::with_storage(profile.path().into(), vec![file]);
    let mpv = Arc::new(headless()?);
    controller.attach_playback_core(mpv.clone())?;
    let deadline = Instant::now() + Duration::from_secs(5);
    while !controller.ui.loaded || controller.subtitles_pending() {
        controller.refresh(Instant::now())?;
        anyhow::ensure!(Instant::now() < deadline, "media load timeout");
        std::thread::sleep(Duration::from_millis(5));
    }
    controller.execute(PlaybackCommand::SetPaused(true))?;
    let path = controller.current.as_ref().unwrap().source.clone();
    fs::write(
        profile.path().join("scene-zh.srt"),
        b"1\n00:00:00,000 --> 00:00:02,000\nHello\n",
    )?;
    controller
        .sidecars
        .request(controller.media_generation(), path.clone(), None);
    controller.select_track("subtitle", None)?;
    assert!(controller.subtitles_pending() && controller.needs_poll());
    while controller.subtitles_pending() {
        controller.refresh(Instant::now())?;
        anyhow::ensure!(Instant::now() < deadline, "subtitle discovery timeout");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(controller.sidecar_tracks.len(), 1);
    assert!(
        !controller
            .ui
            .tracks
            .iter()
            .any(|t| t.kind == "sub" && t.selected)
    );
    controller
        .sidecars
        .request(controller.media_generation(), path, None);
    controller.execute(PlaybackCommand::Stop)?;
    assert!(!controller.subtitles_pending());
    assert!(!controller.subtitle_selected());
    Ok(())
}

#[test]
fn snapshot_does_not_flush_pending_settings() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let mut controller = test_controller(profile.path())?;
    controller.action("incognito", json!(true))?;
    controller.settings_due = Some(Instant::now());
    assert!(controller.browser_cache_directory().is_none());
    assert!(controller.snapshot().incognito);
    assert!(controller.settings_due.is_some());
    controller.poll();
    assert!(controller.settings_due.is_none());
    Ok(())
}

#[test]
fn snapshots_share_lists_and_keep_previous_selection_and_bindings() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let mut controller = test_controller(profile.path())?;
    let paths: Vec<_> = ["a.mp4", "b.mp4", "c.mp4"]
        .map(|name| profile.path().join(name))
        .into();
    for path in &paths {
        fs::write(path, [])?;
    }
    let paths: Vec<_> = paths
        .into_iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect();
    controller.execute(PlaybackCommand::Open(paths[..2].to_vec()))?;
    assert_eq!(
        controller.playlist_path(false, 1),
        Some(Path::new(&paths[1]))
    );
    assert!(controller.playlist_path(false, 2).is_none());
    let first = controller.snapshot();
    controller.execute(PlaybackCommand::Next)?;
    let second = controller.snapshot();
    assert!(Arc::ptr_eq(&first.queue, &second.queue));
    assert!(Arc::ptr_eq(
        &first.shortcut_bindings,
        &second.shortcut_bindings
    ));
    assert!(Arc::ptr_eq(&first.shortcut_rows, &second.shortcut_rows));
    assert_eq!(first.queue_index, Some(0));
    assert_eq!(second.queue_index, Some(1));
    assert!(!second.queued_next);
    controller.action("loop", json!("all"))?;
    assert!(controller.ui.queued_next);
    controller.execute(PlaybackCommand::Next)?;
    assert_eq!(controller.snapshot().queue_index, Some(0));
    controller.execute(PlaybackCommand::Append(paths))?;
    assert_eq!(controller.ui.queue.len(), 3);
    assert_eq!(first.queue.len(), 2);
    assert_eq!(controller.ui.queue_index, Some(0));
    let (action, old) = first.shortcut_bindings.first_key_value().unwrap();
    controller.action("assignShortcut", json!([action, "ctrl-alt-k"]))?;
    assert_eq!(first.shortcut_bindings.get(action), Some(old));
    assert_eq!(controller.ui.shortcut_bindings[action], "ctrl-alt-k");
    Ok(())
}

#[test]
fn edits_preserve_playing_identity_navigation_and_private_preferences() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let mut c = test_controller(profile.path())?;
    assert_eq!(c.ui.loop_mode, "through");
    let paths = ["first.mp4", "second.mp4", "third.mp4"].map(|name| profile.path().join(name));
    for path in &paths {
        fs::write(path, [])?;
    }
    c.execute(PlaybackCommand::Open(
        paths
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect(),
    ))?;
    let original = c.snapshot();
    let generation = c.media_generation();
    assert_eq!(original.upcoming.as_ref(), [1, 2]);
    assert!(c.action("queueMode", json!([true, "bad"])).is_err());
    assert_eq!(c.queue_revision(), original.queue_revision);
    assert!(!c.ui.shuffle);
    c.control_setting("queueMode", json!([true, "one"]))?;
    assert_eq!(c.queue_revision(), original.queue_revision + 1);
    let shuffled = c.snapshot();
    c.action("loop", json!("through"))?;
    assert!(Arc::ptr_eq(&shuffled.upcoming, &c.ui.upcoming));
    c.action("queuePlayNext", json!(2))?;
    c.action("queueMove", json!([0, 2]))?;
    assert_eq!(c.ui.queue_id(), original.queue_id());
    assert_eq!(c.playlist_path(false, 2), Some(paths[0].as_path()));
    assert_eq!(c.ui.upcoming[0], 1);
    let revision = c.queue_revision();
    assert!(c.action("queueRemove", json!(2)).is_err());
    assert!(c.apply_permutation(&[0, 0, 1]).is_err());
    assert_eq!(c.queue_revision(), revision);
    c.action("queueRemove", json!(0))?;
    assert_eq!(c.ui.queue_id(), original.queue_id());
    assert_eq!(c.ui.upcoming.as_ref(), [0]);
    assert_eq!(c.media_generation(), generation);
    c.execute(PlaybackCommand::Next)?;
    assert_eq!(c.ui.queue_id(), Some(original.queue_ids[2]));
    c.execute(PlaybackCommand::Previous)?;
    assert_eq!(c.ui.queue_id(), original.queue_id());
    c.action("incognito", json!(true))?;
    c.action("loop", json!("all"))?;
    assert!(c.queue_history().is_empty() && c.queue_history_path().is_none());
    drop(c);
    let c = test_controller(profile.path())?;
    assert!(c.ui.shuffle);
    assert_eq!(c.ui.loop_mode, "all");
    Ok(())
}

#[test]
fn playlist_drop_keeps_an_idle_queue_stopped() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let mut c = test_controller(profile.path())?;
    let path = |s: &str| profile.path().join(s).to_string_lossy().into_owned();
    let generation = c.media_generation();
    c.enqueue_ordered(vec![path("b.mp4"), path("a.mp4")]);
    let ids = c.snapshot().queue_ids.clone();
    c.enqueue_ordered(vec![path("a.mp4")]);
    assert_eq!(ids.len(), 2);
    assert_eq!(ids, c.snapshot().queue_ids);
    assert_eq!(generation, c.media_generation());
    assert!(c.current.is_none() && !c.ui.playing && !c.ui.loading);
    Ok(())
}

#[test]
fn bulk_queue_edits_refresh_once_without_restarting_playback() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let mut c = test_controller(profile.path())?;
    let files = (0..5)
        .map(|i| {
            profile
                .path()
                .join(format!("{i}.mp4"))
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    c.open_ordered(files, false)?;
    let before = c.snapshot();
    let ids = &before.queue_ids;
    let generation = c.media_generation();
    assert!(c.move_queue_items(&[ids[2], ids[0]], ids[3]));
    assert_eq!(c.queue_revision(), before.queue_revision + 1);
    assert_eq!(c.queue_ids(), [1, 3, 0, 2, 4].map(|i| ids[i]));
    assert_eq!(c.ui.queue_id(), before.queue_id());
    assert!(!c.move_queue_items(&[ids[2], ids[0]], ids[0]));
    assert!(c.remove_queue_items(&[ids[1], ids[4]])?);
    assert!(!c.remove_queue_items(&[ids[1], ids[4]])?);
    assert_eq!(c.queue_revision(), before.queue_revision + 2);
    assert_eq!(c.queue_ids(), [ids[3], ids[0], ids[2]]);
    assert_eq!(c.ui.queue_id(), before.queue_id());
    assert_eq!(c.ui.upcoming.as_ref(), [2]);
    assert_eq!(c.media_generation(), generation);
    assert!(c.remove_queue_items(&[ids[0], ids[2]])?);
    assert_eq!(c.media_generation(), generation + 1);
    assert_eq!(c.ui.queue_id(), Some(ids[3]));
    assert_eq!(c.current.as_ref().unwrap().name, "3.mp4");
    assert!(c.remove_queue_items(&[ids[3]])?);
    assert_eq!(c.media_generation(), generation + 2);
    assert!(!c.has_queue() && c.current.is_none());
    assert!(!c.ui.playing && !c.ui.loading);
    Ok(())
}

#[test]
fn replacing_the_highlighted_row_respects_pause_and_stop() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let mut c = test_controller(profile.path())?;
    let files = (0..3)
        .map(|i| {
            profile
                .path()
                .join(format!("{i}.mp4"))
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    c.open_ordered(files, false)?;
    let ids = c.ui.queue_ids.clone();
    c.ui.loaded = true;
    c.ui.loading = false;
    c.ui.playing = false;
    assert!(c.remove_queue_items(&[ids[0]])?);
    assert_eq!(c.ui.queue_id(), Some(ids[1]));
    assert!(c.resume_paused);
    c.execute(PlaybackCommand::Stop)?;
    let generation = c.media_generation();
    assert!(c.remove_queue_items(&[ids[1]])?);
    assert_eq!(c.ui.queue_id(), Some(ids[2]));
    assert_eq!(c.media_generation(), generation);
    assert!(c.current.is_none() && !c.ui.playing && !c.ui.loading);
    Ok(())
}

#[test]
fn failed_startup_can_retry_the_queued_file() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let path = profile.path().join("retry.mp4");
    fs::write(&path, [])?;
    let mut controller = Controller::with_storage(profile.path().into(), vec![path]);
    assert!(controller.awaiting_playback_core());
    controller.playback_core_failed(anyhow::anyhow!("startup failed"));
    let failed = controller.snapshot();
    assert!(!failed.loading && !failed.loaded && failed.media.is_none());
    assert_eq!(failed.error.as_deref(), Some("startup failed"));
    assert!(!controller.awaiting_playback_core());
    controller.execute(PlaybackCommand::Restart)?;
    assert!(controller.awaiting_playback_core());
    assert!(controller.snapshot().error.is_none());
    Ok(())
}

#[cfg(windows)]
#[test]
fn speculative_resume_outside_the_recent_page_respects_busy_and_private_profiles() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let mut c = test_controller(profile.path())?;
    let file = profile.path().join("older.mp4");
    let paths = std::slice::from_ref(&file);
    let mut writer = c.store()?;
    let mut entries = writer
        .remember(PlaybackHistoryUpdate {
            path: file.to_string_lossy().into_owned(),
            name: None,
            position: 42.,
            duration: 100.,
            updated_at: None,
        })
        .map_err(anyhow::Error::msg)?;
    let mut different = entries.remove(0);
    different.path = "another.mp4".into();
    c.set_history(vec![different; crate::playback_store::HISTORY_LIST_LIMIT]);
    assert!(c.startup_file(paths).is_none());
    drop(writer);
    assert_eq!(c.startup_file(paths).unwrap().resume, 42.);
    assert_eq!(
        c.startup_file(&[profile.path().join("new.mp4")])
            .unwrap()
            .resume,
        0.
    );
    c.ui.incognito = true;
    assert_eq!(c.startup_file(paths).unwrap().resume, 0.);
    Ok(())
}

#[cfg(windows)]
#[test]
fn first_local_file_preloads_paused_and_attaches_only_once() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let file = profile.path().join("startup.y4m");
    let mut data = b"YUV4MPEG2 W16 H16 F5:1 Ip A1:1 C420jpeg\n".to_vec();
    for _ in 0..10 {
        data.extend_from_slice(b"FRAME\n");
        data.extend([80; 384]);
    }
    fs::write(&file, data)?;
    let mut c = test_controller(profile.path())?;
    assert!(c.startup_file(&[]).is_none());
    assert!(c.startup_file(&[file.clone(), file.clone()]).is_none());
    assert!(c.startup_file(&[PUBLIC_STREAM.into()]).is_none());
    assert!(
        c.startup_file(&[r"\\server\share\test.mp4".into()])
            .is_none()
    );
    c.playback.hwdec_mode = "software".into();
    c.history_writer
        .remember(
            Arc::make_mut(&mut c.history),
            PlaybackHistoryUpdate {
                path: file.to_string_lossy().into_owned(),
                name: None,
                position: 0.625,
                duration: 2.,
                updated_at: None,
            },
        )
        .map_err(anyhow::Error::msg)?;
    c.ui.incognito = true;
    assert_eq!(
        c.startup_file(std::slice::from_ref(&file)).unwrap().resume,
        0.
    );
    c.ui.incognito = false;
    c.playback.volume = 37.;
    c.playback.playback_speed = 1.25;
    c.playback.video_fill = true;
    c.ui.muted = true;
    let startup = c.startup_file(std::slice::from_ref(&file)).unwrap();
    assert_eq!(startup.resume, 0.625);
    let mpv = Arc::new(headless()?);
    assert!(startup.preload(&mpv)?);
    assert!(mpv.get_property::<bool>("pause")?);
    assert_eq!(mpv.get_property::<String>("hwdec")?, "no");
    let id = mpv.get_property::<i64>("playlist/0/id")?;
    c.open_ordered(vec![file.to_string_lossy().into_owned()], false)?;
    assert_eq!(c.pending_resume, Some(startup.resume));
    c.pending_resume = Some(0.);
    assert!(!c.accept_preload(&startup, &mpv));
    c.pending_resume = Some(startup.resume);
    c.playback.hwdec_mode = "hardware".into();
    assert!(!c.accept_preload(&startup, &mpv));
    c.playback.hwdec_mode = "software".into();
    c.playback.volume = 41.;
    assert!(!c.accept_preload(&startup, &mpv));
    c.playback.volume = 37.;
    c.ui.muted = false;
    assert!(!c.accept_preload(&startup, &mpv));
    c.ui.muted = true;
    c.playback.video_fill = false;
    assert!(!c.accept_preload(&startup, &mpv));
    c.playback.video_fill = true;
    assert!(c.accept_preload(&startup, &mpv));
    c.prepare_first_frame(&mpv)?;
    c.attach_playback_core(mpv.clone())?;
    assert_eq!(mpv.get_property::<i64>("playlist/0/id")?, id);
    assert_eq!(mpv.get_property::<f64>("volume")?, 37.);
    assert_eq!(mpv.get_property::<f64>("speed")?, 1.25);
    assert_eq!(mpv.get_property::<f64>("panscan")?, 1.);
    assert!(mpv.get_property::<bool>("mute")?);
    assert!(mpv.get_property::<bool>("pause")?);
    c.release_startup_clock();
    assert!(!mpv.get_property::<bool>("pause")?);
    c.execute(PlaybackCommand::Stop)?;
    assert!(!c.accept_preload(&startup, &mpv));
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn unavailable_sandbox_preserves_queue_without_using_the_network_core() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let mut c = test_controller(profile.path())?;
    let path = profile.path().join("clip.mp4");
    c.open_ordered(vec![path.to_string_lossy().into_owned()], false)?;
    c.playback_core_failed(
        anyhow::anyhow!("failed to spawn").context(crate::player::video::WorkerUnavailable),
    );
    assert!(!c.awaiting_playback_core() && c.mpv.is_none());
    let message = crate::player::locale::label(&c.ui.language, "media.linuxWorkerUnavailable");
    assert!(!message.is_empty());
    assert_eq!(c.ui.error.as_deref(), Some(message));
    c.execute(PlaybackCommand::Restart)?;
    assert!(c.awaiting_playback_core() && c.needs_local_worker());
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn switching_local_and_network_requires_a_new_core_in_both_directions() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let mut c = test_controller(profile.path())?;
    let network_core = Arc::new(backend::create_player()?);
    c.mpv = Some(network_core.clone());
    c.load_at(Media::local("local.y4m".into()), 0.)?;
    assert!(c.needs_local_worker() && c.awaiting_playback_core());
    assert!(c.should_release_playback_core());
    assert!(network_core.get_property::<String>("path").is_err());
    c.detach_playback_core();

    let worker = Arc::new(headless()?);
    c.mpv = Some(worker.clone());
    c.load_at(Media::stream(PUBLIC_STREAM.into(), "Live".into()), 0.)?;
    assert!(!c.needs_local_worker() && c.awaiting_playback_core());
    assert!(c.should_release_playback_core());
    assert!(worker.get_property::<String>("path").is_err());
    assert!(c.attach_playback_core(worker).is_err());
    Ok(())
}

#[cfg(windows)]
#[test]
fn playback_gpu_and_decoder_preferences_survive_private_sessions() -> Result<()> {
    let profile = tempfile::tempdir()?;
    {
        let mut c = test_controller(profile.path())?;
        assert_eq!(c.hardware_decode(), openplayer_backend_mpv::AUTO_HWDEC);
        c.action("incognito", json!(true))?;
        c.action("windowsPlaybackGpu", json!("10de:2208@01:00.0"))?;
        c.action("windowsVulkanRenderer", json!(true))?;
        assert_eq!(c.hardware_decode(), openplayer_backend_mpv::AUTO_HWDEC);
        c.action("windowsVulkanVideo", json!(true))?;
        assert_eq!(
            c.hardware_decode(),
            backend::DecodePath::windows(true).hwdec()
        );
        c.action("toggleDecode", Value::Null)?;
        assert_eq!(c.hardware_decode(), "no");
    }
    let mut c = test_controller(profile.path())?;
    assert_eq!(c.ui.playback_gpu.as_deref(), Some("10de:2208@01:00.0"));
    assert!(c.ui.vulkan_video && c.ui.vulkan_renderer && c.ui.incognito);
    c.action("toggleDecode", Value::Null)?;
    assert_eq!(
        c.hardware_decode(),
        backend::DecodePath::windows(true).hwdec()
    );
    c.action("windowsVulkanVideo", json!(false))?;
    assert!(c.ui.vulkan_renderer);
    c.action("windowsVulkanRenderer", json!(false))?;
    assert!(!c.ui.vulkan_renderer);
    assert_eq!(c.hardware_decode(), openplayer_backend_mpv::AUTO_HWDEC);
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn high_precision_color_restores_on_attach_and_switches_without_reopening() -> Result<()> {
    let profile = tempfile::tempdir()?;
    {
        let mut c = test_controller(profile.path())?;
        assert!(!c.ui.high_precision_color);
        c.action("incognito", json!(true))?;
        let revision = c.settings_revision();
        c.action("highPrecisionColor", json!(true))?;
        assert!(c.ui.high_precision_color);
        assert_ne!(c.settings_revision(), revision);
    }

    let file = profile.path().join("color.y4m");
    let mut data = b"YUV4MPEG2 W16 H16 F5:1 Ip A1:1 C420jpeg\nFRAME\n".to_vec();
    data.extend([80; 384]);
    fs::write(&file, data)?;
    let mut c = Controller::with_storage(profile.path().into(), vec![file]);
    assert!(c.ui.high_precision_color && c.ui.incognito);
    let mpv = Arc::new(headless()?);
    // Match the fast default of the production worker before restoring settings.
    mpv.set_property("sws-fast", true)?;
    c.attach_playback_core(mpv.clone())?;
    assert!(!mpv.get_property::<bool>("sws-fast")?);
    let generation = c.media_generation();
    for enabled in [false, true, false] {
        c.action("highPrecisionColor", json!(enabled))?;
        assert_eq!(c.ui.high_precision_color, enabled);
        assert_eq!(mpv.get_property::<bool>("sws-fast")?, !enabled);
        assert_eq!(c.media_generation(), generation);
    }
    drop(c);
    assert!(!test_controller(profile.path())?.ui.high_precision_color);
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn native_loop_skips_streams_audio_and_unseekable_sources() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let mut c = test_controller(profile.path())?;
    let mpv = headless()?;
    c.action("loop", json!("one"))?;

    c.current = Some(Media::stream(PUBLIC_STREAM.into(), "Live".into()));
    assert!(!c.update_file_loop(&mpv, false)?);
    assert_eq!(c.file_loops, None);
    c.current = Some(Media::local("audio.wav".into()));
    c.ui.audio_only = true;
    assert!(!c.update_file_loop(&mpv, false)?);
    assert_eq!(c.file_loops, None);

    // No seekable file in this context. Remember that the controller owns EOF
    // until a new source is loaded, without modifying mpv's global options.
    c.current = Some(Media::local("video.y4m".into()));
    c.ui.audio_only = false;
    assert!(!c.update_file_loop(&mpv, false)?);
    assert_eq!(c.file_loops, Some(0));
    c.clear_media();
    assert_eq!(c.file_loops, None);
    Ok(())
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
#[test]
fn local_video_loops_without_polling_and_only_reports_automatic_wraps() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let file = profile.path().join("loop.y4m");
    let mut data = b"YUV4MPEG2 W16 H16 F30:1 Ip A1:1 C420jpeg\n".to_vec();
    for _ in 0..60 {
        data.extend_from_slice(b"FRAME\n");
        data.extend([80; 384]);
    }
    fs::write(&file, &data)?;
    let mut c = Controller::with_storage(profile.path().into(), vec![file]);
    c.action("loop", json!("one"))?;
    let mpv = Arc::new(headless()?);
    c.attach_playback_core(mpv.clone())?;
    let deadline = Instant::now() + Duration::from_secs(6);
    while !c.ui.advancing {
        c.refresh(Instant::now())?;
        anyhow::ensure!(Instant::now() < deadline, "media load timeout");
        std::thread::sleep(Duration::from_millis(5));
    }
    let remaining = || mpv.get_property::<i64>("remaining-file-loops");
    #[cfg(target_os = "linux")]
    if remaining().is_err() {
        assert_eq!(c.file_loops, Some(0));
        c.execute(PlaybackCommand::SeekTo(1.7))?;
        while !c.take_finished_episode() {
            c.refresh(Instant::now())?;
            anyhow::ensure!(
                Instant::now() < deadline,
                "missing fallback EOF notification"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        return Ok(());
    }
    let initial = remaining()?;
    assert!(initial > 0);
    c.execute(PlaybackCommand::SeekTo(0.))?;
    c.refresh(Instant::now())?;
    assert!(!c.take_finished_episode());
    c.execute(PlaybackCommand::SeekTo(1.7))?;
    while remaining()? == initial {
        anyhow::ensure!(Instant::now() < deadline, "mpv did not loop autonomously");
        std::thread::sleep(Duration::from_millis(10));
    }
    while !c.take_finished_episode() {
        c.refresh(Instant::now())?;
        anyhow::ensure!(Instant::now() < deadline, "missing loop notification");
        std::thread::sleep(Duration::from_millis(5));
    }
    // The remaining-loop counter and the resumed clock are sampled on
    // separate mpv requests. Check every poll for a duplicate notification
    // while waiting for the clock to advance again within this same pass.
    let after_wrap = remaining()?;
    assert_eq!(after_wrap, initial - 1);
    loop {
        c.refresh(Instant::now())?;
        assert!(!c.take_finished_episode(), "duplicate loop notification");
        assert!(!c.session.seeking(), "stale manual seek after loop");
        assert_eq!(remaining()?, after_wrap, "playback skipped a loop");
        if c.ui.playing && c.ui.advancing {
            break;
        }
        anyhow::ensure!(
            Instant::now() < deadline,
            "playback did not resume after loop"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    c.action("loop", json!("all"))?;
    c.refresh(Instant::now())?;
    assert!(remaining()? > 0);
    let second = profile.path().join("next.y4m");
    fs::write(&second, data)?;
    c.open_ordered(vec![second.to_string_lossy().into_owned()], true)?;
    c.refresh(Instant::now())?;
    assert_eq!(remaining()?, 0);
    c.action("loop", json!("one"))?;
    c.refresh(Instant::now())?;
    assert!(remaining()? > 0);
    c.action("loop", json!("off"))?;
    c.refresh(Instant::now())?;
    assert_eq!(remaining()?, 0);
    Ok(())
}

#[test]
fn rapid_arrow_seeks_accumulate_and_settle_only_on_the_current_timeline() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let video = profile.path().join("arrows.y4m");
    let mut data = b"YUV4MPEG2 W16 H16 F5:1 Ip A1:1 C420jpeg\n".to_vec();
    for _ in 0..150 {
        data.extend_from_slice(b"FRAME\n");
        data.extend([80; 384]);
    }
    fs::write(&video, data)?;
    let mut c = Controller::with_storage(profile.path().into(), vec![video]);
    let mpv = Arc::new(headless()?);
    c.attach_playback_core(mpv.clone())?;
    let deadline = Instant::now() + Duration::from_secs(5);
    while !c.ui.loaded || c.ui.duration <= 0. {
        c.refresh(Instant::now())?;
        anyhow::ensure!(Instant::now() < deadline, "media load timeout");
        std::thread::sleep(Duration::from_millis(5));
    }
    c.execute(PlaybackCommand::SetPaused(true))?;
    let at = Instant::now();
    let start = c.ui.position;
    assert!(!c.key_seek(5., at)?);
    assert_eq!(c.ui.position, start + 5.);
    assert!(c.key_seek(5., at + Duration::from_millis(40))?);
    c.ui.position = 8.; // Simulate a preview frame before the target.
    assert!(c.key_seek(5., at + Duration::from_millis(80))?);
    assert!((c.ui.position - start - 15.).abs() < 0.001);
    assert!(c.key_seek(-5., at + Duration::from_millis(120))?);
    c.finish_key_seek()?;
    assert!((c.ui.position - start - 10.).abs() < 0.001);
    assert!(mpv.get_property::<bool>("pause")?);
    let later = at + Duration::from_secs(1);
    assert!(!c.key_seek(5., later)?);
    assert!(c.key_seek(5., later + Duration::from_millis(40))?);
    c.execute(PlaybackCommand::SeekTo(3.))?;
    c.finish_key_seek()?;
    assert_eq!(c.ui.position, 3.);
    assert!(!c.key_seek(5., later)?);
    assert!(c.key_seek(5., later + Duration::from_millis(40))?);
    c.execute(PlaybackCommand::Stop)?;
    c.finish_key_seek()?;
    assert!(c.key_seek.is_none());
    assert_eq!(c.ui.position, 0.);
    Ok(())
}

#[test]
fn headless_session_switches_seeks_stops_and_reopens() -> Result<()> {
    fn attach(controller: &mut Controller) -> Result<()> {
        let mpv = headless()?;
        controller.attach_playback_core(Arc::new(mpv))
    }
    fn wait_until(controller: &mut Controller, ready: impl Fn(&Controller) -> bool) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            controller.refresh(Instant::now())?;
            if ready(controller) {
                return Ok(());
            }
            anyhow::ensure!(
                Instant::now() < deadline,
                "Playback timed out at index {:?}, loaded={}, playing={}, advancing={}, time={}/{}, EOF={}, error={:?}",
                controller.ui.queue_index,
                controller.ui.loaded,
                controller.ui.playing,
                controller.ui.advancing,
                controller.ui.position,
                controller.ui.duration,
                controller.session.ended(),
                controller.ui.error
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    let profile = tempfile::tempdir()?;
    let mut data = b"YUV4MPEG2 W16 H16 F5:1 Ip A1:1 C420jpeg\n".to_vec();
    for _ in 0..50 {
        data.extend_from_slice(b"FRAME\n");
        data.extend([80; 384]);
    }
    let a = profile.path().join("a.y4m");
    let b = profile.path().join("b.y4m");
    fs::write(&a, &data)?;
    fs::write(&b, data)?;
    let mut controller = Controller::with_storage(profile.path().into(), vec![a, b.clone()]);
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    {
        let network_core = Arc::new(backend::create_player()?);
        assert!(
            controller
                .attach_playback_core(network_core.clone())
                .is_err()
        );
        assert!(network_core.get_property::<String>("path").is_err());
        assert!(controller.needs_local_worker());
    }
    attach(&mut controller)?;
    #[cfg(windows)]
    assert!(controller.replacing_playing_file().is_none());
    wait_until(&mut controller, |c| c.ui.loaded && c.ui.duration > 0.)?;
    let before = controller.snapshot();
    assert!(!before.tracks.is_empty());
    assert!(Arc::ptr_eq(&before.tracks, &controller.snapshot().tracks));
    controller.execute(PlaybackCommand::SeekTo(4.))?;
    controller.execute(PlaybackCommand::Next)?;
    controller.execute(PlaybackCommand::Previous)?;
    controller.execute(PlaybackCommand::Select(1))?;
    wait_until(&mut controller, |c| c.ui.loaded && c.ui.position > 0.)?;
    assert!(!controller.session.seeking());
    assert_eq!(controller.ui.queue_index, Some(1));
    let path = controller
        .mpv
        .as_ref()
        .unwrap()
        .get_property::<String>("path")?;
    assert!(media::same_local_path(Path::new(&path), &b));
    controller.execute(PlaybackCommand::TogglePlayback)?;
    wait_until(&mut controller, |c| !c.ui.playing)?;
    #[cfg(unix)]
    {
        let session = controller
            .restart_snapshot()
            .context("missing local session")?;
        // Match the real handoff before the new controller opens the same profile.
        controller.flush_for_restart();
        let mut restored = test_controller(profile.path())?;
        restored.resume_after_restart(session)?;
        attach(&mut restored)?;
        assert!(
            restored
                .mpv
                .as_ref()
                .unwrap()
                .get_property::<bool>("pause")?
        );
        wait_until(&mut restored, |c| c.ui.loaded)?;
        assert!(!restored.ui.playing);
        assert_eq!(restored.ui.queue_index, Some(1));
    }
    let paused_at = controller.ui.position;
    controller.execute(PlaybackCommand::FrameForward)?;
    wait_until(&mut controller, |c| {
        !c.ui.playing && c.ui.position > paused_at
    })?;
    controller.execute(PlaybackCommand::TogglePlayback)?;
    wait_until(&mut controller, |c| c.ui.advancing)?;
    controller.action("loop", json!("all"))?;
    controller.execute(PlaybackCommand::SeekTo(9.6))?;
    wait_until(&mut controller, |c| {
        c.ui.loaded && c.ui.queue_index == Some(0) && c.ui.advancing
    })?;
    controller.action("loop", json!("off"))?;
    controller.execute(PlaybackCommand::Previous)?;
    assert_eq!(controller.ui.queue_index, Some(0));
    controller.execute(PlaybackCommand::Next)?;
    wait_until(&mut controller, |c| {
        c.ui.loaded && c.ui.queue_index == Some(1)
    })?;
    controller.execute(PlaybackCommand::Stop)?;
    assert!(controller.should_release_playback_core());
    controller.detach_playback_core();
    assert!(controller.snapshot().media.is_none());
    controller.execute(PlaybackCommand::Restart)?;
    attach(&mut controller)?;
    #[cfg(windows)]
    assert!(controller.replacing_playing_file().is_none());
    wait_until(&mut controller, |c| c.ui.loaded && c.ui.advancing)?;
    assert_eq!(controller.ui.queue_index, Some(1));
    #[cfg(windows)]
    {
        controller.execute(PlaybackCommand::Previous)?;
        assert!(controller.replacing_playing_file().is_some());
        wait_until(&mut controller, |c| c.ui.loaded && c.ui.advancing)?;
        assert!(controller.replacing_playing_file().is_none());
        controller.execute(PlaybackCommand::SetPaused(true))?;
        wait_until(&mut controller, |c| !c.ui.playing)?;
        controller.execute(PlaybackCommand::Next)?;
        assert!(controller.replacing_playing_file().is_none());
        wait_until(&mut controller, |c| c.ui.loaded && c.ui.advancing)?;
    }
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    {
        // A decoder exit must keep the host and its queue intact, and must
        // never retry the failed input on the in-process network backend.
        controller.execute(PlaybackCommand::Stop)?;
        controller.detach_playback_core();
        controller.execute(PlaybackCommand::Restart)?;
        let (mpv, child) = crate::player::isolation::playback::headless_worker()?;
        controller.attach_playback_core(Arc::new(mpv))?;
        wait_until(&mut controller, |c| c.ui.loaded)?;
        child.process.terminate();
        assert!(child.process.exit_status(true)?.is_some());
        controller.poll();
        let message = crate::player::locale::label(&controller.ui.language, "media.workerStopped");
        assert!(!message.is_empty());
        assert_eq!(controller.ui.error.as_deref(), Some(message));
        assert!(controller.should_release_playback_core());
        controller.detach_playback_core();
        assert!(!controller.awaiting_playback_core());
        controller.execute(PlaybackCommand::Restart)?;
        assert!(controller.needs_local_worker());
        attach(&mut controller)?;
        wait_until(&mut controller, |c| c.ui.loaded && c.ui.advancing)?;
        assert!(controller.mpv.as_ref().unwrap().isolated());
        assert_eq!(controller.ui.queue_index, Some(1));
    }
    Ok(())
}

#[cfg(windows)]
#[test]
fn frame_generation_resolution_defaults_to_original_and_survives_restart() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let mut controller = test_controller(profile.path())?;
    assert_eq!(
        controller.frame_generation_resolution(),
        FrameGenerationResolution::Original
    );

    controller.set_frame_generation_resolution(FrameGenerationResolution::P1080);
    drop(controller);

    let restored = Controller::with_storage(profile.path().to_owned(), Vec::new());
    assert_eq!(
        restored.frame_generation_resolution(),
        FrameGenerationResolution::P1080
    );
    Ok(())
}

#[test]
fn plugin_playback_control_preferences_survive_restart_independently() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let mut controller = test_controller(profile.path())?;
    let hidden = "dev.openplayer.xefg";
    let shown = "dev.openplayer.capture.tools";
    assert!(controller.plugin_playback_control_visible(hidden, true));
    assert!(!controller.plugin_playback_control_visible(shown, false));

    controller.set_plugin_playback_control_visible(hidden, false);
    controller.set_plugin_playback_control_visible(shown, true);
    drop(controller);

    let restored = Controller::with_storage(profile.path().to_owned(), Vec::new());
    assert!(!restored.plugin_playback_control_visible(hidden, true));
    assert!(restored.plugin_playback_control_visible(shown, false));
    assert!(restored.plugin_enabled(hidden, true));
    assert!(!restored.plugin_enabled(shown, false));
    Ok(())
}

#[test]
fn playback_bar_reset_restores_native_and_plugin_defaults_across_restarts() -> Result<()> {
    use crate::player::toolbar::NativePlaybackControl;

    let profile = tempfile::tempdir()?;
    let mut controller = test_controller(profile.path())?;
    let control = NativePlaybackControl::Tracks;
    let plugin = "dev.openplayer.capture.tools";
    assert!(controller.native_playback_control_visible(control));

    controller.action("toggleNativePlaybackControl", json!(control.action()))?;
    controller.set_plugin_playback_control_visible(plugin, false);
    controller.set_plugin_enabled(plugin, false);
    drop(controller);

    let mut restored = Controller::with_storage(profile.path().to_owned(), Vec::new());
    assert!(!restored.native_playback_control_visible(control));
    assert!(!restored.plugin_playback_control_visible(plugin, true));
    restored.action("resetPlaybackBar", Value::Null)?;
    drop(restored);

    let restored = Controller::with_storage(profile.path().to_owned(), Vec::new());
    assert!(restored.native_playback_control_visible(control));
    assert!(restored.plugin_playback_control_visible(plugin, true));
    assert!(!restored.plugin_enabled(plugin, true));
    Ok(())
}

#[test]
fn native_capture_and_typography_preferences_survive_restart() -> Result<()> {
    use openplayer_plugin_sdk::{
        ImageFormat, RecordingAcceleration, RecordingCodec, RecordingEncoding, RecordingFormat,
        SubtitleStyleSetting,
    };

    let profile = tempfile::tempdir()?;
    let mut controller = test_controller(profile.path())?;
    let directory = profile.path().join("captures");
    let mut options = controller.capture_options().clone();
    assert_eq!(options.image_format, ImageFormat::Png);
    assert_eq!(options.recording_format, RecordingFormat::Mkv);
    assert_eq!(options.encoding, RecordingEncoding::default());
    assert!(options.directory.is_none());
    options.image_format = ImageFormat::Webp;
    options.recording_format = RecordingFormat::Mp4;
    options.encoding = RecordingEncoding {
        codec: RecordingCodec::Hevc,
        acceleration: RecordingAcceleration::Hardware,
    };
    options.directory = Some(directory.clone());
    options.reveal = true;
    controller.set_capture_options(options)?;
    controller.set_subtitle_style(SubtitleStyleSetting::FontSize { value: 56. })?;
    controller.set_subtitle_style(SubtitleStyleSetting::AssOverride { value: true })?;
    drop(controller);

    let mut controller = Controller::with_storage(profile.path().to_owned(), Vec::new());
    let restored = controller.capture_options();
    assert_eq!(restored.output_directory()?, directory);
    assert_eq!(restored.image_format, ImageFormat::Webp);
    assert_eq!(restored.recording_format, RecordingFormat::Mp4);
    assert_eq!(restored.encoding.codec, RecordingCodec::Hevc);
    assert_eq!(
        restored.encoding.acceleration,
        RecordingAcceleration::Hardware
    );
    assert!(restored.reveal);
    assert_eq!(controller.subtitle_style().font_size, 56.);
    let mut expected = SubtitleStyle::default();
    expected.set(SubtitleStyleSetting::FontSize { value: 56. })?;
    assert_eq!(controller.subtitle_style(), &expected);
    controller.reset_subtitle_style()?;
    drop(controller);

    let controller = Controller::with_storage(profile.path().to_owned(), Vec::new());
    assert_eq!(controller.subtitle_style(), &SubtitleStyle::default());
    Ok(())
}

#[cfg(windows)]
#[test]
fn each_effect_restores_its_own_physical_gpu() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let mut controller = test_controller(profile.path())?;
    controller.set_compute_gpu(VideoEffect::NeuralRendering, Some(ComputeGpuId([7; 16])));
    controller.set_compute_gpu(VideoEffect::FrameGeneration, Some(ComputeGpuId([1; 16])));
    drop(controller);

    let mut restored = Controller::with_storage(profile.path().to_owned(), Vec::new());
    assert_eq!(
        restored.compute_gpus().neural_rendering,
        Some(ComputeGpuId([7; 16]))
    );
    assert_eq!(
        restored.compute_gpus().frame_generation,
        Some(ComputeGpuId([1; 16]))
    );
    restored.set_compute_gpu(VideoEffect::FrameGeneration, None);
    drop(restored);
    let restored = Controller::with_storage(profile.path().to_owned(), Vec::new());
    assert_eq!(
        restored.compute_gpus().neural_rendering,
        Some(ComputeGpuId([7; 16]))
    );
    assert_eq!(restored.compute_gpus().frame_generation, None);
    Ok(())
}

#[cfg(windows)]
#[test]
fn neural_rendering_parameters_are_clamped_and_restored() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let mut controller = test_controller(profile.path())?;
    assert_eq!(controller.neural_rendering_parameters().strength, 75);
    assert_eq!(controller.neural_rendering_parameters().detail, 100);

    controller.set_neural_rendering_parameters(NeuralRenderingParameters {
        strength: 120,
        detail: 48,
        tone: 72,
        skin_detail: 65,
        skin_mask: true,
        style: crate::player::video::NeuralRenderingStyle::Cinema,
        max_fps: 24,
    });
    drop(controller);

    let restored = Controller::with_storage(profile.path().to_owned(), Vec::new());
    assert_eq!(restored.neural_rendering_parameters().strength, 100);
    assert_eq!(restored.neural_rendering_parameters().detail, 48);
    assert_eq!(restored.neural_rendering_parameters().tone, 72);
    assert_eq!(restored.neural_rendering_parameters().skin_detail, 65);
    assert!(restored.neural_rendering_parameters().skin_mask);
    assert_eq!(
        restored.neural_rendering_parameters().style,
        crate::player::video::NeuralRenderingStyle::Cinema
    );
    assert_eq!(restored.neural_rendering_parameters().max_fps, 24);
    let legacy: NeuralRenderingParameters = serde_json::from_str(r#"{"strength":80,"detail":52}"#)?;
    assert_eq!(
        legacy,
        NeuralRenderingParameters {
            strength: 80,
            detail: 52,
            ..NeuralRenderingParameters::default()
        }
    );
    Ok(())
}

#[test]
fn incognito_keeps_saved_history_visible_and_skips_new_streams() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let directory = profile.path();
    let file = directory.join("previous.mp4");
    fs::write(&file, [])?;
    let mut controller = test_controller(directory)?;
    controller.execute(PlaybackCommand::Open(vec![
        file.to_string_lossy().into_owned(),
    ]))?;
    controller.ui.loaded = true;
    controller.ui.position = 20.;
    controller.ui.duration = 100.;
    controller.action("stopPlayback", Value::Null)?;
    controller.action("submitStream", json!(PUBLIC_STREAM))?;
    assert!(controller.playlist_path(false, 0).is_none());
    assert_eq!(controller.playlist_path(true, 0), Some(file.as_path()));
    controller.action("stopPlayback", Value::Null)?;

    controller.action("openNetworkStream", Value::Null)?;
    assert_eq!(controller.ui.history[0].name, "previous.mp4");
    assert_eq!(controller.ui.stream.as_ref().unwrap().history.len(), 1);
    controller.action("incognito", json!(true))?;
    assert_eq!(controller.snapshot().history[0].position, 20.);
    assert_eq!(controller.ui.stream.as_ref().unwrap().history.len(), 1);
    controller.action("historyItem", json!(0))?;
    assert_eq!(controller.current.as_ref().unwrap().name, "previous.mp4");
    assert_eq!(controller.pending_resume, Some(0.));
    controller.action("streamHistoryItem", json!(0))?;
    assert_eq!(controller.current.as_ref().unwrap().source, PUBLIC_STREAM);
    controller.action("submitStream", json!(PRIVATE_STREAM))?;
    drop(controller);

    let mut controller = Controller::with_storage(directory.to_owned(), Vec::new());
    assert!(controller.ui.incognito);
    assert_eq!(controller.ui.history.len(), 1);
    assert_eq!(controller.ui.history[0].name, "previous.mp4");
    controller.action("openNetworkStream", Value::Null)?;
    assert_eq!(controller.ui.stream.as_ref().unwrap().history.len(), 1);
    assert_eq!(controller.stream_history[0].url, PUBLIC_STREAM);
    Ok(())
}

#[test]
fn leaving_incognito_does_not_record_the_current_playback() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let directory = profile.path();
    let public = directory.join("public.mp4");
    let private = directory.join("private.mp4");
    fs::write(&public, [])?;
    fs::write(&private, [])?;
    let mut controller = test_controller(directory)?;
    controller.execute(PlaybackCommand::Open(vec![
        public.to_string_lossy().into_owned(),
    ]))?;
    controller.ui.loaded = true;
    controller.ui.position = 20.;
    controller.ui.duration = 100.;
    controller.persist_history();

    controller.action("incognito", json!(true))?;
    controller.ui.position = 70.;
    controller.action("incognito", json!(false))?;
    controller.action("stopPlayback", Value::Null)?;
    assert_eq!(controller.ui.history[0].position, 20.);

    controller.action("incognito", json!(true))?;
    controller.execute(PlaybackCommand::Open(vec![
        public.to_string_lossy().into_owned(),
    ]))?;
    assert_eq!(controller.pending_resume, Some(0.));
    controller.execute(PlaybackCommand::Open(vec![
        private.to_string_lossy().into_owned(),
    ]))?;
    controller.ui.loaded = true;
    controller.ui.position = 60.;
    controller.ui.duration = 100.;
    controller.persist_history();
    assert_eq!(controller.ui.history.len(), 1);
    controller.action("incognito", json!(false))?;
    drop(controller);

    let mut controller = Controller::with_storage(directory.to_owned(), Vec::new());
    assert_eq!(controller.ui.history.len(), 1);
    assert_eq!(controller.ui.history[0].position, 20.);
    controller.execute(PlaybackCommand::Open(vec![
        public.to_string_lossy().into_owned(),
    ]))?;
    controller.ui.loaded = true;
    controller.ui.position = 40.;
    controller.ui.duration = 100.;
    controller.action("stopPlayback", Value::Null)?;
    assert_eq!(controller.ui.history[0].position, 40.);
    Ok(())
}

#[test]
fn private_browser_restores_only_the_explicit_folder_across_restarts() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let folder = profile.path().join("用户选择");
    std::fs::create_dir(&folder)?;
    {
        let mut controller = test_controller(profile.path())?;
        controller.action("incognito", json!(true))?;
        controller.remember_media_directory(&folder);
        controller.remember_playback_directory(&profile.path().join("private media"));
        assert!(controller.browser_cache_directory().is_none());
    }
    let controller = test_controller(profile.path())?;
    assert!(controller.ui.incognito);
    assert_eq!(controller.media_browser_directory(), Some(folder));
    assert!(controller.history.is_empty());
    assert!(controller.browser_cache_directory().is_none());
    Ok(())
}

#[test]
fn private_playback_keeps_explicit_app_and_plugin_preferences() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let mut controller = test_controller(profile.path())?;
    controller.save_plugin_preference("one@digest", "saved".into());
    assert!(controller.plugin_preference("one@other").is_none());
    assert!(controller.plugin_preference("two@digest").is_none());
    controller.action("incognito", json!(true))?;
    controller.action("quietKeyboard", json!(true))?;
    assert!(controller.ui.timeline_preview);
    controller.action("timelinePreview", json!(false))?;
    controller.save_plugin_preference("one@digest", "chosen".into());
    controller.set_subtitle_style(SubtitleStyleSetting::LineSpacing { value: -3.4 })?;
    controller.save_plugin_preference("settings:demo", r#"{"family":"Microsoft YaHei"}"#.into());
    drop(controller);
    let controller = test_controller(profile.path())?;
    assert_eq!(
        controller.plugin_preference("one@digest").as_deref(),
        Some("chosen")
    );
    assert!(controller.ui.incognito && controller.ui.quiet_keyboard);
    assert!(!controller.ui.timeline_preview);
    assert_eq!(controller.subtitle_style.line_spacing, -3.4);
    assert_eq!(
        controller.plugin_preference("settings:demo").as_deref(),
        Some(r#"{"family":"Microsoft YaHei"}"#)
    );
    assert!(controller.plugin_preference("two@digest").is_none());
    Ok(())
}

#[cfg(windows)]
#[test]
fn picture_preferences_commit_and_reset() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let mut controller = test_controller(profile.path())?;
    let mut pic = controller.picture;
    pic.levels[1] = 23;
    pic.sdr_only = true;
    controller.adjust_picture(pic)?;
    drop(controller);
    let mut restored = test_controller(profile.path())?;
    assert_eq!(restored.picture, pic);
    restored.adjust_picture(Default::default())?;
    drop(restored);
    assert_eq!(test_controller(profile.path())?.picture, Default::default());
    Ok(())
}

#[test]
fn control_denies_stopped_private_queue_until_replacement() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut controller = test_controller(dir.path())?;
    controller.action("incognito", json!(true))?;
    controller.open_stream(PRIVATE_STREAM)?;
    let private = controller.media_generation();
    controller.execute(PlaybackCommand::Stop)?;
    controller.action("incognito", json!(false))?;
    assert!(controller.control_blocked());
    assert!(controller.queue_paths().is_empty());
    controller.open_stream(PUBLIC_STREAM)?;
    assert!(!controller.control_blocked());
    assert_ne!(private, controller.media_generation());
    Ok(())
}

#[test]
fn context_menu_is_compact_configurable_and_independent_of_playback_bar() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let mut c = test_controller(profile.path())?;
    let plugin = "plugin:example.inspector:inspect";
    let menu = |controller: &mut Controller| -> Result<Vec<String>> {
        controller.action("context", json!({"x":1,"y":2}))?;
        let items = &controller.ui.context.as_ref().unwrap().items;
        assert!(!items.first().unwrap().divider && !items.last().unwrap().divider);
        assert!(
            !items
                .windows(2)
                .any(|pair| pair[0].divider && pair[1].divider)
        );
        Ok(items
            .iter()
            .filter(|i| !i.divider)
            .map(|i| i.id.clone())
            .collect())
    };
    let defaults = menu(&mut c)?;
    assert_eq!(
        defaults,
        [
            "openMedia",
            "openNetworkStream",
            "togglePlaylist",
            "toggleFullscreen",
            "toggleAlwaysOnTop",
            "openSettings"
        ]
    );
    c.current = Some(Media::local("movie.mp4".to_owned()));
    c.ui.loaded = true;
    c.ui.video_aspect_ratio = Some(16. / 9.);
    assert_eq!(
        menu(&mut c)?,
        [
            "openMedia",
            "openNetworkStream",
            "togglePlaylist",
            "openFileLocation",
            "mediaProperties",
            "fitWindowToVideo",
            "toggleFullscreen",
            "toggleAlwaysOnTop",
            "openSettings"
        ]
    );
    c.current = None;
    c.ui.loaded = false;
    c.ui.video_aspect_ratio = None;
    c.ui.menu =
        super::super::menu::Preferences::restore(Some(r#"["togglePlaylist","toggleFullscreen"]"#));
    assert_eq!(menu(&mut c)?, defaults);
    assert!(!c.ui.menu.visible(plugin));
    for id in [
        "openMedia",
        "openNetworkStream",
        "openSettings",
        "togglePlayback",
        "togglePlaylist",
        "toggleFullscreen",
        plugin,
    ] {
        c.action("toggleMenuItem", json!(id))?;
    }
    c.ui.playing = true;
    assert_eq!(
        menu(&mut c)?,
        ["togglePlayback", "toggleAlwaysOnTop", "openSettings"]
    );
    assert_eq!(
        c.ui.context.as_ref().unwrap().items[0].icon.as_deref(),
        Some("pause")
    );
    drop(c);
    let mut restored = Controller::with_storage(profile.path().to_owned(), Vec::new());
    assert!(restored.ui.menu.visible(plugin));
    assert!(!restored.ui.menu.visible("togglePlaylist"));
    assert!(!restored.ui.menu.visible("toggleFullscreen"));
    assert!(restored.ui.menu.visible("togglePlayback"));
    restored.action("resetPlaybackBar", Value::Null)?;
    assert!(!restored.ui.menu.visible("openMedia"));
    restored.action("resetMenu", Value::Null)?;
    drop(restored);
    let mut restored = Controller::with_storage(profile.path().to_owned(), Vec::new());
    assert!(!restored.ui.menu.visible(plugin));
    assert_eq!(menu(&mut restored)?, defaults);
    Ok(())
}
