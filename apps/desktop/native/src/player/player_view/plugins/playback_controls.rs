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
    theme::icon,
    toolbar::{NativePlaybackControl, PlaybackToolbarLayout, PluginButton},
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
    // Service availability is checked against the installed per-platform
    // executable by the registry. Only video effects require the D3D11 path.
    cfg!(all(windows, target_arch = "x86_64"))
        || !matches!(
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

pub(in crate::player) fn control_icon(icon: PlaybackControlIcon) -> &'static str {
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
    let path = plugin.icon_path.as_ref().map_or_else(
        || control_icon(fallback).to_owned(),
        |path| format!("plugin-icon:{path}"),
    );
    format!("plugin:{}:icon|{path}", plugin.id).into()
}

pub(super) fn playback_icon(plugin: &PluginManifest) -> gpui::SharedString {
    let icon = plugin_icon(
        plugin,
        plugin
            .playback_control
            .as_ref()
            .map_or_default(|control| control.icon),
    );
    icon.replacen(":icon|", ":toolbar|", 1).into()
}

// A toolbar entry with additional commands must keep its own menu.
fn group_panel(plugin: &PluginManifest) -> Option<NativePanel> {
    direct_action(plugin)?.command.panel().filter(|p| {
        matches!(
            p,
            NativePanel::FrameGeneration | NativePanel::NeuralRendering
        )
    })
}

// A provider switch must not move a shared engine button.
fn toolbar_key(plugin: &PluginManifest) -> String {
    match group_panel(plugin) {
        Some(NativePanel::FrameGeneration) => "group:frameGeneration".into(),
        Some(NativePanel::NeuralRendering) => "group:neuralRendering".into(),
        _ => format!("plugin:{}", plugin.id),
    }
}

#[derive(Default)]
struct ToolbarGroups {
    interpolation: bool,
    neural: bool,
}

impl ToolbarGroups {
    fn admit(&mut self, plugin: &PluginManifest) -> bool {
        let seen = match group_panel(plugin) {
            Some(NativePanel::FrameGeneration) => &mut self.interpolation,
            Some(NativePanel::NeuralRendering) => &mut self.neural,
            _ => return true,
        };
        !std::mem::replace(seen, true)
    }
}

#[cfg(windows)]
impl PlayerView {
    fn engines(&self, effect: VideoEffect) -> impl Iterator<Item = &PluginManifest> {
        self.plugins.registry.iter().flat_map(move |r| {
            r.plugins().filter(move |p| {
                group_panel(p).and_then(video_effect) == Some(effect)
                    && self.is_plugin_enabled(r, &p.id)
            })
        })
    }

    fn preferred_engine(&self, effect: VideoEffect) -> Option<String> {
        let current = self
            .plugins
            .video_effect_panel(effect)
            .filter(|p| p.selected().is_some());
        let preferred = current
            .map(|p| p.plugin.clone())
            .or_else(|| self.last_provider(effect).map(|p| p.0))?;
        self.engines(effect)
            .find(|p| p.id == preferred)
            .map(|p| p.id.clone())
    }

    fn engine_summary(&self, effect: VideoEffect) -> Option<String> {
        let panel = self.plugins.video_effect_panel(effect)?;
        let choice = panel.selected()?;
        let plugin = self.plugins.registry.as_ref()?.plugin(&panel.plugin)?;
        let language = locale::resolve_language(&self.ui.language);
        let mut name = plugin.name.for_locale(language).to_string();
        if let Some(factor) = choice.factor() {
            name.push_str(&format!(" · {}×", factor.multiplier()));
        }
        if panel.failed() {
            name.push_str(" !");
        } else if !panel.running() {
            name.push_str(" …");
        }
        Some(name)
    }

    fn engine_button(
        &self,
        plugin: &PluginManifest,
        effect: VideoEffect,
        opened: bool,
        language: &str,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        use gpui::{Animation, AnimationExt};
        let palette = self.palette;
        let providers = self.plugins.providers(effect);
        let active = self.plugins.video_effect_panel(effect);
        let running = active.is_some_and(|p| p.running());
        let waiting = providers.checking().is_some()
            || active.is_some_and(|p| p.selected().is_some() && !p.running() && !p.failed());
        let failed =
            active.is_some_and(|p| p.failed()) || providers.viewed().is_some_and(|p| p.failed());
        let color = if running {
            palette.accent
        } else if failed {
            palette.danger
        } else {
            palette.muted
        };
        let label = self
            .engine_summary(effect)
            .unwrap_or_else(|| self.control_name(plugin, language));
        let button = icon_button_box(item_id("playback-plugin", &plugin.id), palette, opened)
            .relative()
            .child(icon(playback_icon(plugin), color, 17.))
            .when(waiting, |el| {
                let dot = div()
                    .absolute()
                    .right(px(3.))
                    .top(px(3.))
                    .size(px(5.))
                    .rounded_full()
                    .bg(palette.accent);
                if self.reduced_motion || cx.reduce_motion() {
                    el.child(dot)
                } else {
                    el.child(
                        dot.with_animation(
                            item_id("effect-pending", &plugin.id),
                            Animation::new(Duration::from_millis(1000))
                                .repeat()
                                .with_max_fps(20.),
                            |dot, t| dot.opacity(0.3 + 0.7 * (2. * t - 1.).abs()),
                        ),
                    )
                }
            });
        #[cfg(test)]
        let button = probe::track(button, &plugin.id);
        command(
            tooltip(button, label, palette),
            "togglePlaybackPlugin",
            json!(plugin.id),
            true,
            cx,
        )
    }

    fn engine_fields(
        &self,
        effect: VideoEffect,
        panel: &super::frame_generation::Panel,
        cx: &Context<Self>,
    ) -> Div {
        let mut content = div().flex().flex_col().gap_2();
        let engines: Vec<_> = self.engines(effect).collect();
        if engines.len() > 1 {
            let language = locale::resolve_language(&self.ui.language);
            let current = self.plugins.video_effect_panel(effect);
            content = content.child(div().flex().flex_wrap().gap_2().children(
                engines.into_iter().map(|plugin| {
                    let id = plugin.id.clone();
                    let mut name = plugin.name.for_locale(language).to_string();
                    let running = current.is_some_and(|p| p.plugin == id && p.running());
                    if !running
                        && self
                            .plugins
                            .providers(effect)
                            .get(&id)
                            .is_some_and(|p| p.failed())
                    {
                        name.push_str(" !");
                    }
                    text_button(
                        item_id("effect-tab", &id),
                        name,
                        self.palette,
                        panel.plugin == id,
                    )
                    // Center the indicator independently of the label's font baseline.
                    .when(running, |button| {
                        button.gap(px(6.)).child(
                            div()
                                .flex_none()
                                .size(px(6.))
                                .rounded_full()
                                .bg(self.palette.accent),
                        )
                    })
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if let Err(err) = view.prepare_video_effect(effect, &id, cx) {
                            view.plugins.message = Some(err.to_string());
                        }
                        cx.notify();
                    }))
                }),
            ));
            if let Some(active) = current
                && let Some(summary) = self.engine_summary(effect)
            {
                let status = if active.failed() {
                    "plugins.effectFailed"
                } else if active.running() {
                    "plugins.effectRunning"
                } else {
                    "plugins.effectPending"
                };
                content = content.child(crate::player::widgets::status_line(
                    self.palette,
                    self.ui.label(status),
                    summary,
                    active.failed(),
                ));
                if active.plugin != panel.plugin
                    && let Some(viewed) = self
                        .plugins
                        .registry
                        .as_ref()
                        .and_then(|r| r.plugin(&panel.plugin))
                {
                    content = content.child(crate::player::widgets::status_line(
                        self.palette,
                        self.ui.label("plugins.effectBrowsing"),
                        viewed.name.for_locale(language).to_string(),
                        false,
                    ));
                }
            }
        }
        content.child(self.video_effect_fields(effect, panel, cx))
    }

    pub(in crate::player::player_view) fn toggle_enhancement(
        &mut self,
        action: &str,
        cx: &mut Context<Self>,
    ) {
        let effect = if action == "toggleFrameGeneration" {
            VideoEffect::FrameGeneration
        } else {
            VideoEffect::NeuralRendering
        };
        let providers = self.plugins.providers(effect);
        if let Some(panel) = providers.checking().or_else(|| {
            self.plugins
                .video_effect_panel(effect)
                .filter(|p| p.selected().is_some())
        }) {
            let id = panel.plugin.clone();
            if let Err(e) = self.control_effect(&id, Some(false), None, cx) {
                self.plugins.message = Some(e.to_string());
            }
            return;
        }
        let Some(first) = self.engines(effect).next().map(|p| p.id.clone()) else {
            self.send("openPlugins", Value::Null, cx);
            self.go_to_plugin_tab(0, cx);
            self.plugins.message = Some(self.ui.label("plugins.enhancementProvider").to_string());
            return;
        };
        let last = self.last_provider(effect);
        let id = self.preferred_engine(effect);
        let selected = id.as_deref().unwrap_or(&first);
        let factor = last
            .as_ref()
            .and_then(|(_, factor)| *factor)
            .map(|factor| json!(factor));
        if (last.is_some() && id.is_none())
            || self
                .control_effect(selected, Some(true), factor.as_ref(), cx)
                .is_err()
        {
            let native = match effect {
                VideoEffect::FrameGeneration => NativePanel::FrameGeneration,
                VideoEffect::NeuralRendering => NativePanel::NeuralRendering,
            };
            if let Err(e) =
                self.open_native_plugin_panel(selected, native, ActionOrigin::Playback, cx)
            {
                self.plugins.message = Some(e.to_string());
            }
        }
    }
}

impl PlayerView {
    fn control_name(&self, plugin: &PluginManifest, language: &str) -> String {
        match group_panel(plugin) {
            Some(NativePanel::FrameGeneration) => self.ui.label("plugins.xefgTitle").to_string(),
            Some(NativePanel::NeuralRendering) => self.ui.label("plugins.neuralGroup").to_string(),
            _ => plugin.name.for_locale(language).to_owned(),
        }
    }

    fn visible_playback_controls(&self) -> impl Iterator<Item = &PluginManifest> {
        self.plugins.registry.iter().flat_map(move |registry| {
            let mut groups = ToolbarGroups::default();
            registry.plugins().filter(move |plugin| {
                self.is_plugin_enabled(registry, &plugin.id)
                    && self.playback_control_visibility(plugin).unwrap_or(false)
                    && groups.admit(plugin)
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

    pub(in crate::player) fn layout_plugins_busy(&self) -> bool {
        self.plugins.busy
    }

    pub(in crate::player) fn plugin_toolbar_choices(&self) -> Vec<PluginButton> {
        let Some(registry) = self.plugins.registry.as_ref() else {
            return Vec::new();
        };
        let language = locale::resolve_language(&self.ui.language);
        let mut buttons: Vec<(_, PluginButton)> = Vec::new();
        for (index, plugin) in registry.plugins().enumerate() {
            let Some(visible) = self.playback_control_visibility(plugin) else {
                continue;
            };
            let enabled = self.is_plugin_enabled(registry, &plugin.id);
            let key = toolbar_key(plugin);
            let default_visible = plugin
                .playback_control
                .as_ref()
                .is_some_and(|c| c.default_visible);
            if group_panel(plugin).is_some() {
                if !enabled {
                    continue;
                }
                if let Some((rank, peer)) = buttons.iter_mut().find(|(_, b)| b.key == key) {
                    peer.default_visible |= default_visible;
                    if visible && !peer.visible {
                        *rank = (!default_visible, index);
                        peer.plugin.clone_from(&plugin.id);
                        peer.glyph = playback_icon(plugin);
                        peer.visible = true;
                    }
                    continue;
                }
            }
            buttons.push((
                (!default_visible, index),
                PluginButton {
                    key,
                    plugin: plugin.id.clone(),
                    label: self.control_name(plugin, language),
                    glyph: playback_icon(plugin),
                    visible,
                    default_visible,
                    enabled,
                },
            ));
        }
        // Match the provider chosen by visible_playback_controls, including
        // when an older preference hid only the first provider in a group.
        buttons.sort_by_key(|(rank, _)| *rank);
        buttons.into_iter().map(|(_, button)| button).collect()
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
            let group = registry.plugin(id).and_then(group_panel);
            for item in registry
                .plugins()
                .filter(|m| m.id == id || (group.is_some() && group_panel(m) == group))
            {
                self.controller
                    .set_plugin_playback_control_visible(&item.id, !visible);
            }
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
        let closed = self.plugins.playback_control_popup.take().is_some();
        if closed {
            self.transport_tick = None;
        }
        closed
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
        // Replace a pending 33 ms progress update with the faster animation tick.
        self.transport_tick = None;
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
                let selected = self
                    .preferred_engine(effect)
                    .unwrap_or_else(|| id.to_owned());
                self.prepare_video_effect(effect, &selected, cx)?;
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
        if !self.ui.toolbar_order.is_empty() {
            entries.sort_by_cached_key(|plugin| self.ui.toolbar_order.rank(&toolbar_key(plugin)));
        }
        entries
    }

    pub(in crate::player) fn playback_control_buttons(
        &self,
        direct: usize,
        cx: &Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let language = locale::resolve_language(&self.ui.language);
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

                let id = item_id("playback-plugin", &plugin.id);
                #[cfg(windows)]
                if let Some(effect)=panel.and_then(video_effect) {
                    return self.engine_button(plugin, effect, opened, language, cx);
                }
                let (button, label) = if recording {
                    (
                        icon_button_box(id, palette, true).child(icon("record", palette.danger, 17.)),
                        self.controller.recording_status().map_or_else(||self.ui.label("plugins.captureRecording"),
                        |(source,elapsed)|format!("{} · {} · {elapsed}", self.ui.label("plugins.captureRecording"), self.ui.label(source)).into()),
                    )
                } else {
                    (
                        icon_button(id, playback_icon(plugin), palette, opened),
                        self.control_name(plugin,language).into(),
                    )
                };
                #[cfg(all(test,windows))]
                let button = probe::track(button,&plugin.id);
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
        let language = locale::resolve_language(&self.ui.language);
        div()
            .flex()
            .flex_col()
            .gap_1()
            .children(layout.native_overflow.into_iter().map(|control| {
                let (label, glyph, active) = control.presentation(
                    &self.ui,
                    window.is_fullscreen(),
                    window.viewport_size().width,
                );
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
                .when(!enabled, crate::player::widgets::disabled)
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
                                        .child(self.control_name(plugin, language)),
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
        self.plugins.playback_popup_entrance.popover(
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
        // Keep drawing the same host controls through exit. Logical dismissal
        // is immediate and the overlay below shields the outgoing controls.
        let popup = self.plugins.playback_popup_entrance.mounted_key()?;
        let palette = self.palette;
        let viewport = window.viewport_size();
        let compact = viewport.width < COMPACT_WIDTH;
        let side = px(if compact { 10. } else { 24. });
        let bottom = px(if compact { 94. } else { 114. });
        let height = (viewport.height - bottom - px(18.)).max(px(32.));
        let language = locale::resolve_language(&self.ui.language);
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
                let registry = self.plugins.registry.as_ref()?;
                if !self.is_plugin_enabled(registry, id) {
                    return None;
                }
                let plugin = registry.plugin(id)?;
                let content = div().flex().flex_col().gap_2();
                let title = self.control_name(plugin, language);
                #[cfg(windows)]
                let effect = panel.and_then(video_effect);
                #[cfg(windows)]
                let effect_fields = effect.and_then(|effect| {
                    self.plugins
                        .providers(effect)
                        .viewed()
                        .map(|panel| self.engine_fields(effect, panel, cx))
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
                                        action.label.for_locale(language).to_owned(),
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
        #[cfg(all(test, windows))]
        let content = probe::content(content, motion);
        let color = match popup {
            PlaybackControlPopup::Overflow => palette.playback_panel,
            PlaybackControlPopup::Plugin { id, .. } => self.plugin_panel_background(id),
        };
        Some(
            self.playback_panel_shell(color, window)
                .right(side)
                .bottom(bottom - px(motion.target().y_px()))
                .opacity(motion.target().alpha())
                .w((viewport.width - side * 2.).min(px(400.)))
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
                )
                .when(!motion.is_present(), |el| {
                    el.child(div().absolute().inset_0().occlude())
                }),
        )
    }
}

#[cfg(all(windows, test))]
impl PlayerView {
    pub(in crate::player::player_view) fn probe_provider_failed(&self, id: &str) -> bool {
        self.plugins
            .providers(VideoEffect::FrameGeneration)
            .get(id)
            .is_some_and(|p| p.failed())
    }

    pub(in crate::player::player_view) fn probe_browse_provider(
        &mut self,
        owner: &str,
        other: &str,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        let effect = VideoEffect::FrameGeneration;
        let group: Vec<_> = self
            .toolbar_plugins()
            .into_iter()
            .filter(|m| group_panel(m) == Some(NativePanel::FrameGeneration))
            .collect();
        anyhow::ensure!(
            group.len() == 1 && self.engines(effect).count() == 2,
            "Expected two providers in one slot"
        );
        let id = group[0].id.clone();
        self.open_native_plugin_panel(
            &id,
            NativePanel::FrameGeneration,
            ActionOrigin::Playback,
            cx,
        )?;
        anyhow::ensure!(
            self.plugins
                .providers(effect)
                .viewed()
                .is_some_and(|p| p.plugin == owner),
            "Wrong initial tab"
        );
        self.prepare_video_effect(effect, other, cx)?;
        anyhow::ensure!(
            self.control_effect(other, None, None, cx)?["enabled"] == false,
            "Inactive provider enabled"
        );
        self.control_effect(other, Some(false), None, cx)?;
        anyhow::ensure!(
            self.control_effect(owner, None, None, cx)?["enabled"] == true,
            "Lost active provider"
        );
        cx.notify();
        Ok(())
    }
}

#[cfg(all(test, windows))]
mod probe;
#[cfg(all(test, windows))]
pub(in crate::player::player_view) use probe::probe_panel_open;

#[cfg(test)]
mod tests {
    use super::*;
    use openplayer_plugin_sdk::{Placement, PlaybackControl, View};

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn groups_by_effect_not_icon_or_provider_id() {
        let mut groups = ToolbarGroups::default();
        let engine = |panel| PluginManifest {
            playback_control: Some(PlaybackControl {
                icon: PlaybackControlIcon::Frames,
                actions: vec!["open".into()],
                default_visible: true,
            }),
            actions: vec![Action {
                id: "open".into(),
                label: Default::default(),
                command: HostAction::OpenPanel { panel },
            }],
            ..Default::default()
        };
        assert!(groups.admit(&engine(NativePanel::FrameGeneration)));
        assert!(!groups.admit(&engine(NativePanel::FrameGeneration)));
        assert!(groups.admit(&engine(NativePanel::NeuralRendering)));
        assert!(!groups.admit(&engine(NativePanel::NeuralRendering)));
        assert!(groups.admit(&engine(NativePanel::Capture)));
        assert!(groups.admit(&engine(NativePanel::Capture)));
        let mut other = engine(NativePanel::FrameGeneration);
        other.id = "another-provider".into();
        assert_eq!(
            toolbar_key(&other),
            toolbar_key(&engine(NativePanel::FrameGeneration))
        );
        assert_ne!(
            toolbar_key(&other),
            toolbar_key(&engine(NativePanel::NeuralRendering))
        );
    }

    #[test]
    fn validated_service_actions_are_visible_on_every_supported_platform() {
        assert!(action_supported(&HostAction::OpenService {
            minimum_host_version: "3.6.0".into()
        }));
    }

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
                            localized: false,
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
