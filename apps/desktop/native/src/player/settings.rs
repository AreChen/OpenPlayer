#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
mod access;
pub(super) mod control;
mod entries;
pub(super) mod layout_editor;
mod navigation;
mod rows;
mod shell;
mod storage;
pub(super) use navigation::{PreferencesView, Section, WindowPreferences};
mod ai;
#[cfg(windows)]
mod explorer;
#[cfg(windows)]
mod picture;
pub(super) mod themes;

use gpui::{
    Context, Div, FontWeight, MouseButton, SharedString, Stateful, Window, div, prelude::*, px,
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

    pub(in crate::player) fn search_anchor(&self, key: &str) -> Option<gpui::ScrollAnchor> {
        self.search_jump
            .as_ref()
            .filter(|jump| jump.key == key)
            .map(|jump| jump.anchor.clone())
    }
    fn setting_links(&self, cx: &Context<Self>) -> Vec<Stateful<Div>> {
        use super::locale::label;
        let query = &self.settings_search.query;
        let mut results = Vec::new();
        let mut add = |section: &'static str, key: &str, title: String, extra: &str| {
            let nav = format!("settings.nav.{section}");
            let text = format!(
                "{} {} {} {} {} {} {}",
                title,
                extra,
                self.ui.label(&nav),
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
                    .px_0()
                    .min_h(px(44.))
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(title))
                    .child(
                        div()
                            .text_color(self.palette.muted)
                            .text_size(px(12.))
                            .child(self.ui.label(&nav)),
                    )
                    .child(icon("chevronRight", self.palette.muted, 13.))
                    .tab_stop(true)
                    .on_click(cx.listener(move |v, _, window, cx| {
                        v.visit_setting(section, &target, window, cx)
                    })),
            );
        };
        for (section, keys) in [
            ("appearance", &["freePick"][..]),
            ("toolbar", &["native", "plugins"]),
            ("menu", &["plugins"]),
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
        for (section, name, aliases, keywords) in [
            (
                ASSOCIATIONS,
                "defaultPlayerTitle",
                &["defaultApps"][..],
                "Windows 格式 打开方式 默认应用 default apps file type open with",
            ),
            (
                "menu",
                "verbTitle",
                &["verbLabel", "verbAppendLabel"],
                "右键菜单 资源管理器 添加到播放列表 context menu explorer add to playlist",
            ),
            (
                ASSOCIATIONS,
                "title",
                &["register"],
                "Windows 缩略图 缩略图预览 thumbnails",
            ),
        ] {
            if name != "defaultPlayerTitle" && !crate::distribution::current().direct() {
                continue;
            }
            let key = format!("settings.shellPreview.{name}");
            let mut extra = keywords.to_string();
            for alias in aliases {
                let alias = format!("settings.shellPreview.{alias}");
                for lang in [self.ui.language.as_str(), "zh-CN", "en-US"] {
                    extra.push(' ');
                    extra.push_str(label(lang, &alias));
                }
            }
            add(section, &key, self.ui.label(&key).to_string(), &extra);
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
                    self.ui.label("settings.menu.playerTitle"),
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
        for (section, key) in [
            ("storage", "settings.playback.clearHistory"),
            ("storage", "preferences.cache"),
            ("storage", "preferences.transfer"),
            ("appearance", "design.designer"),
        ] {
            add(section, key, self.ui.label(key).to_string(), "");
        }
        for manifest in self.installed_manifests() {
            let key = format!("installed:{}", manifest.id);
            let name = manifest
                .name
                .for_locale(super::locale::resolve_language(&self.ui.language));
            add(
                "plugins",
                &key,
                name.to_owned(),
                &format!(
                    "{} {} {}",
                    manifest.id,
                    manifest.name.for_locale("zh-CN"),
                    manifest.name.for_locale("en-US")
                ),
            );
        }
        results
    }
    fn appearance(
        &self,
        entries: &[entries::Entry],
        narrow: bool,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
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
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        self.group_heading(
                            "palette",
                            self.display_label("settings.appearance.title"),
                        ),
                    )
                    .child(self.setting_button(
                        "appearance-reset",
                        "common.reset",
                        "resetAppearance",
                        Value::Null,
                        true,
                        cx,
                    )),
            )
            .children(
                entries
                    .iter()
                    .filter(|r| {
                        r.section == Section::Appearance
                            && matches!(
                                r.target,
                                entries::Target::Native("language" | "rememberLayout")
                            )
                    })
                    .map(|r| self.preference_row(r, narrow, cx)),
            )
            .when(ui.layout.saved.is_some(), |d| {
                d.child(self.setting_button(
                    "reset-layout",
                    "design.reset",
                    "resetLayout",
                    Value::Null,
                    true,
                    cx,
                ))
            })
            .child(themes)
            .children(
                entries
                    .iter()
                    .filter(|r| r.target == entries::Target::Native("sync"))
                    .map(|r| self.preference_row(r, narrow, cx)),
            )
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
                            .child(self.group_heading(
                                "edit",
                                self.display_label("settings.appearance.accent"),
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
                            .child(self.group_heading(
                                "maximize",
                                self.display_label("settings.appearance.chrome"),
                            ))
                            .children(
                                entries
                                    .iter()
                                    .filter(|r| {
                                        matches!(r.kind, entries::Kind::Slider { .. })
                                            && r.section == Section::Appearance
                                    })
                                    .map(|r| self.preference_row(r, narrow || two_columns, cx)),
                            ),
                    ),
            )
    }

    fn about(&self, cx: &Context<Self>) -> Div {
        let ui = &self.ui;
        let palette = self.palette;
        let mut body = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(self.group_heading("info", self.display_label("settings.about.title")))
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
                                .child(
                                    self.group_heading(
                                        "download",
                                        ui.label("settings.about.upgradeTitle")
                                            .replace("{version}", &offer.version),
                                    ),
                                )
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
        if let Some(message) = crate::distribution::current().instructions() {
            let info = card(self.palette)
                .id("find-update")
                .anchor_scroll(self.search_anchor("settings.about.checkForUpdates"))
                .child(self.group_heading("download", ui.label("settings.about.update")))
                .child(
                    div()
                        .text_color(self.palette.muted)
                        .child(ui.label(message)),
                );
            #[cfg(windows)]
            if crate::distribution::current() == crate::distribution::Distribution::Store {
                return info.child(self.setting_button(
                    "store-updates",
                    "settings.about.openStore",
                    "storeUpdates",
                    Value::Null,
                    true,
                    cx,
                ));
            }
            return info;
        }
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
            .child(self.group_heading("download", ui.label("settings.about.update")))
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
