use std::{cell::Cell, f32::consts::FRAC_PI_2, rc::Rc, time::Duration};

use gpui::{Context, Div, FontWeight, Pixels, Stateful, Window, canvas, div, prelude::*, px};
use gpui_ce_motion::MotionState;
use openplayer_plugin_sdk::{Permission, PluginManifest};
use serde_json::{Value, json};

use super::{PlayerView, playback_controls};
#[cfg(windows)]
use crate::player::video::VideoEffect;
use crate::player::{
    locale,
    motion::sample_disclosure,
    theme::icon,
    widgets::{command, item_id, text_button, tooltip},
};

pub(super) const METADATA_LABEL_WIDTH: Pixels = px(68.);

pub(super) fn supports_ai(plugin: &PluginManifest) -> bool {
    plugin.ai.as_ref().is_some_and(|ai| ai.supported) && !plugin.tools.is_empty()
}

impl PlayerView {
    pub(super) fn ai_tool_badge(&self, plugin: &PluginManifest) -> Option<Div> {
        let p = self.palette;
        supports_ai(plugin).then(|| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap_1()
                .rounded(px(6.))
                .px_2()
                .py(px(2.))
                .bg(p.accent_soft)
                .text_color(p.accent)
                .text_size(px(11.))
                .child(icon("sparkles", p.accent, 13.))
                .child(format!("AI · {}", plugin.tools.len()))
        })
    }

    fn ai_tool_details(&self, plugin: &PluginManifest, enabled: bool, language: &str) -> Div {
        let p = self.palette;
        let line = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_2()
            .text_size(px(12.));
        if !supports_ai(plugin) {
            return line
                .text_color(p.muted)
                .child(self.ui.label("plugins.aiUnsupported"));
        }
        // Exposure describes tool discovery. Individual actions can still require
        // a loaded video, hardware, a model or other runtime prerequisites.
        let status = if !enabled {
            "plugins.aiDisabled"
        } else if !self.control.policy.enabled {
            "plugins.aiOff"
        } else if self.controller.control_blocked() {
            "plugins.aiPrivate"
        } else if !self.control.serving() {
            "plugins.aiOffline"
        } else {
            "plugins.aiExposed"
        };
        div()
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .rounded(px(8.))
            .bg(p.control)
            .child(
                line.child(icon("sparkles", p.accent, 14.))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.ui.label("plugins.aiTools")),
                    )
                    .child(div().text_color(p.muted).child(self.ui.label(status))),
            )
            .children(plugin.tools.iter().map(|t| {
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_1()
                    .text_size(px(12.))
                    .child(div().size(px(4.)).flex_none().rounded_full().bg(p.accent))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .child(t.description.for_locale(language).to_owned()),
                    )
            }))
    }
}

#[derive(Default)]
pub(super) struct DetailMotion {
    state: MotionState,
    height: Rc<Cell<Pixels>>,
    progress: f32,
    animating: bool,
}

impl DetailMotion {
    fn body(&self, details: Div, open: bool) -> Div {
        let height = self.height.clone();
        let measure = canvas(
            move |bounds, _, _| height.set(bounds.size.height),
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0();

        div()
            .relative()
            .flex()
            .flex_col()
            .flex_none()
            .overflow_hidden()
            .when(self.animating, |el| {
                el.h((self.height.get() * self.progress).max(px(0.5)))
            })
            .child(
                div()
                    .relative()
                    .w_full()
                    .flex_none()
                    .child(details)
                    .child(measure),
            )
            .when(!open, |el| el.child(div().absolute().inset_0().occlude()))
    }
}

impl PlayerView {
    #[cfg(all(test, windows))]
    pub(in crate::player::player_view) fn plugin_details_settled(
        &self,
        expected: Option<&str>,
    ) -> bool {
        let details = &self.plugins.detail_motion;
        self.plugins.detail_tick.is_none()
            && self.plugins.expanded_plugin.as_deref() == expected
            && match expected {
                Some(id) => {
                    details.len() == 1
                        && details.get(id).is_some_and(|m| {
                            !m.animating && m.progress == 1. && m.height.get() > px(0.)
                        })
                }
                None => details.is_empty(),
            }
    }

    pub(in crate::player::player_view) fn animate_plugin_details(
        &mut self,
        now: Duration,
        reduced: bool,
        window: &mut Window,
        _cx: &Context<Self>,
    ) {
        if self.ui.settings.as_deref() != Some("plugins") {
            #[cfg(windows)]
            {
                self.plugins.detail_tick = None;
            }
            return;
        }
        let details = &mut self.plugins.detail_motion;
        let expanded = self.plugins.expanded_plugin.as_ref();
        if let Some(id) = expanded.filter(|id| !details.contains_key(*id)) {
            details.insert(id.clone(), DetailMotion::default());
        }
        details.retain(|id, motion| {
            let frame = sample_disclosure(&mut motion.state, expanded == Some(id), now, reduced);
            motion.progress = frame.target().alpha();
            motion.animating = frame.is_animating();
            frame.is_mounted()
        });
        if window.visibility().is_visible() && details.values().any(|m| m.animating) {
            // The Windows HWND wake-up also runs for GPUI's on_next_frame callback.
            // Coalesce idle disclosure ticks, while letting video draws sample freely.
            #[cfg(windows)]
            if self.plugins.detail_tick.is_none() {
                self.plugins.detail_tick = Some(_cx.spawn(async move |owner, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(12))
                        .await;
                    let _ = owner.update(cx, |view, cx| {
                        view.plugins.detail_tick = None;
                        if view.ui.settings.as_deref() == Some("plugins") {
                            cx.notify();
                        }
                    });
                }));
            }
            #[cfg(unix)]
            window.request_animation_frame();
        }
    }

    pub(in crate::player) fn plugin_settings(&self, wide: bool, cx: &Context<Self>) -> Div {
        let palette = self.palette;
        if self.plugins.studio.open {
            return self.studio_page(cx);
        }
        let ui = &self.ui;
        let language = locale::resolve_language(&ui.language);
        let panel = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .items_center()
                    .pb_1()
                    .child(
                        div()
                            .flex_1()
                            .child(self.group_heading("plugin", ui.label("center.title"))),
                    )
                    .child(command(
                        text_button(
                            "manage-playback-bar",
                            ui.label("settings.toolbar.manage"),
                            palette,
                            false,
                        ),
                        "settingsSection",
                        json!("toolbar"),
                        true,
                        cx,
                    ))
                    .child(command(
                        text_button("plugins-folder", ui.label("plugins.folder"), palette, false),
                        "openPluginDirectory",
                        Value::Null,
                        true,
                        cx,
                    ))
                    .child(command(
                        text_button("rescan-plugins", ui.label("plugins.rescan"), palette, false),
                        "reloadPlugins",
                        Value::Null,
                        !self.plugins.busy,
                        cx,
                    )),
            )
            .when(self.plugins.busy, |el| {
                el.child(
                    div()
                        .text_size(px(12.))
                        .text_color(palette.muted)
                        .child(ui.label("plugins.working")),
                )
            })
            .when_some(self.plugins.message.as_ref(), |el, message| {
                el.child(
                    div()
                        .text_size(px(12.))
                        .text_color(palette.accent)
                        .child(plugin_diagnostic(&ui.language, message)),
                )
            });
        let Some(registry) = &self.plugins.registry else {
            return panel;
        };
        panel
            .child(self.center_controls(cx))
            .children(
                registry
                    .plugins()
                    .filter(|plugin| match self.plugins.center.page {
                        0 => true,
                        2 => matches!(
                            self.plugins.updates.get(&plugin.id),
                            Some(
                                super::updates::UpdateStatus::Available(_)
                                    | super::updates::UpdateStatus::Failed(_)
                                    | super::updates::UpdateStatus::Installing
                            )
                        ),
                        _ => false,
                    })
                    .map(|plugin| {
                        let open =
                            self.plugins.expanded_plugin.as_deref() == Some(plugin.id.as_str());
                        let enabled = self.is_plugin_enabled(registry, &plugin.id);
                        let motion = self.plugins.detail_motion.get(&plugin.id);
                        let progress = motion.map_or(0., |motion| motion.progress);
                        div()
                            .id(crate::player::widgets::item_id(
                                "installed-card",
                                &plugin.id,
                            ))
                            .anchor_scroll(self.search_anchor(&format!("installed:{}", plugin.id)))
                            .flex()
                            .flex_col()
                            .overflow_hidden()
                            .rounded(px(12.))
                            .bg(palette.strong)
                            .border_1()
                            .border_color(palette.line)
                            .child(
                                self.plugin_summary(plugin, language, enabled, wide, progress, cx),
                            )
                            .when_some(motion, |card, motion| {
                                card.child(motion.body(
                                    self.plugin_details(plugin, enabled, language, wide, cx),
                                    open,
                                ))
                            })
                    }),
            )
            .children(registry.diagnostics().iter().map(|message| {
                div()
                    .text_size(px(12.))
                    .text_color(palette.danger)
                    .child(plugin_diagnostic(&ui.language, message))
            }))
    }

    fn plugin_summary(
        &self,
        plugin: &PluginManifest,
        language: &str,
        enabled: bool,
        wide: bool,
        progress: f32,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let palette = self.palette;
        let glyph = playback_controls::playback_icon(plugin);
        let name = plugin.name.for_locale(language).to_owned();
        let status = self.ui.label(if enabled {
            "plugins.enabled"
        } else {
            "plugins.disabled"
        });
        let status_color = if enabled {
            palette.accent
        } else {
            palette.muted
        };
        let open = self.plugins.expanded_plugin.as_deref() == Some(plugin.id.as_str());
        let caret = crate::player::theme::caret(
            if open { palette.accent } else { palette.muted },
            FRAC_PI_2 * progress,
        );
        let header = div()
            .id(item_id("plugin-details", &plugin.id))
            .flex()
            .items_center()
            .min_h(px(46.))
            .when(open, |header| header.bg(palette.control))
            .gap_2()
            .px_3()
            .py_1()
            .hover(move |style| style.bg(palette.control))
            .active(move |style| style.bg(palette.accent_soft))
            .child(
                div()
                    .size(px(28.))
                    .flex_none()
                    .rounded(px(7.))
                    .bg(palette.accent_soft)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(glyph, palette.accent, 16.)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(name.clone()),
            )
            .children(self.ai_tool_badge(plugin))
            .when(wide, |el| {
                el.when_some(plugin.author.as_ref(), |el, author| {
                    el.child(
                        div()
                            .min_w_0()
                            .max_w(px(140.))
                            .truncate()
                            .text_size(px(11.))
                            .text_color(palette.muted)
                            .child(author.clone()),
                    )
                })
            })
            .child(
                div()
                    .max_w(px(65.))
                    .truncate()
                    .text_size(px(11.))
                    .text_color(palette.faint)
                    .child(format!("v{}", plugin.version)),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .rounded_full()
                    .bg(if enabled {
                        palette.accent_soft
                    } else {
                        palette.control
                    })
                    .px_2()
                    .py(px(3.))
                    .text_size(px(11.))
                    .text_color(status_color)
                    .child(div().size(px(5.)).rounded_full().bg(status_color))
                    .child(status),
            )
            .child(caret);
        command(
            tooltip(header, format!("{name} · {}", plugin.id), palette),
            "expandPluginSettings",
            json!(plugin.id),
            true,
            cx,
        )
    }

    pub(super) fn plugin_details(
        &self,
        plugin: &PluginManifest,
        enabled: bool,
        language: &str,
        wide: bool,
        cx: &Context<Self>,
    ) -> Div {
        let palette = self.palette;
        let ui = &self.ui;
        let trusted_only = matches!(
            plugin.runtime,
            Some(openplayer_plugin_sdk::Runtime::Native | openplayer_plugin_sdk::Runtime::Service)
        ) && self
            .plugins
            .registry
            .as_ref()
            .is_some_and(|r| !r.is_bundled(&plugin.id));
        let actions = plugin
            .actions
            .iter()
            .filter(|action| enabled && playback_controls::action_supported(&action.command))
            .map(|action| {
                command(
                    text_button(
                        item_id(&plugin.id, &action.id),
                        if self
                            .plugins
                            .service_job
                            .as_ref()
                            .is_some_and(|t| t.id == plugin.id)
                        {
                            ui.label("studio.stop").to_string()
                        } else {
                            action.label.for_locale(language).to_owned()
                        },
                        palette,
                        action.command.panel().is_some(),
                    )
                    .px_2(),
                    "runPluginAction",
                    json!([plugin.id, action.id]),
                    !self.plugins.busy,
                    cx,
                )
            });
        let body = div()
            .flex()
            .flex_col()
            .gap_3()
            .pt_3()
            .pb_3()
            .mx_3()
            .border_t_1()
            .border_color(palette.line)
            .when_some(plugin.description.as_ref(), |el, description| {
                el.child(
                    div()
                        .text_size(px(13.))
                        .line_height(px(19.))
                        .child(description.for_locale(language).to_owned()),
                )
            })
            .when(
                plugin.runtime != Some(openplayer_plugin_sdk::Runtime::Theme),
                |el| el.child(self.ai_tool_details(plugin, enabled, language)),
            )
            .when(!wide, |el| {
                el.when_some(plugin.author.as_ref(), |el, author| {
                    el.child(
                        div()
                            .text_size(px(12.))
                            .text_color(palette.muted)
                            .child(author.clone()),
                    )
                })
            })
            .when(!plugin.permissions.is_empty(), |el| {
                el.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .w(METADATA_LABEL_WIDTH)
                                .flex_none()
                                .text_size(px(11.))
                                .text_color(palette.muted)
                                .child(ui.label("plugins.permissions")),
                        )
                        .children(plugin.permissions.iter().map(|permission| {
                            div()
                                .rounded(px(5.))
                                .bg(palette.control)
                                .px_2()
                                .py(px(3.))
                                .text_size(px(11.))
                                .child(ui.label(permission_label(*permission)))
                        })),
                )
            })
            .when(trusted_only, |el| {
                let fingerprint = self
                    .plugins
                    .registry
                    .as_ref()
                    .and_then(|r| r.approval_key(&plugin.id))
                    .and_then(|s| s.rsplit_once('@'))
                    .map(|(_, s)| s)
                    .unwrap_or_default();
                el.child(
                    div()
                        .text_color(palette.danger)
                        .text_size(px(12.))
                        .child(ui.label("plugins.nativeTrust")),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(palette.muted)
                        .child(format!("SHA-256 · {fingerprint}")),
                )
            })
            .children(self.plugin_repository_controls(plugin, cx))
            .child(self.package_controls(plugin, cx))
            .when(
                enabled
                    && plugin
                        .settings
                        .iter()
                        .any(|s| s.binding == openplayer_plugin_sdk::Binding::Preference),
                |d| d.child(self.plugin_form(plugin, false, cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .pt_2()
                    .border_t_1()
                    .border_color(palette.line)
                    .child(div().flex().min_w_0().flex_wrap().gap_2().children(actions))
                    .child(command(
                        text_button(
                            item_id("plugin-enabled", &plugin.id),
                            ui.label(if enabled {
                                "plugins.disable"
                            } else if trusted_only {
                                "plugins.nativeEnable"
                            } else {
                                "plugins.enable"
                            }),
                            palette,
                            !enabled,
                        )
                        .px_2(),
                        "togglePlugin",
                        json!(plugin.id),
                        !self.plugins.busy,
                        cx,
                    )),
            );
        #[cfg(windows)]
        let body = body.children(
            [VideoEffect::FrameGeneration, VideoEffect::NeuralRendering]
                .into_iter()
                .filter_map(|effect| {
                    self.plugins
                        .providers(effect)
                        .viewed()
                        .filter(|panel| panel.plugin == plugin.id)
                        .map(|panel| (effect, panel))
                })
                .map(|(effect, panel)| {
                    div()
                        .pt_3()
                        .border_t_1()
                        .border_color(palette.line)
                        .child(self.video_effect_fields(effect, panel, cx))
                }),
        );
        body
    }

    pub(in crate::player) fn reveal_plugin(&mut self, id: &str, cx: &mut Context<Self>) {
        self.plugins.expanded_plugin = None;
        self.toggle_plugin_details(id, cx);
    }
    pub(in crate::player::player_view) fn toggle_plugin_details(
        &mut self,
        id: &str,
        cx: &mut Context<Self>,
    ) {
        if self.plugins.expanded_plugin.as_deref() == Some(id) {
            self.plugins.expanded_plugin = None;
        } else if self
            .plugins
            .registry
            .as_ref()
            .and_then(|registry| registry.plugin(id))
            .is_some()
        {
            self.plugins.expanded_plugin = Some(id.to_owned());
        }
        cx.notify();
    }
}

pub(super) fn permission_label(permission: Permission) -> &'static str {
    match permission {
        Permission::Service => "plugins.service",
        Permission::MediaInfo => "plugins.mediaInfo",
        Permission::AudioRead => "plugins.audioRead",
        Permission::SubtitleRead => "plugins.subtitleRead",
        Permission::SubtitleWrite => "plugins.subtitleWrite",
        Permission::NativeView => "plugins.nativeView",
        Permission::BrowserSelection => "plugins.browserSelection",
        Permission::MediaSelection => "plugins.mediaSelection",
        Permission::VideoSessions => "plugins.videoSessions",
        Permission::PlaybackSeek => "plugins.playbackSeek",
        Permission::PlaybackRead => "plugins.playbackRead",
        Permission::QueueRead => "plugins.queueRead",
        Permission::QueueWrite => "plugins.queueWrite",
        Permission::Network => "plugins.network",
        Permission::Storage => "plugins.storage",
        Permission::ClipboardWrite => "plugins.clipboardWrite",
        Permission::Export => "plugins.export",
        Permission::OpenStream => "plugins.openStream",
        Permission::MediaList => "plugins.mediaList",
        Permission::FrameRead => "plugins.frameRead",
        Permission::Capture => "plugins.capture",
        Permission::SubtitleStyle => "plugins.subtitleStyle",
        Permission::FrameGeneration => "plugins.frameGeneration",
        Permission::NeuralRendering => "plugins.neuralRendering",
    }
}

pub(super) fn plugin_diagnostic(language: &str, message: &str) -> String {
    let label = |key| crate::player::locale::label(language, key);
    if let Some((prefix, detail)) = message.split_once("requires OpenPlayer ")
        && let Some(version) = detail.strip_suffix(" or newer")
    {
        return format!(
            "{prefix}{}",
            label("center.requiresHost")
                .replace("{version}", version)
                .replace("{current}", env!("CARGO_PKG_VERSION"))
        );
    }
    // Keep the package and the unsupported field. Serde's full list of valid
    // variants can otherwise take up most of a compact settings window.
    if let Some((prefix, detail)) = message.split_once("unknown variant ")
        && let Some((key, _)) = detail.split_once(", expected ")
    {
        return format!(
            "{prefix}{}",
            label("center.unknownFeature").replace("{feature}", key)
        );
    }
    if let Some((prefix, platforms)) = message.split_once("Supported platforms: ") {
        return format!(
            "{prefix}{}",
            label("center.supportedPlatforms").replace("{platforms}", platforms)
        );
    }
    if let Some(prefix) = message.strip_suffix("This runtime requires Windows x64") {
        return format!("{prefix}{}", label("center.requiresWindows"));
    }
    message.into()
}

#[test]
fn actionable_plugin_diagnostics_keep_file_and_field() {
    let msg = plugin_diagnostic(
        "zh-CN",
        "wall.json: unknown variant `captionAnalysis`, expected one of `audio`, `video`",
    );
    assert!(
        msg.contains("wall.json") && msg.contains("captionAnalysis") && !msg.contains("expected")
    );
    let msg = plugin_diagnostic("en-US", "demo: requires OpenPlayer 2.10.0 or newer");
    assert!(msg.contains("2.10.0") && msg.contains(env!("CARGO_PKG_VERSION")));
    assert_eq!(
        plugin_diagnostic("en-US", "digest mismatch"),
        "digest mismatch"
    );
}

#[test]
fn ai_badges_require_a_declaration_and_tools_not_just_a_name() {
    let mut plugin = PluginManifest::from_json(include_bytes!(
        "../../../../../../../crates/openplayer-plugin-sdk/examples/smart-capture-v3.opplugin.json"
    ))
    .unwrap();
    assert!(supports_ai(&plugin));
    plugin.name.en = "AI Capture".to_owned();
    plugin.ai.as_mut().unwrap().supported = false;
    assert!(!supports_ai(&plugin));
    plugin.ai.as_mut().unwrap().supported = true;
    plugin.tools.clear();
    assert!(!supports_ai(&plugin));
    plugin.ai = None;
    assert!(!supports_ai(&plugin));
}
