use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::{API_VERSION, ImageFormat, RecordingEncoding, RecordingFormat, SubtitleStyleSetting};

/// Manifest text with at least one translation. Empty Rust fields are omitted on the wire.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct LocalizedText {
    #[serde(
        deserialize_with = "translation",
        skip_serializing_if = "String::is_empty"
    )]
    pub en: String,
    #[serde(
        deserialize_with = "translation",
        skip_serializing_if = "String::is_empty"
    )]
    pub zh_cn: String,
    #[serde(
        deserialize_with = "translation",
        skip_serializing_if = "String::is_empty"
    )]
    pub zh_hant: String,
    #[serde(
        deserialize_with = "translation",
        skip_serializing_if = "String::is_empty"
    )]
    pub ja: String,
    #[serde(
        deserialize_with = "translation",
        skip_serializing_if = "String::is_empty"
    )]
    pub ko: String,
    #[serde(
        deserialize_with = "translation",
        skip_serializing_if = "String::is_empty"
    )]
    pub es: String,
    #[serde(
        deserialize_with = "translation",
        skip_serializing_if = "String::is_empty"
    )]
    pub pt_br: String,
    #[serde(
        deserialize_with = "translation",
        skip_serializing_if = "String::is_empty"
    )]
    pub fr: String,
    #[serde(
        deserialize_with = "translation",
        skip_serializing_if = "String::is_empty"
    )]
    pub de: String,
}

// Distinguish an omitted translation from an explicitly empty JSON string.
fn translation<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    let text = String::deserialize(deserializer)?;
    if text.is_empty() {
        return Err(serde::de::Error::custom("empty translation"));
    }
    Ok(text)
}

impl LocalizedText {
    pub fn new(en: impl Into<String>, zh_cn: impl Into<String>) -> Self {
        Self {
            en: en.into(),
            zh_cn: zh_cn.into(),
            ..Self::default()
        }
    }

    pub fn get(&self, is_chinese: bool) -> &str {
        self.for_locale(if is_chinese { "zh-CN" } else { "en-US" })
    }

    /// Prefer the requested locale, then the other Chinese script for Chinese,
    /// then the first available translation in the order used by `translations`.
    pub fn for_locale(&self, locale: &str) -> &str {
        let preferred = match locale {
            "zh-CN" if self.zh_cn.is_empty() => &self.zh_hant,
            "zh-CN" => &self.zh_cn,
            "zh-Hant" if self.zh_hant.is_empty() => &self.zh_cn,
            "zh-Hant" => &self.zh_hant,
            "ja-JP" => &self.ja,
            "ko-KR" => &self.ko,
            "es-ES" => &self.es,
            "pt-BR" => &self.pt_br,
            "fr-FR" => &self.fr,
            "de-DE" => &self.de,
            _ => &self.en,
        };
        if preferred.is_empty() {
            self.translations().next().unwrap_or_default()
        } else {
            preferred
        }
    }

    /// Iterate declared translations in stable fallback order, independent of JSON key order.
    pub fn translations(&self) -> impl Iterator<Item = &str> {
        [
            &self.en,
            &self.zh_cn,
            &self.zh_hant,
            &self.ja,
            &self.ko,
            &self.es,
            &self.pt_br,
            &self.fr,
            &self.de,
        ]
        .into_iter()
        .map(String::as_str)
        .filter(|text| !text.is_empty())
    }

    pub(crate) fn valid(&self) -> bool {
        self.valid_with_limit(256)
    }

    pub(crate) fn valid_with_limit(&self, limit: usize) -> bool {
        let mut translations = self.translations().peekable();
        translations.peek().is_some() && translations.all(|text| human_text(text, limit))
    }
}

pub(crate) fn human_text(text: &str, limit: usize) -> bool {
    !text.trim().is_empty() && text.len() <= limit && !text.chars().any(char::is_control)
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum Permission {
    Service,
    AudioRead,
    SubtitleRead,
    SubtitleWrite,
    MediaInfo,
    NativeView,
    PlaybackRead,
    PlaybackSeek,
    /// Read queue titles, order and opaque entry IDs in an authorized native view.
    #[cfg(feature = "queue")]
    QueueRead,
    /// Edit the host queue after an explicit user click.
    #[cfg(feature = "queue")]
    QueueWrite,
    VideoSessions,
    BrowserSelection,
    /// Read only the paths explicitly sent through the player's media menu.
    #[cfg(feature = "media-menu")]
    MediaSelection,
    Network,
    Storage,
    Export,
    OpenStream,
    Capture,
    SubtitleStyle,
    FrameGeneration,
    NeuralRendering,
    /// List media within a directory selected and authorized by the user.
    MediaList,
    /// Read frame content independently of the ability to save a capture.
    FrameRead,
    /// Write a bounded item in response to a user click. No clipboard read access.
    ClipboardWrite,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum NativePanel {
    Capture,
    SubtitleStyle,
    FrameGeneration,
    NeuralRendering,
}

impl NativePanel {
    pub const fn permission(self) -> Permission {
        match self {
            Self::Capture => Permission::Capture,
            Self::SubtitleStyle => Permission::SubtitleStyle,
            Self::FrameGeneration => Permission::FrameGeneration,
            Self::NeuralRendering => Permission::NeuralRendering,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum HostAction {
    OpenService {
        #[serde(rename = "minimumHostVersion")]
        minimum_host_version: String,
    },
    OpenView {
        view: crate::View,
    },
    OpenStreamDialog,
    OpenPanel {
        panel: NativePanel,
    },
    CaptureFrame {
        format: ImageFormat,
        output: crate::CaptureSettings,
    },
    RecordVideo {
        format: RecordingFormat,
        encoding: RecordingEncoding,
        output: crate::CaptureSettings,
    },
    CaptureScreenshot,
    CaptureScreenshotAs {
        format: ImageFormat,
    },
    StartRecording {
        format: RecordingFormat,
    },
    StartRecordingEncoded {
        format: RecordingFormat,
        encoding: RecordingEncoding,
    },
    StopRecording {},
    SetSubtitleStyle {
        setting: SubtitleStyleSetting,
    },
    ResetSubtitleStyle {},
    SetSubtitleScale {
        scale: f64,
    },
    /// Open the player's frame generation settings.
    OpenFrameGeneration {},
    /// Open the player's neural rendering settings.
    OpenNeuralRendering {},
}

impl HostAction {
    pub fn permission(&self) -> Permission {
        match self {
            Self::OpenService { .. } => Permission::Service,
            Self::OpenView { .. } => Permission::NativeView,
            Self::OpenPanel { panel } => panel.permission(),
            Self::OpenStreamDialog => Permission::OpenStream,
            Self::CaptureFrame { .. }
            | Self::RecordVideo { .. }
            | Self::CaptureScreenshot
            | Self::CaptureScreenshotAs { .. }
            | Self::StartRecording { .. }
            | Self::StartRecordingEncoded { .. }
            | Self::StopRecording {} => Permission::Capture,
            Self::SetSubtitleScale { .. }
            | Self::SetSubtitleStyle { .. }
            | Self::ResetSubtitleStyle {} => Permission::SubtitleStyle,
            Self::OpenFrameGeneration {} => Permission::FrameGeneration,
            Self::OpenNeuralRendering {} => Permission::NeuralRendering,
        }
    }

    /// Resolve a native settings panel, including commands from older SDK 2 manifests.
    pub fn panel(&self) -> Option<NativePanel> {
        match self {
            Self::OpenPanel { panel } => Some(*panel),
            Self::OpenFrameGeneration {} => Some(NativePanel::FrameGeneration),
            Self::OpenNeuralRendering {} => Some(NativePanel::NeuralRendering),
            _ => None,
        }
    }

    fn validate(&self) -> Result<(), String> {
        match self {
            Self::CaptureFrame { output, .. } if output.max_fps.is_some() => {
                Err("Unexpected screenshot frame limit".into())
            }
            Self::RecordVideo { output, .. } => output.validate(),
            Self::SetSubtitleScale { scale } => {
                SubtitleStyleSetting::Scale { value: *scale }.validate()
            }
            Self::SetSubtitleStyle { setting } => setting.validate(),
            _ => Ok(()),
        }
    }
}

/// Output frames per source frame for an enabled frame generation mode.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
#[serde(try_from = "u32", into = "u32")]
pub enum FrameGenerationFactor {
    X2 = 2,
    X3 = 3,
    X4 = 4,
    X5 = 5,
    X6 = 6,
}

impl FrameGenerationFactor {
    pub const fn from_multiplier(multiplier: u32) -> Option<Self> {
        match multiplier {
            2 => Some(Self::X2),
            3 => Some(Self::X3),
            4 => Some(Self::X4),
            5 => Some(Self::X5),
            6 => Some(Self::X6),
            _ => None,
        }
    }

    pub const fn multiplier(self) -> u32 {
        self as u32
    }

    /// Bound the backend's additional-frame count to the factors the player can offer.
    pub const fn max_supported(max_interpolations: u32) -> Option<Self> {
        if max_interpolations >= Self::X6.multiplier() - 1 {
            Some(Self::X6)
        } else {
            Self::from_multiplier(max_interpolations + 1)
        }
    }
}

impl TryFrom<u32> for FrameGenerationFactor {
    type Error = &'static str;

    fn try_from(multiplier: u32) -> Result<Self, Self::Error> {
        Self::from_multiplier(multiplier).ok_or("frame generation factor must be between 2 and 6")
    }
}

impl From<FrameGenerationFactor> for u32 {
    fn from(factor: FrameGenerationFactor) -> Self {
        factor.multiplier()
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Action {
    pub id: String,
    pub label: LocalizedText,
    pub command: HostAction,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Runtime {
    Wasm,
    Native,
    Service,
    /// Passive resource payload. Never passed to a guest loader.
    Theme,
}

impl Runtime {
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Theme => "optheme",
            Self::Wasm => "wasm",
            Self::Native => "dll",
            Self::Service => {
                if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
                    "linux-x64"
                } else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
                    "linux-arm64"
                } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
                    "macos-x64"
                } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
                    "macos-arm64"
                } else {
                    "exe"
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum PlaybackControlIcon {
    #[default]
    Plugin,
    Frames,
    Sparkles,
    Subtitles,
    Typography,
    Camera,
    Stream,
}

/// A host-rendered playback bar control for this plugin's declared actions.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlaybackControl {
    #[serde(default)]
    pub icon: PlaybackControlIcon,
    /// Action IDs in display order.
    pub actions: Vec<String>,
    /// Initial visibility before the user chooses whether to show this control.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub default_visible: bool,
}

/// A native surface that can show a plugin's declared actions.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum PanelSlot {
    Tracks,
    Titlebar,
    PlayerMenu,
    BrowserMedia,
    BrowserFolder,
    #[cfg(feature = "media-menu")]
    MediaMenu,
    Shortcuts,
}

/// An ordered group of actions surfaced in an existing player panel.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PanelContribution {
    pub slot: PanelSlot,
    #[serde(default)]
    pub icon: PlaybackControlIcon,
    pub actions: Vec<String>,
}

/// A public GitHub repository and its exact manifest filename in Releases.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PluginRepository {
    pub owner: String,
    pub name: String,
    pub manifest: String,
}

impl PluginRepository {
    /// The canonical source link to display for a validated manifest.
    pub fn url(&self) -> String {
        format!("https://github.com/{}/{}", self.owner, self.name)
    }

    pub fn valid(&self) -> bool {
        let owner = self.owner.as_bytes();
        let valid_name = |text: &str, limit| {
            !matches!(text, "" | "." | "..")
                && text.len() <= limit
                && text
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
        };
        owner.len() <= 39
            && owner.first().is_some_and(u8::is_ascii_alphanumeric)
            && owner.last().is_some_and(u8::is_ascii_alphanumeric)
            && owner
                .iter()
                .all(|c| c.is_ascii_alphanumeric() || *c == b'-')
            && valid_name(&self.name, 100)
            && self
                .manifest
                .strip_suffix(".opplugin.json")
                .is_some_and(|stem| valid_name(stem, 100))
    }
}

const PLUGIN_PLATFORMS: [&str; 6] = [
    "windows-x64",
    "windows-arm64",
    "macos-x64",
    "macos-arm64",
    "linux-x64",
    "linux-arm64",
];

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PluginManifest {
    pub api_version: u32,
    pub id: String,
    pub version: String,
    pub name: LocalizedText,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<LocalizedText>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<PluginRepository>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<Runtime>,
    /// Optional target allowlist. Empty leaves only the runtime's platform restrictions.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub platforms: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub video_settings: Vec<crate::VideoSetting>,
    /// Ordered output multipliers for native interpolation. Empty selects the API 2 defaults.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub frame_generation_factors: Vec<FrameGenerationFactor>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub settings: Vec<crate::Setting>,
    /// API 3, host 3.9+. Presentation hints for fields declared in this manifest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings_ui: Option<crate::SettingsUi>,
    /// A monochrome stroke path in a 24 by 24 grid. No markup or external assets.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_path: Option<String>,
    pub permissions: Vec<Permission>,
    pub actions: Vec<Action>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playback_control: Option<PlaybackControl>,
    /// Background alpha for in-player panels. Omit to follow the player's
    /// playback controls setting. Does not affect content or window opacity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub panel_opacity: Option<f32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub panel_contributions: Vec<PanelContribution>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minimum_host_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai: Option<crate::AiSupport>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<crate::ToolDeclaration>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub provides: Vec<crate::CapabilityProvider>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requires: Vec<crate::CapabilityRequirement>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub media_sources: Vec<crate::SourceDeclaration>,
}

pub(crate) fn identifier(text: &str) -> bool {
    text.len() <= 96
        && text.split('.').all(|segment| {
            segment
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_lowercase)
                && segment
                    .bytes()
                    .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == b'-')
        })
}

impl PluginManifest {
    /// Check a target such as `macos-arm64` against the runtime and package declarations.
    pub fn supports_platform(&self, target: &str) -> bool {
        match self.runtime {
            Some(Runtime::Native) if target != "windows-x64" => return false,
            // Legacy services have only a Windows PE. Unix modules require explicit opt-in.
            Some(Runtime::Service)
                if target != "windows-x64"
                    && (self.platforms.is_empty()
                        || !matches!(
                            target,
                            "linux-x64" | "linux-arm64" | "macos-x64" | "macos-arm64"
                        )) =>
            {
                return false;
            }
            _ => {}
        }
        self.platforms.is_empty() || self.platforms.iter().any(|platform| platform == target)
    }

    pub fn interpolation_factors(&self) -> &[FrameGenerationFactor] {
        use FrameGenerationFactor::*;
        if self.frame_generation_factors.is_empty() {
            &[X2, X4, X6]
        } else {
            &self.frame_generation_factors
        }
    }

    pub fn actions_for<'a>(&'a self, ids: &'a [String]) -> impl Iterator<Item = &'a Action> {
        ids.iter()
            .filter_map(|id| self.actions.iter().find(|action| &action.id == id))
    }

    pub fn validate(&self) -> Result<(), String> {
        if !matches!(self.api_version, API_VERSION | crate::API_VERSION_3) {
            return Err(format!("unsupported plugin API {}", self.api_version));
        }
        if !identifier(&self.id) || !self.id.contains('.') {
            return Err("expected a dotted lowercase plugin ID".into());
        }
        semver::Version::parse(&self.version).map_err(|err| err.to_string())?;
        if self.platforms.len() > PLUGIN_PLATFORMS.len()
            || self.platforms.iter().enumerate().any(|(i, target)| {
                !PLUGIN_PLATFORMS.contains(&target.as_str()) || self.platforms[..i].contains(target)
            })
        {
            return Err("expected distinct, supported plugin platforms".into());
        }
        if !self.name.valid()
            || self.actions.len() > 32
            || (self.actions.is_empty() != (self.runtime == Some(Runtime::Theme)))
        {
            return Err("expected a localized plugin name and 1–32 actions".into());
        }
        if self
            .author
            .as_ref()
            .is_some_and(|author| !human_text(author, 128))
        {
            return Err("invalid plugin author".into());
        }
        if self
            .description
            .as_ref()
            .is_some_and(|description| !description.valid_with_limit(768))
        {
            return Err("invalid plugin description".into());
        }
        if self
            .repository
            .as_ref()
            .is_some_and(|repository| !repository.valid())
        {
            return Err(
                "expected a GitHub owner, repository and .opplugin.json release asset".into(),
            );
        }
        if self.runtime == Some(Runtime::Theme) {
            self.validate_extensions()?;
            if self.api_version != crate::API_VERSION_3
                || self.minimum_host_version.as_deref().is_none_or(|v| {
                    !semver::Version::parse(v).is_ok_and(|v| v >= semver::Version::new(3, 7, 0))
                })
                || self.ai.as_ref().is_some_and(|ai| ai.supported)
                || !self.permissions.is_empty()
                || !self.tools.is_empty()
                || !self.provides.is_empty()
                || !self.requires.is_empty()
                || !self.settings.is_empty()
                || self.settings_ui.is_some()
                || !self.video_settings.is_empty()
                || !self.media_sources.is_empty()
                || !self.frame_generation_factors.is_empty()
                || self.playback_control.is_some()
                || !self.panel_contributions.is_empty()
                || self.panel_opacity.is_some()
                || self.icon_path.is_some()
            {
                return Err(
                    "Themes require API 3, host >= 3.7.0 and no executable contributions".into(),
                );
            }
            return Ok(());
        }
        crate::settings::validate(self)?;
        #[cfg(feature = "queue")]
        crate::queue::validate_manifest(self)?;
        let service = self.runtime == Some(Runtime::Service);
        if service != self.permissions.contains(&Permission::Service)
            || self
                .actions
                .iter()
                .any(|a| service != matches!(a.command, HostAction::OpenService { .. }))
            || (service && self.actions.len() != 1)
        {
            return Err(
                "Service packages require the service permission and one openService action".into(),
            );
        }
        if let HostAction::OpenService {
            minimum_host_version,
        } = &self.actions[0].command
        {
            let version =
                semver::Version::parse(minimum_host_version).map_err(|e| e.to_string())?;
            if version < semver::Version::new(2, 3, 0)
                || version.major > crate::MAX_HOST_MAJOR
                || !version.pre.is_empty()
            {
                return Err("Expected a stable service host version >= 2.3.0".into());
            }
        }
        if self.runtime == Some(Runtime::Native)
            && !(self.actions.len() == 1
                && self.permissions.len() == 1
                && matches!(
                    self.actions[0].command,
                    HostAction::OpenPanel {
                        panel: NativePanel::FrameGeneration | NativePanel::NeuralRendering
                    }
                ))
        {
            return Err(
                "native DLL packages must declare exactly one video effect panel and permission"
                    .into(),
            );
        }
        let mut names = HashSet::new();
        if !self.frame_generation_factors.is_empty()
            && (self.runtime != Some(Runtime::Native)
                || !self.permissions.contains(&Permission::FrameGeneration)
                || self
                    .frame_generation_factors
                    .windows(2)
                    .any(|pair| pair[0] >= pair[1]))
        {
            return Err("expected ascending, distinct native frame generation factors".into());
        }
        if !self.video_settings.is_empty()
            && (self.runtime != Some(Runtime::Native)
                || self.video_settings.len() > crate::native::MAX_SETTINGS
                || self
                    .video_settings
                    .iter()
                    .any(|s| !s.valid() || !names.insert(&s.id)))
        {
            return Err("invalid native video settings".into());
        }
        let permissions: HashSet<_> = self.permissions.iter().collect();
        if permissions.len() != self.permissions.len() {
            return Err("duplicate permission".into());
        }
        let mut ids = HashSet::new();
        for action in &self.actions {
            if !identifier(&action.id) || !ids.insert(action.id.as_str()) || !action.label.valid() {
                return Err(format!("invalid or duplicate action {}", action.id));
            }
            if !self.permissions.contains(&action.command.permission()) {
                return Err(format!(
                    "action {} lacks its required permission",
                    action.id
                ));
            }
            action.command.validate()?;
            if let HostAction::OpenView { view } = &action.command {
                if self.runtime != Some(Runtime::Wasm) {
                    return Err("views require a Wasm guest".into());
                }
                view.validate(&self.permissions)?;
            }
        }
        if self
            .panel_opacity
            .is_some_and(|alpha| !(0.0..=1.0).contains(&alpha))
        {
            return Err("panelOpacity must be between 0 and 1".into());
        }
        if let Some(control) = &self.playback_control {
            validate_action_references("playback control", &control.actions, &ids)?;
        }
        if self
            .icon_path
            .as_deref()
            .is_some_and(|s| !valid_icon_path(s))
        {
            return Err("invalid 24x24 plugin icon path".into());
        }
        let mut slots = HashSet::new();
        for contribution in &self.panel_contributions {
            if !slots.insert(contribution.slot) {
                return Err("duplicate panel contribution slot".into());
            }
            validate_action_references("panel contribution", &contribution.actions, &ids)?;
            if matches!(contribution.slot,PanelSlot::BrowserMedia | PanelSlot::BrowserFolder)
                && (!self.permissions.contains(&Permission::BrowserSelection)
                    || !self.actions_for(&contribution.actions).all(|a|matches!(&a.command,HostAction::OpenView{view} if semver::Version::parse(&view.minimum_host_version).is_ok_and(|v|v>=semver::Version::new(2,2,0))))) {
                return Err("browser contributions require browserSelection and a 2.2 view".into());
            }
        }
        self.validate_extensions()?;
        #[cfg(feature = "media-menu")]
        crate::media_menu::validate_manifest(self)?;
        self.validate_sources()
    }

    pub fn from_json(bytes: &[u8]) -> Result<Self, String> {
        let manifest: Self = serde_json::from_slice(bytes).map_err(|err| err.to_string())?;
        manifest.validate()?;
        Ok(manifest)
    }

    pub fn to_json(&self) -> Result<String, String> {
        self.validate()?;
        serde_json::to_string_pretty(self).map_err(|err| err.to_string())
    }
}

/// A small absolute-command subset keeps the asset parser independent of arbitrary SVG.
pub fn valid_icon_path(path: &str) -> bool {
    if path.len() > 1024 || !path.starts_with('M') {
        return false;
    }
    let mut tokens = path.split_ascii_whitespace();
    let mut draws = false;
    while let Some(op) = tokens.next() {
        let count = match op {
            "M" | "L" => 2,
            "H" | "V" => 1,
            "Q" => 4,
            "C" => 6,
            "Z" => 0,
            _ => return false,
        };
        draws |= op != "M" && op != "Z";
        for _ in 0..count {
            let Some(n) = tokens.next() else { return false };
            if !n.bytes().all(|b| b.is_ascii_digit() || b == b'.')
                || !n.parse::<f32>().is_ok_and(|v| (0.0..=24.0).contains(&v))
            {
                return false;
            }
        }
    }
    draws
}

fn validate_action_references(
    placement: &str,
    actions: &[String],
    declared: &HashSet<&str>,
) -> Result<(), String> {
    if actions.is_empty() {
        return Err(format!("expected at least one {placement} action"));
    }
    let mut selected = HashSet::new();
    for id in actions {
        if !declared.contains(id.as_str()) {
            return Err(format!("unknown {placement} action {id}"));
        }
        if !selected.insert(id.as_str()) {
            return Err(format!("duplicate {placement} action {id}"));
        }
    }
    Ok(())
}
