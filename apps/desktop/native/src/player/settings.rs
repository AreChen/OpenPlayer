mod ai;
#[cfg(windows)]
mod explorer;
#[cfg(windows)]
mod picture;
pub(super) mod themes;

use gpui::{
    Context, Div, ElementId, FontWeight, MouseButton, SharedString, Stateful, Window, div,
    prelude::*, px,
};
use gpui_ce_motion::Frame;
use serde_json::{Value, json};

#[cfg(windows)]
pub(super) use explorer::ExplorerPreview;
#[cfg(windows)]
pub(super) const ASSOCIATIONS: &str = "associations";

use super::{
    interaction::{Gesture, HIDE_DELAYS},
    player_view::{EditTarget, PlayerView},
    theme::{Palette, icon, parse},
    toolbar::NativePlaybackControl,
    widgets::{
        command, heading, icon_button, item_id, row, slider, text_button, text_button_content,
        tooltip,
    },
    window_layout::COMPACT_WIDTH,
};

pub(super) struct SearchJump {
    handle: gpui::ScrollHandle,
    anchor: gpui::ScrollAnchor,
    key: String,
}

impl PlayerView {
    fn display_label(&self, key: &str) -> gpui::AnyElement {
        self.language_reveal
            .display(self.ui.label(key), self.palette.accent)
    }

    fn search_anchor(&self, key: &str) -> Option<gpui::ScrollAnchor> {
        self.search_jump
            .as_ref()
            .filter(|jump| jump.key == key)
            .map(|jump| jump.anchor.clone())
    }
    fn search_settings(&self, cx: &Context<Self>) -> Div {
        use super::locale::label;
        let query = &self.settings_search.query;
        let mut results = Vec::new();
        let mut add = |section: &'static str, key: &str, title: String, extra: &str| {
            let nav = format!("settings.nav.{section}");
            let text = format!(
                "{} {} {} {} {} {} {}",
                title,
                extra,
                key,
                label("en-US", key),
                label("zh-CN", key),
                label("en-US", &nav),
                label("zh-CN", &nav)
            );
            if !query.matches(&text) {
                return;
            }
            let target = key.to_string();
            let id = item_id(&format!("find-{section}"), key);
            results.push(
                row(id, self.palette, false)
                    .child(div().flex_1().truncate().child(title))
                    .child(
                        div()
                            .text_color(self.palette.muted)
                            .text_size(px(12.))
                            .child(self.ui.label(&nav)),
                    )
                    .on_click(cx.listener(move |v, _, window, cx| {
                        if target == "settings.appearance.freePick" {
                            v.accent_expanded = true;
                        }
                        v.send("settingsSection", json!(section), cx);
                        if section == "plugins" {
                            v.go_to_plugin_tab(
                                match target.as_str() {
                                    "center.discover" => 1,
                                    "center.updates" => 2,
                                    _ => 0,
                                },
                                cx,
                            );
                        } else {
                            let handle = gpui::ScrollHandle::new();
                            let anchor = gpui::ScrollAnchor::for_handle(handle.clone());
                            v.search_jump = Some(SearchJump {
                                handle,
                                anchor: anchor.clone(),
                                key: target.clone(),
                            });
                            window.on_next_frame(move |window, cx| anchor.scroll_to(window, cx));
                        }
                        cx.notify();
                    })),
            );
        };
        for key in [
            "design.remember",
            "design.icons",
            "design.designer",
            "design.sync",
            "design.panelOpacity",
        ] {
            add("appearance", key, self.ui.label(key).to_string(), "");
        }
        for (section, keys) in [
            (
                "appearance",
                &[
                    "builtInTheme",
                    "accent",
                    "freePick",
                    "titlebarOpacity",
                    "transportOpacity",
                    "language",
                ][..],
            ),
            #[cfg(windows)]
            (
                "picture",
                &[
                    "hdr",
                    "mapping",
                    "brightness",
                    "contrast",
                    "saturation",
                    "hue",
                    "gamma",
                    "sharpen",
                ],
            ),
            (
                "playback",
                &[
                    "incognito",
                    "timelinePreview",
                    "quietKeyboard",
                    "controlsIdle",
                    "clearHistory",
                ],
            ),
            ("toolbar", &["native", "plugins"]),
            ("menu", &["description", "plugins"]),
            (
                "about",
                &[
                    "version",
                    "license",
                    "repository",
                    "contributors",
                    "releases",
                    "checkForUpdates",
                ],
            ),
        ] {
            for name in keys {
                let key = format!("settings.{section}.{name}");
                let desc = format!("{key}Description");
                let extra = format!("{} {}", label("zh-CN", &desc), label("en-US", &desc));
                add(section, &key, self.ui.label(&key).to_string(), &extra);
            }
        }
        #[cfg(windows)]
        for (name, alias, keywords) in [
            (
                "defaultPlayerTitle",
                "defaultApps",
                "Windows 格式 打开方式 默认应用 default apps file type open with",
            ),
            (
                "verbTitle",
                "verbLabel",
                "右键菜单 资源管理器 context menu explorer",
            ),
            ("title", "register", "Windows 缩略图 缩略图预览 thumbnails"),
        ] {
            let key = format!("settings.shellPreview.{name}");
            let alias = format!("settings.shellPreview.{alias}");
            add(
                ASSOCIATIONS,
                &key,
                self.ui.label(&key).to_string(),
                &format!(
                    "{keywords} {} {}",
                    label("zh-CN", &alias),
                    label("en-US", &alias)
                ),
            );
        }
        for (section, extra) in [
            (
                "ai",
                "MCP Skill Codex Claude Code OpenCode Pi 安装 助手 assistants",
            ),
            (
                "automation",
                "定时 停止 播完退出 步骤 睡眠 schedule timer sleep playlist workflow",
            ),
        ] {
            let key = format!("settings.{section}.title");
            add(section, &key, self.ui.label(&key).to_string(), extra);
        }
        for key in ["center.installed", "center.discover", "center.updates"] {
            add(
                "plugins",
                key,
                self.ui.label(key).to_string(),
                "插件市场 marketplace",
            );
        }
        for item in super::menu::ITEMS {
            if item.action == "openSettings" {
                continue;
            }
            let key = format!("contextMenu.{}", item.label);
            add(
                "menu",
                &key,
                format!(
                    "{} · {}",
                    self.ui.label("settings.nav.menu"),
                    self.ui.label(&key)
                ),
                item.action,
            );
        }
        for control in NativePlaybackControl::ALL {
            let key = control.label();
            add(
                "toolbar",
                key,
                self.ui.label(key).to_string(),
                control.action(),
            );
        }
        add(
            "shortcuts",
            "settings.shortcuts.mouse",
            self.ui.label("settings.shortcuts.mouse").to_string(),
            &self.ui.label("settings.shortcuts.mouseHint"),
        );
        for shortcut in self
            .ui
            .shortcut_rows
            .iter()
            .chain(self.plugin_shortcuts().iter())
        {
            add(
                "shortcuts",
                &format!("shortcuts.actions.{}", shortcut.id),
                shortcut.label.clone(),
                shortcut.binding.as_deref().unwrap_or(""),
            );
        }
        let empty = results.is_empty();
        div()
            .flex()
            .flex_col()
            .gap_1()
            .children(results)
            .when(empty, |d| {
                d.child(
                    div()
                        .text_color(self.palette.muted)
                        .p_3()
                        .child(self.ui.label("search.empty")),
                )
            })
    }
    pub(super) fn settings_dialog(
        &self,
        section: &str,
        motion: Frame,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let ui = &self.ui;
        let palette = self.palette;
        let nav = [
            ("appearance", "palette"),
            ("playback", "play"),
            #[cfg(windows)]
            (ASSOCIATIONS, "file"),
            #[cfg(windows)]
            ("picture", "tracks"),
            ("toolbar", "mediaTracks"),
            ("menu", "list"),
            ("shortcuts", "settings"),
            ("plugins", "plugin"),
            ("automation", "schedule"),
            ("ai", "sparkles"),
            ("about", "info"),
        ];
        let size = window.viewport_size();
        let compact = size.width < COMPACT_WIDTH;
        let width = (size.width - px(if compact { 20. } else { 56. })).min(px(1000.));
        let nav_width = px(if compact { 108. } else { 158. });
        let content_padding = px(if compact { 8. } else { 16. });
        let searching = !self.settings_search.query.is_empty();
        let content = if searching {
            self.search_settings(cx)
        } else {
            match section {
                "playback" => self.playback_settings(cx),
                #[cfg(windows)]
                ASSOCIATIONS => div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(self.default_app_settings(cx))
                    .child(self.play_verb_settings(cx))
                    .child(self.explorer_settings(cx)),
                #[cfg(windows)]
                "picture" => self.picture_settings(cx),
                "toolbar" => self.toolbar_settings(cx),
                "menu" => self.menu_settings(cx),
                "shortcuts" => self.shortcut_settings(cx),
                "plugins" => {
                    self.plugin_settings(width - nav_width - content_padding * 2. >= px(430.), cx)
                }
                "automation" => self.plan_settings(cx),
                "ai" => self.ai_settings(cx),
                "about" => self.about(cx),
                _ => self.appearance(window, cx),
            }
        };
        let pane = div().id(SharedString::from(format!(
            "settings-{section}-{searching}"
        )));
        #[cfg(all(test, windows))]
        let pane = pane.track_scroll(&self.settings_scroll);
        let content = pane
            .when_some(
                self.search_jump.as_ref().filter(|_| !searching),
                |d, jump| d.track_scroll(&jump.handle),
            )
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            // Precision touchpads can send separate horizontal and vertical messages.
            // Do not redirect horizontal drift into the only scrollable axis.
            .restrict_scroll_to_axis()
            .p(content_padding)
            .child(
                content
                    .relative()
                    .top(px(motion.target().y_px()))
                    .opacity(motion.target().alpha()),
            );
        #[cfg(windows)]
        let content = content.when(!searching && section == "plugins", |content| {
            content.track_scroll(&self.plugin_settings_scroll)
        });
        // Leave the video unobscured while adjusting a playing or paused picture.
        #[cfg(windows)]
        if section == "picture" && !searching && self.ui.loaded && !self.ui.audio_only {
            return div()
                .absolute()
                .inset_0()
                .flex()
                .justify_end()
                .p_2()
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| this.send("closeSettings", Value::Null, cx)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .w(px(326.).min(size.width - px(16.)))
                        .h_full()
                        .rounded(px(14.))
                        .bg(palette.surface)
                        .border_1()
                        .border_color(palette.line)
                        .occlude()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .p_2()
                                .child(command(
                                    text_button_content(
                                        "picture-back",
                                        self.display_label("settings.title"),
                                        palette,
                                        false,
                                    ),
                                    "settingsSection",
                                    json!("playback"),
                                    true,
                                    cx,
                                ))
                                .child(command(
                                    text_button(
                                        "picture-done",
                                        ui.label("settings.picture.done"),
                                        palette,
                                        true,
                                    ),
                                    "closeSettings",
                                    Value::Null,
                                    true,
                                    cx,
                                )),
                        )
                        .child(content),
                );
        }
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(palette.overlay)
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.send("closeSettings", Value::Null, cx)),
            )
            .child(
                div()
                    .w(width)
                    .h((size.height - px(56.)).min(px(640.)))
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .occlude()
                    .rounded(px(14.))
                    .bg(palette.surface)
                    .border_1()
                    .border_color(palette.line)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .px_5()
                            .py_3()
                            .bg(palette.control)
                            .border_b_1()
                            .border_color(palette.line)
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(palette.accent)
                                            .child("OpenPlayer"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(23.))
                                            .font_weight(FontWeight::BOLD)
                                            .child(self.display_label("settings.title")),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .min_w_0()
                                    .flex_1()
                                    .mx_2()
                                    .max_w(px(310.))
                                    .child(self.search_box(false, cx)),
                            )
                            .child(command(
                                tooltip(
                                    icon_button("closeSettings", "close", palette, false),
                                    ui.label("common.close"),
                                    palette,
                                ),
                                "closeSettings",
                                Value::Null,
                                true,
                                cx,
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_h_0()
                            .child(
                                div()
                                    .id("settings-navigation")
                                    .w(nav_width)
                                    .flex_none()
                                    .overflow_y_scroll()
                                    .restrict_scroll_to_axis()
                                    .p(px(if compact { 8. } else { 12. }))
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .bg(palette.strong)
                                    .border_r_1()
                                    .border_color(palette.line)
                                    .children(nav.into_iter().map(|(id, glyph)| {
                                        command(
                                            row(id, palette, id == section)
                                                .gap_2()
                                                .flex_none()
                                                .when(compact, |item| {
                                                    item.px_2().text_size(px(12.))
                                                })
                                                .when(!compact, |item| {
                                                    item.child(
                                                        div()
                                                            .size(px(18.))
                                                            .flex_none()
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .child(icon(
                                                                glyph,
                                                                palette.accent,
                                                                17.,
                                                            )),
                                                    )
                                                })
                                                .child(div().flex_1().min_w_0().child(
                                                    self.display_label(&format!(
                                                        "settings.nav.{id}"
                                                    )),
                                                )),
                                            "settingsSection",
                                            json!(id),
                                            true,
                                            cx,
                                        )
                                    })),
                            )
                            .child(content),
                    ),
            )
    }

    fn menu_settings(&self, cx: &Context<Self>) -> Div {
        let p = self.palette;
        let ui = &self.ui;
        let choice = |id: &str, title: String, glyph: SharedString| {
            command(
                toolbar_choice_button(
                    item_id("menu-choice", id),
                    title,
                    glyph,
                    ui.menu.visible(id),
                    p,
                ),
                "toggleMenuItem",
                json!(id),
                true,
                cx,
            )
        };
        let mut page = div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(heading(ui.label("settings.nav.menu"), p))
                    .child(self.setting_button(
                        "reset-menu",
                        "common.reset",
                        "resetMenu",
                        Value::Null,
                        true,
                        cx,
                    )),
            )
            .child(
                div()
                    .text_color(p.muted)
                    .child(ui.label("settings.menu.description")),
            );
        for (group, title) in [
            "contextMenu.openMedia",
            "settings.nav.playback",
            "settings.menu.window",
        ]
        .into_iter()
        .enumerate()
        {
            let items = super::menu::ITEMS
                .iter()
                .filter(|i| i.group == group && i.action != "openSettings");
            let anchor = items
                .clone()
                .find_map(|i| self.search_anchor(&format!("contextMenu.{}", i.label)));
            page = page.child(
                card(p)
                    .id(("menu-group", group))
                    .anchor_scroll(anchor)
                    .child(heading(ui.label(title), p))
                    .child(div().flex().flex_wrap().gap_2().children(items.map(|i| {
                        let label = if i.action == "togglePlayback" {
                            format!(
                                "{} / {}",
                                ui.label("contextMenu.play"),
                                ui.label("contextMenu.pause")
                            )
                        } else {
                            ui.label(&format!("contextMenu.{}", i.label)).to_string()
                        };
                        choice(i.action, label, i.icon.into())
                    }))),
            );
        }
        let plugins = self.menu_choices();
        page.child(
            card(p)
                .id("menu-plugins")
                .anchor_scroll(self.search_anchor("settings.menu.plugins"))
                .child(heading(ui.label("settings.menu.plugins"), p))
                .when(plugins.is_empty(), |el| {
                    el.child(
                        div()
                            .text_color(p.muted)
                            .child(ui.label("settings.menu.empty")),
                    )
                })
                .child(
                    div().flex().flex_wrap().gap_2().children(
                        plugins
                            .into_iter()
                            .map(|(id, title, glyph)| choice(&id, title, glyph)),
                    ),
                ),
        )
    }

    fn toolbar_settings(&self, cx: &Context<Self>) -> Div {
        let palette = self.palette;
        let plugins = self.plugin_playback_preference_buttons(cx);
        let empty = plugins.is_empty();
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(heading(self.ui.label("settings.nav.toolbar"), palette))
                    .child(self.setting_button(
                        "reset-playback-bar",
                        "common.reset",
                        "resetPlaybackBar",
                        Value::Null,
                        true,
                        cx,
                    )),
            )
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(palette.muted)
                    .child(self.ui.label("settings.toolbar.description")),
            )
            .child(
                card(palette)
                    .id("find-native-toolbar")
                    .anchor_scroll(self.search_anchor("settings.toolbar.native").or_else(|| {
                        NativePlaybackControl::ALL
                            .into_iter()
                            .find_map(|control| self.search_anchor(control.label()))
                    }))
                    .child(heading(self.ui.label("settings.toolbar.native"), palette))
                    .child(div().flex().flex_wrap().gap_2().children(
                        NativePlaybackControl::ALL.into_iter().map(|control| {
                            command(
                                toolbar_choice_button(
                                    item_id("native-toolbar-choice", control.action()),
                                    self.ui.label(control.label()),
                                    control.glyph(),
                                    self.native_playback_control_visible(control),
                                    palette,
                                ),
                                "toggleNativePlaybackControl",
                                json!(control.action()),
                                true,
                                cx,
                            )
                        }),
                    )),
            )
            .child(
                card(palette)
                    .id("find-plugin-toolbar")
                    .anchor_scroll(self.search_anchor("settings.toolbar.plugins"))
                    .child(heading(self.ui.label("settings.toolbar.plugins"), palette))
                    .when(empty, |el| {
                        el.child(
                            div()
                                .text_size(px(13.))
                                .text_color(palette.muted)
                                .child(self.ui.label("settings.toolbar.emptyPlugins")),
                        )
                    })
                    .when(!empty, |el| {
                        el.child(div().flex().flex_wrap().gap_2().children(plugins))
                    }),
            )
    }

    fn appearance(&self, window: &Window, cx: &Context<Self>) -> Div {
        let ui = &self.ui;
        let palette = self.palette;
        let themes = self.theme_settings(cx);
        let two_columns = window.viewport_size().width >= px(1040.);
        let accents = div()
            .flex()
            .items_center()
            .gap_2()
            .flex_wrap()
            .child(self.setting_button(
                "theme-default",
                "settings.appearance.followTheme",
                "accent",
                Value::Null,
                true,
                cx,
            ))
            .children(ui.accents.iter().enumerate().map(|(index, accent)| {
                let active = ui.accent_override.as_ref() == Some(accent);
                let label = ui
                    .label("settings.appearance.useAccent")
                    .replace("{color}", accent);
                command(
                    tooltip(
                        div()
                            .id(("accent", index))
                            .size(px(28.))
                            .flex_none()
                            .rounded_full()
                            .border_1()
                            .border_color(if active { palette.text } else { palette.line })
                            .bg(parse(accent).unwrap_or(palette.accent))
                            .hover(|el| el.border_color(palette.text)),
                        label,
                        palette,
                    ),
                    "accent",
                    json!(accent),
                    true,
                    cx,
                )
            }));
        let languages = div()
            .flex()
            .flex_wrap()
            .gap_2()
            .children(ui.languages.iter().map(|language| {
                command(
                    text_button(
                        item_id("language", &language.id),
                        language.label.clone(),
                        palette,
                        ui.language == language.id,
                    ),
                    "language",
                    json!(language.id),
                    true,
                    cx,
                )
            }));
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(heading(
                        self.display_label("settings.appearance.title"),
                        palette,
                    ))
                    .child(self.setting_button(
                        "appearance-reset",
                        "common.reset",
                        "resetAppearance",
                        Value::Null,
                        true,
                        cx,
                    )),
            )
            .child(themes)
            .child(
                div()
                    .flex()
                    .gap_4()
                    .when(!two_columns, |d| d.flex_col())
                    .child(
                        card(palette)
                            .min_w_0()
                            .when(two_columns, |d| d.flex_1())
                            .id("find-accent")
                            .anchor_scroll(
                                self.search_anchor("settings.appearance.accent")
                                    .or_else(|| self.search_anchor("settings.appearance.freePick")),
                            )
                            .child(heading(
                                self.display_label("settings.appearance.accent"),
                                palette,
                            ))
                            .child(
                                accents.child(
                                    text_button(
                                        "show-color-picker",
                                        ui.label("settings.appearance.custom"),
                                        palette,
                                        self.accent_expanded,
                                    )
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .size(px(14.))
                                            .rounded_full()
                                            .bg(palette.accent)
                                            .border_1()
                                            .border_color(palette.line),
                                    )
                                    .child(icon(
                                        if self.accent_expanded {
                                            "chevronDown"
                                        } else {
                                            "chevronRight"
                                        },
                                        palette.muted,
                                        13.,
                                    ))
                                    .cursor_pointer()
                                    .on_click(cx.listener(
                                        |view, _, window, cx| {
                                            view.accent_expanded = !view.accent_expanded;
                                            if !view.accent_expanded {
                                                window.blur(cx);
                                            }
                                            cx.notify();
                                        },
                                    )),
                                ),
                            )
                            .when(self.accent_expanded, |section| {
                                section.child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_2()
                                        .w_full()
                                        .max_w(px(400.))
                                        .pt_2()
                                        .child(Self::color_picker(
                                            "custom-accent",
                                            palette.accent,
                                            false,
                                            true,
                                            palette,
                                            cx,
                                            |player, color, done, cx| {
                                                if done {
                                                    player.send(
                                                        "accent",
                                                        json!(super::theme::picker::hex(
                                                            color, false
                                                        )),
                                                        cx,
                                                    );
                                                } else {
                                                    let mut preview = player.palette;
                                                    preview.accent = color;
                                                    preview.accent_soft =
                                                        gpui::Rgba { a: 0.16, ..color };
                                                    preview.accent_muted =
                                                        gpui::Rgba { a: 0.22, ..color };
                                                    preview.accent_border =
                                                        gpui::Rgba { a: 0.42, ..color };
                                                    player.palette = preview;
                                                }
                                            },
                                        ))
                                        .child(
                                            div()
                                                .flex()
                                                .gap_2()
                                                .items_center()
                                                .child(self.player_field(
                                                    EditTarget::Accent,
                                                    window,
                                                    cx,
                                                ))
                                                .child(
                                                    text_button_content(
                                                        "apply-accent",
                                                        self.display_label("common.choose"),
                                                        palette,
                                                        false,
                                                    )
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|view, _, window, cx| {
                                                        view.commit_field(
                                                            EditTarget::Accent,
                                                            window,
                                                            cx,
                                                        );
                                                    })),
                                                ),
                                        )
                                        .when(self.invalid_accent(cx), |el| {
                                            el.child(
                                                div()
                                                    .text_size(px(12.))
                                                    .text_color(palette.danger)
                                                    .child(self.display_label(
                                                        "settings.appearance.invalidAccent",
                                                    )),
                                            )
                                        }),
                                )
                            }),
                    )
                    .child(
                        card(palette)
                            .min_w_0()
                            .when(two_columns, |d| d.flex_1())
                            .id("find-chrome")
                            .anchor_scroll(self.search_anchor("design.panelOpacity"))
                            .child(heading(
                                self.display_label("settings.appearance.chrome"),
                                palette,
                            ))
                            .child(self.opacity_setting(
                                "titlebarOpacity",
                                palette.titlebar.a as f64,
                                cx,
                            ))
                            .child(self.opacity_setting(
                                "transportOpacity",
                                palette.transport.a as f64,
                                cx,
                            ))
                            .child(self.opacity_setting(
                                "panelOpacity",
                                palette.plugin_panel.a as f64,
                                cx,
                            ))
                            .when(ui.choice.panel_opacity.is_some(), |el| {
                                let mut choice = ui.choice.clone();
                                choice.panel_opacity = None;
                                el.child(self.setting_button(
                                    "reset-panel",
                                    "settings.appearance.followTheme",
                                    "themeChoice",
                                    json!(choice),
                                    true,
                                    cx,
                                ))
                            }),
                    ),
            )
            .child(
                card(palette)
                    .id("find-language")
                    .anchor_scroll(self.search_anchor("settings.appearance.language"))
                    .child(heading(
                        self.display_label("settings.appearance.language"),
                        palette,
                    ))
                    .child(
                        div()
                            .text_color(palette.muted)
                            .child(self.display_label("settings.appearance.languageDescription")),
                    )
                    .child(languages),
            )
            .child(
                card(palette)
                    .id("find-layout")
                    .anchor_scroll(self.search_anchor("design.remember"))
                    .child(heading(ui.label("design.windowLayout"), palette))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .child(command(
                                text_button(
                                    "remember-layout",
                                    ui.label("design.remember"),
                                    palette,
                                    ui.layout.enabled,
                                ),
                                "rememberLayout",
                                json!(!ui.layout.enabled),
                                true,
                                cx,
                            ))
                            .when(ui.layout.saved.is_some(), |d| {
                                d.child(self.setting_button(
                                    "reset-layout",
                                    "design.reset",
                                    "resetLayout",
                                    Value::Null,
                                    true,
                                    cx,
                                ))
                            }),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(palette.muted)
                            .child(ui.label("design.rememberHint")),
                    ),
            )
    }

    fn opacity_setting(
        &self,
        key: &'static str,
        opacity: f64,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let palette = self.palette;
        div()
            .id(item_id("find-opacity", key))
            .anchor_scroll(self.search_anchor(&format!("settings.appearance.{key}")))
            .flex()
            .flex_col()
            .gap_1()
            .child(div().child(if key == "panelOpacity" {
                self.display_label("design.panelOpacity")
            } else {
                self.display_label(&format!("settings.appearance.{key}"))
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(slider(key, opacity, 1., palette, cx))
                    .child(
                        div()
                            .w(px(40.))
                            .flex_none()
                            .text_right()
                            .text_color(palette.muted)
                            .child(format!("{:.0}%", opacity * 100.)),
                    ),
            )
    }

    fn playback_settings(&self, cx: &Context<Self>) -> Div {
        let ui = &self.ui;
        let palette = self.palette;
        let options = [
            (
                "settings.playback.incognito",
                "settings.playback.incognitoDescription",
                "incognito",
                ui.incognito,
            ),
            (
                "settings.playback.timelinePreview",
                "settings.playback.timelinePreviewDescription",
                "timelinePreview",
                ui.timeline_preview,
            ),
            (
                "settings.playback.quietKeyboard",
                "settings.playback.quietKeyboardDescription",
                "quietKeyboard",
                ui.quiet_keyboard,
            ),
        ];
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(heading(ui.label("settings.playback.title"), palette))
            .child(
                card(palette)
                    .id("find-controls-idle")
                    .anchor_scroll(self.search_anchor("settings.playback.controlsIdle"))
                    .child(ui.label("settings.playback.controlsIdle"))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .children(HIDE_DELAYS.map(|seconds| {
                                let label = if seconds == 0 {
                                    ui.label("settings.playback.alwaysShow")
                                } else {
                                    format!("{seconds} {}", ui.label("settings.playback.seconds"))
                                        .into()
                                };
                                command(
                                    text_button(
                                        item_id("hide", &seconds.to_string()),
                                        label,
                                        palette,
                                        ui.hide_delay == seconds,
                                    ),
                                    "controlsIdle",
                                    json!(seconds),
                                    true,
                                    cx,
                                )
                            })),
                    ),
            )
            .children(
                options
                    .into_iter()
                    .map(|(label, description, kind, enabled)| {
                        card(palette)
                            .id(item_id("find-playback", label))
                            .anchor_scroll(self.search_anchor(label))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(div().flex_1().child(heading(ui.label(label), palette)))
                                    .child(command(
                                        text_button(
                                            kind,
                                            ui.label(if enabled {
                                                "common.enabled"
                                            } else {
                                                "common.disabled"
                                            }),
                                            palette,
                                            enabled,
                                        ),
                                        kind,
                                        json!(!enabled),
                                        true,
                                        cx,
                                    )),
                            )
                            .child(div().text_color(palette.muted).child(ui.label(description)))
                    }),
            )
            .child(
                div()
                    .id("find-history")
                    .anchor_scroll(self.search_anchor("settings.playback.clearHistory"))
                    .child(self.setting_button(
                        "clear-playback-history",
                        "settings.playback.clearHistory",
                        "clearHistory",
                        Value::Null,
                        !ui.history.is_empty(),
                        cx,
                    )),
            )
    }

    fn mouse_settings(&self, cx: &Context<Self>) -> impl IntoElement {
        let ui = &self.ui;
        let palette = self.palette;
        let selected = self.mouse_gesture;
        let gesture_name = |g: Gesture| ui.label(&format!("settings.shortcuts.mouse{g:?}"));
        let gestures = div()
            .flex()
            .flex_wrap()
            .gap_2()
            .children(Gesture::ALL.map(|g| {
                text_button(
                    item_id("gesture", &format!("{g:?}")),
                    gesture_name(g),
                    palette,
                    g == selected,
                )
                .on_click(cx.listener(move |v, _, _, cx| {
                    v.mouse_gesture = g;
                    cx.notify();
                }))
            }));
        let actions = div()
            .flex()
            .flex_wrap()
            .gap_2()
            .children(selected.actions().iter().map(|action| {
                let label = ui.label(&format!("settings.shortcuts.mouse{action:?}"));
                command(
                    text_button(
                        item_id("mouse-action", &format!("{action:?}")),
                        label,
                        palette,
                        ui.mouse.get(selected) == *action,
                    ),
                    "assignMouse",
                    json!([selected, action]),
                    true,
                    cx,
                )
            }));
        let mut listener = div()
            .id("mouse-input")
            .rounded_md()
            .p_2()
            .bg(palette.strong)
            .text_color(palette.muted)
            .child(ui.label("settings.shortcuts.mouseHint"));
        for button in MouseButton::all() {
            listener = listener.on_mouse_down(
                button,
                cx.listener(|v, ev: &gpui::MouseDownEvent, _, cx| {
                    v.mouse_gesture = Gesture::button(ev.button, ev.click_count);
                    cx.stop_propagation();
                    cx.notify();
                }),
            );
        }
        card(palette)
            .id("find-mouse")
            .anchor_scroll(self.search_anchor("settings.shortcuts.mouse"))
            .child(heading(ui.label("settings.shortcuts.mouse"), palette))
            .child(gestures)
            .child(listener)
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(gesture_name(selected)),
            )
            .child(actions)
    }

    fn shortcut_settings(&self, cx: &Context<Self>) -> Div {
        let ui = &self.ui;
        let palette = self.palette;
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(heading(ui.label("settings.shortcuts.title"), palette))
                    .child(self.setting_button(
                        "reset-shortcuts",
                        "common.restoreDefaults",
                        "resetShortcuts",
                        Value::Null,
                        true,
                        cx,
                    )),
            )
            .child(self.mouse_settings(cx))
            .children(
                ui.shortcut_rows
                    .iter()
                    .chain(self.plugin_shortcuts().iter())
                    .map(|shortcut| {
                        let active = ui.recording_shortcut.as_ref() == Some(&shortcut.id);
                        let label = if active {
                            ui.label("common.inputting")
                        } else {
                            shortcut.binding.as_ref().map_or_else(
                                || ui.label("common.unset"),
                                |binding| binding.clone().into(),
                            )
                        };
                        card(palette)
                            .id(item_id("find-shortcut", &shortcut.id))
                            .anchor_scroll(
                                self.search_anchor(&format!("shortcuts.actions.{}", shortcut.id)),
                            )
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(div().flex_1().truncate().child(shortcut.label.clone()))
                            .child(command(
                                tooltip(
                                    text_button(
                                        item_id("shortcut", &shortcut.id),
                                        label,
                                        palette,
                                        active,
                                    ),
                                    ui.label(if active {
                                        "common.cancel"
                                    } else {
                                        "settings.shortcuts.change"
                                    }),
                                    palette,
                                ),
                                "recordShortcut",
                                if active {
                                    Value::Null
                                } else {
                                    json!(shortcut.id)
                                },
                                true,
                                cx,
                            ))
                    }),
            )
    }

    fn about(&self, cx: &Context<Self>) -> Div {
        let ui = &self.ui;
        let palette = self.palette;
        let mut body = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(heading(self.display_label("settings.about.title"), palette))
            .child(
                card(palette)
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .child(super::theme::about_logo(palette.accent, 68.))
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(heading(
                                ui.version.as_ref().map_or_else(
                                    || "OpenPlayer".into(),
                                    |version| version.name.clone(),
                                ),
                                palette,
                            ))
                            .child(
                                div()
                                    .text_color(palette.muted)
                                    .child(ui.label("settings.about.description")),
                            ),
                    ),
            );
        if let Some(version) = ui.version.as_ref() {
            body = body
                .child(
                    card(palette)
                        .child(format!(
                            "{}  {}",
                            ui.label("settings.about.version"),
                            version.version
                        ))
                        .child(format!(
                            "{}  {}",
                            ui.label("settings.about.license"),
                            version.license
                        )),
                )
                .child(self.release_settings(cx))
                .when_some(
                    self.major_upgrade
                        .as_ref()
                        .filter(|_| self.update_status.can_check()),
                    |body, offer| {
                        body.child(
                            card(palette)
                                .child(heading(
                                    ui.label("settings.about.upgradeTitle")
                                        .replace("{version}", &offer.version),
                                    palette,
                                ))
                                .child(
                                    div()
                                        .text_color(palette.muted)
                                        .child(ui.label("settings.about.upgradeDetails")),
                                )
                                .child(self.setting_button(
                                    "upgrade-major",
                                    "settings.about.upgradeAction",
                                    "upgradeMajor",
                                    Value::Null,
                                    true,
                                    cx,
                                )),
                        )
                    },
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .flex_wrap()
                        .child(self.setting_button(
                            "contributors-link",
                            "settings.about.contributors",
                            "externalUrl",
                            json!(version.contributors_url),
                            true,
                            cx,
                        ))
                        .child(self.setting_button(
                            "license-link",
                            "settings.about.viewLicense",
                            "externalUrl",
                            json!(version.license_url),
                            true,
                            cx,
                        ))
                        .child(self.setting_button(
                            "repo-link",
                            "settings.about.repository",
                            "externalUrl",
                            json!(version.repository),
                            true,
                            cx,
                        ))
                        .child(self.setting_button(
                            "releases-link",
                            "settings.about.releases",
                            "externalUrl",
                            json!(version.releases_url),
                            true,
                            cx,
                        )),
                );
        }
        body
    }

    fn release_settings(&self, cx: &Context<Self>) -> Stateful<Div> {
        use super::updates::UpdateStatus;

        let ui = &self.ui;
        let status = &self.update_status;
        let checking = matches!(status, UpdateStatus::Checking);
        let message = match status {
            UpdateStatus::Idle => ui.label("settings.about.updateIdle"),
            UpdateStatus::Checking => ui.label("settings.about.checkingUpdates"),
            UpdateStatus::Current => ui.label("settings.about.upToDate"),
            UpdateStatus::Available(update, None) => {
                let title = ui
                    .label("settings.about.updateAvailable")
                    .replace("{version}", &update.version);
                let size = update.size_bytes() as f64 / 1048576.;
                if update.is_lightweight() {
                    format!(
                        "{title} · {} · {size:.1} MiB",
                        ui.label("settings.about.lite")
                    )
                    .into()
                } else {
                    format!("{title} · {size:.1} MiB").into()
                }
            }
            UpdateStatus::Available(_, Some(error)) => ui
                .label("settings.about.updateDownloadFailed")
                .replace("{message}", error)
                .into(),
            UpdateStatus::Downloading(progress) => ui.label(if progress.fraction() >= 1. {
                "settings.about.verifyingUpdate"
            } else {
                "settings.about.downloadingUpdate"
            }),
            UpdateStatus::Ready(version, _, None) => ui
                .label(if cfg!(unix) {
                    "settings.about.updateReadyNative"
                } else {
                    "settings.about.updateReady"
                })
                .replace("{version}", version)
                .into(),
            UpdateStatus::Ready(_, _, Some(error)) => ui
                .label("settings.about.updateInstallFailed")
                .replace("{message}", error)
                .into(),
            #[cfg(unix)]
            UpdateStatus::Installed(_) => ui.label("settings.about.updateInstalled"),
            #[cfg(target_os = "macos")]
            UpdateStatus::Opened(_) => ui.label("settings.about.updateInstallerOpened"),
            UpdateStatus::Installing => ui.label(if cfg!(target_os = "macos") {
                "settings.about.installingNativeUpdate"
            } else {
                "settings.about.installingUpdate"
            }),
            UpdateStatus::Failed(error) => ui
                .label("settings.about.updateCheckFailed")
                .replace("{message}", error)
                .into(),
        };
        card(self.palette)
            .id("find-update")
            .anchor_scroll(self.search_anchor("settings.about.checkForUpdates"))
            .child(heading(ui.label("settings.about.update"), self.palette))
            .child(div().text_color(self.palette.muted).child(message))
            .when_some(
                match status {
                    UpdateStatus::Downloading(progress) => Some(progress),
                    _ => None,
                },
                |card, progress| {
                    card.child(super::widgets::download_progress(progress, self.palette))
                },
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(self.setting_button(
                        "check-for-updates",
                        if checking {
                            "settings.about.checkingShort"
                        } else {
                            "settings.about.checkForUpdates"
                        },
                        "checkForUpdates",
                        Value::Null,
                        status.can_check(),
                        cx,
                    ))
                    .when(matches!(status, UpdateStatus::Available(..)), |row| {
                        row.child(self.setting_button(
                            "download-update",
                            "settings.about.downloadUpdate",
                            "downloadUpdate",
                            Value::Null,
                            true,
                            cx,
                        ))
                    })
                    .when(status.restart_path().is_some(), |row| {
                        row.child(self.setting_button(
                            "restart-update",
                            "settings.about.restartUpdate",
                            "restartUpdate",
                            Value::Null,
                            true,
                            cx,
                        ))
                    })
                    .when(matches!(status, UpdateStatus::Ready(..)), |row| {
                        row.child(self.setting_button(
                            "install-update",
                            if cfg!(target_os = "macos") {
                                "settings.about.openInstaller"
                            } else {
                                "settings.about.installUpdate"
                            },
                            "installUpdate",
                            Value::Null,
                            true,
                            cx,
                        ))
                    }),
            )
    }

    fn setting_button(
        &self,
        id: &'static str,
        label: &str,
        intent: &'static str,
        value: Value,
        enabled: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        command(
            text_button_content(id, self.display_label(label), self.palette, false),
            intent,
            value,
            enabled,
            cx,
        )
    }
}

pub(super) fn toolbar_choice_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    glyph: impl Into<SharedString>,
    visible: bool,
    palette: Palette,
) -> Stateful<Div> {
    row(id, palette, visible)
        .text_size(px(13.))
        .px_2()
        .border_1()
        .border_color(if visible {
            palette.accent_border
        } else {
            palette.line
        })
        .max_w_full()
        .child(icon(
            glyph,
            if visible {
                palette.accent
            } else {
                palette.muted
            },
            15.,
        ))
        .child(div().min_w_0().truncate().child(label.into()))
        .child(
            div()
                .size(px(13.))
                .flex_none()
                .when(visible, |el| el.child(icon("check", palette.accent, 13.))),
        )
}

fn card(palette: Palette) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .rounded(px(palette.radius))
        .p_3()
        .bg(palette.card)
        .border_1()
        .border_color(palette.line)
}
