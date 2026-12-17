use super::*;
use crate::player::{
    player_view::quick_open::address::input_field,
    theme::icon,
    widgets::{icon_button_box, item_id, text_button, tooltip},
};
use gpui::{
    Div, FontWeight, MouseButton, ObjectFit, StyledImage, Window, div, img, px, uniform_list,
};
use openplayer_plugin_sdk::Placement;

impl PlayerView {
    fn page_rows(
        &self,
        range: std::ops::Range<usize>,
        columns: usize,
        row_height: f32,
        cx: &Context<Self>,
    ) -> Vec<Div> {
        let palette = self.palette;
        let Some(session) = &self.plugins.view else {
            return vec![];
        };
        let Some(page) = session.components.iter().find_map(|c| match c {
            Component::Page { page } => Some(page),
            _ => None,
        }) else {
            return vec![];
        };
        let grid = matches!(page.layout, openplayer_plugin_sdk::PageLayout::Grid { .. });
        let busy = session.working || session.job.is_some();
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
                    let id = item.id.clone();
                    let destination = item.page.clone().unwrap_or_else(|| id.clone());
                    let cover = item.image.as_ref().and_then(|id| session.covers.get(id));
                    let card = div()
                        .id(item_id("page-item", &id))
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .justify_center()
                        .rounded(px(9.))
                        .bg(palette.control)
                        .p_1()
                        .gap_1()
                        .overflow_hidden()
                        .when(grid, |tile| {
                            tile.child(
                                div()
                                    .w_full()
                                    .h(px(70.))
                                    .bg(palette.surface)
                                    .rounded(px(6.))
                                    .overflow_hidden()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(if let Some(image) = cover {
                                        img(image.clone())
                                            .size_full()
                                            .object_fit(ObjectFit::Cover)
                                            .into_any_element()
                                    } else {
                                        icon("frames", palette.faint, 22.).into_any_element()
                                    }),
                            )
                        })
                        .child(
                            div()
                                .truncate()
                                .text_size(px(12.))
                                .child(item.title.clone()),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_color(palette.muted)
                                .text_size(px(11.))
                                .child(item.detail.clone()),
                        )
                        .when(!busy, |tile| {
                            tile.cursor_pointer()
                                .hover(|e| e.bg(palette.accent_soft))
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.guest_event(
                                        ViewEvent::Click {
                                            id: destination.clone(),
                                        },
                                        cx,
                                    )
                                }))
                        });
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
        let view = self.plugins.view.as_mut()?;
        let devices = vec![if locale::resolve_language(&self.ui.language) == "zh-CN" {
            "自动".to_string()
        } else {
            "Auto".to_string()
        }];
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
        let frame = view.entrance.frame(Some(&()), now, reduced, window);
        let viewport = window.viewport_size();
        let side = view.spec.placement != Placement::Panel;
        let bottom = view.spec.placement == Placement::QuickPanel;
        let overlay = view.spec.placement == Placement::Overlay;
        let detached = view.spec.placement == Placement::Window;
        let sidebar = view.spec.placement == Placement::Sidebar;
        let immersive = window.is_fullscreen() && !view.wall.feeds.is_empty();
        if immersive {
            return None;
        }
        if sidebar && view.collapsed {
            if !view.wall.feeds.is_empty()
                && self.last_activity.elapsed() >= crate::player::player_view::CHROME_IDLE
            {
                return None;
            }
            return Some(
                div().absolute().right_2().top(px(52.)).child(
                    tooltip(
                        icon_button_box("expand-guest", palette, false).child(icon(
                            "arrowLeft",
                            palette.text,
                            16.,
                        )),
                        self.ui.label("plugins.expandGuest"),
                        palette,
                    )
                    .bg(palette.strong)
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
        let width = if sidebar {
            px(view.sidebar_width(f32::from(viewport.width)))
        } else {
            (viewport.width - px(24.))
                .min(px(if side { 366. } else { 430. }))
                .max(px(120.))
        };
        let height = if sidebar {
            (viewport.height - px(58.)).max(px(92.))
        } else if detached {
            viewport.height
        } else {
            (viewport.height - px(124.)).max(px(108.))
        };
        let mut tabs = None;
        let mut body = div()
            .id("guest-content")
            .flex()
            .flex_col()
            .gap_2()
            .min_h_0()
            .overflow_y_scroll();
        let busy = view.working || view.job.is_some();
        let mut buttons = Vec::new();
        for component in view
            .controls
            .visible(&view.components)
            .map(Some)
            .chain(std::iter::once(None))
        {
            if !matches!(component, Some(Component::Button { .. })) && !buttons.is_empty() {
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
                Some(Component::Page { page }) => {
                    let columns = match page.layout {
                        openplayer_plugin_sdk::PageLayout::Grid { columns } => {
                            let available = if detached { viewport.width } else { width };
                            usize::from(columns)
                                .min(((f32::from(available) - 32.) / 118.).max(1.) as usize)
                        }
                        openplayer_plugin_sdk::PageLayout::List {} => 1,
                    };
                    let grid =
                        matches!(page.layout, openplayer_plugin_sdk::PageLayout::Grid { .. });
                    let row_height = if grid { 128. } else { 60. };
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
                    let key = item_id(
                        "plugin-page",
                        &format!("{}-{}-{columns}", page.page, page.offset),
                    );
                    body = body.child(
                        uniform_list(
                            key,
                            rows,
                            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                                this.page_rows(range, columns, row_height, cx)
                            }),
                        )
                        .flex_none()
                        .w_full()
                        .h(px((rows as f32 * row_height).min(390.))),
                    );
                }
                Some(Component::Tabs { items, active }) => {
                    let mut bar = div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .w_full()
                        .rounded(px(10.))
                        .bg(palette.control)
                        .p(px(3.))
                        .gap(px(3.));
                    for (i, (key, title)) in items.iter().enumerate() {
                        let id = key.clone();
                        bar = bar.child(
                            div()
                                .id(item_id("tab", &id))
                                .flex_1()
                                .min_w_0()
                                .h(px(31.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(7.))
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
                                .child(div().min_w_0().truncate().child(title.clone())),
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
                Some(Component::Input { id, label, .. }) => {
                    body = body.child(
                        div()
                            .flex_none()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_color(palette.muted)
                                    .text_size(px(12.))
                                    .child(label.clone()),
                            )
                            .child(
                                div()
                                    .h(px(33.))
                                    .flex()
                                    .min_w_0()
                                    .rounded(px(9.))
                                    .border_1()
                                    .border_color(palette.line)
                                    .bg(palette.control)
                                    .child(input_field(view.inputs.get(id)?, None, palette, cx)),
                            ),
                    );
                }
                Some(Component::Button { id, label, primary }) => {
                    let id = id.clone();
                    buttons.push(
                        text_button(
                            item_id("view-button", &id),
                            label.clone(),
                            palette,
                            *primary,
                        )
                        .when(sidebar, |e| e.flex_1().min_w(px(76.)).min_h(px(36.)))
                        .max_w_full()
                        .overflow_hidden()
                        .when(!busy, |button| {
                            button
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.guest_event(ViewEvent::Click { id: id.clone() }, cx)
                                }))
                        }),
                    );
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
                            .hover(|el| el.bg(palette.accent_soft))
                            .child(div().flex_1().min_w_0().truncate().child(label.clone()))
                            .child(
                                div()
                                    .max_w(px(112.))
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
        let panel = div()
            .id("guest-panel")
            .absolute()
            .right(if side {
                px(12.)
            } else {
                (viewport.width - width) * 0.5
            })
            .when(bottom, |el| el.bottom(px(96. - frame.target().y_px())))
            .when(!bottom, |el| el.top(px(46. + frame.target().y_px())))
            .w(width)
            .max_h(height)
            .when(sidebar, |el| el.h(height).bg(palette.surface))
            .when(detached, |el| el.top_0().right_0().w_full().h_full())
            .opacity(frame.target().alpha().clamp(0., 1.))
            .overflow_hidden()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .rounded(px(16.))
            .when(detached, |el| el.rounded_none())
            .bg(if sidebar {
                palette.surface
            } else if overlay {
                gpui::Rgba {
                    a: 0.78,
                    ..palette.strong
                }
            } else {
                palette.strong
            })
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
            .children(tabs)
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
            .when(view.components.is_empty(), |el| {
                el.child(
                    div()
                        .text_color(palette.muted)
                        .child(self.ui.label(if busy {
                            "common.loading"
                        } else {
                            "plugins.emptyView"
                        })),
                )
            })
            .child(body)
            .when_some(view.notice.as_ref(), |el, message| {
                el.child(
                    div()
                        .max_h(px(64.))
                        .overflow_hidden()
                        .text_color(palette.accent)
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
