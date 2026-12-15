//! API 2 service protocol. JSON lines on private standard streams. Never log a request.
use serde::{Deserialize, Serialize};
use std::io::{self, BufRead, Read, Write};

pub const MAX_REQUEST: usize = 2 * 1024 * 1024;
pub const MAX_RESPONSE: usize = 128 * 1024;
pub const PROTOCOL: u32 = 1;
pub const PRESENTATION: &str = "presentationV1";

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Presentation {
    pub text: String,
    pub translation: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Cue {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    #[serde(default)]
    pub translation: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub presentation: Option<Presentation>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MediaInfo {
    pub duration_ms: u64,
    pub width: u32,
    pub height: u32,
    pub audio_track: i64,
    pub subtitle_track: i64,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Request {
    pub protocol: u32,
    pub id: u64,
    pub action: String,
    pub position_ms: u64,
    pub media: Option<MediaInfo>,
    #[serde(default)]
    pub cues: Vec<Cue>,
    /// Little-endian mono 16 kHz PCM, signed 16 bit. Encoded as hexadecimal.
    pub pcm: Option<String>,
    #[serde(default)]
    pub options: std::collections::BTreeMap<String, String>,
    pub credential: Option<String>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Reply {
    pub id: u64,
    #[serde(default)]
    pub cues: Vec<Cue>,
    pub message: Option<String>,
    pub error: Option<String>,
}

/// Optional cue snapshots precede the usual final reply only when requested.
/// Every snapshot replaces the cue at its start time.
pub const STREAM_CUES: &str = "streamCues";
pub const MAX_PROGRESS: usize = 512;
#[derive(Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Frame {
    Progress { id: u64, progress: Cue },
    Complete(Reply),
}
pub fn receive<T: serde::de::DeserializeOwned>(
    reader: &mut impl BufRead,
    limit: usize,
) -> io::Result<Option<T>> {
    let mut line = Vec::new();
    if reader.take(limit as u64 + 1).read_until(b'\n', &mut line)? == 0 {
        return Ok(None);
    }
    if line.len() > limit || !line.ends_with(b"\n") {
        return Err(io::Error::other("invalid service frame length"));
    }
    serde_json::from_slice(&line)
        .map(Some)
        .map_err(|_| io::Error::other("invalid service frame"))
}

pub fn send(writer: &mut impl Write, value: &impl Serialize, limit: usize) -> io::Result<()> {
    let line = serde_json::to_vec(value)?;
    if line.len() >= limit {
        return Err(io::Error::other("service frame too large"));
    }
    writer.write_all(&line)?;
    writer.write_all(b"\n")?;
    writer.flush()
}

/// The host owns cancellation and closes the worker when stopping a session.
pub fn serve(mut handler: impl FnMut(Request) -> Result<Reply, String>) -> io::Result<()> {
    serve_streaming(|r, _| handler(r))
}

/// The emitter is synchronous, bounded and a no-op on older hosts.
/// Return a normal final reply for compatibility and completion.
pub fn serve_streaming(
    mut handler: impl FnMut(Request, &mut dyn FnMut(Cue) -> io::Result<()>) -> Result<Reply, String>,
) -> io::Result<()> {
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    while let Some(req) = receive::<Request>(&mut input, MAX_REQUEST)? {
        if req.protocol != PROTOCOL {
            return Err(io::Error::other("unsupported service protocol"));
        }
        let id = req.id;
        let streaming = req.options.get(STREAM_CUES).is_some_and(|v| v == "1");
        let mut remaining = MAX_PROGRESS;
        let mut emit = |progress: Cue| {
            if !streaming || remaining == 0 {
                return Ok(());
            }
            remaining -= 1;
            send(&mut output, &Frame::Progress { id, progress }, MAX_RESPONSE)
        };
        let mut response = handler(req, &mut emit).unwrap_or_else(|e| Reply {
            error: Some(e),
            ..Reply::default()
        });
        response.id = id;
        send(&mut output, &response, MAX_RESPONSE)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn frames_keep_legacy_replies_unambiguous() {
        let raw = serde_json::to_vec(&Reply {
            id: 7,
            ..Default::default()
        })
        .unwrap();
        assert!(matches!(
            serde_json::from_slice::<Frame>(&raw),
            Ok(Frame::Complete(Reply { id: 7, .. }))
        ));
        let raw = serde_json::to_vec(&Frame::Progress {
            id: 7,
            progress: Cue::default(),
        })
        .unwrap();
        assert!(matches!(
            serde_json::from_slice::<Frame>(&raw),
            Ok(Frame::Progress { id: 7, .. })
        ));
        assert!(serde_json::from_slice::<Reply>(&raw).is_err());
    }
    #[test]
    fn reject_incomplete_or_oversized_frames() {
        for bytes in [b"{}".as_slice(), b"{} \n"] {
            assert!(receive::<serde_json::Value>(&mut &*bytes, 3).is_err());
        }
        assert!(
            receive::<serde_json::Value>(&mut &b"{}\n"[..], 3)
                .unwrap()
                .is_some()
        );
    }
}
