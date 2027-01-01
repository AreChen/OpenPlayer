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
    /// Opt in to locale tags and a read-only refresh when the UI language changes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub localized: bool,
}

impl View {
    pub(crate) fn validate(&self, permissions: &[Permission]) -> Result<(), String> {
        let version =
            semver::Version::parse(&self.minimum_host_version).map_err(|e| e.to_string())?;
        if version < semver::Version::new(2, 1, 0) || version.major > crate::MAX_HOST_MAJOR {
            return Err("native views require a supported host from 2.1.0".into());
        }
        if self.localized && version < semver::Version::new(3, 6, 0) {
            return Err("localized views require host 3.6".into());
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
    LanguageChanged,
    Tool {
        request: crate::ToolRequest,
    },
    BrowserOpen {
        path: String,
        folder: bool,
    },
    #[cfg(feature = "media-menu")]
    MediaSelection {
        selection: crate::MediaMenuSelection,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locale: Option<String>,
    pub event: ViewEvent,
    pub playback: Option<PlaybackContext>,
    pub fields: BTreeMap<String, String>,
    /// Ephemeral. Returned by the last call to this view.
    pub state: String,
    /// Most recent allowed save for this plugin.
    pub preference: Option<String>,
}

pub(crate) const LOCALES: [&str; 9] = [
    "en-US", "zh-CN", "zh-Hant", "ja-JP", "ko-KR", "es-ES", "pt-BR", "fr-FR", "de-DE",
];

impl ViewRequest {
    /// Column order for compact guest tables: en, zhCn, zhHant, ja, ko, es, ptBr, fr, de.
    pub fn language_index(&self) -> usize {
        LOCALES
            .iter()
            .position(|&id| self.language() == id)
            .unwrap_or_default()
    }

    pub fn language(&self) -> &str {
        self.locale
            .as_deref()
            .unwrap_or(if self.chinese { "zh-CN" } else { "en-US" })
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum Component {
    /// SDK 3.5. Change this opaque key when switching records within one view.
    FormScope {
        id: String,
    },
    /// Submit and optional clear send one Click. Typing never calls Wasm.
    Search {
        id: String,
        label: String,
        value: String,
        submit: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clear: Option<String>,
    },
    TextArea {
        id: String,
        label: String,
        value: String,
    },
    FieldError {
        field: String,
        message: String,
    },
    /// Up to four actions in the host footer.
    ActionBar {
        items: Vec<ViewAction>,
    },
    IconTabs {
        items: Vec<ViewTab>,
        active: usize,
    },
    /// References two single-line input IDs and one button or footer action.
    #[serde(rename_all = "camelCase")]
    TimeRange {
        start: String,
        end: String,
        submit: String,
        duration_ms: u64,
        minimum_ms: u64,
    },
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
    /// API 3, host 4.0+. Only the host's positive response delivers a Click.
    #[cfg(feature = "confirm-button")]
    ConfirmButton {
        id: String,
        label: String,
        detail: String,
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
pub enum CacheRequest {
    Get { key: String },
    Put { key: String, value: String },
    Remove { key: String },
    Clear,
    Usage,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum ViewCommand {
    /// API 3, host 4.2+. A click returns a serialized QueuePage in Completed.text.
    #[cfg(feature = "queue")]
    Queue {
        request: crate::QueueRequest,
    },
    /// Host 3.8+. UTF-8 cache scoped to this plugin, never durable preferences.
    Cache {
        request: CacheRequest,
    },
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
    /// API 3, host 4.4+. Invoke this package's bound host tool on a user click.
    /// This command does not grant assistant access or select another package.
    #[cfg(feature = "host-operations")]
    InvokeTool {
        request: crate::ToolRequest,
    },
    Catalog {
        request: Box<crate::CatalogRequest>,
    },
    /// Return a PlaybackDiagnostics JSON payload in Completed.text.
    #[cfg(feature = "diagnostics")]
    ReadDiagnostics {},
    /// API 3, host 4.4+. A private collection, independent of the media library.
    /// The next Completed.text contains a serialized IndexResult.
    #[cfg(feature = "index")]
    Index {
        request: Box<crate::IndexRequest>,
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

mod forms;
pub use forms::*;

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
    /// Ask the user before sending this button's ordinary click event.
    /// The host owns the decision and supplies both dialog actions.
    #[cfg(feature = "confirm-button")]
    pub fn confirm_button(
        &mut self,
        id: &str,
        label: impl Into<String>,
        detail: impl Into<String>,
    ) {
        self.components.push(Component::ConfirmButton {
            id: id.into(),
            label: label.into(),
            detail: detail.into(),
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
        let mut has_scope = false;
        let mut has_bar = false;
        let mut has_range = false;
        let mut field_errors = HashSet::new();
        let errors_only = !self.components.is_empty()
            && self
                .components
                .iter()
                .all(|c| matches!(c, Component::FieldError { .. }));
        if errors_only
            && (self.command.is_some()
                || self.save.is_some()
                || !matches!(request.event, ViewEvent::Click { .. }))
        {
            return Err("field errors require a click without commands".into());
        }
        for component in &self.components {
            let (id, label) = match component {
                Component::FormScope { id } => {
                    if std::mem::replace(&mut has_scope, true) || !valid(id) || id.trim().is_empty()
                    {
                        return Err("invalid form scope".into());
                    }
                    continue;
                }
                Component::IconTabs { items, active } => {
                    if std::mem::replace(&mut has_tabs, true)
                        || !(2..=5).contains(&items.len())
                        || *active >= items.len()
                        || items.iter().any(|tab| {
                            !crate::manifest::identifier(&tab.id)
                                || !ids.insert(&tab.id)
                                || !valid(&tab.label)
                                || tab.label.trim().is_empty()
                                || tab.label.chars().count() > 32
                                || !forms::view_icon(&tab.icon)
                        })
                    {
                        return Err("invalid icon tabs".into());
                    }
                    continue;
                }
                Component::ActionBar { items } => {
                    if std::mem::replace(&mut has_bar, true)
                        || !(1..=4).contains(&items.len())
                        || items.iter().filter(|a| a.primary).count() > 1
                        || items.iter().any(|a| {
                            !crate::manifest::identifier(&a.id)
                                || !ids.insert(&a.id)
                                || !valid(&a.label)
                                || a.label.trim().is_empty()
                                || a.label.chars().count() > 48
                                || a.disabled_reason
                                    .as_deref()
                                    .is_some_and(|s| !valid(s) || s.trim().is_empty())
                        })
                    {
                        return Err("invalid action bar".into());
                    }
                    continue;
                }
                Component::TimeRange {
                    start,
                    end,
                    submit,
                    duration_ms,
                    minimum_ms,
                } => {
                    if std::mem::replace(&mut has_range, true)
                        || start == end
                        || *minimum_ms == 0
                        || *duration_ms == 0
                        || [start, end].into_iter().any(|key| {
                            !self
                                .components
                                .iter()
                                .any(|c| matches!(c,Component::Input{id,..} if id==key))
                        })
                        || !self.components.iter().any(|c| match c {
                            Component::Button { id, .. } => id == submit,
                            Component::ActionBar { items } => items.iter().any(|a| &a.id == submit),
                            _ => false,
                        })
                    {
                        return Err("invalid time range".into());
                    }
                    continue;
                }
                Component::FieldError { field, message } => {
                    if !valid(message)
                        || message.trim().is_empty()
                        || !field_errors.insert(field)
                        || !crate::manifest::identifier(field)
                        || if errors_only {
                            !request.fields.contains_key(field)
                        } else {
                            !self
                                .components
                                .iter()
                                .any(|c| c.input().is_some_and(|(id, _)| id == field))
                        }
                    {
                        return Err("invalid field error".into());
                    }
                    continue;
                }
                Component::Search {
                    id,
                    label,
                    value,
                    submit,
                    clear,
                } if value.len() <= 4096 && !value.chars().any(char::is_control) => {
                    if std::iter::once(submit)
                        .chain(clear)
                        .any(|key| !crate::manifest::identifier(key) || !ids.insert(key))
                    {
                        return Err("invalid search action".into());
                    }
                    inputs += 1;
                    (id, label)
                }
                Component::TextArea { id, label, value }
                    if value.len() <= 4096
                        && !value
                            .chars()
                            .any(|c| c.is_control() && !matches!(c, '\n' | '\t')) =>
                {
                    inputs += 1;
                    (id, label)
                }
                Component::Spotlight {
                    item,
                    summary,
                    action,
                } => {
                    require(Permission::NativeView)?;
                    if !item.valid(512)
                        || !ids.insert(&item.id)
                        || !valid(action)
                        || summary.len() > 2048
                        || summary.chars().any(|c| c.is_control() && c != '\n')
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
                        || items
                            .iter()
                            .any(|item| !item.valid(512) || !ids.insert(&item.id))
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
                                || !forms::view_icon(&item.icon)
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
                #[cfg(feature = "confirm-button")]
                Component::ConfirmButton { id, label, detail } => {
                    require(Permission::NativeView)?;
                    if !valid(detail)
                        || detail.trim().is_empty()
                        || matches!(request.event, ViewEvent::Tool { .. })
                        || label.trim().is_empty()
                        || label.chars().count() > 48
                        || label
                            .chars()
                            .chain(detail.chars())
                            .any(|c| matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
                    {
                        return Err("invalid confirmation text".into());
                    }
                    (id, label)
                }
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
        #[cfg(feature = "media-menu")]
        if matches!(request.event, ViewEvent::MediaSelection { .. }) {
            require(Permission::MediaSelection)?;
            if self.command.is_some() || self.save.is_some() {
                return Err("media menu actions require a subsequent click".into());
            }
        }
        let tool = matches!(request.event, ViewEvent::Tool { .. });
        if self.result.is_some() != tool {
            return Err("expected a result only for a tool event".into());
        }
        let library = permissions.contains(&Permission::MediaList);
        let catalog = matches!(self.command, Some(ViewCommand::Catalog { .. }));
        #[cfg(feature = "index")]
        let initial_index = matches!(request.event, ViewEvent::Open)
            && matches!(&self.command, Some(ViewCommand::Index { request })
                if matches!(**request, crate::IndexRequest::Query { .. }));
        #[cfg(not(feature = "index"))]
        let initial_index = false;
        let folder_open = matches!((&request.event,&self.command),
            (ViewEvent::BrowserOpen { path, folder:true }, Some(ViewCommand::ListMedia {folder,..})) if path == folder);
        let library_save = library && matches!(request.event, ViewEvent::Completed { .. });
        if !matches!(request.event, ViewEvent::Click { .. })
            && !tool
            && ((self.command.is_some()
                && !initial_layout
                && !folder_open
                && !catalog
                && !initial_index)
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
            #[cfg(feature = "queue")]
            Some(ViewCommand::Queue { request: op }) => {
                op.validate(&request.event, permissions)?;
            }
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
            #[cfg(feature = "host-operations")]
            Some(ViewCommand::InvokeTool { request: call }) => {
                require(Permission::NativeView)?;
                if !matches!(request.event, ViewEvent::Click { .. })
                    || self.save.is_some()
                    || !crate::manifest::identifier(&call.tool)
                    || !call.input.is_object()
                    || serde_json::to_vec(&call.input)
                        .map_err(|e| e.to_string())?
                        .len()
                        > crate::tool_schema::MAX_DATA_BYTES
                {
                    return Err("expected a bounded host tool invocation from a click".into());
                }
            }
            Some(ViewCommand::Catalog { request: catalog }) => {
                catalog.validate(&request.event, permissions)?
            }
            #[cfg(feature = "index")]
            Some(ViewCommand::Index { request: index }) => {
                require(Permission::NativeView)?;
                require(Permission::Storage)?;
                if self.save.is_some()
                    || !(initial_index || matches!(request.event, ViewEvent::Click { .. }))
                {
                    return Err("index commands require an interactive view and no save".into());
                }
                index.validate()?;
            }
            #[cfg(feature = "diagnostics")]
            Some(ViewCommand::ReadDiagnostics {}) => {
                require(Permission::NativeView)?;
                require(Permission::PlaybackRead)?;
                if !matches!(request.event, ViewEvent::Click { .. }) || self.save.is_some() {
                    return Err(
                        "reading diagnostics requires an explicit click without a save".into(),
                    );
                }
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
            Some(ViewCommand::Cache { request: op }) => {
                require(Permission::NativeView)?;
                require(Permission::Storage)?;
                if !matches!(request.event, ViewEvent::Click { .. }) {
                    return Err("cache requires a click".into());
                }
                if let CacheRequest::Get { key }
                | CacheRequest::Put { key, .. }
                | CacheRequest::Remove { key } = op
                    && (!(1..=128).contains(&key.len()) || key.chars().any(char::is_control))
                {
                    return Err("invalid cache key".into());
                }
                if let CacheRequest::Put { value, .. } = op
                    && value.len() > 16384
                {
                    return Err("cache value too large".into());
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

    #[cfg(feature = "confirm-button")]
    #[test]
    fn confirmation_is_a_bounded_button_without_a_command() {
        let mut response = ViewResponse::default();
        let request = ViewRequest::default();
        let permissions = [Permission::NativeView];
        response.confirm_button("erase", "Remove", "Remove this entry?");
        assert!(response.validate(&request, &permissions).is_ok());
        assert!(response.validate(&request, &[]).is_err());
        let mut json = serde_json::to_value(&response.components[0]).unwrap();
        assert_eq!(json["type"], "confirmButton");
        json["command"] = serde_json::json!({"type":"seek","milliseconds":0});
        assert!(serde_json::from_value::<Component>(json).is_err());
        response.button("erase", "Duplicate", false);
        assert!(response.validate(&request, &permissions).is_err());
        for detail in [" ", "a\nb", "a\u{202e}b", &"a".repeat(513)] {
            response.components.clear();
            response.confirm_button("erase", "Remove", detail);
            assert!(response.validate(&request, &permissions).is_err());
        }
    }

    #[test]
    fn language_refresh_has_no_click_or_storage_authority() {
        let mut request = ViewRequest {
            chinese: true,
            ..Default::default()
        };
        assert!(
            serde_json::to_value(&request)
                .unwrap()
                .get("locale")
                .is_none()
        );
        assert_eq!(request.language(), "zh-CN");
        request.event = ViewEvent::LanguageChanged;
        request.locale = Some("fr-FR".into());
        assert_eq!(request.language_index(), 7);
        assert_eq!(
            serde_json::to_value(&request).unwrap()["event"]["type"],
            "languageChanged"
        );
        let mut response = ViewResponse::default();
        response.label("Préférences");
        assert!(response.validate(&request, &[]).is_ok());
        response.save = Some("changed".into());
        assert!(response.validate(&request, &[Permission::Storage]).is_err());
        response.save = None;
        response.command = Some(ViewCommand::PlayStream {
            url: "https://example.org/".into(),
        });
        assert!(
            response
                .validate(&request, &[Permission::OpenStream])
                .is_err()
        );
    }

    fn card_validity(item: serde_json::Value) -> [bool; 3] {
        [
            json!({"type":"spotlight", "item":item, "summary":"第一行\n第二行", "action":"播放"}),
            json!({"type":"shelf", "id":"shelf-0", "title":"继续观看", "landscape":true, "items":[item]}),
            json!({"type":"page", "page":{"page":"titles", "title":"浏览", "layout":{"type":"list"},
                "offset":0, "total":1, "items":[item]}}),
        ]
        .map(|component| {
            ViewResponse {
                components: vec![serde_json::from_value(component).unwrap()],
                ..Default::default()
            }
            .validate(&ViewRequest::default(), &[Permission::NativeView])
            .is_ok()
        })
    }

    #[test]
    fn media_cards_validate_the_same_progress_badges_and_ids() {
        let mut item = json!({"id":"item-0", "title":"剧集"});
        assert_eq!(card_validity(item.clone()), [true; 3]);
        item["progress"] = json!(100);
        item["badge"] = json!("✓".repeat(13) + "!");
        item["image"] = json!("poster-1");
        item["page"] = json!("open.m1");
        item["play"] = json!("play.m1");
        assert_eq!(card_validity(item.clone()), [true; 3]);
        for (key, value) in [
            ("progress", json!(101)),
            ("badge", json!("✓".repeat(14))),
            ("badge", json!("a\nb")),
            ("badge", json!(" ")),
            ("title", json!(" ")),
            ("detail", json!("a\tb")),
            ("id", json!("")),
            ("image", json!("../poster")),
            ("page", json!("open..m1")),
            ("play", json!("play 1")),
        ] {
            let mut invalid = item.clone();
            invalid[key] = value;
            assert_eq!(card_validity(invalid), [false; 3], "{key}");
        }
    }

    #[test]
    fn media_card_detail_limits_remain_specific_to_each_layout() {
        let check =
            |n| card_validity(json!({"id":"item-0", "title":"Film", "detail":"a".repeat(n)}));
        assert_eq!(check(512), [true; 3]);
        assert_eq!(check(513), [false, false, true]);
        assert_eq!(check(2048), [false, false, true]);
        assert_eq!(check(2049), [false; 3]);
    }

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
        let cached = |key: &str, size| ViewResponse {
            command: Some(ViewCommand::Cache {
                request: CacheRequest::Put {
                    key: key.into(),
                    value: "x".repeat(size),
                },
            }),
            ..Default::default()
        };
        let cache_permissions = [Permission::NativeView, Permission::Storage];
        assert!(
            cached("id", 16384)
                .validate(&input, &cache_permissions)
                .is_ok()
        );
        assert!(
            cached("id", 16385)
                .validate(&input, &cache_permissions)
                .is_err()
        );
        assert!(cached("id", 1).validate(&input, &permissions).is_err());
        assert!(cached("", 1).validate(&input, &cache_permissions).is_err());
        assert!(
            cached("id", 1)
                .validate(&ViewRequest::default(), &cache_permissions)
                .is_err()
        );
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
