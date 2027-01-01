//! Frozen aliases for published API 3 packages that predate explicit host
//! operations. Never add a new package here. Gradually retire aliases as the
//! packages migrate. IDs identify a wire format, never a permission.
use openplayer_plugin_sdk::{API_VERSION_3, HostOperation, PluginManifest, ToolDeclaration};
use semver::Version;
use serde_json::json;

#[cfg(test)]
mod tests;

pub(super) fn lookup(
    manifest: &PluginManifest,
    tool: &ToolDeclaration,
) -> Result<Option<HostOperation>, String> {
    if manifest.api_version != API_VERSION_3
        || manifest
            .minimum_host_version
            .as_deref()
            .and_then(|v| Version::parse(v).ok())
            .is_none_or(|v| v >= Version::new(4, 4, 0))
    {
        return Ok(None);
    }
    use HostOperation::*;
    let (op, action) = match (manifest.id.as_str(), tool.id.as_str()) {
        ("dev.openplayer.subtitle.typography", "scale") => (SubtitleScale, "open-typography"),
        ("dev.openplayer.capture.tools", "screenshot") => (Screenshot, "save-screenshot"),
        ("dev.openplayer.capture.tools", "start") => (StartRecording, "open-capture"),
        ("dev.openplayer.capture.tools", "stop") => (StopRecording, "open-capture"),
        ("dev.openplayer.iptv", "search") => (ChannelSearch, "open"),
        ("dev.openplayer.iptv", "search-many") => (ChannelSearchMany, "open"),
        ("dev.openplayer.iptv", "open") => (OpenStream, "open"),
        ("dev.openplayer.network.stream", "open") => (OpenStream, "open-stream"),
        ("dev.openplayer.multi.stream.wall", "open") => (OpenWall, "open"),
        ("dev.openplayer.multi.stream.wall", "focus") => (FocusWall, "open"),
        ("dev.openplayer.segment.export", "export") => (ExportSegment, "open"),
        ("dev.openplayer.segment.export", "queue") => (ExportQueue, "open"),
        ("dev.openplayer.ai.subtitles", "recognize") => (Recognize, "open"),
        ("dev.openplayer.ai.subtitles", "translate") => (Translate, "open"),
        ("dev.openplayer.ai.subtitles", "segments") => (ReadSegments, "open"),
        ("dev.openplayer.ai.subtitles", "export") => (ExportSubtitles, "open"),
        _ => return Ok(None),
    };
    let old = if op == OpenStream && action == "open" {
        "iptv.open"
    } else {
        op.capability()
            .strip_prefix("openplayer.host.")
            .ok_or("invalid operation")?
    };
    if tool.action != action
        || !manifest.provides.iter().any(|p| {
            p.capability == old && p.tool == tool.id && p.version == HostOperation::VERSION
        })
    {
        return Err("legacy tool lacks its versioned operation declaration".into());
    }
    // A 3.0 export was synchronous. Preserve its original closed contract,
    // then validate against the same action and grants as the queue version.
    if op == ExportSegment
        && tool.output_schema == Screenshot.output_schema()
        && tool.input_schema
            == json!({"type":"object", "properties":{
            "startMs":{"type":"integer"}, "endMs":{"type":"integer"}},
            "required":["startMs","endMs"],"additionalProperties":false})
    {
        let mut adapter = tool.clone();
        adapter.output_schema = op.output_schema();
        adapter.input_schema = op.input_schema();
        op.validate_declaration(manifest, &adapter)?;
    } else {
        op.validate_declaration(manifest, tool)?;
    }
    Ok(Some(op))
}
