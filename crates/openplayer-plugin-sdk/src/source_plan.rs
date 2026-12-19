//! API 3.2 read-only source transport. The guest builds a relative GET plan.
//! The host owns HTTP, secrets, JSON projection, opaque IDs and playback.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum SourceRequest {
    List {
        parent: String,
        offset: u32,
        limit: u32,
    },
    Search {
        text: String,
        offset: u32,
        limit: u32,
    },
    Metadata {
        id: String,
    },
    Poster {
        id: String,
    },
    Resolve {
        id: String,
    },
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct SourcePlan {
    /// Plain slash-separated path relative to the user-entered server base.
    pub path: String,
    pub query: BTreeMap<String, String>,
    /// JSON pointers for items, total and item at the response root and for
    /// id, name, folder, overview, year, durationMs and poster within a row.
    /// Unspecified row fields default to /<field>. Metadata defaults to the root.
    pub fields: BTreeMap<String, String>,
}

impl SourcePlan {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.path.len() > 2048
            || self.path.split('/').any(|s| {
                matches!(s, "" | "." | "..")
                    || s.contains([':', '?', '#', '\\', '%'])
                    || s.chars().any(char::is_control)
            })
            || self.query.len() > 16
            || self.query.iter().any(|(key, value)| {
                key.is_empty()
                    || key.len() > 64
                    || !key
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
                    || value.len() > 1024
                    || value.chars().any(char::is_control)
            })
            || self.fields.iter().any(|(key, pointer)| {
                !matches!(
                    key.as_str(),
                    "items"
                        | "total"
                        | "item"
                        | "id"
                        | "name"
                        | "folder"
                        | "overview"
                        | "year"
                        | "durationMs"
                        | "poster"
                ) || !pointer.starts_with('/')
                    || pointer.len() > 256
                    || pointer.chars().any(char::is_control)
            })
        {
            return Err("Invalid source plan");
        }
        Ok(())
    }
}

/// Use in the same module as export_view!. The host uses the same bounded
/// input allocation ABI but a separate entry point and fresh Wasm instance.
#[macro_export]
macro_rules! export_source {
    ($handle:path) => {
        #[unsafe(no_mangle)]
        pub extern "C" fn openplayer_source_v3(len: u32) -> u64 {
            VIEW_BYTES.with_borrow_mut(|bytes| {
                if len as usize != bytes.len() {
                    return 0;
                }
                *bytes = $crate::dispatch_source(bytes, $handle);
                ((bytes.as_ptr() as u64) << 32) | bytes.len() as u64
            })
        }
    };
}

#[doc(hidden)]
pub fn dispatch_source(
    bytes: &[u8],
    handler: fn(&str, SourceRequest) -> Option<SourcePlan>,
) -> Vec<u8> {
    serde_json::from_slice::<(String, SourceRequest)>(bytes)
        .ok()
        .and_then(|(id, request)| handler(&id, request))
        .and_then(|plan| serde_json::to_vec(&plan).ok())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plans_are_scoped_to_the_user_selected_origin_and_path() {
        for bad in [
            "",
            "https://example.com",
            "/root",
            "../index",
            "dir/%2e%2e/next",
            "images\\..",
            "v1?auth=1",
        ] {
            assert!(
                SourcePlan {
                    path: bad.into(),
                    ..Default::default()
                }
                .validate()
                .is_err()
            );
        }
        assert!(
            SourcePlan {
                path: "api/v2/movies".into(),
                ..Default::default()
            }
            .validate()
            .is_ok()
        );
    }
}
