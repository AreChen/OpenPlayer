//! Additional launch surfaces share the registry's action, approval and busy checks.
use super::{
    ActionOrigin, PlayerView,
    playback_controls::{action_supported, plugin_icon},
};
use crate::player::{
    locale,
    theme::icon,
    ui_state::Shortcut,
    widgets::{icon_button, item_id, row, tooltip},
};
use gpui::{AnyElement, Context, SharedString, div, prelude::*, px};
use openplayer_plugin_sdk::{PanelSlot, ViewEvent};
use std::path::Path;

struct Entry {
    plugin: String,
    action: String,
    name: String,
    label: String,
    glyph: SharedString,
}
impl Entry {
    fn key(&self) -> String {
        format!("plugin:{}:{}", self.plugin, self.action)
    }
}
impl PlayerView {
    fn extra_actions(&self, slot: PanelSlot) -> Vec<Entry> {
        let Some(registry) = &self.plugins.registry else {
            return vec![];
        };
        let language = locale::resolve_language(&self.ui.language);
        let mut result = Vec::new();
        for plugin in registry
            .plugins()
            .filter(|p| self.is_plugin_enabled(registry, &p.id))
        {
            let Some(panel) = plugin.panel_contributions.iter().find(|p| p.slot == slot) else {
                continue;
            };
            for action in plugin
                .actions_for(&panel.actions)
                .filter(|a| action_supported(&a.command))
            {
                result.push(Entry {
                    plugin: plugin.id.clone(),
                    action: action.id.clone(),
                    name: plugin.name.for_locale(language).to_owned(),
                    label: action.label.for_locale(language).to_owned(),
                    glyph: plugin_icon(plugin, panel.icon),
                });
            }
        }
        result
    }

    pub(in crate::player) fn plugin_shortcuts(&self) -> Vec<Shortcut> {
        self.extra_actions(PanelSlot::Shortcuts)
            .into_iter()
            .map(|e| {
                let id = e.key();
                Shortcut {
                    binding: self.ui.shortcut_bindings.get(&id).cloned(),
                    id,
                    label: format!("{} · {}", e.name, e.label),
                }
            })
            .collect()
    }

    pub(in crate::player::player_view) fn invoke_plugin_shortcut(
        &mut self,
        id: &str,
        cx: &mut Context<Self>,
    ) {
        if let Some(e) = self
            .extra_actions(PanelSlot::Shortcuts)
            .into_iter()
            .find(|x| x.key() == id)
        {
            self.run_plugin_action(e.plugin, e.action, ActionOrigin::Playback, cx);
        }
    }

    pub(in crate::player::player_view) fn titlebar_actions(
        &self,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let p = self.palette;
        self.extra_actions(PanelSlot::Titlebar)
            .into_iter()
            .map(|e| {
                let button = icon_button(item_id("plugin-title", &e.key()), e.glyph, p, false)
                    .w(px(34.))
                    .h(px(30.))
                    .flex_none();
                tooltip(button, format!("{} · {}", e.name, e.label), p)
                    .when(!self.plugins.busy, |el| {
                        el.cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.run_plugin_action(
                                    e.plugin.clone(),
                                    e.action.clone(),
                                    ActionOrigin::Playback,
                                    cx,
                                )
                            }))
                    })
                    .into_any_element()
            })
            .collect()
    }

    pub(in crate::player) fn menu_choices(&self) -> Vec<(String, String, SharedString)> {
        self.extra_actions(PanelSlot::PlayerMenu)
            .into_iter()
            .map(|e| (e.key(), format!("{} · {}", e.name, e.label), e.glyph))
            .collect()
    }

    pub(in crate::player) fn plugin_menu_rows(
        &self,
        selection: Option<(&Path, bool)>,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let (slot, event) = match selection {
            None => (PanelSlot::PlayerMenu, ViewEvent::Open),
            Some((path, folder)) => {
                let Some(path) = path.to_str() else {
                    return vec![];
                };
                (
                    if folder {
                        PanelSlot::BrowserFolder
                    } else {
                        PanelSlot::BrowserMedia
                    },
                    ViewEvent::BrowserOpen {
                        path: path.to_owned(),
                        folder,
                    },
                )
            }
        };
        let p = self.palette;
        let mut result = Vec::new();
        let mut entries = self.extra_actions(slot);
        if selection.is_none() && !self.ui.menu_order.is_empty() {
            entries.sort_by_cached_key(|e| self.ui.menu_order.rank(&e.key()));
        }
        for e in entries {
            if selection.is_none() && !self.ui.menu.visible(&e.key()) {
                continue;
            }
            if selection.is_some() && result.is_empty() {
                result.push(
                    div()
                        .h(px(1.))
                        .my_1()
                        .mx_2()
                        .flex_none()
                        .bg(p.line)
                        .into_any_element(),
                );
            }
            let key = e.key();
            let event = event.clone();
            let entry = row(item_id("plugin-menu", &key), p, false)
                .flex_none()
                .text_size(px(13.))
                .child(icon(e.glyph, p.accent, 15.))
                .child(div().flex_1().truncate().child(e.label.clone()))
                .when_some(
                    self.ui
                        .shortcut_bindings
                        .get(&key)
                        .filter(|_| selection.is_none()),
                    |el, key| {
                        el.child(
                            div()
                                .text_size(px(11.))
                                .text_color(p.faint)
                                .child(key.clone()),
                        )
                    },
                );
            result.push(
                tooltip(entry, format!("{} · {}", e.name, e.label), p)
                    .when(!self.plugins.busy, |el| {
                        el.cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if matches!(event, ViewEvent::BrowserOpen { .. }) {
                                    this.close_quick_open(cx);
                                } else {
                                    this.send("closeContext", serde_json::Value::Null, cx);
                                }
                                this.invoke_with_event(
                                    e.plugin.clone(),
                                    e.action.clone(),
                                    ActionOrigin::Playback,
                                    event.clone(),
                                    cx,
                                );
                            }))
                    })
                    .into_any_element(),
            );
        }
        result
    }
}
