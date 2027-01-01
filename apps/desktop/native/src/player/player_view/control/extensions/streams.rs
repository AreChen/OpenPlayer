//! Keep subscription URLs (including signed query parameters) in the host.
//! Views can reuse only their own tokens. Scheduled and assistant calls may
//! chain approved providers, rechecking the source even on a cache hit.
use super::{Arc, AtomicBool, BTreeSet, Op, Origin, PlayerView, PluginRegistry, Value};
use openplayer_plugin_runtime::network::{fetch_text, http_url};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub(in crate::player::player_view::control) struct StreamGrant {
    source: String,
    approval: String,
    local: bool,
    url: String,
}

impl StreamGrant {
    fn permits(&self, destination: &str, origin: Origin, current_approval: &str) -> bool {
        self.local == (origin == Origin::View)
            && (!self.local || self.source == destination)
            && self.approval == current_approval
    }
}

fn reference(id: &str, local: bool, url: &str) -> String {
    let digest = Sha256::new()
        .chain_update(id)
        .chain_update([0, u8::from(local)])
        .chain_update(url)
        .finalize();
    format!("stream-{}", hex::encode(digest))
}

fn is_reference(value: &str) -> bool {
    value
        .strip_prefix("stream-")
        .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Check the whole request before deciding whether an expired stream reference
/// warrants a subscription refresh. Resolving a reference checks the actual URL again.
pub(super) fn validate(input: &Value) -> Result<(), String> {
    let urls = input["streams"]
        .as_array()
        .into_iter()
        .flatten()
        .chain(input.get("url"));
    for value in urls {
        let url = value.as_str().ok_or("Missing stream")?;
        if !is_reference(url) && http_url(url).is_err() {
            return Err("Expected an HTTP(S) stream or stream reference".into());
        }
    }
    Ok(())
}

pub(super) struct Refresh {
    missing: BTreeSet<String>,
    url: String,
    source: String,
    approval: String,
    legacy: bool,
}

impl Refresh {
    pub(super) fn fetch(self, cancel: &AtomicBool) -> BTreeMap<String, StreamGrant> {
        let mut results = BTreeMap::new();
        if let Ok(text) = fetch_text(&self.url, cancel) {
            for url in text
                .lines()
                .map(str::trim)
                .filter(|s| s.starts_with("http"))
            {
                if results.len() == self.missing.len()
                    || cancel.load(std::sync::atomic::Ordering::Acquire)
                {
                    break;
                }
                if http_url(url).is_err() {
                    continue;
                }
                let mut token = reference(&self.source, false, url);
                if self.legacy && !self.missing.contains(&token) {
                    // Plans saved before 4.4 used a URL-only digest. Only the
                    // authorized legacy adapter can restore those references.
                    token = format!("stream-{}", hex::encode(Sha256::digest(url.as_bytes())));
                }
                if self.missing.contains(&token) {
                    results.insert(
                        token,
                        StreamGrant {
                            source: self.source.clone(),
                            approval: self.approval.clone(),
                            local: false,
                            url: url.to_owned(),
                        },
                    );
                }
            }
        }
        results
    }
}

impl PlayerView {
    pub(super) fn refresh_streams(
        &self,
        registry: &Arc<PluginRegistry>,
        origin: Origin,
        input: &Value,
    ) -> Option<Refresh> {
        if origin == Origin::View {
            return None;
        }
        let missing: BTreeSet<_> = input["streams"]
            .as_array()
            .into_iter()
            .flatten()
            .chain(input.get("url"))
            .filter_map(Value::as_str)
            .filter(|s| is_reference(s) && !self.control.streams.contains_key(*s))
            .map(str::to_owned)
            .collect();
        if missing.is_empty() {
            return None;
        }
        let preference = self
            .control
            .policy
            .providers
            .get(Op::ChannelSearch.capability())
            .or_else(|| self.control.policy.providers.get("iptv.search"));
        let mut candidates = registry.plugins().filter_map(|manifest| {
            if preference.is_some_and(|id| *id != manifest.id) {
                return None;
            }
            let approval = self.tool_access(registry, &manifest.id, origin).ok()?;
            let search = manifest.tools.iter().find(|tool| {
                matches!(
                    registry.host_operation(&manifest.id, &approval, &tool.id),
                    Ok(Some(Op::ChannelSearch | Op::ChannelSearchMany))
                )
            })?;
            Some((
                manifest.id.clone(),
                approval,
                manifest.host_operation(&search.id).is_none(),
            ))
        });
        let (source, approval, legacy) = candidates.next()?;
        if candidates.next().is_some() {
            return None;
        }
        let stored = self.controller.plugin_preference(&approval)?;
        let url = serde_json::from_str::<Value>(&stored).ok()?["url"]
            .as_str()?
            .to_owned();
        Some(Refresh {
            missing,
            url,
            source,
            approval,
            legacy,
        })
    }

    pub(super) fn remember_streams(&mut self, grants: BTreeMap<String, StreamGrant>) {
        if self.control.streams.len() + grants.len() > 4096 {
            self.control.streams.clear();
        }
        self.control.streams.extend(grants);
    }

    pub(super) fn mask_streams(
        &mut self,
        id: &str,
        approval: &str,
        origin: Origin,
        data: &mut Value,
    ) -> Result<(), String> {
        let streams = data
            .get_mut("streams")
            .and_then(Value::as_array_mut)
            .ok_or("Expected streams")?;
        let mut grants = BTreeMap::new();
        for stream in streams {
            let url = stream.as_str().ok_or("Invalid stream")?;
            http_url(url).map_err(|_| "Invalid stream")?;
            let local = origin == Origin::View;
            let token = reference(id, local, url);
            grants.insert(
                token.clone(),
                StreamGrant {
                    source: id.to_owned(),
                    approval: approval.to_owned(),
                    local,
                    url: url.to_owned(),
                },
            );
            *stream = Value::String(token);
        }
        self.remember_streams(grants);
        Ok(())
    }

    pub(super) fn resolve_streams(
        &self,
        registry: &PluginRegistry,
        id: &str,
        origin: Origin,
        input: &mut Value,
    ) -> Result<(), String> {
        let resolve = |value: &mut Value| -> Result<(), String> {
            let url = value.as_str().ok_or("Missing URL")?;
            if url.starts_with("stream-") {
                let grant = self
                    .control
                    .streams
                    .get(url)
                    .ok_or("Search again to refresh stream references")?;
                let approval = self.tool_access(registry, &grant.source, origin)?;
                if !grant.permits(id, origin, &approval) {
                    return Err("Stream source authorization changed".into());
                }
                *value = Value::String(grant.url.clone());
            }
            http_url(value.as_str().ok_or("Missing URL")?)
                .map_err(|_| "Expected an HTTP(S) stream")?;
            Ok(())
        };
        if let Some(streams) = input.get_mut("streams").and_then(Value::as_array_mut) {
            for value in streams {
                resolve(value)?;
            }
        } else {
            resolve(&mut input["url"])?;
        }
        Ok(())
    }
}

#[test]
fn a_view_cannot_redeem_other_views_or_assistant_streams() {
    let mut grant = StreamGrant {
        source: "tv".into(),
        local: true,
        approval: "approved".into(),
        url: "https://example.org/one".into(),
    };
    assert!(grant.permits("tv", Origin::View, "approved"));
    assert!(!grant.permits("tv", Origin::View, "changed"));
    assert!(!grant.permits("other", Origin::View, "approved"));
    assert!(!grant.permits("tv", Origin::Assistant, "approved"));
    grant.local = false;
    assert!(!grant.permits("tv", Origin::View, "approved"));
    assert!(grant.permits("wall", Origin::Assistant, "approved"));
    assert!(grant.permits("stream", Origin::Plan, "approved"));
    assert!(!grant.permits("wall", Origin::Assistant, "changed"));
}

#[test]
fn invalid_streams_never_start_a_subscription_refresh() {
    use serde_json::json;
    let token = reference("org.sample", false, "https://example.org/live");
    assert!(validate(&json!({"url": token})).is_ok());
    assert!(validate(&json!({"streams":[token, "https://example.org/live"]})).is_ok());
    for value in [
        "stream-fake",
        "file:///unrelated",
        "https://user@example.org/",
    ] {
        assert!(validate(&json!({"url": value})).is_err());
        assert!(validate(&json!({"streams":[token, value]})).is_err());
    }
}

#[test]
fn references_are_opaque_and_scoped_to_the_origin_and_subscription() {
    let url = "https://example.org/tv?ticket=private";
    let token = reference("org.sample", false, url);
    assert!(is_reference(&token));
    assert!(!is_reference("stream-fake"));
    assert!(!token.contains("private"));
    assert_ne!(token, reference("org.other", false, url));
    assert_ne!(token, reference("org.sample", true, url));
    assert_eq!(token, reference("org.sample", false, url));
}
