//! Shared definitions for the player menu and its settings. Browser menus are independent.
use std::{collections::BTreeMap, sync::Arc};

impl super::toolbar::Order {
    pub(super) fn menu_items(&self) -> Vec<&'static Item> {
        let mut items = ITEMS.iter().collect::<Vec<_>>();
        items.sort_by_key(|row| (row.group, self.rank(row.action)));
        items
    }
}

pub(super) struct Item {
    pub action: &'static str,
    pub label: &'static str,
    pub icon: &'static str,
    pub shortcut: Option<&'static str>,
    pub group: usize,
    default: bool,
}
pub(super) const ITEMS: &[Item] = &[
    Item {
        action: "openMedia",
        label: "openMedia",
        icon: "folder",
        shortcut: Some("openMedia"),
        group: 0,
        default: true,
    },
    Item {
        action: "appendFiles",
        label: "appendFiles",
        icon: "folderAdd",
        shortcut: None,
        group: 0,
        default: false,
    },
    Item {
        action: "appendFolder",
        label: "appendFolder",
        icon: "folderAdd",
        shortcut: None,
        group: 0,
        default: false,
    },
    Item {
        action: "openNetworkStream",
        label: "openNetworkStream",
        icon: "stream",
        shortcut: None,
        group: 0,
        default: true,
    },
    Item {
        action: "togglePlayback",
        label: "play",
        icon: "play",
        shortcut: Some("togglePlayback"),
        group: 1,
        default: false,
    },
    Item {
        action: "stopPlayback",
        label: "stop",
        icon: "stop",
        shortcut: None,
        group: 1,
        default: false,
    },
    Item {
        action: "restartPlayback",
        label: "restart",
        icon: "restart",
        shortcut: Some("restart"),
        group: 1,
        default: false,
    },
    Item {
        action: "toggleTracks",
        label: "tracksSubtitles",
        icon: "mediaTracks",
        shortcut: None,
        group: 1,
        default: false,
    },
    Item {
        action: "togglePlaylist",
        label: "playlist",
        icon: "list",
        shortcut: Some("togglePlaylist"),
        group: 1,
        default: true,
    },
    Item {
        action: "openFileLocation",
        label: "openFileLocation",
        icon: "folder",
        shortcut: None,
        group: 1,
        default: true,
    },
    Item {
        action: "mediaProperties",
        label: "mediaProperties",
        icon: "info",
        shortcut: None,
        group: 1,
        default: true,
    },
    Item {
        action: "fitWindowToVideo",
        label: "fitWindowToVideo",
        icon: "restore",
        shortcut: Some("fitWindowToVideo"),
        group: 1,
        default: true,
    },
    Item {
        action: "toggleFullscreen",
        label: "fullscreen",
        icon: "fullscreen",
        shortcut: Some("toggleFullscreen"),
        group: 2,
        default: true,
    },
    Item {
        action: "toggleAlwaysOnTop",
        label: "alwaysOnTop",
        icon: "pin",
        shortcut: Some("toggleAlwaysOnTop"),
        group: 2,
        default: true,
    },
    Item {
        action: "openPlugins",
        label: "plugins",
        icon: "plugin",
        shortcut: None,
        group: 2,
        default: false,
    },
    Item {
        action: "openSettings",
        label: "settings",
        icon: "settings",
        shortcut: Some("openSettings"),
        group: 2,
        default: true,
    },
    Item {
        action: "closeWindow",
        label: "closeWindow",
        icon: "close",
        shortcut: None,
        group: 2,
        default: false,
    },
];

#[derive(Clone, Debug, Default)]
pub(super) struct Preferences(Arc<BTreeMap<String, bool>>);
impl Preferences {
    pub(super) fn restore(value: Option<&str>) -> Self {
        // R2 stored a list of toggles. Its playlist and fullscreen opt-ins
        // now match the defaults. Store explicit choices from now on.
        let mut choices: BTreeMap<String, bool> = value
            .and_then(|raw| {
                serde_json::from_str(raw).ok().or_else(|| {
                    let toggles: Vec<String> = serde_json::from_str(raw).ok()?;
                    Some(
                        toggles
                            .into_iter()
                            .map(|id| {
                                let enabled =
                                    matches!(id.as_str(), "togglePlaylist" | "toggleFullscreen")
                                        || !Self::default_visible(&id);
                                (id, enabled)
                            })
                            .collect(),
                    )
                })
            })
            .unwrap_or_default();
        choices.retain(|k, v| Self::editable(k) && *v != Self::default_visible(k));
        Self(Arc::new(choices))
    }
    pub(super) fn save(&self) -> serde_json::Result<Option<String>> {
        (!self.0.is_empty())
            .then(|| serde_json::to_string(self.0.as_ref()))
            .transpose()
    }
    pub(super) fn is_default(&self) -> bool {
        self.0.is_empty()
    }
    fn editable(id: &str) -> bool {
        id != "openSettings"
            && (ITEMS.iter().any(|item| item.action == id) || id.starts_with("plugin:"))
    }
    pub(super) fn toggle(&mut self, id: &str) {
        if Self::editable(id) {
            let keys = Arc::make_mut(&mut self.0);
            if keys.remove(id).is_none() {
                keys.insert(id.into(), !Self::default_visible(id));
            }
        }
    }
    pub(super) fn visible(&self, id: &str) -> bool {
        self.0
            .get(id)
            .copied()
            .unwrap_or_else(|| Self::default_visible(id))
    }
    pub(super) fn default_visible(id: &str) -> bool {
        ITEMS.iter().any(|item| item.action == id && item.default)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::toolbar::Order;

    #[test]
    fn ordering_cannot_hide_settings_change_groups_or_inject_commands() {
        let mut prefs = Preferences::restore(Some(r#"{"openSettings":false}"#));
        prefs.toggle("openSettings");
        assert!(prefs.visible("openSettings"));
        assert!(!prefs.visible("plugin:a:b"));
        let order = Order::restore(Some(
            &r#"["openSettings","plugin:a:b","openNetworkStream","openMedia"]"#.to_owned(),
        ));
        let rows = order.menu_items();
        assert_eq!(rows.len(), ITEMS.len());
        assert_eq!(rows[0].action, "openNetworkStream");
        assert!(rows.windows(2).all(|p| p[0].group <= p[1].group));
        assert!(!rows.iter().any(|i| i.action == "plugin:a:b"));
        assert_eq!(Order::default().menu_items()[0].action, "openMedia");
    }
}
