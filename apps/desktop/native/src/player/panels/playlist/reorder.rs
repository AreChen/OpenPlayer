//! Project drag coordinates into fixed-height virtual rows. Only a drop
//! changes the queue. Never reorder the virtual list during pointer motion.
use super::{Palette, PlayerView, QueueDrag, Tab, UiState};
use gpui::{
    Context, Div, DragMoveEvent, Pixels, Point, ScrollHandle, Stateful, Window, div, prelude::*, px,
};
use std::{collections::HashMap, ops::Range, time::Instant};

pub(super) const ROW: f32 = 36.;

#[derive(Default)]
pub(super) struct Reorder {
    gap: Option<(usize, Instant)>,
    scrolling: Option<Instant>,
    landing: Option<Landing>,
}

struct Landing {
    start: Instant,
    first: usize,
    offsets: Vec<f32>,
}

impl Reorder {
    pub(super) fn expire(&mut self, active: bool) {
        if !active {
            self.gap = None;
            self.scrolling = None;
        }
        if self
            .landing
            .as_ref()
            .is_some_and(|m| m.start.elapsed().as_millis() >= 175)
        {
            self.landing = None;
        }
    }
}

pub(super) struct Frame<'a> {
    gap: Option<usize>,
    shift: f32,
    landing: Option<(&'a Landing, f32)>,
}

impl Frame<'_> {
    pub(super) fn row(&self, item: Stateful<Div>, i: usize, palette: Palette) -> Div {
        let before = self.gap == Some(i);
        let after = self.gap == Some(i + 1);
        let offset = if before {
            self.shift
        } else if after {
            -self.shift
        } else if let Some((landing, decay)) = self.landing
            && let Some(y) = landing.offsets.get(i.wrapping_sub(landing.first))
        {
            *y * decay
        } else {
            0.
        };
        div()
            .relative()
            .w_full()
            .h(px(ROW))
            .child(item.when(offset != 0., |el| el.relative().top(px(offset))))
            .when(before || after, |el| {
                el.child(
                    div()
                        .absolute()
                        .left_1()
                        .right_1()
                        .h(px(1.))
                        .bg(palette.accent)
                        .when(before, |line| line.top_0())
                        .when(after, |line| line.bottom_0()),
                )
            })
    }
}

fn ids(tab: Tab, ui: &UiState, range: Range<usize>) -> impl Iterator<Item = u64> + '_ {
    range.filter_map(move |row| {
        let i = if tab == Tab::Next {
            *ui.upcoming.get(row)?
        } else {
            row
        };
        ui.queue_ids.get(i).copied()
    })
}

fn gap_at(y: f32, count: usize) -> usize {
    ((y / ROW).round() as usize).min(count)
}

impl PlayerView {
    fn queue_gap(&self, scroll: &ScrollHandle, position: Point<Pixels>) -> Option<usize> {
        let bounds = scroll.bounds();
        if !bounds.contains(&position) {
            return None;
        }
        let count = match self.playlist_ui.tab {
            Tab::All => self.ui.queue_ids.len(),
            Tab::Next => self.ui.upcoming.len(),
            Tab::History => return None,
        };
        Some(gap_at(
            f32::from(position.y - bounds.top() - scroll.offset().y),
            count,
        ))
    }

    pub(super) fn preview_queue_move(
        &mut self,
        event: &DragMoveEvent<QueueDrag>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let drag = event.drag(cx);
        if drag.revision != self.ui.queue_revision || drag.tab != self.playlist_ui.tab {
            return;
        }
        self.playlist_ui.reorder.landing = None;
        self.update_queue_gap(event.event.position, window, cx);
    }

    fn update_queue_gap(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let scroll = self.playlist_ui.scroll.0.borrow().base_handle.clone();
        let gap = self.queue_gap(&scroll, position);
        let reorder = &mut self.playlist_ui.reorder;
        if reorder.gap.map(|(i, _)| i) != gap {
            reorder.gap = gap.map(|i| (i, Instant::now()));
            cx.notify();
        }
        if gap.is_none() || reorder.scrolling.is_some() {
            return;
        }
        let bounds = scroll.bounds();
        let edge = (f32::from(bounds.size.height) * 0.25).min(ROW);
        let speed = (edge - f32::from(bounds.bottom() - position.y)).max(0.)
            - (edge - f32::from(position.y - bounds.top())).max(0.);
        let max = scroll.max_offset().y;
        let offset = scroll.offset();
        if (speed < 0. && offset.y < px(0.)) || (speed > 0. && offset.y > -max) {
            reorder.scrolling = Some(Instant::now());
            cx.on_next_frame(window, move |view, window, cx| {
                let Some(last) = view.playlist_ui.reorder.scrolling.take() else {
                    return;
                };
                let point = window.mouse_position();
                if cx.has_active_drag() && scroll.bounds().contains(&point) {
                    let delta = speed * 16. * last.elapsed().as_secs_f32().min(0.05);
                    let mut offset = scroll.offset();
                    offset.y = (offset.y - px(delta))
                        .max(-scroll.max_offset().y)
                        .min(px(0.));
                    scroll.set_offset(offset);
                    view.update_queue_gap(point, window, cx);
                    cx.notify();
                }
            });
        }
    }

    pub(super) fn drop_queue_move(
        &mut self,
        drag: &QueueDrag,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.playlist_ui.reorder = Reorder::default();
        let tab = self.playlist_ui.tab;
        if drag.revision != self.ui.queue_revision || drag.tab != tab {
            return;
        }
        let scroll = self.playlist_ui.scroll.0.borrow().base_handle.clone();
        let Some(gap) = self.queue_gap(&scroll, window.mouse_position()) else {
            return;
        };
        let selection = &mut self.playlist_ui.selection;
        if !selection.contains(drag.id) {
            selection.select(drag.id);
        }
        let picked: Vec<_> = selection.ordered(tab.ids(&self.ui)).collect();
        if !self
            .controller
            .drop_queue_items(&picked, gap, tab == Tab::Next)
        {
            cx.notify();
            return;
        }
        // Record positions for at most the visible rows and three neighbours.
        let first = (-f32::from(scroll.offset().y) / ROW).floor() as usize;
        let visible = (f32::from(scroll.bounds().size.height) / ROW).ceil() as usize + 1;
        let range = first.saturating_sub(3)..first + visible + 3;
        let old: HashMap<_, _> = ids(tab, &self.ui, range.clone())
            .zip(range.clone())
            .collect();
        self.after_command(cx);
        if !self.reduced_motion && !cx.reduce_motion() {
            let offsets = ids(tab, &self.ui, range.clone())
                .zip(range.clone())
                .map(|(id, i)| {
                    old.get(&id)
                        .map_or(0., |&from| (from as f32 - i as f32) * ROW)
                })
                .collect();
            self.playlist_ui.reorder.landing = Some(Landing {
                start: Instant::now(),
                first: range.start,
                offsets,
            });
        }
    }

    pub(super) fn queue_move_frame(&self, window: &mut Window, cx: &Context<Self>) -> Frame<'_> {
        let state = &self.playlist_ui.reorder;
        let reduced = self.reduced_motion || cx.reduce_motion();
        let mut shift = 0.;
        if let Some((_, start)) = state.gap
            && !reduced
        {
            let t = (start.elapsed().as_secs_f32() / 0.085).min(1.);
            shift = 4. * (1. - (1. - t).powi(3));
            if t < 1. {
                window.request_animation_frame();
            }
        }
        let mut landing = None;
        if let Some(movement) = &state.landing
            && !reduced
        {
            let t = movement.start.elapsed().as_secs_f32() / 0.175;
            if t < 1. {
                landing = Some((movement, (1. - t).powi(3)));
                window.request_animation_frame();
            }
        }
        Frame {
            gap: state.gap.map(|(i, _)| i),
            shift,
            landing,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insertion_marker_matches_rows_and_clamps_blank_space() {
        for (y, expected) in [
            (-1., 0),
            (0., 0),
            (17., 0),
            (18., 1),
            (41., 1),
            (128., 4),
            (500., 4),
        ] {
            assert_eq!(gap_at(y, 4), expected);
        }
    }
}
