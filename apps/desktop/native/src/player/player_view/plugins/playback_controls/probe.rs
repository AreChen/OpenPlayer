//! Exercise real toolbar hit targets, without polling the window while the mouse is still.
use super::*;
use anyhow::{Context as _, Result, ensure};
use gpui::{
    AsyncApp, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput,
    WindowHandle, point,
};
use std::{cell::RefCell, collections::HashMap, time::Instant};

#[derive(Default)]
struct Trace {
    buttons: HashMap<String, gpui::Point<Pixels>>,
    content: Vec<(Instant, Frame)>,
}

thread_local! {
    static TRACE: RefCell<Option<Trace>> = const { RefCell::new(None) };
}

pub(super) fn track(button: Stateful<Div>, id: &str) -> Stateful<Div> {
    let id = id.to_string();
    button.child(
        gpui::canvas(
            |_, _, _| (),
            move |bounds, _, _, _| {
                TRACE.with_borrow_mut(|t| {
                    if let Some(t) = t {
                        t.buttons.insert(id, bounds.center());
                    }
                });
            },
        )
        .absolute()
        .inset_0(),
    )
}

pub(super) fn content(body: Div, motion: Frame) -> Div {
    body.child(
        gpui::canvas(
            |_, _, _| (),
            move |_, _, _, _| {
                TRACE.with_borrow_mut(|t| {
                    if let Some(t) = t {
                        t.content.push((Instant::now(), motion));
                    }
                });
            },
        )
        .absolute()
        .inset_0(),
    )
}

pub(in crate::player::player_view) async fn probe_panel_open(
    window: WindowHandle<PlayerView>,
    cx: &mut AsyncApp,
) -> Result<()> {
    const IDS: [&str; 3] = [
        "dev.openplayer.lsfg4",
        "dev.openplayer.dlssnr",
        "dev.openplayer.ai.subtitles",
    ];
    let wait = |cx: &AsyncApp, ms| cx.background_executor().timer(Duration::from_millis(ms));
    let main = window.update(cx, |_, w, _| w.window_handle())?;
    let hover = |cx: &mut AsyncApp, position| {
        main.update(cx, |_, w, cx| {
            w.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position,
                    ..Default::default()
                }),
                cx,
            );
        })
    };
    let center = point(px(512.), px(300.));
    hover(cx, center)?;
    let start = Instant::now();
    while !window.update(cx, |v, _, _| {
        v.plugins.registry.is_some() && !v.plugins.busy
    })? {
        ensure!(
            start.elapsed() < Duration::from_secs(10),
            "plugin discovery timed out"
        );
        wait(cx, 50).await;
    }
    TRACE.replace(Some(Trace::default()));
    let playing = window.update(cx, |v, _, cx| {
        v.send("controlsIdle", json!(0), cx);
        for id in IDS.into_iter().chain(["dev.openplayer.xefg"]) {
            v.toggle_plugin(id, cx);
        }
        v.ui.advancing
    })?;
    for round in 0..3 {
        if playing && round == 1 {
            window.update(cx, |v, _, cx| v.send("togglePlayback", Value::Null, cx))?;
        }
        // Let the toolbar and any notifications from initialization settle.
        wait(cx, 680).await;
        for id in IDS {
            let position = TRACE
                .with_borrow(|t| t.as_ref()?.buttons.get(id).copied())
                .with_context(|| format!("missing toolbar button for {id}"))?;
            hover(cx, position)?;
            wait(cx, 240).await;
            for open in [true, false] {
                let button = MouseButton::Left;
                main.update(cx, |_, w, cx| {
                    w.dispatch_event(
                        PlatformInput::MouseDown(MouseDownEvent {
                            button,
                            position,
                            click_count: 1,
                            modifiers: Default::default(),
                            first_mouse: false,
                        }),
                        cx,
                    );
                })?;
                wait(cx, 40).await;
                TRACE.with_borrow_mut(|t| t.as_mut().unwrap().content.clear());
                let start = Instant::now();
                main.update(cx, |_, w, cx| {
                    w.dispatch_event(
                        PlatformInput::MouseUp(MouseUpEvent {
                            button,
                            position,
                            click_count: 1,
                            modifiers: Default::default(),
                        }),
                        cx,
                    );
                })?;
                let sent = start.elapsed();
                let (immediate, reduced, advancing) = window.update(cx, |v, _, cx| {
                    let applied = if open {
                        matches!(&v.plugins.playback_control_popup,
                            Some(PlaybackControlPopup::Plugin { id: opened, .. }) if opened == id
                        ) && !v.plugins.busy
                    } else {
                        !v.has_playback_control_popup()
                    };
                    (
                        applied,
                        v.reduced_motion || cx.reduce_motion(),
                        v.ui.advancing,
                    )
                })?;
                ensure!(immediate, "deferred click on {id}");
                ensure!(
                    advancing == (playing && round == 0),
                    "unexpected playback state"
                );
                // No mouse move, view updates, polling or explicit repaint until the
                // transition has had time to finish on its own.
                wait(cx, 420).await;
                let frames =
                    TRACE.with_borrow_mut(|t| std::mem::take(&mut t.as_mut().unwrap().content));
                let settled = window.update(cx, |v, _, _| {
                    v.plugins.playback_popup_entrance.mounted_key().is_some() == open
                        && (advancing || v.transport_tick.is_none())
                })?;
                let complete = frames
                    .iter()
                    .find(|(_, f)| !f.is_animating() && f.is_present() && f.target().alpha() == 1.);
                let first = frames.first().map(|(at, _)| at.duration_since(start));
                let full = complete.map(|(at, _)| at.duration_since(start));
                eprintln!(
                    "CADENCE panel {id} round={round} open={open} playing={advancing} reduced={reduced} sent={sent:?} first={first:?} full={full:?} paints={}",
                    frames.len()
                );
                ensure!(settled, "animation did not settle for {id}");
                if open {
                    ensure!(full.is_some(), "popup remained dim for {id}");
                } else if !reduced {
                    ensure!(
                        frames
                            .iter()
                            .any(|(_, f)| !f.is_present() && f.target().alpha() > 0.),
                        "empty exit for {id}"
                    );
                } else {
                    ensure!(frames.is_empty(), "reduced motion retained closing content");
                }
            }
            hover(cx, center)?;
        }
    }
    TRACE.replace(None);
    eprintln!("CADENCE end panel-open");
    Ok(())
}
