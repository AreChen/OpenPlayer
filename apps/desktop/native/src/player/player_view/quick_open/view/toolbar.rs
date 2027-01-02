use gpui::{
    Context, Div, ElementId, MouseButton, Pixels, Rgba, SharedString, Stateful, Window, div,
    prelude::*, px,
};
use gpui_ce_motion::Frame;

use super::{
    super::{PlayerView, QuickOpenMode},
    quick_tooltip,
};
use crate::player::{
    browser_options::{Category, SortBy},
    player_view::controls::{DropdownEdge, dropdown, dropdown_max_height},
    theme::icon,
    widgets::{icon_button_box, row},
};

const BUTTON_HEIGHT: Pixels = px(30.);

fn option_spacing(limit: Pixels, count: usize) -> (Pixels, Pixels) {
    let divider_margin = if limit < px(200.) { px(1.) } else { px(4.) };
    // Reserve the border, padding, a divider and a pixel for rounding.
    let available = limit - px(12.) - divider_margin * 2.;
    (
        (available / count as f32).clamp(px(22.), px(30.)),
        divider_margin,
    )
}

#[derive(Clone, Copy, PartialEq)]
pub(in crate::player::player_view::quick_open) enum ToolbarMenu {
    Sort,
    Category,
    Selection,
}

#[derive(Clone, Copy)]
enum Choice {
    SortBy(SortBy),
    Descending(bool),
    Category(Category),
}

impl Choice {
    fn label(self) -> &'static str {
        match self {
            Self::SortBy(SortBy::Name) => "media.quickOpen.sortName",
            Self::SortBy(SortBy::Smart) => "queueSort.smart",
            Self::SortBy(SortBy::Pinyin) => "queueSort.pinyin",
            Self::SortBy(SortBy::Episode) => "queueSort.episode",
            Self::SortBy(SortBy::Type) => "media.quickOpen.sortType",
            Self::SortBy(SortBy::Modified) => "media.quickOpen.sortModified",
            Self::SortBy(SortBy::Size) => "media.quickOpen.sortSize",
            Self::Descending(false) => "media.quickOpen.ascending",
            Self::Descending(true) => "media.quickOpen.descending",
            Self::Category(Category::All) => "media.quickOpen.categoryAll",
            Self::Category(Category::Video) => "media.quickOpen.categoryVideo",
            Self::Category(Category::Audio) => "media.quickOpen.categoryAudio",
            Self::Category(Category::Folders) => "media.quickOpen.categoryFolders",
        }
    }
}

impl PlayerView {
    pub(super) fn quick_toolbar(
        &self,
        width: f32,
        motion: Frame,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let compact = width < 530.;
        let picker = self.quick_open.as_ref().expect("browser is open");
        let sort_label: SharedString = format!(
            "{} · {}",
            self.ui.label("media.quickOpen.sort"),
            self.ui.label(Choice::SortBy(picker.sort.by).label())
        )
        .into();
        let category_label: SharedString = format!(
            "{} · {}",
            self.ui.label("media.quickOpen.category"),
            self.ui
                .label(Choice::Category(picker.filter.category).label())
        )
        .into();
        let palette = self.palette;
        let button = |kind, id, glyph, label, active| {
            let trigger = self
                .quick_toolbar_button(id, glyph, label, active, compact)
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.open_quick_toolbar(kind, cx);
                }));
            let panel = (picker.toolbar_menu == Some(kind))
                .then(|| self.quick_toolbar_menu(kind, motion, window, cx));
            dropdown(trigger, BUTTON_HEIGHT, DropdownEdge::Left, panel).flex_none()
        };
        let only_media = self
            .quick_toolbar_button(
                "quick-only-media",
                "filter",
                self.ui.label("media.quickOpen.onlyMedia"),
                picker.filter.only_media,
                width < 320.,
            )
            .on_click(cx.listener(|view, _, _, cx| {
                if let Some(picker) = &mut view.quick_open {
                    picker.filter.only_media = !picker.filter.only_media;
                    if picker.filter.only_media && picker.filter.category == Category::Folders {
                        picker.filter.category = Category::All;
                    }
                    view.save_quick_listing_options(cx);
                    view.refresh_quick_listing(true, cx);
                }
            }));
        let sort = button(ToolbarMenu::Sort, "quick-sort", "sort", sort_label, false);
        let category = button(
            ToolbarMenu::Category,
            "quick-category",
            "category",
            category_label,
            picker.filter.category != Category::All,
        );
        let layouts = [
            (false, "gridView", "media.quickOpen.gridView"),
            (true, "listView", "media.quickOpen.listView"),
        ];
        let switcher = div()
            .flex()
            .flex_none()
            .gap(px(2.))
            .rounded(px(9.))
            .border_1()
            .border_color(palette.line)
            .p(px(2.))
            .children(layouts.into_iter().filter_map(|(list, glyph, key)| {
                let active = picker.list_view == list;
                if active && width < 250. {
                    return None;
                }
                let button = icon_button_box(glyph, palette, active)
                    .w(px(30.))
                    .h(px(24.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .child(icon(
                        glyph,
                        if active {
                            palette.accent
                        } else {
                            palette.muted
                        },
                        16.,
                    ))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.set_quick_layout(list, width, cx);
                    }));
                Some(quick_tooltip(button, self.ui.label(key), palette))
            }));
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .px_3()
            .py_1()
            .border_b_1()
            .border_color(palette.line)
            .child(sort)
            .when(picker.mode != QuickOpenMode::AppendFolder, |el| {
                el.child(category)
                    .when(!picker.show_media_favorites, |el| el.child(only_media))
            })
            .child(div().flex_1())
            .child(switcher)
    }

    fn set_quick_layout(&mut self, list: bool, width: f32, cx: &mut Context<Self>) {
        let Some(picker) = &mut self.quick_open else {
            return;
        };
        if picker.list_view == list {
            return;
        }
        let columns = super::grid::grid_columns(width);
        let (from, to) = if list { (columns, 1) } else { (1, columns) };
        let scroll = picker.scroll.0.borrow().base_handle.clone();
        // The top padding can expose a sliver of the previous row. Counting
        // that row would move us up on every round trip between layouts.
        let first = scroll.bounds_for_item(0).map_or(0, |bounds| {
            (-f32::from(scroll.offset().y) / f32::from(bounds.size.height).max(1.)).round() as usize
        });
        let visible = scroll.top_item() * from..(scroll.bottom_item() + 1) * from;
        let selected = picker.selected.ordered(visible).next();
        let (target, strategy) = match selected {
            Some(index) => (index / to, gpui::ScrollStrategy::Center),
            None => (first * from / to, gpui::ScrollStrategy::Top),
        };
        picker.list_view = list;
        picker.marquee = None;
        picker.scroll = gpui::UniformListScrollHandle::new();
        if target > 0 {
            picker.scroll.scroll_to_item_strict(target, strategy);
        }
        self.save_quick_listing_options(cx);
        cx.notify();
    }

    fn quick_toolbar_button(
        &self,
        id: impl Into<ElementId>,
        glyph: &'static str,
        label: SharedString,
        active: bool,
        compact: bool,
    ) -> Stateful<Div> {
        let palette = self.palette;
        let button = icon_button_box(id, palette, active)
            .h(BUTTON_HEIGHT)
            .border_color(if active {
                palette.accent_border
            } else {
                palette.line
            })
            .text_size(px(12.))
            .cursor_pointer()
            .child(icon(glyph, palette.accent, 15.))
            .when(!compact, |el| {
                el.w_auto()
                    .px_2()
                    .gap(px(5.))
                    .text_color(if active { palette.accent } else { palette.text })
                    .child(label.clone())
            });
        quick_tooltip(button, label, palette)
    }

    pub(super) fn quick_append_menu(&self, enabled: bool, cx: &Context<Self>) -> Div {
        let p = self.palette;
        let open = self
            .quick_open
            .as_ref()
            .is_some_and(|picker| picker.toolbar_menu == Some(ToolbarMenu::Selection));
        let label = self.ui.label("playlist.append");
        let trigger = crate::player::widgets::text_button_content(
            "quick-append-options",
            icon("chevronUp", p.accent, 14.),
            p,
            true,
        )
        .rounded_l_none()
        .px_2()
        .aria_label(label.clone())
        .when(!enabled, |el| el.opacity(0.42))
        .when(enabled, |el| {
            el.cursor_pointer().on_click(
                cx.listener(|view, _, _, cx| view.open_quick_toolbar(ToolbarMenu::Selection, cx)),
            )
        });
        let panel = open.then(|| {
            div()
                .p_1()
                .bg(Rgba { a: 1., ..p.strong })
                .border_1()
                .border_color(p.line)
                .rounded(px(12.))
                .shadow_lg()
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    row("quick-append-option", p, false)
                        .cursor_pointer()
                        .text_size(px(13.))
                        .child(icon("folderAdd", p.accent, 15.))
                        .child(label.clone())
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.close_quick_toolbar(cx);
                            if enabled {
                                view.submit_quick_selection(true, cx);
                            }
                            cx.stop_propagation();
                        })),
                )
        });
        dropdown(
            quick_tooltip(trigger, label, p),
            BUTTON_HEIGHT,
            DropdownEdge::Right,
            panel,
        )
    }

    fn open_quick_toolbar(&mut self, kind: ToolbarMenu, cx: &mut Context<Self>) {
        if let Some(picker) = &mut self.quick_open {
            picker.context = None;
            picker.toolbar_menu = Some(kind);
            cx.notify();
        }
    }

    fn close_quick_toolbar(&mut self, cx: &mut Context<Self>) {
        if let Some(picker) = &mut self.quick_open {
            picker.toolbar_menu = None;
            cx.notify();
        }
    }

    pub(super) fn quick_toolbar_dismiss(&self, cx: &Context<Self>) -> Div {
        div()
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, _, _, cx| {
                    view.close_quick_toolbar(cx);
                    cx.stop_propagation();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|view, _, _, cx| {
                    view.close_quick_toolbar(cx);
                    cx.stop_propagation();
                }),
            )
    }

    fn quick_toolbar_menu(
        &self,
        menu: ToolbarMenu,
        motion: Frame,
        window: &Window,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let picker = self.quick_open.as_ref().expect("browser is open");
        let palette = self.palette;
        let sort = [
            Choice::SortBy(SortBy::Smart),
            Choice::SortBy(SortBy::Name),
            Choice::SortBy(SortBy::Episode),
            Choice::SortBy(SortBy::Pinyin),
            Choice::SortBy(SortBy::Type),
            Choice::SortBy(SortBy::Modified),
            Choice::SortBy(SortBy::Size),
            Choice::Descending(false),
            Choice::Descending(true),
        ];
        let categories = [
            Choice::Category(Category::All),
            Choice::Category(Category::Video),
            Choice::Category(Category::Audio),
            Choice::Category(Category::Folders),
        ];
        let options: &[Choice] = match menu {
            ToolbarMenu::Sort => &sort,
            ToolbarMenu::Category => &categories,
            ToolbarMenu::Selection => unreachable!("selection actions have a footer menu"),
        };
        let limit = dropdown_max_height(window.viewport_size().height, BUTTON_HEIGHT);
        let (row_height, divider_margin) = option_spacing(limit, options.len());
        div()
            .id("quick-toolbar-options")
            .relative()
            .top(px(motion.target().y_px() * 0.5))
            .opacity(0.9 + motion.target().alpha() * 0.1)
            .w(px(172.))
            .max_h(limit)
            .overflow_y_scroll()
            .restrict_scroll_to_axis()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .p(px(4.))
            .bg(Rgba {
                a: 1.,
                ..palette.strong
            })
            .border_1()
            .border_color(palette.line)
            .rounded(px(12.))
            .shadow_lg()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .children(options.iter().copied().enumerate().map(|(index, choice)| {
                let active = match choice {
                    Choice::SortBy(by) => picker.sort.by == by,
                    Choice::Descending(descending) => picker.sort.descending == descending,
                    Choice::Category(category) => picker.filter.category == category,
                };
                div()
                    .when(matches!(choice, Choice::Descending(false)), |el| {
                        el.child(div().mx_2().my(divider_margin).h(px(1.)).bg(palette.line))
                    })
                    .child(
                        row(("quick-toolbar-option", index), palette, active)
                            .min_h(row_height)
                            .py_0()
                            .line_height(px(18.))
                            .text_size(px(13.))
                            .justify_between()
                            .cursor_pointer()
                            .child(self.ui.label(choice.label()))
                            .when(active, |el| el.child(icon("check", palette.accent, 14.)))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.select_quick_toolbar(choice, cx);
                                cx.stop_propagation();
                            })),
                    )
            }))
    }

    fn select_quick_toolbar(&mut self, choice: Choice, cx: &mut Context<Self>) {
        let Some(picker) = &mut self.quick_open else {
            return;
        };
        picker.toolbar_menu = None;
        let filter_changed = match choice {
            Choice::SortBy(by) => {
                picker.sort.by = by;
                false
            }
            Choice::Descending(descending) => {
                picker.sort.descending = descending;
                false
            }
            Choice::Category(category) => {
                let previous = picker.filter;
                picker.filter.category = category;
                if category == Category::Folders {
                    picker.filter.only_media = false;
                }
                picker.filter != previous
            }
        };
        self.save_quick_listing_options(cx);
        self.refresh_quick_listing(filter_changed, cx);
    }
}

#[cfg(test)]
#[test]
fn sort_options_fit_without_covering_the_button_in_short_windows() {
    for height in [360., 380., 420., 460., 680.] {
        let limit = dropdown_max_height(px(height), BUTTON_HEIGHT);
        let (row, divider_margin) = option_spacing(limit, 6);
        let menu = row * 6. + px(11.) + divider_margin * 2.;
        assert!(row >= px(22.));
        assert!(menu <= limit);
        assert!(menu + px(5.) <= (px(height) - BUTTON_HEIGHT) * 0.5);
    }
}
