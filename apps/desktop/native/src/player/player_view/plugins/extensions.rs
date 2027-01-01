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
use openplayer_plugin_sdk::{MediaMenuOrigin, MediaMenuSelection, PanelSlot, ViewEvent};
use std::{path::Path, rc::Rc, sync::atomic::Ordering};

#[derive(Clone)]
enum Launch {
    Plain(ViewEvent),
    Selected(Rc<MediaMenuSelection>),
}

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
                if self.controller.control_blocked() {
                    return vec![];
                }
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
        self.extension_rows(slot, Launch::Plain(event), selection.is_some(), cx)
    }

    pub(in crate::player) fn has_media_menu(&self) -> bool {
        !self.controller.control_blocked() && !self.extra_actions(PanelSlot::MediaMenu).is_empty()
    }

    /// Take the snapshot once per popup. No filesystem access on the UI thread.
    pub(in crate::player) fn capture_media_menu<'a>(
        origin: MediaMenuOrigin,
        count: usize,
        paths: impl Iterator<Item = &'a Path>,
    ) -> Option<Rc<MediaMenuSelection>> {
        if !(1..=openplayer_plugin_sdk::MAX_MEDIA_MENU_ITEMS).contains(&count) {
            return None;
        }
        let mut remaining = openplayer_plugin_sdk::MAX_MEDIA_MENU_BYTES;
        let paths = paths
            .take(count + 1)
            .map(|path| {
                let text = path.to_str()?;
                remaining = remaining.checked_sub(text.len())?;
                path.is_absolute().then(|| text.to_owned())
            })
            .collect::<Option<Vec<_>>>()?;
        // Streams are excluded by the controller. Never hand over a partial set.
        if paths.len() != count {
            return None;
        }
        let snapshot = MediaMenuSelection { origin, paths };
        snapshot.validate().ok()?;
        Some(Rc::new(snapshot))
    }

    pub(in crate::player) fn media_menu_rows(
        &self,
        snapshot: &Rc<MediaMenuSelection>,
        divider: bool,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        if self.controller.control_blocked() {
            return vec![];
        }
        self.extension_rows(
            PanelSlot::MediaMenu,
            Launch::Selected(snapshot.clone()),
            divider,
            cx,
        )
    }

    fn extension_rows(
        &self,
        slot: PanelSlot,
        launch: Launch,
        divider: bool,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let p = self.palette;
        let player_menu = slot == PanelSlot::PlayerMenu;
        let mut result = Vec::new();
        let mut entries = self.extra_actions(slot);
        if player_menu && !self.ui.menu_order.is_empty() {
            entries.sort_by_cached_key(|e| self.ui.menu_order.rank(&e.key()));
        }
        for e in entries {
            if player_menu && !self.ui.menu.visible(&e.key()) {
                continue;
            }
            if divider && result.is_empty() {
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
            let launch = launch.clone();
            let revoked = self.control.approval_epoch();
            let prefix = if slot == PanelSlot::MediaMenu {
                "media-menu"
            } else {
                "plugin-menu"
            };
            let entry = row(item_id(prefix, &key), p, false)
                .flex_none()
                .text_size(px(13.))
                .child(icon(e.glyph, p.accent, 15.))
                .child(div().flex_1().truncate().child(e.label.clone()))
                .when_some(
                    self.ui.shortcut_bindings.get(&key).filter(|_| player_menu),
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
                                if revoked.load(Ordering::Acquire)
                                    || this.plugins.busy
                                    || (!player_menu && this.controller.control_blocked())
                                {
                                    return;
                                }
                                let event = match &launch {
                                    Launch::Selected(snapshot) => {
                                        if !this.dismiss_media_menu(snapshot, cx) {
                                            return;
                                        }
                                        ViewEvent::MediaSelection {
                                            selection: (**snapshot).clone(),
                                        }
                                    }
                                    Launch::Plain(event) => {
                                        if player_menu {
                                            this.send("closeContext", serde_json::Value::Null, cx);
                                        } else {
                                            this.close_quick_open(cx);
                                        }
                                        event.clone()
                                    }
                                };
                                this.invoke_with_event(
                                    e.plugin.clone(),
                                    e.action.clone(),
                                    ActionOrigin::Playback,
                                    event,
                                    cx,
                                );
                            }))
                    })
                    .into_any_element(),
            );
        }
        result
    }

    fn dismiss_media_menu(
        &mut self,
        selection: &Rc<MediaMenuSelection>,
        cx: &mut Context<Self>,
    ) -> bool {
        match selection.origin {
            MediaMenuOrigin::Browser if self.current_browser_menu(selection) => {
                self.close_quick_open(cx);
            }
            MediaMenuOrigin::Playlist if self.playlist_ui.current_media_menu(selection) => {
                self.playlist_ui.close_popup();
                cx.notify();
            }
            _ => return false,
        }
        true
    }
}
