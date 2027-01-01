//! Explicit, one-shot, local selections from OpenPlayer's own context menus.
use crate::{API_VERSION_3, HostAction, PanelSlot, Permission, PluginManifest, Runtime};
use semver::Version;
use serde::{Deserialize, Serialize};

pub const MAX_MEDIA_MENU_ITEMS: usize = 128;
pub const MAX_MEDIA_MENU_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum MediaMenuOrigin {
    Browser,
    Playlist,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MediaMenuSelection {
    pub origin: MediaMenuOrigin,
    /// In display order. Duplicate playlist entries remain distinct.
    pub paths: Vec<String>,
}

fn supported(version: &str) -> bool {
    Version::parse(version).is_ok_and(|v| {
        v >= Version::new(4, 5, 0) && v.major <= crate::MAX_HOST_MAJOR && v.pre.is_empty()
    })
}

pub(crate) fn validate_manifest(m: &PluginManifest) -> Result<(), String> {
    let grant = m.permissions.contains(&Permission::MediaSelection);
    let panel = m
        .panel_contributions
        .iter()
        .find(|c| c.slot == PanelSlot::MediaMenu);
    if !grant && panel.is_none() {
        return Ok(());
    }
    if grant
        && m.api_version == API_VERSION_3
        && m.runtime == Some(Runtime::Wasm)
        && m.permissions.contains(&Permission::NativeView)
        && m.minimum_host_version.as_deref().is_some_and(supported)
        && !m
            .tools
            .iter()
            .any(|t| t.permissions.contains(&Permission::MediaSelection))
        && panel.is_some_and(|panel| {
            !panel.actions.is_empty()
                && panel.actions.iter().all(|id| {
                    m.actions.iter().any(|a| {
                        a.id == *id
                            && matches!(&a.command,
                HostAction::OpenView { view } if supported(&view.minimum_host_version))
                    })
                })
        })
    {
        return Ok(());
    }
    Err("mediaMenu requires an API 3 Wasm view, host and view >= 4.5, nativeView and a view-only mediaSelection grant".into())
}

impl MediaMenuSelection {
    /// Check the whole selection. Never silently return a partial batch.
    /// This grants neither file handles nor permission to open paths.
    pub fn validate(&self) -> Result<(), String> {
        if !(1..=MAX_MEDIA_MENU_ITEMS).contains(&self.paths.len()) {
            return Err("invalid media menu selection count".into());
        }
        let mut remaining = MAX_MEDIA_MENU_BYTES;
        for path in &self.paths {
            // Use the same checks in native and Wasm builds. Native hosts additionally
            // restrict paths to the current platform's selected local media entries.
            let drive = matches!(path.as_bytes(), [c, b':', b'\\' | b'/', _, ..] if c.is_ascii_alphabetic());
            let unix = path.starts_with('/') && !path.starts_with("//") && path.len() > 1;
            if !(unix || drive) || path.contains('\0') || path.len() > remaining {
                return Err("invalid or oversized media menu selection".into());
            }
            remaining -= path.len();
        }
        Ok(())
    }

    /// Check the action actually selected by the Wasm guest before delivering any paths.
    pub fn authorize(&self, manifest: &PluginManifest, action: &str) -> Result<(), String> {
        validate_manifest(manifest)?;
        if !manifest
            .panel_contributions
            .iter()
            .any(|p| p.slot == PanelSlot::MediaMenu && p.actions.iter().any(|id| id == action))
        {
            return Err("action not registered in mediaMenu".into());
        }
        self.validate()
    }
}
