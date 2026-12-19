//! A source declaration selects a host transport without specifying login
//! endpoints or credentials. Source IDs are local to the declaring plugin.
use crate::{
    API_VERSION_3, HostAction, LocalizedText, Permission, PluginManifest, manifest::identifier,
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SourceProtocol {
    Jellyfin,
    OpenList,
    #[serde(rename = "openlist-media")]
    OpenListMedia,
    WebDav,
    /// A sandboxed Wasm request planner for a read-only HTTP JSON server.
    Plugin,
}

impl SourceProtocol {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Jellyfin => "jellyfin",
            Self::OpenList => "openlist",
            Self::OpenListMedia => "openlist-media",
            Self::WebDav => "webdav",
            Self::Plugin => "plugin",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SourceDeclaration {
    /// Passed as CatalogAction::Connect.protocol. This may be a plugin-specific alias.
    pub id: String,
    pub name: LocalizedText,
    pub protocol: SourceProtocol,
}

impl PluginManifest {
    /// Consumer plugins require explicit per-connection sharing in addition to
    /// these permissions. They need not declare their own transport.
    pub fn supports_source_browser(&self) -> bool {
        self.api_version == API_VERSION_3
            && [
                Permission::Network,
                Permission::MediaList,
                Permission::NativeView,
                Permission::Storage,
                Permission::PlaybackRead,
            ]
            .iter()
            .all(|p| self.permissions.contains(p))
            && self
                .actions
                .iter()
                .any(|a| matches!(&a.command, HostAction::OpenView { .. }))
    }

    pub(crate) fn validate_sources(&self) -> Result<(), String> {
        if self.media_sources.is_empty() {
            return Ok(());
        }
        if !self.supports_source_browser()
            || !self
                .minimum_host_version
                .as_deref()
                .and_then(|v| semver::Version::parse(v).ok())
                .is_some_and(|v| v >= semver::Version::new(3, 1, 0))
        {
            return Err(
                "mediaSources require a 3.1 view with network, mediaList, storage and playbackRead"
                    .into(),
            );
        }
        if self
            .media_sources
            .iter()
            .any(|s| s.protocol == SourceProtocol::Plugin)
            && (self.runtime != Some(crate::Runtime::Wasm)
                || !self
                    .minimum_host_version
                    .as_deref()
                    .and_then(|v| semver::Version::parse(v).ok())
                    .is_some_and(|v| v >= semver::Version::new(3, 2, 0)))
        {
            return Err("plugin sources require an API 3 Wasm view and host 3.2".into());
        }
        let mut ids = HashSet::new();
        if self.media_sources.len() > 32
            || self.media_sources.iter().any(|s| {
                !identifier(&s.id)
                    || !ids.insert(&s.id)
                    || !s.name.valid()
                    || s.id == "local"
                    || (matches!(
                        s.id.as_str(),
                        "jellyfin" | "openlist" | "openlist-media" | "webdav" | "plugin"
                    ) && s.id != s.protocol.as_str())
            })
        {
            return Err("Invalid or duplicate media source declaration".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn declarations_are_versioned_localized_and_permission_checked() {
        let mut doc = json!({
            "apiVersion":3,"minimumHostVersion":"3.1.0","version":"1.0.0",
            "name":{"en":"Video","zhCn":"视频"},"id":"example.video","runtime":"wasm",
            "permissions":["nativeView","storage","playbackRead","mediaList","network"],
            "actions":[{"id":"open","label":{"en":"Open","zhCn":"打开"},"command":{"type":"openView","view":{"minimumHostVersion":"3.1.0","placement":"workspace","events":[]}}}],
            "ai":{"supported":false},
            "mediaSources":[{"id":"camera","name":{"en":"Camera","zhCn":"相机"},"protocol":"webdav"}]
        });
        let check =
            |v: &serde_json::Value| PluginManifest::from_json(&serde_json::to_vec(v).unwrap());
        assert!(check(&doc).unwrap().supports_source_browser());
        for (path, value) in [
            ("/minimumHostVersion", json!("3.0.0")),
            ("/mediaSources/0/id", json!("jellyfin")),
            ("/mediaSources/0/protocol", json!("file")),
            ("/mediaSources/0/name/en", json!("")),
            (
                "/permissions",
                json!(["nativeView", "storage", "playbackRead", "mediaList"]),
            ),
        ] {
            let mut bad = doc.clone();
            *bad.pointer_mut(path).unwrap() = value;
            assert!(check(&bad).is_err());
        }
        let duplicate = doc["mediaSources"][0].clone();
        doc["mediaSources"].as_array_mut().unwrap().push(duplicate);
        assert!(check(&doc).is_err());
    }
}
