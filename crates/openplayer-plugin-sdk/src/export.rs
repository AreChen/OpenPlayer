//! Declarative video export. Paths, network credentials, encoder executables
//! and FFmpeg arguments stay in the host.
use crate::RecordingAcceleration;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ExportFormat {
    #[default]
    Mp4,
    Mkv,
    Gif,
    Webp,
}
impl ExportFormat {
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Mp4 => "mp4",
            Self::Mkv => "mkv",
            Self::Gif => "gif",
            Self::Webp => "webp",
        }
    }
    pub const fn animated(self) -> bool {
        matches!(self, Self::Gif | Self::Webp)
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ExportCodec {
    #[default]
    H264,
    Hevc,
    Av1,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum TrackSelection {
    #[default]
    All,
    None,
    /// Zero-based ordinal among tracks of this type.
    Index(u16),
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ExportPriority {
    #[default]
    Playback,
    Balanced,
    Export,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct VideoExport {
    /// Apply the host's active texture providers in an isolated offline session.
    /// Never substitute the original video if they are unavailable.
    pub enhanced: bool,
    pub start_ms: u64,
    /// Omission means the end of the input, never an open-ended live stream.
    pub end_ms: Option<u64>,
    pub format: ExportFormat,
    pub codec: ExportCodec,
    pub acceleration: RecordingAcceleration,
    pub priority: ExportPriority,
    /// Explicit FFmpeg NVENC ordinal. Never silently replaced with another device.
    pub nvenc_device: Option<u8>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<u32>,
    pub quality: u8,
    pub bitrate_kbps: Option<u32>,
    pub audio: TrackSelection,
    pub subtitles: TrackSelection,
    pub burn_subtitle: Option<u16>,
    pub chapters: bool,
    pub loop_count: u16,
    pub max_bytes: Option<u64>,
}

impl Default for VideoExport {
    fn default() -> Self {
        Self {
            enhanced: false,
            start_ms: 0,
            end_ms: None,
            format: ExportFormat::Mp4,
            codec: ExportCodec::H264,
            acceleration: RecordingAcceleration::Automatic,
            priority: ExportPriority::Playback,
            nvenc_device: None,
            width: None,
            height: None,
            fps: None,
            quality: 80,
            bitrate_kbps: None,
            audio: TrackSelection::All,
            subtitles: TrackSelection::All,
            burn_subtitle: None,
            chapters: true,
            loop_count: 0,
            max_bytes: None,
        }
    }
}

impl VideoExport {
    pub fn bounds(&self, duration_ms: u64) -> Result<(u64, u64), String> {
        let end = self.end_ms.unwrap_or(duration_ms);
        let length = end.saturating_sub(self.start_ms);
        if duration_ms == 0 || end > duration_ms || length < 100 {
            return Err("Select at least 100 ms within the current video".into());
        }
        if self.nvenc_device.is_some_and(|id| {
            id > 31
                || self.acceleration == RecordingAcceleration::Software
                || self.format.animated()
        }) || self.fps.is_some_and(|fps| !(1..=240).contains(&fps))
            || [self.width, self.height]
                .into_iter()
                .flatten()
                .any(|n| !(16..=8192).contains(&n))
            || !(1..=100).contains(&self.quality)
            || self
                .bitrate_kbps
                .is_some_and(|rate| !(32..=500_000).contains(&rate))
            || self
                .max_bytes
                .is_some_and(|n| n == 0 || n > i64::MAX as u64)
        {
            return Err("Invalid export settings".into());
        }
        Ok((self.start_ms, end))
    }
}

/// The current non-seekable stream. Requests never carry source or output paths.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(
    tag = "op",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum StreamCacheRequest {
    Acquire,
    Query,
    Release,
    /// Save source packets at keyframe boundaries. Consumes this lease.
    Save {
        start_ms: u64,
        end_ms: u64,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StreamRange {
    pub start_ms: u64,
    pub end_ms: u64,
}

impl StreamRange {
    pub fn covers(self, start: u64, end: u64) -> bool {
        self.start_ms <= start
            && self.end_ms >= end
            && (100..=30000).contains(&end.saturating_sub(start))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn whole_video_and_invalid_intervals() {
        let mut spec: VideoExport = serde_json::from_str("{}").unwrap();
        assert_eq!(spec.bounds(8500), Ok((0, 8500)));
        assert!(spec.bounds(0).is_err());
        spec.start_ms = u64::MAX;
        assert!(spec.bounds(8500).is_err());
        spec.start_ms = 2000;
        spec.end_ms = Some(2099);
        assert!(spec.bounds(8500).is_err());
        spec.end_ms = Some(2150);
        assert_eq!(spec.bounds(8500), Ok((2000, 2150)));
        spec.fps = Some(0);
        assert!(spec.bounds(8500).is_err());
        assert!(serde_json::from_str::<VideoExport>(r#"{"url":"file:///disk"}"#).is_err());
        assert!(serde_json::from_str::<VideoExport>(r#"{"args":["-i"]}"#).is_err());
    }
}
