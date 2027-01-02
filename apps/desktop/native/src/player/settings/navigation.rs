//! Persist only the normal window size and a known destination, never a
//! query, an open editor or a plugin identifier.
use crate::player::ui_state::UiState;
use gpui::{AnyWindowHandle, Pixels, Size};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub(in crate::player) enum Section {
    #[default]
    Appearance,
    Playback,
    #[cfg(windows)]
    Picture,
    Subtitles,
    Toolbar,
    Menu,
    Shortcuts,
    Plugins,
    Automation,
    Ai,
    #[cfg(windows)]
    Associations,
    Storage,
    About,
}
impl Section {
    pub(super) const ALL: &'static [(Self, &'static str, usize)] = &[
        (Self::Appearance, "palette", 0),
        (Self::Playback, "play", 0),
        #[cfg(windows)]
        (Self::Picture, "tracks", 0),
        (Self::Subtitles, "subtitles", 0),
        (Self::Toolbar, "toolbarLayout", 1),
        (Self::Menu, "list", 1),
        (Self::Shortcuts, "keyboard", 1),
        (Self::Plugins, "plugin", 2),
        (Self::Automation, "schedule", 2),
        (Self::Ai, "sparkles", 2),
        #[cfg(windows)]
        (Self::Associations, "file", 3),
        (Self::Storage, "folder", 3),
        (Self::About, "info", 3),
    ];
    pub(in crate::player) fn id(self) -> &'static str {
        match self {
            Self::Appearance => "appearance",
            Self::Playback => "playback",
            #[cfg(windows)]
            Self::Picture => "picture",
            Self::Subtitles => "subtitles",
            Self::Toolbar => "toolbar",
            Self::Menu => "menu",
            Self::Shortcuts => "shortcuts",
            Self::Plugins => "plugins",
            Self::Automation => "automation",
            Self::Ai => "ai",
            #[cfg(windows)]
            Self::Associations => "associations",
            Self::Storage => "storage",
            Self::About => "about",
        }
    }
    pub(in crate::player) fn from_id(id: &str) -> Self {
        Self::ALL
            .iter()
            .find(|(s, ..)| s.id() == id)
            .map(|r| r.0)
            .unwrap_or_default()
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(default)]
pub(in crate::player) struct WindowPreferences {
    pub width: u16,
    pub height: u16,
    pub section: Section,
}
impl Default for WindowPreferences {
    fn default() -> Self {
        Self {
            width: 960,
            height: 696,
            section: Section::default(),
        }
    }
}
impl WindowPreferences {
    pub(in crate::player) fn restore(stored: Option<&String>) -> Self {
        let mut restored: Self = stored
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or_default();
        restored.width = restored.width.clamp(560, 3840);
        restored.height = restored.height.clamp(390, 2160);
        restored
    }
    pub(in crate::player) fn resize(&mut self, size: Size<Pixels>) -> bool {
        let old = *self;
        if size.width >= gpui::px(560.) && size.height >= gpui::px(390.) {
            self.width = (f32::from(size.width).round() as u16).min(3840);
            self.height = (f32::from(size.height).round() as u16).min(2160);
        }
        old != *self
    }
}

#[derive(Default)]
pub(in crate::player) struct PreferencesView {
    pub(in crate::player) number: crate::player::player_view::controls::NumberState,
    pub window: Option<AnyWindowHandle>,
    pub opening: bool,
    pub placement: WindowPreferences,
    pub modified: bool,
    pub(super) storage: super::storage::Storage,
    pub(super) undo: Option<super::entries::Undo>,
    pub(super) conflict: Option<String>,
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    pub(super) confirming_access: bool,
    pub dirty: std::cell::Cell<bool>,
    pub(super) index: std::cell::RefCell<Option<super::entries::Index>>,
}
impl PreferencesView {
    pub(in crate::player) fn closed(&mut self) {
        self.modified = false;
        self.number = Default::default();
        self.index.take();
        self.undo = None;
        self.conflict = None;
        self.dirty.set(false);
    }
    pub(in crate::player) fn section_changed(&mut self) {
        self.modified = false;
        self.dirty.set(true);
    }
    pub(in crate::player) fn invalidate(&self) {
        self.index.borrow_mut().take();
        self.dirty.set(true);
    }
    pub(in crate::player) fn needs_refresh(&self, ui: &UiState, revision: u64) -> bool {
        self.dirty.replace(false)
            || self
                .index
                .borrow()
                .as_ref()
                .is_none_or(|index| index.revision != revision)
            || matches!(
                ui.settings.as_deref(),
                Some("plugins" | "automation" | "ai" | "associations" | "about")
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn remembers_known_sections_and_valid_sizes_only() {
        for &(section, _, _) in Section::ALL {
            assert_eq!(Section::from_id(section.id()), section);
            let v = WindowPreferences {
                section,
                ..Default::default()
            };
            assert_eq!(
                WindowPreferences::restore(Some(&serde_json::to_string(&v).unwrap())),
                v
            );
        }
        assert_eq!(
            WindowPreferences::restore(Some(&r#"{"section":"file:///tmp/plugin"}"#.into())),
            WindowPreferences::default()
        );
        let dims = WindowPreferences::restore(Some(&r#"{"width":20,"height":64000}"#.into()));
        assert_eq!((dims.width, dims.height), (560, 2160));
    }
}
