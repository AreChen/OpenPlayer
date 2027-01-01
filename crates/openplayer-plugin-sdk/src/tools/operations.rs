//! A reserved, versioned API 3 provider binds an arbitrary package-local tool
//! to one host implementation. A declaration does not grant access.
use crate::{
    CapabilityProvider, HostAction, NativePanel, Permission as P, PluginManifest,
    SubtitleStyleSetting, ToolDeclaration, tool_schema::Schema,
};
use serde_json::{Value, json};

pub(super) const PREFIX: &str = "openplayer.host.";

macro_rules! operations {
    ($($variant:ident => $name:literal [$($permission:ident),+]),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum HostOperation { $($variant),+ }

        impl HostOperation {
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            pub const fn capability(self) -> &'static str {
                match self { $(Self::$variant => concat!("openplayer.host.", $name)),+ }
            }

            /// The tool and the package must also declare its action's permission.
            pub const fn permissions(self) -> &'static [P] {
                match self { $(Self::$variant => &[$(P::$permission),+]),+ }
            }
        }
    }
}

operations! {
    SubtitleScale => "typography.scale" [SubtitleStyle],
    Screenshot => "capture.screenshot" [Capture],
    StartRecording => "capture.start" [Capture],
    StopRecording => "capture.stop" [Capture],
    ExportSegment => "segment.export" [NativeView, PlaybackRead, Export],
    ExportQueue => "segment.queue" [NativeView, PlaybackRead, Export],
    ChannelSearch => "iptv.search" [NativeView, Network, Storage],
    ChannelSearchMany => "iptv.search-many" [NativeView, Network, Storage],
    OpenStream => "stream.open" [OpenStream],
    OpenWall => "wall.open" [NativeView, VideoSessions, OpenStream],
    FocusWall => "wall.focus" [NativeView, VideoSessions],
    Recognize => "subtitles.recognize" [Service, PlaybackRead, MediaInfo, AudioRead, SubtitleWrite],
    Translate => "subtitles.translate" [Service, Network, SubtitleRead, SubtitleWrite],
    ReadSegments => "subtitles.segments" [Service, SubtitleRead],
    ExportSubtitles => "subtitles.export" [Service, Export, SubtitleRead],
}

fn object(properties: Value, required: &[&str]) -> Value {
    json!({"type":"object","properties":properties,"required":required,"additionalProperties":false})
}

fn streams(count: usize) -> Value {
    json!({"type":"array","items":{"type":"string","maxLength":4096},"maxItems":count})
}

impl HostOperation {
    pub const VERSION: &'static str = "1.0.0";

    pub fn from_capability(name: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|op| op.capability() == name)
    }

    /// Create the explicit binding. The tool ID need not match the operation.
    pub fn provider(self, tool: impl Into<String>) -> CapabilityProvider {
        CapabilityProvider {
            capability: self.capability().into(),
            version: Self::VERSION.into(),
            tool: tool.into(),
        }
    }

    /// Platform and installed-runtime availability are checked separately by
    /// the host. For example, an enhanced source needs a running effect.
    pub fn accepts(self, action: &HostAction, permissions: &[P]) -> bool {
        if !permissions.contains(&action.permission())
            || !self.permissions().iter().all(|p| permissions.contains(p))
        {
            return false;
        }
        use HostAction::*;
        match self {
            Self::SubtitleScale => matches!(
                action,
                OpenPanel {
                    panel: NativePanel::SubtitleStyle
                }
            ),
            Self::Screenshot => matches!(
                action,
                CaptureScreenshot
                    | OpenPanel {
                        panel: NativePanel::Capture
                    }
            ),
            Self::StartRecording => matches!(
                action,
                OpenPanel {
                    panel: NativePanel::Capture
                }
            ),
            Self::StopRecording => matches!(
                action,
                StopRecording {}
                    | OpenPanel {
                        panel: NativePanel::Capture
                    }
            ),
            Self::OpenStream => matches!(action, OpenStreamDialog | OpenView { .. }),
            Self::Recognize | Self::Translate | Self::ReadSegments | Self::ExportSubtitles => {
                matches!(action, OpenService { .. })
            }
            Self::ChannelSearch
            | Self::ChannelSearchMany
            | Self::OpenWall
            | Self::FocusWall
            | Self::ExportSegment
            | Self::ExportQueue => matches!(action, OpenView { .. }),
        }
    }

    pub fn input_schema(self) -> Value {
        use HostOperation::*;
        let integer = json!({"type":"integer"});
        let boolean = json!({"type":"boolean"});
        let channel = json!({"type":"string","maxLength":256});
        match self {
            SubtitleScale => object(json!({"scale":{"type":"number"}}), &["scale"]),
            Screenshot | StartRecording => {
                let mut fields = json!({
                    "source":{"type":"string","enum":["automatic","original","enhanced"]},
                    "subtitles":boolean
                });
                if self == StartRecording {
                    fields["maxFps"] = integer;
                }
                object(fields, &[])
            }
            ChannelSearch => object(json!({"query":channel,"limit":integer}), &["query"]),
            ChannelSearchMany => object(
                json!({"queries":{"type":"array","items":channel,"maxItems":16}}),
                &["queries"],
            ),
            OpenStream => object(json!({"url":{"type":"string","maxLength":4096}}), &["url"]),
            OpenWall => object(
                json!({"streams":streams(16),"audioIndex":integer}),
                &["streams", "audioIndex"],
            ),
            FocusWall => object(json!({"audioIndex":integer}), &["audioIndex"]),
            Translate => object(
                json!({"language":{"type":"string","maxLength":64}}),
                &["language"],
            ),
            ExportQueue => object(
                json!({"jobId":integer,
                    "action":{"type":"string","enum":["pause","resume","cancel","retry","first"]}
                }),
                &["jobId"],
            ),
            ExportSegment => object(
                json!({
                    "enhanced":boolean, "startMs":integer, "endMs":integer,
                    "format":{"type":"string","enum":["mp4","mkv","gif","webp"]},
                    "codec":{"type":"string","enum":["h264","hevc","av1"]},
                    "acceleration":{"type":"string","enum":["automatic","hardware","software"]},
                    "audio":{"type":"string","enum":["all","none"]},
                    "subtitles":{"type":"string","enum":["all","none"]},
                    "width":integer,"height":integer,"fps":integer,"quality":integer,
                    "bitrateKbps":integer,"loopCount":integer,"maxBytes":integer,
                    "burnSubtitle":integer,"chapters":boolean,"nvencDevice":integer,
                    "priority":{"type":"string","enum":["playback","balanced","export"]}
                }),
                &[],
            ),
            StopRecording | Recognize | ReadSegments | ExportSubtitles => object(json!({}), &[]),
        }
    }

    pub fn output_schema(self) -> Value {
        use HostOperation::*;
        let integer = json!({"type":"integer"});
        match self {
            ChannelSearch | ChannelSearchMany => object(
                json!({"streams":streams(if self == ChannelSearch {64} else {16})}),
                &["streams"],
            ),
            ExportQueue => object(
                json!({
                    "jobId":integer,"progress":integer,
                    "state":{"type":"string","enum":["waiting","held","running","paused","cancelling","cancelled","failed","saved"]}
                }),
                &["jobId", "state", "progress"],
            ),
            ExportSegment => object(
                json!({"ok":{"type":"boolean"},"jobId":integer}),
                &["ok", "jobId"],
            ),
            ReadSegments => {
                let cue = object(
                    json!({"startMs":integer,"endMs":integer,
                    "text":{"type":"string","maxLength":4096}}),
                    &["startMs", "endMs", "text"],
                );
                object(
                    json!({"segments":{"type":"array","items":cue,"maxItems":512}}),
                    &["segments"],
                )
            }
            _ => object(json!({"ok":{"type":"boolean"}}), &["ok"]),
        }
    }

    /// Reject ambiguous or invalid parameters before running any package
    /// code. The host also checks dynamic limits (duration, active wall, etc.).
    pub fn validate_input(self, input: &Value) -> Result<(), String> {
        Schema::parse(&self.input_schema())?.validate(input)?;
        match self {
            Self::ExportSegment => {
                let spec: crate::VideoExport = serde_json::from_value(input.clone())
                    .map_err(|_| "invalid export parameters")?;
                // The host checks again against the duration of the actual source.
                spec.bounds(u64::MAX).map(|_| ())
            }
            Self::ExportQueue if !matches!(input["jobId"].as_u64(), Some(1..)) => {
                Err("invalid export job".into())
            }
            Self::ChannelSearch
                if input["query"].as_str().is_none_or(|q| q.trim().is_empty())
                    || input
                        .get("limit")
                        .is_some_and(|v| !matches!(v.as_u64(), Some(1..=64))) =>
            {
                Err("invalid channel search".into())
            }
            Self::ChannelSearchMany
                if input["queries"].as_array().is_none_or(|q| {
                    q.is_empty()
                        || q.iter()
                            .any(|v| v.as_str().is_none_or(|q| q.trim().is_empty()))
                }) =>
            {
                Err("invalid channel names".into())
            }
            Self::Translate
                if input["language"].as_str().is_none_or(|v| {
                    v.trim().is_empty() || v.len() > 64 || v.chars().any(char::is_control)
                }) =>
            {
                Err("invalid translation language".into())
            }
            Self::SubtitleScale => SubtitleStyleSetting::Scale {
                value: input["scale"].as_f64().ok_or("missing scale")?,
            }
            .validate(),
            Self::StartRecording
                if input
                    .get("maxFps")
                    .is_some_and(|v| !matches!(v.as_u64(), Some(1..=240))) =>
            {
                Err("invalid recording frame limit".into())
            }
            Self::OpenWall | Self::FocusWall => {
                let count = input["streams"]
                    .as_array()
                    .map_or(crate::MAX_VIDEO_SESSIONS, Vec::len);
                if count > crate::MAX_VIDEO_SESSIONS
                    || !input["audioIndex"]
                        .as_u64()
                        .is_some_and(|n| n < count as u64)
                {
                    return Err("invalid wall layout".into());
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// Check the binding against a tool already validated with its package.
    pub fn validate_declaration(
        self,
        manifest: &PluginManifest,
        tool: &ToolDeclaration,
    ) -> Result<(), String> {
        let action = manifest
            .actions
            .iter()
            .find(|a| a.id == tool.action)
            .ok_or("missing operation action")?;
        if !self.accepts(&action.command, &tool.permissions)
            || !tool.permissions.iter().all(|p| manifest.permissions.contains(p))
            // The running subtitle service also needs access to the playback
            // clock, but the translation tool receives only subtitle text.
            || self == Self::Translate && !manifest.permissions.contains(&P::PlaybackRead)
        {
            return Err("host operation needs a matching action and declared permissions".into());
        }
        // A tool can omit optional arguments, but cannot add a path or replace a type.
        let mut input = self.input_schema();
        let properties = &tool.input_schema["properties"];
        if let Some(all) = input["properties"].as_object_mut() {
            all.retain(|key, _| properties.get(key).is_some());
        }
        if input["required"] == json!([])
            && tool.input_schema.get("required").is_none()
            && let Some(schema) = input.as_object_mut()
        {
            schema.remove("required");
        }
        if input != tool.input_schema || self.output_schema() != tool.output_schema {
            return Err("incompatible host operation schema".into());
        }
        for example in &tool.examples {
            self.validate_input(&example.input)?;
        }
        Ok(())
    }
}

impl PluginManifest {
    /// Read a validated manifest's explicit operation. Authorization is always
    /// the host's responsibility and is bound to the installed package digest.
    pub fn host_operation(&self, tool: &str) -> Option<HostOperation> {
        self.provides
            .iter()
            .filter(|p| p.tool == tool && p.version == HostOperation::VERSION)
            .find_map(|p| HostOperation::from_capability(&p.capability))
    }
}
