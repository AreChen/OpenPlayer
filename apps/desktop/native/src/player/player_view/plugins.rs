mod automation;
mod capture;
mod center;
mod exports;
mod install;
mod job;
mod models;
pub(in crate::player) mod speech;
mod studio;
#[cfg(all(test, windows))]
pub(super) use studio::probe_studio;
mod extensions;
mod forms;
#[cfg(windows)]
pub(super) mod frame_generation;
pub(super) mod playback_controls;
pub(in crate::player) mod preferences;
#[cfg(all(test, windows))]
pub(super) use playback_controls::probe_panel_open;
mod settings;
mod tracks;
mod updates;
pub(super) mod views;
#[cfg(all(test, windows))]
pub(super) use views::{
    probe_240, probe_extensions, probe_library_start, probe_views, probe_workspace,
};

#[cfg(windows)]
pub(super) use frame_generation::EffectChoice;
use playback_controls::PlaybackControlPopup;

use std::{collections::BTreeMap, sync::Arc};

use anyhow::Result;
use gpui::Context;
use openplayer_plugin_sdk::{ImageFormat, RecordingEncoding, SubtitleStyleSetting};
use serde_json::Value;

use super::PlayerView;
#[cfg(windows)]
use crate::player::video::{ComputeAdapter, VideoEffect};
use crate::{
    player::motion::Entrance,
    plugins::{HostAction, PlaybackContext, PluginRegistry},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ActionOrigin {
    Settings,
    Playback,
    Tracks,
    Startup,
}

#[derive(Default)]
pub(super) struct PluginPanel {
    exports: exports::Queue,
    catalog_playback: Option<views::library::Playing>,
    center: center::Center,
    pending_tab: Option<u8>,
    service_job: Option<job::Task>,
    studio: studio::Studio,
    model_transfer: Option<models::Transfer>,
    pub(super) view: Option<views::Session>,
    pub(super) registry: Option<Arc<PluginRegistry>>,
    pub(super) busy: bool,
    message: Option<String>,
    expanded_plugin: Option<String>,
    detail_motion: BTreeMap<String, settings::DetailMotion>,
    #[cfg(windows)]
    detail_tick: Option<gpui::Task<()>>,
    updates: BTreeMap<String, updates::UpdateStatus>,
    playback_control_popup: Option<PlaybackControlPopup>,
    playback_popup_entrance: Entrance<PlaybackControlPopup>,
    active_track_plugin: Option<String>,
    track_notice: Option<String>,
    form: forms::Editor,
    capture_notice: Option<(String, bool)>,
    screenshot_pending: bool,
    #[cfg(windows)]
    frame_generation: frame_generation::Providers,
    #[cfg(windows)]
    neural_rendering: frame_generation::Providers,
    #[cfg(windows)]
    enhancement_start: Option<frame_generation::Startup>,
    #[cfg(windows)]
    last_enhancement_selection: Option<VideoEffect>,
    #[cfg(windows)]
    compute_adapters: Option<Result<Vec<ComputeAdapter>, String>>,
    #[cfg(windows)]
    compute_adapters_scan: Option<gpui::Task<()>>,
    #[cfg(windows)]
    enhancement_support: Option<bool>,
}

impl PluginPanel {
    pub(super) fn needs_discovery(&self) -> bool {
        self.registry.is_none() && !self.busy
    }

    #[cfg(windows)]
    fn retain_video_effects(&mut self, keep: impl Fn(&frame_generation::Panel) -> bool) {
        for panel in [&mut self.frame_generation, &mut self.neural_rendering] {
            panel.retain(&keep);
        }
    }
}
impl PlayerView {
    fn plugin_panel_background(&self, id: &str) -> gpui::Rgba {
        let global = self.palette.playback_panel;
        let opacity = self
            .plugins
            .registry
            .as_ref()
            .and_then(|r| r.plugin(id))
            .and_then(|m| m.panel_opacity);
        gpui::Rgba {
            a: opacity.unwrap_or(global.a),
            ..global
        }
    }

    pub(in crate::player) fn go_to_plugin_tab(&mut self, tab: u8, cx: &mut Context<Self>) {
        self.plugins.studio.close_panel();
        self.plugins.view = None;
        if self.plugins.registry.is_some() {
            self.center_command(&serde_json::json!(["tab", tab.to_string()]), cx);
        } else {
            self.plugins.pending_tab = Some(tab);
        }
    }

    pub(super) fn load_plugins(&mut self, cx: &mut Context<Self>) {
        if self.plugins.busy {
            return;
        }
        self.plugins.busy = true;
        self.plugins.message = None;
        self.plugins.updates.clear();
        let directory = self.controller.plugin_directory();
        let task = cx
            .background_executor()
            .spawn(async move { PluginRegistry::load(&directory) });
        cx.spawn(async move |view, cx| {
            let registry = task.await;
            let _ = view.update(cx, |view, cx| {
                view.plugins.busy = false;
                view.replace_plugin_registry(registry, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn reload_themes(&mut self, cx: &mut Context<Self>) {
        let Some(registry) = &self.plugins.registry else {
            return;
        };
        let language = crate::player::locale::resolve_language(&self.ui.language);
        let installed = registry
            .plugins()
            .filter_map(|m| {
                let bundle = registry.theme(&m.id)?;
                self.is_plugin_enabled(registry, &m.id).then(|| {
                    crate::player::ui_state::Theme::new(&m.id, m.name.for_locale(language), bundle)
                })
            })
            .collect();
        self.controller.replace_themes(installed);
        self.apply(self.controller.snapshot(), cx, true);
    }

    pub(super) fn replace_plugin_registry(
        &mut self,
        registry: PluginRegistry,
        cx: &mut Context<Self>,
    ) {
        #[cfg(windows)]
        self.plugins.retain_video_effects(|panel| {
            registry.approval_key(&panel.plugin) == Some(&panel.approval)
        });
        if let Some(id) = self.controller.recording_plugin()
            && self
                .plugins
                .registry
                .as_ref()
                .and_then(|old| old.approval_key(id))
                != registry.approval_key(id)
        {
            self.controller.stop_capture_recording();
        }
        if self
            .plugins
            .expanded_plugin
            .as_ref()
            .is_some_and(|id| registry.plugin(id).is_none())
        {
            self.plugins.expanded_plugin = None;
        }
        self.plugins
            .updates
            .retain(|_, status| !matches!(status, updates::UpdateStatus::Checking));
        self.plugins.view = None;
        if !self.plugins.studio.id.is_empty()
            && self
                .plugins
                .registry
                .as_ref()
                .and_then(|r| r.approval_key(&self.plugins.studio.id))
                != registry.approval_key(&self.plugins.studio.id)
        {
            self.plugins.model_transfer = None;
            self.plugins.studio.revoke();
        }
        self.plugins.center.init(
            self.controller.plugin_preference(center::SOURCES),
            self.controller.plugin_preference("market:favorites"),
        );
        self.plugins.service_job = None;
        self.plugins.restore_catalog_updates(&registry);
        let first_load = self.plugins.registry.is_none();
        if let Some(old) = &self.plugins.registry {
            for plugin in old.plugins().filter(|m| views::library::applies(m)) {
                if registry.approval_key(&plugin.id) != old.approval_key(&plugin.id) {
                    views::library::cancel_jobs(&self.controller.plugin_directory(), &plugin.id);
                }
            }
        }
        self.market_registry_changed(&registry);
        self.plugins.registry = Some(Arc::new(registry));
        self.preferences.invalidate();
        self.reload_themes(cx);
        if first_load {
            let plugins = self.controller.plugin_directory();
            cx.background_executor()
                .spawn(async move {
                    openplayer_plugin_runtime::cache::Cache::maintain(
                        &plugins.with_file_name("plugin-cache"),
                        &plugins.with_file_name("market-state"),
                    );
                })
                .detach();
        }
        #[cfg(windows)]
        let staging = std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from);
        #[cfg(not(windows))]
        let staging = dirs::cache_dir();
        if first_load
            && crate::distribution::current().direct()
            && let Some(local) = staging
        {
            cx.background_executor()
                .spawn(async move {
                    crate::updater::clean_staging(&local.join("OpenPlayer").join("updates"));
                })
                .detach();
        }
        if first_load && let Ok(directory) = self.controller.capture_options().output_directory() {
            cx.background_executor()
                .spawn(async move {
                    crate::player::capture::cleanup(&directory);
                    crate::player::capture::cleanup(&std::env::temp_dir());
                })
                .detach();
        }
        self.sync_export_queue(first_load);
        self.sync_source_plugins();
        if first_load {
            self.start_catalog(cx);
        }
        self.schedule_plan(cx);
        self.refresh_control_plugins(cx);
        if let Some(tab) = self.plugins.pending_tab.take()
            && self.ui.settings.as_deref() == Some("plugins")
        {
            self.go_to_plugin_tab(tab, cx);
        }
        self.reconcile_playback_control_popup();
        self.reconcile_track_plugin(cx);
        self.schedule_samples(cx);
    }

    pub(super) fn toggle_plugin(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(registry) = &self.plugins.registry else {
            return;
        };
        let Some(key) = registry.approval_key(id) else {
            return;
        };
        if self.plugins.busy {
            return;
        }
        let enabled = self.is_plugin_enabled(registry, id);
        let is_theme = registry.theme(id).is_some();
        self.controller.set_plugin_enabled(key, !enabled);
        if is_theme {
            self.reload_themes(cx);
        }
        if enabled {
            self.sync_export_queue(false);
            views::library::cancel_jobs(&self.controller.plugin_directory(), id);
        }
        self.sync_source_plugins();
        self.refresh_control_plugins(cx);
        if enabled
            && self
                .plugins
                .service_job
                .as_ref()
                .is_some_and(|t| t.id == id)
        {
            self.plugins.service_job = None;
        }
        if enabled && self.plugins.studio.id == id {
            self.plugins.model_transfer = None;
            self.plugins.studio.revoke();
        }
        if enabled && self.plugins.view.as_ref().is_some_and(|v| v.plugin == id) {
            self.plugins.view = None;
            // All frame wakeups end with the session. Schedule the last draw to
            // release the GPUI textures even if the main player is paused.
            cx.notify();
        }
        if enabled && self.controller.recording_plugin() == Some(id) {
            self.controller.stop_capture_recording();
        }
        #[cfg(windows)]
        if enabled {
            self.plugins
                .retain_video_effects(|panel| panel.plugin != id);
        }
        self.reconcile_playback_control_popup();
        self.reconcile_track_plugin(cx);
        self.plugins.message = None;
    }

    pub(super) fn is_plugin_enabled(&self, registry: &PluginRegistry, id: &str) -> bool {
        registry
            .approval_key(id)
            .is_some_and(|key| self.controller.plugin_enabled(key, registry.is_bundled(id)))
    }

    pub(super) fn run_plugin_action(
        &mut self,
        plugin: String,
        action: String,
        origin: ActionOrigin,
        cx: &mut Context<Self>,
    ) {
        self.invoke_with_event(
            plugin,
            action,
            origin,
            openplayer_plugin_sdk::ViewEvent::Open,
            cx,
        );
    }

    fn start_catalog(&mut self, cx: &mut Context<Self>) {
        let Some(settings) = self.controller.plugin_preference("workspace.start") else {
            return;
        };
        let Some((plugin, preference)) = settings.split_once(':') else {
            return;
        };
        let Some(registry) = self.plugins.registry.as_ref() else {
            return;
        };
        if !self.is_plugin_enabled(registry, plugin)
            || !registry.plugin(plugin).is_some_and(views::library::applies)
            || self.controller.private_session()
            || self.ui.media.is_some()
            || self.ui.loaded
            || self.quick_open.is_some()
            || self.ui.settings.is_some()
            || self.plugins.view.is_some()
            || self.ui.stream.is_some()
        {
            return;
        }
        match preference {
            "browser" => self.show_quick_open(super::quick_open::QuickOpenMode::Open, cx),
            "library" | "last" => {
                self.run_plugin_action(plugin.into(), "open".into(), ActionOrigin::Startup, cx)
            }
            _ => (),
        }
    }

    fn invoke_with_event(
        &mut self,
        plugin: String,
        action: String,
        origin: ActionOrigin,
        event: openplayer_plugin_sdk::ViewEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(registry) = self.plugins.registry.clone() else {
            return;
        };
        if self.plugins.busy || !self.is_plugin_enabled(&registry, &plugin) {
            return;
        }
        let selection_epoch = matches!(
            event,
            openplayer_plugin_sdk::ViewEvent::MediaSelection { .. }
                | openplayer_plugin_sdk::ViewEvent::BrowserOpen { .. }
        )
        .then(|| self.control.approval_epoch());
        if selection_epoch.is_some() && self.controller.control_blocked() {
            return;
        }
        self.plugins.message = None;
        if origin == ActionOrigin::Tracks {
            self.plugins.track_notice = None;
        }
        // Native controls can mount in the click frame. In particular, don't
        // block on mpv's sub-scale or round-trip through the guest executor.
        if origin != ActionOrigin::Startup
            && matches!(event, openplayer_plugin_sdk::ViewEvent::Open)
            && let Some(panel) = registry.static_panel(&plugin, &action)
        {
            let result = self.open_native_plugin_panel(&plugin, panel, origin, cx);
            self.finish_plugin_action(result, origin, cx);
            return;
        }
        let media = self.controller.plugin_media();
        let source = media.as_ref().map(|(_, source)| (*source).to_owned());
        let mpv = media.map(|(mpv, _)| mpv);
        let mut context = PlaybackContext {
            loaded: self.ui.loaded,
            paused: !self.ui.playing,
            position_ms: (self.ui.position * 1000.) as u64,
            duration_ms: (self.ui.duration * 1000.) as u64,
            subtitle_scale: self.controller.subtitle_style().scale,
        };
        self.plugins.busy = true;
        let invoked_plugin = plugin.clone();
        let invoked_registry = registry.clone();
        let task = cx.background_executor().spawn(async move {
            // The live scale is part of the guest ABI. Reading it can wait
            // on mpv during seeks and must not block the window thread.
            if let Some(scale) = mpv.and_then(|mpv| mpv.get_property::<f64>("sub-scale").ok()) {
                context.subtitle_scale = scale;
            }
            registry.resolve(&plugin, &action, context)
        });
        cx.spawn(async move |view, cx| {
            let effect = task.await;
            let _ = view.update(cx, |view, cx| {
                view.plugins.busy = false;
                if !view
                    .plugins
                    .registry
                    .as_ref()
                    .is_some_and(|r| Arc::ptr_eq(r, &invoked_registry))
                    || !view.is_plugin_enabled(&invoked_registry, &invoked_plugin)
                    || selection_epoch.as_ref().is_some_and(|revoked| {
                        view.controller.control_blocked()
                            || revoked.load(std::sync::atomic::Ordering::Acquire)
                    })
                {
                    cx.notify();
                    return;
                }
                let result = effect.map_err(anyhow::Error::msg).and_then(|effect| {
                    let Some((action, effect)) = effect else {
                        anyhow::bail!("plugin has no command for this playback state")
                    };
                    if let openplayer_plugin_sdk::ViewEvent::MediaSelection { selection } = &event {
                        // A selector may redirect an action. Never convert a selection
                        // into an arbitrary host command or send paths to another view.
                        let Some(manifest) = invoked_registry.plugin(&invoked_plugin) else {
                            return Ok(());
                        };
                        selection
                            .authorize(manifest, &action)
                            .map_err(anyhow::Error::msg)?;
                    }
                    if origin == ActionOrigin::Startup
                        && (view.ui.loaded
                            || view.ui.media.is_some()
                            || view.ui.settings.is_some()
                            || view.quick_open.is_some()
                            || view.ui.stream.is_some()
                            || view.plugins.view.is_some()
                            || !matches!(effect, HostAction::OpenView { .. }))
                    {
                        return Ok(());
                    }
                    if let HostAction::OpenView { view: spec } = effect {
                        view.open_guest_view(invoked_plugin, action, spec, event, cx);
                        return Ok(());
                    }
                    view.apply_plugin_action(effect, &invoked_plugin, origin, source.as_deref(), cx)
                });
                view.finish_plugin_action(result, origin, cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn finish_plugin_action(
        &mut self,
        result: Result<()>,
        origin: ActionOrigin,
        cx: &mut Context<Self>,
    ) {
        if let Err(error) = result {
            let message = format!("{error:#}");
            if origin == ActionOrigin::Tracks {
                self.plugins.track_notice = Some(message);
            } else {
                self.plugins.message = Some(message);
            }
        }
        cx.notify();
    }

    fn apply_plugin_action(
        &mut self,
        effect: HostAction,
        plugin: &str,
        origin: ActionOrigin,
        source: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        if let Some(panel) = effect.panel() {
            return self.open_native_plugin_panel(plugin, panel, origin, cx);
        }
        match effect {
            HostAction::OpenService { .. } => {
                self.launch_service(plugin, cx)?;
            }
            HostAction::OpenStreamDialog => {
                self.send("closeSettings", Value::Null, cx);
                self.send("openNetworkStream", Value::Null, cx);
            }
            HostAction::SetSubtitleScale { scale } => {
                self.controller
                    .set_subtitle_style(SubtitleStyleSetting::Scale { value: scale })?;
                self.plugins.message = Some(
                    self.ui
                        .label("plugins.scaleSet")
                        .replace("{scale}", &format!("{:.0}%", scale * 100.)),
                );
                self.schedule_samples(cx);
            }
            HostAction::SetSubtitleStyle { setting } => {
                let refresh_editor = matches!(
                    setting,
                    SubtitleStyleSetting::Font { .. } | SubtitleStyleSetting::TextColor { .. },
                );
                self.controller.set_subtitle_style(setting)?;
                if refresh_editor {
                    self.refresh_plugin_subtitle_editor(cx);
                }
                self.schedule_samples(cx);
            }
            HostAction::ResetSubtitleStyle {} => {
                self.controller.reset_subtitle_style()?;
                self.refresh_plugin_subtitle_editor(cx);
                self.schedule_samples(cx);
            }
            HostAction::CaptureFrame { format, output } => {
                self.capture_screenshot(source, format, output, cx)?
            }
            HostAction::RecordVideo {
                format,
                encoding,
                output,
            } => self.start_recording(plugin, source, format, encoding, output, cx)?,
            HostAction::CaptureScreenshot => self.capture_screenshot(
                source,
                ImageFormat::Png,
                self.controller.capture_options().output,
                cx,
            )?,
            HostAction::CaptureScreenshotAs { format } => self.capture_screenshot(
                source,
                format,
                self.controller.capture_options().output,
                cx,
            )?,
            HostAction::StartRecording { format } => self.start_recording(
                plugin,
                source,
                format,
                RecordingEncoding::default(),
                self.controller.capture_options().output,
                cx,
            )?,
            HostAction::StartRecordingEncoded { format, encoding } => self.start_recording(
                plugin,
                source,
                format,
                encoding,
                self.controller.capture_options().output,
                cx,
            )?,
            HostAction::StopRecording {} => {
                self.controller.stop_capture_recording();
                self.schedule_samples(cx);
            }
            HostAction::OpenView { .. }
            | HostAction::OpenPanel { .. }
            | HostAction::OpenFrameGeneration {}
            | HostAction::OpenNeuralRendering {} => unreachable!(),
        }
        Ok(())
    }

    fn refresh_plugin_subtitle_editor(&mut self, cx: &mut Context<Self>) {
        self.close_form(cx);
    }
}
