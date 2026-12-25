//! Native cards share the current session's authorized image cache. Only
//! opaque component IDs cross back into the guest on activation.
use super::*;
use crate::player::theme::Palette;
use gpui::{
    ClickEvent, Rgba, ScrollHandle, SharedString, Stateful, Task, linear_color_stop,
    linear_gradient, point, relative,
};
use openplayer_plugin_sdk::PageItem;
use std::{cell::RefCell, rc::Rc};

#[derive(Default, Clone)]
pub(super) struct PendingClick(Rc<RefCell<Option<Selection>>>);
struct Selection {
    id: String,
    target: String,
    _timer: Task<()>,
}
impl PendingClick {
    pub(super) fn take(&self) -> Option<String> {
        self.0.take().map(|s| s.target)
    }
    fn selected(&self, id: &str) -> bool {
        self.0.borrow().as_ref().is_some_and(|s| s.id == id)
    }
}

// Respect shorter Windows double-click intervals without adding latency.
#[cfg(windows)]
fn click_interval() -> Duration {
    // SAFETY: GetDoubleClickTime takes no handles or pointers.
    let interval = unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() };
    Duration::from_millis(interval.min(300).into())
}
#[cfg(not(windows))]
fn click_interval() -> Duration {
    Duration::from_millis(300)
}

fn destination(item: &PageItem) -> &str {
    item.page.as_deref().unwrap_or(&item.id)
}

fn primary(item: &PageItem) -> &str {
    item.play.as_deref().unwrap_or_else(|| destination(item))
}

#[test]
fn detail_and_quick_play_have_independent_destinations() {
    let mut item: PageItem = serde_json::from_value(serde_json::json!({
        "id": "poster-1", "title": "Film", "page": "details-1", "play": "play-1"
    }))
    .unwrap();
    assert_eq!(destination(&item), "details-1");
    assert_eq!(primary(&item), "play-1");
    item.play = None;
    assert_eq!(primary(&item), "details-1");
    item.page = None;
    assert_eq!(primary(&item), "poster-1");
}

pub(super) struct Cards<'a, 'cx> {
    session: &'a Session,
    palette: Palette,
    play_label: SharedString,
    pending: &'a PendingClick,
    cx: &'a Context<'cx, PlayerView>,
}

impl<'a, 'cx> Cards<'a, 'cx> {
    pub(super) fn new(
        session: &'a Session,
        palette: Palette,
        ui: &UiState,
        pending: &'a PendingClick,
        cx: &'a Context<'cx, PlayerView>,
    ) -> Self {
        Self {
            session,
            palette,
            play_label: ui.label("controls.play"),
            pending,
            cx,
        }
    }

    fn busy(&self) -> bool {
        self.session.working || self.session.job.is_some()
    }

    fn activate(&self, tile: Stateful<Div>, item: &PageItem) -> Stateful<Div> {
        if self.busy() {
            return tile;
        }
        let pending = self.pending.clone();
        let identity = self.session.identity.clone();
        let target = destination(item).to_owned();
        let play = item.play.clone();
        let id = item.id.clone();
        let selected = pending.selected(&id);
        let accent = self.palette.accent_muted;
        tile.cursor_pointer()
            .active(move |el| el.bg(accent))
            .when(selected, |el| el.bg(accent))
            .on_click(
                self.cx
                    .listener(move |view, event: &ClickEvent, window, cx| {
                        let same = pending.selected(&id);
                        pending.take();
                        cx.stop_propagation();
                        if let Some(play) = &play {
                            if same && event.click_count() >= 2 {
                                view.guest_event(ViewEvent::Click { id: play.clone() }, cx);
                                return;
                            }
                            if view
                                .plugins
                                .view
                                .as_ref()
                                .is_some_and(|s| s.spec.placement != Placement::Window)
                            {
                                view.focus.focus(window, cx);
                            }
                            // One pending activation per session. A second card replaces
                            // the timer, and navigation cancels the pending action.
                            let identity = identity.clone();
                            let delay = click_interval();
                            let timer = cx.spawn(async move |view, cx| {
                                cx.background_executor().timer(delay).await;
                                let _ = view.update(cx, |view, cx| {
                                    if view.matches_guest(&identity) {
                                        view.finish_guest_card(true, cx);
                                    }
                                });
                            });
                            pending.0.replace(Some(Selection {
                                id: id.clone(),
                                target: target.clone(),
                                _timer: timer,
                            }));
                            cx.notify();
                        } else {
                            view.guest_event(ViewEvent::Click { id: target.clone() }, cx);
                        }
                    }),
            )
    }

    fn play(&self, item: &PageItem, action: Option<&str>) -> Stateful<Div> {
        let p = self.palette;
        let pending = self.pending.clone();
        let id = primary(item).to_owned();
        let button = div()
            .id(item_id("page-play", &item.id))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .gap_2()
            .bg(p.accent)
            .text_color(p.on_accent)
            .font_weight(FontWeight::SEMIBOLD)
            .child(icon("play", p.surface, 15.))
            .when(!self.busy(), |el| {
                el.cursor_pointer()
                    .hover(|e| e.opacity(0.86))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(self.cx.listener(move |view, _, _, cx| {
                        cx.stop_propagation();
                        pending.take();
                        view.guest_event(ViewEvent::Click { id: id.clone() }, cx);
                    }))
            });
        if let Some(action) = action {
            button.h(px(34.)).max_w_full().px_4().rounded(px(9.)).child(
                div().min_w_0().truncate().child(if action.is_empty() {
                    self.play_label.clone()
                } else {
                    action.to_owned().into()
                }),
            )
        } else {
            tooltip(
                button
                    .size(px(30.))
                    .rounded_full()
                    .shadow_md()
                    .invisible()
                    .group_hover("guest-card", |style| style.visible()),
                self.play_label.clone(),
                p,
            )
        }
    }

    fn badge(&self, label: &str) -> Div {
        let p = self.palette;
        div()
            .min_w_0()
            .truncate()
            .px_2()
            .py(px(2.))
            .rounded(px(5.))
            .text_size(px(11.))
            .line_height(px(15.))
            .font_weight(FontWeight::SEMIBOLD)
            .bg(p.card)
            .text_color(p.text)
            .child(label.to_owned())
    }

    fn progress(&self, item: &PageItem) -> Option<Div> {
        (item.progress > 0).then(|| {
            let p = self.palette;
            div()
                .absolute()
                .bottom_0()
                .left_0()
                .right_0()
                .h(px(3.))
                .bg(p.strong)
                .child(
                    div()
                        .h_full()
                        .w(relative(f32::from(item.progress.min(100)) / 100.))
                        .bg(p.accent),
                )
        })
    }

    fn artwork(&self, item: &PageItem) -> Option<gpui::AnyElement> {
        let image = self.session.covers.get(item.image.as_ref()?)?;
        Some(
            img(image.clone())
                .absolute()
                .inset_0()
                .size_full()
                .object_fit(ObjectFit::Cover)
                .into_any_element(),
        )
    }

    // A title without an image handle can still be distinguished from its
    // neighbours. Use the same tint in every layout, without any image I/O.
    fn placeholder(&self, title: &str, size: f32) -> Div {
        let p = self.palette;
        let seed = title
            .bytes()
            .fold(0_u32, |n, b| n.wrapping_mul(31).wrapping_add(b.into()));
        let hue = (seed % 360) as f32 / 360.;
        let tint = |alpha| p.surface.blend(gpui::hsla(hue, 0.46, 0.55, alpha).into());
        let initial = title.chars().find(|c| c.is_alphanumeric());
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(linear_gradient(
                135.,
                linear_color_stop(tint(0.59), 0.),
                linear_color_stop(tint(0.12), 1.),
            ))
            .text_color(p.text.alpha(0.74))
            .text_size(px(size))
            .line_height(px(size * 1.18))
            .font_weight(FontWeight::SEMIBOLD)
            .child(initial.unwrap_or('▶').to_uppercase().to_string())
    }

    pub(super) fn tile(&self, item: &PageItem, list: bool, row_height: f32) -> Stateful<Div> {
        let p = self.palette;
        let artwork = self.artwork(item);
        let cover = div()
            .relative()
            .flex_none()
            .when(list, |e| e.w(px(76.)).h(px(43.)))
            .when(!list, |e| e.w_full().h(px(row_height - 58.)))
            .bg(p.surface)
            .rounded(px(6.))
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .when(item.image.is_none(), |e| {
                e.child(self.placeholder(
                    &item.title,
                    if list {
                        20.
                    } else {
                        ((row_height - 58.) * 0.32).clamp(18., 42.)
                    },
                ))
            })
            .when(item.image.is_some() && artwork.is_none(), |e| {
                e.child(icon("frames", p.faint, 22.))
            })
            .children(artwork)
            .when(!list && !item.badge.is_empty(), |e| {
                e.child(
                    div()
                        .absolute()
                        .top_1()
                        .left_1()
                        .right_1()
                        .flex()
                        .child(self.badge(&item.badge)),
                )
            })
            .when(item.play.is_some() && !self.busy(), |e| {
                e.child(self.play(item, None).absolute().right_1().bottom_1())
            })
            .children(self.progress(item));
        let detail = destination(item).to_owned();
        let tile = div()
            .id(item_id("page-item", &item.id))
            .group("guest-card")
            .min_w_0()
            .flex()
            .when(list, |e| e.items_center().gap_2().pr_2())
            .when(!list, |e| e.flex_col().gap_1())
            .rounded(px(9.))
            .bg(p.control)
            .p_1()
            .overflow_hidden()
            .when(!self.busy(), |tile| tile.hover(|e| e.bg(p.accent_soft)))
            .child(cover)
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .px_1()
                    .id(item_id("page-caption", &item.id))
                    .when(!self.busy(), |el| {
                        el.cursor_pointer()
                            .on_click(self.cx.listener(move |view, _, _, cx| {
                                cx.stop_propagation();
                                view.guest_event(ViewEvent::Click { id: detail.clone() }, cx);
                            }))
                    })
                    .when(list, |e| e.flex_1())
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(12.))
                            .line_height(px(19.))
                            .child(item.title.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_color(p.muted)
                            .text_size(px(11.))
                            .line_height(px(17.))
                            .child(item.detail.clone()),
                    ),
            )
            .when(list && !item.badge.is_empty(), |e| {
                e.child(self.badge(&item.badge).max_w(relative(0.3)))
            });
        self.activate(tile, item)
    }

    pub(super) fn spotlight(
        &self,
        item: &PageItem,
        summary: &str,
        action: &str,
        width: f32,
    ) -> Stateful<Div> {
        let p = self.palette;
        let compact = width < 620.;
        let image = self.artwork(item);
        let shade = linear_gradient(
            if compact { 0. } else { 90. },
            linear_color_stop(
                Rgba {
                    a: 0.98,
                    ..p.surface
                },
                if compact { 0.12 } else { 0.18 },
            ),
            linear_color_stop(
                Rgba {
                    a: if compact { 0.46 } else { 0.08 },
                    ..p.surface
                },
                1.,
            ),
        );
        let font = if compact {
            22.
        } else {
            (width * 0.032).clamp(26., 40.)
        };
        let details = div()
            .flex()
            .flex_col()
            .items_start()
            .gap_2()
            .w_full()
            .when(!compact, |e| e.max_w(px((width * 0.58).min(680.))))
            .when(!item.badge.is_empty(), |e| {
                e.child(self.badge(&item.badge).max_w_full().text_color(p.accent))
            })
            .child(
                div()
                    .w_full()
                    .text_size(px(font))
                    .line_height(px(font * 1.18))
                    .font_weight(FontWeight::BOLD)
                    .line_clamp(2)
                    .child(item.title.clone()),
            )
            .when(!item.detail.is_empty(), |e| {
                e.child(
                    div()
                        .w_full()
                        .truncate()
                        .text_size(px(12.))
                        .text_color(p.muted)
                        .child(item.detail.clone()),
                )
            })
            .when(!summary.is_empty(), |e| {
                e.child(
                    div()
                        .w_full()
                        .line_clamp(3)
                        .line_height(px(19.))
                        .text_size(px(13.))
                        .child(summary.to_owned()),
                )
            })
            .when(item.play.is_some() || item.page.is_some(), |el| {
                el.child(self.play(item, Some(action)).mt_1())
            });
        let tile = div()
            .id(item_id("spotlight", &item.id))
            .relative()
            .w_full()
            .min_h(px((width * 0.29).clamp(240., 370.)))
            .flex_none()
            .flex()
            .items_end()
            .overflow_hidden()
            .rounded(px(15.))
            .bg(p.accent_muted)
            .p(px(if compact { 16. } else { 28. }))
            .children(image)
            .child(div().absolute().inset_0().bg(shade))
            .child(details)
            .children(self.progress(item));
        if item.page.is_some() {
            self.activate(tile, item)
        } else {
            tile
        }
    }

    pub(super) fn shelf(
        &self,
        id: &str,
        title: &str,
        landscape: bool,
        items: &[PageItem],
        width: f32,
        scroll: &ScrollHandle,
    ) -> Div {
        let p = self.palette;
        let usable = (width - 34.).max(1.);
        let w = if landscape {
            (usable * 0.32).clamp(188., 286.)
        } else {
            (usable * 0.18).clamp(118., 180.)
        }
        .min(usable);
        let row_height = (w - 8.) * if landscape { 9. / 16. } else { 1.5 } + 58.;
        let arrow = |glyph: &'static str, direction: f32| {
            let handle = scroll.clone();
            icon_button_box(item_id(glyph, id), p, false)
                .size(px(26.))
                .cursor_pointer()
                .child(icon(glyph, p.text, 15.))
                .on_click(self.cx.listener(move |_, _, _, cx| {
                    let step = w + 8.;
                    let count = (f32::from(handle.bounds().size.width) / step)
                        .floor()
                        .max(1.);
                    let x = handle.offset().x - px(step * count * direction);
                    handle.set_offset(point(x.max(-handle.max_offset().x).min(px(0.)), px(0.)));
                    cx.notify();
                }))
        };
        let overflow = items.len() as f32 * (w + 8.) > usable + 8.;
        div()
            .flex_none()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_1()
            .pt_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title.to_owned()),
                    )
                    .when(overflow, |e| {
                        e.child(arrow("arrowLeft", -1.))
                            .child(arrow("arrowRight", 1.))
                    }),
            )
            .child(
                div()
                    .id(item_id("shelf", id))
                    .w_full()
                    .h(px(row_height))
                    .flex()
                    .gap_2()
                    .overflow_x_scroll()
                    .track_scroll(scroll)
                    .map(|el| nested_scroll(el, scroll.clone()))
                    .children(
                        items
                            .iter()
                            .map(|item| self.tile(item, false, row_height).flex_none().w(px(w))),
                    ),
            )
    }
}

pub(super) fn choices(
    title: &str,
    description: &str,
    items: &[openplayer_plugin_sdk::ActionChoice],
    width: f32,
    busy: bool,
    p: Palette,
    cx: &Context<PlayerView>,
) -> Div {
    let compact = width < 540.;
    let columns = if compact {
        1
    } else if width < 850. {
        2
    } else {
        3
    };
    let mut header = div()
        .flex_none()
        .flex()
        .flex_col()
        .gap_2()
        .pt(px(if compact { 8. } else { 24. }))
        .pb_3()
        .child(
            div()
                .text_size(px(if compact { 21. } else { 28. }))
                .font_weight(FontWeight::BOLD)
                .text_color(p.text)
                .child(title.to_owned()),
        )
        .child(
            div()
                .text_size(px(13.))
                .text_color(p.muted)
                .child(description.to_owned()),
        );
    for row in items.chunks(columns) {
        let mut line = div().flex().w_full().gap_3().flex_none().mt_1();
        for item in row {
            let id = item.id.clone();
            let glyph = div()
                .flex_none()
                .size(px(38.))
                .rounded(px(11.))
                .flex()
                .items_center()
                .justify_center()
                .bg(p.accent_soft)
                .child(icon(item.icon.clone(), p.accent, 21.));
            let info = div()
                .flex()
                .flex_col()
                .min_w_0()
                .gap_1()
                .flex_1()
                .child(
                    div()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(16.))
                        .child(item.title.clone()),
                )
                .child(
                    div()
                        .text_color(p.muted)
                        .text_size(px(12.))
                        .child(item.description.clone()),
                );
            let card = div()
                .id(item_id("choice", &id))
                .flex()
                .flex_1()
                .min_w_0()
                .gap_3()
                .rounded(px(14.))
                .border_1()
                .border_color(p.line)
                .bg(p.control)
                .when(!compact, |el| el.flex_col().min_h(px(148.)).p_4())
                .when(compact, |el| el.items_center().p_3())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .when(!compact, |el| el.w_full())
                        .child(glyph)
                        .when(!compact, |el| el.child(icon("chevronRight", p.faint, 16.))),
                )
                .child(info)
                .when(!busy, |el| {
                    el.cursor_pointer()
                        .hover(|s| s.bg(p.accent_soft).border_color(p.accent_border))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.guest_event(ViewEvent::Click { id: id.clone() }, cx)
                        }))
                });
            // Distribute space between unpadded slots, including the empty
            // ones. Card borders and padding must not affect column widths.
            line = line.child(div().flex().flex_1().min_w_0().child(card));
        }
        for _ in row.len()..columns {
            line = line.child(div().flex_1().min_w_0());
        }
        header = header.child(line);
    }
    header
}
