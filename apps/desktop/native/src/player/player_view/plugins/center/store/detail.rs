use super::*;
use crate::player::locale::resolve_language;

impl PlayerView {
    pub(super) fn market_detail(&self, id: &str, card: Option<&Card>, cx: &Context<Self>) -> Div {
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
        let Some((index, item)) = state
            .entries
            .iter()
            .enumerate()
            .find(|(_, e)| e.manifest.id == id)
        else {
            return body;
        };
        let m = &item.manifest;
        let lang = resolve_language(&self.ui.language);
        let mut tile = state.tile(store.cards.len() + index, lang);
        let mut info = div()
            .id(item_id("market-info", id))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_3()
            .min_h_0()
            .flex_1()
            .pr_2();
        if let Some(card) = card {
            tile.image = card.previews.get(store.gallery).cloned();
            tile.kind = card.kind.clone()
        }
        info = info.child(self.market_art(&tile, 216.));
        if let Some(card) = card
            && card.previews.len() > 1
        {
            info = info.child(row().children((0..card.previews.len()).map(|n| {
                text_button(("gallery", n), format!("{}", n + 1), p, n == store.gallery).on_click(
                    cx.listener(move |v, _, _, cx| v.market_action("gallery", &n.to_string(), cx)),
                )
            })));
        }
        let installed = self.plugins.registry.as_ref().and_then(|r| r.plugin(id));
        let upgrade = self
            .plugins
            .registry
            .as_ref()
            .and_then(|r| r.catalog_update(item))
            .is_some();
        let official = item.source().eq_ignore_ascii_case(OFFICIAL);
        let fav = store.favorites.contains(id);
        let retired = card.is_some_and(|c| c.state == "deprecated");
        info = info
            .child(
                row()
                    .child(
                        div()
                            .text_xl()
                            .font_weight(FontWeight::BOLD)
                            .child(tile.name),
                    )
                    .child(
                        div()
                            .text_color(p.accent)
                            .child(self.market_label(&tile.kind)),
                    )
                    .children(self.ai_tool_badge(m)),
            )
            .child(div().text_color(p.muted).text_xs().child(format!(
                    "{}   ·   {}   ·   v{}   ·   {}   ·   {:.1} KiB",
                    m.author.as_deref().unwrap_or("—"),
                    item.source(),
                    m.version,
                    card.map(|c| c.license.as_str()).unwrap_or(if official {
                        "MIT"
                    } else {
                        "—"
                    }),
                    item.download_size() as f64 / 1024.
                )))
            .child(tile.description)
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
            .child(b("favorite", id, "favorites", fav))
            .child(b("share", id, "share", false))
            .child(b("report", &item.source(), "report", false));
        if m.runtime == Some(Runtime::Theme) && item.compatible() && self.designer.is_none() {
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
                            && !store.cards.iter().any(|c| c.id == e.manifest.id)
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
