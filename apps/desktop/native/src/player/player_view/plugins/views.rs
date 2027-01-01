use super::PlayerView;
use crate::player::{
    locale, motion::Entrance, player_view::quick_open::address::AddressInput, ui_state::UiState,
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
mod capability;
mod clipboard;
pub(super) mod controls;
mod editor;
mod feed;
mod fields;
pub(super) mod index;
pub(in crate::player::player_view) mod library;
mod live;
mod operations;
mod panel;
#[cfg(all(test, windows))]
mod probe;
#[cfg(all(test, windows))]
mod probe_gallery;
mod queue;
mod wall;
mod window;
#[cfg(all(test, windows))]
pub(in crate::player::player_view) use probe::{
    probe_240, probe_extensions, probe_library_start, probe_views, probe_workspace,
};

#[derive(Default)]
struct Work {
    paused: AtomicBool,
    cancelled: Arc<AtomicBool>,
    progress: Arc<AtomicU8>,
    index_session: Option<(u64, bool)>,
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
    drafts: fields::Drafts,
    pending: VecDeque<PlaybackEvent>,
    queue_snapshot: Option<Vec<String>>,
    refresh_language: bool,
    working: bool,
    job: Option<Arc<Work>>,
    identity: Arc<()>,
    notice: Option<String>,
    entrance: Entrance<()>,
    wall: wall::Wall,
    page_scroll: Option<panel::PageScroll>,
    expanded: bool,
    collapsed: bool,
    width: f32,
    resizing: bool,
    live: live::Live,
    editor: Option<editor::Editor>,
    export_options: Option<openplayer_plugin_sdk::VideoExport>,
    export_page: ExportPage,
    export_draft: Option<editor::Draft>,
    sessions_allowed: bool,
    catalog: Option<library::Active>,
    library: Option<library::Library>,
    covers: BTreeMap<String, Arc<gpui::RenderImage>>,
    cover_batch: Arc<()>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ExportPage {
    Edit,
    Options,
    Queue,
}

impl Session {
    pub(super) fn playback_sidebar(&self, plugin: &str, action: &str) -> bool {
        self.plugin == plugin
            && self.action == action
            && !self.expanded
            && matches!(
                self.spec.placement,
                openplayer_plugin_sdk::Placement::Sidebar
                    | openplayer_plugin_sdk::Placement::Workspace
                    | openplayer_plugin_sdk::Placement::VideoExport
            )
    }

    pub(super) fn sidebar_visible(&self) -> bool {
        !self.collapsed
    }

    pub(super) fn show_sidebar(&mut self, toggle: bool) {
        self.collapsed = toggle && !self.collapsed;
        self.resizing = false;
    }

    fn sidebar_width(&self, viewport: f32) -> f32 {
        self.width.clamp(284., 640.).min((viewport - 24.).max(120.))
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(catalog) = &self.catalog {
            catalog.release_artwork();
        }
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
        let can_record = manifest
            .permissions
            .contains(&openplayer_plugin_sdk::Permission::Capture);
        let reads_captions = manifest
            .permissions
            .contains(&openplayer_plugin_sdk::Permission::SubtitleRead);
        let title = manifest
            .name
            .for_locale(locale::resolve_language(&self.ui.language))
            .to_owned();
        let Some(approval) = registry.approval_key(&plugin).map(str::to_owned) else {
            return;
        };
        let sessions_allowed = manifest
            .permissions
            .contains(&openplayer_plugin_sdk::Permission::VideoSessions);
        let catalog = (library::applies(manifest)
            && spec.placement == openplayer_plugin_sdk::Placement::Workspace)
            .then(|| {
                library::Active::new(&self.controller.plugin_directory(), manifest, &first_event)
            });
        let library = if library::applies(manifest) && catalog.is_none() {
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
        let state = if catalog.is_some()
            && matches!(first_event, ViewEvent::Open)
            && self
                .controller
                .plugin_preference("workspace.start")
                .is_some_and(|s| s == format!("{plugin}:last"))
        {
            self.controller
                .plugin_preference(&format!("workspace.last:{plugin}"))
                .unwrap_or_default()
        } else {
            String::new()
        };
        let mut live = live::Live::default();
        live.can_record = can_record;
        if spec.placement == openplayer_plugin_sdk::Placement::VideoExport {
            live.sync(&self.controller);
        }
        self.plugins.view = Some(Session {
            live,
            reads_captions,
            plugin,
            action,
            approval,
            title,
            page_scroll: None,
            editor: None,
            export_page: ExportPage::Edit,
            export_draft: None,
            export_options: (spec.placement == openplayer_plugin_sdk::Placement::VideoExport)
                .then(Default::default),
            expanded: matches!(
                spec.placement,
                openplayer_plugin_sdk::Placement::Workspace
                    | openplayer_plugin_sdk::Placement::VideoExport
            ) && (!self.ui.loaded
                || matches!(
                    first_event,
                    ViewEvent::BrowserOpen { .. } | ViewEvent::MediaSelection { .. }
                )),
            spec,
            state,
            components: vec![],
            controls: Default::default(),
            inputs: BTreeMap::new(),
            drafts: Default::default(),
            pending: VecDeque::new(),
            queue_snapshot: None,
            refresh_language: false,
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
            catalog,
            library,
            covers: Default::default(),
            cover_batch: Arc::new(()),
        });
        #[cfg(windows)]
        if self
            .plugins
            .view
            .as_ref()
            .is_some_and(|view| view.export_options.is_some())
            && self.plugins.compute_adapters.is_none()
        {
            self.refresh_compute_adapters(cx);
        }
        self.sync_export_editor(cx);
        self.open_guest_window(cx);
        if let ViewEvent::BrowserOpen { ref path, .. } = first_event
            && self.drop_export_files(&[path.into()], cx)
        {
            self.guest_event(ViewEvent::Open, cx);
        } else {
            self.guest_event(first_event, cx);
        }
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
                || state.queue_id() != old.queue_id()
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
        if let Some(job) = &view.job
            && let Some((media, private)) = job.index_session
            && (self.plugins.busy
                || media != self.controller.media_generation()
                || private != self.controller.control_blocked())
        {
            job.cancelled.store(true, Ordering::Release);
        }
        for event in events {
            if matches!(event, PlaybackEvent::Loaded | PlaybackEvent::Ended)
                && view.export_options.is_some()
            {
                view.live.sync(&self.controller);
                view.export_draft = None;
            }
            if !view.pending.contains(&event) {
                view.pending.push_back(event);
            }
        }
        self.next_guest_event(cx);
    }

    pub(in crate::player::player_view) fn guest_language_changed(&mut self) {
        let Some(view) = &mut self.plugins.view else {
            return;
        };
        if let Some(manifest) = self
            .plugins
            .registry
            .as_ref()
            .and_then(|r| r.plugin(&view.plugin))
        {
            view.title = manifest
                .name
                .for_locale(locale::resolve_language(&self.ui.language))
                .to_owned();
        }
        // Coalesce changes while the guest is working. The next request uses the latest locale.
        view.refresh_language = view.spec.localized;
    }

    fn next_guest_event(&mut self, cx: &mut Context<Self>) {
        if let Some(view) = &mut self.plugins.view
            && !view.working
            && view.job.is_none()
        {
            if std::mem::take(&mut view.refresh_language) {
                self.guest_event(ViewEvent::LanguageChanged, cx);
            } else if let Some(event) = view.pending.pop_front() {
                self.guest_event(ViewEvent::Playback { event }, cx);
            }
        }
    }

    fn guest_event(&mut self, event: ViewEvent, cx: &mut Context<Self>) {
        self.scoped_guest_event(event, None, cx);
    }

    fn scoped_guest_event(
        &mut self,
        event: ViewEvent,
        delivery: Option<capability::Scope>,
        cx: &mut Context<Self>,
    ) {
        let Some(registry) = self.plugins.registry.clone() else {
            return;
        };
        let click = matches!(event, ViewEvent::Click { .. } | ViewEvent::Open)
            .then(|| capability::Scope::capture(self));
        let selection = matches!(
            event,
            ViewEvent::MediaSelection { .. } | ViewEvent::BrowserOpen { .. }
        );
        if selection && self.controller.control_blocked() {
            return;
        }
        let revoked = selection.then(|| self.control.approval_epoch());
        let delivery = delivery.or_else(|| selection.then(|| capability::Scope::capture(self)));
        let Some(view) = &mut self.plugins.view else {
            return;
        };
        if view.working || view.job.is_some() {
            return;
        }
        if !matches!(event, ViewEvent::LanguageChanged)
            && let Some(scroll) = &view.page_scroll
        {
            scroll.take_selection();
        }
        if let ViewEvent::Click { id } = &event
            && view.disabled_action(id, cx)
        {
            return;
        }
        let Some(mut fields) = view.submit_fields(&event, cx) else {
            view.notice = Some(self.ui.label("plugins.invalidInput").into());
            cx.notify();
            return;
        };
        fields.extend(view.controls.values.clone());
        if view.export_options.is_some() {
            fields.insert("videoExport".into(), "true".into());
            if registry.plugin(&view.plugin).is_some_and(|m| {
                m.permissions
                    .contains(&openplayer_plugin_sdk::Permission::ClipboardWrite)
            }) && !self.controller.control_blocked()
            {
                let saved = self
                    .plugins
                    .exports
                    .list(&view.plugin, false)
                    .filter(|e| e.output.is_some())
                    .map(|e| e.id)
                    .collect::<Vec<_>>();
                fields.insert("savedExports".into(), serde_json::json!(saved).to_string());
            }
        }
        if let Some(manifest) = registry.plugin(&view.plugin) {
            fields.extend(super::forms::preferences(&self.controller, manifest));
        }
        if matches!(event, ViewEvent::Click { .. }) {
            view.notice = None;
        }
        let request = ViewRequest {
            action: view.action.clone(),
            chinese: matches!(
                locale::resolve_language(&self.ui.language),
                "zh-CN" | "zh-Hant"
            ),
            locale: view
                .spec
                .localized
                .then(|| locale::resolve_language(&self.ui.language).into()),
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
                _ if view.catalog.is_some() => None,
                Some(library) => library.data.clone(),
                None => self.controller.plugin_preference(&view.approval),
            },
        };
        let identity = view.identity.clone();
        let plugin = view.plugin.clone();
        let source = self.controller.plugin_media().map(|(_, s)| s.to_owned());
        view.working = true;
        let task = cx.background_executor().spawn(async move {
            ensure!(
                !revoked.is_some_and(|flag| flag.load(Ordering::Acquire)),
                "selection grant expired"
            );
            registry.dispatch_view(&plugin, request)
        });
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
                if delivery.is_some_and(|scope| !scope.valid(this)) {
                    this.guest_event(ViewEvent::Cancelled, cx);
                    return;
                }
                let result = response.and_then(|response| {
                    this.apply_guest_response(response, fields, source, click, cx)
                });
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

    fn read_view_diagnostics(
        &mut self,
        scope: capability::Scope,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        ensure!(
            scope.valid(self) && !self.controller.private_session(),
            "Diagnostics unavailable"
        );
        self.request_diagnostics(cx);
        let snapshot = self.diagnostics();
        if !snapshot.sampling || !self.ui.loaded {
            self.scoped_guest_event(
                ViewEvent::Completed {
                    text: serde_json::to_string(&snapshot)?,
                },
                Some(scope),
                cx,
            );
            return Ok(());
        }
        // A cold reader waits off the render thread for one sampling period.
        // An empty or partial reply is valid, e.g. while buffering.
        let registry = self
            .plugins
            .registry
            .clone()
            .context("Registry unavailable")?;
        let work = Arc::new(Work::default());
        self.plugins.view.as_mut().context("View closed")?.job = Some(work.clone());
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(950))
                .await;
            let _ = this.update(cx, |v, cx| {
                let valid = scope.valid(v)
                    && !v.controller.private_session()
                    && !work.cancelled.load(Ordering::Acquire)
                    && v.plugins
                        .registry
                        .as_ref()
                        .is_some_and(|reg| Arc::ptr_eq(reg, &registry));
                let Some(view) = v
                    .plugins
                    .view
                    .as_mut()
                    .filter(|view| view.job.as_ref().is_some_and(|j| Arc::ptr_eq(j, &work)))
                else {
                    return;
                };
                view.job = None;
                if valid
                    && registry.approval_key(&view.plugin) == Some(view.approval.as_str())
                    && v.controller.plugin_enabled(&view.approval, false)
                {
                    if let Ok(text) = serde_json::to_string(&v.diagnostics()) {
                        v.scoped_guest_event(ViewEvent::Completed { text }, Some(scope), cx);
                    } else {
                        v.guest_event(ViewEvent::Failed, cx);
                    }
                } else {
                    v.guest_event(ViewEvent::Cancelled, cx);
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    fn apply_guest_response(
        &mut self,
        response: ViewResponse,
        fields: BTreeMap<String, String>,
        source: Option<String>,
        click: Option<capability::Scope>,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        if matches!(
            response.command,
            Some(
                ViewCommand::CallCapability { .. }
                    | ViewCommand::InvokeTool { .. }
                    | ViewCommand::ReadDiagnostics {}
                    | ViewCommand::WriteClipboard { .. }
                    | ViewCommand::Queue { .. }
            )
        ) && !click.as_ref().is_some_and(|scope| scope.valid(self))
        {
            self.guest_event(ViewEvent::Cancelled, cx);
            return Ok(());
        }
        let click = if let Some(ViewCommand::Index { request }) = &response.command {
            let scope = click.context("Missing index gesture")?.for_index(request);
            if !scope.valid(self) || !self.index_granted() {
                self.guest_event(ViewEvent::Cancelled, cx);
                return Ok(());
            }
            Some(scope)
        } else {
            click
        };
        let view = self.plugins.view.as_mut().context("View closed")?;
        if view.library.is_some()
            || view.catalog.is_some()
            || matches!(
                response.command,
                Some(ViewCommand::Queue { .. } | ViewCommand::ReadDiagnostics {})
            )
        {
            ensure!(
                !self.plugins.busy
                    && self
                        .plugins
                        .registry
                        .as_ref()
                        .and_then(|r| r.approval_key(&view.plugin))
                        == Some(view.approval.as_str())
                    && self.controller.plugin_enabled(&view.approval, false),
                "View permission changed"
            );
        }
        if let Some(ViewCommand::Catalog { request }) = response.command {
            return self.catalog_command(*request, response.state, cx);
        }
        if view.refresh_inputs(&response.components, cx) {
            return Ok(());
        }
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
        if view.catalog.is_some() {
            view.request_artwork(
                self.private_covers.clone(),
                self.controller.private_session(),
                cx,
            );
        }
        let Some(command) = response.command else {
            return Ok(());
        };
        let work = Arc::new(Work::default());
        let exported = matches!(
            command,
            ViewCommand::Export { .. } | ViewCommand::ExportVideo { .. }
        );
        let mut listing_folder = None;
        let task = match command {
            ViewCommand::Queue { request } => return self.guest_queue(request, cx),
            ViewCommand::Cache { request } => {
                use openplayer_plugin_sdk::CacheRequest;
                ensure!(
                    !self.controller.private_session(),
                    "Cache unavailable in private playback"
                );
                ensure!(
                    self.plugins.registry.as_ref().is_some_and(
                        |r| r.approval_key(&view.plugin) == Some(view.approval.as_str())
                    ) && self.controller.plugin_enabled(&view.approval, false),
                    "Cache permission changed"
                );
                let dir = self
                    .controller
                    .plugin_directory()
                    .with_file_name("plugin-cache");
                let cache = openplayer_plugin_runtime::cache::Cache::plugin(&dir, &view.plugin);
                cx.background_executor().spawn(async move {
                    Ok(match request {
                        CacheRequest::Get { key } => serde_json::to_string(
                            &cache.get(&key)?.map(String::from_utf8).transpose()?,
                        )?,
                        CacheRequest::Put { key, value } => {
                            cache.put(&key, value.as_bytes())?;
                            "true".into()
                        }
                        CacheRequest::Remove { key } => {
                            cache.remove(&key)?;
                            "true".into()
                        }
                        CacheRequest::Clear => {
                            cache.clear()?;
                            "true".into()
                        }
                        CacheRequest::Usage => cache.usage()?.to_string(),
                    })
                })
            }
            ViewCommand::StreamCache { request } => {
                ensure!(
                    source.as_deref() == self.controller.plugin_media().map(|(_, s)| s),
                    "Stream changed"
                );
                return self.stream_cache(request, true, cx);
            }
            ViewCommand::WriteClipboard { content } => {
                ensure!(
                    self.plugins.registry.as_ref().is_some_and(
                        |r| r.approval_key(&view.plugin) == Some(view.approval.as_str())
                    ) && self.controller.plugin_enabled(&view.approval, false),
                    "Clipboard permission changed"
                );
                clipboard::write(content, &view.plugin, &self.plugins.exports, cx)?;
                self.guest_event(
                    ViewEvent::Completed {
                        text: String::new(),
                    },
                    cx,
                );
                return Ok(());
            }
            ViewCommand::ReadDiagnostics {} => {
                return self.read_view_diagnostics(click.context("Missing user click")?, cx);
            }
            ViewCommand::InvokeTool { request } => {
                self.call_host_operation(request, click.context("Missing user click")?, cx);
                return Ok(());
            }
            ViewCommand::CallCapability { request } => {
                self.call_local_capability(request, click.context("Missing user click")?, cx);
                return Ok(());
            }
            ViewCommand::Catalog { .. } => unreachable!(),
            ViewCommand::Index { request } => {
                return self.request_index(*request, click.context("Missing index gesture")?, cx);
            }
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
                if view.spec.placement == openplayer_plugin_sdk::Placement::Workspace {
                    view.expanded = false;
                    view.collapsed = true;
                }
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
            command @ (ViewCommand::Export { .. } | ViewCommand::ExportVideo { .. }) => {
                use openplayer_plugin_sdk::{ExportFormat, RecordingFormat, VideoExport};
                let source = source.context("Select a video")?;
                let options = match command {
                    ViewCommand::ExportVideo { options } => options,
                    ViewCommand::Export {
                        start_ms,
                        end_ms,
                        format,
                    } => {
                        let mut options =
                            view.export_options.clone().unwrap_or_else(|| VideoExport {
                                format: if format == RecordingFormat::Mkv {
                                    ExportFormat::Mkv
                                } else {
                                    ExportFormat::Mp4
                                },
                                ..Default::default()
                            });
                        ensure!(
                            format != RecordingFormat::Ts,
                            "Unsupported export container"
                        );
                        options.start_ms = start_ms;
                        options.end_ms = Some(end_ms);
                        options
                    }
                    _ => unreachable!(),
                };
                let job = super::exports::Job::current(
                    &self.controller,
                    self.plugins.catalog_playback.as_ref(),
                    &source,
                    (self.ui.duration * 1000.) as u64,
                    options,
                    work.progress.clone(),
                )?;
                if view.export_options.is_some() {
                    let plugin = view.plugin.clone();
                    let approval = view.approval.clone();
                    self.enqueue_export(&plugin, &approval, job, cx)?;
                    self.show_export_queue(cx);
                    return Ok(());
                }
                let work = work.clone();
                cx.background_executor().spawn(async move {
                    job.run(&crate::player::capture::export::Control {
                        cancelled: work.cancelled.clone(),
                        ..Default::default()
                    })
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
