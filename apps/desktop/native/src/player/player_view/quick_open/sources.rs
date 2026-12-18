//! Browse host-approved connections without turning remote identifiers into
//! local paths or putting signed URLs in the native browser's recent history.
use super::PlayerView;
use crate::player::{
    locale,
    player_view::plugins::views::library::{playback, remote},
    theme::icon,
    widgets::{icon_button, row, text_button},
};
use gpui::{Context, Div, MouseButton, Rgba, Task, Window, div, prelude::*, px};
use openplayer_plugin_sdk::{CatalogItem, CatalogPage, CatalogQuery, Section};

pub(super) struct Browser {
    query: CatalogQuery,
    title: String,
    history: Vec<(CatalogQuery, String)>,
    page: CatalogPage,
    work: Option<Task<()>>,
    failed: bool,
}

impl PlayerView {
    pub(super) fn has_quick_sources(&self) -> bool {
        remote::has_browser_sources(&self.controller.plugin_directory())
    }

    pub(super) fn quick_sources(&mut self, cx: &mut Context<Self>) {
        self.exit_quick_address();
        let Some(picker) = &mut self.quick_open else {
            return;
        };
        picker.search = None;
        picker.reset_listing(cx);
        picker.remote = Some(Browser {
            query: CatalogQuery {
                section: Section::Remote,
                limit: 48,
                ..Default::default()
            },
            title: self.ui.label("media.quickOpen.networkSources").to_string(),
            history: Vec::new(),
            page: CatalogPage::default(),
            work: None,
            failed: false,
        });
        self.load_quick_source(cx);
    }

    fn remote_browser(&mut self) -> Option<&mut Browser> {
        self.quick_open.as_mut()?.remote.as_mut()
    }

    pub(super) fn quick_source_back(&mut self, cx: &mut Context<Self>) {
        let Some(browser) = self.remote_browser() else {
            return;
        };
        if let Some((query, title)) = browser.history.pop() {
            browser.query = query;
            browser.title = title;
            self.load_quick_source(cx);
        } else if let Some(picker) = &mut self.quick_open {
            picker.remote = None;
            cx.notify();
        }
    }

    pub(super) fn load_quick_source(&mut self, cx: &mut Context<Self>) {
        let root = self.controller.plugin_directory();
        let zh = locale::resolve_language(&self.ui.language) == "zh-CN";
        let Some(browser) = self.remote_browser() else {
            return;
        };
        let query = browser.query.clone();
        browser.failed = false;
        browser.page = CatalogPage::default();
        let work = cx
            .background_executor()
            .spawn(async move { remote::browse(&root, &query, zh) });
        browser.work = Some(cx.spawn(async move |view, cx| {
            let result = work.await;
            let _ = view.update(cx, |view, cx| {
                let Some(browser) = view.remote_browser() else {
                    return;
                };
                if let Some(task) = browser.work.take() {
                    task.detach();
                }
                match result {
                    Ok(page) => browser.page = page,
                    Err(_) => browser.failed = true,
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn select_quick_source(&mut self, item: &CatalogItem, cx: &mut Context<Self>) {
        let root = self.controller.plugin_directory();
        let private = self.controller.private_session();
        let generation = self.controller.media_generation();
        let Some(browser) = self.remote_browser() else {
            return;
        };
        if item.unavailable || browser.work.is_some() {
            return;
        }
        if item.folder {
            browser
                .history
                .push((browser.query.clone(), browser.title.clone()));
            if browser.query.source.is_empty() {
                browser.query.source.clone_from(&item.id);
            } else {
                browser.query.group.clone_from(&item.id);
            }
            browser.query.offset = 0;
            browser.title.clone_from(&item.title);
            self.load_quick_source(cx);
            return;
        }
        let opaque = item.id.clone();
        let handle = browser.query.source.clone();
        let work = cx.background_executor().spawn(async move {
            let (plugin, account) = remote::browser_source(&root, &handle)?;
            let media = playback::prepare_remote(&root, &plugin, &account, &opaque, private)?;
            remote::browser_source(&root, &handle)?;
            Ok::<_, anyhow::Error>((plugin, media))
        });
        browser.work = Some(cx.spawn(async move |view, cx| {
            let result = work.await;
            let _ = view.update(cx, |view, cx| {
                let Some(browser) = view.remote_browser() else {
                    return;
                };
                if let Some(task) = browser.work.take() {
                    task.detach();
                }
                if let Ok((plugin, media)) = result
                    && view.controller.media_generation() == generation
                    && view
                        .plugins
                        .registry
                        .as_ref()
                        .is_some_and(|r| view.is_plugin_enabled(r, &plugin))
                    && view.play_catalog_media(media, plugin, cx).is_ok()
                {
                    view.close_quick_open(cx);
                } else if let Some(browser) = view.remote_browser() {
                    browser.failed = true;
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn quick_source_view(&self, window: &Window, cx: &Context<Self>) -> Div {
        let Some(browser) = self.quick_open.as_ref().and_then(|p| p.remote.as_ref()) else {
            return div();
        };
        let p = self.palette;
        let size = window.viewport_size();
        let loading = browser.work.is_some();
        let root = browser.query.source.is_empty();
        let total = browser.page.total;
        let offset = browser.query.offset;
        let limit = u32::from(browser.query.limit);
        let back = text_button(
            "source-back",
            self.ui.label("media.quickOpen.back"),
            p,
            false,
        )
        .cursor_pointer()
        .on_click(cx.listener(|v, _, _, cx| v.quick_source_back(cx)));
        let close = icon_button("source-close", "close", p, false)
            .cursor_pointer()
            .on_click(cx.listener(|v, _, _, cx| v.close_quick_open(cx)));
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(52.))
            .px_3()
            .gap_3()
            .bg(p.control)
            .border_b_1()
            .border_color(p.line)
            .child(back)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(browser.title.clone()),
            )
            .child(close);
        let notice = if browser.failed {
            Some("media.quickOpen.networkUnavailable")
        } else if loading {
            Some("media.quickOpen.loading")
        } else if browser.page.items.is_empty() {
            Some(if root {
                "media.quickOpen.noNetworkSources"
            } else {
                "media.quickOpen.empty"
            })
        } else {
            None
        };
        let list = div()
            .id(("source-items", offset as usize))
            .overflow_y_scroll()
            .flex_1()
            .min_h_0()
            .p_2()
            .when_some(notice, |list, id| {
                list.child(div().p_3().text_color(p.muted).child(self.ui.label(id)))
            })
            .children(
                browser
                    .page
                    .items
                    .iter()
                    .cloned()
                    .enumerate()
                    .map(|(i, item)| {
                        let enabled = !item.unavailable && !loading;
                        row(("source-item", i), p, false)
                            .h(px(40.))
                            .w_full()
                            .child(icon(
                                if item.folder { "folder" } else { "play" },
                                if item.folder { p.accent } else { p.muted },
                                16.,
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .child(item.title.clone()),
                            )
                            .when(root, |r| {
                                r.child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(p.muted)
                                        .child(item.subtitle.clone()),
                                )
                            })
                            .when(!enabled, |r| r.opacity(0.45))
                            .when(enabled, |r| {
                                r.cursor_pointer()
                                    .on_click(cx.listener(move |view, _, _, cx| {
                                        view.select_quick_source(&item, cx)
                                    }))
                            })
                    }),
            );
        let footer = div()
            .h(px(48.))
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .px_3()
            .bg(p.control)
            .border_t_1()
            .border_color(p.line)
            .child(
                div().text_color(p.muted).text_size(px(12.)).child(
                    self.ui
                        .label("media.quickOpen.items")
                        .replace("{count}", &total.to_string()),
                ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(offset > 0, |nav| {
                        nav.child(
                            icon_button("source-prev", "arrowLeft", p, false)
                                .cursor_pointer()
                                .on_click(cx.listener(move |v, _, _, cx| {
                                    if let Some(b) = v.remote_browser() {
                                        b.query.offset = offset.saturating_sub(limit);
                                        v.load_quick_source(cx);
                                    }
                                })),
                        )
                    })
                    .when(offset.saturating_add(limit) < total, |nav| {
                        nav.child(
                            icon_button("source-next", "arrowRight", p, false)
                                .cursor_pointer()
                                .on_click(cx.listener(move |v, _, _, cx| {
                                    if let Some(b) = v.remote_browser() {
                                        b.query.offset = offset.saturating_add(limit);
                                        v.load_quick_source(cx);
                                    }
                                })),
                        )
                    }),
            );
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(Rgba {
                a: 0.62,
                ..p.strong
            })
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|v, _, _, cx| v.close_quick_open(cx)),
            )
            .child(
                div()
                    .w((size.width - px(16.)).min(px(920.)))
                    .h((size.height - px(40.)).min(px(770.)))
                    .flex()
                    .flex_col()
                    .occlude()
                    .overflow_hidden()
                    .rounded(px(17.))
                    .shadow_lg()
                    .text_color(p.text)
                    .text_size(px(14.))
                    .bg(Rgba { a: 1., ..p.surface })
                    .border_1()
                    .border_color(p.line)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(header)
                    .child(list)
                    .child(footer),
            )
    }
}
