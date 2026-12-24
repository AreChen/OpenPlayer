//! Send wheel events to actual card bounds in an isolated Windows workspace.
use super::*;
use gpui::{
    Modifiers, MouseMoveEvent, PlatformInput, ScrollDelta, ScrollEvent, ScrollHandle, TouchPhase,
};
use openplayer_plugin_sdk::{Component, NativePage, PageItem, PageLayout, ViewResponse};

fn shelves(scope: &str) -> ViewResponse {
    let mut components = vec![Component::FormScope { id: scope.into() }];
    let cards = |row: &str, count| {
        (0..count)
            .map(|col| PageItem {
                id: format!("card-{row}-{col}"),
                title: format!("Item {col}"),
                detail: String::new(),
                image: None,
                page: Some(format!("detail-{row}-{col}")),
                progress: 0,
                badge: String::new(),
                play: None,
            })
            .collect()
    };
    components.extend((0..2).map(|row| Component::Shelf {
        id: format!("row-{row}"),
        title: format!("Shelf {row}"),
        landscape: row == 0,
        items: cards(&row.to_string(), 12),
    }));
    components.push(Component::Page {
        page: NativePage {
            page: "episodes".into(),
            title: "Episodes".into(),
            layout: PageLayout::List {},
            offset: 0,
            total: 30,
            items: cards("episode", 30),
        },
    });
    ViewResponse {
        components,
        ..Default::default()
    }
}

const BODY: usize = 0;
const WIDE: usize = 1;
const POSTERS: usize = 2;
const LIST: usize = 3;
type Handles = [ScrollHandle; 4];

fn offsets([body, first, second, list]: &Handles) -> [gpui::Pixels; 4] {
    [
        body.offset().y,
        first.offset().x,
        second.offset().x,
        list.offset().y,
    ]
}

async fn settle(cx: &AsyncApp) {
    cx.background_executor()
        .timer(Duration::from_millis(180))
        .await;
}

struct Probe {
    window: WindowHandle<PlayerView>,
    main: gpui::AnyWindowHandle,
    handles: Handles,
    volume: (f64, bool),
}

impl Probe {
    async fn wheel(
        &self,
        cx: &mut AsyncApp,
        row: usize,
        delta: ScrollDelta,
        shift: bool,
        moved: Option<usize>,
    ) -> Result<()> {
        let handles = &self.handles;
        let target = &handles[row];
        let before = offsets(handles);
        let position = target.bounds().center();
        ensure!(
            handles[0].bounds().contains(&position),
            "shelf is outside the viewport"
        );
        let modifiers = Modifiers {
            shift,
            ..Default::default()
        };
        self.main.update(cx, |_, w, cx| {
            w.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position,
                    pressed_button: None,
                    modifiers,
                }),
                cx,
            );
            w.dispatch_event(
                PlatformInput::Scroll(ScrollEvent {
                    position,
                    delta,
                    modifiers,
                    touch_phase: TouchPhase::Moved,
                    ..Default::default()
                }),
                cx,
            );
        })?;
        settle(cx).await;
        let after = offsets(handles);
        eprintln!("CADENCE shelf-scroll row={row} shift={shift} {delta:?} {before:?} -> {after:?}");
        for i in 0..handles.len() {
            ensure!(
                if moved == Some(i) {
                    after[i] < before[i]
                } else {
                    after[i] == before[i]
                },
                "unexpected scroll routing, expected only {moved:?} to move"
            );
        }
        ensure!(
            self.window
                .update(cx, |v, _, _| (v.ui.volume, v.ui.muted) == self.volume)?,
            "wheel event reached playback controls"
        );
        Ok(())
    }
}

pub(super) async fn exercise(window: WindowHandle<PlayerView>, cx: &mut AsyncApp) -> Result<()> {
    let (main, volume) =
        window.update(cx, |v, w, _| (w.window_handle(), (v.ui.volume, v.ui.muted)))?;
    let probe = Probe {
        window,
        main,
        volume,
        handles: PlayerView::probe_shelves(window, cx, shelves("home")).await?,
    };
    settle(cx).await;
    let down = ScrollDelta::Lines(point(0., -1.));
    let right = ScrollDelta::Lines(point(-1., 0.));
    let precise = ScrollDelta::Pixels(point(px(0.), px(-20.)));
    probe.wheel(cx, WIDE, down, false, Some(BODY)).await?;
    probe.wheel(cx, POSTERS, precise, false, Some(BODY)).await?;
    probe.wheel(cx, WIDE, right, false, Some(WIDE)).await?;
    // Windows GPUI already maps Shift+wheel onto X.
    probe.wheel(cx, POSTERS, right, true, Some(POSTERS)).await?;
    probe.wheel(cx, WIDE, down, false, Some(BODY)).await?;

    let [body, _, posters, list] = &probe.handles;
    // A horizontal wheel cannot move the containing page even at the right edge.
    posters.set_offset(point(-posters.max_offset().x, px(0.)));
    window.update(cx, |_, _, cx| cx.notify())?;
    settle(cx).await;
    ensure!(posters.offset().x == -posters.max_offset().x);
    ensure!(-body.offset().y < body.max_offset().y);
    probe.wheel(cx, POSTERS, right, false, None).await?;

    // Reveal the inner list and leave some room to scroll the containing page.
    body.set_offset(point(px(0.), px(96.) - body.max_offset().y));
    window.update(cx, |_, _, cx| cx.notify())?;
    settle(cx).await;
    ensure!(list.max_offset().y > px(0.));
    probe.wheel(cx, LIST, right, false, None).await?;
    probe.wheel(cx, LIST, down, false, Some(LIST)).await?;
    list.set_offset(point(px(0.), -list.max_offset().y));
    window.update(cx, |_, _, cx| cx.notify())?;
    settle(cx).await;
    ensure!(list.offset().y == -list.max_offset().y);
    probe.wheel(cx, LIST, down, false, Some(BODY)).await?;

    let before = offsets(&probe.handles);
    let refreshed = PlayerView::probe_shelves(window, cx, shelves("home")).await?;
    ensure!(
        offsets(&refreshed) == before,
        "refresh lost the current offsets"
    );
    let other = PlayerView::probe_shelves(window, cx, shelves("detail")).await?;
    ensure!(
        offsets(&other) == [px(0.); 4],
        "new scope inherited offsets"
    );
    eprintln!("CADENCE end shelf-scroll");
    Ok(())
}
