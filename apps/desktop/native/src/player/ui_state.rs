use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
    time::Instant,
};

use gpui::SharedString;
use openplayer_media::Track;
use serde_json::Value;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum FilenamePosition {
    TopLeft,
    #[default]
    AboveTimeline,
    InBar,
}

impl FilenamePosition {
    pub const ALL: [Self; 3] = [Self::TopLeft, Self::AboveTimeline, Self::InBar];

    pub const fn key(self) -> &'static str {
        match self {
            Self::TopLeft => "topLeft",
            Self::AboveTimeline => "aboveTimeline",
            Self::InBar => "inBar",
        }
    }

    pub fn parse(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.key() == key)
    }
}

pub(super) const DEFAULT_MONITOR_OPACITY: f64 = 0.85;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct IntegerRange {
    pub min: u16,
    pub max: u16,
    pub default: u16,
    pub step: u32,
    pub suffix: &'static str,
    pub unit: &'static str,
}

pub(super) const WHEEL_RANGE: IntegerRange = IntegerRange {
    min: 25,
    max: 200,
    default: 100,
    step: 5,
    suffix: "%",
    unit: "percent",
};

pub(super) const FILENAME_SIZE_RANGE: IntegerRange = IntegerRange {
    min: 10,
    max: 22,
    default: 12,
    step: 1,
    suffix: " px",
    unit: "px",
};

impl IntegerRange {
    pub fn contains(self, value: u64) -> bool {
        (u64::from(self.min)..=u64::from(self.max)).contains(&value)
    }
}

pub(super) const SEEK_KEYS: [&str; 3] = ["seekShort", "seekMedium", "seekLong"];
pub(super) const DEFAULT_SEEKS: [SeekStep; 3] =
    [SeekStep::new(5), SeekStep::new(30), SeekStep::new(60)];

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize, PartialEq)]
pub(super) struct SeekStep {
    pub seconds: u16,
    pub frames: u16,
    pub by_frames: bool,
}

impl Default for SeekStep {
    fn default() -> Self {
        Self::new(5)
    }
}
impl SeekStep {
    const fn new(seconds: u16) -> Self {
        Self {
            seconds,
            frames: 1,
            by_frames: false,
        }
    }
    pub const MAX_FRAMES: u16 = 3600;
    pub const MAX_SECONDS: u16 = 600;
    pub fn valid(&self) -> bool {
        (1..=Self::MAX_SECONDS).contains(&self.seconds)
            && (1..=Self::MAX_FRAMES).contains(&self.frames)
    }
    pub fn amount(self) -> u16 {
        if self.by_frames {
            self.frames
        } else {
            self.seconds
        }
    }
    pub fn max_amount(self) -> u16 {
        if self.by_frames {
            Self::MAX_FRAMES
        } else {
            Self::MAX_SECONDS
        }
    }
    pub fn with_amount(mut self, amount: u16) -> Self {
        if self.by_frames {
            self.frames = amount;
        } else {
            self.seconds = amount;
        }
        self
    }
}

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
    pub(super) seek_steps: [SeekStep; 3],
    pub(super) wheel_sensitivity: u16,
    pub(super) show_filename: bool,
    pub(super) filename_position: FilenamePosition,
    pub(super) filename_size: u16,
    pub(super) browser_append: bool,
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
    pub(super) fn video_filename(&self) -> Option<SharedString> {
        if self.loaded && !self.audio_only && self.show_filename {
            self.media.as_ref()?.filename.clone()
        } else {
            None
        }
    }

    // Multi-frame jumps use the source rate. Audio and unknown rates keep
    // the seconds preference for the same tier.
    pub(super) fn seek_step(&self, tier: usize) -> f64 {
        let step = self.seek_steps[tier];
        if step.by_frames
            && !self.audio_only
            && let Some(fps) = self.fps.filter(|fps| fps.is_finite() && *fps > 0.)
        {
            return f64::from(step.frames) / fps;
        }
        f64::from(step.seconds)
    }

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
    pub filename: Option<SharedString>,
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
