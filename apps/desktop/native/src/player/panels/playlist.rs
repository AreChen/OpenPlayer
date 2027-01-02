//! Keep queue editing local to the view. Only the controller owns play order.
mod marquee;
mod reorder;

use super::{PlayerView, panel_bottom, time};
use crate::player::{
    media_selection::MediaSelection,
    player_view::{
        MediaDetails,
        controls::{DropdownEdge, dropdown, dropdown_max_height},
    },
    queue_sort::{QueueSort, QueueSortLabel},
    theme::{Palette, icon},
    ui_state::UiState,
    widgets::{command, icon_button, row, scrollbar, text_button, tooltip},
    window_layout::COMPACT_WIDTH,
};
use gpui::{
    Context, CursorStyle, Div, MouseButton, Pixels, Render, SharedString, Stateful, Window, div,
    prelude::*, px, uniform_list,
};
use openplayer_plugin_sdk::{MediaMenuOrigin, MediaMenuSelection};
use serde_json::{Value, json};
use std::rc::Rc;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    All,
    Next,
    History,
}

impl Tab {
    fn indices(self, ui: &UiState) -> impl Iterator<Item = usize> + '_ {
        let end = match self {
            Tab::All => ui.queue_ids.len(),
            Tab::Next => ui.upcoming.len(),
            Tab::History => 0,
        };
        (0..end).map(move |i| if self == Tab::Next { ui.upcoming[i] } else { i })
    }

    fn ids(self, ui: &UiState) -> impl Iterator<Item = u64> + '_ {
        self.indices(ui)
            .filter_map(|i| ui.queue_ids.get(i).copied())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Popup {
    Sort,
    Actions(u64),
}

#[derive(Default)]
pub(in crate::player) struct PlaylistUi {
    pub(in crate::player) pinned: bool,
    pub(in crate::player) drop_target: std::rc::Rc<std::cell::Cell<Option<gpui::HitboxId>>>,
    tab: Tab,
    scroll: gpui::UniformListScrollHandle,
    reorder: reorder::Reorder,
    marquee: Option<marquee::RangeDrag>,
    selection: MediaSelection<u64>,
    favorite_action: Option<bool>,
    plugin_selection: Option<Rc<MediaMenuSelection>>,
    popup: Option<Popup>,
    descending: bool,
    sort_scroll: gpui::ScrollHandle,
}

impl PlaylistUi {
    pub(in crate::player) fn show_saved_queue(&mut self) {
        self.tab = Tab::All;
        self.selection.clear();
        self.close_popup();
        self.scroll = Default::default();
    }

    #[cfg(all(test, windows))]
    pub(in crate::player) fn selection_probe(&self) -> (gpui::ScrollHandle, usize, bool) {
        (
            self.scroll.0.borrow().base_handle.clone(),
            self.selection.len(),
            self.popup.is_some(),
        )
    }

    pub(in crate::player) fn reconcile(&mut self, previous: &UiState, state: &UiState) {
        if !state.playlist || state.incognito != previous.incognito {
            self.pinned = false;
            self.selection.clear();
        } else if state.queue_revision != previous.queue_revision {
            self.selection.retain_visible(self.tab.ids(state));
        }
        if !state.playlist
            || state.incognito != previous.incognito
            || state.context.is_some()
            || previous.queue_revision != state.queue_revision
        {
            self.marquee = None;
            self.reorder = Default::default();
            self.close_popup();
        }
    }

    pub(in crate::player) fn close_popup(&mut self) -> bool {
        self.plugin_selection = None;
        self.popup.take().is_some()
    }

    pub(in crate::player) fn current_media_menu(&self, snapshot: &Rc<MediaMenuSelection>) -> bool {
        matches!(self.popup, Some(Popup::Actions(_)))
            && self
                .plugin_selection
                .as_ref()
                .is_some_and(|active| Rc::ptr_eq(active, snapshot))
    }
}

#[derive(Clone)]
struct QueueDrag {
    id: u64,
    tab: Tab,
    revision: u64,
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
    fn selected_queue_paths(&self) -> impl Iterator<Item = &std::path::Path> + '_ {
        self.playlist_ui
            .tab
            .indices(&self.ui)
            .filter(|&i| self.playlist_ui.selection.contains(self.ui.queue_ids[i]))
            .filter_map(|i| self.controller.playlist_path(false, i))
    }

    fn open_queue_actions(&mut self, id: u64) {
        if !self.playlist_ui.selection.contains(id) {
            self.playlist_ui.selection.select(id);
        }
        // Resolve favorites once when opening the menu, not on every video frame.
        self.playlist_ui.favorite_action = {
            let mut paths = self.selected_queue_paths().peekable();
            paths
                .peek()
                .is_some()
                .then(|| !paths.all(|p| self.controller.is_media_favorite(p)))
        };
        self.playlist_ui.plugin_selection = if self.has_media_menu() {
            Self::capture_media_menu(
                MediaMenuOrigin::Playlist,
                self.playlist_ui.selection.len(),
                self.selected_queue_paths(),
            )
        } else {
            None
        };
        self.playlist_ui.popup = Some(Popup::Actions(id));
    }

    fn remove_queue_selection(&mut self, cx: &mut Context<Self>) {
        self.playlist_ui.close_popup();
        let ids = self
            .playlist_ui
            .selection
            .ordered(self.playlist_ui.tab.ids(&self.ui))
            .collect::<Vec<_>>();
        match self.controller.remove_queue_items(&ids) {
            Ok(true) => self.playlist_ui.selection.clear(),
            Ok(false) => {}
            Err(error) => self.controller.report_error(error),
        }
        self.after_command(cx);
    }

    pub(in crate::player) fn playlist_selection_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let tab = self.playlist_ui.tab;
        if !self.ui.playlist
            || self.ui.panel.is_some()
            || self.has_playback_control_popup()
            || self.ui.context.is_some()
            || self.ui.stream.is_some()
            || self.playlist_ui.popup.is_some()
            || tab == Tab::History
            || event.keystroke.modifiers.alt
        {
            return false;
        }
        let modifiers = event.keystroke.modifiers;
        let extend = modifiers.control || modifiers.platform;
        let selection = &mut self.playlist_ui.selection;
        match event.keystroke.key.as_str() {
            "a" if extend && !modifiers.shift => selection.select_all(tab.ids(&self.ui)),
            "enter"
                if !extend
                    && !modifiers.shift
                    && self.playlist_focus.is_focused(window)
                    && !selection.is_empty() =>
            {
                if !event.is_held
                    && let Some(id) = selection.focus().filter(|&id| selection.contains(id))
                    && let Some(i) = self.queue_position(id)
                {
                    self.send("queueItem", json!(i), cx);
                }
            }
            "escape" if selection.len() > 1 => selection.clear(),
            "delete" if !extend && !modifiers.shift && !selection.is_empty() => {
                if !event.is_held {
                    self.remove_queue_selection(cx);
                }
            }
            key @ ("up" | "down") if modifiers.shift => {
                let focus = selection.focus().or_else(|| {
                    self.ui
                        .queue_index
                        .and_then(|i| self.ui.queue_ids.get(i).copied())
                });
                let mut visible = tab.ids(&self.ui);
                let Some(first) = visible.next() else {
                    return false;
                };
                let current = focus
                    .and_then(|id| tab.ids(&self.ui).position(|x| x == id))
                    .unwrap_or(0);
                if selection.focus().is_none() {
                    selection.select(tab.ids(&self.ui).nth(current).unwrap_or(first));
                }
                let target = if key == "up" {
                    current.saturating_sub(1)
                } else {
                    current + 1
                };
                if let Some(id) = tab.ids(&self.ui).nth(target) {
                    selection.extend_to(id, tab.ids(&self.ui), extend);
                    self.playlist_ui
                        .scroll
                        .scroll_to_item(target, gpui::ScrollStrategy::Nearest);
                }
            }
            _ => return false,
        }
        cx.notify();
        true
    }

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
            list.relative()
                .overflow_hidden()
                .track_focus(&self.playlist_focus)
                .on_drag_move(cx.listener(Self::move_queue_range))
                .on_drop(cx.listener(Self::finish_queue_range))
                .on_drag_move(cx.listener(Self::preview_queue_move))
                .on_drop(cx.listener(Self::drop_queue_move))
                .child(
                    uniform_list(
                        list_id,
                        count,
                        cx.processor(move |view, range: std::ops::Range<usize>, window, cx| {
                            view.playlist_ui.reorder.expire(cx.has_active_drag());
                            let frame = view.queue_move_frame(window, cx);
                            range
                                .filter_map(|index| {
                                    let item = view.playlist_row(tab, index, height, cx)?;
                                    Some(frame.row(item, index, view.palette))
                                })
                                .collect()
                        }),
                    )
                    .track_scroll(&self.playlist_ui.scroll)
                    .size_full(),
                )
                .children(self.queue_range_overlay(cx))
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
                            if view.playlist_ui.tab != target {
                                view.playlist_ui.marquee = None;
                                view.playlist_ui.reorder = Default::default();
                                view.playlist_ui.selection.clear();
                                view.playlist_ui.scroll = gpui::UniformListScrollHandle::new();
                            }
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
            .child(self.playlist_header(count, height, cx));
        if let Some(manager) = self.saved_manager(cx) {
            return panel.child(manager);
        }
        panel = panel.child(tabs);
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
        panel
            .child(list)
            .children(self.saved_footer(cx))
            .child(self.playlist_drop_overlay(window))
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
        let mut header = div()
            .flex()
            .items_center()
            .flex_none()
            .gap_1()
            .child(self.saved_title(cx));
        if self.saved_picker_open() {
            return header.child(div().flex_1()).child(
                text_button("saved-close", ui.label("common.cancel"), p, false)
                    .on_click(cx.listener(|v, _, w, cx| v.close_saved_picker(w, cx))),
            );
        }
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
                .child(div().text_color(p.muted).text_size(px(12.)).child(
                    if self.playlist_ui.selection.len() > 1 {
                        format!("{} / {count}", self.playlist_ui.selection.len())
                    } else {
                        count.to_string()
                    },
                ))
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
        let hint = ui.label(if self.playlist_ui.pinned {
            "playlist.unpin"
        } else {
            "playlist.pin"
        });
        header
            .child(command(
                tooltip(
                    icon_button("pin-playlist", "pin", p, self.playlist_ui.pinned)
                        .aria_label(hint.clone())
                        .size(BUTTON),
                    hint,
                    p,
                ),
                "togglePlaylistPin",
                Value::Null,
                true,
                cx,
            ))
            .child(button(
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
                    if !open && let Popup::Actions(id) = popup {
                        view.open_queue_actions(id);
                    } else {
                        view.playlist_ui.close_popup();
                        view.playlist_ui.popup = (!open).then_some(popup);
                    }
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
            .on_mouse_down_out(cx.listener(|view, _, window, cx| {
                if view.playlist_ui.close_popup() {
                    // Capture runs before the video surface sees this press.
                    // Don't let a pinned list's menu dismissal toggle playback.
                    window.prevent_default();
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
            return Some(item.cursor_pointer().on_click(cx.listener(
                move |v, e: &gpui::ClickEvent, _, cx| {
                    if e.standard_click() && e.click_count() == 2 {
                        v.send("historyItem", json!(index), cx);
                    }
                },
            )));
        }
        let physical = if tab == Tab::Next {
            *ui.upcoming.get(index)?
        } else {
            index
        };
        let id = *ui.queue_ids.get(physical)?;
        let entry = ui.queue.get(physical)?;
        let active = ui.queue_index == Some(physical);
        let draggable = if tab == Tab::Next {
            ui.upcoming.len()
        } else {
            ui.queue.len()
        } > 1;
        let selected = self.playlist_ui.selection.contains(id);
        let name: SharedString = entry.name.clone().into();
        let duration = (active && ui.loaded).then_some(ui.duration);
        let item = row(
            ("playlist-item", id),
            p,
            selected || (active && self.playlist_ui.selection.is_empty()),
        )
        .w_full()
        .h(px(36.))
        .pl_1()
        .pr_0()
        .gap_1()
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |view, _, _, cx| {
                view.open_queue_actions(id);
                cx.stop_propagation();
                cx.notify();
            }),
        );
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
            .when(selected, |el| el.child(icon("check", p.accent, 14.)))
            .when(!selected, |el| el.child((index + 1).to_string()))
            .on_click(cx.listener(move |v, event: &gpui::ClickEvent, w, cx| {
                if event.standard_click() {
                    v.playlist_focus.focus(w, cx);
                    if event.modifiers().shift {
                        v.playlist_ui.selection.extend_to(id, tab.ids(&v.ui), true);
                    } else {
                        v.playlist_ui.selection.toggle(id);
                    }
                    cx.notify();
                }
            }));
        let drag = draggable.then(|| QueueDrag {
            id,
            tab,
            revision: ui.queue_revision,
            label: if selected && self.playlist_ui.selection.len() > 1 {
                format!("{} × {}", self.playlist_ui.selection.len(), name).into()
            } else {
                name.clone()
            },
            palette: p,
        });
        let number = number.when_some(drag.clone(), |number, drag| {
            tooltip(number, ui.label("playlist.drag"), p)
                .cursor(CursorStyle::OpenHand)
                .on_drag(drag, |data, _, _, cx| cx.new(|_| data.clone()))
        });
        Some(
            item.child(number)
                .child(
                    title(name, duration, physical)
                        .cursor_pointer()
                        // Keep the pending click and the drag on one GPUI element.
                        // Crossing the drag threshold cancels that click.
                        .when_some(drag.filter(|_| selected), |item, drag| {
                            item.on_drag(drag, |data, _, _, cx| cx.new(|_| data.clone()))
                        })
                        .when(draggable && !selected, |item| {
                            item.on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |v, event: &gpui::MouseDownEvent, w, cx| {
                                    v.begin_queue_range(index, event, w, cx);
                                }),
                            )
                            .on_drag(
                                marquee::RangeToken(id, ui.queue_revision),
                                |data, _, _, cx| cx.new(|_| *data),
                            )
                        })
                        .on_click(cx.listener(
                            move |view, event: &gpui::ClickEvent, window, cx| {
                                if !event.standard_click() {
                                    return;
                                }
                                let Some(i) = view.queue_position(id) else {
                                    return;
                                };
                                view.playlist_focus.focus(window, cx);
                                view.playlist_ui.marquee = None;
                                let modifiers = event.modifiers();
                                let additive = modifiers.control || modifiers.platform;
                                let selection = &mut view.playlist_ui.selection;
                                if (modifiers.shift || additive)
                                    && selection.focus().is_none()
                                    && tab == Tab::All
                                    && let Some(active) = view.ui.queue_id()
                                    && active != id
                                {
                                    selection.select(active);
                                }
                                if modifiers.shift {
                                    selection.extend_to(id, tab.ids(&view.ui), additive);
                                } else if additive {
                                    selection.toggle(id);
                                } else {
                                    let play = event.click_count() == 2 && selection.contains(id);
                                    selection.select(id);
                                    if play {
                                        view.send("queueItem", json!(i), cx);
                                    }
                                }
                                cx.notify();
                            },
                        )),
                )
                .map(|el| {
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
        let single = self.playlist_ui.selection.len() <= 1;
        let entries = [
            (
                "playlist.playNext",
                "queueNext",
                "queuePlayNext",
                other && single,
                0,
            ),
            (
                "layout.up",
                "chevronUp",
                "queueMove",
                single && tab == Tab::All && index > 0,
                -1,
            ),
            (
                "layout.down",
                "chevronDown",
                "queueMove",
                single && tab == Tab::All && index + 1 < self.ui.queue.len(),
                1,
            ),
            (
                if single {
                    "playlist.remove"
                } else {
                    "playlist.removeSelected"
                },
                "queueRemove",
                "queueRemove",
                true,
                0,
            ),
        ];
        self.queue_popup(height, cx)
            .overflow_y_scroll()
            .restrict_scroll_to_axis()
            .when(
                single && self.controller.playlist_path(false, index).is_some(),
                |el| {
                    el.child(
                        row("queue-properties", p, false)
                            .text_size(px(13.))
                            .cursor_pointer()
                            .child(icon("info", p.accent, 15.))
                            .child(self.ui.label("media.quickOpen.properties"))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.playlist_ui.close_popup();
                                if let Some(i) = view.queue_position(id)
                                    && let Some(path) = view
                                        .controller
                                        .playlist_path(false, i)
                                        .map(std::path::Path::to_owned)
                                {
                                    view.open_quick_media_properties(path, cx);
                                }
                                cx.notify();
                            })),
                    )
                },
            )
            .when_some(self.playlist_ui.favorite_action, |el, favorite| {
                let label = if favorite {
                    "media.quickOpen.favoriteMedia"
                } else {
                    "media.quickOpen.unfavoriteMedia"
                };
                el.child(
                    row("queue-favorite", p, false)
                        .text_size(px(13.))
                        .cursor_pointer()
                        .child(icon("bookmark", p.accent, 15.))
                        .child(self.ui.label(label))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.playlist_ui.close_popup();
                            let paths = view
                                .selected_queue_paths()
                                .map(std::path::Path::to_owned)
                                .collect();
                            view.controller.set_media_favorites(paths, favorite);
                            cx.notify();
                        })),
                )
            })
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
                            if command == "queueRemove" {
                                view.remove_queue_selection(cx);
                            } else if command == "queueMove" {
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
            .when_some(
                self.playlist_ui.plugin_selection.as_ref(),
                |el, selection| el.children(self.media_menu_rows(selection, true, cx)),
            )
    }
}
