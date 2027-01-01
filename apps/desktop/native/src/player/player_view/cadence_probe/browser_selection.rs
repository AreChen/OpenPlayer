//! Exercise the real browser rows, checkboxes and context menu without
//! opening media or changing the playing queue.
use super::{package_drop::center, *};
use crate::player::player_view::quick_open::QuickOpenMode;
use gpui::{
    KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, PlatformInput, Point,
};

async fn wait_for_paint(cx: &AsyncApp, name: &str, visible: bool) -> Result<()> {
    let start = Instant::now();
    while center(name).is_some() != visible {
        ensure!(
            start.elapsed() < Duration::from_secs(4),
            "browser control {name} failed to reach visible={visible}"
        );
        cx.background_executor()
            .timer(Duration::from_millis(20))
            .await;
    }
    Ok(())
}

async fn painted(cx: &AsyncApp, name: &str) -> Result<Point<Pixels>> {
    wait_for_paint(cx, name, true).await?;
    center(name).with_context(|| format!("{name} disappeared before click"))
}

pub(super) async fn exercise(window: WindowHandle<PlayerView>, cx: &mut AsyncApp) -> Result<()> {
    let directory = tempfile::tempdir()?;
    let root = directory.path();
    let nested = root.join("folder");
    std::fs::create_dir(&nested)?;
    for i in 0..32 {
        std::fs::write(nested.join(format!("song-{i}.wav")), [])?;
    }
    std::fs::write(root.join("notes.txt"), [])?;
    let files = ["a.wav", "b.wav", "c.wav"].map(|name| root.join(name));
    for path in &files {
        std::fs::write(path, [])?;
    }
    let (main, previous, favorites, options) = window.update(cx, |v, w, cx| {
        let previous = v.controller.media_browser_directory();
        let favorites = v.controller.favorite_media().to_vec();
        let options = v.controller.media_browser_options();
        v.focus.focus(w, cx);
        v.show_quick_open(QuickOpenMode::Open, cx);
        v.quick_open.as_mut().unwrap().prepare_selection_probe(true);
        v.quick_open_directory(root.to_owned(), cx);
        (w.window_handle(), previous, favorites, options)
    })?;
    let reopen = |cx: &mut AsyncApp, mode, list, path: &std::path::Path| {
        window.update(cx, |v, w, cx| {
            v.close_quick_open(cx);
            v.focus.focus(w, cx);
            v.show_quick_open(mode, cx);
            v.quick_open.as_mut().unwrap().prepare_selection_probe(list);
            v.quick_open_directory(path.to_owned(), cx);
        })
    };
    let state = |cx: &mut AsyncApp| {
        window.update(cx, |v, _, _| v.quick_open.as_ref()?.probe_selection_state())
    };
    let wait = |cx: &AsyncApp, ms| cx.background_executor().timer(Duration::from_millis(ms));
    let start = Instant::now();
    while state(cx)?.is_none() {
        ensure!(
            start.elapsed() < Duration::from_secs(5),
            "browser rows missing"
        );
        wait(cx, 20).await;
    }
    wait(cx, 300).await;
    let (scroll, _) = state(cx)?.context("browser closed")?;
    let row = |index| scroll.bounds_for_item(index).unwrap();
    let selected = |cx: &mut AsyncApp, expected: &[usize]| -> Result<()> {
        let (_, indices) = state(cx)?.context("browser closed during selection")?;
        ensure!(
            indices == expected,
            "selected {indices:?}, expected {expected:?}"
        );
        Ok(())
    };
    let click = |cx: &mut AsyncApp, position, button, modifiers, click_count| {
        main.update(cx, |_, w, cx| {
            w.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position,
                    pressed_button: None,
                    modifiers,
                }),
                cx,
            );
            w.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    button,
                    position,
                    modifiers,
                    click_count,
                    first_mouse: false,
                }),
                cx,
            );
            w.dispatch_event(
                PlatformInput::MouseUp(MouseUpEvent {
                    button,
                    position,
                    modifiers,
                    click_count,
                }),
                cx,
            );
        })
    };
    let key = |cx: &mut AsyncApp, key: &'static str, is_held| {
        let keystroke = Keystroke::parse(key).unwrap();
        main.update(cx, |_, w, cx| {
            w.dispatch_event(
                PlatformInput::KeyDown(KeyDownEvent {
                    keystroke: keystroke.clone(),
                    is_held,
                    prefer_character_input: false,
                }),
                cx,
            );
            w.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke }), cx);
        })
    };
    let left = MouseButton::Left;
    let plain = Modifiers::default();
    let drag = |cx: &mut AsyncApp, start, end| {
        main.update(cx, |_, w, cx| {
            w.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position: start,
                    pressed_button: None,
                    modifiers: plain,
                }),
                cx,
            );
            w.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    button: left,
                    position: start,
                    modifiers: plain,
                    click_count: 1,
                    first_mouse: false,
                }),
                cx,
            );
            w.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position: end,
                    pressed_button: Some(left),
                    modifiers: plain,
                }),
                cx,
            );
        })
    };
    let release = |cx: &mut AsyncApp, end| {
        main.update(cx, |_, w, cx| {
            w.dispatch_event(
                PlatformInput::MouseUp(MouseUpEvent {
                    button: left,
                    position: end,
                    modifiers: plain,
                    click_count: 1,
                }),
                cx,
            );
        })
    };
    let first_file = painted(cx, "browser-list-file").await?;
    main.update(cx, |_, w, cx| {
        w.dispatch_event(
            PlatformInput::MouseMove(MouseMoveEvent {
                position: first_file,
                pressed_button: None,
                modifiers: plain,
            }),
            cx,
        );
    })?;
    wait(cx, 100).await;
    ensure!(
        center("browser-check").is_none(),
        "hover revealed checkboxes"
    );
    click(cx, first_file, left, plain, 1)?;
    selected(cx, &[1])?;
    wait_for_paint(cx, "browser-check", true).await?;
    key(cx, "escape", false)?;
    wait_for_paint(cx, "browser-check", false).await?;
    drag(
        cx,
        point(row(1).left() - px(8.), row(1).center().y),
        row(2).center(),
    )?;
    release(cx, row(2).center())?;
    selected(cx, &[1, 2])?;
    click(cx, row(1).center(), left, plain, 1)?;
    selected(cx, &[1])?;
    click(
        cx,
        row(3).center(),
        left,
        Modifiers {
            control: true,
            ..plain
        },
        1,
    )?;
    selected(cx, &[1, 3])?;
    click(
        cx,
        row(1).center(),
        left,
        Modifiers {
            shift: true,
            ..plain
        },
        1,
    )?;
    selected(cx, &[1, 2, 3])?;
    key(cx, "shift-down", false)?;
    selected(cx, &[2, 3])?;
    key(cx, "shift-down", true)?;
    selected(cx, &[3])?;
    key(cx, "escape", false)?;
    selected(cx, &[])?;
    key(cx, "ctrl-a", false)?;
    selected(cx, &[1, 2, 3])?;
    let check = painted(cx, "browser-check").await?;
    click(cx, check, left, plain, 1)?;
    selected(cx, &[1, 3])?;
    click(cx, check, left, plain, 2)?;
    selected(cx, &[1, 2, 3])?;
    for favorite in [true, false] {
        let menu = row(2).center();
        let label = if favorite {
            "media.quickOpen.favoriteMedia"
        } else {
            "media.quickOpen.unfavoriteMedia"
        };
        let started = Instant::now();
        click(cx, menu, MouseButton::Right, plain, 1)?;
        let action = window.update(cx, |v, _, _| v.probe_browser_favorite_action())?;
        ensure!(
            action == Some((files.len(), favorite)),
            "right click expected batch favorite={favorite}, got {action:?}"
        );
        selected(cx, &[1, 2, 3])?;
        let target = painted(cx, label).await?;
        eprintln!(
            "CADENCE {label} menu={menu:?} target={target:?} mounted={:?}",
            started.elapsed()
        );
        click(cx, target, left, plain, 1)?;
        let action = window.update(cx, |v, _, _| v.probe_browser_favorite_action())?;
        ensure!(
            action.is_none(),
            "favorite menu still active after clicking {label} at {target:?}"
        );
        let closed = Instant::now();
        wait_for_paint(cx, label, false).await?;
        eprintln!("CADENCE {label} removed={:?}", closed.elapsed());
        selected(cx, &[1, 2, 3])?;
        let mut expected = favorites.clone();
        if favorite {
            expected.extend(files.iter().cloned());
        }
        let actual = window.update(cx, |v, _, _| v.controller.favorite_media().to_vec())?;
        ensure!(
            actual == expected,
            "wrong browser favorites after batch favorite={favorite}: expected {expected:?}, got {actual:?}"
        );
    }
    key(cx, "escape", false)?;
    selected(cx, &[])?;
    key(cx, "ctrl-f", false)?;
    wait(cx, 150).await;
    key(cx, "ctrl-a", false)?;
    selected(cx, &[])?;

    reopen(cx, QuickOpenMode::Open, false, root)?;
    let grid_file = painted(cx, "browser-grid-file").await?;
    ensure!(
        center("browser-check").is_none(),
        "checkbox on unselected grid"
    );
    click(cx, grid_file, left, plain, 1)?;
    selected(cx, &[1])?;
    let grid_check = painted(cx, "browser-check").await?;
    click(cx, grid_check, left, plain, 1)?;
    selected(cx, &[1, 2])?;
    key(cx, "escape", false)?;
    wait_for_paint(cx, "browser-check", false).await?;

    let identity = |cx: &mut AsyncApp| {
        window.update(cx, |v, _, _| {
            (
                v.controller.media_generation(),
                v.ui.queue_id(),
                v.ui.queue.len(),
            )
        })
    };
    let before = identity(cx)?;
    let import_options = |cx: &mut AsyncApp| {
        window.update(cx, |v, _, _| {
            v.quick_open.as_ref()?.probe_import_options(root)
        })
    };
    for (list, label) in [(true, "browser-list-file"), (false, "browser-grid-file")] {
        reopen(cx, QuickOpenMode::AppendFolder, list, root)?;
        let file = painted(cx, label).await?;
        let recursive = import_options(cx)?.context("wrong initial import directory")?;
        for (button, count) in [(left, 1), (left, 2), (MouseButton::Right, 1)] {
            click(cx, file, button, plain, count)?;
            ensure!(
                import_options(cx)? == Some(recursive),
                "file click affected folder import"
            );
        }
        key(cx, "ctrl-a", false)?;
        key(cx, "shift-down", false)?;
        ensure!(
            import_options(cx)? == Some(recursive),
            "keys selected preview files"
        );
        ensure!(
            center("browser-check").is_none(),
            "checkbox on import preview"
        );
        for expected in [!recursive, recursive] {
            let toggle = painted(cx, "browser-recursive").await?;
            click(cx, toggle, left, plain, 1)?;
            ensure!(
                import_options(cx)? == Some(expected),
                "recursive import toggle failed"
            );
        }
        ensure!(
            identity(cx)? == before,
            "folder preview changed playback or queue"
        );
    }

    // Keep the left button down without sending more moves. Scrolling must
    // extend the original selection past the viewport, then stop on release.
    reopen(cx, QuickOpenMode::Open, true, &nested)?;
    wait_for_paint(cx, "browser-list-file", true).await?;
    wait(cx, 300).await;
    let (long, _) = state(cx)?.context("long browser list missing")?;
    let first = long.bounds_for_item(0).context("first song missing")?;
    let edge = point(first.center().x, long.bounds().bottom() - px(2.));
    drag(cx, point(first.left() - px(8.), first.center().y), edge)?;
    let (_, initial) = state(cx)?.context("initial marquee missing")?;
    let start = Instant::now();
    while long.offset().y > -first.size.height * 2. {
        ensure!(
            start.elapsed() < Duration::from_secs(4),
            "stationary edge marquee did not scroll"
        );
        wait(cx, 20).await;
    }
    release(cx, edge)?;
    let stopped = long.offset();
    let (_, extended) = state(cx)?.context("scrolled marquee missing")?;
    ensure!(
        extended.len() > initial.len() && extended.iter().copied().eq(0..extended.len()),
        "edge scroll lost the selection anchor or missed offscreen rows"
    );
    wait(cx, 120).await;
    ensure!(
        long.offset() == stopped,
        "edge scrolling continued after release"
    );
    selected(cx, &extended)?;

    // Use real cards and confirmation controls. Supply only the native
    // folder picker's result, so the unattended test never opens an OS dialog.
    let old = root.join("old");
    let broken = [
        old.join("c.wav"),
        old.join("offline.wav"),
        old.join("a.wav"),
    ];
    let repaired = [
        root.join("c.wav"),
        old.join("offline.wav"),
        root.join("a.wav"),
    ];
    window.update(cx, |v, _, cx| {
        v.controller.set_media_favorites(broken.to_vec(), true);
        v.probe_show_favorites(cx);
    })?;
    let saved =
        |cx: &mut AsyncApp| window.update(cx, |v, _, _| v.controller.favorite_media().to_vec());
    let expected = [favorites.clone(), broken.to_vec()].concat();
    for confirm in [false, true] {
        let unavailable = painted(cx, "browser-unavailable").await?;
        click(cx, unavailable, left, plain, 1)?;
        wait_for_paint(cx, "browser-repair", true).await?;
        window.update(cx, |v, _, cx| v.probe_match_favorites(root, cx))?;
        let target = painted(cx, "browser-repair-confirm").await?;
        ensure!(
            saved(cx)? == expected,
            "repair changed favorites before confirmation"
        );
        if confirm {
            click(cx, target, left, plain, 1)?;
        } else {
            key(cx, "escape", false)?;
        }
        wait_for_paint(cx, "browser-repair", false).await?;
        if !confirm {
            ensure!(saved(cx)? == expected, "cancel changed favorites");
        }
    }
    ensure!(
        saved(cx)? == [favorites.clone(), repaired.to_vec()].concat(),
        "favorite repair lost order or removed unmatched items"
    );
    ensure!(identity(cx)? == before, "repair changed playback or queue");
    window.update(cx, |v, _, cx| {
        v.controller.set_media_favorites(repaired.to_vec(), false);
        v.close_quick_open(cx);
        v.controller.set_media_browser_options(options);
        if let Some(directory) = previous {
            v.controller.remember_media_directory(&directory);
        }
    })?;
    eprintln!(
        "CADENCE browser marquee, edge scroll, list/grid checkboxes, ranges, repeat, favorites, repair, search focus and read-only folder preview passed"
    );
    Ok(())
}
