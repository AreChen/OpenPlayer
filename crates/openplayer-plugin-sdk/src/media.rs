use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ImageFormat {
    #[default]
    Png,
    #[serde(rename = "jpg")]
    Jpeg,
    Webp,
}

impl ImageFormat {
    pub const ALL: [Self; 3] = [Self::Png, Self::Jpeg, Self::Webp];

    pub const fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Webp => "webp",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum RecordingFormat {
    #[default]
    Mkv,
    Mp4,
    Ts,
}

impl RecordingFormat {
    pub const ALL: [Self; 3] = [Self::Mkv, Self::Mp4, Self::Ts];

    pub const fn extension(self) -> &'static str {
        match self {
            Self::Mkv => "mkv",
            Self::Mp4 => "mp4",
            Self::Ts => "ts",
        }
    }
}

/// Automatic follows active video effects. Enhanced never falls back to source.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum CaptureSource {
    #[default]
    Automatic,
    Original,
    Enhanced,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct CaptureSettings {
    pub source: CaptureSource,
    pub subtitles: bool,
    /// None follows the real output cadence. Limits only discard frames.
    pub max_fps: Option<u32>,
}

impl CaptureSettings {
    pub fn validate(&self) -> Result<(), String> {
        if self.max_fps.is_some_and(|fps| !(1..=240).contains(&fps)) {
            return Err("Expected an output frame limit between 1 and 240".into());
        }
        Ok(())
    }
}

impl Default for CaptureSettings {
    fn default() -> Self {
        Self {
            source: CaptureSource::Automatic,
            subtitles: true,
            max_fps: None,
        }
    }
}

/// Video encoding for a saved recording. Original copies the source streams.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum RecordingCodec {
    #[default]
    Original,
    H264,
    Hevc,
}

impl RecordingCodec {
    pub const ALL: [Self; 3] = [Self::Original, Self::H264, Self::Hevc];
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum RecordingAcceleration {
    #[default]
    Automatic,
    Hardware,
    Software,
}

impl RecordingAcceleration {
    pub const ALL: [Self; 3] = [Self::Automatic, Self::Hardware, Self::Software];
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct RecordingEncoding {
    pub codec: RecordingCodec,
    pub acceleration: RecordingAcceleration,
}

/// A typed subtitle style change. Values use mpv's scaled units for text subtitles.
/// OpenPlayer 3.0 applies individual edits and ignores the legacy API 2 `AssOverride` flag.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(tag = "property", rename_all = "camelCase", deny_unknown_fields)]
pub enum SubtitleStyleSetting {
    Font { value: String },
    FontSize { value: f64 },
    Scale { value: f64 },
    LetterSpacing { value: f64 },
    Position { value: f64 },
    TextColor { value: String },
    Outline { value: f64 },
    Shadow { value: f64 },
    Background { value: bool },
    BackgroundColor { value: String },
    BackgroundOpacity { value: f64 },
    BackgroundRadius { value: f64 },
    BackgroundPadding { value: f64 },
    LineSpacing { value: f64 },
    AssOverride { value: bool },
}

impl SubtitleStyleSetting {
    pub fn validate(&self) -> Result<(), String> {
        let (name, value, min, max) = match self {
            Self::Font { value } => {
                if !value.trim().is_empty()
                    && value.len() <= 128
                    && !value.chars().any(char::is_control)
                {
                    return Ok(());
                }
                return Err("expected a non-empty subtitle font name up to 128 bytes".into());
            }
            Self::TextColor { value } | Self::BackgroundColor { value } => {
                if value.strip_prefix('#').is_some_and(|hex| {
                    hex.len() == 6 && hex.bytes().all(|digit| digit.is_ascii_hexdigit())
                }) {
                    return Ok(());
                }
                return Err("subtitle text color must use #RRGGBB".into());
            }
            Self::AssOverride { .. } | Self::Background { .. } => return Ok(()),
            Self::BackgroundOpacity { value } => ("background opacity", *value, 0., 100.),
            Self::BackgroundRadius { value } => ("background radius", *value, 0., 80.),
            Self::BackgroundPadding { value } => ("background padding", *value, 0., 64.),
            Self::LineSpacing { value } => ("line spacing", *value, -80., 80.),
            Self::FontSize { value } => ("font size", *value, 12., 96.),
            Self::Scale { value } => ("scale", *value, 0.25, 4.),
            Self::LetterSpacing { value } => ("letter spacing", *value, -10., 10.),
            Self::Position { value } => ("position", *value, 0., 100.),
            Self::Outline { value } => ("outline", *value, 0., 12.),
            Self::Shadow { value } => ("shadow", *value, 0., 12.),
        };
        if (min..=max).contains(&value) {
            Ok(())
        } else {
            Err(format!("subtitle {name} must be between {min} and {max}"))
        }
    }
}
