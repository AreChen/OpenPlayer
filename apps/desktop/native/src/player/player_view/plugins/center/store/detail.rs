use super::*;
use crate::player::locale::resolve_language;
use crate::player::widgets::{icon_button, tooltip};
use gpui::{ObjectFit, StyledImage, img};

// The standard marketplace artwork is 2:1. Keep the selected image intact
// even for third-party screenshots with a different aspect ratio.
struct GalleryLayout {
    width: f32,
    height: f32,
    split: bool,
    sides: bool,
}

impl GalleryLayout {
    fn new(width: f32, viewport_height: f32, count: usize) -> Self {
        let wide = width >= 660.;
        let split = wide && count <= 1;
        let sides = wide && count > 1;
        let limit = (viewport_height * 0.34).clamp(170., 380.);
        let width = (width * if wide { 0.56 } else { 1. }).min(limit * 2.);
        Self {
            width,
            height: width / 2.,
            split,
            sides,
        }
    }
}

#[test]
fn gallery_reserves_space_for_metadata_or_distinct_neighbors() {
    for n in 0..=6 {
        let narrow = GalleryLayout::new(514., 460., n);
        assert!(!narrow.sides && !narrow.split);
        assert!(narrow.width <= 514. && narrow.height <= 170.);
        let wide = GalleryLayout::new(886., 740., n);
        assert_eq!(wide.split, n <= 1);
        assert_eq!(wide.sides, n >= 2);
        assert!(wide.width + 2. * (140. + 12.) <= 886.);
        assert_eq!(wide.width, 2. * wide.height);
    }
}

impl PlayerView {
    fn market_gallery(
        &self,
        tile: &mut view::Tile,
        card: Option<&Card>,
        layout: &GalleryLayout,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.palette;
        let store = &self.plugins.center.store;
        let Some(card) = card.filter(|c| !c.previews.is_empty()) else {
            return self.market_art(tile, 128., ObjectFit::Contain);
        };
        let count = card.previews.len();
        tile.image = card.previews.get(store.gallery).cloned();
        let art = self.market_art(tile, layout.height, ObjectFit::Contain);
        let mut main = div()
            .w(px(layout.width))
            .flex_none()
            .overflow_hidden()
            .rounded(px(10.));
        if tile
            .image
            .as_ref()
            .is_some_and(|k| store.images.contains_key(k))
        {
            main = main.child(tooltip(
                art.id("market-expand")
                    .cursor_pointer()
                    .child(
                        div()
                            .absolute()
                            .right_2()
                            .top_2()
                            .p_2()
                            .rounded_md()
                            .bg(p.control)
                            .child(icon("fullscreen", p.text, 16.)),
                    )
                    .on_click(cx.listener(|v, _, _, cx| v.market_action("enlarge", "", cx))),
                self.ui.label("center.enlarge"),
                p,
            ));
        } else if let Some(key) = tile
            .image
            .as_ref()
            .filter(|k| store.failed_images.contains(*k))
        {
            main = main.child(
                div()
                    .flex()
                    .h(px(layout.height))
                    .items_center()
                    .justify_center()
                    .child(self.store_button("retryImage", key, "retry", false, cx)),
            );
        } else {
            main = main.child(art);
        }
        let mut strip = div().flex().items_center().justify_center().gap_3();
        if layout.sides && count > 2 {
            strip = strip.child(self.gallery_neighbor(card, false, layout.height, cx));
        }
        strip = strip.child(main);
        if layout.sides {
            strip = strip.child(self.gallery_neighbor(card, true, layout.height, cx));
        }
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap_2()
            .child(strip)
            .when(count > 1, |g| g.child(self.gallery_bar(card, cx)))
    }

    fn gallery_neighbor(
        &self,
        card: &Card,
        next: bool,
        height: f32,
        cx: &Context<Self>,
    ) -> gpui::Stateful<Div> {
        let p = self.palette;
        let store = &self.plugins.center.store;
        let index = store.adjacent(card.previews.len(), next);
        let (op, glyph, label) = if next {
            ("right", "arrowRight", "center.nextImage")
        } else {
            ("left", "arrowLeft", "center.prevImage")
        };
        let preview = div()
            .id(("market-neighbor", index))
            .relative()
            .flex()
            .flex_1()
            .min_w_0()
            .h(px(height * 0.78))
            .items_center()
            .justify_center()
            .overflow_hidden()
            .rounded(px(10.))
            .bg(p.strong)
            .cursor_pointer()
            .when_some(store.images.get(&card.previews[index]), |panel, image| {
                panel.child(img(image.clone()).size_full().object_fit(ObjectFit::Cover))
            })
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(gpui::rgba(0x00000055))
                    .hover(|s| s.bg(gpui::rgba(0x00000012))),
            )
            .child(
                div()
                    .absolute()
                    .rounded_full()
                    .p_2()
                    .bg(gpui::rgba(0x111111cc))
                    .child(icon(glyph, gpui::rgb(0xffffff), 18.)),
            )
            .on_click(cx.listener(move |v, _, _, cx| v.market_action(op, "", cx)));
        tooltip(preview, self.ui.label(label), p)
    }

    fn gallery_bar(&self, card: &Card, cx: &Context<Self>) -> Div {
        let p = self.palette;
        let store = &self.plugins.center.store;
        let arrow = |op: &'static str, glyph, label| {
            tooltip(icon_button(op, glyph, p, false), self.ui.label(label), p)
                .cursor_pointer()
                .on_click(cx.listener(move |v, _, _, cx| v.market_action(op, "", cx)))
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap_1()
            .child(arrow("left", "arrowLeft", "center.prevImage"))
            .children(card.previews.iter().enumerate().map(|(n, key)| {
                let thumb = div()
                    .id(("market-thumbnail", n))
                    .w(px(60.))
                    .min_w_0()
                    .h(px(38.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_md()
                    .overflow_hidden()
                    .border_2()
                    .border_color(if store.gallery == n { p.accent } else { p.line })
                    .hover(move |s| s.border_color(p.accent_border))
                    .cursor_pointer()
                    .on_click(cx.listener(move |v, _, _, cx| {
                        v.market_action("gallery", &n.to_string(), cx)
                    }));
                if let Some(image) = store.images.get(key) {
                    thumb.child(img(image.clone()).size_full().object_fit(ObjectFit::Cover))
                } else {
                    thumb.child((n + 1).to_string())
                }
            }))
            .child(arrow("right", "arrowRight", "center.nextImage"))
    }

    pub(super) fn market_lightbox(&self, card: &Card, cx: &Context<Self>) -> Div {
        let store = &self.plugins.center.store;
        let p = self.palette;
        let key = card.previews.get(store.gallery);
        let image = key.and_then(|key| store.images.get(key));
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(div().flex_1().truncate().child(card.name.clone()))
                    .child(format!("{} / {}", store.gallery + 1, card.previews.len()))
                    .child(
                        tooltip(
                            icon_button("market-shrink", "close", p, false),
                            self.ui.label("common.close"),
                            p,
                        )
                        .cursor_pointer()
                        .on_click(cx.listener(|v, _, _, cx| v.market_action("shrink", "", cx))),
                    ),
            )
            .child(
                div()
                    .id("market-lightbox")
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(p.strong)
                    .overflow_hidden()
                    .when_some(image, |d, i| {
                        d.cursor_pointer()
                            .on_click(cx.listener(|v, _, _, cx| v.market_action("shrink", "", cx)))
                            .child(img(i.clone()).size_full().object_fit(ObjectFit::Contain))
                    })
                    .when(image.is_none(), |d| {
                        if let Some(k) = key.filter(|k| store.failed_images.contains(*k)) {
                            d.child(self.store_button("retryImage", k, "retry", false, cx))
                        } else {
                            d.child(self.market_label("loading"))
                        }
                    }),
            )
            .when(card.previews.len() > 1, |d| {
                d.child(self.gallery_bar(card, cx))
            })
    }

    pub(super) fn market_detail(
        &self,
        id: &str,
        card: Option<&Card>,
        width: f32,
        viewport_height: f32,
        cx: &Context<Self>,
    ) -> Div {
        let state = &self.plugins.center;
        let store = &state.store;
        let p = self.palette;
        let b = |op: &str, k: &str, label: &str, on: bool| self.store_button(op, k, label, on, cx);
        let row = || div().flex().items_center().flex_wrap().gap_2();
        let mut body = div()
            .flex()
            .flex_col()
            .gap_3()
            .min_h_0()
            .flex_1()
            .child(row().child(b("back", "", "back", false)));
        let lang = resolve_language(&self.ui.language);
        let mut info = div()
            .id(item_id("market-info", id))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_3()
            .min_h_0()
            .flex_1()
            .pr_2();
        let layout =
            GalleryLayout::new(width, viewport_height, card.map_or(0, |c| c.previews.len()));
        let hero = |tile: &mut view::Tile, m: &PluginManifest, meta: Div| {
            let art = self.market_gallery(tile, card, &layout, cx);
            let heading = div()
                .flex()
                .flex_col()
                .min_w_0()
                .gap_3()
                .child(
                    row()
                        .child(
                            div()
                                .text_xl()
                                .font_weight(FontWeight::BOLD)
                                .child(tile.name.clone()),
                        )
                        .child(
                            div()
                                .text_color(p.accent)
                                .child(self.market_label(&tile.kind)),
                        )
                        .children(self.ai_tool_badge(m)),
                )
                .child(meta)
                .when(store.section != "installed", |el| {
                    el.child(std::mem::take(&mut tile.description))
                });
            let block = div().flex().flex_none().gap_3();
            if layout.split {
                block
                    .items_center()
                    .gap_5()
                    .child(div().w(px(layout.width)).flex_none().child(art))
                    .child(heading.flex_1())
            } else {
                block.flex_col().child(art).child(heading)
            }
        };
        let fav = store.favorites.contains(id);
        let favorite = b(
            "favorite",
            id,
            if fav { "unfavorite" } else { "favorite" },
            fav,
        );
        if store.section == "installed" {
            let Some(registry) = &self.plugins.registry else {
                return body;
            };
            let Some(m) = registry.plugin(id) else {
                return body;
            };
            let mut tile = view::Tile::manifest(m, lang);
            tile.kind = view::installed_kind(registry, m).into();
            let enabled = self.is_plugin_enabled(registry, id);
            info = info
                .child(hero(
                    &mut tile,
                    m,
                    div().text_color(p.muted).child(format!(
                        "{}   ·   v{}   ·   {}",
                        m.id,
                        m.version,
                        self.ui.label(if enabled {
                            "plugins.enabled"
                        } else {
                            "plugins.disabled"
                        })
                    )),
                ))
                .child(self.plugin_details(m, enabled, lang, false, cx));
            if card.is_some()
                || state
                    .entries
                    .iter()
                    .any(|e| e.manifest.id == id && e.source() == manifest_source(m))
            {
                body = body
                    .child(info)
                    .child(row().child(favorite).child(b("share", id, "share", false)));
            } else {
                body = body.child(info);
            }
            return body;
        }
        let Some((index, item)) = state
            .entries
            .iter()
            .enumerate()
            .find(|(_, e)| e.manifest.id == id)
        else {
            return body;
        };
        let m = &item.manifest;
        let mut tile = state.tile(store.cards.len() + index, lang);
        if let Some(card) = card {
            tile.kind = card.kind.clone()
        }
        let installed = self.plugins.registry.as_ref().and_then(|r| r.plugin(id));
        let upgrade = self
            .plugins
            .registry
            .as_ref()
            .and_then(|r| r.catalog_update(item))
            .is_some();
        let official = item.source().eq_ignore_ascii_case(OFFICIAL);
        let retired = card.is_some_and(|c| c.state == "deprecated");
        info = info
            .child(hero(
                &mut tile,
                m,
                div().text_color(p.muted).text_xs().child(format!(
                    "{}   ·   {}{}v{}   ·   {}   ·   {:.1} KiB",
                    m.author.as_deref().unwrap_or("—"),
                    item.source(),
                    if layout.split { "\n" } else { "   ·   " },
                    m.version,
                    card.map(|c| c.license.as_str()).unwrap_or(if official {
                        "MIT"
                    } else {
                        "—"
                    }),
                    item.download_size() as f64 / 1024.
                )),
            ))
            .child(div().text_color(p.muted).child(compatibility(m)));
        if !m.platforms.is_empty() {
            info = info.child(
                div().text_color(p.muted).child(
                    self.market_label("supportedPlatforms")
                        .replace("{platforms}", &m.platforms.join(", ")),
                ),
            )
        }
        if !m.permissions.is_empty() {
            info = info.child(row().child(self.ui.label("plugins.permissions")).children(
                m.permissions.iter().map(|&perm| {
                    div()
                        .text_xs()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .bg(p.control)
                        .child(self.ui.label(permission_label(perm)))
                }),
            ));
        }
        if !m.actions.is_empty() {
            info = info.child(
                div().text_color(p.muted).child(
                    m.actions
                        .iter()
                        .map(|a| a.label.for_locale(lang))
                        .collect::<Vec<_>>()
                        .join("  ·  "),
                ),
            )
        }
        if !official {
            info = info.child(div().text_color(p.accent).child(self.market_label("risk")));
            if !store.approved(item) {
                info = info.child(row().child(b("accept", id, "accept", false)))
            }
        }
        let mut actions = row()
            .child(favorite)
            .child(b("share", id, "share", false))
            .child(b("report", &item.source(), "report", false));
        if m.runtime == Some(Runtime::Theme)
            && item.compatible()
            && self.designer.is_none()
            && !self.control.has_theme_draft()
            && !self.control.editing_theme()
        {
            actions = actions.child(b(
                "preview",
                id,
                if store.trial { "restore" } else { "preview" },
                store.trial,
            ))
        }
        if !item.compatible() {
            actions = actions.child(self.market_label("unsupportedPlatform"))
        } else if retired {
            actions = actions.child(self.market_label("deprecated"))
        } else if store.approved(item) {
            actions = if upgrade {
                actions.child(b(
                    "upgrade",
                    id,
                    if state.review_update.as_deref() == Some(id) {
                        "accept"
                    } else {
                        "updates"
                    },
                    true,
                ))
            } else if installed.is_none() {
                actions.child(b("install", &index.to_string(), "install", true))
            } else if self.ui.themes.iter().any(|t| t.id == id) {
                actions.child(
                    text_button("apply-market-theme", self.ui.label("design.apply"), p, true)
                        .on_click(cx.listener({
                            let id = id.to_string();
                            move |v, _, _, cx| v.market_action("useTheme", &id, cx)
                        })),
                )
            } else {
                actions.child(self.market_label("installed"))
            };
        }
        let related = store
            .cards
            .iter()
            .filter(|c| c.id != id && c.kind == tile.kind && c.compatible())
            .map(|c| (&c.id, c.name.clone()))
            .chain(
                state
                    .entries
                    .iter()
                    .filter(|e| {
                        e.manifest.id != id
                            && e.compatible()
                            && categories(m)
                                .iter()
                                .any(|k| categories(&e.manifest).contains(k))
                            && store.card(&e.manifest.id).is_none()
                    })
                    .map(|e| (&e.manifest.id, e.manifest.name.for_locale(lang).to_owned())),
            )
            .take(3)
            .collect::<Vec<_>>();
        if !related.is_empty() {
            info = info.child(row().child(self.market_label("related")).children(
                related.into_iter().map(|(key, name)| {
                    let key = key.clone();
                    text_button(item_id("related", &key), name, p, false).on_click(
                        cx.listener(move |v, _, _, cx| v.market_action("detail", &key, cx)),
                    )
                }),
            ));
        }
        body = body.child(info).child(actions);
        body
    }
}
