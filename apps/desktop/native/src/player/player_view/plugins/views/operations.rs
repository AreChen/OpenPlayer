//! Foreground, same-package Wasm buttons. Tool approval is independent from
//! AI access. A guest cannot set the plugin ID, timeout or approval digest.
use super::{Arc, Context, Duration, Ordering, PlayerView, ViewEvent, Work, capability::Scope};
use futures_util::future::{Either, select};
use openplayer_plugin_sdk::ToolRequest;
use std::time::Instant;

impl PlayerView {
    pub(super) fn call_host_operation(
        &mut self,
        request: ToolRequest,
        scope: Scope,
        cx: &mut Context<Self>,
    ) {
        if !scope.valid(self) {
            self.guest_event(ViewEvent::Cancelled, cx);
            return;
        }
        let Some(view) = self.plugins.view.as_mut() else {
            return;
        };
        let id = view.plugin.clone();
        let approval = view.approval.clone();
        let work = Arc::new(Work::default());
        view.job = Some(work.clone());
        let timeout = Duration::from_secs(5);
        let deadline = Instant::now() + timeout;
        let timer = cx.background_executor().timer(timeout);
        let task =
            self.invoke_view_tool(id, approval, request, work.cancelled.clone(), deadline, cx);
        cx.spawn(async move |this, cx| {
            let outcome = select(task, timer).await;
            let event = match outcome {
                Either::Left((Ok(data), _)) => ViewEvent::Completed {
                    text: data.to_string(),
                },
                Either::Left((Err(_), _)) => ViewEvent::Failed,
                Either::Right(_) => {
                    work.cancelled.store(true, Ordering::Release);
                    ViewEvent::Cancelled
                }
            };
            let _ = this.update(cx, |this, cx| {
                let valid = scope.valid(this)
                    && !work.cancelled.load(Ordering::Acquire)
                    && Instant::now() < deadline;
                let Some(view) = this
                    .plugins
                    .view
                    .as_mut()
                    .filter(|s| s.job.as_ref().is_some_and(|job| Arc::ptr_eq(job, &work)))
                else {
                    return;
                };
                view.job = None;
                let event = if valid { event } else { ViewEvent::Cancelled };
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
