use super::PlayerView;
use crate::player::{
    capture::Excerpt, locale, motion::Entrance, player_view::quick_open::address::AddressInput,
    ui_state::UiState,
};
use anyhow::{Context as _, Result, ensure};
use gpui::{Context, Entity, prelude::*};
use openplayer_plugin_runtime::network;
use openplayer_plugin_sdk::{
    Component, PlaybackContext, PlaybackEvent, View, ViewCommand, ViewEvent, ViewRequest,
    ViewResponse,
};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU8, Ordering},
    },
    time::Duration,
};
pub(super) mod controls;
mod feed;
pub(super) mod library;
mod panel;
#[cfg(all(test, windows))]
mod probe;
mod wall;
mod window;
#[cfg(all(test, windows))]
pub(in crate::player::player_view) use probe::{probe_240, probe_extensions, probe_views};

#[derive(Default)]
struct Work {
    cancelled: AtomicBool,
    progress: Arc<AtomicU8>,
}

pub(in crate::player::player_view) struct Session {
    pub(super) plugin: String,
    pub(super) reads_captions: bool,
    action: String,
    approval: String,
    title: String,
    spec: View,
    state: String,
    components: Vec<Component>,
    controls: controls::Form,
    inputs: BTreeMap<String, Entity<AddressInput>>,
    pending: VecDeque<PlaybackEvent>,
    working: bool,
    job: Option<Arc<Work>>,
    identity: Arc<()>,
    notice: Option<String>,
    entrance: Entrance<()>,
    wall: wall::Wall,
    collapsed: bool,
    width: f32,
    resizing: bool,
    sessions_allowed: bool,
    library: Option<library::Library>,
    covers: BTreeMap<String, Arc<gpui::RenderImage>>,
    cover_batch: Arc<()>,
}

impl Session {
    fn sidebar_width(&self, viewport: f32) -> f32 {
        self.width.clamp(284., 640.).min((viewport - 24.).max(120.))
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(work) = &self.job {
            work.cancelled.store(true, Ordering::Relaxed);
        }
    }
}

impl PlayerView {
    pub(in crate::player::player_view) fn drag_sidebar(
        &mut self,
        x: f32,
        width: f32,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(s) = self.plugins.view.as_mut().filter(|v| v.resizing) else {
            return false;
        };
        let next = (width - x - 8.)
            .round()
            .clamp(284., 640_f32.min(width - 24.).max(284.));
        if s.width != next {
            s.width = next;
            cx.notify();
        }
        true
    }

    pub(in crate::player::player_view) fn finish_sidebar(&mut self) {
        if let Some(s) = &mut self.plugins.view
            && std::mem::take(&mut s.resizing)
            && !self.controller.private_session()
        {
            self.controller
                .save_plugin_preference(&format!("sidebar:{}", s.plugin), s.width.to_string());
        }
    }

    pub(super) fn open_guest_view(
        &mut self,
        plugin: String,
        action: String,
        spec: View,
        first_event: ViewEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(registry) = &self.plugins.registry else {
            return;
        };
        let Some(manifest) = registry.plugin(&plugin) else {
            return;
        };
        let reads_captions = manifest
            .permissions
            .contains(&openplayer_plugin_sdk::Permission::SubtitleRead);
        let title = manifest
            .name
            .get(locale::resolve_language(&self.ui.language) == "zh-CN")
            .to_owned();
        let Some(approval) = registry.approval_key(&plugin).map(str::to_owned) else {
            return;
        };
        let sessions_allowed = manifest
            .permissions
            .contains(&openplayer_plugin_sdk::Permission::VideoSessions);
        let library = if library::applies(manifest) {
            let mut data =
                match library::Library::load(&self.controller.plugin_directory(), &plugin) {
                    Ok(data) => data,
                    Err(error) => {
                        self.plugins.message = Some(error.to_string());
                        cx.notify();
                        return;
                    }
                };
            if let ViewEvent::BrowserOpen { path, folder: true } = &first_event {
                data.selected = std::path::Path::new(path)
                    .canonicalize()
                    .ok()
                    .filter(|p| p.is_dir())
                    .map(|resolved| (path.clone(), resolved));
            }
            Some(data)
        } else {
            None
        };
        let width = self
            .controller
            .plugin_preference(&format!("sidebar:{plugin}"))
            .and_then(|s| s.parse::<u16>().ok())
            .map(f32::from)
            .unwrap_or(348.)
            .clamp(284., 640.);
        self.close_playback_control_popup();
        self.send("closeSettings", serde_json::Value::Null, cx);
        self.send("closePanels", serde_json::Value::Null, cx);
        self.plugins.view = Some(Session {
            reads_captions,
            plugin,
            action,
            approval,
            title,
            spec,
            state: String::new(),
            components: vec![],
            controls: Default::default(),
            inputs: BTreeMap::new(),
            pending: VecDeque::new(),
            working: false,
            job: None,
            identity: Arc::new(()),
            notice: None,
            entrance: Entrance::default(),
            wall: Default::default(),
            collapsed: false,
            width,
            resizing: false,
            sessions_allowed,
            library,
            covers: Default::default(),
            cover_batch: Arc::new(()),
        });
        self.open_guest_window(cx);
        self.guest_event(first_event, cx);
    }

    pub(in crate::player::player_view) fn guest_events(
        &self,
        state: &UiState,
    ) -> Vec<PlaybackEvent> {
        let Some(view) = &self.plugins.view else {
            return Vec::new();
        };
        use PlaybackEvent::*;
        let old = &self.ui;
        let mut events = Vec::new();
        let mut add = |event| {
            if view.spec.events.contains(&event) {
                events.push(event);
            }
        };
        if old.loaded && !state.loaded {
            add(Ended);
        }
        if state.loaded {
            if !old.loaded
                || state.queue_index != old.queue_index
                || state.media.as_ref().map(|m| &m.name) != old.media.as_ref().map(|m| &m.name)
            {
                add(Loaded);
            } else if state.timeline_generation != old.timeline_generation {
                add(Seek);
            }
            if old.playing != state.playing {
                add(if state.playing { Play } else { Pause });
            }
            if !Arc::ptr_eq(&old.tracks, &state.tracks) && old.tracks != state.tracks {
                add(TracksChanged);
            }
        }
        events
    }

    pub(in crate::player::player_view) fn deliver_guest_events(
        &mut self,
        events: Vec<PlaybackEvent>,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = &mut self.plugins.view else {
            return;
        };
        for event in events {
            if !view.pending.contains(&event) {
                view.pending.push_back(event);
            }
        }
        self.next_guest_event(cx);
    }

    fn next_guest_event(&mut self, cx: &mut Context<Self>) {
        if let Some(view) = &mut self.plugins.view
            && !view.working
            && view.job.is_none()
            && let Some(event) = view.pending.pop_front()
        {
            self.guest_event(ViewEvent::Playback { event }, cx);
        }
    }

    fn guest_event(&mut self, event: ViewEvent, cx: &mut Context<Self>) {
        let Some(registry) = self.plugins.registry.clone() else {
            return;
        };
        let Some(view) = &mut self.plugins.view else {
            return;
        };
        if view.working || view.job.is_some() {
            return;
        }
        let mut fields: BTreeMap<_, _> = view
            .inputs
            .iter()
            .filter_map(|(id, field)| {
                Some((id.clone(), field.read(cx).unmarked_text()?.to_owned()))
            })
            .collect();
        if fields.len() != view.inputs.len() || fields.values().any(|s| s.len() > 4096) {
            view.notice = Some(self.ui.label("plugins.invalidInput").into());
            cx.notify();
            return;
        }
        fields.extend(view.controls.values.clone());
        if let Some(manifest) = registry.plugin(&view.plugin) {
            fields.extend(super::forms::preferences(&self.controller, manifest));
        }
        if matches!(event, ViewEvent::Click { .. }) {
            view.notice = None;
        }
        let request = ViewRequest {
            action: view.action.clone(),
            chinese: locale::resolve_language(&self.ui.language) == "zh-CN",
            event,
            playback: Some(PlaybackContext {
                loaded: self.ui.loaded,
                paused: !self.ui.playing,
                position_ms: (self.ui.position * 1000.) as u64,
                duration_ms: (self.ui.duration * 1000.) as u64,
                ..Default::default()
            }),
            fields: fields.clone(),
            state: view.state.clone(),
            preference: match &view.library {
                Some(library) => library.data.clone(),
                None => self.controller.plugin_preference(&view.approval),
            },
        };
        let identity = view.identity.clone();
        let plugin = view.plugin.clone();
        let source = self.controller.plugin_media().map(|(_, s)| s.to_owned());
        view.working = true;
        let task = cx
            .background_executor()
            .spawn(async move { registry.dispatch_view(&plugin, request) });
        cx.spawn(async move |this, cx| {
            let response = task.await;
            let _ = this.update(cx, |this, cx| {
                let Some(view) = this
                    .plugins
                    .view
                    .as_mut()
                    .filter(|v| Arc::ptr_eq(&identity, &v.identity))
                else {
                    return;
                };
                view.working = false;
                let result = response
                    .and_then(|response| this.apply_guest_response(response, fields, source, cx));
                if let Err(error) = result
                    && let Some(view) = &mut this.plugins.view
                {
                    view.notice = Some(error.to_string());
                }
                this.next_guest_event(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn apply_guest_response(
        &mut self,
        response: ViewResponse,
        fields: BTreeMap<String, String>,
        source: Option<String>,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let view = self.plugins.view.as_mut().context("View closed")?;
        if view.library.is_some() {
            ensure!(
                !self.plugins.busy
                    && self
                        .plugins
                        .registry
                        .as_ref()
                        .and_then(|r| r.approval_key(&view.plugin))
                        == Some(view.approval.as_str())
                    && self.controller.plugin_enabled(&view.approval, false),
                "Library permission changed"
            );
        }
        let mut inputs = BTreeMap::new();
        for item in &response.components {
            if let Component::Input { id, value, .. } = item {
                let input = view
                    .inputs
                    .remove(id)
                    .filter(|_| fields.get(id) == Some(value))
                    .unwrap_or_else(|| cx.new(|cx| AddressInput::new(value.clone(), cx)));
                inputs.insert(id.clone(), input);
            }
        }
        view.inputs = inputs;
        view.controls.refresh(&response.components);
        #[cfg(windows)]
        let scan = response.components.iter().any(|c|matches!(c, Component::Control(control) if matches!(control.widget,openplayer_plugin_sdk::Widget::DevicePicker{..})));
        view.components = response.components;
        view.state = response.state;
        #[cfg(windows)]
        if scan && self.plugins.compute_adapters.is_none() {
            let view = cx.weak_entity();
            cx.defer(move |cx| {
                let _ = view.update(cx, |this, cx| this.refresh_compute_adapters(cx));
            });
        }
        if let Some(data) = response.save
            && !self.controller.private_session()
        {
            if let Some(library) = &mut view.library {
                library.save(&self.controller.plugin_directory(), &view.plugin, data)?;
            } else {
                self.controller.save_plugin_preference(&view.approval, data);
            }
        }
        if view.library.is_some()
            && !self.controller.private_session()
            && self
                .plugins
                .registry
                .as_ref()
                .and_then(|r| r.plugin(&view.plugin))
                .is_some_and(|m| {
                    m.permissions
                        .contains(&openplayer_plugin_sdk::Permission::FrameRead)
                })
        {
            view.request_posters(self.private_covers.clone(), cx);
        }
        let Some(command) = response.command else {
            return Ok(());
        };
        let work = Arc::new(Work::default());
        let exported = matches!(command, ViewCommand::Export { .. });
        let mut listing_folder = None;
        let task = match command {
            ViewCommand::ListMedia {
                folder,
                offset,
                limit,
            } => {
                ensure!(
                    !self.controller.private_session(),
                    "Private library scan disabled"
                );
                let selected = view
                    .library
                    .as_ref()
                    .and_then(|l| l.selected.as_ref())
                    .context("Select a library folder")?;
                ensure!(folder == selected.0, "Select this folder before scanning");
                let path = selected.1.clone();
                let history = if self
                    .plugins
                    .registry
                    .as_ref()
                    .and_then(|r| r.plugin(&view.plugin))
                    .is_some_and(|m| {
                        m.permissions
                            .contains(&openplayer_plugin_sdk::Permission::PlaybackRead)
                    }) {
                    self.controller.plugin_history()
                } else {
                    Arc::default()
                };
                listing_folder = Some(path.clone());
                let work = work.clone();
                cx.background_executor().spawn(async move {
                    let list = library::scan(&path, offset, limit, &history, &work.cancelled)?;
                    Ok(serde_json::to_string(&list)?)
                })
            }
            ViewCommand::PlayMedia { id } => {
                let path = view
                    .library
                    .as_ref()
                    .context("Library not available")?
                    .resolve(&id)?;
                self.controller
                    .open_ordered(vec![path.to_string_lossy().into_owned()], false)?;
                self.after_command(cx);
                return Ok(());
            }
            ViewCommand::Sessions { command } => return self.session_command(command, cx),
            ViewCommand::Seek { milliseconds } => {
                ensure!(
                    self.ui.loaded
                        && self.controller.plugin_media().map(|(_, s)| s) == source.as_deref(),
                    "The video changed"
                );
                self.playback(
                    openplayer_core::PlaybackCommand::SeekTo(milliseconds as f64 / 1000.),
                    cx,
                );
                return Ok(());
            }
            ViewCommand::Transcript => {
                ensure!(
                    self.controller
                        .plugin_local_video()
                        .is_some_and(|(_, s)| Some(s) == source.as_deref()),
                    "The video changed"
                );
                let input = self.plugins.studio.transcript_input(
                    &self.controller,
                    self.ui.subtitle_delay,
                    self.ui.label("plugins.noTranscript").to_string(),
                )?;
                cx.background_executor()
                    .spawn(async move { Ok(serde_json::to_string(&input.lines()?)?) })
            }
            ViewCommand::PlayStream { url } => {
                network::http_url(&url)?;
                self.send("submitStream", serde_json::Value::String(url), cx);
                return Ok(());
            }
            ViewCommand::FetchText { field } => {
                let url = fields.get(&field).context("Missing field")?.clone();
                let work = work.clone();
                cx.background_executor()
                    .spawn(async move { network::fetch_text(&url, &work.cancelled) })
            }
            ViewCommand::Export {
                start_ms,
                end_ms,
                format,
            } => {
                let source = source.context("Select a local video")?;
                ensure!(
                    self.controller
                        .plugin_local_video()
                        .is_some_and(|(_, s)| s == source),
                    "The video changed"
                );
                let directory = self.controller.capture_options().output_directory()?;
                let range = Excerpt {
                    start_ms,
                    end_ms,
                    progress: work.progress.clone(),
                };
                let work = work.clone();
                cx.background_executor().spawn(async move {
                    range
                        .export(source.as_ref(), &directory, format, &work.cancelled)
                        .map(|path| path.display().to_string())
                })
            }
        };
        view.job = Some(work.clone());
        let progress = work.clone();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(150))
                    .await;
                if this
                    .update(cx, |this, cx| {
                        let active = this
                            .plugins
                            .view
                            .as_ref()
                            .and_then(|v| v.job.as_ref())
                            .is_some_and(|job| Arc::ptr_eq(job, &progress));
                        if active {
                            cx.notify();
                        }
                        active
                    })
                    .ok()
                    != Some(true)
                {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                let Some(view) = &mut this.plugins.view else {
                    return;
                };
                if !view.job.as_ref().is_some_and(|job| Arc::ptr_eq(job, &work)) {
                    return;
                }
                view.job = None;
                let result = result.and_then(|text| {
                    if let Some(folder) = listing_folder {
                        ensure!(
                            !this.controller.private_session()
                                && !work.cancelled.load(Ordering::Relaxed),
                            "Cancelled"
                        );
                        let list = serde_json::from_str(&text)?;
                        view.library
                            .as_mut()
                            .context("Library closed")?
                            .remember(&folder, &list)?;
                    }
                    Ok(text)
                });
                let event = if work.cancelled.load(Ordering::Relaxed) {
                    ViewEvent::Cancelled
                } else {
                    match result {
                        Ok(text) if exported => {
                            view.notice = Some(text);
                            ViewEvent::Completed {
                                text: String::new(),
                            }
                        }
                        Ok(text) => ViewEvent::Completed { text },
                        Err(err) => {
                            view.notice = Some(err.to_string());
                            ViewEvent::Failed
                        }
                    }
                };
                this.guest_event(event, cx);
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }
}
