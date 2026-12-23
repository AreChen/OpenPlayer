//! SDK 2.1 native views. Each event runs in a fresh instance without imports.
use crate::Control;
use crate::{Permission, PlaybackContext, RecordingFormat};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum PlaybackEvent {
    Loaded,
    Play,
    Pause,
    Seek,
    TracksChanged,
    Ended,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Placement {
    #[default]
    Panel,
    Sidebar,
    QuickPanel,
    Overlay,
    Window,
    /// Main player content area, switchable to a playback sidebar.
    Workspace,
    /// SDK 3.4 host-managed export profile with a guest-provided range.
    VideoExport,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct View {
    pub minimum_host_version: String,
    #[serde(default)]
    pub placement: Placement,
    #[serde(default)]
    pub events: Vec<PlaybackEvent>,
}

impl View {
    pub(crate) fn validate(&self, permissions: &[Permission]) -> Result<(), String> {
        let version =
            semver::Version::parse(&self.minimum_host_version).map_err(|e| e.to_string())?;
        if version < semver::Version::new(2, 1, 0) || version.major > 3 {
            return Err("native views require a 2.x or 3.x host from 2.1.0".into());
        }
        if self.placement == Placement::VideoExport
            && (version < semver::Version::new(3, 4, 0)
                || !permissions.contains(&Permission::Export)
                || !permissions.contains(&Permission::PlaybackRead))
        {
            return Err("videoExport requires host 3.4, playbackRead and export".into());
        }
        if self.placement == Placement::Workspace && version < semver::Version::new(3, 1, 0) {
            return Err("workspace views require host 3.1".into());
        }
        if matches!(
            self.placement,
            Placement::QuickPanel | Placement::Overlay | Placement::Window
        ) && version < semver::Version::new(2, 2, 0)
        {
            return Err("quick panels, overlays and windows require host 2.2".into());
        }
        if permissions
            .iter()
            .any(|p| matches!(p, Permission::VideoSessions | Permission::PlaybackSeek))
            && version < semver::Version::new(2, 4, 0)
        {
            return Err("sessions and seek require host 2.4".into());
        }
        if permissions.contains(&Permission::VideoSessions) && self.placement != Placement::Sidebar
        {
            return Err("video sessions require a sidebar".into());
        }
        if !self.events.is_empty() && !permissions.contains(&Permission::PlaybackRead) {
            return Err("playback events require playbackRead".into());
        }
        if self.events.iter().collect::<HashSet<_>>().len() != self.events.len() {
            return Err("duplicate event".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum ViewEvent {
    #[default]
    Open,
    Tool {
        request: crate::ToolRequest,
    },
    BrowserOpen {
        path: String,
        folder: bool,
    },
    Click {
        id: String,
    },
    Playback {
        event: PlaybackEvent,
    },
    Completed {
        text: String,
    },
    Sessions {
        sessions: Vec<crate::VideoSession>,
    },
    Failed,
    Cancelled,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ViewRequest {
    pub action: String,
    pub chinese: bool,
    pub event: ViewEvent,
    pub playback: Option<PlaybackContext>,
    pub fields: BTreeMap<String, String>,
    /// Ephemeral. Returned by the last call to this view.
    pub state: String,
    /// Most recent allowed save for this plugin.
    pub preference: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum Component {
    /// A responsive set of labeled actions with native theme icons.
    Choices {
        title: String,
        description: String,
        items: Vec<ActionChoice>,
    },
    Spotlight {
        item: crate::PageItem,
        summary: String,
        action: String,
    },
    Shelf {
        id: String,
        title: String,
        landscape: bool,
        items: Vec<crate::PageItem>,
    },
    Page {
        page: crate::NativePage,
    },
    /// Each pair is a click ID and its localized label.
    Tabs {
        items: Vec<(String, String)>,
        active: usize,
    },
    TextBlock {
        id: String,
        text: String,
    },
    /// Local labels are resolved only by the host. The guest receives the ID.
    SessionRow {
        id: String,
        session: u32,
        detail: String,
    },
    Control(Control),
    Label {
        text: String,
    },
    Input {
        id: String,
        label: String,
        value: String,
    },
    Button {
        id: String,
        label: String,
        #[serde(default)]
        primary: bool,
    },
    Row {
        id: String,
        label: String,
        detail: String,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum ClipboardContent {
    Text {
        text: String,
    },
    Png {
        base64: String,
    },
    /// IDs of this plugin's completed exports in this session.
    Files {
        export_ids: Vec<u64>,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum ViewCommand {
    StreamCache {
        request: crate::StreamCacheRequest,
    },
    WriteClipboard {
        content: ClipboardContent,
    },
    /// API 3, host 3.2+. A click can invoke a declared, local Wasm capability.
    /// Success delivers the validated JSON output in `ViewEvent::Completed.text`.
    CallCapability {
        request: crate::CapabilityRequest,
    },
    Catalog {
        request: Box<crate::CatalogRequest>,
    },
    ListMedia {
        folder: String,
        offset: u32,
        limit: u16,
    },
    PlayMedia {
        id: String,
    },
    /// Fetch only the URL in an existing input, on an explicit user gesture.
    FetchText {
        field: String,
    },
    PlayStream {
        url: String,
    },
    Sessions {
        command: crate::SessionCommand,
    },
    Seek {
        milliseconds: u64,
    },
    Transcript,
    ExportVideo {
        options: crate::VideoExport,
    },
    Export {
        start_ms: u64,
        end_ms: u64,
        format: RecordingFormat,
    },
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ViewResponse {
    pub state: String,
    pub components: Vec<Component>,
    pub save: Option<String>,
    pub command: Option<ViewCommand>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<crate::ToolResult>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ActionChoice {
    pub id: String,
    pub title: String,
    pub description: String,
    pub icon: String,
}

impl ViewResponse {
    pub fn label(&mut self, text: impl Into<String>) {
        self.components.push(Component::Label { text: text.into() });
    }
    pub fn button(&mut self, id: &str, label: impl Into<String>, primary: bool) {
        self.components.push(Component::Button {
            id: id.into(),
            label: label.into(),
            primary,
        });
    }
    pub fn input(&mut self, id: &str, label: &str, value: impl Into<String>) {
        self.components.push(Component::Input {
            id: id.into(),
            label: label.into(),
            value: value.into(),
        });
    }

    pub fn validate(
        &self,
        request: &ViewRequest,
        permissions: &[Permission],
    ) -> Result<(), String> {
        let require = |p| {
            if permissions.contains(&p) {
                Ok(())
            } else {
                Err(format!("missing {p:?} permission"))
            }
        };
        if self.components.len() > 128 || self.state.len() > 512 * 1024 {
            return Err("view too large".into());
        }
        let mut ids = HashSet::new();
        let valid = |s: &str| s.len() <= 512 && !s.chars().any(char::is_control);
        let mut inputs = 0;
        let mut has_tabs = false;
        let mut has_page = false;
        for component in &self.components {
            let (id, label) = match component {
                Component::Spotlight {
                    item,
                    summary,
                    action,
                } => {
                    require(Permission::NativeView)?;
                    if !crate::manifest::identifier(&item.id)
                        || !ids.insert(&item.id)
                        || !valid(&item.title)
                        || !valid(&item.detail)
                        || !valid(action)
                        || summary.len() > 2048
                        || summary.chars().any(char::is_control)
                        || item
                            .image
                            .as_deref()
                            .is_some_and(|i| !crate::manifest::identifier(i))
                        || item
                            .play
                            .as_deref()
                            .is_some_and(|i| !crate::manifest::identifier(i))
                        || item
                            .page
                            .as_deref()
                            .is_some_and(|i| !crate::manifest::identifier(i))
                    {
                        return Err("invalid spotlight".into());
                    }
                    continue;
                }
                Component::Shelf {
                    id, title, items, ..
                } => {
                    require(Permission::NativeView)?;
                    if items.len() > 24
                        || items.iter().any(|item| {
                            !crate::manifest::identifier(&item.id)
                                || !ids.insert(&item.id)
                                || !valid(&item.title)
                                || !valid(&item.detail)
                                || item.progress > 100
                                || !valid(&item.badge)
                                || [&item.image, &item.page, &item.play]
                                    .into_iter()
                                    .any(|key| {
                                        key.as_deref()
                                            .is_some_and(|v| !crate::manifest::identifier(v))
                                    })
                        })
                    {
                        return Err("invalid shelf".into());
                    }
                    (id, title)
                }
                Component::Page { page } => {
                    require(Permission::NativeView)?;
                    page.validate_component()?;
                    if std::mem::replace(&mut has_page, true)
                        || page.items.iter().any(|item| !ids.insert(&item.id))
                    {
                        return Err("duplicate page or page item ID".into());
                    }
                    continue;
                }
                Component::Choices {
                    title,
                    description,
                    items,
                } => {
                    require(Permission::NativeView)?;
                    if !valid(title)
                        || !valid(description)
                        || !(1..=12).contains(&items.len())
                        || items.iter().any(|item| {
                            !crate::manifest::identifier(&item.id)
                                || !ids.insert(&item.id)
                                || item.title.trim().is_empty()
                                || !valid(&item.title)
                                || !valid(&item.description)
                                || !matches!(
                                    item.icon.as_str(),
                                    "folder"
                                        | "drive"
                                        | "tv"
                                        | "stream"
                                        | "frames"
                                        | "play"
                                        | "settings"
                                        | "category"
                                        | "bookmark"
                                        | "search"
                                        | "home"
                                        | "plugin"
                                )
                        })
                    {
                        return Err("invalid choices".into());
                    }
                    continue;
                }
                Component::Tabs { items, active } => {
                    if std::mem::replace(&mut has_tabs, true)
                        || !(2..=5).contains(&items.len())
                        || *active >= items.len()
                        || items.iter().any(|(id, label)| {
                            !crate::manifest::identifier(id)
                                || !ids.insert(id)
                                || !valid(label)
                                || label.trim().is_empty()
                                || label.chars().count() > 32
                        })
                    {
                        return Err("invalid tabs".into());
                    }
                    continue;
                }
                Component::TextBlock { id, text }
                    if !text.trim().is_empty()
                        && text.len() <= 16384
                        && !text
                            .chars()
                            .any(|c| c.is_control() && c != '\n' && c != '\t') =>
                {
                    if !crate::manifest::identifier(id) || !ids.insert(id) {
                        return Err("invalid text block".into());
                    }
                    continue;
                }
                Component::Control(control) if control.valid() => (&control.id, &control.label),
                Component::Label { text } if valid(text) => continue,
                Component::Button { id, label, .. } => (id, label),
                Component::Row { id, label, detail } if valid(detail) => (id, label),
                Component::SessionRow {
                    id,
                    session,
                    detail,
                } if *session > 0 => {
                    require(Permission::VideoSessions)?;
                    (id, detail)
                }
                Component::Input { id, label, value }
                    if value.len() <= 4096 && !value.chars().any(char::is_control) =>
                {
                    inputs += 1;
                    (id, label)
                }
                _ => return Err("invalid view content".into()),
            };
            if inputs > 8
                || !crate::manifest::identifier(id)
                || !ids.insert(id)
                || !valid(label)
                || label.trim().is_empty()
            {
                return Err("invalid or duplicate control".into());
            }
        }
        let initial_layout = matches!(request.event, ViewEvent::Open)
            && matches!(
                self.command,
                Some(ViewCommand::Sessions {
                    command: crate::SessionCommand::Layout { .. }
                        | crate::SessionCommand::Configure { .. }
                })
            );
        let tool = matches!(request.event, ViewEvent::Tool { .. });
        if self.result.is_some() != tool {
            return Err("expected a result only for a tool event".into());
        }
        let library = permissions.contains(&Permission::MediaList);
        let catalog = matches!(self.command, Some(ViewCommand::Catalog { .. }));
        let folder_open = matches!((&request.event,&self.command),
            (ViewEvent::BrowserOpen { path, folder:true }, Some(ViewCommand::ListMedia {folder,..})) if path == folder);
        let library_save = library && matches!(request.event, ViewEvent::Completed { .. });
        if !matches!(request.event, ViewEvent::Click { .. })
            && !tool
            && ((self.command.is_some() && !initial_layout && !folder_open && !catalog)
                || (self.save.is_some() && !library_save))
        {
            return Err("action requires a user gesture".into());
        }
        if let Some(data) = &self.save {
            require(Permission::Storage)?;
            if data.len() > if library { 512 * 1024 } else { 16384 } {
                return Err("preference too large".into());
            }
        }
        match &self.command {
            Some(ViewCommand::CallCapability { request: call }) => {
                require(Permission::NativeView)?;
                if !matches!(request.event, ViewEvent::Click { .. })
                    || !crate::manifest::identifier(&call.capability)
                    || call
                        .provider
                        .as_deref()
                        .is_some_and(|id| !crate::manifest::identifier(id))
                    || !call.input.is_object()
                    || serde_json::to_vec(&call.input)
                        .map_err(|e| e.to_string())?
                        .len()
                        > crate::tool_schema::MAX_DATA_BYTES
                {
                    return Err("invalid local capability request".into());
                }
            }
            Some(ViewCommand::Catalog { request: catalog }) => {
                catalog.validate(&request.event, permissions)?
            }
            Some(ViewCommand::ListMedia { folder, limit, .. }) => {
                require(Permission::MediaList)?;
                require(Permission::BrowserSelection)?;
                if !(1..=crate::MAX_PAGE_ITEMS).contains(limit)
                    || folder.is_empty()
                    || folder.len() > 131072
                    || folder.contains('\0')
                {
                    return Err("invalid media folder or page size".into());
                }
            }
            Some(ViewCommand::PlayMedia { id }) => {
                require(Permission::MediaList)?;
                require(Permission::BrowserSelection)?;
                if !crate::manifest::human_text(id, 256) || id.contains(['/', '\\']) {
                    return Err("invalid media reference".into());
                }
            }
            Some(ViewCommand::FetchText { field }) => {
                require(Permission::Network)?;
                if !request.fields.contains_key(field) {
                    return Err("missing URL input".into());
                }
            }
            Some(ViewCommand::PlayStream { url }) => {
                require(Permission::OpenStream)?;
                if url.len() > 4096
                    || url.chars().any(char::is_control)
                    || !(url.starts_with("https://") || url.starts_with("http://"))
                {
                    return Err("expected HTTP(S) stream".into());
                }
            }
            Some(ViewCommand::Sessions { command }) => {
                require(Permission::VideoSessions)?;
                if matches!(command, crate::SessionCommand::Add { .. }) {
                    require(Permission::OpenStream)?;
                }
                command.validate()?;
            }
            Some(ViewCommand::Seek { milliseconds }) => {
                require(Permission::PlaybackSeek)?;
                require(Permission::PlaybackRead)?;
                if !request
                    .playback
                    .is_some_and(|p| p.loaded && *milliseconds <= p.duration_ms)
                {
                    return Err("invalid seek position".into());
                }
            }
            Some(ViewCommand::StreamCache { request: operation }) => {
                require(Permission::NativeView)?;
                require(Permission::PlaybackRead)?;
                require(Permission::Export)?;
                if !matches!(request.event, ViewEvent::Click { .. })
                    || !request.playback.is_some_and(|p| p.loaded)
                {
                    return Err("stream cache requires a click and active media".into());
                }
                if let crate::StreamCacheRequest::Save { start_ms, end_ms } = *operation
                    && !(100..=30000).contains(&end_ms.saturating_sub(start_ms))
                {
                    return Err("invalid stream interval".into());
                }
            }
            Some(ViewCommand::WriteClipboard { content }) => {
                require(Permission::NativeView)?;
                require(Permission::ClipboardWrite)?;
                let valid = match content {
                    ClipboardContent::Text { text } => {
                        !text.is_empty() && text.len() <= 65536 && !text.contains('\0')
                    }
                    ClipboardContent::Png { base64 } => {
                        !base64.is_empty() && base64.len() <= 262144 && base64.is_ascii()
                    }
                    ClipboardContent::Files { export_ids } => {
                        require(Permission::Export)?;
                        (1..=16).contains(&export_ids.len())
                            && export_ids
                                .iter()
                                .enumerate()
                                .all(|(i, id)| *id > 0 && !export_ids[..i].contains(id))
                    }
                };
                if !matches!(request.event, ViewEvent::Click { .. }) || !valid {
                    return Err("invalid clipboard write".into());
                }
            }
            Some(ViewCommand::Transcript) => require(Permission::SubtitleRead)?,
            Some(ViewCommand::ExportVideo { options }) => {
                require(Permission::Export)?;
                require(Permission::PlaybackRead)?;
                let playback = request
                    .playback
                    .filter(|p| p.loaded)
                    .ok_or("missing video")?;
                options.bounds(playback.duration_ms)?;
            }
            Some(ViewCommand::Export {
                start_ms, end_ms, ..
            }) => {
                require(Permission::Export)?;
                require(Permission::PlaybackRead)?;
                if start_ms >= end_ms
                    || !request
                        .playback
                        .is_some_and(|p| p.loaded && *end_ms <= p.duration_ms)
                {
                    return Err("invalid export range".into());
                }
            }
            None => {}
        }
        Ok(())
    }
}

/// Export an import-free JSON message exchange. The guest owns both buffers.
/// The host copies the output before dropping the instance.
#[macro_export]
macro_rules! export_view {
    ($handle:path) => {
        std::thread_local! {
            static VIEW_BYTES: std::cell::RefCell<Vec<u8>> = const {std::cell::RefCell::new(Vec::new())};
        }
        #[unsafe(no_mangle)]
        pub extern "C" fn openplayer_view_buffer_v2(len:u32)->u32{
            VIEW_BYTES.with_borrow_mut(|bytes|{
                bytes.resize(len as usize,0);
                bytes.as_mut_ptr() as u32
            })
        }
        #[unsafe(no_mangle)]
        pub extern "C" fn openplayer_view_event_v2(len:u32)->u64{
            VIEW_BYTES.with_borrow_mut(|bytes|{
                if len as usize!=bytes.len(){return 0}
                *bytes=$crate::dispatch_view(bytes,$handle);
                ((bytes.as_ptr() as u64)<<32) | bytes.len() as u64
            })
        }
    }
}

#[doc(hidden)]
pub fn dispatch_view(bytes: &[u8], handle: fn(ViewRequest) -> ViewResponse) -> Vec<u8> {
    serde_json::from_slice(bytes)
        .and_then(|req| serde_json::to_vec(&handle(req)))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn stream_save_is_click_scoped_and_bounded_even_without_duration() {
        let input = ViewRequest {
            event: ViewEvent::Click { id: "save".into() },
            playback: Some(PlaybackContext {
                loaded: true,
                ..Default::default()
            }),
            ..Default::default()
        };
        let permissions = [
            Permission::NativeView,
            Permission::PlaybackRead,
            Permission::Export,
        ];
        let save = |end_ms| ViewResponse {
            command: Some(ViewCommand::StreamCache {
                request: crate::StreamCacheRequest::Save {
                    start_ms: 500,
                    end_ms,
                },
            }),
            ..Default::default()
        };
        assert!(save(4000).validate(&input, &permissions).is_ok());
        assert!(save(4000).validate(&input, &permissions[..2]).is_err());
        assert!(
            save(4000)
                .validate(&ViewRequest::default(), &permissions)
                .is_err()
        );
        assert!(save(499).validate(&input, &permissions).is_err());
        assert!(save(30501).validate(&input, &permissions).is_err());
    }

    #[test]
    fn clipboard_requires_a_click_and_owned_export_handles() {
        let click = ViewRequest {
            event: ViewEvent::Click { id: "copy".into() },
            ..Default::default()
        };
        let grants = [
            Permission::NativeView,
            Permission::ClipboardWrite,
            Permission::Export,
        ];
        let files = |export_ids| ViewResponse {
            command: Some(ViewCommand::WriteClipboard {
                content: ClipboardContent::Files { export_ids },
            }),
            ..Default::default()
        };
        let valid = files(vec![1, 2]);
        assert!(valid.validate(&click, &grants).is_ok());
        assert!(valid.validate(&click, &grants[..2]).is_err());
        assert!(valid.validate(&ViewRequest::default(), &grants).is_err());
        assert!(files(vec![1, 1]).validate(&click, &grants).is_err());
        assert!(files(vec![0]).validate(&click, &grants).is_err());
        assert!(
            serde_json::from_str::<ClipboardContent>(r#"{"kind":"files","paths":["a.txt"]}"#)
                .is_err()
        );
    }

    #[test]
    fn bounded_local_calls_require_an_explicit_click() {
        let call = |input| ViewResponse {
            command: Some(ViewCommand::CallCapability {
                request: crate::CapabilityRequest {
                    capability: "example.time.format".into(),
                    provider: None,
                    input,
                },
            }),
            ..Default::default()
        };
        let click = ViewRequest {
            event: ViewEvent::Click {
                id: "format".into(),
            },
            ..Default::default()
        };
        let permissions = &[Permission::NativeView];
        let response = call(json!({"milliseconds":83000}));
        assert!(response.validate(&click, permissions).is_ok());
        assert!(response.validate(&click, &[]).is_err());
        assert!(
            response
                .validate(&ViewRequest::default(), permissions)
                .is_err()
        );
        assert!(call(json!([])).validate(&click, permissions).is_err());
        assert!(
            call(json!({"key":"x".repeat(crate::tool_schema::MAX_DATA_BYTES)}))
                .validate(&click, permissions)
                .is_err()
        );
        let completed = ViewRequest {
            event: ViewEvent::Completed { text: "{}".into() },
            ..Default::default()
        };
        assert!(response.validate(&completed, permissions).is_err());
        let tool = ViewRequest {
            event: ViewEvent::Tool {
                request: crate::ToolRequest {
                    tool: "format".into(),
                    input: json!({}),
                },
            },
            ..Default::default()
        };
        let pending = ViewResponse {
            result: Some(crate::ToolResult::Accepted),
            ..response
        };
        assert!(pending.validate(&tool, permissions).is_err());
    }
}
