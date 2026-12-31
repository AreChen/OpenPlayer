//! Windows smoke test for the actual GPUI drag target and confirmation UI.
//! Run with apps/desktop/scripts/test-package-drop.py in a fresh profile.
use super::*;
use gpui::{
    AnyWindowHandle, ExternalPaths, FileDropEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, PlatformInput, Point, Styled, canvas,
};
use std::{collections::BTreeMap, rc::Weak};

type Position = Point<Pixels>;
type Painted = BTreeMap<&'static str, Weak<Bounds<Pixels>>>;
thread_local! {
    static PAINTED: RefCell<Painted> = const { RefCell::new(BTreeMap::new()) };
}

// GPUI keeps mouse listeners only for the rendered frame. Retaining the bounds
// there lets us detect an unmounted control without forcing a repaint, polling
// the view model or assuming a particular DPI, language or button position.
pub(in crate::player::player_view) fn marker(name: &'static str) -> impl gpui::IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let visible = Rc::new(bounds);
            PAINTED.with_borrow_mut(|map| map.insert(name, Rc::downgrade(&visible)));
            window.on_mouse_event(move |_: &MouseMoveEvent, _, _, _| {
                let _ = &visible;
            });
        },
    )
    .absolute()
    .inset_0()
}

fn center(name: &str) -> Option<Position> {
    PAINTED.with_borrow(|map| {
        let bounds = map.get(name)?.upgrade()?;
        (bounds.size.width > px(0.) && bounds.size.height > px(0.)).then(|| bounds.center())
    })
}

async fn wait(cx: &AsyncApp, ms: u64) {
    cx.background_executor()
        .timer(Duration::from_millis(ms))
        .await;
}

async fn visible(cx: &AsyncApp, name: &'static str, expected: bool) -> Result<()> {
    let start = Instant::now();
    while center(name).is_some() != expected {
        ensure!(
            start.elapsed() < Duration::from_secs(8),
            "timed out waiting for {name} visible={expected}"
        );
        wait(cx, 25).await;
    }
    Ok(())
}

fn dispatch(main: AnyWindowHandle, cx: &mut AsyncApp, event: PlatformInput) -> Result<()> {
    main.update(cx, |_, w, cx| {
        w.dispatch_event(event, cx);
    })
}

async fn click(main: AnyWindowHandle, cx: &mut AsyncApp, name: &'static str) -> Result<()> {
    visible(cx, name, true).await?;
    wait(cx, 250).await;
    let position = center(name).with_context(|| format!("{name} disappeared before click"))?;
    dispatch(
        main,
        cx,
        PlatformInput::MouseMove(MouseMoveEvent {
            position,
            pressed_button: None,
            modifiers: Default::default(),
        }),
    )?;
    let button = MouseButton::Left;
    dispatch(
        main,
        cx,
        PlatformInput::MouseDown(MouseDownEvent {
            button,
            position,
            modifiers: Default::default(),
            click_count: 1,
            first_mouse: false,
        }),
    )?;
    dispatch(
        main,
        cx,
        PlatformInput::MouseUp(MouseUpEvent {
            button,
            position,
            modifiers: Default::default(),
            click_count: 1,
        }),
    )?;
    visible(cx, name, false).await
}

fn enter(
    main: AnyWindowHandle,
    cx: &mut AsyncApp,
    position: Position,
    files: &[PathBuf],
) -> Result<()> {
    let paths = ExternalPaths(files.iter().cloned().collect());
    dispatch(
        main,
        cx,
        PlatformInput::FileDrop(FileDropEvent::Entered { position, paths }),
    )?;
    dispatch(
        main,
        cx,
        PlatformInput::FileDrop(FileDropEvent::Pending { position }),
    )
}

async fn drag(
    main: AnyWindowHandle,
    cx: &mut AsyncApp,
    position: Position,
    files: &[PathBuf],
    submit: bool,
) -> Result<()> {
    enter(main, cx, position, files)?;
    visible(cx, "hint", true).await?;
    ensure!(center("install").is_none(), "preview opened before drop");
    let event = if submit {
        FileDropEvent::Submit { position }
    } else {
        FileDropEvent::Exited
    };
    dispatch(main, cx, PlatformInput::FileDrop(event))?;
    visible(cx, "hint", false).await?;
    visible(cx, "install", submit).await
}

/// Run windows-effects.ps1 -Cases media-drop with a synthetic local video.
pub(super) async fn media(window: WindowHandle<PlayerView>, cx: &mut AsyncApp) -> Result<()> {
    let (main, position, generation, file) = window.update(cx, |v, w, _| {
        let size = w.viewport_size();
        (
            w.window_handle(),
            point(size.width / 2., size.height / 2.),
            v.controller.media_generation(),
            v.controller
                .plugin_local_video()
                .map(|(_, path)| PathBuf::from(path)),
        )
    })?;
    let file = file.context("no local video")?;
    let mut second =
        PathBuf::from(std::env::var_os("APPDATA").context("profile")?).join("drop target");
    second.set_extension(file.extension().context("missing video extension")?);
    std::fs::copy(&file, &second)?;
    // Only packages get an install hint. Leaving the player must discard
    // either kind of drag, even with no mouse-up inside the player.
    drag(
        main,
        cx,
        position,
        &[file.with_extension("opplugin")],
        false,
    )
    .await?;
    enter(main, cx, position, &[file])?;
    dispatch(main, cx, PlatformInput::FileDrop(FileDropEvent::Exited))?;
    ensure!(
        window.update(cx, |v, _, _| v.external_drag.is_none()
            && v.controller.media_generation() == generation)?,
        "cancelled drag kept stale paths or changed playback"
    );
    enter(main, cx, position, std::slice::from_ref(&second))?;
    let offset = std::env::var("OPENPLAYER_BENCH_DROP_OFFSET_MS")
        .ok()
        .map(|v| v.parse::<u64>())
        .transpose()?
        .unwrap_or_default();
    wait(cx, 300 + offset.min(1000)).await;
    ensure!(
        sample(window, cx)?.ready
            && center("hint").is_none()
            && window.update(cx, |v, _, _| v.controller.media_generation() == generation)?,
        "drag interrupted playback or showed the package hint"
    );
    let normal_open = std::env::var_os("OPENPLAYER_BENCH_OPEN_INSTEAD").is_some();
    let requested = Instant::now();
    if normal_open {
        dispatch(main, cx, PlatformInput::FileDrop(FileDropEvent::Exited))?;
        window.update(cx, |v, _, cx| {
            v.playback(
                openplayer_core::PlaybackCommand::Open(vec![second.to_string_lossy().into_owned()]),
                cx,
            )
        })?;
    } else {
        dispatch(
            main,
            cx,
            PlatformInput::FileDrop(FileDropEvent::Submit { position }),
        )?;
    }
    let start = Instant::now();
    loop {
        let state = sample(window, cx)?;
        let (current, changed) = window.update(cx, |v, _, _| {
            (
                v.controller.media_generation(),
                v.controller
                    .plugin_local_video()
                    .is_some_and(|(mpv, path)| {
                        mpv.isolated()
                            && std::path::Path::new(path).file_name() == second.file_name()
                    }),
            )
        })?;
        if current == generation + 1 && changed && state.ready && state.position > 0. {
            let elapsed = start.elapsed();
            wait(cx, 1000).await;
            let mpv = window
                .update(cx, |v, _, _| v.controller.plugin_media().map(|(m, _)| m))?
                .context("no media after drop")?;
            eprintln!(
                "CADENCE end media-drop {generation} -> {current} open={normal_open} offset={offset} dispatch={:?} advancing={elapsed:?} hw={:?} vo={} decoder={}",
                start.duration_since(requested),
                mpv.get_property::<String>("hwdec-current"),
                mpv.get_property::<i64>("frame-drop-count")?,
                mpv.get_property::<i64>("decoder-frame-drop-count")?
            );
            return Ok(());
        }
        ensure!(
            start.elapsed() < Duration::from_secs(5),
            "drop failed: generation {generation} -> {current}, changed={changed}, state={state:?}"
        );
        wait(cx, 40).await;
    }
}

async fn check_registry(
    window: WindowHandle<PlayerView>,
    cx: &mut AsyncApp,
    ids: &[&str],
    installed: bool,
) -> Result<()> {
    let root = window.update(cx, |view, _, _| view.controller.plugin_directory())?;
    let stored = cx
        .background_executor()
        .spawn(async move { crate::plugins::PluginRegistry::load(&root) })
        .await;
    ensure!(
        stored.diagnostics().is_empty(),
        "invalid installation: {:?}",
        stored.diagnostics()
    );
    window.update(cx, |view, _, _| {
        let registry = view
            .plugins
            .registry
            .as_ref()
            .context("missing plugin registry")?;
        for id in ids {
            ensure!(
                registry.plugin(id).is_some() == installed
                    && stored.plugin(id).is_some() == installed,
                "expected {id} installed={installed} on disk and in the running player"
            );
            if installed {
                ensure!(
                    view.is_plugin_enabled(registry, id) && view.is_plugin_enabled(&stored, id),
                    "installed {id} is disabled"
                );
            }
        }
        Ok(())
    })?
}

pub(super) async fn exercise(window: WindowHandle<PlayerView>, cx: &mut AsyncApp) -> Result<()> {
    let dir =
        PathBuf::from(std::env::var_os("OPENPLAYER_BENCH_PACKAGES").context("plugin fixtures")?);
    let (main, generation) = window.update(cx, |view, w, _| {
        (w.window_handle(), view.controller.media_generation())
    })?;
    let cases = [
        (
            None,
            [
                ("iptv", "dev.openplayer.iptv"),
                ("multi-stream-wall", "dev.openplayer.multi.stream.wall"),
            ],
        ),
        (
            Some("shortcuts"),
            [
                ("media-library", "dev.openplayer.media.library"),
                ("segment-export", "dev.openplayer.segment.export"),
            ],
        ),
    ];
    for (settings, packages) in cases {
        let files = packages.map(|(name, _)| dir.join(format!("{name}.opplugin")));
        ensure!(files.iter().all(|path| path.is_file()), "missing {files:?}");
        let ids = packages.map(|(_, id)| id);
        if let Some(section) = settings {
            command(window, cx, "settingsSection", json!(section))?;
            wait(cx, 500).await;
        }
        let pos = window.update(cx, |view, w, _| -> Result<_> {
            ensure!(view.ui.settings.as_deref() == settings, "wrong drop target");
            if settings.is_some() {
                let bounds = view.settings_scroll.bounds();
                ensure!(
                    bounds.size.width > px(0.) && bounds.size.height > px(0.),
                    "settings did not render"
                );
                Ok(bounds.center())
            } else {
                let size = w.viewport_size();
                Ok(point(size.width / 2., size.height / 2.))
            }
        })??;
        let before = sample(window, cx)?;
        ensure!(before.ready, "playback stopped before drop");
        check_registry(window, cx, &ids, false).await?;
        drag(main, cx, pos, &files, false).await?;
        eprintln!("CADENCE package-drop settings={settings:?} hover and leave OK");
        drag(main, cx, pos, &files, true).await?;
        click(main, cx, "close").await?;
        visible(cx, "install", false).await?;
        check_registry(window, cx, &ids, false).await?;
        eprintln!("CADENCE package-drop settings={settings:?} preview cancelled");
        drag(main, cx, pos, &files, true).await?;
        check_registry(window, cx, &ids, false).await?;
        click(main, cx, "install").await?;
        click(main, cx, "dismiss").await?;
        check_registry(window, cx, &ids, true).await?;
        let after = sample(window, cx)?;
        ensure!(
            after.ready && after.position > before.position,
            "playback stalled: {before:?} → {after:?}"
        );
        ensure!(
            window.update(cx, |view, _, _| view.controller.media_generation()
                == generation
                && view.ui.queue.len() == 1
                && view.ui.settings.as_deref() == settings)?,
            "drop changed the queue, media or settings page"
        );
        eprintln!(
            "CADENCE package-drop settings={settings:?} installed and enabled {ids:?}, generation={generation}, position {:.2} → {:.2}",
            before.position, after.position
        );
    }
    eprintln!("CADENCE end package-drop");
    Ok(())
}
