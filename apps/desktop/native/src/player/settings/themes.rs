use super::*;
use crate::player::theme::catalog::{Choice, tokens};
use openplayer_plugin_sdk::theme::{Appearance, ThemeKind};

pub(in crate::player) fn sample(p: Palette) -> Div {
    div()
        .relative()
        .w_full()
        .rounded(px(p.radius))
        .overflow_hidden()
        .flex()
        .flex_col()
        .h(px(78.))
        .p_2()
        .gap_1()
        .bg(p.surface)
        .child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(div().rounded_full().size(px(7.)).bg(p.accent))
                .child(div().rounded_full().h(px(4.)).w(px(42.)).bg(p.text))
                .child(div().flex_1())
                .children(
                    [p.muted, p.faint, p.danger].map(|c| div().size(px(5.)).rounded_full().bg(c)),
                ),
        )
        .child(
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .child(icon("play", p.accent, 20.)),
        )
        .child(
            div()
                .flex()
                .items_center()
                .rounded(px(p.radius / 2.))
                .bg(p.transport)
                .gap_1()
                .p_1()
                .child(icon("pause", p.text, 10.))
                .child(
                    div()
                        .flex_1()
                        .h(px(p.track.min(6.)))
                        .rounded_full()
                        .bg(p.line)
                        .child(
                            div()
                                .h_full()
                                .w(gpui::relative(0.58))
                                .rounded_full()
                                .bg(p.progress),
                        ),
                )
                .child(icon("volume", p.volume, 10.)),
        )
}

impl PlayerView {
    pub(in crate::player) fn import_themes(&mut self, cx: &mut Context<Self>) {
        let files = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(self.ui.label("design.import")),
        });
        cx.spawn(async move |view, cx| {
            if let Ok(Ok(Some(files))) = files.await {
                let _ = view.update(cx, |v, cx| v.preview_plugin_files(files, cx));
            }
        })
        .detach();
    }
    pub(super) fn theme_settings(&self, cx: &Context<Self>) -> Div {
        let p = self.palette;
        let ui = &self.ui;
        let current = &ui.choice;
        let system = current.selected == "system";
        let change = |id: &str, name: SharedString, active: bool, next: Choice| {
            command(
                text_button(item_id("design", id), name, p, active),
                "themeChoice",
                json!(next),
                true,
                cx,
            )
        };
        let tr = |key: &str| ui.label(&format!("design.{key}"));
        let mut follow = current.clone();
        follow.selected = if system {
            ui.theme_id.clone().unwrap_or_default()
        } else {
            "system".into()
        };
        let mut sync = current.clone();
        sync.tint_app_icon = !current.tint_app_icon;
        let mut bar = div()
            .flex()
            .flex_wrap()
            .gap_2()
            .items_center()
            .child(heading(ui.label("search.themes"), p))
            .child(div().flex_1())
            .child(change("system", tr("system"), system, follow));
        for (label, intent) in [
            ("designer", "themeDesigner"),
            ("market", "themeMarket"),
            ("import", "themeImport"),
        ] {
            bar = bar.child(command(
                text_button(item_id("open", label), tr(label), p, label == "designer"),
                intent,
                Value::Null,
                true,
                cx,
            ));
        }
        let cards = div().flex().flex_wrap().gap_2().children(
            ui.themes
                .iter()
                .filter(|t| t.bundle.theme.kind != ThemeKind::Icons)
                .map(|t| {
                    let local = Palette::new(Some(&tokens(&t.bundle)), 0.7, 0.85);
                    let light = t.bundle.theme.appearance == Appearance::Light;
                    let mut choice = current.clone();
                    if system {
                        if light {
                            choice.light = t.id.clone();
                        } else {
                            choice.dark = t.id.clone();
                        }
                    } else {
                        choice.selected = t.id.clone();
                    }
                    let active = if system {
                        t.id == current.light || t.id == current.dark
                    } else {
                        ui.theme_id.as_ref() == Some(&t.id)
                    };
                    command(
                        div()
                            .id(item_id("theme", &t.id))
                            .w(px(178.))
                            .rounded(px(p.radius))
                            .p_1()
                            .border_1()
                            .border_color(if active { p.accent } else { p.line })
                            .bg(if active {
                                p.selected_control()
                            } else {
                                p.control
                            })
                            .hover(move |s| s.border_color(p.accent))
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(sample(local))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .px_1()
                                    .py_1()
                                    .text_xs()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_color(p.text)
                                            .child(t.name.clone()),
                                    )
                                    .child(div().text_color(p.muted).child(tr(if light {
                                        "light"
                                    } else {
                                        "dark"
                                    })))
                                    .when(active, |d| d.child(icon("check", p.accent, 12.))),
                            ),
                        "themeChoice",
                        json!(choice),
                        true,
                        cx,
                    )
                }),
        );
        let mut default = current.clone();
        default.icons = None;
        let mut packs = div()
            .flex()
            .flex_wrap()
            .gap_2()
            .items_center()
            .child(change(
                "no-pack",
                ui.label("settings.appearance.followTheme"),
                current.icons.is_none(),
                default,
            ));
        for t in ui
            .themes
            .iter()
            .filter(|t| !t.bundle.theme.icons.is_empty())
        {
            let mut next = current.clone();
            next.icons = Some(t.id.clone());
            packs = packs.child(change(
                &t.id,
                t.name.clone().into(),
                current.icons.as_ref() == Some(&t.id),
                next,
            ));
        }
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                card(p)
                    .id("find-theme")
                    .anchor_scroll(
                        self.search_anchor("settings.appearance.builtInTheme")
                            .or_else(|| self.search_anchor("design.designer")),
                    )
                    .child(bar)
                    .child(cards),
            )
            .child(
                card(p)
                    .id("find-icons")
                    .anchor_scroll(
                        self.search_anchor("design.icons")
                            .or_else(|| self.search_anchor("design.sync")),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .flex_wrap()
                            .child(heading(tr("icons"), p))
                            .child(change("sync", tr("sync"), current.tint_app_icon, sync)),
                    )
                    .child(packs),
            )
    }
}
