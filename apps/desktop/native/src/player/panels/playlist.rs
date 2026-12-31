//! Keep queue editing local to the view. Only the controller owns play order.
use super::{PlayerView, panel_bottom, time};
use crate::player::{
    player_view::{
        MediaDetails,
        controls::{DropdownEdge, dropdown, dropdown_max_height},
    },
    queue_sort::{QueueSort, QueueSortLabel},
    theme::{Palette, icon},
    widgets::{command, heading, icon_button, row, scrollbar, text_button, tooltip},
    window_layout::COMPACT_WIDTH,
};
use gpui::{
    Context, CursorStyle, Div, MouseButton, Pixels, Render, SharedString, Stateful, Window, div,
    prelude::*, px, uniform_list,
};
use serde_json::{Value, json};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    All,
    Next,
    History,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Popup {
    Sort,
    Actions(u64),
}

#[derive(Default)]
pub(in crate::player) struct PlaylistUi {
    tab: Tab,
    popup: Option<Popup>,
    descending: bool,
    sort_scroll: gpui::ScrollHandle,
}

impl PlaylistUi {
    pub(in crate::player) fn close_popup(&mut self) -> bool {
        self.popup.take().is_some()
    }
}

#[derive(Clone)]
struct QueueDrag {
    id: u64,
    label: SharedString,
    palette: Palette,
}

impl Render for QueueDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .rounded(px(self.palette.radius))
            .px_3()
            .py_1()
            .max_w(px(300.))
            .truncate()
            .text_ellipsis_middle()
            .text_size(px(13.))
            .bg(self.palette.tooltip)
            .text_color(self.palette.text)
            .shadow(self.palette.elevation())
            .child(self.label.clone())
    }
}

const BUTTON: Pixels = px(28.);

impl PlayerView {
    pub(super) fn playlist(&self, window: &Window, slide: f32, cx: &Context<Self>) -> Div {
        let ui = &self.ui;
        let p = self.palette;
        let viewport = window.viewport_size();
        let width = viewport.width;
        let height = dropdown_max_height(viewport.height, BUTTON);
        let tab = self.playlist_ui.tab;
        let (list_id, count) = match tab {
            Tab::All => ("native-playlist-items", ui.queue.len()),
            Tab::Next => ("native-upcoming-items", ui.upcoming.len()),
            Tab::History => ("native-history-items", ui.history.len()),
        };
        let side = if width < COMPACT_WIDTH {
            px(10.)
        } else {
            px(24.)
        };
        // In a short window keep space for at least one item. Crowding the
        // controls is preferable to making a narrow playlist impossible to use.
        let bottom = panel_bottom(width, 122.).min((viewport.height - px(215.)).max(px(8.)));
        let top = px(52.).min((viewport.height - bottom - px(150.)).max(px(8.)));
        let list = div().flex_1().min_h_0().w_full();
        let list = if count > 0 {
            list.child(
                uniform_list(
                    list_id,
                    count,
                    cx.processor(move |view, range: std::ops::Range<usize>, _, cx| {
                        range
                            .filter_map(|index| view.playlist_row(tab, index, height, cx))
                            .collect()
                    }),
                )
                .size_full(),
            )
        } else if tab == Tab::All {
            list.child(command(
                row("add-to-empty-playlist", p, false).child(ui.label("media.addFiles")),
                "appendFiles",
                Value::Null,
                !self.picker_open,
                cx,
            ))
        } else {
            list.child(
                div()
                    .p_3()
                    .text_color(p.muted)
                    .child(ui.label(if tab == Tab::Next {
                        "playlist.emptyNext"
                    } else {
                        "media.emptyPlaylist"
                    })),
            )
        };
        let tabs = div().flex().flex_none().gap_1().children(
            [
                (Tab::All, "playlist.allFiles"),
                (Tab::Next, "playlist.upNext"),
                (Tab::History, "media.recent"),
            ]
            .map(|(target, key)| {
                let name = ui.label(key);
                tooltip(
                    text_button(key, name.clone(), p, tab == target)
                        .flex_1()
                        .min_w_0()
                        .px_1()
                        .text_size(px(12.))
                        .cursor_pointer()
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.playlist_ui.close_popup();
                            view.playlist_ui.tab = target;
                            cx.notify();
                        })),
                    name,
                    p,
                )
            }),
        );
        let mut panel = self
            .playback_panel_shell(p.playback_panel, window)
            .right(side)
            .top(top + px(slide))
            .bottom(bottom - px(slide))
            .w(px(super::PLAYLIST_WIDTH).min(width - side * 2.))
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .child(self.playlist_header(count, height, cx))
            .child(tabs);
        if tab == Tab::Next && matches!(ui.loop_mode.as_str(), "one" | "off") && count > 0 {
            panel = panel.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(12.))
                    .text_color(p.muted)
                    .child(icon("next", p.accent, 14.))
                    .child(ui.label("loop.manual")),
            );
        }
        panel.child(list)
    }

    fn playlist_header(&self, count: usize, height: Pixels, cx: &Context<Self>) -> Div {
        let p = self.palette;
        let ui = &self.ui;
        let button = |id, glyph, label, action, enabled| {
            command(
                tooltip(
                    icon_button(id, glyph, p, false).size(BUTTON),
                    ui.label(label),
                    p,
                ),
                action,
                Value::Null,
                enabled,
                cx,
            )
        };
        let mut header = div().flex().items_center().flex_none().gap_1().child(
            div()
                .min_w_0()
                .truncate()
                .child(heading(ui.label("media.playlist"), p)),
        );
        if self.queue_sort_pending() {
            let (done, total) = self.queue_sort_progress().unwrap_or((0, ui.queue.len()));
            header = header
                .child(div().flex_1())
                .child(
                    div()
                        .text_color(p.accent)
                        .text_size(px(12.))
                        .child(format!("{done}/{total}")),
                )
                .child(
                    text_button("queue-sort-cancel", ui.label("common.cancel"), p, false)
                        .px_2()
                        .cursor_pointer()
                        .on_click(cx.listener(|view, _, _, cx| view.cancel_queue_sort(cx))),
                );
        } else {
            header = header
                .child(
                    div()
                        .text_color(p.muted)
                        .text_size(px(12.))
                        .child(count.to_string()),
                )
                .child(div().flex_1());
            if self.playlist_ui.tab == Tab::History {
                if count > 0 {
                    header = header.child(command(
                        text_button(
                            "clear-recent",
                            ui.label("settings.playback.clearHistory"),
                            p,
                            false,
                        )
                        .px_2()
                        .text_size(px(12.)),
                        "clearHistory",
                        Value::Null,
                        true,
                        cx,
                    ));
                }
            } else {
                if self.playlist_ui.tab == Tab::All && count > 1 {
                    let open = self.playlist_ui.popup == Some(Popup::Sort);
                    let trigger =
                        self.queue_popup_button(Popup::Sort, "sort", "media.quickOpen.sort", cx);
                    header = header.child(dropdown(
                        trigger,
                        BUTTON,
                        DropdownEdge::Right,
                        open.then(|| self.queue_sort_menu(height, cx)),
                    ));
                }
                header = header
                    .child(button(
                        "appendFiles",
                        "folderAdd",
                        "contextMenu.appendFiles",
                        "appendFiles",
                        !self.picker_open,
                    ))
                    .child(button(
                        "appendFolder",
                        "folder",
                        "contextMenu.appendFolder",
                        "appendFolder",
                        !self.picker_open,
                    ));
            }
        }
        header.child(button(
            "hide-playlist",
            "close",
            "controls.hidePlaylist",
            "togglePlaylist",
            true,
        ))
    }

    fn queue_popup_button(
        &self,
        popup: Popup,
        glyph: &'static str,
        hint: &str,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let open = self.playlist_ui.popup == Some(popup);
        let name = self.ui.label(hint);
        let button = icon_button(glyph, glyph, self.palette, open)
            .size(BUTTON)
            .aria_label(name.clone())
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |view, _, _, cx| {
                    view.playlist_ui.popup = (!open).then_some(popup);
                    if !open && popup == Popup::Sort {
                        view.playlist_ui.sort_scroll.set_offset(Default::default());
                    }
                    cx.stop_propagation();
                    cx.notify();
                }),
            );
        if open {
            button
        } else {
            tooltip(button, name, self.palette)
        }
    }

    fn queue_popup(&self, height: Pixels, cx: &Context<Self>) -> Stateful<Div> {
        let p = self.palette;
        div()
            .id("playlist-options")
            .w(px(222.))
            .max_h(height)
            .rounded(px(12.))
            .border_1()
            .border_color(p.line)
            .p_1()
            .bg(p.popup_surface())
            .text_color(p.text)
            .shadow(p.elevation())
            .occlude()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(|view, _, _, cx| {
                if view.playlist_ui.close_popup() {
                    cx.notify();
                }
            }))
    }

    fn queue_sort_menu(&self, height: Pixels, cx: &Context<Self>) -> Stateful<Div> {
        let p = self.palette;
        let descending = self.playlist_ui.descending;
        let direction = div().flex().gap_1().h(px(30.)).children(
            [
                (false, "media.quickOpen.ascending"),
                (true, "media.quickOpen.descending"),
            ]
            .map(|(down, key)| {
                text_button(key, self.ui.label(key), p, descending == down)
                    .flex_1()
                    .min_w_0()
                    .px_1()
                    .text_size(px(12.))
                    .cursor_pointer()
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.playlist_ui.descending = down;
                        cx.notify();
                    }))
            }),
        );
        // Keep direction fixed and open on a whole number of rows. The thumb
        // makes the rest of the menu discoverable even on compact windows.
        let scroll = &self.playlist_ui.sort_scroll;
        let rows = ((f32::from(height) - 49.) / 32.).floor().max(1.);
        let list = div()
            .id("queue-sort-list")
            .max_h(px(rows * 32.))
            .pr_3()
            .overflow_y_scroll()
            .restrict_scroll_to_axis()
            .track_scroll(scroll)
            .children(
                QueueSort::ALL
                    .into_iter()
                    .filter(|by| {
                        !matches!(by, QueueSort::Recent | QueueSort::Unplayed)
                            || !self.controller.control_blocked()
                    })
                    .map(|by| {
                        row(by.label(), p, false)
                            .h(px(32.))
                            .text_size(px(13.))
                            .cursor_pointer()
                            .child(self.ui.label(by.label()))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.playlist_ui.close_popup();
                                if let Err(error) =
                                    view.sort_queue(by, descending && by != QueueSort::Shuffle, cx)
                                {
                                    view.controller.report_error(error);
                                    view.after_command(cx);
                                }
                                cx.notify();
                            }))
                    }),
            );
        self.queue_popup(height.max(px(81.)), cx)
            .child(direction)
            .child(div().mx_2().my_1().h(px(1.)).bg(p.line))
            .child(div().relative().child(list).child(scrollbar(
                "queue-sort-scroll",
                scroll.clone(),
                p,
            )))
    }

    fn playlist_row(
        &self,
        tab: Tab,
        index: usize,
        height: Pixels,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let ui = &self.ui;
        let p = self.palette;
        let title = |name: SharedString, duration: Option<f64>, i: usize| {
            let item = div()
                .id("entry-name")
                .h_full()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_ellipsis_middle()
                        .child(name.clone()),
                );
            self.with_media_details(
                item,
                MediaDetails {
                    name,
                    path: self
                        .controller
                        .playlist_path(tab == Tab::History, i)
                        .map(ToOwned::to_owned),
                    duration_ms: duration.map(|s| (s * 1000.).round() as u64),
                    size: None,
                },
                cx,
            )
        };
        if tab == Tab::History {
            let entry = ui.history.get(index)?;
            let item = row(("history", index), p, false)
                .w_full()
                .h(px(36.))
                .child(title(
                    entry.name.clone().into(),
                    Some(entry.duration),
                    index,
                ))
                .child(
                    div()
                        .flex_none()
                        .text_size(px(11.))
                        .text_color(p.muted)
                        .child(format!(
                            "{} / {}",
                            time(entry.position),
                            time(entry.duration)
                        )),
                );
            return Some(command(item, "historyItem", json!(index), true, cx));
        }
        let physical = if tab == Tab::Next {
            *ui.upcoming.get(index)?
        } else {
            index
        };
        let id = *ui.queue_ids.get(physical)?;
        let entry = ui.queue.get(physical)?;
        let active = ui.queue_index == Some(physical);
        let draggable = tab == Tab::All && ui.queue.len() > 1;
        let show_menu = !active || draggable;
        let name: SharedString = entry.name.clone().into();
        let duration = (active && ui.loaded).then_some(ui.duration);
        let mut item = row(("playlist-item", id), p, active)
            .w_full()
            .h(px(36.))
            .pl_1()
            .pr_0()
            .gap_1()
            .when(show_menu, |el| {
                el.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |view, _, _, cx| {
                        view.playlist_ui.popup = Some(Popup::Actions(id));
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
            });
        let number = div()
            .id("queue-index")
            .flex_none()
            .min_w(px(23.))
            .text_size(px(12.))
            .text_color(if active { p.accent } else { p.muted })
            .flex()
            .items_center()
            .justify_center()
            .h_full()
            .child((index + 1).to_string());
        if draggable {
            let drag = QueueDrag {
                id,
                label: name.clone(),
                palette: p,
            };
            item = item
                .child(
                    tooltip(number, ui.label("playlist.drag"), p)
                        .cursor(CursorStyle::OpenHand)
                        .on_drag(drag, |data, _, _, cx| cx.new(|_| data.clone())),
                )
                .drag_over::<QueueDrag>(move |style, data, _, _| {
                    if data.id == id {
                        style
                    } else {
                        style.bg(p.accent_soft).border_color(p.accent_border)
                    }
                })
                .on_drop(cx.listener(move |view, data: &QueueDrag, _, cx| {
                    if id != data.id
                        && let (Some(from), Some(to)) =
                            (view.queue_position(data.id), view.queue_position(id))
                    {
                        view.send("queueMove", json!([from, to]), cx);
                    }
                }));
        } else {
            item = item.child(number);
        }
        Some(
            item.child(
                title(name, duration, physical)
                    .cursor_pointer()
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if let Some(i) = view.queue_position(id) {
                            view.send("queueItem", json!(i), cx);
                        }
                    })),
            )
            .when(show_menu, |el| {
                let popup = Popup::Actions(id);
                let trigger = self.queue_popup_button(popup, "more", "iconNames.more", cx);
                let menu = (self.playlist_ui.popup == Some(popup))
                    .then(|| self.queue_actions(physical, id, tab, height, cx));
                el.child(dropdown(trigger, BUTTON, DropdownEdge::Right, menu))
            }),
        )
    }

    // A queue can be asynchronously reordered while a drag or popup is live.
    // Resolve the stable ID only for the action, never on the per-frame path.
    fn queue_position(&self, id: u64) -> Option<usize> {
        self.ui
            .queue_ids
            .iter()
            .position(|&candidate| candidate == id)
    }

    fn queue_actions(
        &self,
        index: usize,
        id: u64,
        tab: Tab,
        height: Pixels,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let other = self.ui.queue_index != Some(index);
        let entries = [
            ("playlist.playNext", "queueNext", "queuePlayNext", other, 0),
            (
                "layout.up",
                "chevronUp",
                "queueMove",
                tab == Tab::All && index > 0,
                -1,
            ),
            (
                "layout.down",
                "chevronDown",
                "queueMove",
                tab == Tab::All && index + 1 < self.ui.queue.len(),
                1,
            ),
            ("playlist.remove", "queueRemove", "queueRemove", other, 0),
        ];
        self.queue_popup(height, cx)
            .overflow_y_scroll()
            .restrict_scroll_to_axis()
            .children(entries.into_iter().filter(|entry| entry.3).map(
                |(label, glyph, command, _, offset)| {
                    row(label, p, false)
                        .text_size(px(13.))
                        .cursor_pointer()
                        .child(icon(glyph, p.accent, 15.))
                        .child(self.ui.label(label))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.playlist_ui.close_popup();
                            cx.notify();
                            let Some(from) = view.queue_position(id) else {
                                return;
                            };
                            if command == "queueMove" {
                                if let Some(to) = from.checked_add_signed(offset)
                                    && to < view.ui.queue.len()
                                {
                                    view.send(command, json!([from, to]), cx);
                                }
                            } else if view.ui.queue_index != Some(from) {
                                view.send(command, json!(from), cx);
                            }
                        }))
                },
            ))
    }
}
