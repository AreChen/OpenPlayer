//! Drag in the padding or gaps. Starting on a card is reserved for its
//! click, checkbox and video scrub gestures.
use std::time::Duration;

use gpui::{
    Bounds, Context, DispatchPhase, Div, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, Point, Rgba, Size, Window, canvas, div, point, prelude::*, px, size,
};

use super::{CARD_GAP, DirectoryEntries, PlayerView, ROW_GAP};
use crate::player::player_view::quick_open::{QuickOpen, QuickOpenMode};

pub(in crate::player::player_view::quick_open) struct Marquee {
    start: Point<Pixels>,
    pointer: Point<Pixels>,
    last_tick: Option<Duration>,
    area: Option<Bounds<Pixels>>,
    initial: Vec<usize>,
}

// Vertical speed increases towards the edge. Bound each frame's distance
// so reactivating a stalled window cannot jump over a screenful of entries.
fn edge_offset(
    bounds: Bounds<Pixels>,
    y: Pixels,
    offset: Pixels,
    extent: Pixels,
    elapsed: Duration,
) -> Option<Pixels> {
    let band = px(36.).min(bounds.size.height * 0.25);
    if band <= px(0.) || extent <= px(0.) {
        return None;
    }
    let top = (band - (y - bounds.top())).clamp(px(0.), band);
    let bottom = (band - (bounds.bottom() - y)).clamp(px(0.), band);
    let speed = f32::from(top - bottom) / f32::from(band);
    if speed == 0. || (speed > 0. && offset >= px(0.)) || (speed < 0. && offset <= -extent) {
        return None;
    }
    Some((offset + px(speed * 900. * elapsed.as_secs_f32().min(0.05))).clamp(-extent, px(0.)))
}

fn rectangle(start: Point<Pixels>, end: Point<Pixels>) -> Bounds<Pixels> {
    Bounds::from_corners(
        point(start.x.min(end.x), start.y.min(end.y)),
        point(start.x.max(end.x), start.y.max(end.y)),
    )
}

// Coordinates are local to the unscrolled content, including offscreen rows.
// Check only the rows touched by the rectangle, even in a large directory.
fn intersections(
    area: Bounds<Pixels>,
    row: Size<Pixels>,
    columns: usize,
    list: bool,
    count: usize,
) -> impl Iterator<Item = usize> {
    let stride = (row.width + px(CARD_GAP)) / columns as f32;
    let height = row.height - px(if list { ROW_GAP } else { CARD_GAP });
    let row_index = |y: Pixels| (f32::from(y) / f32::from(row.height).max(1.)) as usize;
    let first = row_index(area.top()) * columns;
    let end = ((row_index(area.bottom()) + 1) * columns).min(count);
    (first..end).filter(move |&index| {
        let origin = point(stride * (index % columns), row.height * (index / columns));
        Bounds::new(origin, size(stride - px(CARD_GAP), height)).intersects(&area)
    })
}

impl PlayerView {
    pub(super) fn quick_marquee(&self, root: Div, cx: &Context<Self>) -> Div {
        let Some(picker) = &self.quick_open else {
            return root;
        };
        if picker.mode == QuickOpenMode::AppendFolder {
            return root;
        }
        let finish = |view: &mut Self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>| {
            if let Some(picker) = &mut view.quick_open
                && picker.marquee.take().is_some()
            {
                cx.notify();
            }
        };
        // The pointer may cross the whole edge band in one move, or leave
        // the list while held. Observe moves before child widgets consume them.
        let tracking = picker.marquee.is_some();
        let moved = cx.listener(Self::move_quick_marquee);
        let pointer = canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture
                        && (tracking || event.pressed_button == Some(MouseButton::Left))
                    {
                        moved(event, window, cx);
                    }
                });
            },
        )
        .absolute()
        .size(px(0.));
        root.child(pointer)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::begin_quick_marquee))
            .on_mouse_up(MouseButton::Left, cx.listener(finish))
            .on_mouse_up_out(MouseButton::Left, cx.listener(finish))
            .when_some(
                picker.marquee.as_ref().and_then(|m| m.area),
                |root, area| {
                    let scroll = picker.scroll.0.borrow().base_handle.clone();
                    let Some(first) = scroll.bounds_for_item(0) else {
                        return root;
                    };
                    let origin =
                        first.origin + scroll.offset() - scroll.bounds().origin + area.origin;
                    root.child(
                        div()
                            .absolute()
                            .left(origin.x)
                            .top(origin.y)
                            .w(area.size.width.max(px(1.)))
                            .h(area.size.height.max(px(1.)))
                            .border_1()
                            .border_color(self.palette.accent)
                            .bg(Rgba {
                                a: 0.13,
                                ..self.palette.accent
                            }),
                    )
                },
            )
    }

    fn begin_quick_marquee(
        &mut self,
        event: &MouseDownEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(picker) = &mut self.quick_open else {
            return;
        };
        let DirectoryEntries::Ready(entries) = picker.visible_entries() else {
            return;
        };
        let scroll = picker.scroll.0.borrow().base_handle.clone();
        let Some(first) = scroll.bounds_for_item(0) else {
            return;
        };
        let start = event.position - first.origin - scroll.offset();
        let hit = Bounds::new(start, size(px(0.5), px(0.5)));
        if intersections(
            hit,
            first.size,
            picker.columns,
            picker.list_view,
            entries.len(),
        )
        .next()
        .is_some()
        {
            return;
        }
        let modifiers = event.modifiers;
        if !modifiers.control && !modifiers.platform && !modifiers.shift {
            picker.selected.clear();
        }
        picker.marquee = Some(Marquee {
            start,
            pointer: event.position,
            last_tick: None,
            area: None,
            initial: picker.selected.indices().collect(),
        });
        self.restore_quick_focus = true;
        cx.notify();
    }

    fn move_quick_marquee(
        &mut self,
        event: &MouseMoveEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(picker) = &mut self.quick_open else {
            return;
        };
        if picker.marquee.is_none() {
            return;
        }
        if event.pressed_button != Some(MouseButton::Left) {
            picker.marquee = None;
        } else {
            picker.update_marquee(event.position);
        }
        cx.notify();
    }
}

impl QuickOpen {
    // Run on the browser's frame clock so scrolling continues with a still
    // pointer, and stops immediately on release, cancellation or navigation.
    pub(in crate::player::player_view::quick_open) fn advance_marquee(
        &mut self,
        now: Duration,
    ) -> bool {
        let Some(drag) = self.marquee.as_mut().filter(|m| m.area.is_some()) else {
            return false;
        };
        let scroll = self.scroll.0.borrow().base_handle.clone();
        let pointer = drag.pointer;
        let offset = scroll.offset();
        let elapsed = drag
            .last_tick
            .replace(now)
            .map_or(Duration::ZERO, |t| now.saturating_sub(t));
        let Some(y) = edge_offset(
            scroll.bounds(),
            pointer.y,
            offset.y,
            scroll.max_offset().y,
            elapsed,
        ) else {
            drag.last_tick = None;
            return false;
        };
        if y != offset.y {
            scroll.set_offset(point(offset.x, y));
            self.update_marquee(pointer);
        }
        true
    }

    fn update_marquee(&mut self, pointer: Point<Pixels>) {
        let Some(drag) = &mut self.marquee else {
            return;
        };
        let DirectoryEntries::Ready(entries) =
            QuickOpen::current_entries(&self.entries, self.search.as_ref())
        else {
            return;
        };
        let scroll = self.scroll.0.borrow().base_handle.clone();
        let Some(first) = scroll.bounds_for_item(0) else {
            return;
        };
        drag.pointer = pointer;
        let viewport = scroll.bounds();
        let end = point(
            pointer.x,
            pointer.y.clamp(viewport.top(), viewport.bottom()),
        );
        let area = rectangle(drag.start, end - first.origin - scroll.offset());
        if drag.area.is_none() && area.size.width.max(area.size.height) < px(3.) {
            return;
        }
        drag.area = Some(area);
        let hits = intersections(
            area,
            first.size,
            self.columns,
            self.list_view,
            entries.len(),
        )
        .filter(|&index| {
            entries
                .get(index)
                .is_some_and(|entry| entry.kind.is_media() && self.filter.selectable(entry))
        });
        self.selected
            .select_all(drag.initial.iter().copied().chain(hits));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_marquee_respects_gaps_and_partial_rows_in_both_directions() {
        // Three columns of 100px plus 12px gaps, with one card on the last row.
        let row = size(px(324.), px(112.));
        let hits = |a, b| intersections(rectangle(a, b), row, 3, false, 7).collect::<Vec<_>>();
        let a = point(px(105.), px(1.));
        let b = point(px(250.), px(250.));
        assert_eq!(hits(a, b), [1, 2, 4, 5]);
        assert_eq!(hits(b, a), [1, 2, 4, 5]);
        assert!(hits(a, point(px(111.), px(40.))).is_empty());
    }

    #[test]
    fn list_marquee_excludes_the_gap_and_unused_space_below_the_list() {
        let row = size(px(400.), px(58.));
        let area = rectangle(point(px(-8.), px(55.)), point(px(50.), px(400.)));
        assert_eq!(
            intersections(area, row, 1, true, 3).collect::<Vec<_>>(),
            [1, 2]
        );
    }

    #[test]
    fn edge_scroll_is_directional_clamped_and_stops_in_the_middle() {
        let frame = Bounds::new(point(px(20.), px(100.)), size(px(400.), px(250.)));
        let next = |y, offset, ms| {
            edge_offset(
                frame,
                px(y),
                px(offset),
                px(300.),
                Duration::from_millis(ms),
            )
        };
        assert_eq!(next(200., -150., 20), None);
        assert_eq!(next(100., 0., 20), None);
        assert_eq!(next(350., -300., 20), None);
        assert_eq!(next(90., -150., 20), Some(px(-132.)));
        assert_eq!(next(332., -150., 20), Some(px(-159.)));
        assert_eq!(next(350., -295., 20), Some(px(-300.)));
        assert_eq!(next(450., -150., 1000), Some(px(-195.)));
    }
}
