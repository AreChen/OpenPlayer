mod capture;
#[cfg(windows)]
mod frame_generation;
mod playback_controls;
mod subtitle_style;
mod tracks;
mod updates;

#[cfg(windows)]
pub(super) use frame_generation::EffectChoice;
use playback_controls::PlaybackControlPopup;

use std::{collections::BTreeMap, sync::Arc};

use anyhow::Result;
use gpui::{Context, Div, FontWeight, div, prelude::*, px};
use openplayer_plugin_sdk::{
    ImageFormat, Permission, PluginManifest, RecordingEncoding, SubtitleStyleSetting,
};
use serde_json::{Value, json};

use super::PlayerView;
#[cfg(windows)]
use crate::player::video::{ComputeAdapter, VideoEffect};
use crate::{
    player::{
        locale,
        theme::icon,
        widgets::{command, heading, item_id, row, text_button, tooltip},
    },
    plugins::{HostAction, PlaybackContext, PluginRegistry},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ActionOrigin {
    Settings,
    Playback,
    Tracks,
}

#[derive(Default)]
pub(super) struct PluginPanel {
    registry: Option<Arc<PluginRegistry>>,
    busy: bool,
    message: Option<String>,
    expanded_plugin: Option<String>,
    updates: BTreeMap<String, updates::UpdateStatus>,
    playback_control_popup: Option<PlaybackControlPopup>,
    active_track_plugin: Option<String>,
    track_notice: Option<String>,
    subtitle_editor: Option<subtitle_style::StyleEditor>,
    capture_notice: Option<(String, bool)>,
    screenshot_pending: bool,
    #[cfg(windows)]
    frame_generation: Option<frame_generation::Panel>,
    #[cfg(windows)]
    neural_rendering: Option<frame_generation::Panel>,
    #[cfg(windows)]
    enhancement_start: Option<frame_generation::Startup>,
    #[cfg(windows)]
    last_enhancement_selection: Option<VideoEffect>,
    #[cfg(windows)]
    compute_adapters: Option<Result<Vec<ComputeAdapter>, String>>,
    #[cfg(windows)]
    compute_adapters_scan: Option<gpui::Task<()>>,
    #[cfg(windows)]
    enhancement_support: Option<bool>,
}

impl PluginPanel {
    pub(super) fn needs_discovery(&self) -> bool {
        self.registry.is_none() && !self.busy
    }

    #[cfg(windows)]
    fn retain_video_effects(&mut self, keep: impl Fn(&frame_generation::Panel) -> bool) {
        for panel in [&mut self.frame_generation, &mut self.neural_rendering] {
            if panel.as_ref().is_some_and(|panel| !keep(panel)) {
                *panel = None;
            }
        }
    }
}
impl PlayerView {
    pub(in crate::player) fn plugin_settings(&self, cx: &Context<Self>) -> Div {
        let palette = self.palette;
        let ui = &self.ui;
        let chinese = locale::resolve_language(&ui.language) == "zh-CN";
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
                    .child(heading(ui.label("settings.nav.plugins"), palette))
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
                        .child(message.clone()),
                )
            });
        let Some(registry) = &self.plugins.registry else {
            return panel;
        };
        panel
            .children(registry.plugins().map(|plugin| {
                let expanded = self.plugins.expanded_plugin.as_deref() == Some(plugin.id.as_str());
                let enabled = self.is_plugin_enabled(registry, &plugin.id);
                let glyph = plugin
                    .playback_control
                    .as_ref()
                    .map_or("plugin", |control| {
                        playback_controls::control_icon(control.icon)
                    });
                let status = ui.label(if enabled {
                    "plugins.enabled"
                } else {
                    "plugins.disabled"
                });
                let name = plugin.name.get(chinese).to_owned();
                let identity = plugin.author.as_ref().map_or_else(
                    || format!("v{}", plugin.version),
                    |author| format!("{} · v{}", author, plugin.version),
                );
                div()
                    .flex()
                    .flex_col()
                    .rounded(px(10.))
                    .bg(palette.control)
                    .border_1()
                    .border_color(palette.line)
                    .child(command(
                        tooltip(
                            row(item_id("plugin-details", &plugin.id), palette, expanded)
                                .min_h(px(38.))
                                .child(icon(
                                    if expanded {
                                        "chevronDown"
                                    } else {
                                        "chevronRight"
                                    },
                                    palette.muted,
                                    12.,
                                ))
                                .child(icon(glyph, palette.accent, 16.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(name.clone()),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .max_w(px(170.))
                                        .truncate()
                                        .text_size(px(11.))
                                        .text_color(palette.muted)
                                        .child(identity),
                                )
                                .child(
                                    div()
                                        .flex_none()
                                        .text_size(px(11.))
                                        .text_color(if enabled {
                                            palette.accent
                                        } else {
                                            palette.muted
                                        })
                                        .child(status),
                                ),
                            name,
                            palette,
                        ),
                        "expandPluginSettings",
                        json!(plugin.id),
                        true,
                        cx,
                    ))
                    .when(expanded, |card| {
                        card.child(self.plugin_details(plugin, enabled, chinese, cx))
                    })
            }))
            .children(registry.diagnostics().iter().map(|message| {
                div()
                    .text_size(px(12.))
                    .text_color(palette.danger)
                    .child(message.clone())
            }))
    }

    fn plugin_details(
        &self,
        plugin: &PluginManifest,
        enabled: bool,
        chinese: bool,
        cx: &Context<Self>,
    ) -> Div {
        let palette = self.palette;
        let ui = &self.ui;
        let permissions = plugin
            .permissions
            .iter()
            .map(|permission| {
                ui.label(match permission {
                    Permission::OpenStream => "plugins.openStream",
                    Permission::Capture => "plugins.capture",
                    Permission::SubtitleStyle => "plugins.subtitleStyle",
                    Permission::FrameGeneration => "plugins.frameGeneration",
                    Permission::NeuralRendering => "plugins.neuralRendering",
                })
                .to_string()
            })
            .collect::<Vec<_>>()
            .join(" · ");
        let details = div()
            .flex()
            .flex_col()
            .gap_2()
            .border_t_1()
            .border_color(palette.line)
            .p_3()
            .when_some(plugin.description.as_ref(), |el, description| {
                el.child(
                    div()
                        .text_size(px(13.))
                        .child(description.get(chinese).to_owned()),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_x_3()
                    .gap_y_1()
                    .text_size(px(12.))
                    .text_color(palette.muted)
                    .child(plugin.id.clone())
                    .when(!permissions.is_empty(), |el| el.child(permissions)),
            )
            .children(self.plugin_repository_controls(plugin, cx))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(command(
                        text_button(
                            item_id("plugin-enabled", &plugin.id),
                            ui.label(if enabled {
                                "plugins.disable"
                            } else {
                                "plugins.enable"
                            }),
                            palette,
                            false,
                        ),
                        "togglePlugin",
                        json!(plugin.id),
                        !self.plugins.busy,
                        cx,
                    ))
                    .when(enabled, |el| {
                        el.children(
                            plugin
                                .actions
                                .iter()
                                .filter(|action| {
                                    playback_controls::action_supported(&action.command)
                                })
                                .map(|action| {
                                    command(
                                        text_button(
                                            item_id(&plugin.id, &action.id),
                                            action.label.get(chinese).to_owned(),
                                            palette,
                                            false,
                                        ),
                                        "runPluginAction",
                                        json!([plugin.id, action.id]),
                                        !self.plugins.busy,
                                        cx,
                                    )
                                }),
                        )
                    }),
            );
        #[cfg(windows)]
        let details = details.children(
            [VideoEffect::FrameGeneration, VideoEffect::NeuralRendering]
                .into_iter()
                .filter_map(|effect| {
                    self.plugins
                        .video_effect_panel(effect)
                        .filter(|panel| panel.plugin == plugin.id)
                        .map(|panel| (effect, panel))
                })
                .map(|(effect, panel)| {
                    div()
                        .pt_2()
                        .border_t_1()
                        .border_color(palette.line)
                        .child(self.video_effect_fields(effect, panel, cx))
                }),
        );
        details
    }

    pub(super) fn toggle_plugin_details(&mut self, id: &str, cx: &mut Context<Self>) {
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

    pub(super) fn load_plugins(&mut self, cx: &mut Context<Self>) {
        if self.plugins.busy {
            return;
        }
        self.plugins.busy = true;
        self.plugins.message = None;
        self.plugins.updates.clear();
        let directory = self.controller.plugin_directory();
        let task = cx
            .background_executor()
            .spawn(async move { PluginRegistry::load(&directory) });
        cx.spawn(async move |view, cx| {
            let registry = task.await;
            let _ = view.update(cx, |view, cx| {
                view.plugins.busy = false;
                view.replace_plugin_registry(registry, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn replace_plugin_registry(&mut self, registry: PluginRegistry, cx: &mut Context<Self>) {
        #[cfg(windows)]
        self.plugins.retain_video_effects(|panel| {
            registry.approval_key(&panel.plugin) == Some(&panel.approval)
        });
        if let Some(id) = self.controller.recording_plugin()
            && self
                .plugins
                .registry
                .as_ref()
                .and_then(|old| old.approval_key(id))
                != registry.approval_key(id)
        {
            self.controller.stop_capture_recording();
        }
        if self
            .plugins
            .expanded_plugin
            .as_ref()
            .is_some_and(|id| registry.plugin(id).is_none())
        {
            self.plugins.expanded_plugin = None;
        }
        self.plugins
            .updates
            .retain(|_, status| !matches!(status, updates::UpdateStatus::Checking));
        self.plugins.registry = Some(Arc::new(registry));
        self.reconcile_playback_control_popup();
        self.reconcile_track_plugin(cx);
        self.schedule_samples(cx);
    }

    pub(super) fn toggle_plugin(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(registry) = &self.plugins.registry else {
            return;
        };
        let Some(key) = registry.approval_key(id) else {
            return;
        };
        if self.plugins.busy {
            return;
        }
        let enabled = self.is_plugin_enabled(registry, id);
        self.controller.set_plugin_enabled(key, !enabled);
        if enabled && self.controller.recording_plugin() == Some(id) {
            self.controller.stop_capture_recording();
        }
        #[cfg(windows)]
        if enabled {
            self.plugins
                .retain_video_effects(|panel| panel.plugin != id);
        }
        self.reconcile_playback_control_popup();
        self.reconcile_track_plugin(cx);
        self.plugins.message = None;
    }

    fn is_plugin_enabled(&self, registry: &PluginRegistry, id: &str) -> bool {
        registry
            .approval_key(id)
            .is_some_and(|key| self.controller.plugin_enabled(key, registry.is_bundled(id)))
    }

    pub(super) fn run_plugin_action(
        &mut self,
        plugin: String,
        action: String,
        origin: ActionOrigin,
        cx: &mut Context<Self>,
    ) {
        let Some(registry) = self.plugins.registry.clone() else {
            return;
        };
        if self.plugins.busy || !self.is_plugin_enabled(&registry, &plugin) {
            return;
        }
        let media = self.controller.plugin_media();
        let source = media.as_ref().map(|(_, source)| (*source).to_owned());
        let context = PlaybackContext {
            loaded: self.ui.loaded,
            paused: !self.ui.playing,
            position_ms: (self.ui.position * 1000.) as u64,
            duration_ms: (self.ui.duration * 1000.) as u64,
            subtitle_scale: media
                .and_then(|(mpv, _)| mpv.get_property::<f64>("sub-scale").ok())
                .unwrap_or(self.controller.subtitle_style().scale),
        };
        self.plugins.busy = true;
        self.plugins.message = None;
        if origin == ActionOrigin::Tracks {
            self.plugins.track_notice = None;
        }
        let invoked_plugin = plugin.clone();
        let task = cx
            .background_executor()
            .spawn(async move { registry.invoke(&plugin, &action, context) });
        cx.spawn(async move |view, cx| {
            let effect = task.await;
            let _ = view.update(cx, |view, cx| {
                view.plugins.busy = false;
                let result = effect.map_err(anyhow::Error::msg).and_then(|effect| {
                    view.apply_plugin_action(effect, &invoked_plugin, origin, source.as_deref(), cx)
                });
                if let Err(error) = result {
                    let message = format!("{error:#}");
                    if origin == ActionOrigin::Tracks {
                        view.plugins.track_notice = Some(message);
                    } else {
                        view.plugins.message = Some(message);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn apply_plugin_action(
        &mut self,
        effect: HostAction,
        plugin: &str,
        origin: ActionOrigin,
        source: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        if let Some(panel) = effect.panel() {
            return self.open_native_plugin_panel(plugin, panel, origin, cx);
        }
        match effect {
            HostAction::OpenStreamDialog => {
                self.send("closeSettings", Value::Null, cx);
                self.send("openNetworkStream", Value::Null, cx);
            }
            HostAction::SetSubtitleScale { scale } => {
                self.controller
                    .set_subtitle_style(SubtitleStyleSetting::Scale { value: scale })?;
                self.plugins.message = Some(
                    self.ui
                        .label("plugins.scaleSet")
                        .replace("{scale}", &format!("{:.0}%", scale * 100.)),
                );
                self.schedule_samples(cx);
            }
            HostAction::SetSubtitleStyle { setting } => {
                let refresh_editor = matches!(
                    setting,
                    SubtitleStyleSetting::Font { .. } | SubtitleStyleSetting::TextColor { .. },
                );
                self.controller.set_subtitle_style(setting)?;
                if refresh_editor {
                    self.refresh_plugin_subtitle_editor(cx);
                }
                self.schedule_samples(cx);
            }
            HostAction::ResetSubtitleStyle {} => {
                self.controller.reset_subtitle_style()?;
                self.refresh_plugin_subtitle_editor(cx);
                self.schedule_samples(cx);
            }
            HostAction::CaptureScreenshot => {
                self.capture_screenshot(source, ImageFormat::Png, cx)?
            }
            HostAction::CaptureScreenshotAs { format } => {
                self.capture_screenshot(source, format, cx)?
            }
            HostAction::StartRecording { format } => {
                self.start_recording(plugin, source, format, RecordingEncoding::default(), cx)?
            }
            HostAction::StartRecordingEncoded { format, encoding } => {
                self.start_recording(plugin, source, format, encoding, cx)?
            }
            HostAction::StopRecording {} => {
                self.controller.stop_capture_recording();
                self.schedule_samples(cx);
            }
            HostAction::OpenPanel { .. }
            | HostAction::OpenFrameGeneration {}
            | HostAction::OpenNeuralRendering {} => unreachable!(),
        }
        Ok(())
    }

    fn refresh_plugin_subtitle_editor(&mut self, cx: &mut Context<Self>) {
        if self.plugins.subtitle_editor.is_some() {
            self.close_subtitle_style_editor(cx);
            self.open_subtitle_style_editor(cx);
        }
    }
}
