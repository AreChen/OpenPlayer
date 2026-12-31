use std::{cell::Cell, ops::Range, rc::Rc};

use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, Div, FontWeight, MouseButton, MouseDownEvent,
    ObjectFit, Pixels, Point, Rgba, Stateful, StyledImage, UniformListDecoration, WeakEntity,
    Window, canvas, div, img, prelude::*, px, relative, rgb, rgba, uniform_list,
};

use super::super::{
    DirectoryEntries, Entry, EntryKind, PlayerView, motion::ListingFrame, previews,
};
use crate::player::{
    browser_options::Category,
    player_view::{MediaDetails, media_details::duration_label, media_properties::file_size},
    theme::{Palette, icon},
    widgets::button_feedback,
};

const CONTENT_PADDING: f32 = 16.;
const CARD_GAP: f32 = 12.;
const ROW_GAP: f32 = 4.;
const ROW_THUMBNAIL: f32 = 42.;

fn list_check(palette: Palette, selected: bool) -> Div {
    div()
        .size(px(16.))
        .rounded(px(4.))
        .flex()
        .items_center()
        .justify_center()
        .border_1()
        .border_color(Rgba {
            a: 0.48,
            ..palette.faint
        })
        .when(selected, |mark| {
            mark.bg(palette.accent)
                .border_color(palette.accent)
                .child(icon("check", palette.on_accent, 13.))
        })
}

fn list_row(row: Stateful<Div>, palette: Palette, selected: bool) -> Stateful<Div> {
    let row = row
        .items_center()
        .gap(px(10.))
        .pl(px(6.))
        .pr(px(6.))
        .rounded(px(9.))
        .active(move |s| s.bg(palette.pressed));
    if selected {
        row.bg(palette.selected_control())
            .hover(move |s| s.bg(palette.selected.unwrap_or(palette.accent_muted)))
    } else {
        row.bg(palette.control).hover(move |s| s.bg(palette.line))
    }
}

pub(super) fn grid_columns(width: f32) -> usize {
    ((width - CONTENT_PADDING * 2.) / 178.)
        .floor()
        .clamp(1., 5.) as usize
}

impl PlayerView {
    pub(super) fn quick_contents(
        &self,
        width: f32,
        listing: ListingFrame,
        cx: &Context<Self>,
    ) -> Div {
        let picker = self.quick_open.as_ref().expect("browser is open");
        let root = div()
            .relative()
            .top(px(listing.offset))
            .opacity(listing.opacity)
            .flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden();
        match picker.visible_entries() {
            DirectoryEntries::Ready(entries) if !entries.is_empty() => {
                let content_width = width - CONTENT_PADDING * 2.;
                let list = picker.list_view;
                let columns = if list { 1 } else { grid_columns(width) };
                let card_width = (content_width - CARD_GAP * (columns - 1) as f32) / columns as f32;
                let preview_height = if list {
                    ROW_THUMBNAIL
                } else {
                    (card_width * 0.57).clamp(68., 120.)
                };
                root.child(
                    uniform_list(
                        if list { "quick-list" } else { "quick-grid" },
                        entries.len().div_ceil(columns),
                        cx.processor(move |view, range, _, cx| {
                            view.quick_grid_rows(range, columns, preview_height, listing, cx)
                        }),
                    )
                    .with_decoration(VisiblePreviews {
                        columns,
                        view: cx.weak_entity(),
                    })
                    .track_scroll(&picker.scroll)
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .pt(px(CONTENT_PADDING))
                    .px(px(CONTENT_PADDING))
                    .pb(px(CONTENT_PADDING - if list { ROW_GAP } else { CARD_GAP })),
                )
                .child(
                    crate::player::widgets::scrollbar(
                        "quick-grid-scrollbar",
                        picker.scroll.0.borrow().base_handle.clone(),
                        self.palette,
                    )
                    .top(px(14.))
                    .bottom(px(12.)),
                )
            }
            status => {
                let search_progress = picker
                    .search
                    .as_ref()
                    .and_then(|search| search.progress())
                    .filter(|(checked, _)| *checked > 0);
                let (glyph, key) = match status {
                    DirectoryEntries::Loading if picker.showing_search_results() => {
                        ("search", "media.quickOpen.searching")
                    }
                    DirectoryEntries::Unreadable if picker.showing_search_results() => {
                        ("info", "media.quickOpen.searchUnreadable")
                    }
                    DirectoryEntries::Ready(_) if picker.showing_search_results() => {
                        ("search", "media.quickOpen.searchEmpty")
                    }
                    DirectoryEntries::Loading => ("folder", "media.quickOpen.loading"),
                    DirectoryEntries::Unreadable => ("info", "media.quickOpen.unreadable"),
                    DirectoryEntries::Ready(_)
                        if picker.show_media_favorites
                            && picker.filter.category == Category::All =>
                    {
                        ("bookmark", "media.quickOpen.emptyMediaFavorites")
                    }
                    DirectoryEntries::Ready(_) => ("folder", "media.quickOpen.empty"),
                };
                root.items_center().justify_center().child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_3()
                        .text_size(px(13.))
                        .text_color(self.palette.muted)
                        .child(icon(glyph, self.palette.faint, 34.))
                        .child(self.ui.label(key))
                        .when_some(search_progress, |el, (checked, matches)| {
                            el.child(
                                div().text_size(px(12.)).child(
                                    self.ui
                                        .label("media.quickOpen.searchProgress")
                                        .replace("{checked}", &checked.to_string())
                                        .replace("{matches}", &matches.to_string()),
                                ),
                            )
                        }),
                )
            }
        }
    }

    fn quick_grid_rows(
        &self,
        rows: Range<usize>,
        columns: usize,
        preview_height: f32,
        listing: ListingFrame,
        cx: &Context<Self>,
    ) -> Vec<Div> {
        let Some(picker) = &self.quick_open else {
            return Vec::new();
        };
        let DirectoryEntries::Ready(entries) = picker.visible_entries() else {
            return Vec::new();
        };
        let row_extra = if picker.showing_search_results() {
            17.
        } else {
            0.
        };
        let (height, gap) = if picker.list_view {
            (ROW_THUMBNAIL + 12. + ROW_GAP, ROW_GAP)
        } else {
            (preview_height + 64. + row_extra, CARD_GAP)
        };
        rows.map(|row_index| {
            let cards = (row_index * columns..(row_index + 1) * columns).map(|index| {
                if let Some(entry) = entries.get(index) {
                    self.quick_card(
                        index,
                        entry,
                        picker.selected.contains(&index),
                        preview_height,
                        cx,
                    )
                    .opacity(listing.card_opacity(index))
                    .into_any_element()
                } else {
                    div().flex_1().min_w_0().into_any_element()
                }
            });
            div()
                .flex()
                .w_full()
                .min_w_0()
                .h(px(height))
                .gap(px(CARD_GAP))
                .pb(px(gap))
                .children(cards)
        })
        .collect()
    }

    fn quick_card(
        &self,
        index: usize,
        entry: &Entry,
        selected: bool,
        preview_height: f32,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let palette = self.palette;
        let picker = self.quick_open.as_ref().expect("browser is open");
        let list = picker.list_view;
        let location = picker.showing_search_results().then(|| {
            entry
                .path
                .parent()
                .and_then(|parent| parent.strip_prefix(&picker.directory).ok())
                .filter(|parent| !parent.as_os_str().is_empty())
                .map_or_else(
                    || self.ui.label("media.quickOpen.currentFolder"),
                    |parent| parent.to_string_lossy().into_owned().into(),
                )
        });
        let previewable = entry.kind == EntryKind::Video && previews::supports_preview(&entry.path);
        let show_bookmark = entry.kind.is_media()
            && !picker.show_media_favorites
            && self.quick_media_is_favorite(&entry.path);
        let context_path = entry.path.clone();
        let search_path = location.as_ref().map(|_| entry.path.clone());
        let is_directory = entry.kind == EntryKind::Folder;
        let entry_kind = entry.kind;
        let kind = if is_directory {
            self.ui.label("media.quickOpen.folder")
        } else {
            entry
                .path
                .extension()
                .and_then(|value| value.to_str())
                .map_or_else(
                    || self.ui.label("media.quickOpen.file"),
                    |ext| ext.to_uppercase().into(),
                )
        };
        let thumbnail = previewable
            .then(|| self.quick_thumbnail(&entry.path))
            .flatten();
        let duration_ms = thumbnail.as_ref().and_then(|cover| cover.info.duration_ms);
        let duration = duration_ms.and_then(duration_label);
        let preview = div()
            .relative()
            .when_else(list, |el| el.w(px(75.)), |el| el.w_full())
            .h(px(preview_height))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .rounded(px(8.))
            .bg(if is_directory {
                palette.accent_soft
            } else {
                palette.control
            })
            .child(if let Some(thumbnail) = thumbnail {
                img(thumbnail.image)
                    .size_full()
                    .object_fit(ObjectFit::Cover)
                    .rounded(px(8.))
                    .into_any_element()
            } else {
                icon(
                    entry_kind.glyph(),
                    if is_directory {
                        palette.accent
                    } else {
                        palette.faint
                    },
                    if list { 22. } else { 34. },
                )
                .into_any_element()
            })
            .when_some(duration.as_ref().filter(|_| !list), |el, label| {
                el.child(
                    div()
                        .absolute()
                        .bottom_2()
                        .right_2()
                        .px(px(5.))
                        .py(px(1.))
                        .rounded(px(5.))
                        .bg(rgba(0x090b10bb))
                        .text_color(rgb(0xffffff))
                        .text_size(px(11.))
                        .line_height(px(15.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(label.clone()),
                )
            })
            .when(self.quick_hovering(&entry.path), |el| {
                let bounds: Rc<Cell<Bounds<Pixels>>> = Rc::default();
                let measured = bounds.clone();
                let path = entry.path.clone();
                el.child(
                    canvas(move |rect, _, _| measured.set(rect), |_, _, _, _| {})
                        .absolute()
                        .inset_0()
                        .size_full(),
                )
                .on_mouse_move(cx.listener(move |view, event, _, cx| {
                    view.quick_preview_scrub(&path, bounds.get(), event, cx);
                }))
            })
            .when_some(self.quick_hover_progress(&entry.path), |el, fraction| {
                el.child(
                    div()
                        .absolute()
                        .left_2()
                        .right_2()
                        .bottom_1()
                        .h(px(2.))
                        .rounded_full()
                        .bg(palette.accent_soft)
                        .child(
                            div()
                                .h_full()
                                .w(relative(fraction))
                                .rounded_full()
                                .bg(palette.accent),
                        ),
                )
            })
            .when(selected && !list, |el| {
                el.child(
                    div()
                        .absolute()
                        .top_2()
                        .right_2()
                        .size(px(20.))
                        .rounded(px(6.))
                        .bg(palette.accent)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon("check", palette.on_accent, 13.)),
                )
            });
        let title = div()
            .truncate()
            .text_ellipsis_middle()
            .text_size(px(13.))
            .font_weight(FontWeight::MEDIUM)
            .child(entry.name.clone());
        let details = if list {
            let mut info = kind.to_string();
            for part in [duration, entry.size.map(file_size)].into_iter().flatten() {
                info.push_str("  ·  ");
                info.push_str(&part);
            }
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(title)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_size(px(11.))
                        .text_color(palette.muted)
                        .child(div().truncate().child(info))
                        .when_some(location, |el, path| {
                            el.child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_ellipsis_start()
                                    .text_color(palette.faint)
                                    .child(path),
                            )
                        }),
                )
        } else {
            div()
                .px_2()
                .py_1()
                .flex()
                .flex_col()
                .min_w_0()
                .child(title)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .min_w_0()
                        .text_size(px(11.))
                        .text_color(palette.muted)
                        .child(div().truncate().child(kind))
                        .when(show_bookmark, |el| {
                            el.child(icon("bookmark", palette.accent, 12.))
                        }),
                )
                .when_some(location, |el, location| {
                    el.child(
                        div()
                            .truncate()
                            .text_size(px(11.))
                            .text_color(palette.faint)
                            .child(location),
                    )
                })
        };
        let card = div()
            .id(crate::player::widgets::item_id(
                "quick-entry",
                &entry.path.to_string_lossy(),
            ))
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .when_else(
                list,
                |el| list_row(el, palette, selected),
                |el| {
                    button_feedback(
                        el.flex_col()
                            .rounded(px(11.))
                            .border_1()
                            .border_color(if selected {
                                palette.accent_border
                            } else {
                                palette.line
                            })
                            .bg(if selected {
                                palette.accent_soft
                            } else {
                                palette.control
                            }),
                        palette,
                    )
                },
            )
            .when(entry_kind != EntryKind::Other, |el| el.cursor_pointer())
            .child(preview)
            .child(details)
            .when(list && show_bookmark, |el| {
                el.child(icon("bookmark", palette.accent, 14.))
            })
            .when(list && entry_kind.is_media(), |el| {
                let path = search_path.clone();
                el.child(
                    div()
                        .id("select")
                        .flex_none()
                        .w(px(32.))
                        .h_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(list_check(palette, selected))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            // Rapid toggles on the checkbox must never open the file.
                            cx.stop_propagation();
                            view.click_quick_entry(index, path.as_deref(), false, cx);
                        })),
                )
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |view, event: &MouseDownEvent, _, cx| {
                    view.show_quick_entry_context(
                        context_path.clone(),
                        entry_kind,
                        event.position,
                        cx,
                    );
                    cx.stop_propagation();
                }),
            )
            .on_click(cx.listener(move |view, event: &ClickEvent, _, cx| {
                view.click_quick_entry(index, search_path.as_deref(), event.click_count() > 1, cx);
            }));
        let card = self.with_media_details(
            card,
            MediaDetails {
                name: entry.name.clone(),
                path: entry_kind.is_media().then(|| entry.path.clone()),
                duration_ms,
                size: entry.size,
            },
            cx,
        );
        if previewable {
            let path = entry.path.clone();
            card.on_hover(cx.listener(move |view, entered: &bool, window, cx| {
                view.quick_preview_hover(&path, *entered, f32::from(window.mouse_position().x), cx);
            }))
        } else {
            card
        }
    }
}

struct VisiblePreviews {
    columns: usize,
    view: WeakEntity<PlayerView>,
}

impl UniformListDecoration for VisiblePreviews {
    fn compute(
        &self,
        visible: Range<usize>,
        _: Bounds<Pixels>,
        _: Point<Pixels>,
        _: Pixels,
        _: usize,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let start = visible.start * self.columns;
        let end = visible.end * self.columns;
        let view = self.view.clone();
        window.defer(cx, move |_, cx| {
            let _ = view.update(cx, |view, cx| {
                view.queue_quick_thumbnails(start..end, cx);
            });
        });
        div().into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::duration_label;

    #[test]
    fn duration_badge_handles_missing_subsecond_and_long_media() {
        assert_eq!(duration_label(0), None);
        assert_eq!(duration_label(713).as_deref(), Some("0:01"));
        assert_eq!(duration_label(3_599_900).as_deref(), Some("59:59"));
        assert_eq!(duration_label(3_600_000).as_deref(), Some("1:00:00"));
        assert_eq!(duration_label(37_234_000).as_deref(), Some("10:20:34"));
    }
}
