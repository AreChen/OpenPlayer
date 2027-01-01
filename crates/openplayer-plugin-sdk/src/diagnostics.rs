//! Path-free, read-only per-window playback observations. Every field with an
//! unknown result is null. All rates describe the measured stage, not the display.
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackDiagnostics {
    pub media_generation: u64,
    pub sampling: bool,
    /// Age of the last accepted measurement in milliseconds.
    pub age_ms: Option<u64>,
    pub decoder: Option<String>,
    pub renderer: Option<String>,
    pub source_fps: Option<f64>,
    pub video_bitrate_bps: Option<u64>,
    pub audio_bitrate_bps: Option<u64>,
    pub dropped_frames: Option<u64>,
    pub decoder_dropped_frames: Option<u64>,
    pub submissions: Option<SubmissionDiagnostics>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubmissionDiagnostics {
    pub intervals: u32,
    pub span_ms: f64,
    pub fps: f64,
    pub p95_ms: f64,
    pub p99_ms: f64,
    /// Counters since this window began continuous observation of the current
    /// timeline. They are independent of the sliding frame-interval window.
    pub handoffs: u64,
    pub generated: Option<u64>,
    pub repeats: Option<u64>,
    pub overwritten: Option<u64>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Permission, ViewCommand, ViewEvent, ViewRequest, ViewResponse};
    #[test]
    fn permission_and_click_both_required() {
        let click = ViewRequest {
            event: ViewEvent::Click {
                id: "measure".into(),
            },
            ..Default::default()
        };
        let response = ViewResponse {
            command: Some(ViewCommand::ReadDiagnostics {}),
            ..Default::default()
        };
        let grants = [Permission::NativeView, Permission::PlaybackRead];
        assert!(response.validate(&click, &grants).is_ok());
        assert!(response.validate(&click, &grants[..1]).is_err());
        assert!(response.validate(&click, &grants[1..]).is_err());
        assert!(response.validate(&ViewRequest::default(), &grants).is_err());
        let ended = ViewRequest {
            event: ViewEvent::Completed { text: "{}".into() },
            ..Default::default()
        };
        assert!(response.validate(&ended, &grants).is_err());
        assert!(
            serde_json::from_str::<ViewCommand>(r#"{"type":"readDiagnostics","path":"other"}"#)
                .is_err()
        );
        let wire = serde_json::to_value(PlaybackDiagnostics::default()).unwrap();
        assert!(wire["submissions"].is_null());
        assert!(wire["ageMs"].is_null());
        assert!(wire.get("path").is_none());
    }
}
