use std::time::Duration;

use gpui::{Context, Div, Pixels, Stateful, Window, div, prelude::*, px};
use gpui_ce_motion::Frame;
use openplayer_plugin_sdk::{Action, HostAction, NativePanel, PlaybackControlIcon, PluginManifest};
use serde_json::{Value, json};

use super::{ActionOrigin, PlayerView};
#[cfg(windows)]
use crate::player::video::VideoEffect;
use crate::player::{
    locale,
    settings::toolbar_choice_button,
    theme::icon,
    toolbar::{NativePlaybackControl, PlaybackToolbarLayout},
    widgets::{command, heading, icon_button, icon_button_box, item_id, row, text_button, tooltip},
    window_layout::COMPACT_WIDTH,
};

#[derive(Clone, PartialEq, Eq)]
pub(super) enum PlaybackControlPopup {
    Plugin {
        id: String,
        panel: Option<NativePanel>,
    },
    Overflow,
}

pub(super) fn action_supported(command: &HostAction) -> bool {
    cfg!(all(windows, target_arch = "x86_64"))
        || !matches!(command, HostAction::OpenService { .. })
            && !matches!(
                command.panel(),
                Some(NativePanel::FrameGeneration | NativePanel::NeuralRendering)
            )
}

fn control_actions(plugin: &PluginManifest) -> impl Iterator<Item = &Action> {
    plugin
        .playback_control
        .iter()
        .flat_map(|control| plugin.actions_for(&control.actions))
        .filter(|action| action_supported(&action.command))
}

// Only direct panel/view openers may skip the menu. A lone command can
// still have side effects, for example starting a recording.
fn direct_action(plugin: &PluginManifest) -> Option<&Action> {
    let mut actions = control_actions(plugin);
    let action = actions.next()?;
    (actions.next().is_none()
        && (action.command.panel().is_some()
            || matches!(action.command, HostAction::OpenView { .. })))
    .then_some(action)
}

#[cfg(windows)]
fn video_effect(panel: NativePanel) -> Option<VideoEffect> {
    match panel {
        NativePanel::FrameGeneration => Some(VideoEffect::FrameGeneration),
        NativePanel::NeuralRendering => Some(VideoEffect::NeuralRendering),
        _ => None,
    }
}

pub(super) fn control_icon(icon: PlaybackControlIcon) -> &'static str {
    match icon {
        PlaybackControlIcon::Frames => "frames",
        PlaybackControlIcon::Sparkles => "sparkles",
        PlaybackControlIcon::Subtitles => "subtitles",
        PlaybackControlIcon::Typography => "typography",
        PlaybackControlIcon::Camera => "camera",
        PlaybackControlIcon::Stream => "stream",
        PlaybackControlIcon::Plugin => "plugin",
    }
}

pub(super) fn plugin_icon(
    plugin: &PluginManifest,
    fallback: PlaybackControlIcon,
) -> gpui::SharedString {
    plugin.icon_path.as_ref().map_or_else(
        || control_icon(fallback).into(),
        |path| format!("plugin-icon:{path}").into(),
    )
}

pub(super) fn playback_icon(plugin: &PluginManifest) -> gpui::SharedString {
    plugin_icon(
        plugin,
        plugin
            .playback_control
            .as_ref()
            .map_or_default(|control| control.icon),
    )
}

impl PlayerView {
    fn visible_playback_controls(&self) -> impl Iterator<Item = &PluginManifest> {
        self.plugins.registry.iter().flat_map(|registry| {
            registry.plugins().filter(|plugin| {
                self.is_plugin_enabled(registry, &plugin.id)
                    && self.playback_control_visibility(plugin).unwrap_or(false)
            })
        })
    }

    fn playback_control_visibility(&self, plugin: &PluginManifest) -> Option<bool> {
        let control = plugin.playback_control.as_ref()?;
        control_actions(plugin).next()?;
        Some(
            self.controller
                .plugin_playback_control_visible(&plugin.id, control.default_visible),
        )
    }

    pub(in crate::player) fn playback_toolbar_layout(
        &self,
        width: Pixels,
    ) -> PlaybackToolbarLayout {
        self.controller
            .playback_toolbar_layout(width, self.visible_playback_controls().count())
    }

    pub(in crate::player) fn native_playback_control_visible(
        &self,
        control: NativePlaybackControl,
    ) -> bool {
        self.controller.native_playback_control_visible(control)
    }

    pub(in crate::player) fn plugin_playback_preference_buttons(
        &self,
        cx: &Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let Some(registry) = self.plugins.registry.as_ref() else {
            return Vec::new();
        };
        let chinese = locale::resolve_language(&self.ui.language) == "zh-CN";
        registry
            .plugins()
            .filter_map(|plugin| {
                let visible = self.playback_control_visibility(plugin)?;
                let enabled = self.is_plugin_enabled(registry, &plugin.id);
                let button = toolbar_choice_button(
                    item_id("plugin-toolbar-choice", &plugin.id),
                    plugin.name.get(chinese).to_owned(),
                    playback_icon(plugin),
                    visible,
                    self.palette,
                );
                let button = if !enabled {
                    tooltip(button, self.ui.label("plugins.disabled"), self.palette)
                } else {
                    button
                };
                Some(command(
                    button,
                    "togglePluginPlaybackControl",
                    json!(plugin.id),
                    !self.plugins.busy && enabled,
                    cx,
                ))
            })
            .collect()
    }

    pub(in crate::player::player_view) fn toggle_plugin_playback_control(&mut self, id: &str) {
        let Some(registry) = self.plugins.registry.as_ref() else {
            return;
        };
        if self.plugins.busy || !self.is_plugin_enabled(registry, id) {
            return;
        }
        if let Some(visible) = registry
            .plugin(id)
            .and_then(|plugin| self.playback_control_visibility(plugin))
        {
            self.controller
                .set_plugin_playback_control_visible(id, !visible);
            if visible
                && matches!(&self.plugins.playback_control_popup, Some(PlaybackControlPopup::Plugin { id: opened, .. }) if opened == id)
            {
                self.close_playback_control_popup();
            }
            self.reconcile_playback_control_popup();
        }
    }

    pub(in crate::player::player_view) fn has_playback_control_popup(&self) -> bool {
        self.plugins.playback_control_popup.is_some()
    }

    pub(in crate::player) fn playback_overflow_open(&self) -> bool {
        self.plugins.playback_control_popup == Some(PlaybackControlPopup::Overflow)
    }

    pub(in crate::player::player_view) fn close_playback_control_popup(&mut self) -> bool {
        self.plugins.playback_control_popup.take().is_some()
    }

    pub(super) fn reconcile_playback_control_popup(&mut self) {
        let still_visible = match &self.plugins.playback_control_popup {
            Some(PlaybackControlPopup::Plugin { id, .. }) => self
                .plugins
                .registry
                .as_ref()
                .is_some_and(|registry| self.is_plugin_enabled(registry, id)),
            Some(PlaybackControlPopup::Overflow) | None => true,
        };
        if !still_visible {
            self.close_playback_control_popup();
        }
    }

    pub(in crate::player::player_view) fn open_playback_control_popup(
        &mut self,
        plugin_id: Option<&str>,
        toggle: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = plugin_id {
            let Some(plugin) = self
                .visible_playback_controls()
                .find(|plugin| plugin.id == id)
            else {
                return;
            };
            if toggle
                && matches!(&self.plugins.playback_control_popup, Some(PlaybackControlPopup::Plugin { id: opened, .. }) if opened == id)
            {
                self.close_playback_control_popup();
            } else if let Some(action) = direct_action(plugin) {
                if matches!(action.command, HostAction::OpenView { .. }) {
                    let action = action.id.clone();
                    self.close_playback_control_popup();
                    if let Some(session) = self
                        .plugins
                        .view
                        .as_mut()
                        .filter(|s| s.playback_sidebar(id, &action))
                    {
                        session.show_sidebar(toggle);
                    } else {
                        self.run_plugin_action(id.to_owned(), action, ActionOrigin::Playback, cx);
                    }
                } else if toggle
                    && action.command.panel() == Some(NativePanel::SubtitleStyle)
                    && self.plugins.active_track_plugin.as_deref() == Some(id)
                {
                    self.close_track_plugin(cx);
                } else {
                    self.run_plugin_action(
                        id.to_owned(),
                        action.id.clone(),
                        ActionOrigin::Playback,
                        cx,
                    );
                }
            } else {
                if super::studio::speech_service(plugin)
                    && control_actions(plugin)
                        .any(|a| matches!(a.command, HostAction::OpenService { .. }))
                {
                    self.prepare_studio(id, true, cx);
                }
                self.show_plugin_popup(
                    PlaybackControlPopup::Plugin {
                        id: id.to_owned(),
                        panel: None,
                    },
                    cx,
                );
            }
        } else {
            if toggle && self.plugins.playback_control_popup == Some(PlaybackControlPopup::Overflow)
            {
                self.close_playback_control_popup();
            } else {
                self.show_plugin_popup(PlaybackControlPopup::Overflow, cx);
            }
        }
        self.activity(cx);
        cx.notify();
    }

    fn show_plugin_popup(&mut self, popup: PlaybackControlPopup, cx: &mut Context<Self>) {
        if self.ui.panel.is_some() || self.ui.playlist {
            self.send("closePanels", Value::Null, cx);
        }
        self.plugins.message = None;
        self.plugins.playback_control_popup = Some(popup);
    }

    pub(super) fn open_native_plugin_panel(
        &mut self,
        id: &str,
        panel: NativePanel,
        origin: ActionOrigin,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        if panel == NativePanel::SubtitleStyle {
            self.show_track_plugin(id, origin, cx);
            return Ok(());
        }
        if panel == NativePanel::Capture {
            if self.ui.settings.is_some() {
                self.send("closeSettings", Value::Null, cx);
            }
        } else {
            #[cfg(windows)]
            if let Some(effect) = video_effect(panel) {
                if origin == ActionOrigin::Settings {
                    return self.open_video_effect(effect, id, cx);
                }
                self.prepare_video_effect(effect, id, cx)?;
            }
            #[cfg(not(windows))]
            anyhow::bail!("{}", self.ui.label("plugins.enhancementWindows"));
        }
        self.show_plugin_popup(
            PlaybackControlPopup::Plugin {
                id: id.to_owned(),
                panel: Some(panel),
            },
            cx,
        );
        self.activity(cx);
        Ok(())
    }

    fn toolbar_plugins(&self) -> Vec<&PluginManifest> {
        let mut entries: Vec<_> = self.visible_playback_controls().collect();
        entries.sort_by_key(|plugin| {
            !plugin
                .playback_control
                .as_ref()
                .is_some_and(|control| control.default_visible)
        });
        entries
    }

    pub(in crate::player) fn playback_control_buttons(
        &self,
        direct: usize,
        cx: &Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let chinese = locale::resolve_language(&self.ui.language) == "zh-CN";
        let current = self.plugins.playback_control_popup.as_ref();
        let palette = self.palette;
        self.toolbar_plugins()
            .into_iter()
            .take(direct)
            .map(|plugin| {
                let direct = direct_action(plugin);
                let opened = matches!(current, Some(PlaybackControlPopup::Plugin { id, .. }) if id == &plugin.id)
                    || self.plugins.active_track_plugin.as_deref() == Some(plugin.id.as_str())
                    || direct.is_some_and(|action| self.plugins.view.as_ref().is_some_and(|s|
                        s.playback_sidebar(&plugin.id, &action.id) && s.sidebar_visible()));
                let panel = direct.and_then(|action| action.command.panel());
                let recording = self.controller.recording_plugin().is_some_and(|owner| {
                    owner == plugin.id || panel == Some(NativePanel::Capture)
                });
                #[cfg(windows)]
                let opened = opened
                    || panel.and_then(video_effect).is_some_and(|effect| {
                        self.plugins
                            .video_effect_panel(effect)
                            .is_some_and(|panel| panel.selected().is_some())
                    });
                let id = item_id("playback-plugin", &plugin.id);
                let (button, label) = if recording {
                    (
                        icon_button_box(id, palette, true).child(icon("record", palette.danger, 17.)),
                        self.ui.label("plugins.captureRecording"),
                    )
                } else {
                    (
                        icon_button(id, playback_icon(plugin), palette, opened),
                        plugin.name.get(chinese).to_owned().into(),
                    )
                };
                command(
                    tooltip(button, label, palette),
                    "togglePlaybackPlugin",
                    json!(plugin.id),
                    true,
                    cx,
                )
            })
            .collect()
    }

    fn playback_overflow_rows(&self, window: &Window, cx: &Context<Self>) -> Div {
        let layout = self.playback_toolbar_layout(window.viewport_size().width);
        let palette = self.palette;
        let chinese = locale::resolve_language(&self.ui.language) == "zh-CN";
        div()
            .flex()
            .flex_col()
            .gap_1()
            .children(layout.native_overflow.into_iter().map(|control| {
                let (label, glyph, active) = control.presentation(&self.ui, window.is_fullscreen());
                let enabled = control.enabled(&self.ui, self.picker_open);
                row(
                    item_id("overflow-native", control.action()),
                    palette,
                    active,
                )
                .child(icon(glyph, palette.accent, 16.))
                .child(div().flex_1().min_w_0().child(self.ui.label(label)))
                .when(enabled, |el| {
                    el.cursor_pointer()
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.close_playback_control_popup();
                            view.send_in_window("contextItem", json!(control.action()), window, cx);
                        }))
                })
                .when(!enabled, |el| el.opacity(0.42))
            }))
            .children(
                self.toolbar_plugins()
                    .into_iter()
                    .skip(layout.inline_plugin_count)
                    .map(|plugin| {
                        command(
                            row(item_id("pick-playback-plugin", &plugin.id), palette, false)
                                .child(icon(playback_icon(plugin), palette.accent, 16.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(plugin.name.get(chinese).to_owned()),
                                )
                                .child(icon("chevronRight", palette.muted, 13.)),
                            "choosePlaybackPlugin",
                            json!(plugin.id),
                            true,
                            cx,
                        )
                    }),
            )
            .child(
                row("manage-overflow-toolbar", palette, false)
                    .child(icon("settings", palette.accent, 16.))
                    .child(self.ui.label("settings.toolbar.manage"))
                    .cursor_pointer()
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.close_playback_control_popup();
                        view.send("settingsSection", json!("toolbar"), cx);
                    })),
            )
    }

    pub(in crate::player::player_view) fn sample_playback_control_popup(
        &mut self,
        now: Duration,
        reduced: bool,
        window: &mut Window,
    ) -> Frame {
        self.plugins.playback_popup_entrance.frame(
            self.plugins.playback_control_popup.as_ref(),
            now,
            reduced,
            window,
        )
    }

    pub(in crate::player::player_view) fn playback_control_popup(
        &self,
        motion: Frame,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let popup = self.plugins.playback_control_popup.as_ref()?;
        let palette = self.palette;
        let viewport = window.viewport_size();
        let compact = viewport.width < COMPACT_WIDTH;
        let side = px(if compact { 10. } else { 24. });
        let bottom = px(if compact { 94. } else { 114. });
        let height = (viewport.height - bottom - px(18.)).max(px(100.));
        let chinese = locale::resolve_language(&self.ui.language) == "zh-CN";
        let close = command(
            tooltip(
                icon_button("close-plugin-control", "close", palette, false).size(px(28.)),
                self.ui.label("common.close"),
                palette,
            ),
            "closePlaybackPlugin",
            Value::Null,
            true,
            cx,
        );
        let (title, content) = match popup {
            PlaybackControlPopup::Overflow => (
                self.ui.label("controls.morePlaybackControls").to_string(),
                self.playback_overflow_rows(window, cx),
            ),
            PlaybackControlPopup::Plugin { id, panel } => {
                let plugin = self.plugins.registry.as_ref()?.plugin(id)?;
                let content = div().flex().flex_col().gap_2();
                let title = plugin.name.get(chinese).to_owned();
                #[cfg(windows)]
                let effect = panel.and_then(video_effect);
                #[cfg(windows)]
                let title = effect
                    .filter(|effect| *effect != VideoEffect::FrameGeneration)
                    .map_or(title, |effect| {
                        self.ui.label(Self::video_effect_title(effect)).to_string()
                    });
                #[cfg(windows)]
                let effect_fields = effect.and_then(|effect| {
                    self.plugins
                        .video_effect_panel(effect)
                        .map(|panel| self.video_effect_fields(effect, panel, cx))
                });
                #[cfg(not(windows))]
                let effect_fields: Option<Div> = None;
                let content = if *panel == Some(NativePanel::Capture) {
                    content.child(self.capture_fields(cx))
                } else if let Some(fields) = effect_fields {
                    content.child(fields)
                } else {
                    content
                        .when(
                            super::studio::speech_service(plugin) && self.plugins.studio.id == *id,
                            |col| col.child(self.studio_quick(cx)),
                        )
                        .child(div().flex().flex_wrap().gap_2().children(
                            control_actions(plugin).map(|action| {
                                command(
                                    text_button(
                                        item_id("playback-plugin-action", &action.id),
                                        action.label.get(chinese).to_owned(),
                                        palette,
                                        false,
                                    ),
                                    "runPlaybackPluginAction",
                                    json!([id, action.id]),
                                    !self.plugins.busy,
                                    cx,
                                )
                            }),
                        ))
                        .when(self.plugins.busy, |el| {
                            el.child(
                                div()
                                    .text_sm()
                                    .text_color(palette.muted)
                                    .child(self.ui.label("plugins.working")),
                            )
                        })
                        .when_some(self.plugins.message.as_ref(), |el, message| {
                            el.child(
                                div()
                                    .text_sm()
                                    .text_color(palette.accent)
                                    .child(message.clone()),
                            )
                        })
                };
                (title, content)
            }
        };
        Some(
            div()
                .absolute()
                .right(side)
                .bottom(bottom - px(motion.target().y_px()))
                .opacity(motion.target().alpha())
                .w((viewport.width - side * 2.).min(px(400.)))
                .rounded(px(14.))
                .border_1()
                .border_color(palette.line)
                .bg(match popup {
                    PlaybackControlPopup::Overflow => palette.transport,
                    PlaybackControlPopup::Plugin { id, .. } => self.plugin_panel_background(id),
                })
                .shadow_md()
                .occlude()
                .child(
                    div()
                        .id("plugin-playback-popover")
                        .max_h(height)
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .p_3()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(heading(title, palette))
                                .child(close),
                        )
                        .child(content),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openplayer_plugin_sdk::{Placement, PlaybackControl, View};

    #[test]
    fn only_single_view_or_panel_openers_bypass_the_playback_menu() {
        let mut plugin = PluginManifest {
            playback_control: Some(PlaybackControl {
                icon: PlaybackControlIcon::Frames,
                actions: vec!["open".into()],
                default_visible: false,
            }),
            actions: vec![
                Action {
                    id: "open".into(),
                    label: Default::default(),
                    command: HostAction::OpenView {
                        view: View {
                            minimum_host_version: "3.1.0".into(),
                            placement: Placement::Workspace,
                            events: vec![],
                        },
                    },
                },
                Action {
                    id: "capture".into(),
                    label: Default::default(),
                    command: HostAction::CaptureScreenshot,
                },
            ],
            ..Default::default()
        };
        assert_eq!(direct_action(&plugin).unwrap().id, "open");
        plugin
            .playback_control
            .as_mut()
            .unwrap()
            .actions
            .push("capture".into());
        assert!(direct_action(&plugin).is_none());
        plugin.playback_control.as_mut().unwrap().actions.remove(0);
        assert!(direct_action(&plugin).is_none());
        plugin.actions[1].command = HostAction::OpenPanel {
            panel: NativePanel::Capture,
        };
        assert_eq!(direct_action(&plugin).unwrap().id, "capture");
    }
}
