use gpui::{Context, Div, div, prelude::*, px};
use openplayer_plugin_sdk::{NativePanel, PanelSlot, SubtitleStyleSetting};
use serde_json::{Value, json};

use super::{
    ActionOrigin, PlayerView,
    playback_controls::{action_supported, plugin_icon},
};
use crate::player::{
    locale,
    theme::icon,
    ui_state::MediaPanel,
    widgets::{command, item_id, row, tooltip},
};

impl PlayerView {
    pub(super) fn show_track_plugin(
        &mut self,
        id: &str,
        origin: ActionOrigin,
        cx: &mut Context<Self>,
    ) {
        if origin == ActionOrigin::Tracks && self.plugins.active_track_plugin.as_deref() == Some(id)
        {
            self.close_track_plugin(cx);
            return;
        }
        if self.ui.settings.is_some() {
            self.send("closeSettings", Value::Null, cx);
        }
        self.close_playback_control_popup();
        self.send("openTracks", Value::Null, cx);
        self.plugins.track_notice = None;
        self.plugins.active_track_plugin = Some(id.to_owned());
        self.close_form(cx);
        self.activity(cx);
        cx.notify();
    }

    pub(in crate::player::player_view) fn close_track_plugin(
        &mut self,
        cx: &mut Context<Self>,
    ) -> bool {
        self.plugins.track_notice = None;
        if self.plugins.active_track_plugin.take().is_some() {
            self.close_form(cx);
            true
        } else {
            false
        }
    }

    pub(in crate::player::player_view) fn reconcile_track_plugin(
        &mut self,
        cx: &mut Context<Self>,
    ) {
        if self.ui.panel != Some(MediaPanel::Tracks)
            || self.ui.settings.is_some()
            || self.ui.stream.is_some()
            || self.plugins.active_track_plugin.as_ref().is_some_and(|id| {
                self.plugins
                    .registry
                    .as_ref()
                    .is_none_or(|registry| !self.is_plugin_enabled(registry, id))
            })
        {
            self.close_track_plugin(cx);
        }
    }

    pub(in crate::player::player_view) fn update_subtitle_style_control(
        &mut self,
        setting: Option<SubtitleStyleSetting>,
        cx: &mut Context<Self>,
    ) {
        if self.plugins.active_track_plugin.is_none() {
            return;
        }
        let result = if let Some(setting) = setting {
            self.controller.set_subtitle_style(setting)
        } else {
            self.controller.reset_subtitle_style()
        };
        self.finish_subtitle_change(result, cx);
    }

    pub(super) fn finish_subtitle_change(
        &mut self,
        result: anyhow::Result<()>,
        cx: &mut Context<Self>,
    ) {
        self.preferences.invalidate();
        self.sync_text_track();
        self.plugins.track_notice = result.err().map(|error| format!("{error:#}"));
        self.activity(cx);
        self.schedule_samples(cx);
        cx.notify();
    }

    pub(in crate::player) fn track_panel_background(&self) -> gpui::Rgba {
        self.plugins
            .active_track_plugin
            .as_deref()
            .map_or(self.palette.playback_panel, |id| {
                self.plugin_panel_background(id)
            })
    }

    pub(in crate::player) fn track_plugin_controls(&self, cx: &Context<Self>) -> Option<Div> {
        let registry = self.plugins.registry.as_ref()?;
        let palette = self.palette;
        let language = locale::resolve_language(&self.ui.language);
        let active = self.plugins.active_track_plugin.as_deref();
        let buttons: Vec<_> = registry
            .plugins()
            .filter(|plugin| self.is_plugin_enabled(registry, &plugin.id))
            .flat_map(|plugin| {
                plugin
                    .panel_contributions
                    .iter()
                    .filter(|contribution| contribution.slot == PanelSlot::Tracks)
                    .flat_map(move |contribution| {
                        plugin
                            .actions_for(&contribution.actions)
                            .filter(|action| action_supported(&action.command))
                            .map(move |action| {
                                (plugin, plugin_icon(plugin, contribution.icon), action)
                            })
                    })
            })
            .map(|(plugin, glyph, action)| {
                let label = action.label.for_locale(language).to_owned();
                let expanded = active == Some(plugin.id.as_str())
                    && action.command.panel() == Some(NativePanel::SubtitleStyle);
                command(
                    tooltip(
                        row(item_id(&plugin.id, &action.id), palette, expanded)
                            .text_size(px(13.))
                            .child(icon(glyph, palette.accent, 16.))
                            .child(div().flex_1().min_w_0().child(label.clone()))
                            .when(expanded, |el| el.child(icon("check", palette.accent, 13.))),
                        label,
                        palette,
                    ),
                    "runTrackPluginAction",
                    json!([plugin.id, action.id]),
                    !self.plugins.busy,
                    cx,
                )
            })
            .collect();
        if buttons.is_empty() && active.is_none() {
            return None;
        }
        Some(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .children(buttons)
                .when(active.is_some(), |el| {
                    el.child(
                        div()
                            .p_2()
                            .rounded(px(10.))
                            .border_1()
                            .border_color(palette.line)
                            .children(
                                active
                                    .and_then(|id| registry.plugin(id))
                                    .map(|m| self.plugin_form(m, true, cx)),
                            ),
                    )
                })
                .when_some(self.plugins.track_notice.as_ref(), |el, error| {
                    el.child(
                        div()
                            .text_size(px(12.))
                            .text_color(palette.danger)
                            .child(error.clone()),
                    )
                }),
        )
    }
}
