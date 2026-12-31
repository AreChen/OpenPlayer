//! Host-owned playback queue. Entries are addressed within a single player instance.
use crate::{HostAction, Permission, PluginManifest, ViewEvent};
use serde::{Deserialize, Serialize};

/// A one-time reorder of the visible list. Shuffle here is distinct from shuffle playback.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum QueueSort {
    Smart,
    Episode,
    Name,
    Pinyin,
    Music,
    Added,
    Modified,
    Size,
    Duration,
    Resolution,
    Fps,
    Type,
    Recent,
    Unplayed,
    Shuffle,
}

impl QueueSort {
    pub const ALL: [Self; 15] = [
        Self::Smart,
        Self::Episode,
        Self::Name,
        Self::Pinyin,
        Self::Music,
        Self::Added,
        Self::Modified,
        Self::Size,
        Self::Duration,
        Self::Resolution,
        Self::Fps,
        Self::Type,
        Self::Recent,
        Self::Unplayed,
        Self::Shuffle,
    ];

    pub const fn key(self) -> &'static str {
        match self {
            Self::Smart => "smart",
            Self::Episode => "episode",
            Self::Name => "name",
            Self::Pinyin => "pinyin",
            Self::Music => "music",
            Self::Added => "added",
            Self::Modified => "modified",
            Self::Size => "size",
            Self::Duration => "duration",
            Self::Resolution => "resolution",
            Self::Fps => "fps",
            Self::Type => "type",
            Self::Recent => "recent",
            Self::Unplayed => "unplayed",
            Self::Shuffle => "shuffle",
        }
    }
}

/// Preserve existing "off" semantics. "through" advances until the queue ends.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum QueueEnd {
    Through,
    All,
    One,
    Off,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
pub enum QueueChange {
    Mode {
        shuffle: bool,
        end: QueueEnd,
    },
    Select {
        id: u64,
    },
    PlayNext {
        id: u64,
    },
    Move {
        id: u64,
        to: usize,
    },
    Remove {
        id: u64,
    },
    Sort {
        by: QueueSort,
        #[serde(default)]
        descending: bool,
    },
    /// IDs from this view's local library, never source strings or paths.
    Append {
        ids: Vec<String>,
    },
    /// One host-managed, local-only snapshot per plugin.
    Save {},
    Restore {},
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum QueueRequest {
    List {
        #[serde(default)]
        offset: usize,
        #[serde(default)]
        upcoming: bool,
    },
    Edit {
        queue_revision: u64,
        change: QueueChange,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct QueueEntry {
    pub id: u64,
    /// Zero-based position in the visible playlist, including for upcoming pages.
    pub index: usize,
    pub title: String,
}

/// At most 100 entries per page. Read again after an asynchronous sort completes.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct QueuePage {
    pub queue_revision: u64,
    pub current_id: Option<u64>,
    pub shuffle: bool,
    pub end: QueueEnd,
    pub sort_pending: bool,
    pub upcoming: bool,
    pub offset: usize,
    pub total: usize,
    pub entries: Vec<QueueEntry>,
}

pub(crate) fn validate_manifest(manifest: &PluginManifest) -> Result<(), String> {
    use Permission::*;
    let p = &manifest.permissions;
    if !p.contains(&QueueRead) && !p.contains(&QueueWrite) {
        return Ok(());
    }
    let current =
        |v: &str| semver::Version::parse(v).is_ok_and(|v| v >= semver::Version::new(4, 2, 0));
    if manifest.api_version != crate::API_VERSION_3
        || !manifest
            .minimum_host_version
            .as_deref()
            .is_some_and(current)
        || !p.contains(&QueueRead)
        || !manifest.actions.iter().any(|action| {
            matches!(&action.command,
            HostAction::OpenView { view } if current(&view.minimum_host_version))
        })
        || manifest.tools.iter().any(|t| {
            t.permissions
                .iter()
                .any(|p| matches!(p, QueueRead | QueueWrite))
        })
    {
        return Err(
            "Queue access requires API 3, host and interactive view >= 4.2, and queueRead".into(),
        );
    }
    Ok(())
}

impl QueueRequest {
    pub(crate) fn validate(&self, event: &ViewEvent, grants: &[Permission]) -> Result<(), String> {
        use Permission::*;
        if !matches!(event, ViewEvent::Click { .. })
            || !grants.contains(&NativeView)
            || !grants.contains(&QueueRead)
        {
            return Err("Queue access requires a click, nativeView and queueRead".into());
        }
        if let Self::Edit { change, .. } = self {
            if !grants.contains(&QueueWrite) {
                return Err("Editing the queue requires queueWrite".into());
            }
            match change {
                QueueChange::Save {} | QueueChange::Restore {} if !grants.contains(&Storage) => {
                    return Err("Queue snapshots require storage".into());
                }
                QueueChange::Sort {
                    by: QueueSort::Recent | QueueSort::Unplayed,
                    ..
                } if !grants.contains(&PlaybackRead) => {
                    return Err("History sorting requires playbackRead".into());
                }
                QueueChange::Append { ids }
                    if ![MediaList, BrowserSelection, Storage]
                        .iter()
                        .all(|p| grants.contains(p))
                        || !(1..=256).contains(&ids.len())
                        || ids.iter().any(|id| {
                            !crate::manifest::human_text(id, 256) || id.contains(['/', '\\', ':'])
                        }) =>
                {
                    return Err("Append requires 1–256 local library IDs and library access".into());
                }
                _ => {}
            }
        }
        Ok(())
    }
}
