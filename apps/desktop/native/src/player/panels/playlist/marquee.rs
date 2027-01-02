//! A drag originating on an unselected title selects virtual rows. The ID
//! and revision prevent a stale gesture acting on a replacement queue.
use super::{MediaSelection, PlayerView, Tab, reorder::ROW};
use gpui::{
    Context, Div, DragMoveEvent, MouseDownEvent, Pixels, Point, Render, Rgba, Window, div, point,
    prelude::*, px,
};
use std::time::Instant;

#[derive(Clone, Copy)]
pub(super) struct RangeToken(pub u64, pub u64);
impl Render for RangeToken {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}
pub(super) struct RangeDrag {
    start: Point<Pixels>,
    row: usize,
    end: Option<Point<Pixels>>,
    last: Option<usize>,
    initial: MediaSelection<u64>,
    tick: Option<Instant>,
}

fn row_at(y: f32, count: usize) -> usize {
    ((y / ROW).floor() as usize).min(count.saturating_sub(1))
}

impl PlayerView {
    pub(super) fn begin_queue_range(
        &mut self,
        row: usize,
        event: &MouseDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.playlist_focus.focus(w, cx);
        let state = &mut self.playlist_ui;
        let scroll = state.scroll.0.borrow().base_handle.clone();
        let initial = if event.modifiers.platform || event.modifiers.control {
            state.selection.clone()
        } else {
            Default::default()
        };
        state.marquee = Some(RangeDrag {
            start: event.position - scroll.bounds().origin - scroll.offset(),
            row,
            end: None,
            last: None,
            initial,
            tick: None,
        });
    }
    pub(super) fn move_queue_range(
        &mut self,
        event: &DragMoveEvent<RangeToken>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let token = *event.drag(cx);
        self.update_queue_range(token, event.event.position, w, cx);
    }
    pub(super) fn finish_queue_range(
        &mut self,
        token: &RangeToken,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.update_queue_range(*token, w.mouse_position(), w, cx);
        self.playlist_ui.marquee = None;
        cx.notify();
    }
    fn update_queue_range(
        &mut self,
        token: RangeToken,
        pos: Point<Pixels>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = &mut self.playlist_ui;
        let Some(range) = &mut state.marquee else {
            return;
        };
        let tab = state.tab;
        let count = match tab {
            Tab::All => self.ui.queue_ids.len(),
            Tab::Next => self.ui.upcoming.len(),
            Tab::History => return,
        };
        if token.1 != self.ui.queue_revision || tab.ids(&self.ui).nth(range.row) != Some(token.0) {
            return;
        }
        let scroll = state.scroll.0.borrow().base_handle.clone();
        let bounds = scroll.bounds();
        let y = pos.y.clamp(bounds.top(), bounds.bottom());
        let end = point(pos.x.clamp(bounds.left(), bounds.right()), y) - bounds.origin;
        range.end = Some(end);
        let last = row_at(f32::from(end.y - scroll.offset().y), count);
        if range.last != Some(last) {
            range.last = Some(last);
            if let Some(id) = tab.ids(&self.ui).nth(last) {
                state.selection.clone_from(&range.initial);
                state.selection.select_range(token.0, id, tab.ids(&self.ui));
            }
        }
        cx.notify();
        let band = (bounds.size.height * 0.25).min(px(ROW));
        let speed =
            f32::from((band - (bounds.bottom() - y)).max(px(0.)) - (band - end.y).max(px(0.)));
        let offset = scroll.offset().y;
        if range.tick.is_none()
            && ((speed > 0. && offset > -scroll.max_offset().y) || (speed < 0. && offset < px(0.)))
        {
            range.tick = Some(Instant::now());
            cx.on_next_frame(w, move |v, w, cx| {
                let Some(last) = v.playlist_ui.marquee.as_mut().and_then(|r| r.tick.take()) else {
                    return;
                };
                if !cx.has_active_drag() {
                    return;
                }
                let mut offset = scroll.offset();
                offset.y = (offset.y - px(speed * 20. * last.elapsed().as_secs_f32().min(0.05)))
                    .clamp(-scroll.max_offset().y, px(0.));
                scroll.set_offset(offset);
                v.update_queue_range(token, w.mouse_position(), w, cx);
            });
        }
    }
    pub(super) fn queue_range_overlay(&self, cx: &Context<Self>) -> Option<Div> {
        let state = &self.playlist_ui;
        let range = state.marquee.as_ref().filter(|_| cx.has_active_drag())?;
        let end = range.end?;
        let scroll = state.scroll.0.borrow().base_handle.clone();
        let start = range.start + scroll.offset();
        Some(
            div()
                .absolute()
                .left(start.x.min(end.x))
                .top(start.y.min(end.y))
                .w((end.x - start.x).abs().max(px(2.)))
                .h((end.y - start.y).abs().max(px(2.)))
                .border_1()
                .border_color(self.palette.accent)
                .bg(Rgba {
                    a: 0.13,
                    ..self.palette.accent
                }),
        )
    }
}

#[test]
fn drag_rows_clamp_to_the_virtual_list() {
    for (y, index) in [(-42., 0), (35., 0), (36., 1), (5000., 42)] {
        assert_eq!(row_at(y, 43), index);
    }
}
