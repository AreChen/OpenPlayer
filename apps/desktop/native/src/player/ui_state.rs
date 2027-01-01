use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
    time::Instant,
};

use gpui::SharedString;
use openplayer_media::Track;
use serde_json::Value;

pub(super) const DEFAULT_MONITOR_OPACITY: f64 = 0.85;

#[derive(Clone, Debug, Default)]
pub(crate) struct UiState {
    pub(super) labels: Arc<Value>,
    pub(super) appearance: Option<Arc<HashMap<String, String>>>,
    pub(super) choice: super::theme::catalog::Choice,
    pub(super) layout: super::window_layout::placement::Layout,
    pub(super) system_light: bool,
    pub(super) preview_theme: Option<Arc<openplayer_plugin_runtime::theme::ThemeBundle>>,
    pub(super) appearance_generation: u64,
    pub(super) media: Option<NamedItem>,
    pub(super) audio_only: bool,
    pub(super) audio_codec: Option<String>,
    pub(super) video_aspect_ratio: Option<f64>,
    pub(super) loaded: bool,
    pub(super) loading: bool,
    pub(super) playing: bool,
    pub(super) advancing: bool,
    pub(super) sampled_at: Option<Instant>,
    pub(super) timeline_generation: u64,
    pub(super) fps: Option<f64>,
    pub(super) time_display_frames: bool,
    pub(super) position: f64,
    pub(super) duration: f64,
    pub(super) queued_previous: bool,
    pub(super) queued_next: bool,
    pub(super) muted: bool,
    pub(super) volume: f64,
    pub(super) speed: f64,
    pub(super) speed_label: String,
    pub(super) speeds: Arc<[Speed]>,
    pub(super) software_decode: bool,
    pub(super) panel: Option<MediaPanel>,
    pub(super) playlist: bool,
    pub(super) loop_mode: String,
    pub(super) shuffle: bool,
    pub(super) loops: Arc<[LoopMode]>,
    pub(super) tracks: Arc<[Track]>,
    pub(super) video_fill: bool,
    pub(super) subtitle_delay: f64,
    pub(super) queue: Arc<[NamedItem]>,
    pub(super) queue_index: Option<usize>,
    pub(super) queue_ids: Arc<[u64]>,
    pub(super) queue_revision: u64,
    pub(super) upcoming: Arc<[usize]>,
    pub(super) history: Arc<[HistoryEntry]>,
    pub(super) context: Option<ContextMenu>,
    pub(super) toolbar_order: super::toolbar::Order,
    pub(super) menu_order: super::toolbar::Order,
    pub(super) settings_window: super::settings::WindowPreferences,
    pub(super) menu: super::menu::Preferences,
    pub(super) settings: Option<String>,
    pub(super) themes: Arc<[Theme]>,
    pub(super) theme_id: Option<String>,
    pub(super) accent_override: Option<String>,
    pub(super) accents: Arc<[String]>,
    pub(super) language: String,
    pub(super) languages: Arc<[LabeledId]>,
    pub(super) incognito: bool,
    pub(super) quiet_keyboard: bool,
    pub(super) mouse: super::interaction::MouseBindings,
    pub(super) hide_delay: u64,
    pub(super) timeline_preview: bool,
    pub(super) restore_queue: bool,
    #[cfg(windows)]
    pub(super) playback_gpu: Option<String>,
    #[cfg(windows)]
    pub(super) vulkan_video: bool,
    #[cfg(windows)]
    pub(super) vulkan_renderer: bool,
    #[cfg(target_os = "linux")]
    pub(super) high_precision_color: bool,
    pub(super) opacity_custom: [bool; 2],
    pub(super) titlebar_opacity: f64,
    pub(super) transport_opacity: f64,
    pub(super) monitor_opacity: f64,
    pub(super) shortcut_bindings: Arc<BTreeMap<String, String>>,
    pub(super) shortcut_rows: Arc<[Shortcut]>,
    pub(super) recording_shortcut: Option<String>,
    pub(super) version: Option<Version>,
    pub(super) stream: Option<StreamDialog>,
    pub(super) error: Option<String>,
    pub(super) feedback: Option<String>,
}

impl UiState {
    pub(super) fn queue_id(&self) -> Option<u64> {
        self.queue_ids.get(self.queue_index?).copied()
    }

    pub fn label(&self, key: &str) -> SharedString {
        key.split('.')
            .try_fold(self.labels.as_ref(), |value, part| value.get(part))
            .and_then(Value::as_str)
            .unwrap_or_else(|| key.rsplit('.').next().unwrap_or_default())
            .to_owned()
            .into()
    }
}

#[derive(Clone, Debug)]
pub(super) struct NamedItem {
    pub name: String,
}

#[derive(Clone, Debug)]
pub(super) struct HistoryEntry {
    pub name: String,
    pub position: f64,
    pub duration: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MediaPanel {
    Speed,
    Tracks,
    Loop,
}

#[derive(Clone, Debug)]
pub(super) struct Speed {
    pub value: f64,
    pub label: String,
}

#[derive(Clone, Debug)]
pub(super) struct LoopMode {
    pub mode: String,
    pub label: String,
    pub description: String,
}

#[derive(Clone, Debug)]
pub(super) struct LabeledId {
    pub id: String,
    pub label: String,
}

#[derive(Clone, Debug)]
pub(super) struct Theme {
    pub bundle: Arc<openplayer_plugin_runtime::theme::ThemeBundle>,
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug)]
pub(super) struct ContextMenu {
    pub position: MenuPosition,
    pub items: Vec<MenuItem>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum MenuPosition {
    Pointer { x: f32, y: f32 },
}

#[derive(Clone, Debug)]
pub(super) struct MenuItem {
    pub id: String,
    pub label: Option<String>,
    pub icon: Option<String>,
    pub shortcut: Option<String>,
    pub disabled: bool,
    pub divider: bool,
}

#[derive(Clone, Debug)]
pub(super) struct Shortcut {
    pub id: String,
    pub label: String,
    pub binding: Option<String>,
}

#[derive(Clone, Debug)]
pub(super) struct Version {
    pub name: String,
    pub version: String,
    pub license: String,
    pub repository: String,
    pub releases_url: String,
    pub contributors_url: String,
    pub license_url: String,
}

#[derive(Clone, Debug)]
pub(super) struct StreamDialog {
    pub error: Option<String>,
    pub history: Vec<NamedItem>,
}
