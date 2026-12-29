use super::*;
use crate::player::{
    panels::panel_bottom,
    player_view::{caption, caption_strip, quick_open::address::input_field},
    theme::icon,
    widgets::{disabled, icon_button_box, item_id, text_button, tooltip},
};
use gpui::{
    Div, FontWeight, MouseButton, ObjectFit, StyledImage, Window, div, img, px, uniform_list,
};
use openplayer_plugin_sdk::{PageLayout, Placement, PosterDensity};

mod cards;
mod export;
mod fields;
use cards::{Cards, PendingClick};

const NAV_WIDTH: f32 = 172.;

/// GPUI Fast applies the inner offset before its bubble listener. Consume a
/// wheel event only when it moved this scroller, so the page can take over
/// at either edge. Track each event, including several before the next frame.
pub(super) fn nested_scroll<E: InteractiveElement + Styled>(
    mut element: E,
    handle: gpui::ScrollHandle,
) -> E {
    // UniformList and Div both use this style flag. Only Div exposes its setter.
    element.style().restrict_scroll_to_axis = Some(true);
    let last = std::cell::Cell::new(handle.offset());
    element.on_scroll(move |_, _, cx| {
        let current = handle.offset();
        if last.replace(current) != current {
            cx.stop_propagation();
        }
    })
}

fn grid_metrics(width: f32, layout: &PageLayout) -> (usize, f32) {
    let usable = (width - 34.).max(1.);
    let density = match layout {
        PageLayout::List {} => return (1, 60.),
        PageLayout::Grid { columns } => {
            return (
                usize::from(*columns).min((usable / 118.) as usize).max(1),
                128.,
            );
        }
        PageLayout::Posters { density } | PageLayout::Landscape { density } => density,
    };
    let (compact, normal, max_columns) = match density {
        PosterDensity::Comfortable => (144., 194., 8),
        PosterDensity::Standard => (118., 158., 9),
        PosterDensity::Compact => (96., 122., 12),
    };
    // Allow a compact pair on narrow sidebars. Additional columns are always
    // sized for the selected density, so a wider grid cannot lose columns.
    let columns = ((usable / compact) as usize)
        .min(2)
        .max((usable / normal) as usize)
        .clamp(1, max_columns);
    let ratio = if matches!(layout, PageLayout::Landscape { .. }) {
        9. / 16.
    } else {
        1.5
    };
    let cover = ((usable / columns as f32 - 12.) * ratio).clamp(65., 330.);
    (columns, cover + 58.)
}

#[derive(Default)]
pub(super) struct PageScroll {
    pending: PendingClick,
    shelves: BTreeMap<String, gpui::ScrollHandle>,
    grid: Option<GridScroll>,
}

impl PageScroll {
    pub(super) fn take_selection(&self) -> Option<String> {
        self.pending.take()
    }

    fn shelf(&mut self, id: &str) -> gpui::ScrollHandle {
        if self.shelves.len() >= 128 && !self.shelves.contains_key(id) {
            self.shelves.clear();
        }
        self.shelves.entry(id.to_owned()).or_default().clone()
    }

    #[cfg(all(test, windows))]
    pub(super) fn probe_shelf(&self, id: &str) -> Option<gpui::ScrollHandle> {
        self.shelves.get(id).cloned()
    }

    #[cfg(all(test, windows))]
    pub(super) fn probe_grid(&self) -> Option<gpui::ScrollHandle> {
        Some(self.grid.as_ref()?.handle.0.borrow().base_handle.clone())
    }
}

struct GridScroll {
    key: (String, u32),
    columns: usize,
    height: f32,
    handle: gpui::UniformListScrollHandle,
}

impl GridScroll {
    fn update(
        slot: &mut Option<Self>,
        page: &openplayer_plugin_sdk::NativePage,
        columns: usize,
        height: f32,
    ) -> gpui::UniformListScrollHandle {
        if slot
            .as_ref()
            .is_none_or(|old| old.key.0 != page.page || old.key.1 != page.offset)
        {
            *slot = Some(Self {
                key: (page.page.clone(), page.offset),
                columns,
                height,
                handle: gpui::UniformListScrollHandle::new(),
            });
        }
        let current = slot.as_mut().unwrap();
        if current.columns != columns || current.height != height {
            let y = f32::from(-current.handle.0.borrow().base_handle.offset().y);
            let first = (y / current.height) as usize * current.columns;
            let row = first.min(page.items.len().saturating_sub(1)) / columns;
            current
                .handle
                .scroll_to_item_strict(row, gpui::ScrollStrategy::Top);
            current.columns = columns;
            current.height = height;
        }
        current.handle.clone()
    }
}

impl PlayerView {
    fn confirm_guest_button(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = &self.plugins.view else {
            return;
        };
        let Some((label, detail)) = view
            .controls
            .visible(&view.components)
            .find_map(|c| match c {
                Component::ConfirmButton {
                    id: key,
                    label,
                    detail,
                } if key == &id => Some((label.clone(), detail.clone())),
                _ => None,
            })
        else {
            return;
        };
        let identity = view.identity.clone();
        let media = self.controller.media_generation();
        let state = view.state.clone();
        let answer = crate::player::widgets::confirm_action(
            window,
            cx,
            self.palette,
            format!(
                "{} · {}",
                self.ui.label("settings.nav.plugins"),
                view.plugin
            )
            .into(),
            format!("{label}\n{detail}").into(),
            self.ui.label("common.cancel"),
            self.ui.label("common.confirm"),
        );
        cx.spawn(async move |this, cx| {
            if !answer.await {
                return;
            }
            let _ = this.update(cx, |v, cx| {
                let (Some(view), Some(registry)) = (&v.plugins.view, &v.plugins.registry) else {
                    return;
                };
                // An in-flight refresh may have changed the action or its scope.
                if v.matches_guest(&identity)
                    && view.state == state
                    && !view.collapsed
                    && !v.plugins.busy
                    && v.controller.media_generation() == media
                    && v.is_plugin_enabled(registry, &view.plugin)
                    && registry.approval_key(&view.plugin) == Some(view.approval.as_str())
                    && view.controls.visible(&view.components).any(|c| {
                        matches!(c,
                        Component::ConfirmButton { id: key, label: l, detail: d }
                            if key == &id && l == &label && d == &detail)
                    })
                {
                    v.guest_event(ViewEvent::Click { id }, cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn finish_guest_card(&mut self, open: bool, cx: &mut Context<Self>) -> bool {
        let Some(view) = &self.plugins.view else {
            return false;
        };
        let Some(id) = view
            .page_scroll
            .as_ref()
            .and_then(PageScroll::take_selection)
        else {
            return false;
        };
        if open && !view.collapsed && !view.working && view.job.is_none() {
            self.guest_event(ViewEvent::Click { id }, cx);
        }
        cx.notify();
        true
    }

    fn page_rows(
        &self,
        range: std::ops::Range<usize>,
        columns: usize,
        row_height: f32,
        pending: &PendingClick,
        cx: &Context<Self>,
    ) -> Vec<Div> {
        let Some(session) = &self.plugins.view else {
            return vec![];
        };
        let Some(page) = session.components.iter().find_map(|c| match c {
            Component::Page { page } => Some(page),
            _ => None,
        }) else {
            return vec![];
        };
        let list = matches!(page.layout, PageLayout::List {});
        let cards = Cards::new(session, self.palette, &self.ui, pending, cx);
        range
            .map(|index| {
                let mut row = div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .h(px(row_height))
                    .gap_1()
                    .pb_1();
                for column in 0..columns {
                    let Some(item) = page.items.get(index * columns + column) else {
                        row = row.child(div().flex_1());
                        continue;
                    };
                    let card = cards.tile(item, list, row_height).flex_1();
                    row = row.child(card);
                }
                row
            })
            .collect::<Vec<_>>()
    }

    pub(in crate::player::player_view) fn guest_panel(
        &mut self,
        now: Duration,
        reduced: bool,
        window: &mut Window,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let footer_height = self.workspace_footer_height(window);
        let background = self.plugin_panel_background(&self.plugins.view.as_ref()?.plugin);
        let view = self.plugins.view.as_mut()?;
        let devices = vec![self.ui.label("plugins.computeGpuAuto").to_string()];
        #[cfg(windows)]
        let devices = {
            let mut list = devices;
            if let Some(Ok(adapters)) = &self.plugins.compute_adapters {
                list.extend(
                    adapters
                        .iter()
                        .enumerate()
                        .map(|(index, gpu)| format!("{} · {} {}", index + 1, gpu.name, gpu.pci)),
                );
            }
            list
        };
        let palette = self.palette;
        let viewport = window.viewport_size();
        let side = view.spec.placement != Placement::Panel;
        let bottom = view.spec.placement == Placement::QuickPanel;
        let detached = view.spec.placement == Placement::Window;
        let workspace = matches!(
            view.spec.placement,
            Placement::Workspace | Placement::VideoExport
        );
        let expanded = view.expanded;
        let sidebar = view.spec.placement == Placement::Sidebar || (workspace && !expanded);
        let vertical = expanded
            && f32::from(viewport.width) >= 1024.
            && view
                .components
                .iter()
                .any(|c| matches!(c, Component::Tabs { .. } | Component::IconTabs { .. }));
        let top = if window.is_fullscreen() { 0. } else { 46. };
        let immersive = window.is_fullscreen() && !view.wall.feeds.is_empty();
        let visible = !immersive && !(sidebar && view.collapsed);
        let frame = view
            .entrance
            .frame(visible.then_some(&()), now, reduced, window);
        let rise = if bottom {
            frame.target().y_px() * 2. / 3.
        } else if sidebar || expanded || detached {
            0.
        } else {
            frame.target().y_px()
        };
        if immersive {
            return None;
        }
        if sidebar && view.collapsed {
            if (workspace && !self.chrome_visible)
                || (!view.wall.feeds.is_empty() && self.controls_idle())
            {
                return None;
            }
            return Some(
                caption_strip(palette, 52., window).child(
                    tooltip(
                        caption("arrowLeft", palette),
                        self.ui.label("plugins.expandGuest"),
                        palette,
                    )
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(s) = &mut this.plugins.view {
                            s.collapsed = false;
                        }
                        cx.notify();
                    })),
                ),
            );
        }
        let width = if expanded {
            viewport.width
        } else if sidebar {
            px(view.sidebar_width(f32::from(viewport.width)))
        } else {
            (viewport.width - px(24.))
                .min(px(if side { 366. } else { 430. }))
                .max(px(120.))
        };
        // Leave the playback bar accessible through the entire animation.
        // A video wall owns its own controls and has no transport underneath.
        let bottom_inset = if view.wall.feeds.is_empty() {
            panel_bottom(viewport.width, 122.)
        } else {
            px(12.)
        };
        let height = if expanded {
            (viewport.height - px(top + footer_height)).max(px(1.))
        } else if detached {
            viewport.height
        } else {
            (viewport.height - px(46.) - bottom_inset).max(px(92.))
        };
        let content_width = f32::from(if detached { viewport.width } else { width })
            - if vertical { NAV_WIDTH + 12. } else { 0. };
        let mut tabs = None;
        let mut submit = None;
        let short_export = view.export_options.is_some() && !expanded && height < px(480.);
        let page = view.export_page;
        let editing = page == ExportPage::Edit;
        let mut body = div()
            .id(match page {
                ExportPage::Edit => "guest-content",
                ExportPage::Options => "export-settings",
                ExportPage::Queue => "export-jobs",
            })
            .min_w_0()
            .when(expanded || short_export, |el| el.flex_1())
            .flex()
            .flex_col()
            .gap_2()
            .min_h_0()
            .when(editing && view.editor.is_none(), |e| {
                e.track_scroll(&view.drafts.scroll)
            })
            // The surrounding page must not convert a shelf's horizontal
            // wheel events to vertical motion, even at the end of a shelf.
            .overflow_y_scroll()
            .restrict_scroll_to_axis();
        let busy = view.working || view.job.is_some();
        if editing && view.live.visible && view.export_options.is_some() {
            body = body.child(view.live.panel(
                &self.ui,
                palette,
                self.controller.recording_plugin() == Some(view.plugin.as_str()),
                busy,
                cx,
            ));
        }
        if let Some(options) = &view.export_options
            && page != ExportPage::Queue
            && (!short_export || page == ExportPage::Options)
            && (!view.live.visible || view.editor.is_some())
        {
            #[cfg(windows)]
            let nvenc: Vec<_> = self
                .plugins
                .compute_adapters
                .as_ref()
                .and_then(|r| r.as_ref().ok())
                .into_iter()
                .flatten()
                .filter_map(|gpu| {
                    u8::try_from(gpu.cuda_ordinal)
                        .ok()
                        .map(|id| (id, format!("{id} · {} {}", gpu.name, gpu.pci)))
                })
                .collect();
            #[cfg(not(windows))]
            let nvenc = Vec::new();
            body = body.child(export::controls(
                options,
                view,
                &nvenc,
                &self.ui,
                palette,
                content_width,
                cx,
            ));
        }
        if editing && let Some(editor) = &view.editor {
            let (content, actions) =
                editor.render(&self.ui, palette, content_width, f32::from(height), cx);
            body = body.child(content);
            submit = actions;
        }
        let pending = view.page_scroll.get_or_insert_default().pending.clone();
        let mut buttons = Vec::new();
        for component in view
            .controls
            .visible(&view.components)
            .filter(|_| editing && view.editor.is_none() && !view.live.visible)
            .map(Some)
            .chain(std::iter::once(None))
        {
            if !matches!(
                component,
                Some(Component::Button { .. } | Component::ConfirmButton { .. })
            ) && !buttons.is_empty()
            {
                body = body.child(
                    div()
                        .flex_none()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .children(std::mem::take(&mut buttons)),
                );
            }
            match component {
                Some(Component::Spotlight {
                    item,
                    summary,
                    action,
                }) => {
                    let cards = Cards::new(view, palette, &self.ui, &pending, cx);
                    body = body.child(cards.spotlight(item, summary, action, content_width));
                }
                Some(Component::Shelf {
                    id,
                    title,
                    landscape,
                    items,
                }) => {
                    if !items.is_empty() {
                        let scroll = view.page_scroll.get_or_insert_default().shelf(id);
                        let cards = Cards::new(view, palette, &self.ui, &pending, cx);
                        body = body.child(cards.shelf(
                            id,
                            title,
                            *landscape,
                            items,
                            content_width,
                            &scroll,
                        ));
                    }
                }
                Some(Component::Page { page }) => {
                    let (columns, row_height) = grid_metrics(content_width, &page.layout);
                    let list_height = if workspace {
                        (f32::from(height) - 200.).max(row_height)
                    } else {
                        390.
                    };
                    let rows = page.items.len().div_ceil(columns);
                    let title = div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(page.title.clone()),
                        )
                        .when(!page.items.is_empty(), |row| {
                            row.child(div().text_color(palette.muted).text_size(px(11.)).child(
                                format!(
                                    "{}–{} / {}",
                                    page.offset.saturating_add(1),
                                    page.offset as usize + page.items.len(),
                                    page.total
                                ),
                            ))
                        });
                    body = body.child(title);
                    if rows == 0 {
                        continue;
                    }
                    let scroll = GridScroll::update(
                        &mut view.page_scroll.get_or_insert_default().grid,
                        page,
                        columns,
                        row_height,
                    );
                    let key = item_id(
                        "plugin-page",
                        &format!("{}-{}-{columns}", page.page, page.offset),
                    );
                    let pending = pending.clone();
                    body = body.child(
                        uniform_list(
                            key,
                            rows,
                            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                                this.page_rows(range, columns, row_height, &pending, cx)
                            }),
                        )
                        .flex_none()
                        .w_full()
                        .track_scroll(&scroll)
                        .map(|el| nested_scroll(el, scroll.0.borrow().base_handle.clone()))
                        .h(px((rows as f32 * row_height).min(list_height))),
                    );
                }
                Some(Component::Choices {
                    title,
                    description,
                    items,
                }) => {
                    body = body.child(cards::choices(
                        title,
                        description,
                        items,
                        content_width - 34.,
                        busy,
                        palette,
                        cx,
                    ));
                }
                Some(
                    tab @ (Component::Tabs { active, .. } | Component::IconTabs { active, .. }),
                ) => {
                    let items = fields::tabs(tab, view.catalog.is_some());
                    let mut bar = div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .w_full()
                        .rounded(px(10.))
                        .bg(palette.sidebar)
                        .p(px(3.))
                        .gap(px(3.))
                        .when(vertical, |e| e.flex_col().w(px(NAV_WIDTH)).items_start());
                    for (i, (key, title, symbol)) in items.into_iter().enumerate() {
                        let id = key.to_owned();
                        let show_icon = symbol.is_some() && (vertical || content_width >= 430.);
                        bar = bar.child(
                            div()
                                .id(item_id("tab", &id))
                                .flex_1()
                                .min_w_0()
                                .h(px(31.))
                                .when(vertical, |e| e.flex_none().w_full().h(px(38.)).px_3())
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(7.))
                                .when(vertical, |e| e.justify_start())
                                .text_color(palette.muted)
                                .when(i == *active, |e| {
                                    e.bg(palette.accent_muted)
                                        .text_color(palette.accent)
                                        .font_weight(FontWeight::SEMIBOLD)
                                })
                                .when(i != *active && !busy, |e| {
                                    e.cursor_pointer()
                                        .hover(|e| {
                                            e.bg(palette.accent_soft).text_color(palette.text)
                                        })
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            if sidebar {
                                                this.focus.focus(window, cx);
                                            }
                                            this.guest_event(
                                                ViewEvent::Click { id: id.clone() },
                                                cx,
                                            )
                                        }))
                                })
                                .when(show_icon, |el| {
                                    el.gap_1().child(icon(
                                        symbol.unwrap_or("plugin"),
                                        if i == *active {
                                            palette.accent
                                        } else {
                                            palette.muted
                                        },
                                        16.,
                                    ))
                                })
                                .when(busy && i != *active, disabled)
                                .child(div().min_w_0().truncate().child(title.to_owned())),
                        );
                    }
                    tabs = Some(bar);
                }
                Some(Component::TextBlock { id, text }) => {
                    let value = text.clone();
                    body = body.child(
                        div()
                            .relative()
                            .flex_none()
                            .bg(palette.control)
                            .rounded(px(10.))
                            .p_3()
                            .pr_8()
                            .line_height(px(22.))
                            .text_color(palette.text)
                            .child(value.clone())
                            .child(tooltip(
                                icon_button_box(item_id("copy", id), palette, false)
                                    .absolute()
                                    .top_1()
                                    .right_1()
                                    .size(px(27.))
                                    .cursor_pointer()
                                    .child(icon("copy", palette.muted, 14.))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                            value.clone(),
                                        ));
                                        if let Some(view) = this.plugins.view.as_mut() {
                                            view.notice = Some(
                                                this.ui.label("media.properties.copied").into(),
                                            );
                                        }
                                        cx.notify();
                                    })),
                                self.ui.label("media.properties.copy"),
                                palette,
                            )),
                    );
                }
                Some(Component::Control(c)) => {
                    body = body.child(
                        controls::Controls {
                            target: controls::Target::Guest,
                            style: None,
                            ui: &self.ui,
                            form: &view.controls,
                            devices: &devices,
                            palette,
                            busy,
                            cx,
                        }
                        .render(c),
                    );
                }
                Some(Component::Label { text }) => {
                    body = body.child(
                        div()
                            .flex_none()
                            .text_color(palette.muted)
                            .line_height(px(20.))
                            .text_size(px(12.))
                            .child(text.clone()),
                    )
                }
                Some(
                    component @ (Component::Input { .. }
                    | Component::Search { .. }
                    | Component::TextArea { .. }),
                ) => {
                    body = body.child(
                        fields::FormView {
                            view,
                            ui: &self.ui,
                            palette,
                            cx,
                        }
                        .field(component, window)?,
                    );
                }
                Some(Component::FormScope { .. } | Component::FieldError { .. }) => {}
                Some(Component::TimeRange { .. }) => {
                    body = body.child(
                        fields::FormView {
                            view,
                            ui: &self.ui,
                            palette,
                            cx,
                        }
                        .range()?,
                    );
                }
                Some(Component::ActionBar { items }) => {
                    let actions = fields::FormView {
                        view,
                        ui: &self.ui,
                        palette,
                        cx,
                    }
                    .actions(items, short_export);
                    if submit.is_none() && (height >= px(270.) || items.len() == 1) {
                        submit = Some(actions);
                    } else {
                        body = body.child(actions);
                    }
                }
                Some(Component::ConfirmButton { id, label, .. }) => {
                    let blocked = busy || view.disabled_action(id, cx);
                    let id = id.clone();
                    let identity = view.identity.clone();
                    let button =
                        text_button(item_id("view-confirm", &id), label.clone(), palette, false)
                            .max_w_full()
                            .overflow_hidden()
                            .when(blocked, disabled)
                            .when(!blocked, |button| {
                                button
                                    .tab_stop(true)
                                    .aria_label(label.clone())
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        if this.matches_guest(&identity) {
                                            this.confirm_guest_button(id.clone(), window, cx);
                                        }
                                    }))
                            });
                    buttons.push(button);
                }
                Some(Component::Button { id, label, primary }) => {
                    let id = id.clone();
                    let pinned = *primary && view.export_options.is_some() && submit.is_none();
                    let label = if pinned && short_export {
                        format!(
                            "{} · {}",
                            label,
                            export::output_summary(view.export_options.as_ref()?)
                        )
                    } else {
                        label.clone()
                    };
                    let blocked = busy || view.disabled_action(&id, cx);
                    let button = text_button(item_id("view-button", &id), label, palette, *primary)
                        .when(sidebar, |e| e.flex_1().min_w(px(76.)).min_h(px(36.)))
                        .max_w_full()
                        .overflow_hidden()
                        .when(blocked, disabled)
                        .when(!blocked, |button| {
                            button
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.guest_event(ViewEvent::Click { id: id.clone() }, cx)
                                }))
                        });
                    if pinned {
                        submit = Some(div().flex().flex_none().w_full().child(button));
                    } else {
                        buttons.push(button);
                    }
                }
                Some(Component::SessionRow {
                    id,
                    session,
                    detail,
                }) => {
                    let Some((index, feed)) = view
                        .wall
                        .feeds
                        .iter()
                        .enumerate()
                        .find(|(_, f)| f.id == *session)
                    else {
                        continue;
                    };
                    let snap = feed.snapshot();
                    let name = feed
                        .title
                        .clone()
                        .unwrap_or_else(|| self.ui.label("plugins.networkSource").to_string());
                    let seconds = snap.position_ms / 1000;
                    let time = if seconds >= 3600 {
                        format!(
                            "{}:{:02}:{:02}",
                            seconds / 3600,
                            seconds / 60 % 60,
                            seconds % 60
                        )
                    } else {
                        format!("{:02}:{:02}", seconds / 60, seconds % 60)
                    };
                    let id = id.clone();
                    let p = palette;
                    let ink = if snap.audible { p.accent } else { p.muted };
                    body = body.child(tooltip(
                        div()
                            .id(item_id("session", &id))
                            .flex_none()
                            .p_2()
                            .rounded(px(10.))
                            .gap_2()
                            .flex()
                            .items_center()
                            .bg(if snap.audible {
                                p.accent_soft
                            } else {
                                p.control
                            })
                            .border_1()
                            .border_color(if snap.audible {
                                p.accent_border
                            } else {
                                p.line
                            })
                            .child(
                                div()
                                    .size(px(28.))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(7.))
                                    .bg(p.surface)
                                    .text_color(ink)
                                    .child(format!("{:02}", index + 1)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(
                                        div()
                                            .truncate()
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(name.clone()),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_color(p.muted)
                                            .text_size(px(11.))
                                            .child(if snap.width > 0 {
                                                format!(
                                                    "{} × {}   ·   {time}",
                                                    snap.width, snap.height
                                                )
                                            } else {
                                                time
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .text_size(px(11.))
                                    .text_color(ink)
                                    .when(snap.audible, |e| e.child(icon("volume", ink, 13.)))
                                    .child(detail.clone()),
                            )
                            .when(!busy, |e| {
                                e.cursor_pointer().hover(|e| e.bg(p.accent_muted)).on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.guest_event(ViewEvent::Click { id: id.clone() }, cx)
                                    }),
                                )
                            }),
                        name,
                        p,
                    ));
                }
                Some(Component::Row { id, label, detail }) => {
                    let id = id.clone();
                    body = body.child(
                        div()
                            .id(item_id("view-item", &id))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_3()
                            .py_2()
                            .rounded(px(9.))
                            .bg(palette.control)
                            .when(busy, disabled)
                            .when(!busy, |row| row.hover(|el| el.bg(palette.accent_soft)))
                            .child(div().flex_1().min_w_0().truncate().child(label.clone()))
                            .child(
                                div()
                                    .max_w(px((content_width * 0.44).clamp(112., 320.)))
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(palette.muted)
                                    .child(detail.clone()),
                            )
                            .when(!busy, |row| {
                                row.cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.guest_event(ViewEvent::Click { id: id.clone() }, cx)
                                    }))
                            }),
                    );
                }
                None => {}
            }
        }
        if page == ExportPage::Queue {
            body = body.child(export::queue(
                &self.plugins.exports,
                &view.plugin,
                self.controller.private_session(),
                &self.ui,
                palette,
                cx,
            ));
        }
        let panel = div()
            .id("guest-panel")
            .absolute()
            .right(if sidebar {
                px(12. - (1. - frame.target().alpha()) * 8.)
            } else if side {
                px(12.)
            } else {
                (viewport.width - width) * 0.5
            })
            .when(bottom, |el| el.bottom(bottom_inset - px(rise)))
            .when(!bottom, |el| el.top(px(46. + rise)))
            .w(width)
            .max_h(height)
            .when(sidebar, |el| el.h(height))
            .when(detached, |el| el.top_0().right_0().w_full().h_full())
            .opacity(frame.target().alpha().clamp(0., 1.))
            .overflow_hidden()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .rounded(px(16.))
            .when(detached || expanded, |el| el.rounded_none())
            .when(expanded, |el| el.top(px(top)).right_0().h(height))
            // Tint the background alone. Foreground content stays fully legible.
            .bg(if detached { palette.strong } else { background })
            .border_1()
            .border_color(palette.line)
            .text_size(px(13.))
            .text_color(palette.text)
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(16.))
                            .flex()
                            .items_center()
                            .gap_2()
                            .when(sidebar, |e| {
                                e.child(icon(
                                    if view.sessions_allowed {
                                        "frames"
                                    } else {
                                        "plugin"
                                    },
                                    palette.accent,
                                    18.,
                                ))
                            })
                            .child(div().min_w_0().truncate().child(view.title.clone())),
                    )
                    .when(workspace, |row| {
                        row.child(tooltip(
                            icon_button_box("toggle-workspace", palette, false)
                                .size(px(28.))
                                .cursor_pointer()
                                .child(icon(
                                    if expanded {
                                        "exitFullscreen"
                                    } else {
                                        "fullscreen"
                                    },
                                    palette.text,
                                    16.,
                                ))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.focus.focus(window, cx);
                                    if let Some(s) = &mut this.plugins.view {
                                        s.expanded = !s.expanded;
                                        s.export_page = ExportPage::Edit;
                                        s.resizing = false;
                                    }
                                    this.sync_export_editor(cx);
                                    cx.notify();
                                })),
                            self.ui.label(if expanded {
                                "plugins.dockGuest"
                            } else {
                                "plugins.fillGuest"
                            }),
                            palette,
                        ))
                    })
                    .when(sidebar, |row| {
                        row.child(tooltip(
                            icon_button_box("collapse-guest", palette, false)
                                .size(px(28.))
                                .cursor_pointer()
                                .child(icon("chevronRight", palette.muted, 16.))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.focus.focus(window, cx);
                                    if let Some(s) = &mut this.plugins.view {
                                        s.collapsed = true;
                                    }
                                    cx.notify();
                                })),
                            self.ui.label("plugins.collapseGuest"),
                            palette,
                        ))
                    })
                    .child(tooltip(
                        icon_button_box("close-guest", palette, false)
                            .size(px(28.))
                            .cursor_pointer()
                            .child(icon("close", palette.muted, 15.))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if !detached {
                                    this.focus.focus(window, cx);
                                }
                                this.plugins.view = None;
                                cx.notify();
                            })),
                        self.ui.label("common.close"),
                        palette,
                    )),
            )
            .when(sidebar, |el| {
                el.child(tooltip(
                    div()
                        .id("resize-guest")
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(px(8.))
                        .cursor_col_resize()
                        .flex()
                        .items_center()
                        .justify_center()
                        .hover(|e| e.bg(palette.accent_soft))
                        .child(div().rounded_full().w(px(3.)).h(px(38.)).bg(palette.line))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                if let Some(s) = &mut this.plugins.view {
                                    s.resizing = true;
                                }
                                cx.stop_propagation();
                            }),
                        ),
                    self.ui.label("plugins.resizeGuest"),
                    palette,
                ))
            })
            .when(view.export_options.is_some(), |el| {
                let count = self
                    .plugins
                    .exports
                    .list(&view.plugin, self.controller.private_session())
                    .count();
                el.child(export::navigation(
                    page,
                    count,
                    view.live.visible && !expanded,
                    &self.ui,
                    palette,
                    cx,
                ))
            })
            .when(
                view.components.is_empty() && view.export_options.is_none(),
                |el| {
                    el.child(
                        div()
                            .text_color(palette.muted)
                            .child(self.ui.label(if busy {
                                "common.loading"
                            } else {
                                "plugins.emptyView"
                            })),
                    )
                },
            )
            .child(if expanded {
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .gap_3()
                    .when(!vertical, |el| el.flex_col())
                    .children(tabs)
                    .child(body)
            } else {
                div()
                    .flex()
                    .flex_col()
                    .when(short_export, |el| el.flex_1())
                    .min_h_0()
                    .gap_3()
                    .children(tabs)
                    .child(body)
            })
            .children(submit)
            .when_some(view.notice.as_ref(), |el, message| {
                el.child(
                    div()
                        .id("guest-notice")
                        .max_h(px((f32::from(height) * 0.22).clamp(40., 136.)))
                        .min_h(px(20.))
                        .overflow_y_scroll()
                        .restrict_scroll_to_axis()
                        .bg(palette.control)
                        .rounded(px(7.))
                        .px_2()
                        .py_1()
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .text_color(palette.text)
                        .child(message.clone()),
                )
            })
            .when_some(view.job.as_ref(), |el, work| {
                let value = work.progress.load(Ordering::Relaxed);
                el.when(value > 0, |el| {
                    el.child(controls::progress("work", &view.title, value, palette))
                })
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(if value == 0 {
                            format!("{}…", self.ui.label("common.loading"))
                        } else {
                            format!("{value}%")
                        })
                        .when(view.catalog.is_some(), |row| {
                            row.child(
                                text_button(
                                    "pause-catalog-job",
                                    self.ui.label(if work.paused.load(Ordering::Relaxed) {
                                        "plugins.resumeJob"
                                    } else {
                                        "plugins.pauseJob"
                                    }),
                                    palette,
                                    false,
                                )
                                .cursor_pointer()
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        if let Some(job) =
                                            this.plugins.view.as_ref().and_then(|v| v.job.as_ref())
                                        {
                                            job.paused.fetch_xor(true, Ordering::Relaxed);
                                            cx.notify();
                                        }
                                    },
                                )),
                            )
                        })
                        .child(
                            text_button(
                                "cancel-guest-job",
                                self.ui.label("common.cancel"),
                                palette,
                                false,
                            )
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(work) =
                                    this.plugins.view.as_ref().and_then(|v| v.job.as_ref())
                                {
                                    work.cancelled.store(true, Ordering::Relaxed);
                                }
                                cx.notify();
                            })),
                        ),
                )
            });
        Some(div().absolute().inset_0().child(panel))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn poster_columns_never_decrease_as_content_width_grows() {
        for density in [
            PosterDensity::Standard,
            PosterDensity::Compact,
            PosterDensity::Comfortable,
        ] {
            let mut previous = 0;
            let layout = PageLayout::Posters { density };
            for width in 120..=2400 {
                let columns = grid_metrics(width as f32, &layout).0;
                assert!(columns >= previous, "width={width}");
                previous = columns;
            }
        }
    }

    #[test]
    fn workspace_grid_fits_narrow_sidebars_and_scales_to_desktop() {
        for (width, expected) in [
            (130., 1),
            (348., 2),
            (640., 3),
            (840., 5),
            (1256., 7),
            (1920., 9),
        ] {
            let (columns, height) = grid_metrics(
                width,
                &PageLayout::Posters {
                    density: PosterDensity::Standard,
                },
            );
            assert_eq!(columns, expected);
            assert!((154. ..=388.).contains(&height));
        }
        assert_eq!(
            grid_metrics(348., &PageLayout::Grid { columns: 3 }),
            (2, 128.)
        );
        assert_eq!(
            grid_metrics(
                1920.,
                &PageLayout::Posters {
                    density: PosterDensity::Compact
                }
            )
            .0,
            12
        );
    }
}
