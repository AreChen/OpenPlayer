use gpui::{Context, Div, Pixels, Stateful, Window, div, prelude::*, px};
use openplayer_plugin_sdk::{Action, HostAction, PlaybackControlIcon, PluginManifest};
use serde_json::{Value, json};

use super::PlayerView;
#[cfg(windows)]
use crate::player::video::VideoEffect;
use crate::player::{
    locale,
    theme::icon,
    widgets::{command, heading, icon_button, item_id, row, text_button, tooltip},
    window_layout::COMPACT_WIDTH,
};

#[derive(PartialEq, Eq)]
pub(super) enum PlaybackControlPopup {
    Plugin(String),
    Overflow,
}

fn control_actions(plugin: &PluginManifest) -> impl Iterator<Item = &Action> {
    plugin
        .playback_control
        .iter()
        .flat_map(|control| &control.actions)
        .filter_map(|id| plugin.actions.iter().find(|action| &action.id == id))
        .filter(|action| {
            cfg!(all(windows, target_arch = "x86_64"))
                || !matches!(
                    action.command,
                    HostAction::OpenFrameGeneration {} | HostAction::OpenNeuralRendering {}
                )
        })
}

#[cfg(windows)]
fn native_video_effect(plugin: &PluginManifest) -> Option<VideoEffect> {
    if plugin.runtime.is_some() {
        return None;
    }
    let mut actions = control_actions(plugin);
    match (actions.next()?.command, actions.next()) {
        (HostAction::OpenFrameGeneration {}, None) => Some(VideoEffect::FrameGeneration),
        (HostAction::OpenNeuralRendering {}, None) => Some(VideoEffect::NeuralRendering),
        _ => None,
    }
}

fn control_icon(plugin: &PluginManifest) -> &'static str {
    match plugin.playback_control.as_ref().map(|control| control.icon) {
        Some(PlaybackControlIcon::Frames) => "frames",
        Some(PlaybackControlIcon::Sparkles) => "sparkles",
        Some(PlaybackControlIcon::Subtitles) => "subtitles",
        Some(PlaybackControlIcon::Camera) => "camera",
        Some(PlaybackControlIcon::Stream) => "stream",
        _ => "plugin",
    }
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

    pub(super) fn playback_control_visibility_button(
        &self,
        plugin: &PluginManifest,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let visible = self.playback_control_visibility(plugin)?;
        Some(command(
            text_button(
                item_id("plugin-playback-control-visibility", &plugin.id),
                self.ui.label(if visible {
                    "plugins.hidePlaybackControl"
                } else {
                    "plugins.showPlaybackControl"
                }),
                self.palette,
                visible,
            ),
            "togglePluginPlaybackControl",
            json!(plugin.id),
            !self.plugins.busy,
            cx,
        ))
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
            self.reconcile_playback_control_popup();
        }
    }

    pub(in crate::player::player_view) fn has_playback_control_popup(&self) -> bool {
        self.plugins.playback_control_popup.is_some()
    }

    pub(in crate::player::player_view) fn close_playback_control_popup(&mut self) -> bool {
        self.plugins.playback_control_popup.take().is_some()
    }

    pub(super) fn reconcile_playback_control_popup(&mut self) {
        let still_visible = match &self.plugins.playback_control_popup {
            Some(PlaybackControlPopup::Plugin(id)) => self
                .visible_playback_controls()
                .any(|plugin| &plugin.id == id),
            Some(PlaybackControlPopup::Overflow) => {
                self.visible_playback_controls().next().is_some()
            }
            None => true,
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
        let popup = if let Some(id) = plugin_id {
            let Some(plugin) = self
                .visible_playback_controls()
                .find(|plugin| plugin.id == id)
            else {
                return;
            };
            let popup = PlaybackControlPopup::Plugin(plugin.id.clone());
            #[cfg(windows)]
            if let Some(effect) = native_video_effect(plugin)
                && let Err(error) = self.prepare_video_effect(effect, id, cx)
            {
                self.plugins.message = Some(format!("{error:#}"));
                cx.notify();
                return;
            }
            popup
        } else {
            if self.visible_playback_controls().next().is_none() {
                return;
            }
            PlaybackControlPopup::Overflow
        };
        if toggle && self.plugins.playback_control_popup.as_ref() == Some(&popup) {
            self.close_playback_control_popup();
        } else {
            if self.ui.panel.is_some() || self.ui.playlist {
                self.send("closePanels", Value::Null, cx);
            }
            self.plugins.message = None;
            self.plugins.playback_control_popup = Some(popup);
        }
        self.activity(cx);
        cx.notify();
    }

    pub(in crate::player) fn playback_control_buttons(
        &self,
        width: Pixels,
        cx: &Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let mut entries: Vec<_> = self.visible_playback_controls().collect();
        entries.sort_by_key(|plugin| {
            !plugin
                .playback_control
                .as_ref()
                .is_some_and(|control| control.default_visible)
        });
        let slots = ((f32::from(width) - f32::from(COMPACT_WIDTH)) / 44.).clamp(1., 4.) as usize;
        let overflow = entries.len() > slots;
        let direct = if overflow { slots - 1 } else { entries.len() };
        let chinese = locale::resolve_language(&self.ui.language) == "zh-CN";
        let current = self.plugins.playback_control_popup.as_ref();
        let overflow_open = match current {
            Some(PlaybackControlPopup::Overflow) => true,
            Some(PlaybackControlPopup::Plugin(id)) => {
                entries.iter().skip(direct).any(|plugin| &plugin.id == id)
            }
            None => false,
        };
        let palette = self.palette;
        let mut buttons: Vec<_> = entries
            .into_iter()
            .take(direct)
            .map(|plugin| {
                let opened =
                    matches!(current, Some(PlaybackControlPopup::Plugin(id)) if id == &plugin.id);
                #[cfg(windows)]
                let opened = opened
                    || native_video_effect(plugin).is_some_and(|effect| {
                        self.plugins
                            .video_effect_panel(effect)
                            .is_some_and(|panel| panel.selected().is_some())
                    });
                command(
                    tooltip(
                        icon_button(
                            item_id("playback-plugin", &plugin.id),
                            control_icon(plugin),
                            palette,
                            opened,
                        ),
                        plugin.name.get(chinese).to_owned(),
                        palette,
                    ),
                    "togglePlaybackPlugin",
                    json!(plugin.id),
                    true,
                    cx,
                )
            })
            .collect();
        if overflow {
            buttons.push(command(
                tooltip(
                    icon_button("playback-plugins", "plugin", palette, overflow_open),
                    self.ui.label("plugins.playbackControls"),
                    palette,
                ),
                "togglePlaybackPlugin",
                Value::Null,
                true,
                cx,
            ));
        }
        buttons
    }

    pub(in crate::player::player_view) fn playback_control_popup(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let popup = self.plugins.playback_control_popup.as_ref()?;
        let registry = self.plugins.registry.as_ref()?;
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
                self.ui.label("plugins.closePlaybackControl"),
                palette,
            ),
            "closePlaybackPlugin",
            Value::Null,
            true,
            cx,
        );
        let (title, content) = match popup {
            PlaybackControlPopup::Overflow => (
                self.ui.label("plugins.playbackControls").to_string(),
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .children(self.visible_playback_controls().map(|plugin| {
                        command(
                            row(item_id("pick-playback-plugin", &plugin.id), palette, false)
                                .child(icon(control_icon(plugin), palette.accent, 16.))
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
                    })),
            ),
            PlaybackControlPopup::Plugin(id) => {
                let plugin = registry.plugin(id)?;
                let content = div().flex().flex_col().gap_2();
                let title = plugin.name.get(chinese).to_owned();
                #[cfg(windows)]
                let effect = native_video_effect(plugin);
                #[cfg(windows)]
                let title = effect.map_or(title, |effect| {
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
                let content = if let Some(fields) = effect_fields {
                    content.child(fields)
                } else {
                    content
                        .child(div().flex().flex_wrap().gap_2().children(
                            control_actions(plugin).map(|action| {
                                command(
                                    text_button(
                                        item_id("playback-plugin-action", &action.id),
                                        action.label.get(chinese).to_owned(),
                                        palette,
                                        false,
                                    ),
                                    "runPluginAction",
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
                .bottom(bottom)
                .w((viewport.width - side * 2.).min(px(400.)))
                .rounded(px(14.))
                .border_1()
                .border_color(palette.line)
                .bg(palette.strong)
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
