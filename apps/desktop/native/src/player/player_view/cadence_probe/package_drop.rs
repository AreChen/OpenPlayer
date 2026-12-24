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

async fn drag(
    main: AnyWindowHandle,
    cx: &mut AsyncApp,
    position: Position,
    files: &[PathBuf],
    submit: bool,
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
    )?;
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
