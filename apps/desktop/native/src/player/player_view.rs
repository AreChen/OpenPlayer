#[cfg(all(test, windows))]
mod cadence_probe;
mod control;
mod decode;
mod designer;
mod fields;
mod filmstrip;
mod input;
mod opening;
mod power;
pub(super) use opening::FileRequest;
pub(super) mod controls;
mod media_details;
pub(super) use media_details::MediaDetails;
mod media_properties;
mod mini_player;
mod monitor;
pub(super) mod plugins;
mod quick_open;
#[cfg(target_os = "linux")]
mod resize_edges;
mod saved;

/// Keep hit targets above overlays without adding a layout node. Server-decorated
/// windows and platforms with native resize borders keep their existing frame.
fn window_frame<T: gpui::ParentElement + gpui::Styled>(root: T, _window: &gpui::Window) -> T {
    #[cfg(target_os = "linux")]
    let root = resize_edges::frame(root, _window);
    root
}
pub(super) use quick_open::browser_cache_bytes;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
mod restart;
mod search_box;
mod settings_window;
mod sorting;
mod timeline;
mod update_flow;
mod volume;

use std::{
    cell::Cell,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::WindowControlArea;
use gpui::{
    AnyWindowHandle, App, Context, DispatchPhase, Div, ExternalPaths, FocusHandle, FontWeight,
    MouseButton, MouseDownEvent, MouseExitEvent, MouseMoveEvent, MouseUpEvent, PathPromptOptions,
    Pixels, Platform, Point, Render, SharedString, Stateful, Styled, Task, Window, canvas,
    deferred, div, prelude::*, px, rgb, transparent_black,
};
use gpui_ce_motion::{Motion, MotionState, Spring, Target, Transition};
use openplayer_core::PlaybackCommand;
use serde_json::{Value, json};
#[cfg(windows)]
use std::ffi::c_void;
#[cfg(windows)]
use windows::{
    Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{
            SPI_GETCLIENTAREAANIMATION, SW_MAXIMIZE, SW_RESTORE,
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, ShowWindowAsync, SystemParametersInfoW,
        },
    },
    core::BOOL,
};

#[cfg(windows)]
use self::plugins::EffectChoice;
use self::{
    media_properties::{MediaProperties, MediaPropertiesStatus},
    plugins::ActionOrigin,
    quick_open::{QuickOpen, QuickOpenMode},
    timeline::{PlaybackClock, SAMPLE_INTERVAL, time_label},
    volume::VolumeControl,
};
use super::{
    VideoRenderer,
    controller::Controller,
    motion::Entrance,
    theme::{Palette, icon, logo},
    ui_state::{FilenamePosition, MediaPanel, MenuPosition, UiState},
    updates::{UpdateSmoke, UpdateStatus},
    widgets::{button_feedback, tooltip},
    window_layout::{FitRequest, observe_manual_resize},
};
#[cfg(windows)]
use super::{hwnd, settings::ExplorerPreview, video::VideoEffect};

const FEEDBACK_TIME: Duration = Duration::from_millis(1100);
const SETTLE_TIME: Duration = Duration::from_millis(450);
const AUDIO_BAR_CYCLE: f64 = 2.6;
const AUDIO_BAR_HEIGHTS: [f32; 12] = [24., 42., 31., 54., 72., 58., 79., 48., 32., 54., 38., 24.];

pub(super) use fields::EditTarget;

struct ExternalDrag {
    paths: ExternalPaths,
    package_count: usize,
    has_media: bool,
}

pub(super) struct PlayerView {
    monitor: bool,
    observations: monitor::Observations,
    decode_stats: Option<monitor::DecodeStats>,
    #[cfg(windows)]
    memory_monitor: Option<monitor::MemoryMonitor>,
    renderer: Option<VideoRenderer>,
    #[cfg(windows)]
    retry_paint: Option<Task<()>>,
    render_updates: Option<Task<()>>,
    #[cfg(all(test, windows))]
    video_updates: cadence_probe::settings::VideoUpdates,
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    pub(super) video_preparation: Option<super::video::Preparation>,
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    preparing_video: Option<Task<()>>,
    #[cfg(windows)]
    reveal_on_frame: bool,
    pending_files: Option<opening::PendingFiles>,
    pub(super) queue_sort: super::queue_sort::Sorting,
    video_adapter: Option<u32>,
    #[cfg(windows)]
    pub(super) video_devices: Vec<super::video_devices::Adapter>,
    pub(super) controller: Controller,
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    access_restart: restart::Restart,
    pub(super) layout_editor: super::settings::layout_editor::State,
    pub(super) preferences: super::settings::PreferencesView,
    pub(super) control: control::Control,
    plans: control::plans::Plans,
    plugins: plugins::PluginPanel,
    external_drag: Option<ExternalDrag>,
    mini: mini_player::MiniPlayer,
    #[cfg(windows)]
    pub(super) plugin_settings_scroll: gpui::ScrollHandle,
    platform: Rc<dyn Platform>,
    pub(super) ui: Arc<UiState>,
    designer: Option<designer::Session>,
    pub(super) accent_expanded: bool,
    pub(super) palette: Palette,
    pub(super) icons: super::theme::icons::IconState,
    focus: FocusHandle,
    window_handle: AnyWindowHandle,
    manually_resized: Rc<Cell<bool>>,
    layout_changed: Rc<Cell<bool>>,
    #[cfg(target_os = "linux")]
    pending_layout: Option<Task<()>>,
    #[cfg(unix)]
    suppress_layout: Instant,
    last_window_size: gpui::Size<Pixels>,
    #[cfg(unix)]
    expected_window_size: Option<gpui::Size<Pixels>>,
    fit_pending: bool,
    fit_scheduled: bool,
    power: power::PlaybackPower,
    last_activity: Instant,
    last_pointer: Option<Point<Pixels>>,
    was_hovered: bool,
    pointer_exited: bool,
    chrome_visible: bool,
    #[cfg(all(windows, test))]
    chrome_alpha: f32,
    over_controls: [bool; 2],
    clock: Instant,
    playback_clock: PlaybackClock,
    chrome_motion: MotionState,
    preview_overlap: MotionState,
    panel_motion: MotionState,
    settings_entrance: Entrance<String>,
    pub(super) language_reveal: super::motion::LanguageReveal,
    media_panel_entrance: Entrance<MediaPanel>,
    context_entrance: Entrance<MenuPosition>,
    decode_motion: MotionState,
    volume_control: VolumeControl,
    pub(super) reduced_motion: bool,
    sample_task: Option<Task<()>>,
    key_seek_timer: Option<Task<()>>,
    wheel_steps: input::WheelSteps,
    held_seek_key: Option<String>,
    sample_until: Instant,
    transport_tick: Option<Task<()>>,
    idle_task: Option<Task<()>>,
    feedback_task: Option<Task<()>>,
    indicator: Option<(&'static str, SharedString)>,
    drag_origin: Option<Point<Pixels>>,
    stage_press: Option<Point<Pixels>>,
    single_click: Option<Task<()>>,
    last_stage_click: Option<(Instant, Point<Pixels>)>,
    pub(super) picker_open: bool,
    #[cfg(all(test, windows))]
    pub(super) settings_scroll: gpui::ScrollHandle,
    pub(super) search_jump: Option<super::settings::SearchJump>,
    pub(super) settings_search: search_box::SearchBox,
    market_search: search_box::SearchBox,
    quick_open: Option<QuickOpen>,
    private_covers: quick_open::PrivateCovers,
    media_details: media_details::DetailCache,
    media_properties: Option<MediaProperties>,
    media_properties_task: Option<Task<()>>,
    restore_quick_focus: bool,
    pub(super) slider_drag: Option<super::widgets::SliderDrag>,
    pub(super) seek_preview: Option<f64>,
    filmstrip: Option<filmstrip::Filmstrip>,
    topmost: bool,
    #[cfg(windows)]
    guest_surfaces: std::collections::BTreeMap<u32, super::video::ViewportSurface>,
    guest_frames: std::collections::BTreeMap<u32, std::sync::Arc<gpui::RenderImage>>,
    video_error: Option<String>,
    fields: fields::PlayerFields,
    pub(super) playlist_ui: super::panels::PlaylistUi,
    pub(super) playlist_focus: FocusHandle,
    saved_picker: Option<saved::Picker>,
    pub(super) update_status: UpdateStatus,
    pub(super) major_upgrade: Option<crate::updater::Update>,
    update_smoke: Option<UpdateSmoke>,
    smoke_playing: bool,
    #[cfg(unix)]
    smoke_presented: bool,
    #[cfg(windows)]
    pub(super) explorer_preview: ExplorerPreview,
}

impl PlayerView {
    pub(super) fn new(
        video_adapter: Option<u32>,
        mut controller: Controller,
        platform: Rc<dyn Platform>,
        update_smoke: Option<UpdateSmoke>,
        mcp_request: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let owner = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            owner
                .update(cx, |v, cx| v.may_close_after_exports(window, cx))
                .unwrap_or(true)
        });
        // GPUI Fast coalesces requests made while a native HWND is still
        // hidden. A dirty DirectComposition portal must also wake WM_PAINT.
        // Invalidate asynchronously only on actual view changes.
        #[cfg(windows)]
        if let Ok(handle) = hwnd(window) {
            cx.observe_self(move |_, _| unsafe {
                use windows_sys::Win32::{
                    Graphics::Gdi::InvalidateRect,
                    UI::WindowsAndMessaging::{IsIconic, IsWindowVisible},
                };
                let hwnd = handle as _;
                if IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0 {
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
            })
            .detach();
        }
        cx.observe_window_visibility(window, |view, visibility, _, cx| {
            if visibility.is_visible() {
                cx.notify();
            } else {
                view.dismiss_filmstrip(cx);
                view.slider_drag = None;
                view.seek_preview = None;
                view.mini.cancel_drag();
                view.suspend_wall_surfaces();
            }
        })
        .detach();
        controller.system_theme(window.appearance());
        cx.observe_window_appearance(window, |v, window, cx| {
            v.controller.system_theme(window.appearance());
            v.apply(v.controller.snapshot(), cx, true);
        })
        .detach();
        cx.observe_window_activation(window, |view, window, cx| {
            if window.is_window_active() {
                // Keep the active editor when returning from another app to paste.
                if !window.has_active_prompt() && !view.focus.contains_focused(window, cx) {
                    view.focus.focus(window, cx);
                }
                #[cfg(windows)]
                view.refresh_explorer_settings(cx);
            } else {
                view.dismiss_filmstrip(cx);
                view.slider_drag = None;
                view.seek_preview = None;
                view.mini.cancel_drag();
            }
            cx.notify();
        })
        .detach();
        let layout_changed = Rc::new(Cell::new(false));
        let owner = cx.weak_entity();
        let main = window.window_handle();
        cx.observe_displays(move |_, cx| {
            let owner = owner.clone();
            cx.defer(move |cx| {
                let _ = owner.update(cx, |v, _| {
                    v.layout_changed.set(false);
                    #[cfg(unix)]
                    {
                        v.suppress_layout = Instant::now() + Duration::from_millis(700);
                    }
                });
                let _ = main.update(cx, |_, window, cx| {
                    super::window_layout::placement::rescue(window, cx)
                });
            });
        })
        .detach();
        cx.observe_window_bounds(window, move |view, window, cx| {
            #[cfg(unix)]
            {
                let current = window.viewport_size();
                if current != view.last_window_size
                    && !window.is_fullscreen()
                    && !window.is_maximized()
                    && view.expected_window_size.take() != Some(current)
                {
                    view.manually_resized.set(true);
                }
                if window.is_window_active() && Instant::now() > view.suppress_layout {
                    view.layout_changed.set(true);
                }
            }
            view.last_window_size = window.viewport_size();
            #[cfg(windows)]
            {
                if let Some(renderer) = &mut view.renderer {
                    renderer.display_changed(window);
                }
            }
            if view.layout_changed.replace(false) && view.can_save_layout() {
                #[cfg(target_os = "linux")]
                if super::window_layout::placement::position_supported(window) {
                    view.defer_x11_layout(cx);
                } else {
                    view.save_layout(window, cx);
                }
                #[cfg(not(target_os = "linux"))]
                view.save_layout(window, cx);
            }
            view.schedule_window_fit(cx)
        })
        .detach();
        cx.observe_window_visibility(window, |view, _, _, cx| view.schedule_window_fit(cx))
            .detach();

        let ui = controller.snapshot();
        let now = Instant::now();
        let mut view = Self {
            monitor: false,
            observations: Default::default(),
            decode_stats: None,
            #[cfg(windows)]
            memory_monitor: None,
            renderer: None,
            #[cfg(windows)]
            retry_paint: None,
            render_updates: None,
            #[cfg(all(test, windows))]
            video_updates: Default::default(),
            #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
            video_preparation: None,
            #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
            preparing_video: None,
            #[cfg(windows)]
            reveal_on_frame: false,
            pending_files: None,
            queue_sort: Default::default(),
            video_adapter,
            #[cfg(windows)]
            video_devices: Vec::new(),
            plans: control::plans::Plans::new(&controller.control_profile(), cx),
            control: control::Control::load(controller.control_profile(), mcp_request),
            #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
            access_restart: Default::default(),
            controller,
            plugins: plugins::PluginPanel::default(),
            external_drag: None,
            mini: Default::default(),
            #[cfg(windows)]
            plugin_settings_scroll: gpui::ScrollHandle::new(),
            platform,
            fields: fields::PlayerFields::new(&ui, cx),
            designer: None,
            accent_expanded: false,
            palette: palette_for(&ui),
            icons: Default::default(),
            playback_clock: PlaybackClock::new(&ui),
            ui,
            focus,
            window_handle: window.window_handle(),
            manually_resized: observe_manual_resize(window, layout_changed.clone()),
            layout_changed,
            #[cfg(target_os = "linux")]
            pending_layout: None,
            #[cfg(unix)]
            suppress_layout: Instant::now() + Duration::from_millis(500),
            last_window_size: window.viewport_size(),
            #[cfg(unix)]
            expected_window_size: None,
            fit_pending: false,
            fit_scheduled: false,
            power: Default::default(),
            last_activity: now,
            last_pointer: None,
            was_hovered: false,
            pointer_exited: false,
            chrome_visible: false,
            #[cfg(all(windows, test))]
            chrome_alpha: 0.,
            over_controls: [false; 2],
            clock: now,
            chrome_motion: MotionState::default(),
            preview_overlap: MotionState::default(),
            panel_motion: MotionState::default(),
            settings_entrance: Entrance::default(),
            language_reveal: Default::default(),
            media_panel_entrance: Entrance::default(),
            context_entrance: Entrance::default(),
            decode_motion: MotionState::default(),
            volume_control: VolumeControl::default(),
            #[cfg(windows)]
            reduced_motion: system_reduced_motion(),
            #[cfg(unix)]
            reduced_motion: cx.reduce_motion(),
            sample_task: None,
            key_seek_timer: None,
            wheel_steps: Default::default(),
            held_seek_key: None,
            sample_until: now + SETTLE_TIME,
            transport_tick: None,
            idle_task: None,
            feedback_task: None,
            indicator: None,
            drag_origin: None,
            stage_press: None,
            single_click: None,
            last_stage_click: None,
            picker_open: false,
            #[cfg(all(test, windows))]
            settings_scroll: Default::default(),
            search_jump: None,
            layout_editor: Default::default(),
            preferences: Default::default(),
            settings_search: search_box::SearchBox::new(false, cx),
            market_search: search_box::SearchBox::new(true, cx),
            quick_open: None,
            private_covers: Default::default(),
            media_details: Default::default(),
            media_properties: None,
            media_properties_task: None,
            restore_quick_focus: false,
            slider_drag: None,
            seek_preview: None,
            filmstrip: None,
            topmost: false,
            #[cfg(windows)]
            guest_surfaces: Default::default(),
            guest_frames: Default::default(),
            video_error: None,
            playlist_ui: Default::default(),
            playlist_focus: cx.focus_handle(),
            saved_picker: None,
            update_status: UpdateStatus::default(),
            major_upgrade: None,
            update_smoke,
            smoke_playing: false,
            #[cfg(unix)]
            smoke_presented: false,
            #[cfg(windows)]
            explorer_preview: ExplorerPreview::new(),
        };
        view.check_restored_title();
        view.schedule_samples(cx);
        view.arm_idle(cx);
        view.start_update_checks(cx);
        view.load_plugins(cx);
        view.start_control(cx);
        view
    }

    // Settings and other windows also render this entity. WeakEntity::update_in
    // follows its most recent window, which can change between video frames.
    // Always route playback work through the stable root of the main window.
    fn playback_window(&self) -> gpui::WindowHandle<Self> {
        self.window_handle
            .downcast()
            .expect("PlayerView is the playback window root")
    }

    // For a file launch, compose the first picture before showing the HWND.
    // Directory enumeration, unavailable devices and slow files must never
    // leave a hidden player. Normal empty launches already have a visible UI.
    #[cfg(windows)]
    pub(super) fn begin_file_launch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reveal_on_frame = true;
        let player = self.playback_window();
        let timeout = cx.background_executor().timer(Duration::from_millis(500));
        cx.spawn(async move |_, cx| {
            timeout.await;
            let _ = player.update(cx, |view, window, _| view.reveal_launch(window));
        })
        .detach();
        self.sync_playback_core(window, cx);
        self.check_launch(window);
    }

    #[cfg(windows)]
    fn reveal_launch(&mut self, window: &mut Window) {
        if std::mem::take(&mut self.reveal_on_frame) {
            openplayer_renderer::Cadence::mark_startup("reveal_requested");
            if self.renderer.as_ref().is_some_and(|r| r.submitted_video) {
                super::window_corners::reveal_video(window);
            } else {
                window.activate_window();
            }
        }
    }

    #[cfg(windows)]
    fn check_launch(&mut self, window: &mut Window) {
        if self.reveal_on_frame
            && (self.ui.audio_only
                || self.ui.error.is_some()
                || self.video_error.is_some()
                || (self.pending_files.is_none() && self.ui.media.is_none())
                || self.renderer.as_ref().is_some_and(|r| r.submitted_video))
        {
            self.reveal_launch(window);
        }
    }

    pub(super) fn sync_playback_core(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.controller.should_release_playback_core() {
            self.render_updates = None;
            if let Some(mut renderer) = self.renderer.take() {
                renderer.detach(window);
            }
            self.controller.detach_playback_core();
            self.video_error = None;
        }
        if !self.controller.awaiting_playback_core() {
            return;
        }

        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        {
            if self.preparing_video.is_some() {
                return;
            }
            let mut work = self.video_preparation.take().unwrap_or_else(|| {
                super::video::PreparedVideo::start(
                    self.video_adapter,
                    self.controller.needs_local_worker(),
                    #[cfg(windows)]
                    self.controller.preferred_renderer(),
                )
            });
            use tokio::sync::oneshot::error::TryRecvError;
            let result = match work.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Closed) => None,
                Err(TryRecvError::Empty) => {
                    let player = self.playback_window();
                    self.preparing_video = Some(cx.spawn(async move |_, cx| {
                        let ready = work.await.ok();
                        let _ = player.update(cx, |view, window, cx| {
                            view.preparing_video = None;
                            if view.controller.awaiting_playback_core() {
                                view.finish_preparation(ready, window, cx);
                            }
                        });
                    }));
                    return;
                }
            };
            self.finish_preparation(result, window, cx);
        }
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    fn finish_preparation(
        &mut self,
        #[cfg(windows)] result: Option<anyhow::Result<super::video::PreparedVideo>>,
        #[cfg(unix)] result: Option<super::video::PreparedVideo>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A different file or settings superseded the paused preload. Start
        // another background preparation without speculation. Only genuine
        // device failures need the compatibility retry on the window thread.
        #[cfg(windows)]
        if let Some(Ok(ready)) = &result
            && !ready.accept(&mut self.controller)
        {
            self.sync_playback_core(window, cx);
            return;
        }
        let core =
            super::video::PreparedVideo::finish(result, self.video_adapter, &mut self.controller);
        self.install_core(core, window, cx);
    }

    fn install_core(
        &mut self,
        core: anyhow::Result<(
            Arc<openplayer_backend_mpv::Mpv>,
            VideoRenderer,
            tokio::sync::mpsc::Receiver<()>,
        )>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prepared = core.and_then(|(mpv, mut renderer, updates)| {
            #[cfg(windows)]
            openplayer_renderer::Cadence::mark_startup("install_begin");
            #[cfg(windows)]
            self.controller.prepare_first_frame(&mpv)?;
            #[cfg(windows)]
            openplayer_renderer::Cadence::mark_startup("clock_held");
            renderer.attach(window)?;
            #[cfg(windows)]
            openplayer_renderer::Cadence::mark_startup("surface_ready");
            if let Err(error) = self.controller.attach_playback_core(mpv) {
                renderer.detach(window);
                return Err(error);
            }
            #[cfg(windows)]
            openplayer_renderer::Cadence::mark_startup("attached");
            Ok((renderer, updates))
        });
        match prepared {
            Ok((renderer, mut updates)) => {
                self.renderer = Some(renderer);
                let player = self.playback_window();
                self.render_updates = Some(cx.spawn(async move |_, cx| {
                    while updates.recv().await.is_some() {
                        if player.update(cx, Self::on_video_update).is_err() {
                            break;
                        }
                    }
                }));
            }
            Err(error) => self.controller.playback_core_failed(error),
        }
        #[cfg(windows)]
        if self.waiting_for_picture() {
            self.schedule_samples(cx);
            return;
        }
        self.controller.poll();
        let state = self.controller.snapshot();
        self.apply(state, cx, true);
        self.schedule_samples(cx);
    }

    #[cfg(windows)]
    fn waiting_for_picture(&self) -> bool {
        // Only defer the immediate property snapshot. The regular sample
        // timer still handles errors, audio-only streams and slow inputs.
        self.controller
            .starting_file()
            .is_some_and(quick_open::previews::is_video_file)
            && self
                .renderer
                .as_ref()
                .is_some_and(|renderer| !renderer.startup_ready())
    }

    // A GPUI paint is not guaranteed while another app has focus. Service
    // libmpv on the render thread even when the window stops receiving paints.
    fn on_video_update(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(all(test, windows))]
        self.video_updates
            .record(_window.window_handle() == self.window_handle);
        #[cfg(windows)]
        if self.waiting_for_picture() {
            return;
        }
        // When a loaded core changes files, mpv can queue multiple redraws
        // during VO teardown and reconfiguration. Synchronous path or track
        // queries share the render pipe and would stall that VO for 200 ms
        // apiece. Service the surface first; the transport timer polls metadata.
        #[cfg(windows)]
        if self.controller.replacing_playing_file().is_some()
            && self.video_error.is_none()
            && let Some(renderer) = &mut self.renderer
            && renderer.submitted_video
            && renderer.plain_video()
            && !renderer.preview_hidden()
            && _window.visibility().is_visible()
        {
            if let Err(error) = renderer.draw(_window) {
                self.video_error = Some(error.to_string());
            }
            return;
        }
        // Loading can complete well before the next transport sample.
        if self.ui.loading {
            self.controller.poll();
            let state = self.controller.snapshot();
            if !state.loading {
                self.apply(state, cx, false);
            }
        }
        if self.controller.subtitle_style().needs_overlay() || self.subtitle_output().is_some() {
            self.sync_text_track();
        }
        #[cfg(any(windows, target_os = "linux"))]
        let plain_frame = self.ui.loaded
            && !self.ui.audio_only
            && !self.controller.subtitle_style().needs_overlay()
            && !self.guest_blocks_player()
            && self.subtitle_output().is_none();
        // Updating the contents of an already painted dynamic texture lets
        // GPUI present the retained scene. Layout changes, overlays and the
        // first frame still need a normal render.
        #[cfg(target_os = "linux")]
        if plain_frame
            && !self.ui.loading
            && self.video_error.is_none()
            && _window.visibility().is_visible()
            && let Some(renderer) = self.renderer.as_mut()
            && renderer.can_refresh_texture(_window)
        {
            match renderer.draw(_window) {
                Ok(()) if renderer.can_refresh_texture(_window) => return,
                Ok(()) => {}
                Err(err) => self.video_error = Some(err.to_string()),
            }
        }
        #[cfg(windows)]
        if self.video_error.is_none()
            && let Some(renderer) = self.renderer.as_mut()
        {
            // GPUI may still report hidden while the new HWND waits for its
            // first composition. Do not discard the only paused video frame.
            if (!_window.visibility().is_visible() && renderer.submitted_video)
                || renderer.preview_hidden()
            {
                self.controller.release_startup_clock();
                if let Err(e) = renderer.drain_hidden() {
                    self.video_error = Some(e.to_string());
                }
                return;
            }
            // DirectComposition presents independently of the transport clock.
            if (!_window.is_window_active() || plain_frame || !renderer.submitted_video)
                && renderer.plain_video()
            {
                if self.ui.loaded
                    && !self.ui.audio_only
                    && renderer.sync_color(_window, self.controller.picture.sdr_only)
                {
                    self.plugins.reset_enhancement_support();
                    cx.notify();
                }
                let first = !renderer.submitted_video;
                if let Err(e) = renderer.draw(_window) {
                    self.video_error = Some(e.to_string());
                } else {
                    if renderer.submitted_video {
                        self.controller.release_startup_clock();
                        if first {
                            self.reveal_launch(_window);
                            cx.notify();
                        }
                    }
                    if plain_frame {
                        return;
                    }
                }
            }
        }
        cx.notify();
    }

    fn draw_video(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> anyhow::Result<()> {
        self.observe_submissions();
        #[cfg(windows)]
        let monitor = self.video_monitor_visible();
        #[cfg(windows)]
        if let Some(renderer) = &mut self.renderer {
            renderer.monitor(monitor);
            if renderer.preview_hidden() {
                self.controller.release_startup_clock();
                return renderer.drain_hidden();
            }
            if self.ui.loaded
                && !self.ui.audio_only
                && renderer.sync_color(window, self.controller.picture.sdr_only)
            {
                self.plugins.reset_enhancement_support();
            }
        }
        #[cfg(windows)]
        {
            let enhanced = self.draw_video_enhancements(window, _cx)?;
            let pending = self
                .renderer
                .as_mut()
                .is_some_and(|renderer| std::mem::take(&mut renderer.retry_requested));
            if !pending {
                self.retry_paint = None;
            } else if self.retry_paint.is_none() {
                // A deferred mpv frame can suppress the next update callback.
                // A single wake retries it without polling an idle GPU.
                self.retry_paint = Some(_cx.spawn(async move |view, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(8))
                        .await;
                    let _ = view.update(cx, |view, cx| {
                        view.retry_paint = None;
                        cx.notify();
                    });
                }));
            }
            if enhanced {
                // The effect scheduler owns presentation and needs a running source.
                self.controller.release_startup_clock();
                return Ok(());
            }
            self.restore_effect_subtitles(window)?;
        }
        if let Some(renderer) = &mut self.renderer {
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            renderer.set_video_timeline(
                (self.ui.loaded && !self.ui.loading && self.ui.advancing)
                    .then_some(self.ui.timeline_generation),
            );
            renderer.draw(window)?;
            #[cfg(windows)]
            if renderer.submitted_video {
                self.controller.release_startup_clock();
            }
        }
        Ok(())
    }

    pub(super) fn apply(
        &mut self,
        state: Arc<UiState>,
        cx: &mut Context<Self>,
        from_command: bool,
    ) {
        if !state.timeline_preview
            || state.incognito != self.ui.incognito
            || !state.loaded
            || state.loading
        {
            self.dismiss_filmstrip(cx);
        }
        self.cancel_stale_files(state.incognito != self.ui.incognito);
        #[cfg(windows)]
        if state.settings.is_some() && self.ui.settings.is_none() {
            self.discover_video_devices(cx);
        }
        self.playlist_ui.reconcile(&self.ui, &state);
        if (!state.playlist || state.incognito != self.ui.incognito)
            && self.saved_picker.take().is_some()
        {
            self.restore_quick_focus = true;
        }
        self.queue_sort.invalidate(
            self.controller.queue_revision(),
            state.incognito != self.ui.incognito,
        );
        if state.settings.as_deref() == Some("ai") && self.ui.settings != state.settings {
            self.update_clients("inspect", None, cx);
        }
        if self.controller.take_finished_episode() {
            self.episode_finished(cx);
        }
        self.control.update_privacy(
            self.controller.control_blocked(),
            state.incognito != self.ui.incognito,
        );
        // Only discard an orphaned preview, not a live marketplace trial.
        let market_trial = self.sync_market_trial(state.preview_theme.is_some());
        let state = if state.preview_theme.is_some()
            && !market_trial
            && self.designer.is_none()
            && !self.control.has_theme_draft()
        {
            self.controller.preview_theme(None);
            self.controller.snapshot()
        } else {
            state
        };
        if state.incognito != self.ui.incognito {
            self.plugins.view = None;
        }
        if self.ui.loaded != state.loaded
            || self.ui.loading != state.loading
            || self.ui.settings != state.settings
            || self.ui.mouse != state.mouse
            || self.ui.stream.is_some() != state.stream.is_some()
            || self.ui.timeline_generation != state.timeline_generation
        {
            self.cancel_click();
            self.slider_drag = None;
            self.seek_preview = None;
        }
        let language_changed = self.ui.language != state.language;
        let locale_changed = language_changed
            && super::locale::resolve_language(&self.ui.language)
                != super::locale::resolve_language(&state.language);
        if locale_changed && self.ui.settings.is_some() && state.settings.is_some() {
            self.language_reveal.start(self.clock.elapsed());
        }
        let transition = language_changed
            || self.ui.timeline_generation != state.timeline_generation
            || self.ui.loaded != state.loaded
            || self.ui.loading != state.loading
            || self.ui.playing != state.playing
            || self.ui.advancing != state.advancing
            || self.ui.error != state.error;
        if self.ui.media.is_none() && state.media.is_some() {
            self.manually_resized.set(false);
            self.layout_changed.set(false);
        }
        self.sync_fields(&state, cx);
        if self.ui.appearance_generation != state.appearance_generation
            || self.ui.titlebar_opacity != state.titlebar_opacity
            || self.ui.transport_opacity != state.transport_opacity
        {
            self.palette = palette_for(&state);
            self.icons.update(&state, self.palette, cx);
        }
        #[cfg(windows)]
        {
            // A reconfiguration can change depth or HDR without changing the
            // selected track ID. The controller replaces the track snapshot then.
            if !Arc::ptr_eq(&self.ui.tracks, &state.tracks)
                && let Some(renderer) = &mut self.renderer
            {
                renderer.invalidate_color();
            }
            if self.ui.loaded != state.loaded
                || selected_video_track(&self.ui) != selected_video_track(&state)
            {
                self.plugins.reset_enhancement_support();
                if let Some(renderer) = &mut self.renderer {
                    renderer.monitor(false);
                }
            }
            if (!state.loaded && !state.loading && (self.ui.loaded || self.ui.loading))
                || (!self.ui.audio_only && state.audio_only)
            {
                self.plugins.stop_video_effects();
            }
        }
        let aspect_changed = self.ui.video_aspect_ratio != state.video_aspect_ratio;
        let refresh_monitor = self.update_monitor(&state);
        self.playback_clock.update(&state);
        let view_events = self.guest_events(&state);
        if self.ui.incognito != state.incognito
            || (self.ui.playlist && !state.playlist && self.quick_open.is_none())
        {
            self.media_details = Default::default();
        }
        if self.ui.incognito != state.incognito {
            self.private_covers = Default::default();
            self.reset_quick_previews(cx);
        }
        if self.ui.loaded != state.loaded || self.ui.audio_only != state.audio_only {
            self.preferences.dirty.set(true);
        }
        let settings_changed = self.ui.settings != state.settings;
        if settings_changed {
            self.layout_editor = Default::default();
            self.close_form(cx);
            #[cfg(all(test, windows))]
            {
                self.settings_scroll = Default::default();
            }
            if state.settings.as_deref() != Some("appearance") {
                self.accent_expanded = false;
            }
            self.search_jump = None;
            self.settings_search = search_box::SearchBox::new(false, cx);
        }
        self.sync_studio_state(&state);
        if self.ui.advancing != state.advancing {
            openplayer_tasks::BACKGROUND.observe(state.advancing, false);
        }
        if self.ui.hide_delay != state.hide_delay {
            self.idle_task = None;
            self.last_activity = Instant::now();
        }
        self.ui = state;
        if settings_changed {
            #[cfg(windows)]
            self.refresh_explorer_settings(cx);
            self.sync_settings_window(cx);
        }
        if self.ui.settings.is_some() && language_changed {
            self.preferences.invalidate();
        }
        if self.ui.settings.is_some() && (from_command || locale_changed) {
            self.preferences.dirty.set(true);
        }
        self.sync_playback_power(cx);
        self.sync_catalog_playback(cx);
        self.sync_text_track();
        if locale_changed {
            self.guest_language_changed();
            self.market_language_changed(cx);
        }
        self.deliver_guest_events(view_events, cx);
        self.reconcile_track_plugin(cx);
        self.report_finished_recording(cx);
        self.report_smoke_playback(cx);
        if aspect_changed {
            self.fit_pending = self.ui.video_aspect_ratio.is_some();
            self.schedule_window_fit(cx);
        }
        if from_command
            || transition
            || refresh_monitor
            || self.chrome_visible
            || self.ui.audio_only
        {
            cx.notify();
        }
    }

    fn request_window_fit(&mut self, cx: &Context<Self>) {
        self.manually_resized.set(false);
        self.fit_pending = self.ui.video_aspect_ratio.is_some();
        self.schedule_window_fit(cx);
    }

    fn can_save_layout(&self) -> bool {
        self.ui.layout.enabled
            && self.ui.media.is_none()
            && !self.ui.loading
            && !self.ui.loaded
            && self.pending_files.is_none()
            && !self.controller.has_queue()
    }

    fn save_layout(&mut self, window: &Window, cx: &App) {
        use super::window_layout::placement;
        if let Some(saved) = placement::snapshot(window, cx) {
            self.controller.set_layout(placement::Layout {
                enabled: true,
                saved: Some(saved),
            });
            self.ui = self.controller.snapshot();
        }
    }

    // TranslateCoordinates requires an X11 round trip. Drop the previous timer on each
    // ConfigureNotify and sample only the final geometry of an interactive resize.
    #[cfg(target_os = "linux")]
    fn defer_x11_layout(&mut self, cx: &mut Context<Self>) {
        let handle = self.window_handle;
        let delay = cx.background_executor().timer(Duration::from_millis(160));
        self.pending_layout = Some(cx.spawn(async move |view, cx| {
            delay.await;
            let _ = handle.update(cx, |_, window, cx| {
                let _ = view.update(cx, |v, cx| v.flush_x11_layout(window, cx));
            });
        }));
    }

    #[cfg(target_os = "linux")]
    fn flush_x11_layout(&mut self, window: &Window, cx: &App) {
        if self.pending_layout.take().is_some()
            && self.can_save_layout()
            && Instant::now() > self.suppress_layout
        {
            self.save_layout(window, cx);
        }
    }

    fn schedule_window_fit(&mut self, cx: &Context<Self>) {
        if !self.fit_pending || self.fit_scheduled || self.manually_resized.get() {
            return;
        }
        self.fit_scheduled = true;
        let handle = self.window_handle;
        cx.spawn(async move |view, cx| {
            let request = handle.update(cx, |_, window, cx| {
                view.update(cx, |view, cx| {
                    view.fit_scheduled = false;
                    if !view.fit_pending || view.manually_resized.get() {
                        return None;
                    }
                    let request = FitRequest::new(window, view.ui.video_aspect_ratio?, cx)?;
                    #[cfg(unix)]
                    {
                        view.expected_window_size = Some(request.0);
                        view.suppress_layout = Instant::now() + Duration::from_millis(500);
                    }
                    view.fit_pending = false;
                    Some(request)
                })
                .ok()
                .flatten()
            });
            if let Ok(Some(request)) = request {
                // SetWindowPos dispatches window messages synchronously.
                #[cfg(windows)]
                request.apply();
                #[cfg(unix)]
                let _ = handle.update(cx, |_, window, _| request.apply(window));
            }
        })
        .detach();
    }

    #[cfg(windows)]
    pub(super) fn picture(&self) -> super::picture::Picture {
        self.controller.picture
    }
    #[cfg(windows)]
    pub(super) fn picture_output(&self) -> Option<&'static str> {
        self.renderer.as_ref().and_then(VideoRenderer::output_label)
    }
    #[cfg(windows)]
    pub(super) fn change_picture(&mut self, next: super::picture::Picture, cx: &mut Context<Self>) {
        if next == self.controller.picture {
            return;
        }
        self.preferences.invalidate();
        if let Err(e) = self.controller.adjust_picture(next) {
            eprintln!("Apply picture: {e}");
        }
        self.schedule_samples(cx);
        cx.notify();
    }

    fn poll_transport(&mut self) {
        #[cfg(windows)]
        if self
            .controller
            .replacing_playing_file()
            .is_some_and(quick_open::previews::is_video_file)
            && self.video_error.is_none()
            && let Some(renderer) = &self.renderer
            && renderer.submitted_video
            && renderer.plain_video()
            && !renderer.preview_hidden()
        {
            self.controller.defer_replacement_queries();
        }
        self.controller.poll();
    }

    fn schedule_samples(&mut self, cx: &Context<Self>) {
        if self.sample_task.is_some() {
            return;
        }
        let mut first_delay = self.controller.first_key_sample();
        let executor = cx.background_executor().clone();
        self.sample_task = Some(cx.spawn(async move |view, cx| {
            loop {
                let sampled = Instant::now();
                let delay = first_delay.take().unwrap_or(SAMPLE_INTERVAL);
                executor.timer(delay).await;
                let result = view.update(cx, |view, cx| {
                    #[cfg(windows)]
                    openplayer_renderer::Cadence::mark_startup("sample_begin");
                    view.poll_transport();
                    #[cfg(windows)]
                    openplayer_renderer::Cadence::mark_startup("sample_polled");
                    let state = view.controller.snapshot();
                    view.apply(state, cx, false);
                    #[cfg(windows)]
                    openplayer_renderer::Cadence::mark_startup("sample_end");
                    openplayer_tasks::BACKGROUND.observe(
                        view.ui.advancing,
                        sampled.elapsed().saturating_sub(delay) > Duration::from_millis(32),
                    );
                    let keep_sampling =
                        view.controller.needs_poll() || Instant::now() < view.sample_until;
                    if !keep_sampling {
                        #[cfg(windows)]
                        if let Some(renderer) = &view.renderer {
                            renderer.idle();
                        }
                        view.sample_task = None;
                    }
                    keep_sampling
                });
                if !result.unwrap_or(false) {
                    break;
                }
            }
        }));
    }

    fn drop_paths(&mut self, paths: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        if paths.0.iter().any(|p| super::plugin_open::is_package(p)) {
            self.preview_plugin_files(paths.0.to_vec(), cx);
            return;
        }
        if self.media_properties.is_some() || self.package_review_open() {
            return;
        }
        let append_to_playlist = self.playlist_drop_target(window);
        if !append_to_playlist
            && (self.drop_export_files(&paths.0, cx) || self.drop_wall_files(&paths.0, cx))
        {
            return;
        }
        if !self.accept_quick_drop(&paths.0, cx) {
            let paths = paths
                .0
                .iter()
                .map(|path| path.to_string_lossy().into_owned())
                .collect();
            if append_to_playlist {
                self.open_files_to(
                    FileRequest::from_selection(paths),
                    opening::Destination::Playlist,
                    cx,
                );
            } else {
                self.playback(PlaybackCommand::Open(paths), cx);
            }
        }
    }

    pub(in crate::player) fn open_quick_media_properties(
        &mut self,
        path: std::path::PathBuf,
        cx: &mut Context<Self>,
    ) {
        self.exit_quick_address();
        self.restore_quick_focus = true;
        let title = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned();
        self.media_properties = Some(MediaProperties {
            title: title.into(),
            location: Some(path.clone()),
            status: MediaPropertiesStatus::Loading,
            copied: false,
        });
        let work = cx
            .background_executor()
            .spawn(async move { super::media_info::probe_local(&path) });
        self.media_properties_task = Some(cx.spawn(async move |view, cx| {
            let result = work.await;
            let _ = view.update(cx, |view, cx| {
                if let Some(properties) = &mut view.media_properties {
                    properties.status = match result {
                        Ok(info) => MediaPropertiesStatus::Ready(Box::new(info)),
                        Err(error) => {
                            eprintln!("OpenPlayer media properties: {error:#}");
                            MediaPropertiesStatus::Failed
                        }
                    };
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    fn open_active_media_properties(&mut self, cx: &mut Context<Self>) {
        if let Some((title, location, info)) = self.controller.active_media_info() {
            self.media_properties_task = None;
            self.media_properties = Some(MediaProperties {
                title: title.into(),
                location,
                status: MediaPropertiesStatus::Ready(Box::new(info)),
                copied: false,
            });
            cx.notify();
        }
    }

    fn close_media_properties(&mut self, cx: &mut Context<Self>) {
        self.media_properties_task = None;
        self.media_properties = None;
        self.activity(cx);
        cx.notify();
    }

    pub(super) fn send(&mut self, kind: &str, value: Value, cx: &mut Context<Self>) {
        match kind {
            "togglePlaylistPin" => {
                if self.ui.playlist {
                    self.playlist_ui.pinned = !self.playlist_ui.pinned;
                    cx.notify();
                }
                return;
            }
            "toggleSpeed" | "toggleLoop" | "toggleTracks" | "openTracks" => {
                self.cancel_click();
                self.close_playback_control_popup();
                self.playlist_ui.close_popup();
                if self.ui.playlist && !self.playlist_ui.pinned {
                    self.controller.dispatch("togglePlaylist", Value::Null);
                }
            }
            "togglePlaylist" => {
                self.cancel_click();
                let covered = self.close_playback_control_popup()
                    || self
                        .ui
                        .panel
                        .is_some_and(|p| p.covers_playlist(self.last_window_size.width));
                self.controller.dismiss_playback_panels(true);
                // A narrow window or plugin temporarily covers a pinned list.
                // Reveal it without flipping the underlying visibility bit.
                if covered && self.ui.playlist {
                    self.after_command(cx);
                    return;
                }
            }
            _ => {}
        }
        if matches!(kind, "openSettings" | "openPlugins") {
            if self.inline_settings() && kind == "openSettings" {
                self.sync_settings_window(cx);
            }
            self.bring_preferences_forward(cx);
        }
        if kind == "planAction" {
            self.plan_ui(value, cx);
            return;
        }
        if kind == "aiControl" {
            self.control_action(value, cx);
            return;
        }
        #[cfg(windows)]
        if let Some(i) = super::picture::CHANNELS.iter().position(|&key| key == kind) {
            if let Some(level) = value.as_f64().filter(|v| v.is_finite()) {
                let mut picture = self.controller.picture;
                let min = super::picture::Picture::min(i);
                picture.levels[i] = (level.round() as i32).clamp(0, 100 - min) + min;
                self.change_picture(picture, cx);
            }
            return;
        }
        if kind == "settingsSection" && !self.settings_search.query.is_empty() {
            self.settings_search = search_box::SearchBox::new(false, cx);
            cx.notify();
        }
        match kind {
            "themeDesigner" => {
                self.open_designer(cx);
                return;
            }
            "themeMarket" => {
                self.send("settingsSection", json!("plugins"), cx);
                self.go_to_plugin_tab(1, cx);
                self.center_command(&json!(["category", "themes"]), cx);
                return;
            }
            "themeImport" => {
                self.import_themes(cx);
                return;
            }
            "center" => {
                self.center_command(&value, cx);
                return;
            }
            "studio" => {
                self.studio_command(&value, cx);
                return;
            }
            "reloadPlugins" => {
                self.load_plugins(cx);
                return;
            }
            "togglePlugin" => {
                if let Some(id) = value.as_str() {
                    self.toggle_plugin(id, cx);
                }
            }
            "expandPluginSettings" => {
                if let Some(id) = value.as_str() {
                    self.toggle_plugin_details(id, cx);
                }
                return;
            }
            "checkPluginUpdate" | "installPluginUpdate" => {
                if let Some(id) = value.as_str() {
                    self.request_plugin_update(id, kind == "installPluginUpdate", cx);
                }
                return;
            }
            "togglePluginPlaybackControl" => {
                if let Some(id) = value.as_str() {
                    self.toggle_plugin_playback_control(id);
                }
            }
            "togglePlaybackPlugin" | "choosePlaybackPlugin" => {
                self.open_playback_control_popup(
                    value.as_str(),
                    kind == "togglePlaybackPlugin",
                    cx,
                );
                return;
            }
            "closePlaybackPlugin" => {
                if self.close_playback_control_popup() {
                    self.activity(cx);
                    cx.notify();
                }
                return;
            }
            "runPluginAction" | "runPlaybackPluginAction" | "runTrackPluginAction" => {
                if let (Some(plugin), Some(action)) = (value[0].as_str(), value[1].as_str()) {
                    let origin = match kind {
                        "runPlaybackPluginAction" => ActionOrigin::Playback,
                        "runTrackPluginAction" => ActionOrigin::Tracks,
                        _ => ActionOrigin::Settings,
                    };
                    self.run_plugin_action(plugin.to_owned(), action.to_owned(), origin, cx);
                }
                return;
            }
            "captureFrame"
            | "captureToggleRecording"
            | "captureOpenDirectory"
            | "captureChooseDirectory"
            | "captureUseDownloads"
            | "captureFps"
            | "captureSource"
            | "captureSubtitles"
            | "captureImageFormat"
            | "captureRecordingFormat"
            | "captureRecordingCodec"
            | "captureRecordingAcceleration"
            | "captureReveal" => {
                self.dispatch_capture_controls(kind, value, cx);
                return;
            }
            "subtitleStyle" => {
                if let Ok(setting) = serde_json::from_value(value) {
                    self.update_subtitle_style_control(Some(setting), cx);
                }
                return;
            }
            "resetSubtitleStyle" => {
                self.update_subtitle_style_control(None, cx);
                return;
            }
            #[cfg(windows)]
            "setFrameGeneration" => {
                if let Ok(factor) = serde_json::from_value::<
                    Option<openplayer_plugin_sdk::FrameGenerationFactor>,
                >(value)
                {
                    self.select_video_effect(
                        VideoEffect::FrameGeneration,
                        factor.map(EffectChoice::FrameGeneration),
                        cx,
                    );
                }
                return;
            }
            #[cfg(windows)]
            "setFrameGenerationResolution" => {
                if let Ok(resolution) = serde_json::from_value(value) {
                    self.controller.set_frame_generation_resolution(resolution);
                    cx.notify();
                }
                return;
            }
            #[cfg(windows)]
            "setNeuralRendering" => {
                if let Some(enabled) = value.as_bool() {
                    self.select_video_effect(
                        VideoEffect::NeuralRendering,
                        enabled.then_some(EffectChoice::NeuralRendering),
                        cx,
                    );
                }
                return;
            }
            #[cfg(windows)]
            "setFrameGenerationGpu" | "setNeuralRenderingGpu" => {
                if let Ok(gpu) = serde_json::from_value(value) {
                    let effect = if kind == "setFrameGenerationGpu" {
                        VideoEffect::FrameGeneration
                    } else {
                        VideoEffect::NeuralRendering
                    };
                    self.select_compute_gpu(effect, gpu, cx);
                }
                return;
            }
            #[cfg(windows)]
            "refreshComputeGpus" => {
                self.refresh_compute_adapters(cx);
                return;
            }
            #[cfg(windows)]
            "setNeuralRenderingStrength"
            | "setNeuralRenderingDetail"
            | "setNeuralRenderingTone"
            | "setNeuralRenderingSkinDetail"
            | "setNeuralRenderingSkinMask"
            | "setNeuralRenderingStyle"
            | "setNeuralRenderingRate" => {
                self.update_neural_rendering_controls(kind, value, cx);
                return;
            }
            #[cfg(windows)]
            "compareNeuralRendering" => {
                if let Some(original) = value.as_bool() {
                    self.compare_neural_rendering(original);
                    cx.notify();
                }
                return;
            }
            #[cfg(windows)]
            "openEnhancementRuntime" => {
                let effect = match value.as_str() {
                    Some("xefg") => VideoEffect::FrameGeneration,
                    Some("dlssnr") => VideoEffect::NeuralRendering,
                    _ => return,
                };
                self.open_enhancement_runtime(effect, cx);
                return;
            }
            "checkForUpdates" => {
                self.check_for_updates(cx);
                return;
            }
            "upgradeMajor" => {
                if self.update_status.can_check()
                    && let Some(offer) = self.major_upgrade.take()
                {
                    self.update_status = UpdateStatus::Available(offer, None);
                    self.download_update(cx);
                }
                return;
            }
            "downloadUpdate" => {
                self.download_update(cx);
                return;
            }
            "restartUpdate" => {
                if let Some(path) = self.update_status.restart_path() {
                    cx.set_restart_path(path.to_owned());
                    cx.restart();
                }
                return;
            }
            "installUpdate" => {
                self.install_update(cx);
                return;
            }
            "togglePlayback" if self.ui.media.is_none() && !self.controller.has_queue() => {
                self.show_quick_open(QuickOpenMode::Open, cx);
                return;
            }
            "openMedia" | "appendFiles" | "appendFolder" => {
                let mode = match kind {
                    "appendFiles" => QuickOpenMode::AppendFiles,
                    "appendFolder" => QuickOpenMode::AppendFolder,
                    _ => QuickOpenMode::Open,
                };
                self.show_quick_open(mode, cx);
                return;
            }
            "addSubtitle" => {
                self.prompt_subtitle(cx);
                return;
            }
            _ => self.controller.dispatch(kind, value),
        }
        self.after_command(cx);
        if kind == "toggleMute" {
            self.show_volume(cx);
        }
    }

    pub(super) fn playback(&mut self, command: PlaybackCommand, cx: &mut Context<Self>) {
        let append = matches!(command, PlaybackCommand::Append(_));
        if let PlaybackCommand::Open(paths) | PlaybackCommand::Append(paths) = command {
            if !paths.is_empty() {
                self.open_files(FileRequest::start(paths), append, cx);
            }
            return;
        }
        self.controller.playback(command);
        self.after_command(cx);
    }

    pub(super) fn after_command(&mut self, cx: &mut Context<Self>) {
        self.poll_transport();
        let state = self.controller.snapshot();
        self.apply(state, cx, true);
        if self.ui.settings.as_deref() == Some("plugins") && self.plugins.needs_discovery() {
            self.load_plugins(cx);
        }
        if self.ui.settings.as_deref() == Some("about")
            && matches!(self.update_status, UpdateStatus::Idle)
        {
            self.check_for_updates(cx);
        }
        self.sample_until = Instant::now() + SETTLE_TIME;
        self.schedule_samples(cx);
    }

    pub(super) fn send_in_window(
        &mut self,
        kind: &'static str,
        value: Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if kind != "contextItem" {
            self.send(kind, value, cx);
            return;
        }
        match value.as_str() {
            // Reuse the shortcut path. Dispatching directly to the controller
            // cannot raise an existing Settings window when the page is unchanged.
            Some(action @ ("togglePlaylist" | "toggleTracks" | "openSettings" | "openPlugins")) => {
                self.controller.dispatch("closeContext", Value::Null);
                self.send(action, Value::Null, cx);
            }
            Some("toggleFullscreen") => {
                self.send("closeContext", Value::Null, cx);
                self.toggle_fullscreen(window, cx);
            }
            Some("toggleAlwaysOnTop") => {
                self.send("closeContext", Value::Null, cx);
                self.toggle_topmost(window, cx);
            }
            Some("closeWindow") => {
                if self.may_close_after_exports(window, cx) {
                    window.remove_window();
                }
            }
            Some("mediaProperties") => {
                self.send("closeContext", Value::Null, cx);
                self.open_active_media_properties(cx);
            }
            Some("fitWindowToVideo") => {
                self.send("closeContext", Value::Null, cx);
                self.request_window_fit(cx);
            }
            Some(action @ ("openMedia" | "appendFiles" | "appendFolder" | "addSubtitle")) => {
                self.send("closeContext", Value::Null, cx);
                match action {
                    "addSubtitle" => self.prompt_subtitle(cx),
                    "appendFiles" => self.show_quick_open(QuickOpenMode::AppendFiles, cx),
                    "appendFolder" => self.show_quick_open(QuickOpenMode::AppendFolder, cx),
                    _ => self.show_quick_open(QuickOpenMode::Open, cx),
                }
            }
            _ => self.send(kind, value, cx),
        }
    }

    fn prompt_subtitle(&mut self, cx: &mut Context<Self>) {
        if self.picker_open {
            return;
        }
        self.picker_open = true;
        self.last_stage_click = None;
        cx.notify();
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |view, cx| {
            let result = paths.await;
            let _ = view.update(cx, |view, cx| {
                view.picker_open = false;
                match result {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.first() {
                            view.send("addSubtitlePath", json!(path), cx);
                        }
                    }
                    Ok(Err(error)) => {
                        view.video_error = Some(error.to_string());
                    }
                    _ => {}
                }
                view.activity(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn controls_idle(&self) -> bool {
        self.ui.hide_delay != 0
            && self.last_activity.elapsed() >= Duration::from_secs(self.ui.hide_delay)
    }

    fn pointer_left(&mut self, cx: &mut Context<Self>) {
        self.dismiss_filmstrip(cx);
        self.stage_press = None;
        self.drag_origin = None;
        self.over_controls = [false; 2];
        self.pointer_exited = true;
        self.last_pointer = None;
        self.idle_task = None;
        cx.notify();
    }

    fn activity(&mut self, cx: &mut Context<Self>) {
        if self.controls_idle() || !self.chrome_visible {
            cx.notify();
        }
        self.last_activity = Instant::now();
        self.arm_idle(cx);
    }

    fn arm_idle(&mut self, cx: &Context<Self>) {
        if self.ui.hide_delay == 0 || self.idle_task.is_some() {
            return;
        }
        let executor = cx.background_executor().clone();
        let delay = Duration::from_secs(self.ui.hide_delay);
        let mut remaining = delay.saturating_sub(self.last_activity.elapsed());
        self.idle_task = Some(cx.spawn(async move |view, cx| {
            loop {
                executor.timer(remaining).await;
                let result = view.update(cx, |view, cx| {
                    let remaining = delay.saturating_sub(view.last_activity.elapsed());
                    if remaining.is_zero() {
                        view.idle_task = None;
                        cx.notify();
                    }
                    remaining
                });
                match result {
                    Ok(delay) if !delay.is_zero() => remaining = delay,
                    _ => break,
                }
            }
        }));
    }

    fn show_indicator(&mut self, glyph: &'static str, value: SharedString, cx: &mut Context<Self>) {
        self.indicator = Some((glyph, value));
        let executor = cx.background_executor().clone();
        self.feedback_task = Some(cx.spawn(async move |view, cx| {
            executor.timer(FEEDBACK_TIME).await;
            let _ = view.update(cx, |view, cx| {
                view.feedback_task = None;
                view.indicator = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn show_volume(&mut self, cx: &mut Context<Self>) {
        self.show_indicator(self.volume_glyph(), self.volume_text().into(), cx);
    }

    pub(super) fn timeline(&self) -> (f64, String, String) {
        let position = self.seek_preview.unwrap_or_else(|| {
            self.playback_clock
                .position(Instant::now(), self.ui.duration)
        });
        (
            position,
            time_label(position, &self.ui),
            time_label(self.ui.duration, &self.ui),
        )
    }

    fn titlebar(&self, actions: Vec<gpui::AnyElement>, window: &Window, cx: &Context<Self>) -> Div {
        let palette = self.palette;
        let (maximize_icon, maximize_label) = if window.is_fullscreen() {
            ("exitFullscreen", "controls.exitFullscreen")
        } else if window.is_maximized() {
            ("restore", "controls.restore")
        } else {
            ("maximize", "controls.maximizeWindow")
        };
        let caption_button =
            |name, label| tooltip(caption(name, palette), self.ui.label(label), palette);
        let minimize = caption_button("minimize", "controls.minimize");
        let close = caption_button("close", "controls.close");
        // GPUI skips non-client hit testing in Windows fullscreen, so those
        // caption buttons must handle ordinary clicks there too.
        let (minimize, close) = if cfg!(windows) && !window.is_fullscreen() {
            (
                minimize.window_control_area(WindowControlArea::Min),
                close.window_control_area(WindowControlArea::Close),
            )
        } else {
            (
                minimize.on_click(|_, window, _| window.minimize_window()),
                close.on_click(cx.listener(|v, _, window, cx| {
                    if v.may_close_after_exports(window, cx) {
                        window.remove_window();
                    }
                })),
            )
        };
        caption_strip(palette, 10., window)
            .when(!window.is_fullscreen(), |strip| {
                strip.child(
                    div()
                        .id("titlebar-actions")
                        .flex()
                        .max_w((window.viewport_size().width - px(184.)).max(px(0.)))
                        .overflow_x_scroll()
                        .children(actions),
                )
            })
            // AppKit can't miniaturize a window in its native fullscreen Space.
            .when(
                !cfg!(target_os = "macos") || !window.is_fullscreen(),
                |strip| strip.child(minimize),
            )
            .child(
                // Client-area hit testing keeps Windows from showing Snap Layout on hover.
                caption_button(maximize_icon, maximize_label).on_click(cx.listener(
                    |v, _, window, cx| {
                        if window.is_fullscreen() {
                            v.toggle_fullscreen(window, cx);
                            return;
                        }
                        v.layout_changed.set(true);
                        #[cfg(unix)]
                        window.zoom_window();
                        #[cfg(windows)]
                        if let Ok(handle) = hwnd(window) {
                            let show = if window.is_maximized() {
                                SW_RESTORE
                            } else {
                                SW_MAXIMIZE
                            };
                            let _ = unsafe { ShowWindowAsync(HWND(handle as *mut c_void), show) };
                        }
                    },
                )),
            )
            .child(close)
    }

    fn stage(&self, window: &Window, cx: &Context<Self>) -> Div {
        let palette = self.palette;
        let show_welcome = self.ui.media.is_none();
        #[cfg(windows)]
        let show_welcome = show_welcome
            || (!self.ui.audio_only
                && self.video_error.is_none()
                && (self.controller.awaiting_playback_core()
                    || self
                        .renderer
                        .as_ref()
                        .is_some_and(|r| !r.submitted_video && r.plain_video())));
        let viewport = f32::from(window.viewport_size().width);
        let open_label = self.ui.label(if self.picker_open {
            "media.openingFilePicker"
        } else {
            "media.doubleClickOpen"
        });
        div()
            .absolute()
            .inset_0()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::pointer_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::pointer_up))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::auxiliary_button))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::auxiliary_button))
            .on_mouse_down(
                MouseButton::Navigate(gpui::NavigationDirection::Back),
                cx.listener(Self::auxiliary_button),
            )
            .on_mouse_down(
                MouseButton::Navigate(gpui::NavigationDirection::Forward),
                cx.listener(Self::auxiliary_button),
            )
            .on_scroll(cx.listener(Self::wheel))
            .when(show_welcome, |el| {
                el.bg(palette.surface)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap_2()
                            .child(logo(palette.accent, (viewport * 0.105).clamp(84., 136.)))
                            .child(
                                div()
                                    .text_size(px((viewport * 0.02).clamp(18., 26.)))
                                    .text_color(palette.muted)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(open_label),
                            ),
                    )
            })
            .when_some(
                self.ui.media.as_ref().filter(|_| self.ui.audio_only),
                |el, media| {
                    let codec = self
                        .ui
                        .audio_codec
                        .as_deref()
                        .unwrap_or("audio")
                        .to_uppercase();
                    let phase = if self.ui.duration > 0. {
                        self.playback_clock
                            .position(Instant::now(), self.ui.duration)
                    } else {
                        self.playback_clock.position(Instant::now(), f64::INFINITY)
                    } / AUDIO_BAR_CYCLE;
                    let (_, current, total) = self.timeline();
                    el.bg(palette.surface)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .items_center()
                                .gap_3()
                                .child(div().flex().items_center().gap_2().children(
                                    AUDIO_BAR_HEIGHTS.into_iter().enumerate().map(
                                        |(index, base)| {
                                            let height = if self.reduced_motion {
                                                base
                                            } else {
                                                let wave = ((phase - index as f64 * 0.12)
                                                    * std::f64::consts::TAU)
                                                    .cos();
                                                base * (0.86 + wave as f32 * 0.14)
                                            };
                                            div()
                                                .w(px(7.))
                                                .h(px(height))
                                                .rounded_full()
                                                .bg(palette.accent_border)
                                        },
                                    ),
                                ))
                                .child(
                                    div()
                                        .font_weight(FontWeight::BOLD)
                                        .text_size(px(22.))
                                        .child(media.name.clone()),
                                )
                                .child(
                                    div()
                                        .text_color(palette.muted)
                                        .child(format!("{codec} · {current} / {total}")),
                                ),
                        )
                },
            )
    }
}

impl Render for PlayerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.icons.flush(window);
        #[cfg(target_os = "macos")]
        if super::isolation::preview::take_start_failure() {
            self.show_indicator("info", self.ui.label("media.previewUnavailable"), cx);
        }
        if !window.has_active_prompt() {
            if std::mem::take(&mut self.restore_quick_focus) {
                self.focus.focus(window, cx);
            }
            self.focus_pending_stream(window, cx);
        }
        self.sync_playback_core(window, cx);
        self.sync_playback_power(cx);
        let mini = self.mini_layout(window);
        if mini.is_none_or(|layout| layout.preview.is_none()) {
            self.mini.cancel_drag();
        }
        if let Some(renderer) = &mut self.renderer {
            renderer.viewport = mini.map(|layout| layout.preview.unwrap_or_default());
        }
        if self.video_error.is_none()
            && let Err(error) = self.draw_video(window, cx)
        {
            self.video_error = Some(error.to_string());
            eprintln!("Video draw failed: {error:#}");
        }
        #[cfg(windows)]
        self.check_launch(window);
        if self.ui.audio_only
            && self.ui.advancing
            && !self.reduced_motion
            && window.visibility().is_visible()
        {
            window.request_animation_frame();
        }
        let has_panel = self.ui.panel.is_some()
            || (self.ui.playlist && !self.has_playback_control_popup())
            || self.inline_settings()
            || self.ui.stream.is_some();
        let body_modal = self.guest_blocks_player()
            || has_panel
            || self.ui.context.is_some()
            || self.quick_open.is_some()
            || self.media_properties.is_some();
        let modal = body_modal
            || self.picker_open
            || self.package_review_open()
            || self
                .external_drag
                .as_ref()
                .is_some_and(|d| d.package_count > 0);
        let empty_overflow = self.playback_overflow_open()
            && !self
                .playback_toolbar_layout(window.viewport_size().width)
                .has_overflow;
        if body_modal
            || (self.picker_open && self.capture_panel_plugin().is_none())
            || empty_overflow
        {
            self.close_playback_control_popup();
        }
        let pinned = modal
            || self.has_playback_control_popup()
            || self.seek_preview.is_some()
            || self.slider_drag.is_some()
            || self.volume_control.dragging();
        // Some backends deliver the first move before the native hover change.
        let hovered =
            !self.pointer_exited && (window.is_window_hovered() || self.last_pointer.is_some());
        if hovered && !self.was_hovered {
            self.last_activity = Instant::now();
        }
        if !hovered {
            self.last_pointer = None;
        }
        if !hovered || modal {
            self.over_controls = [false; 2];
        }
        if window.is_fullscreen() {
            self.over_controls[0] = false;
        }
        self.was_hovered = hovered;
        let idle = self.controls_idle();
        let show_chrome = !self.adjusting_picture()
            && (pinned
                || self.ui.hide_delay == 0
                || (hovered
                    && (!idle
                        || self.over_controls.contains(&true)
                        || self.volume_control.hovered()
                        || self.filmstrip.is_some())));
        if self.chrome_visible != show_chrome {
            self.transport_tick = None;
            self.chrome_visible = show_chrome;
        }
        let volume_allowed = show_chrome
            && hovered
            && self.ui.context.is_none()
            && !self.inline_settings()
            && self.ui.stream.is_none()
            && !self.has_playback_control_popup()
            && !self.picker_open
            && self.quick_open.is_none()
            && self.media_properties.is_none();
        if !volume_allowed {
            self.volume_control.reset();
        }
        if hovered && !idle {
            self.arm_idle(cx);
        }
        if hovered && !modal && !show_chrome && self.platform.is_cursor_visible() {
            self.platform.hide_cursor_until_mouse_moves();
        }
        let reduced = self.reduced_motion || cx.reduce_motion();
        let now = self.clock.elapsed();
        if self.preferences.window.is_none()
            && self
                .language_reveal
                .advance(now, reduced || self.ui.settings.is_none())
            && window.visibility().is_visible()
        {
            window.request_animation_frame();
        }
        let chrome = self
            .chrome_motion
            .sample(chrome_transition(show_chrome, reduced), now, false);
        super::motion::request_frame(chrome, window);
        #[cfg(all(windows, test))]
        {
            self.chrome_alpha = chrome.target().alpha();
        }
        let panel = motion(&mut self.panel_motion, now, has_panel, reduced, window);
        let section_motion = self.settings_entrance.frame(
            self.ui
                .settings
                .as_ref()
                .filter(|_| self.preferences.window.is_none()),
            now,
            reduced,
            window,
        );
        let media_motion =
            self.media_panel_entrance
                .frame(self.ui.panel.as_ref(), now, reduced, window);
        let context_motion = self.context_entrance.frame(
            self.ui.context.as_ref().map(|menu| &menu.position),
            now,
            reduced,
            window,
        );
        if self.preferences.window.is_none() {
            self.animate_plugin_details(now, reduced, window, cx);
        }
        let playback_popup_motion = self.sample_playback_control_popup(now, reduced, window);

        let view = cx.weak_entity();
        let release_view = view.clone();
        let file_exit = view.clone();
        let exit_view = view.clone();
        let pointer_activity = canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                window.on_mouse_event(
                    move |event: &gpui::FileDropEvent, phase, _, cx: &mut App| {
                        if phase == DispatchPhase::Capture
                            && matches!(
                                event,
                                gpui::FileDropEvent::Exited | gpui::FileDropEvent::Ended
                            )
                        {
                            let _ = file_exit.update(cx, |view, cx| {
                                if view.external_drag.take().is_some() {
                                    cx.notify();
                                }
                            });
                        }
                    },
                );
                // A modal can disappear between the last move and the exit.
                // Invalidate the player itself even when the stage never saw a hover.
                window.on_mouse_event(move |_: &MouseExitEvent, phase, _, cx: &mut App| {
                    if phase == DispatchPhase::Capture {
                        let _ = exit_view.update(cx, |view, cx| view.pointer_left(cx));
                    }
                });
                window.on_mouse_event(
                    move |event: &MouseMoveEvent, phase, window, cx: &mut App| {
                        if phase == DispatchPhase::Capture {
                            let _ = view.update(cx, |view, cx| {
                                // Captured and non-client moves can arrive after MouseExited.
                                let size = window.viewport_size();
                                let p = event.position;
                                if event.pressed_button.is_none()
                                    && (p.x < px(0.)
                                        || p.y < px(0.)
                                        || p.x >= size.width
                                        || p.y >= size.height)
                                {
                                    if !view.pointer_exited {
                                        view.pointer_left(cx);
                                    }
                                    return;
                                }
                                if std::mem::take(&mut view.pointer_exited) || !view.was_hovered {
                                    cx.notify();
                                }
                                if view.last_pointer != Some(event.position) {
                                    view.last_pointer = Some(event.position);
                                    view.activity(cx);
                                    view.track_filmstrip(event.position, cx);
                                }
                                if !view.move_mini(event, cx) {
                                    view.pointer_move(event, window, cx);
                                }
                            });
                        }
                    },
                );
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _window, cx: &mut App| {
                    if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                        #[cfg(windows)]
                        input::track_leave_after_click(_window);
                        let _ = release_view.update(cx, |view, cx| {
                            // GPUI turns an external drop into a left mouse-up.
                            // A deferred layer may occlude the root hitbox, so
                            // don't rely on a bubbling on_drop for external files.
                            if let Some(drag) = view.external_drag.take() {
                                if cx.stop_active_drag(_window) {
                                    cx.stop_propagation();
                                    view.drop_paths(&drag.paths, _window, cx);
                                    return;
                                }
                                cx.notify();
                            }
                            view.drag_origin = None;
                            if view.finish_mini(event.position, cx) {
                                cx.stop_propagation();
                                return;
                            }
                            if view.slider_drag.is_some() {
                                view.release_slider(event.position.x, cx);
                                cx.stop_propagation();
                                return;
                            }
                            view.finish_sidebar();
                            view.finish_wall_drag(event.position, cx);
                            view.finish_volume_drag(event.position.y, cx);
                        });
                    }
                });
            },
        )
        .size(px(0.));

        let palette = self.palette;
        let mut root = div()
            .id("openplayer")
            .size_full()
            .bg(rgb(0x000000))
            .font_family(if cfg!(windows) {
                "Segoe UI"
            } else {
                ".SystemUIFont"
            })
            .text_size(px(14.))
            .text_color(palette.text)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::keyboard))
            .on_key_up(cx.listener(Self::release_seek_key))
            .on_drag_move(
                cx.listener(|v, event: &gpui::DragMoveEvent<ExternalPaths>, _, cx| {
                    if v.external_drag.is_none() {
                        let paths = event.drag(cx);
                        let package_count = paths
                            .paths()
                            .iter()
                            .filter(|p| super::plugin_open::is_package(p))
                            .count();
                        v.external_drag = Some(ExternalDrag {
                            has_media: paths
                                .paths()
                                .iter()
                                .any(|p| crate::media_paths::is_supported_media_path(p)),
                            paths: paths.clone(),
                            package_count,
                        });
                        if package_count > 0 {
                            cx.notify();
                        }
                    }
                }),
            )
            .child(pointer_activity);
        let mut overlay = div().absolute().inset_0();
        #[cfg(unix)]
        if mini.is_none()
            && let Some(frame) = self.renderer.as_ref().and_then(VideoRenderer::frame)
        {
            overlay = overlay.child(frame.element(true));
            #[cfg(target_os = "macos")]
            if window.scale_factor() == 1. && !window.is_fullscreen() {
                overlay = overlay.child(super::unix_window::video_corners());
            }
        }
        let grid = self.video_grid(window, cx);
        let wall_open = grid.is_some();
        let expanded = self.workspace_expanded();
        if let Some(grid) = grid {
            overlay = overlay.child(grid);
        } else if expanded {
            // The workspace replaces the empty-player prompt or audio artwork.
            overlay = overlay.child(div().absolute().inset_0().bg(palette.surface));
        } else {
            overlay = overlay
                .child(self.stage(window, cx))
                .children(self.service_caption(show_chrome));
        }
        self.sync_sampling(cx);
        let show_monitor = self.monitor && !wall_open && !expanded;
        #[cfg(windows)]
        self.monitor_memory(self.video_monitor_visible(), cx);
        if show_monitor {
            overlay = overlay.child(self.performance_monitor(window));
        }

        let (browser, browser_animating) = self.quick_open_view(window, cx);
        // The decoder and its cached images are released on pointer exit.
        // Keep only the transition alive so the tab can fade back in.
        let previewing = self.filmstrip.is_some() && self.ui.show_filename && mini.is_none();
        let overlap =
            self.preview_overlap
                .sample(preview_overlap_transition(previewing), now, reduced);
        if !cfg!(windows) {
            super::motion::request_frame(overlap, window);
        }
        // A stationary pointer on Windows can leave a next-frame request
        // waiting for another WM_PAINT, especially with no video or on pause.
        // Share one wake-up with browser menus, search and listing transitions.
        let fade = cfg!(windows)
            && (chrome.is_animating()
                || overlap.is_animating()
                || playback_popup_motion.is_animating()
                || browser_animating);
        let update_time = show_chrome
            && self.ui.advancing
            && self.ui.duration > 0.
            && self.seek_preview.is_none();
        if !(fade || update_time) || !window.visibility().is_visible() {
            self.transport_tick = None;
        } else if self.transport_tick.is_none() {
            let timer = cx
                .background_executor()
                .timer(Duration::from_millis(if fade { 12 } else { 33 }));
            self.transport_tick = Some(cx.spawn(async move |view, cx| {
                timer.await;
                let _ = view.update(cx, |view, cx| {
                    view.transport_tick = None;
                    if fade || (view.chrome_visible && view.ui.advancing) {
                        cx.notify();
                    }
                });
            }));
        }
        if chrome.is_mounted() {
            let target = chrome.target();
            let actions = if window.is_fullscreen() {
                vec![]
            } else {
                self.titlebar_actions(cx)
            };
            let width = f32::from(window.viewport_size().width);
            let top_space = width - 176. - actions.len() as f32 * 34.;
            let filename = if !wall_open && !expanded && mini.is_none() {
                self.ui.video_filename()
            } else {
                None
            };
            let at_top = self.ui.filename_position == FilenamePosition::TopLeft
                && top_space >= 110.
                && !(show_monitor && window.is_fullscreen());
            let (upper, lower) = if at_top {
                (filename, None)
            } else {
                (None, filename)
            };
            let controls = div()
                .absolute()
                .inset_0()
                .opacity(target.alpha().clamp(0., 1.))
                .when_some(upper, |el, name| {
                    let font = px(f32::from(self.ui.filename_size));
                    let height = font + px(14.);
                    el.child(
                        div()
                            .absolute()
                            .top(px(10.))
                            .left(px(24.))
                            .h(height)
                            .max_w(px(top_space.min(width * 0.62)))
                            .px(px(11.))
                            .rounded(px(9.))
                            .map(|panel| {
                                super::widgets::chrome_fill(panel, palette.titlebar, window)
                            })
                            .text_color(palette.text)
                            .text_size(font)
                            .line_height(height)
                            .truncate()
                            .text_ellipsis_middle()
                            .child(name),
                    )
                })
                .child(
                    self.titlebar(actions, window, cx)
                        .id("player-titlebar")
                        .on_hover(cx.listener(|view, over, _, cx| {
                            view.over_controls[0] = *over;
                            view.activity(cx);
                        })),
                )
                .when(!wall_open && (!expanded || self.ui.audio_only), |el| {
                    el.child(
                        self.transport(
                            target.y_px(),
                            volume_allowed,
                            lower,
                            1. - overlap.target().alpha().clamp(0., 1.),
                            window,
                            cx,
                        )
                        .id("player-transport")
                        .on_hover(cx.listener(|view, over, _, cx| {
                            view.over_controls[1] = *over;
                            view.activity(cx);
                        })),
                    )
                });
            overlay = overlay.child(controls);
        }
        if let Some(popup) = self.playback_control_popup(playback_popup_motion, window, cx) {
            overlay = overlay.child(popup);
        }
        overlay = overlay
            .when(has_panel && panel.is_mounted(), |el| {
                el.child(self.panels(
                    window,
                    panel.target().alpha().clamp(0., 1.),
                    panel.target().y_px(),
                    section_motion,
                    media_motion,
                    cx,
                ))
            })
            .when_some(self.ui.context.as_ref(), |el, menu| {
                el.child(self.context_menu(menu, context_motion, window, cx))
            })
            .when(
                {
                    #[cfg(windows)]
                    {
                        self.showing_original() && self.ui.loaded
                    }
                    #[cfg(not(windows))]
                    {
                        false
                    }
                },
                |el| {
                    el.child(
                        div()
                            .absolute()
                            .top(px(50.))
                            .left(px(24.))
                            .rounded(px(7.))
                            .bg(palette.control)
                            .px_2()
                            .py_1()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(palette.text)
                            .child(self.ui.label("plugins.nrOriginal")),
                    )
                },
            )
            .when_some(self.indicator.as_ref(), |el, (glyph, value)| {
                el.child(
                    div()
                        .absolute()
                        .top(px(10.))
                        .left(px(24.))
                        .min_w(px(104.))
                        .h(px(30.))
                        .px_3()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .rounded(px(9.))
                        .bg(palette.titlebar)
                        .text_color(palette.accent)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(icon(*glyph, palette.accent, 14.))
                        .child(value.clone()),
                )
            })
            .when_some(
                self.video_error.as_ref().or(self.ui.error.as_ref()),
                |el, message| {
                    el.child(
                        div()
                            .absolute()
                            .left_6()
                            .top(px(52.))
                            .max_w(px(540.))
                            .rounded_md()
                            .p_3()
                            .bg(palette.strong)
                            .border_1()
                            .border_color(palette.danger)
                            .text_color(palette.danger)
                            .child(message.clone()),
                    )
                },
            )
            .when_some(self.ui.feedback.as_ref(), |el, message| {
                el.child(
                    div()
                        .absolute()
                        .top(px(54.))
                        .right_6()
                        .rounded_md()
                        .px_3()
                        .py_2()
                        .bg(palette.strong)
                        .child(message.clone()),
                )
            });
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        // Keep first-run information pending while it would cover the
        // monitor. Actual access failures must still be visible immediately.
        if self.controller.media_access.notice
            && (!show_monitor
                || window.viewport_size().width >= px(864.)
                || self.controller.media_access.status().is_some())
            && !modal
            && self.ui.settings.is_none()
            && self.ui.error.is_none()
            && self.video_error.is_none()
            && mini.is_none()
            && !wall_open
            && !self.has_playback_control_popup()
        {
            overlay = overlay.child(self.access_notice(window, cx));
        }
        if self.has_inline_guest()
            && let Some(panel) = self.guest_panel(now, reduced, window, cx)
        {
            overlay = overlay.child(panel);
        }
        if let Some(layout) = mini {
            // The GPUI base scene is below the native video and subtitle surfaces.
            // Keep the workspace there and defer the interactive preview.
            root = root.child(overlay);
            overlay = div()
                .absolute()
                .inset_0()
                .child(self.mini_player(layout, cx));
        }
        if let Some(card) = self.next_episode_card(window, cx) {
            overlay = overlay.child(card);
        }
        let preview_allowed = (show_chrome || mini.is_some())
            && !idle
            && !wall_open
            && !has_panel
            && self.ui.context.is_none()
            && self.quick_open.is_none()
            && self.media_properties.is_none()
            && !self.picker_open
            && !self.has_playback_control_popup();
        if let Some(strip) = self.render_filmstrip(preview_allowed, window, cx) {
            overlay = overlay.child(strip);
        }
        overlay = overlay.children(browser);
        if self.media_properties.is_some() {
            overlay = overlay.child(self.media_properties_view(window, cx));
        }
        if self.preferences.window.is_none()
            && let Some(panel) = self.package_overlay(window, cx)
        {
            overlay = overlay.child(panel);
        }
        // A deferred element paints outside its parent's rounded overflow scope.
        #[cfg(target_os = "linux")]
        let overlay = resize_edges::surface(overlay, window);
        let root = root.child(deferred(overlay).priority(1));
        window_frame(root, window)
    }
}

#[cfg(windows)]
fn selected_video_track(state: &UiState) -> Option<i32> {
    state
        .tracks
        .iter()
        .find(|track| track.selected && track.kind == "video")
        .map(|track| track.id)
}

fn palette_for(state: &UiState) -> Palette {
    Palette::new(
        state.appearance.as_deref(),
        state.titlebar_opacity,
        state.transport_opacity,
    )
}

#[cfg(windows)]
fn system_reduced_motion() -> bool {
    let mut animate = BOOL(1);
    let known = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut animate).cast::<c_void>()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .is_ok();
    known && !animate.as_bool()
}

fn preview_overlap_transition(previewing: bool) -> Motion {
    // Clear the tab as quickly as the preview arrives, but restore it gently
    // so brief pointer excursions off the rail don't flash the title.
    use gpui_ce_motion::Easing;
    let clear = Target::default().opacity(0.);
    Motion::new(Target::default().opacity(1.))
        .initial(clear)
        .exit(clear)
        .present(previewing)
        .transition(if previewing {
            Transition::Tween(Duration::from_millis(112), Easing::EaseOut)
        } else {
            Transition::Tween(Duration::from_millis(300), Easing::EaseInOut)
        })
}

#[test]
fn filename_returns_gently_and_reverses_without_flashing() {
    let mut state = MotionState::default();
    let mut tab = |ms, previewing| {
        1. - state
            .sample(
                preview_overlap_transition(previewing),
                Duration::from_millis(ms),
                false,
            )
            .target()
            .alpha()
    };
    assert_eq!(tab(0, false), 1.);
    tab(10, true);
    assert_eq!(tab(130, true), 0.);
    assert_eq!(tab(150, false), 0.);
    assert!(tab(200, false) < 0.15);
    let mid = tab(300, false);
    assert!((0.4..0.6).contains(&mid));
    assert!((tab(300, true) - mid).abs() < 0.001);
    assert_eq!(tab(420, true), 0.);
    tab(430, false);
    assert_eq!(tab(740, false), 1.);
}

fn chrome_transition(present: bool, reduced: bool) -> Motion {
    // Keep a short opacity fade without spatial movement on reduced-motion desktops.
    let hidden = Target::default()
        .y(if reduced { 0. } else { 8. })
        .opacity(0.);
    Motion::new(Target::default().opacity(1.))
        .initial(hidden)
        .exit(hidden)
        .present(present)
        .transition(Transition::Tween(
            Duration::from_millis(if reduced { 120 } else { 180 }),
            gpui_ce_motion::Easing::EaseInOut,
        ))
}

#[test]
fn chrome_fades_on_exit_and_can_reverse_before_unmounting() {
    for reduced in [false, true] {
        let mut state = MotionState::default();
        let mut at = |ms, show| {
            state.sample(
                chrome_transition(show, reduced),
                Duration::from_millis(ms),
                false,
            )
        };
        at(0, true);
        assert_eq!(at(400, true).target().alpha(), 1.);
        assert!(at(5000, false).is_animating());
        let mid = at(5070, false).target();
        assert!(mid.alpha() > 0. && mid.alpha() < 1.);
        if reduced {
            assert_eq!(mid.y_px(), 0.);
        }
        assert!((at(5070, true).target().alpha() - mid.alpha()).abs() < 0.001);
        assert_eq!(at(5300, true).target().alpha(), 1.);
        at(5400, false);
        assert!(!at(5600, false).is_mounted());
    }
}

fn motion(
    state: &mut MotionState,
    now: Duration,
    present: bool,
    reduced: bool,
    window: &mut Window,
) -> gpui_ce_motion::Frame {
    let hidden = Target::default().y(12.).opacity(0.);
    let transition = Motion::new(Target::default().opacity(1.))
        .initial(hidden)
        .exit(hidden)
        .present(present)
        .transition(Transition::Spring(Spring::default()));
    super::motion::request_frame(state.sample(transition, now, reduced), window)
}

fn caption_strip(palette: Palette, top: f32, window: &Window) -> Div {
    div()
        .absolute()
        .top(px(top))
        .right(px(24.))
        .h(px(30.))
        .flex()
        .rounded(px(9.))
        .overflow_hidden()
        .map(|panel| super::widgets::chrome_fill(panel, palette.titlebar, window))
        .occlude()
}

fn caption(name: &'static str, palette: Palette) -> Stateful<Div> {
    let id = if matches!(name, "maximize" | "restore") {
        "maximize-window"
    } else {
        name
    };
    let button = div()
        .id(id)
        .w(px(38.))
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(7.))
        .border_1()
        .border_color(transparent_black())
        .child(icon(name, palette.accent, 17.));
    if name == "close" {
        button
            .hover(move |style| style.bg(rgb(0x7f2f28)).border_color(palette.danger))
            .active(move |style| style.bg(rgb(0xa03b32)).border_color(palette.danger))
    } else {
        button_feedback(button, palette)
    }
}
