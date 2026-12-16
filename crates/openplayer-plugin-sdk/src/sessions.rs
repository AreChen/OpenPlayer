//! API 2.4 session IDs are scoped to one open view. No paths are returned to guests.
use serde::{Deserialize, Serialize};
pub const MAX_VIDEO_SESSIONS: usize = 16;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VideoSession {
    pub id: u32,
    pub state: VideoState,
    pub audible: bool,
    pub position_ms: u64,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate: u64,
    pub buffered_ms: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VideoState {
    #[default]
    Connecting,
    Playing,
    Paused,
    Reconnecting,
    Ended,
    Failed,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
pub enum SessionCommand {
    PickFiles,
    Add {
        urls: Vec<String>,
    },
    Layout {
        columns: u8,
    },
    Configure {
        columns: u8,
        gapless: bool,
        statistics: bool,
        subscribe: bool,
    },
    Focus {
        id: Option<u32>,
    },
    Zoom {
        id: Option<u32>,
    },
    Swap {
        first: u32,
        second: u32,
    },
    Pause {
        id: Option<u32>,
        paused: bool,
    },
    Seek {
        id: Option<u32>,
        milliseconds: u64,
    },
    Retry {
        id: u32,
    },
    Close {
        id: Option<u32>,
    },
    Statistics {
        visible: bool,
    },
    Subscribe {
        enabled: bool,
    },
}

impl SessionCommand {
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::Layout { columns } | Self::Configure { columns, .. } if *columns > 4 => {
                Err("expected 0 (auto) to 4 columns".into())
            }
            Self::Add { urls }
                if urls.is_empty()
                    || urls.len() > MAX_VIDEO_SESSIONS
                    || !urls.iter().all(|url| {
                        url.len() <= 4096
                            && !url.chars().any(|c| c.is_control() || c.is_whitespace())
                            && url.split_once("://").is_some_and(|(scheme, rest)| {
                                matches!(
                                    scheme,
                                    "http" | "https" | "rtsp" | "rtsps" | "rtmp" | "rtmps"
                                ) && !rest.starts_with(['/', '?', '#'])
                                    && !rest.is_empty()
                                    && !rest.contains('\\')
                            })
                    }) =>
            {
                Err("expected 1–16 HTTP(S), RTSP(S) or RTMP(S) streams".into())
            }
            _ => Ok(()),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TranscriptLine {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}
