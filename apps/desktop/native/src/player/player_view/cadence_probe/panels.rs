//! Native GPUI mouse and keyboard routing in the Windows media-drop smoke run.
use super::*;
use gpui::{
    KeyDownEvent, KeyUpEvent, Keystroke, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    PlatformInput,
};

async fn settle(cx: &AsyncApp) {
    cx.background_executor()
        .timer(Duration::from_millis(210))
        .await;
}

pub(super) async fn exercise(window: WindowHandle<PlayerView>, cx: &mut AsyncApp) -> Result<()> {
    let main = window.update(cx, |v, w, cx| {
        v.focus.focus(w, cx);
        w.window_handle()
    })?;
    let click = |cx: &mut AsyncApp, inside: bool| {
        main.update(cx, |_, w, cx| {
            let size = w.viewport_size();
            let x = if inside {
                size.width - px(32.)
            } else {
                size.width / 2.
            };
            let position = point(x, size.height / 2.);
            let button = MouseButton::Left;
            w.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position,
                    pressed_button: None,
                    modifiers: Default::default(),
                }),
                cx,
            );
            w.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    button,
                    position,
                    modifiers: Default::default(),
                    click_count: 1,
                    first_mouse: false,
                }),
                cx,
            );
            w.dispatch_event(
                PlatformInput::MouseUp(MouseUpEvent {
                    button,
                    position,
                    modifiers: Default::default(),
                    click_count: 1,
                }),
                cx,
            );
        })
    };
    let escape = |cx: &mut AsyncApp, is_held| {
        main.update(cx, |_, w, cx| {
            let keystroke = Keystroke::parse("escape").unwrap();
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
    for action in [
        "toggleSpeed",
        "toggleTracks",
        "toggleLoop",
        "togglePlaylist",
    ] {
        command(window, cx, action, Value::Null)?;
        settle(cx).await;
        if action == "togglePlaylist" {
            click(cx, true)?;
        }
        ensure!(
            window.update(cx, |v, _, _| v.ui.panel.is_some() || v.ui.playlist)?,
            "{action} failed to stay open"
        );
        click(cx, false)?;
        ensure!(
            window.update(cx, |v, _, _| v.ui.panel.is_none()
                && !v.ui.playlist
                && v.stage_press.is_none()
                && v.single_click.is_none()
                && v.last_stage_click.is_none())?,
            "{action} leaked a stage click or failed to dismiss"
        );
    }
    command(window, cx, "togglePlaylist", Value::Null)?;
    command(window, cx, "togglePlaylistPin", Value::Null)?;
    command(window, cx, "toggleLoop", Value::Null)?;
    settle(cx).await;
    click(cx, false)?;
    ensure!(
        window.update(cx, |v, _, _| v.ui.playlist
            && v.playlist_ui.pinned
            && v.ui.panel.is_none())?,
        "pinned list did not survive a click outside the loop menu"
    );
    window.update(cx, |v, w, cx| v.create_saved_probe(w, cx))?;
    settle(cx).await;
    click(cx, false)?;
    ensure!(
        window.update(cx, |v, w, _| v.ui.playlist
            && v.playlist_ui.pinned
            && !v.saved_picker_open()
            && v.focus.is_focused(w)
            && v.stage_press.is_none()
            && v.single_click.is_none())?,
        "playlist name entry swallowed keyboard focus or leaked a click to the video"
    );
    window.update(cx, |v, w, cx| v.toggle_fullscreen(w, cx))?;
    settle(cx).await;
    command(window, cx, "toggleSpeed", Value::Null)?;
    settle(cx).await;
    escape(cx, false)?;
    escape(cx, true)?;
    ensure!(
        window.update(cx, |v, w, _| w.is_fullscreen()
            && v.ui.playlist
            && v.ui.panel.is_none())?,
        "escape skipped a layer"
    );
    escape(cx, false)?;
    ensure!(
        window.update(cx, |v, w, _| w.is_fullscreen()
            && !v.ui.playlist
            && !v.playlist_ui.pinned)?,
        "escape closed fullscreen instead of the playlist"
    );
    escape(cx, false)?;
    settle(cx).await;
    ensure!(
        window.update(cx, |_, w, _| !w.is_fullscreen())? && sample(window, cx)?.ready,
        "stage dismissal changed playback"
    );
    eprintln!("CADENCE panels: native, pin, click-through, Escape and fullscreen passed");
    window.update(cx, |v, _, cx| v.set_monitor(true, cx))?;
    command(window, cx, "transportOpacity", json!(0.05))?;
    command(window, cx, "panelOpacity", json!(0.6))?;
    command(window, cx, "monitorOpacity", json!(0.9))?;
    settle(cx).await;
    let alphas = |cx: &mut AsyncApp| {
        window.update(cx, |v, _, _| {
            (
                v.palette.transport.a,
                v.palette.playback_panel.a,
                v.monitor_background().a,
            )
        })
    };
    ensure!(
        alphas(cx)? == (0.05, 0.6, 0.9),
        "monitor opacity affected other controls"
    );
    command(window, cx, "transportOpacity", json!(0.))?;
    command(window, cx, "panelOpacity", json!(0.7))?;
    settle(cx).await;
    ensure!(
        alphas(cx)? == (0., 0.7, 0.9),
        "monitor inherited an unrelated opacity"
    );
    window.update(cx, |v, _, cx| v.set_monitor(false, cx))?;
    eprintln!("CADENCE monitor: opacity independent of panel and transparent transport passed");
    Ok(())
}

pub(super) async fn selection(window: WindowHandle<PlayerView>, cx: &mut AsyncApp) -> Result<()> {
    settle(cx).await;
    let main = window.update(cx, |v, w, cx| {
        v.focus.focus(w, cx);
        w.window_handle()
    })?;
    let state = |cx: &mut AsyncApp| window.update(cx, |v, _, _| v.playlist_ui.selection_probe());
    let (scroll, _, _) = state(cx)?;
    let key = |cx: &mut AsyncApp, key: &'static str| {
        main.update(cx, |_, w, cx| {
            let keystroke = Keystroke::parse(key).unwrap();
            w.dispatch_event(
                PlatformInput::KeyDown(KeyDownEvent {
                    keystroke: keystroke.clone(),
                    is_held: false,
                    prefer_character_input: false,
                }),
                cx,
            );
            w.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke }), cx);
        })
    };
    let click = |cx: &mut AsyncApp, i, button, modifiers| -> Result<()> {
        let position = scroll
            .bounds_for_item(i)
            .context("missing playlist row")?
            .center();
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
                    position,
                    button,
                    modifiers,
                    click_count: 1,
                    first_mouse: false,
                }),
                cx,
            );
            w.dispatch_event(
                PlatformInput::MouseUp(MouseUpEvent {
                    position,
                    button,
                    modifiers,
                    click_count: 1,
                }),
                cx,
            );
        })
    };
    click(
        cx,
        1,
        MouseButton::Left,
        gpui::Modifiers {
            control: true,
            ..Default::default()
        },
    )?;
    click(
        cx,
        3,
        MouseButton::Left,
        gpui::Modifiers {
            shift: true,
            ..Default::default()
        },
    )?;
    ensure!(state(cx)?.1 == 3, "wrong playlist range");
    click(cx, 2, MouseButton::Right, Default::default())?;
    let (_, count, menu) = state(cx)?;
    ensure!(count == 3 && menu, "right click lost selection");
    key(cx, "escape")?;
    ensure!(
        state(cx)?.1 == 3 && !state(cx)?.2,
        "menu dismissal cleared the selection"
    );
    let (ids, generation) = window.update(cx, |v, _, _| {
        (v.ui.queue_ids.clone(), v.controller.media_generation())
    })?;
    window.update(cx, |v, w, cx| v.create_saved_probe(w, cx))?;
    settle(cx).await;
    key(cx, "enter")?;
    ensure!(
        window.update(cx, |v, _, _| !v.saved_picker_open()
            && v.controller
                .named_queue
                .as_ref()
                .is_some_and(|q| q.title == "Weekend 周末")
            && v.controller.media_generation() == generation)?,
        "save changed playback or lost the name: {}",
        window.update(cx, |v, w, cx| v.saved_probe_summary(w, cx))?
    );
    let drag_to_front = |cx: &mut AsyncApp, row: usize| -> Result<()> {
        let position = scroll
            .bounds_for_item(row)
            .context("drag row missing")?
            .center();
        let mut target = scroll
            .bounds_for_item(0)
            .context("drag target missing")?
            .center();
        target.y -= px(10.);
        main.update(cx, |_, w, cx| {
            let button = MouseButton::Left;
            let modifiers = Default::default();
            let mouse = |position, pressed_button| {
                PlatformInput::MouseMove(MouseMoveEvent {
                    position,
                    pressed_button,
                    modifiers,
                })
            };
            w.dispatch_event(mouse(position, None), cx);
            w.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    position,
                    button,
                    modifiers,
                    click_count: 1,
                    first_mouse: false,
                }),
                cx,
            );
            w.dispatch_event(mouse(position - point(px(0.), px(9.)), Some(button)), cx);
            w.dispatch_event(mouse(target, Some(button)), cx);
            w.dispatch_event(
                PlatformInput::MouseUp(MouseUpEvent {
                    position: target,
                    button,
                    modifiers,
                    click_count: 1,
                }),
                cx,
            );
        })
    };
    settle(cx).await;
    drag_to_front(cx, 2)?;
    ensure!(
        state(cx)?.1 == 3
            && window.update(cx, |v, _, _| v.ui.queue_ids.as_ref()
                == [ids[1], ids[2], ids[3], ids[0]]
                && v.ui.queue_id() == Some(ids[0])
                && v.controller.media_generation() == generation)?,
        "dragging selected titles lost order or restarted playback"
    );
    window.update(cx, |v, w, cx| v.verify_saved_probe(w, cx))??;
    eprintln!("CADENCE saved playlist: name, uninterrupted playback, drag and update passed");
    if !window.update(cx, |v, _, _| v.playlist_ui.pinned)? {
        command(window, cx, "togglePlaylistPin", Value::Null)?;
    }
    settle(cx).await;
    click(cx, 2, MouseButton::Right, Default::default())?;
    settle(cx).await;
    ensure!(state(cx)?.2, "missing actions on a pinned list");
    main.update(cx, |_, w, cx| {
        let position = point(w.viewport_size().width / 2., w.viewport_size().height / 2.);
        w.dispatch_event(
            PlatformInput::MouseMove(MouseMoveEvent {
                position,
                pressed_button: None,
                modifiers: Default::default(),
            }),
            cx,
        );
        w.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                position,
                button: MouseButton::Left,
                modifiers: Default::default(),
                click_count: 1,
                first_mouse: false,
            }),
            cx,
        );
        w.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                position,
                button: MouseButton::Left,
                modifiers: Default::default(),
                click_count: 1,
            }),
            cx,
        );
    })?;
    ensure!(
        !state(cx)?.2
            && window.update(cx, |v, _, _| v.ui.playlist
                && v.playlist_ui.pinned
                && v.stage_press.is_none()
                && v.single_click.is_none()
                && v.last_stage_click.is_none())?,
        "pinned menu dismissal leaked through to the video"
    );
    key(cx, "escape")?;
    ensure!(state(cx)?.1 == 0, "escape kept selection");
    settle(cx).await;
    drag_to_front(cx, 3)?;
    ensure!(
        state(cx)?.1 == 1
            && window.update(cx, |v, _, _| v.ui.queue_ids == ids
                && v.controller.media_generation() == generation)?,
        "dragging the active title restarted playback or lost its selection"
    );
    settle(cx).await;
    click(
        cx,
        3,
        MouseButton::Left,
        gpui::Modifiers {
            control: true,
            ..Default::default()
        },
    )?;
    key(cx, "delete")?;
    ensure!(
        window.update(cx, |v, _, _| v.ui.queue_ids.as_ref() == [ids[1], ids[2]]
            && v.ui.queue_id() == Some(ids[1])
            && v.controller.media_generation() == generation + 1)?,
        "removing the playing selection did not switch to the first survivor"
    );
    let start = Instant::now();
    while !sample(window, cx)?.ready {
        ensure!(
            start.elapsed() < Duration::from_secs(5),
            "replacement did not play"
        );
        settle(cx).await;
    }
    key(cx, "ctrl-a")?;
    ensure!(state(cx)?.1 == 2, "playlist select-all failed");
    key(cx, "delete")?;
    eprintln!(
        "CADENCE playlist: modifiers, context, Esc, title drag, replacement, Ctrl+A and Delete passed"
    );
    Ok(())
}
