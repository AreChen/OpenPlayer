//! Local view-to-view calls. No server, external assistant or media grant is involved.
use super::{Context, PlayerView, ViewEvent, Work, locale};
use crate::plugins::PluginRegistry;
use futures_util::future::{Either, select};
use openplayer_plugin_sdk::{CapabilityRequest, ToolResult};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

const TIMEOUT: Duration = Duration::from_secs(5);

/// Pin authorization before running the caller's click handler, not just when
/// it returns. Check again after the provider and the caller's result handler.
pub(super) struct Scope {
    media: u64,
    blocked: bool,
    busy: bool,
    index_read: bool,
    revoked: Arc<AtomicBool>,
}

impl Scope {
    pub(super) fn capture(view: &PlayerView) -> Self {
        Self {
            media: view.controller.media_generation(),
            blocked: view.controller.control_blocked(),
            busy: view.plugins.busy,
            index_read: false,
            revoked: view.control.approval_epoch(),
        }
    }

    /// Permit reading a previously saved record during private playback.
    /// Still reject changes of session, privacy or plugin authorization.
    pub(super) fn for_index(mut self, request: &openplayer_plugin_sdk::IndexRequest) -> Self {
        use openplayer_plugin_sdk::IndexRequest;
        self.index_read = matches!(
            request,
            IndexRequest::Query { .. } | IndexRequest::Get { .. }
        );
        self
    }

    pub(super) fn valid(&self, view: &PlayerView) -> bool {
        !self.busy
            && !view.plugins.busy
            && self.current(
                view.controller.media_generation(),
                view.controller.control_blocked(),
            )
    }

    fn current(&self, media: u64, blocked: bool) -> bool {
        self.blocked == blocked
            && (!blocked || self.index_read)
            && !self.revoked.load(Ordering::Acquire)
            && self.media == media
    }
}

fn choose<'a>(
    mut eligible: impl Iterator<Item = &'a str>,
    preferred: Option<&str>,
) -> Option<&'a str> {
    if let Some(id) = preferred {
        return eligible.find(|p| *p == id);
    }
    let first = eligible.next()?;
    eligible.next().is_none().then_some(first)
}

impl PlayerView {
    fn local_provider<'a>(
        &self,
        registry: &'a PluginRegistry,
        caller: &str,
        request: &CapabilityRequest,
    ) -> Option<(&'a str, &'a str)> {
        let preferred = request
            .provider
            .as_ref()
            .or_else(|| self.control.policy.providers.get(&request.capability));
        let eligible = registry
            .plugins()
            .filter(|m| {
                self.is_plugin_enabled(registry, &m.id)
                    && registry.supports_local_capability(caller, &m.id, &request.capability)
            })
            .map(|m| m.id.as_str());
        let id = choose(eligible, preferred.map(String::as_str))?;
        Some((id, registry.approval_key(id)?))
    }

    pub(super) fn call_local_capability(
        &mut self,
        request: CapabilityRequest,
        scope: Scope,
        cx: &mut Context<Self>,
    ) {
        let (Some(view), Some(registry)) = (&self.plugins.view, self.plugins.registry.clone())
        else {
            return;
        };
        if !scope.valid(self)
            || !self.is_plugin_enabled(&registry, &view.plugin)
            || registry.approval_key(&view.plugin) != Some(view.approval.as_str())
        {
            self.guest_event(ViewEvent::Cancelled, cx);
            return;
        }
        let Some((provider, key)) = self.local_provider(&registry, &view.plugin, &request) else {
            if let Some(view) = &mut self.plugins.view {
                view.notice = Some(self.ui.label("plugins.capabilityUnavailable").into());
            }
            self.guest_event(ViewEvent::Failed, cx);
            return;
        };
        let caller = view.plugin.clone();
        let approval = view.approval.clone();
        let provider_id = provider.to_owned();
        let provider = provider_id.clone();
        let key = key.to_owned();
        let language = locale::resolve_language(&self.ui.language);
        let work = Arc::new(Work::default());
        let Some(view) = &mut self.plugins.view else {
            return;
        };
        view.job = Some(work.clone());
        let deadline = Instant::now() + TIMEOUT;
        let cancelled = work.cancelled.clone();
        let revoked = scope.revoked.clone();
        let worker = registry.clone();
        let mut task = cx.background_executor().spawn(async move {
            if cancelled.load(Ordering::Acquire)
                || revoked.load(Ordering::Acquire)
                || Instant::now() >= deadline
            {
                return ViewEvent::Cancelled;
            }
            match worker
                .dispatch_local_capability(&caller, &approval, &provider, &key, &request, language)
            {
                Ok(ToolResult::Cancelled) => ViewEvent::Cancelled,
                Ok(ToolResult::Succeeded { output }) => ViewEvent::Completed {
                    text: output.to_string(),
                },
                _ => ViewEvent::Failed,
            }
        });
        cx.spawn(async move |this, cx| {
            // Do not block the UI on a guest. A late result is discarded even
            // if the bounded Wasmi invocation outlives its receiver.
            let result = loop {
                if work.cancelled.load(Ordering::Acquire) || scope.revoked.load(Ordering::Acquire) {
                    break ViewEvent::Cancelled;
                }
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    break ViewEvent::Failed;
                }
                let timer = cx
                    .background_executor()
                    .timer(left.min(Duration::from_millis(80)));
                if let Either::Left((result, _)) = select(&mut task, timer).await {
                    break if Instant::now() < deadline {
                        result
                    } else {
                        ViewEvent::Failed
                    };
                }
            };
            let _ = this.update(cx, |this, cx| {
                // Approval digests are immutable within one registry snapshot.
                let valid = scope.valid(this)
                    && !work.cancelled.load(Ordering::Acquire)
                    && this
                        .plugins
                        .registry
                        .as_ref()
                        .is_some_and(|live| Arc::ptr_eq(live, &registry))
                    && this
                        .plugins
                        .view
                        .as_ref()
                        .is_some_and(|v| this.is_plugin_enabled(&registry, &v.plugin))
                    && this.is_plugin_enabled(&registry, &provider_id);
                let Some(view) = this
                    .plugins
                    .view
                    .as_mut()
                    .filter(|v| v.job.as_ref().is_some_and(|job| Arc::ptr_eq(job, &work)))
                else {
                    return;
                };
                view.job = None;
                let event = if valid { result } else { ViewEvent::Cancelled };
                if matches!(event, ViewEvent::Failed) {
                    view.notice = Some(this.ui.label("plugins.capabilityFailed").into());
                }
                let delivery = matches!(event, ViewEvent::Completed { .. }).then_some(scope);
                this.scoped_guest_event(event, delivery, cx);
                cx.notify();
            });
        })
        .detach();
    }
}

#[test]
fn late_output_cannot_cross_media_permissions_or_private_sessions() {
    let mut scope = Scope {
        media: 5,
        blocked: false,
        busy: false,
        index_read: false,
        revoked: Arc::default(),
    };
    assert!(scope.current(5, false));
    assert!(!scope.current(6, false));
    assert!(!scope.current(5, true));
    scope.blocked = true;
    assert!(!scope.current(5, false));
    assert!(!scope.current(5, true));
    scope = scope.for_index(&openplayer_plugin_sdk::IndexRequest::Query {
        collection: "terms".into(),
        query: Default::default(),
    });
    assert!(scope.current(5, true));
    assert!(!scope.current(5, false));
    scope = scope.for_index(&openplayer_plugin_sdk::IndexRequest::ClearSource {
        collection: "terms".into(),
        source: "demo".into(),
    });
    assert!(!scope.current(5, true));
    scope.blocked = false;
    scope.revoked.store(true, Ordering::Release);
    assert!(!scope.current(5, false));
}

#[test]
fn requires_an_explicit_choice_for_multiple_providers_and_never_falls_back() {
    let available = ["first", "second"];
    assert_eq!(choose(available.into_iter(), None), None);
    assert_eq!(
        choose(available.into_iter(), Some("second")),
        Some("second")
    );
    assert_eq!(choose(available.into_iter(), Some("revoked")), None);
    assert_eq!(choose(["first"].into_iter(), None), Some("first"));
}
