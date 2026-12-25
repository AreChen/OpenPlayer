use super::*;
use crate::player::{locale::resolve_language, theme::Palette};
use gpui::{ObjectFit, Stateful, StyledImage, img, rgb, uniform_list};
fn row() -> Div {
    div().flex().items_center().gap_2()
}
fn column() -> Div {
    div().flex().flex_col().gap_2().min_w_0()
}
pub(super) struct Tile {
    id: String,
    pub(super) name: String,
    pub(super) description: String,
    source: String,
    pub(super) kind: String,
    pub(super) image: Option<String>,
    symbol: String,
    compatible: bool,
}
fn kind(m: &PluginManifest) -> &'static str {
    if m.runtime != Some(Runtime::Theme) {
        "plugin"
    } else if categories(m).contains(&"icons") {
        "icons"
    } else {
        "complete"
    }
}
impl Center {
    pub(super) fn tile(&self, n: usize, lang: &str) -> Tile {
        if let Some(c) = self.store.cards.get(n) {
            Tile {
                id: c.id.clone(),
                name: c.name.clone(),
                description: c.description.clone(),
                source: c.source.clone(),
                kind: c.kind.clone(),
                image: c.previews.first().cloned(),
                symbol: "plugin".into(),
                compatible: c.compatible(),
            }
        } else {
            let item = &self.entries[n - self.store.cards.len()];
            let m = &item.manifest;
            Tile {
                compatible: item.compatible(),
                ..Tile::manifest(m, lang)
            }
        }
    }
}

impl Tile {
    pub(super) fn manifest(m: &PluginManifest, lang: &str) -> Self {
        Self {
            id: m.id.clone(),
            name: m.name.for_locale(lang).into(),
            description: m
                .description
                .as_ref()
                .map(|d| d.for_locale(lang).to_owned())
                .unwrap_or_else(|| compatibility(m)),
            source: manifest_source(m),
            kind: kind(m).into(),
            image: None,
            symbol: playback_controls::playback_icon(m).into(),
            compatible: true,
        }
    }
}

pub(super) fn installed_kind(registry: &PluginRegistry, m: &PluginManifest) -> &'static str {
    use openplayer_plugin_sdk::theme::ThemeKind;
    match registry.theme(&m.id).map(|bundle| bundle.theme.kind) {
        Some(ThemeKind::Icons) => "icons",
        Some(ThemeKind::Mixed) => "mixed",
        Some(ThemeKind::Colors) => "colors",
        Some(ThemeKind::Complete) => "complete",
        None => kind(m),
    }
}

fn installed_tags(m: &PluginManifest, kind: &str, card: Option<&Card>) -> Vec<&'static str> {
    match kind {
        "icons" => vec!["icons"],
        "mixed" => vec!["themes", "icons"],
        "colors" | "complete" => vec!["themes"],
        _ => {
            let mut tags = categories(m);
            if let Some(card) = card {
                for &tag in &CATEGORIES[1..7] {
                    if !tags.contains(&tag) && card.tags.iter().any(|t| t == tag) {
                        tags.push(tag);
                    }
                }
            }
            tags
        }
    }
}

#[test]
fn installed_tags_work_offline_and_mixed_packs_match_both_categories() {
    let sample = Listing::example(
        include_bytes!(
            "../../../../../../../../../tools/plugin-cli/examples/inspector/manifest.json"
        ),
        &[],
    )
    .unwrap();
    let m = &sample.manifest;
    assert_eq!(installed_tags(m, "plugin", None), categories(m));
    assert_eq!(installed_tags(m, "mixed", None), ["themes", "icons"]);
    assert_eq!(installed_tags(m, "icons", None), ["icons"]);
    assert_eq!(installed_tags(m, "colors", None), ["themes"]);
}

impl Store {
    fn installed_card(&self, m: &PluginManifest) -> Option<&Card> {
        let repo = m.repository.as_ref()?;
        let source = format!("{}/{}", repo.owner, repo.name);
        self.cards
            .iter()
            .find(|c| c.id == m.id && c.source.eq_ignore_ascii_case(&source))
    }
}
impl PlayerView {
    fn market_matches(&self) -> Arc<Vec<GridItem>> {
        let state = &self.plugins.center;
        let store = &state.store;
        let query = &self.market_search.query;
        let size = store.cards.len() + state.entries.len();
        if let Some(cache) = store.results.borrow().as_ref()
            && cache.size == size
            && cache.all == state.show_all_platforms
            && cache.section == store.section
            && cache.query == *query
        {
            return cache.ids.clone();
        }
        let include = |id: &str, kind: &str, compatible: bool| {
            (compatible || state.show_all_platforms)
                && match store.section.as_str() {
                    "favorites" => store.favorites.contains(id),
                    "themes" => matches!(kind, "complete" | "colors" | "mixed"),
                    "icons" => matches!(kind, "icons" | "mixed"),
                    "plugin" => kind == "plugin",
                    _ => true,
                }
        };
        let mut ids = Vec::new();
        if store.section == "installed" {
            if let Some(registry) = &self.plugins.registry {
                for m in registry.plugins() {
                    let tags =
                        installed_tags(m, installed_kind(registry, m), store.installed_card(m));
                    if (store.category.is_empty()
                        || store.category == "all"
                        || tags.contains(&store.category.as_str()))
                        && matches_manifest(m, &tags, query)
                    {
                        ids.push(GridItem::Installed(m.id.clone()));
                    }
                }
            }
        } else {
            for (i, c) in store.cards.iter().enumerate() {
                if include(&c.id, &c.kind, c.compatible())
                    && (store.category.is_empty()
                        || store.category == "all"
                        || c.tags.contains(&store.category))
                    && (query.is_empty()
                        || query.matches(&format!(
                            "{} {} {} {} {} {} {}",
                            c.id,
                            c.name,
                            c.description,
                            c.author,
                            c.source,
                            c.kind,
                            self.market_label(&c.kind)
                        )))
                {
                    ids.push(GridItem::Catalog(i))
                }
            }
            let signed_ids = store
                .cards
                .iter()
                .map(|c| c.id.as_str())
                .collect::<std::collections::HashSet<_>>();
            for (i, item) in state.entries.iter().enumerate() {
                let m = &item.manifest;
                if !signed_ids.contains(m.id.as_str())
                    && include(&m.id, kind(m), item.compatible())
                    && (store.category.is_empty()
                        || store.category == "all"
                        || categories(m).contains(&store.category.as_str()))
                    && matches_manifest(m, &categories(m), query)
                {
                    ids.push(GridItem::Catalog(store.cards.len() + i));
                }
            }
        }
        let ids = Arc::new(ids);
        store.results.replace(Some(Matches {
            size,
            all: state.show_all_platforms,
            section: store.section.clone(),
            query: query.clone(),
            ids: ids.clone(),
        }));
        ids
    }
    pub(super) fn market_label(&self, key: &str) -> String {
        self.ui.label(&format!("center.{key}")).to_string()
    }
    pub(super) fn store_button(
        &self,
        op: &str,
        key: &str,
        label: &str,
        selected: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let b = text_button(
            item_id(&format!("market-{op}"), key),
            self.market_label(label),
            self.palette,
            selected,
        )
        .text_size(px(13.));
        let op = op.to_string();
        let key = key.to_string();
        if self.plugins.busy && matches!(op.as_str(), "install" | "upgrade" | "remove" | "rollback")
        {
            return crate::player::widgets::disabled(b);
        }
        b.cursor_pointer()
            .on_click(cx.listener(move |v, _, _, cx| v.market_action(&op, &key, cx)))
    }
    pub(super) fn market_art(&self, tile: &Tile, height: f32) -> Div {
        let p = self.palette;
        let panel = row()
            .relative()
            .overflow_hidden()
            .w_full()
            .flex_none()
            .h(px(height))
            .justify_center()
            .rounded(px(10.))
            .bg(p.strong);
        if let Some(image) = tile
            .image
            .as_ref()
            .and_then(|k| self.plugins.center.store.images.get(k))
        {
            return panel.child(img(image.clone()).size_full().object_fit(if height > 160. {
                ObjectFit::Contain
            } else {
                ObjectFit::Cover
            }));
        }
        let (bg, bar, tint) = match tile.id.as_str() {
            "dev.openplayer.theme.midnight.blue" => (0x091323, 0x101f34, 0x66d9eb),
            "dev.openplayer.theme.oled.black" => (0, 0x131313, 0xf5ac66),
            "dev.openplayer.theme.arctic.white" => (0xf3f7fa, 0xe1ebf4, 0x12639b),
            "dev.openplayer.theme.lavender" => (0x1b1626, 0x36294c, 0xd7b6ff),
            _ => {
                return panel.bg(p.accent_soft).child(if tile.kind == "icons" {
                    row().gap_4().children(
                        ["previous", "play", "next", "list"]
                            .into_iter()
                            .map(|name| icon(name, p.accent, 26.)),
                    )
                } else {
                    row().child(icon(&tile.symbol, p.accent, 42.))
                });
            }
        };
        panel.bg(rgb(bg)).child(icon("play", rgb(tint), 30.)).child(
            row()
                .absolute()
                .bottom_2()
                .left_2()
                .right_2()
                .px_2()
                .py_1()
                .bg(rgb(bar))
                .rounded_md()
                .child(icon("pause", rgb(tint), 13.))
                .child(div().flex_1().h(px(3.)).bg(rgb(tint)))
                .child(icon("fullscreen", rgb(tint), 13.)),
        )
    }

    fn market_rows(
        &mut self,
        range: std::ops::Range<usize>,
        ids: &[GridItem],
        cols: usize,
        tile_width: f32,
        cx: &mut Context<Self>,
    ) -> Vec<Div> {
        let p = self.palette;
        let lang = resolve_language(&self.ui.language);
        let mut rows = Vec::new();
        for index in range {
            let mut line = row().items_start().gap_3().h(px(244.)).pr_2();
            for offset in 0..cols {
                let Some(entry) = ids.get(index * cols + offset) else {
                    break;
                };
                let state = &self.plugins.center;
                let (tile, local_status) = match entry {
                    GridItem::Catalog(n) => {
                        if *n >= state.store.cards.len() + state.entries.len() {
                            continue;
                        }
                        (state.tile(*n, lang), None)
                    }
                    GridItem::Installed(id) => {
                        let Some(registry) = &self.plugins.registry else {
                            continue;
                        };
                        let Some(m) = registry.plugin(id) else {
                            continue;
                        };
                        let mut tile = Tile::manifest(m, lang);
                        tile.kind = installed_kind(registry, m).into();
                        tile.image = state
                            .store
                            .installed_card(m)
                            .and_then(|c| c.previews.first())
                            .cloned();
                        let status = self.ui.label(if self.is_plugin_enabled(registry, id) {
                            "plugins.enabled"
                        } else {
                            "plugins.disabled"
                        });
                        (
                            tile,
                            Some(format!(
                                "{status}  ·  v{}  ·  {}",
                                m.version,
                                m.author.as_deref().unwrap_or(&m.id)
                            )),
                        )
                    }
                };
                if let Some(key) = &tile.image {
                    self.market_image(key, cx)
                }
                let tag = self.market_label(&tile.kind);
                let official = tile.source.eq_ignore_ascii_case(OFFICIAL);
                let status = if !tile.compatible {
                    "unsupportedPlatform"
                } else if self
                    .plugins
                    .registry
                    .as_ref()
                    .is_some_and(|r| r.plugin(&tile.id).is_some())
                {
                    "installed"
                } else if official {
                    "official"
                } else {
                    "community"
                };
                let key = tile.id.clone();
                line = line.child(
                    column()
                        .id(item_id("market-tile", &key))
                        .gap_1()
                        .h(px(232.))
                        .p_2()
                        .w(px(tile_width))
                        .flex_none()
                        .rounded(px(13.))
                        .bg(p.control)
                        .border_1()
                        .border_color(p.line)
                        .overflow_hidden()
                        .hover(move |s| s.bg(p.hover).border_color(p.accent_border))
                        .cursor_pointer()
                        .on_click(
                            cx.listener(move |v, _, _, cx| v.market_action("detail", &key, cx)),
                        )
                        .child(self.market_art(&tile, 112.))
                        .child(
                            row()
                                .pt_1()
                                .child(
                                    div()
                                        .flex_1()
                                        .truncate()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(tile.name),
                                )
                                .child(div().text_xs().text_color(p.accent).child(tag)),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.muted)
                                .h(px(35.))
                                .overflow_hidden()
                                .child(tile.description),
                        )
                        .child(div().truncate().text_color(p.faint).text_xs().child(
                            local_status.unwrap_or_else(|| {
                                format!("{}  ·  {}", self.market_label(status), tile.source)
                            }),
                        )),
                );
            }
            rows.push(line);
        }
        rows
    }

    pub(super) fn market_body(&mut self, w: &Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let width = f32::from(w.viewport_size().width);
        let narrow = width < 850.;
        let nav_width = if narrow { 136. } else { 172. };
        // GPUI measures uniform list rows at their intrinsic width. Give every
        // tile an explicit width so a short last row keeps the same columns.
        let rem = f32::from(w.rem_size());
        let grid_width = width - nav_width - 2.5 * rem - 2.;
        let cols = (grid_width / 248.).floor().clamp(1., 6.) as usize;
        let tile_width = ((grid_width - (cols - 1) as f32 * 0.75 * rem) / cols as f32)
            .floor()
            .max(1.);
        let detail = self.plugins.center.store.detail.clone();
        let store = &self.plugins.center.store;
        let installed = store.section == "installed";
        let card = detail
            .as_ref()
            .and_then(|id| {
                if installed {
                    store.installed_card(self.plugins.registry.as_ref()?.plugin(id)?)
                } else {
                    store.cards.iter().find(|c| &c.id == id)
                }
            })
            .cloned();
        let gallery = self.plugins.center.store.gallery;
        if let Some(card) = &card {
            if let Some(key) = card.previews.get(gallery) {
                self.market_image(key, cx);
            }
            for key in &card.previews {
                self.market_image(key, cx);
            }
        }
        let state = &self.plugins.center;
        let store = &state.store;
        let b =
            |op: &str, key: &str, label: &str, on: bool| self.store_button(op, key, label, on, cx);
        let nav = column()
            .flex_none()
            .w(px(nav_width))
            .gap_1()
            .pr_2()
            .children(
                [
                    "discover",
                    "plugin",
                    "themes",
                    "icons",
                    "favorites",
                    "installed",
                    "updates",
                    "sources",
                ]
                .into_iter()
                .map(|key| {
                    let text = if key == "themes" {
                        self.ui.label("search.themes").to_string()
                    } else {
                        self.market_label(key)
                    };
                    let glyph = match key {
                        "discover" => "search",
                        "plugin" => "plugin",
                        "themes" => "settings",
                        "icons" => "category",
                        "favorites" => "bookmark",
                        "installed" => "check",
                        "updates" => "restart",
                        _ => "folder",
                    };
                    let active = key == store.section;
                    row()
                        .id(item_id("market-nav", key))
                        .px_3()
                        .h(px(36.))
                        .rounded(px(9.))
                        .overflow_hidden()
                        .cursor_pointer()
                        .when(active, |el| el.bg(p.accent_soft).text_color(p.accent))
                        .hover(move |s| s.bg(p.hover))
                        .child(icon(glyph, if active { p.accent } else { p.muted }, 16.))
                        .child(div().truncate().child(text))
                        .on_click(
                            cx.listener(move |v, _, _, cx| v.market_action("section", key, cx)),
                        )
                }),
            )
            .child(div().flex_1())
            .child(b("developer", "", "developer", false).px_1().text_xs());
        let mut content = column().min_h_0().flex_1().gap_3();
        if let Some(id) = detail {
            content = content.child(self.market_detail(&id, card.as_ref(), cx))
        } else if store.section == "updates" {
            let mut list = column().id("market-manage").overflow_y_scroll();
            list = list.child(
                row()
                    .child(b("check", "", "check", false))
                    .child(b("all", "", "all", true)),
            );
            if let Some(reg) = &self.plugins.registry {
                let lang = resolve_language(&self.ui.language);
                let mut count = 0;
                for m in reg.plugins().filter(|m| {
                    matches!(
                        self.plugins.updates.get(&m.id),
                        Some(UpdateStatus::Available(_))
                    )
                }) {
                    count += 1;
                    list = list.child(
                        column()
                            .p_3()
                            .rounded_lg()
                            .bg(p.control)
                            .child(
                                row()
                                    .child(icon(playback_controls::playback_icon(m), p.accent, 18.))
                                    .child(div().flex_1().truncate().child(format!(
                                        "{}   ·   {}",
                                        m.name.for_locale(lang),
                                        m.version
                                    )))
                                    .when(
                                        matches!(
                                            self.plugins.updates.get(&m.id),
                                            Some(UpdateStatus::Available(_))
                                        ),
                                        |d| {
                                            d.child(b(
                                                "upgrade",
                                                &m.id,
                                                if state.review_update.as_ref() == Some(&m.id) {
                                                    "accept"
                                                } else {
                                                    "updates"
                                                },
                                                true,
                                            ))
                                        },
                                    ),
                            )
                            .child(self.package_controls(m, cx)),
                    );
                }
                if count == 0 {
                    list = list.child(self.market_label("noUpdates"))
                }
            }
            content = content.child(list)
        } else if store.section == "sources" {
            content = content.child(
                column()
                    .id("market-sources")
                    .overflow_y_scroll()
                    .child(
                        row()
                            .child(b("channel", "stable", "stable", !store.testing))
                            .when(market::configured(true), |d| {
                                d.child(b("channel", "testing", "testing", store.testing))
                            }),
                    )
                    .child(div().text_color(p.accent).child(OFFICIAL))
                    .child(self.market_label("hint"))
                    .child(row().child(b("add", "", "subscribe", false)))
                    .children(state.sources.iter().map(|s| {
                        row()
                            .child(div().flex_1().child(s.clone()))
                            .child(b("forget", s, "remove", false))
                    }))
                    .child(div().text_color(p.muted).child(self.market_label("risk"))),
            );
        } else {
            let matches = self.market_matches();
            let rows = matches.len().div_ceil(cols);
            content = content
                .child(
                    row()
                        .child(self.search_box(true, cx))
                        .when(!installed, |d| d.child(b("discover", "", "refresh", false)))
                        .when(installed, |d| d.child(b("check", "", "check", false))),
                )
                .child(
                    row()
                        .child(div().flex_1().text_color(p.muted).child(format!(
                            "{}  ·  {}",
                            self.market_label(if installed {
                                "installed"
                            } else if store.testing {
                                "testing"
                            } else {
                                "stable"
                            }),
                            matches.len()
                        )))
                        .when(!installed, |d| {
                            d.child(b(
                                "platforms",
                                "",
                                "showAllPlatforms",
                                state.show_all_platforms,
                            ))
                        }),
                );
            if store.section == "plugin" || installed {
                let tags = if installed {
                    &CATEGORIES[..]
                } else {
                    &CATEGORIES[..7]
                };
                content = content.child(row().flex_wrap().children(tags.iter().map(|&key| {
                    let active =
                        store.category == key || (key == "all" && store.category.is_empty());
                    text_button(
                        item_id("market-tag", key),
                        self.ui.label(&format!("search.{key}")),
                        p,
                        active,
                    )
                    .text_xs()
                    .px_2()
                    .on_click(cx.listener(move |v, _, _, cx| v.market_action("category", key, cx)))
                })));
            }
            if rows > 0 {
                content = content.child(
                    uniform_list(
                        "market-grid",
                        rows,
                        cx.processor(move |v, range, _, cx| {
                            v.market_rows(range, &matches, cols, tile_width, cx)
                        }),
                    )
                    .track_scroll(&store.scroll)
                    .flex_1()
                    .min_h_0()
                    .w_full(),
                );
            } else if !state.fetching {
                content = content.child(
                    div()
                        .text_color(p.muted)
                        .child(self.ui.label("search.empty")),
                )
            }
        }
        if state.fetching || store.pending {
            content = content.child(
                div()
                    .text_color(p.accent)
                    .child(self.market_label("loading")),
            )
        }
        if let Some(i) = &state.installation {
            content = content.child(self.install_status(i))
        }
        if !state.failures.is_empty() {
            content = content.child(
                row()
                    .child(
                        div()
                            .truncate()
                            .flex_1()
                            .text_color(p.danger)
                            .child(state.failures.join(" · ")),
                    )
                    .child(b("discover", "", "retry", false)),
            )
        }
        if let Some(msg) = &self.plugins.message {
            content = content.child(div().text_sm().text_color(p.accent).child(msg.clone()))
        }
        column()
            .size_full()
            .overflow_hidden()
            .p_3()
            .gap_3()
            .text_sm()
            .text_color(p.text)
            .bg(p.surface)
            .when(
                !cfg!(windows) && !w.is_maximized() && !w.is_fullscreen(),
                |d| d.rounded(px(13.)).border_1().border_color(p.line),
            )
            .child(header(w, p, self.market_label("market")))
            .child(
                if store.enlarged
                    && let Some(card) = &card
                {
                    self.market_lightbox(card, cx)
                } else {
                    div()
                        .flex()
                        .min_h_0()
                        .flex_1()
                        .gap_2()
                        .child(nav)
                        .child(content)
                },
            )
    }
}

fn header(window: &Window, p: Palette, title: String) -> Div {
    let drag = div()
        .flex()
        .flex_1()
        .min_w_0()
        .items_center()
        .gap_2()
        .h_full()
        .window_control_area(gpui::WindowControlArea::Drag)
        .child(icon("settings", p.accent, 19.))
        .child(div().font_weight(FontWeight::BOLD).text_base().child(title))
        .child(div().flex_1());
    #[cfg(unix)]
    let drag = drag.on_mouse_down(gpui::MouseButton::Left, |event, w, _| {
        if event.click_count == 2 {
            w.zoom_window()
        } else {
            w.start_window_move()
        }
    });
    let button = |key| crate::player::player_view::caption(key, p);
    let min = button("minimize");
    let max = button(if window.is_maximized() {
        "restore"
    } else {
        "maximize"
    });
    let close = button("close");
    #[cfg(windows)]
    let controls = [
        min.window_control_area(gpui::WindowControlArea::Min),
        max.window_control_area(gpui::WindowControlArea::Max),
        close.window_control_area(gpui::WindowControlArea::Close),
    ];
    #[cfg(unix)]
    let controls = [
        min.on_click(|_, w, _| w.minimize_window()),
        max.on_click(|_, w, _| w.zoom_window()),
        close.on_click(|_, w, _| w.remove_window()),
    ];
    row().h(px(35.)).flex_none().child(drag).children(controls)
}
