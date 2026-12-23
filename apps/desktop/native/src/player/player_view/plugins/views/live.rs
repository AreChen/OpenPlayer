use super::*;
use crate::player::{
    capture::cache::Lease,
    controller::Controller,
    theme::Palette,
    widgets::{slider, text_button},
};
use gpui::{Div, div, px};
use openplayer_plugin_sdk::{
    CaptureSettings, CaptureSource, Permission, RecordingFormat, StreamCacheRequest as Request,
    StreamRange,
};

#[derive(Default)]
pub(super) struct Live {
    pub visible: bool,
    pub can_record: bool,
    lease: Option<Lease>,
    range: Option<StreamRange>,
    start: u64,
    end: u64,
}

impl Live {
    pub fn sync(&mut self, controller: &Controller) {
        self.lease = None;
        self.range = None;
        self.visible = controller
            .plugin_media()
            .is_some_and(|(mpv, _)| matches!(mpv.get_property::<bool>("seekable"), Ok(false)));
    }

    fn update(
        &mut self,
        controller: &mut Controller,
        request: Request,
    ) -> Result<Vec<StreamRange>> {
        match request {
            Request::Acquire => self.lease = Some(controller.acquire_stream_cache()?),
            Request::Release => {
                self.lease = None;
                self.range = None;
                return Ok(vec![]);
            }
            Request::Save { .. } => anyhow::bail!("Use save for this request"),
            Request::Query => {}
        }
        let ranges = self
            .lease
            .as_ref()
            .context("Enable stream cache first")?
            .ranges()
            .inspect_err(|_| {
                self.range = None;
                self.lease = None;
            })?;
        self.range = ranges.iter().max_by_key(|r| r.end_ms).copied();
        if let Some(r) = self.range {
            self.start = r.start_ms;
            self.end = r.end_ms.min(r.start_ms.saturating_add(30000));
        }
        Ok(ranges)
    }

    pub(super) fn panel(
        &self,
        ui: &UiState,
        p: Palette,
        recording: bool,
        busy: bool,
        cx: &Context<PlayerView>,
    ) -> Div {
        let button = |key: &'static str, op: Option<Request>| {
            text_button(key, ui.label(key), p, false).when(!busy, |el| {
                el.cursor_pointer()
                    .on_click(cx.listener(move |v, _, _, cx| {
                        let result = match op {
                            Some(op) => v.stream_cache(op, false, cx),
                            None => v.record_stream(cx),
                        };
                        if let Err(e) = result
                            && let Some(view) = &mut v.plugins.view
                        {
                            view.notice = Some(e.to_string());
                        }
                        cx.notify();
                    }))
            })
        };
        let row = || div().flex().items_center().gap_1().flex_wrap();
        let active = self.lease.is_some();
        let mut body = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap_2()
            .child(ui.label("plugins.liveExport"))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(p.muted)
                    .child(ui.label("plugins.liveExplain")),
            )
            .child(
                row()
                    .when(active, |r| {
                        r.child(button("plugins.liveRefresh", Some(Request::Query)))
                            .child(button("plugins.liveRelease", Some(Request::Release)))
                    })
                    .when(!active && !recording, |r| {
                        r.child(button("plugins.liveBuffer", Some(Request::Acquire)))
                    })
                    .when(self.can_record && !active, |r| {
                        r.child(button(
                            if recording {
                                "plugins.liveStop"
                            } else {
                                "plugins.liveRecord"
                            },
                            None,
                        ))
                    }),
            );
        if let Some(range) = self.range {
            let line = |id, key: &str, value: u64| {
                row()
                    .child(ui.label(key))
                    .child(slider(
                        id,
                        (value - range.start_ms) as f64,
                        (range.end_ms - range.start_ms) as f64,
                        p,
                        cx,
                    ))
                    .child(super::editor::timestamp(value))
            };
            body = body
                .child(format!(
                    "{} – {}",
                    super::editor::timestamp(range.start_ms),
                    super::editor::timestamp(range.end_ms)
                ))
                .child(line("live-in", "plugins.exportIn", self.start))
                .child(line("live-out", "plugins.exportOut", self.end))
                .child(row().child(button(
                    "plugins.liveSave",
                    Some(Request::Save {
                        start_ms: self.start,
                        end_ms: self.end,
                    }),
                )));
        } else if active {
            body = body.child(ui.label("plugins.liveWait"));
        }
        body
    }
}

impl PlayerView {
    pub(in crate::player) fn scrub_live(&mut self, kind: &str, value: f64, cx: &mut Context<Self>) {
        let Some(view) = &mut self.plugins.view else {
            return;
        };
        let live = &mut view.live;
        if let Some(range) = live.range {
            let pos = range
                .start_ms
                .saturating_add(value.round() as u64)
                .min(range.end_ms);
            if kind == "live-in" {
                live.start = pos.min(range.end_ms - 100);
                live.end = live
                    .end
                    .clamp(live.start + 100, live.start.saturating_add(30000));
            } else {
                live.end = pos.max(range.start_ms + 100);
                live.start = live
                    .start
                    .clamp(live.end.saturating_sub(30000), live.end - 100);
            }
            cx.notify();
        }
    }

    fn record_stream(&mut self, cx: &mut Context<Self>) -> Result<()> {
        let view = self.plugins.view.as_ref().context("View closed")?;
        let id = view.plugin.clone();
        ensure!(
            view.live.visible
                && view.live.can_record
                && self
                    .plugins
                    .registry
                    .as_ref()
                    .is_some_and(|r| self.is_plugin_enabled(r, &id)
                        && r.plugin(&id)
                            .is_some_and(|m| m.permissions.contains(&Permission::Capture))),
            "Missing capture permission"
        );
        if self.controller.recording_plugin() == Some(&id) {
            self.controller.stop_capture_recording();
            self.schedule_samples(cx);
            return Ok(());
        }
        let source = self
            .controller
            .plugin_media()
            .context("Stream ended")?
            .1
            .to_owned();
        self.start_recording(
            &id,
            Some(&source),
            RecordingFormat::Mkv,
            Default::default(),
            CaptureSettings {
                source: CaptureSource::Original,
                ..Default::default()
            },
            cx,
        )
    }

    pub(super) fn stream_cache(
        &mut self,
        op: Request,
        guest: bool,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let view = self.plugins.view.as_mut().context("View closed")?;
        ensure!(
            view.job.is_none()
                && !self.plugins.busy
                && self
                    .plugins
                    .registry
                    .as_ref()
                    .is_some_and(
                        |r| r.approval_key(&view.plugin) == Some(view.approval.as_str())
                            && self
                                .controller
                                .plugin_enabled(&view.approval, r.is_bundled(&view.plugin))
                            && r.plugin(&view.plugin)
                                .is_some_and(|m| m.permissions.contains(&Permission::Export)
                                    && m.permissions.contains(&Permission::PlaybackRead))
                    ),
            "Missing export permission"
        );
        view.notice = None;
        let Request::Save { start_ms, end_ms } = op else {
            let ranges = view.live.update(&mut self.controller, op)?;
            if guest {
                self.guest_event(
                    ViewEvent::Completed {
                        text: serde_json::to_string(&ranges)?,
                    },
                    cx,
                );
            }
            return Ok(());
        };
        let directory = self.controller.capture_options().output_directory()?;
        let lease = view.live.lease.take().context("Enable the cache first")?;
        view.live.range = None;
        let work = Arc::new(Work::default());
        let stop = work.cancelled.clone();
        view.job = Some(work.clone());
        let task = cx
            .background_executor()
            .spawn(async move { lease.save(&directory, start_ms, end_ms, &stop) });
        cx.spawn(async move |v, cx| {
            let result = task.await;
            let _ = v.update(cx, |v, cx| {
                let Some(view) = v
                    .plugins
                    .view
                    .as_mut()
                    .filter(|v| v.job.as_ref().is_some_and(|j| Arc::ptr_eq(j, &work)))
                else {
                    return;
                };
                view.job = None;
                let event = match result {
                    Ok(file) => {
                        view.notice = Some(file.display().to_string());
                        ViewEvent::Completed {
                            text: String::new(),
                        }
                    }
                    Err(_) if work.cancelled.load(Ordering::Acquire) => ViewEvent::Cancelled,
                    Err(err) => {
                        view.notice = Some(err.to_string());
                        ViewEvent::Failed
                    }
                };
                if guest {
                    v.guest_event(event, cx);
                } else {
                    v.next_guest_event(cx);
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }
}
