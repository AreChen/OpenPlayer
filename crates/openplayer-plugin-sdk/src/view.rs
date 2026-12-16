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
        if version < semver::Version::new(2, 1, 0) || version.major != 2 {
            return Err("native views require a 2.x host from 2.1.0".into());
        }
        if matches!(
            self.placement,
            Placement::QuickPanel | Placement::Overlay | Placement::Window
        ) && version.minor < 2
        {
            return Err("quick panels, overlays and windows require host 2.2".into());
        }
        if permissions
            .iter()
            .any(|p| matches!(p, Permission::VideoSessions | Permission::PlaybackSeek))
            && version.minor < 4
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
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum ViewCommand {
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
        for component in &self.components {
            let (id, label) = match component {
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
        if (self.command.is_some() && !initial_layout || self.save.is_some())
            && !matches!(request.event, ViewEvent::Click { .. })
        {
            return Err("action requires a user gesture".into());
        }
        if let Some(data) = &self.save {
            require(Permission::Storage)?;
            if data.len() > 16384 {
                return Err("preference too large".into());
            }
        }
        match &self.command {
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
            Some(ViewCommand::Transcript) => require(Permission::SubtitleRead)?,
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
