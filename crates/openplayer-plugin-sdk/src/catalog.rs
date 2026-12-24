//! Typed, bounded requests for a plugin-owned catalog. Only opaque entry IDs and
//! display data cross into Wasm. Connection secrets and playback URLs stay native.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct CatalogQuery {
    pub section: Section,
    pub source: String,
    pub library: String,
    pub group: String,
    pub item: String,
    pub text: String,
    pub category: String,
    pub season: Option<u32>,
    pub order: String,
    pub offset: u32,
    pub limit: u16,
    pub reveal: bool,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Section {
    #[default]
    Home,
    Browse,
    Continue,
    Favorites,
    Collections,
    Episodes,
    Detail,
    Unmatched,
    Maintenance,
    Sources,
    Remote,
    Settings,
    Tasks,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
pub enum CatalogAction {
    #[default]
    Read,
    PickFolder,
    Scan {
        folder: String,
        label: String,
        category: String,
        recursive: bool,
    },
    Refresh {
        id: String,
    },
    Edit {
        id: String,
        title: String,
        summary: String,
        series: String,
        season: Option<u32>,
        episode: Option<u32>,
    },
    Annotate {
        id: String,
        title: String,
        summary: String,
    },
    Favorite {
        id: String,
        value: bool,
    },
    Watched {
        id: String,
        value: bool,
        season: bool,
    },
    Collection {
        name: String,
        items: Vec<String>,
        remove: bool,
    },
    Remove {
        id: String,
    },
    RemoveSource {
        id: String,
    },
    Play {
        id: String,
        restart: bool,
    },
    Locate {
        id: String,
    },
    Inspect {
        id: String,
    },
    PlayGroup {
        shuffle: bool,
    },
    Organize {
        name: String,
        from: u32,
        to: u32,
        delete: bool,
    },
    Connect {
        protocol: String,
        endpoint: String,
        username: String,
        label: String,
    },
    Test {
        source: String,
    },
    Discover,
    ImportRemote {
        source: String,
        parent: String,
        label: String,
        category: String,
    },
    Configure {
        target: String,
        key: String,
        value: String,
    },
    SetTmdb {
        language: String,
    },
    Candidates {
        id: String,
        text: String,
    },
    Match {
        id: String,
        tmdb: u64,
        series: bool,
    },
    AutoMatch {
        source: String,
    },
    Picture {
        id: String,
        backdrop: bool,
    },
    ClearCache,
    Export {
        history: bool,
        artwork: bool,
        servers: bool,
    },
    Restore,
    Relocate {
        source: String,
    },
    Task {
        id: String,
        command: String,
    },
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct CatalogRequest {
    pub query: CatalogQuery,
    pub action: CatalogAction,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
pub struct CatalogItem {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub description: String,
    pub original: String,
    pub category: String,
    pub source: String,
    pub series: String,
    pub season: Option<u32>,
    pub episode: Option<u32>,
    pub position: u64,
    pub duration: u64,
    pub year: Option<u32>,
    pub rating: String,
    pub cast: String,
    pub genres: String,
    pub group: String,
    pub image: String,
    pub backdrop: String,
    pub tmdb: Option<u64>,
    pub badge: String,
    pub watched: bool,
    pub favorite: bool,
    pub unavailable: bool,
    pub protected: bool,
    pub has_notes: bool,
    pub folder: bool,
    pub hidden: bool,
}

/// Stable wire identifiers for catalog shelves. The original English values
/// are part of the guest protocol. Only the guest translates display titles.
pub mod catalog_shelf {
    pub const CONTINUE: &str = "Continue watching";
    pub const RECENT: &str = "Recently added";
    pub const NEW_EPISODES: &str = "New episodes";
    pub const FAVORITES: &str = "Favorites";
    pub const COLLECTIONS: &str = "Collections";
    pub const SAME_LIBRARY: &str = "From the same library";
    pub const RELATED: &str = "Related";
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
pub struct CatalogPage {
    pub message: String,
    pub items: Vec<CatalogItem>,
    pub total: u32,
    pub sources: Vec<CatalogItem>,
    pub seasons: Vec<u32>,
    pub feature: Option<CatalogItem>,
    /// Pairs of a [catalog_shelf] identifier and its items, independent of locale.
    pub shelves: Vec<(String, Vec<CatalogItem>)>,
    pub options: std::collections::BTreeMap<String, String>,
}

impl CatalogRequest {
    pub(crate) fn validate(
        &self,
        event: &crate::ViewEvent,
        grants: &[crate::Permission],
    ) -> Result<(), String> {
        use crate::{Permission as P, ViewEvent};
        use CatalogAction::*;
        let need = |p| {
            if grants.contains(&p) {
                Ok(())
            } else {
                Err(format!("missing {p:?} permission"))
            }
        };
        for p in [P::MediaList, P::NativeView, P::Storage, P::PlaybackRead] {
            need(p)?;
        }
        if self.query.limit > 128
            || self.query.text.len() > 512
            || serde_json::to_vec(self).map_err(|e| e.to_string())?.len() > 32768
        {
            return Err("Catalog request too large".into());
        }
        if !matches!(event, ViewEvent::Click { .. } | ViewEvent::Tool { .. })
            && !(matches!(&self.action, Read)
                && matches!(
                    event,
                    ViewEvent::Open
                        | ViewEvent::LanguageChanged
                        | ViewEvent::BrowserOpen { .. }
                        | ViewEvent::Playback { .. }
                ))
        {
            return Err("Catalog mutation requires an explicit action".into());
        }
        if matches!(self.query.section, Section::Remote) {
            need(P::Network)?;
        }
        if matches!(event, ViewEvent::Tool { .. })
            && matches!(
                self.action,
                PickFolder
                    | Locate { .. }
                    | Inspect { .. }
                    | PlayGroup { .. }
                    | Organize { .. }
                    | Connect { .. }
                    | SetTmdb { .. }
                    | Discover
                    | Picture { .. }
                    | Export { .. }
                    | Restore
                    | Relocate { .. }
                    | RemoveSource { .. }
                    | Configure { .. }
                    | ClearCache
            )
        {
            return Err("Use the local library controls".into());
        }
        match &self.action {
            Scan { .. }
            | PickFolder
            | Locate { .. }
            | Inspect { .. }
            | Relocate { .. }
            | Picture { .. }
            | Restore => need(P::BrowserSelection)?,
            Play { .. } | PlayGroup { .. } => {
                need(P::BrowserSelection)?;
                need(P::OpenStream)?;
            }
            Connect { .. }
            | Discover
            | Test { .. }
            | SetTmdb { .. }
            | Candidates { .. }
            | Match { .. }
            | AutoMatch { .. }
            | ImportRemote { .. } => need(P::Network)?,
            Export { .. } => need(P::Export)?,
            Collection { items, .. } if items.len() > 256 => return Err("Too many items".into()),
            _ => {}
        }
        Ok(())
    }
}
