use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::API_VERSION;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LocalizedText {
    pub en: String,
    pub zh_cn: String,
}

impl LocalizedText {
    pub fn new(en: impl Into<String>, zh_cn: impl Into<String>) -> Self {
        Self {
            en: en.into(),
            zh_cn: zh_cn.into(),
        }
    }

    pub fn get(&self, is_chinese: bool) -> &str {
        if is_chinese { &self.zh_cn } else { &self.en }
    }

    fn valid(&self) -> bool {
        [&self.en, &self.zh_cn]
            .into_iter()
            .all(|s| !s.trim().is_empty() && s.len() <= 256 && !s.chars().any(char::is_control))
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum Permission {
    OpenStream,
    Capture,
    SubtitleStyle,
    FrameGeneration,
    NeuralRendering,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum HostAction {
    OpenStreamDialog,
    CaptureScreenshot,
    SetSubtitleScale {
        scale: f64,
    },
    /// Open the player's frame generation settings.
    OpenFrameGeneration {},
    /// Open the player's neural rendering settings.
    OpenNeuralRendering {},
}

impl HostAction {
    pub fn permission(self) -> Permission {
        match self {
            Self::OpenStreamDialog => Permission::OpenStream,
            Self::CaptureScreenshot => Permission::Capture,
            Self::SetSubtitleScale { .. } => Permission::SubtitleStyle,
            Self::OpenFrameGeneration {} => Permission::FrameGeneration,
            Self::OpenNeuralRendering {} => Permission::NeuralRendering,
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
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum PlaybackControlIcon {
    #[default]
    Plugin,
    Frames,
    Sparkles,
    Subtitles,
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

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PluginManifest {
    pub api_version: u32,
    pub id: String,
    pub version: String,
    pub name: LocalizedText,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<Runtime>,
    pub permissions: Vec<Permission>,
    pub actions: Vec<Action>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playback_control: Option<PlaybackControl>,
}

fn identifier(text: &str) -> bool {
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
    pub fn validate(&self) -> Result<(), String> {
        if self.api_version != API_VERSION {
            return Err(format!("unsupported plugin API {}", self.api_version));
        }
        if !identifier(&self.id) || !self.id.contains('.') {
            return Err("expected a dotted lowercase plugin ID".into());
        }
        semver::Version::parse(&self.version).map_err(|err| err.to_string())?;
        if !self.name.valid() || !(1..=32).contains(&self.actions.len()) {
            return Err("expected a localized plugin name and 1–32 actions".into());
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
            if let HostAction::SetSubtitleScale { scale } = action.command
                && !(0.25..=4.0).contains(&scale)
            {
                return Err("subtitle scale must be between 0.25 and 4".into());
            }
        }
        if let Some(control) = &self.playback_control {
            if control.actions.is_empty() {
                return Err("expected at least one playback control action".into());
            }
            let mut selected = HashSet::new();
            for id in &control.actions {
                if !ids.contains(id.as_str()) {
                    return Err(format!("unknown playback control action {id}"));
                }
                if !selected.insert(id.as_str()) {
                    return Err(format!("duplicate playback control action {id}"));
                }
            }
        }
        Ok(())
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
