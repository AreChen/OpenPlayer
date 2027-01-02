use std::time::{Duration, Instant};

use crate::player::interaction::{Gesture, MouseAction};
use gpui::{
    Context, KeyDownEvent, Keystroke, MouseButton, MouseDownEvent, MouseMoveEvent, ScrollDelta,
    ScrollEvent, Window,
};
use openplayer_core::PlaybackCommand;
use serde_json::{Value, json};
#[cfg(windows)]
use windows_sys::Win32::{
    Foundation::POINT,
    Graphics::Gdi::ClientToScreen,
    UI::{
        Input::KeyboardAndMouse::ReleaseCapture,
        WindowsAndMessaging::{
            HTCAPTION, HWND_NOTOPMOST, HWND_TOPMOST, PostMessageW, SC_MOVE, SWP_NOACTIVATE,
            SWP_NOMOVE, SWP_NOSIZE, SetWindowPos, WM_SYSCOMMAND,
        },
    },
};

#[cfg(windows)]
use super::hwnd;
use super::{PlayerView, quick_open::QuickOpenMode};

const DRAG_THRESHOLD: f32 = 4.;
const DOUBLE_CLICK_RADIUS: f32 = 24.;
const DOUBLE_CLICK_INTERVAL: Duration = Duration::from_millis(650);
const SINGLE_CLICK_WAIT: Duration = Duration::from_millis(300);
const VOLUME_STEP: f64 = 0.05;

fn seek_binding(action: &str) -> Option<(usize, f64)> {
    Some(match action {
        "seekBackward" => (0, -1.),
        "seekForward" => (0, 1.),
        "seekMediumBackward" => (1, -1.),
        "seekMediumForward" => (1, 1.),
        "seekLongBackward" => (2, -1.),
        "seekLongForward" => (2, 1.),
        _ => return None,
    })
}

// Precision touchpads split one gesture across many fractional wheel messages.
// Keep the remainder for this gesture only, never across actions or reversals.
#[derive(Default)]
pub(super) struct WheelSteps {
    last: Option<(Instant, MouseAction)>,
    remainder: f64,
    lines: f64,
    unit: Option<std::mem::Discriminant<ScrollDelta>>,
    sensitivity: u16,
}

impl WheelSteps {
    fn scroll(
        &mut self,
        event: &ScrollEvent,
        action: MouseAction,
        sensitivity: u16,
        now: Instant,
    ) -> f64 {
        use gpui::TouchPhase;
        if matches!(
            event.touch_phase,
            TouchPhase::Started | TouchPhase::Cancelled
        ) || self.sensitivity != sensitivity
        {
            self.last = None;
        }
        self.sensitivity = sensitivity;
        if matches!(event.touch_phase, TouchPhase::Cancelled) {
            return 0.;
        }
        let steps = self.take(event.delta, action, now);
        if matches!(event.touch_phase, TouchPhase::Ended) {
            self.last = None;
        }
        steps
    }

    fn take(&mut self, delta: ScrollDelta, action: MouseAction, now: Instant) -> f64 {
        let unit = std::mem::discriminant(&delta);
        let fresh = self.unit != Some(unit)
            || self.last.is_none_or(|(time, prior)| {
                prior != action || now.saturating_duration_since(time) > Duration::from_millis(250)
            });
        if fresh {
            self.unit = Some(unit);
            self.lines = if matches!(delta, ScrollDelta::Lines(_)) {
                wheel_lines()
            } else {
                1.
            };
            self.remainder = 0.;
        }
        let units = match delta {
            ScrollDelta::Lines(d) => f64::from(d.y) / self.lines,
            ScrollDelta::Pages(d) => f64::from(d.y),
            ScrollDelta::Pixels(d) => f64::from(f32::from(d.y)) / 60.,
        };
        if units == 0. || !units.is_finite() {
            return 0.;
        }
        self.last = Some((now, action));
        if units * self.remainder < 0. {
            self.remainder = 0.;
        }
        let factor = if self.sensitivity == 0 {
            1.
        } else {
            f64::from(self.sensitivity) / 100.
        };
        let sum = self.remainder + units * factor;
        let steps = (sum + sum.signum() * 1e-6).trunc();
        self.remainder = if (sum - steps).abs() < 1e-6 {
            0.
        } else {
            sum - steps
        };
        steps.clamp(-4., 4.)
    }
}

fn wheel_lines() -> f64 {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SPI_GETWHEELSCROLLLINES, SystemParametersInfoW,
        };
        let mut lines = 0u32;
        // GPUI already multiplied WHEEL_DELTA fractions by this user preference.
        // SAFETY: the SPI query writes one UINT into a live, aligned buffer.
        if unsafe {
            SystemParametersInfoW(
                SPI_GETWHEELSCROLLLINES,
                0,
                std::ptr::addr_of_mut!(lines).cast(),
                0,
            )
        } != 0
            && (1..u32::MAX).contains(&lines)
        {
            return f64::from(lines);
        }
        3.
    }
    #[cfg(not(windows))]
    {
        1.
    }
}

#[cfg(test)]
#[test]
fn precise_scroll_is_accumulated_per_gesture_and_action() {
    let mut steps = WheelSteps::default();
    let now = Instant::now();
    let pixels = |n| ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(n)));
    let volume = MouseAction::Volume;
    for _ in 0..59 {
        assert_eq!(steps.take(pixels(1.), volume, now), 0.);
    }
    assert_eq!(steps.take(pixels(1.), volume, now), 1.);
    for n in [50., -30., 30.] {
        assert_eq!(steps.take(pixels(n), volume, now), 0.);
    }
    assert_eq!(steps.take(pixels(40.), MouseAction::Seek, now), 0.);
    assert_eq!(
        steps.take(pixels(40.), MouseAction::Seek, now + Duration::from_secs(1)),
        0.
    );
    let line = |y| ScrollDelta::Lines(gpui::point(0., y));
    let tick = wheel_lines() as f32;
    for _ in 0..3 {
        assert_eq!(steps.take(line(tick / 4.), volume, now), 0.);
    }
    assert_eq!(steps.take(line(tick / 4.), volume, now), 1.);
    assert_eq!(steps.take(line(-tick), volume, now), -1.);
    use gpui::TouchPhase::*;
    let mut scroll = |touch_phase, delta, sensitivity| {
        steps.scroll(
            &ScrollEvent {
                position: Default::default(),
                delta,
                modifiers: Default::default(),
                touch_phase,
                source: gpui::ScrollSource::Pointer,
            },
            volume,
            sensitivity,
            now,
        )
    };
    assert_eq!(scroll(Started, pixels(20.), 200), 0.);
    assert_eq!(scroll(Ended, pixels(5.), 200), 0.);
    assert_eq!(scroll(Moved, pixels(20.), 200), 0.);
    assert_eq!(scroll(Moved, pixels(10.), 200), 1.);
    assert_eq!(scroll(Moved, line(tick), 50), 0.);
    assert_eq!(scroll(Moved, line(tick), 50), 1.);
    assert_eq!(scroll(Cancelled, pixels(100.), 200), 0.);
}

#[cfg(windows)]
pub(super) fn track_leave_after_click(window: &Window) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
    };
    // Windows capture can consume the one-shot leave tracking during activation.
    // Re-arm it on release, even when there is no further move inside the client.
    if let Ok(handle) = hwnd(window) {
        let mut tracking = TRACKMOUSEEVENT {
            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: handle as _,
            dwHoverTime: 0,
        };
        unsafe { TrackMouseEvent(&mut tracking) };
    }
}

impl PlayerView {
    /// Dismiss the transport layer only. Dialogs and plugin workspaces own
    /// their own input, including confirmation of any unsaved changes.
    pub(in crate::player) fn dismiss_temporary_panels(&mut self, cx: &mut Context<Self>) -> bool {
        let popup = self.close_playback_control_popup() | self.playlist_ui.close_popup();
        let keep = self.playlist_ui.pinned;
        let native = self.ui.panel.is_some() || (self.ui.playlist && !keep);
        if native || popup {
            // Don't let dismissal pair with a prior press or pause on release.
            self.cancel_click();
            if native {
                self.controller.dismiss_playback_panels(keep);
                self.after_command(cx);
            } else {
                cx.notify();
            }
        }
        native || popup
    }

    pub(super) fn pointer_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.activity(cx);
        self.stage_press = None;
        if self.playlist_focus.is_focused(window) {
            self.focus.focus(window, cx);
        }
        if self.picker_open {
            return;
        }
        if self.ui.context.is_some() {
            self.cancel_click();
            self.send("closeContext", Value::Null, cx);
            return;
        }
        if self.saved_picker_open() {
            self.cancel_click();
            self.close_saved_picker(window, cx);
            return;
        }
        if self.dismiss_temporary_panels(cx) {
            self.drag_origin = (!window.is_fullscreen()).then_some(event.position);
            return;
        }
        if window.default_prevented() {
            self.cancel_click();
            return;
        }
        // A second press may become a window drag. Do not let a pending
        // single-click action run while the button is still down.
        if self.single_click.is_some() {
            self.single_click = None;
        }
        self.stage_press = Some(event.position);
        self.drag_origin = (!window.is_fullscreen()).then_some(event.position);
    }

    pub(super) fn pointer_up(
        &mut self,
        event: &gpui::MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(origin) = self.stage_press.take() else {
            return;
        };
        let distance = event.position - origin;
        if f32::from(distance.x).hypot(f32::from(distance.y)) >= DRAG_THRESHOLD {
            self.cancel_click();
            return;
        }
        let single = self.ui.mouse.get(Gesture::Single);
        let double = self.ui.mouse.get(Gesture::Double);
        let defer = self.ui.loaded
            && single != MouseAction::Off
            && double != MouseAction::Off
            && single != double;
        let interval = if defer {
            SINGLE_CLICK_WAIT
        } else {
            DOUBLE_CLICK_INTERVAL
        };
        let position = event.position;
        let now = Instant::now();
        let paired = self.last_stage_click.take().is_some_and(|(at, before)| {
            let delta = position - before;
            now.duration_since(at) <= interval
                && f32::from(delta.x).hypot(f32::from(delta.y)) <= DOUBLE_CLICK_RADIUS
        });
        if paired && (self.ui.media.is_none() || double != MouseAction::Off) {
            self.single_click = None;
            if self.ui.media.is_none() {
                self.show_quick_open(QuickOpenMode::Open, cx);
            } else if self.ui.loaded && double != single {
                self.mouse_action(double, position, window, cx);
            }
            return;
        }
        self.last_stage_click = Some((now, position));
        if !self.ui.loaded {
            return;
        }
        if defer {
            let executor = cx.background_executor().clone();
            let player = self.playback_window();
            self.single_click = Some(cx.spawn(async move |_, cx| {
                executor.timer(SINGLE_CLICK_WAIT).await;
                let _ = player.update(cx, |v, w, cx| {
                    v.last_stage_click = None;
                    if v.ui.loaded
                        && v.ui.context.is_none()
                        && !v.has_playback_control_popup()
                        && !v.guest_blocks_player()
                        && v.quick_open.is_none()
                        && v.media_properties.is_none()
                        && !v.picker_open
                    {
                        v.mouse_action(single, position, w, cx);
                    }
                });
            }));
        } else {
            self.mouse_action(single, position, window, cx);
        }
    }

    pub(super) fn cancel_click(&mut self) {
        self.stage_press = None;
        self.last_stage_click = None;
        self.single_click = None;
    }

    pub(super) fn auxiliary_button(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cancel_click();
        self.activity(cx);
        let action = self.ui.mouse.get(Gesture::button(event.button, 1));
        self.mouse_action(action, event.position, window, cx);
    }

    fn mouse_action(
        &mut self,
        action: MouseAction,
        pos: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            MouseAction::PlayPause if self.ui.loaded => {
                self.send("togglePlayback", Value::Null, cx)
            }
            MouseAction::Fullscreen => self.toggle_fullscreen(window, cx),
            MouseAction::Rewind if self.ui.loaded => self.seek_input(0, -1., None, cx),
            MouseAction::Advance if self.ui.loaded => self.seek_input(0, 1., None, cx),
            MouseAction::Menu => self.send(
                "context",
                json!({"x": f32::from(pos.x), "y": f32::from(pos.y)}),
                cx,
            ),
            _ => {}
        }
    }

    pub(super) fn pointer_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.slider_drag.is_some() {
            if event.pressed_button == Some(MouseButton::Left) {
                self.move_slider(event.position.x, cx);
                cx.stop_propagation();
                return;
            }
            self.slider_drag = None;
            self.seek_preview = None;
            cx.notify();
        }
        if event.pressed_button == Some(MouseButton::Left)
            && self.drag_sidebar(
                f32::from(event.position.x),
                f32::from(window.viewport_size().width),
                cx,
            )
        {
            cx.stop_propagation();
            return;
        }
        if event.pressed_button.is_none() {
            self.finish_sidebar();
        }
        if self.move_volume_drag(event.position.y, event.pressed_button, cx) {
            cx.stop_propagation();
            return;
        }
        if event.pressed_button != Some(MouseButton::Left) {
            self.drag_origin = None;
            return;
        }
        if self.stage_press.is_some_and(|p| {
            let delta = event.position - p;
            f32::from(delta.x).hypot(f32::from(delta.y)) >= DRAG_THRESHOLD
        }) {
            self.cancel_click();
        }
        if let Some(origin) = self.drag_origin {
            let delta = event.position - origin;
            let crossed = f32::from(delta.x).hypot(f32::from(delta.y)) >= DRAG_THRESHOLD;
            #[cfg(windows)]
            if self.move_wall_window(window, delta, crossed, cx) {
                cx.stop_propagation();
                return;
            }
            if crossed {
                self.drag_origin = None;
                self.last_stage_click = None;
                begin_native_move(window, event);
                cx.stop_propagation();
            }
        }
    }

    pub(super) fn wheel(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.ui.context.is_some()
            || self.inline_settings()
            || self.ui.stream.is_some()
            || self.quick_open.is_some()
            || self.media_properties.is_some()
        {
            return;
        }
        let action = self.ui.mouse.get(Gesture::Wheel);
        let direction =
            self.wheel_steps
                .scroll(event, action, self.ui.wheel_sensitivity, Instant::now());
        if direction != 0. {
            self.activity(cx);
            match action {
                MouseAction::Volume => self.change_volume(VOLUME_STEP * direction, true, cx),
                MouseAction::Seek if self.ui.loaded => self.seek_input(0, direction, None, cx),
                _ => return,
            }
            cx.stop_propagation();
        }
    }

    fn shortcut_action(&self, event: &KeyDownEvent) -> Option<String> {
        let chord = shortcut_chord(&event.keystroke)?;
        self.ui
            .shortcut_bindings
            .iter()
            .find_map(|(action, binding)| (binding == &chord).then(|| action.clone()))
    }

    // A separate preferences window may be in front of a browser, stream
    // editor or plugin view in the player. Never dispatch its keys to those.
    fn settings_keyboard(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        if let Some(action) = self.ui.recording_shortcut.clone() {
            cx.stop_propagation();
            match key {
                "escape" => self.send("recordShortcut", Value::Null, cx),
                "delete" | "backspace" => self.send("assignShortcut", json!([action, null]), cx),
                _ => {
                    if let Some(chord) = shortcut_chord(&event.keystroke) {
                        self.send("assignShortcut", json!([action, chord]), cx);
                    }
                }
            }
            return;
        }
        if self.player_field_key(event, window, cx) {
            cx.stop_propagation();
            return;
        }
        match key {
            "f" if event.keystroke.modifiers.control || event.keystroke.modifiers.platform => {
                self.focus_settings_search(window, cx)
            }
            "tab" => {
                if event.keystroke.modifiers.shift {
                    window.focus_prev(cx);
                } else {
                    window.focus_next(cx);
                }
            }
            "escape" => {
                if !self.leave_settings_filter(window, cx) {
                    self.send("closeSettings", Value::Null, cx);
                    self.activity(cx);
                }
            }
            // Leave text, IME composition and AltGr to the focused control.
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    pub(super) fn keyboard(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = &event.keystroke.key;
        if self.package_review_open() {
            cx.stop_propagation();
            if key == "escape" {
                self.close_package_review(cx);
            }
            return;
        }
        if self.settings_in(window) {
            self.settings_keyboard(event, window, cx);
            return;
        }
        if self.media_properties.is_some() {
            cx.stop_propagation();
            if key == "escape" {
                self.close_media_properties(cx);
            }
            return;
        }
        if self.quick_open.is_none() && self.ui.context.is_none() && self.saved_picker.is_some() {
            match key.as_str() {
                "escape" => self.close_saved_picker(window, cx),
                "enter" => self.save_named(false, window, cx),
                _ => return,
            }
            cx.stop_propagation();
            return;
        }
        if self.quick_open.is_none()
            && self.ui.context.is_none()
            && (self.player_field_key(event, window, cx)
                || (self.ui.stream.is_none()
                    && self.has_inline_guest()
                    && self.guest_field_key(event, window, cx)))
        {
            cx.stop_propagation();
            return;
        }
        // GPUI on Windows calls TranslateMessage only for unhandled keys.
        // Let native text input (including IME, AltGr and key repeat) run without
        // falling through to a playback shortcut or modal key handler.
        if window
            .context_stack()
            .iter()
            .any(|c| c.contains(super::quick_open::address::TEXT_INPUT))
            && !matches!(key.as_str(), "enter" | "escape")
            && !(self.quick_open.is_some() && super::quick_open::browser_shortcut(event))
        {
            return;
        }
        if self.quick_open.is_some() {
            cx.stop_propagation();
            self.quick_open_key(event, window, cx);
            return;
        }
        if self.guest_blocks_player() {
            let action = self.shortcut_action(event);
            if self.wall_key(event, action.as_deref(), window, cx) {
                cx.stop_propagation();
                return;
            }
            // An empty wall leaves the original player visible and interactive.
            if !(self.empty_wall() || self.workspace_expanded())
                || action.as_deref().and_then(seek_binding).is_none()
                    && !matches!(
                        action.as_deref(),
                        Some("volumeDown" | "volumeUp" | "togglePlayback" | "toggleFullscreen")
                    )
            {
                if key == "f11" && !event.is_held {
                    self.toggle_fullscreen(window, cx);
                }
                if key == "escape" {
                    if !self.dock_workspace() {
                        self.plugins.view = None;
                    }
                    self.focus.focus(window, cx);
                    cx.notify();
                }
                cx.stop_propagation();
                return;
            }
        }
        if (key == "escape" && event.is_held) || self.playlist_selection_key(event, window, cx) {
            cx.stop_propagation();
            return;
        }
        if key == "escape" {
            cx.stop_propagation();
            if self.ui.context.is_some() {
                self.send("closeContext", Value::Null, cx);
            } else if self.ui.stream.is_some() {
                self.send("closeNetworkStream", Value::Null, cx);
            } else if self.has_playback_control_popup() {
                self.close_playback_control_popup();
            } else if !self.playlist_ui.close_popup() && !self.close_track_plugin(cx) {
                if self.ui.panel.is_some() {
                    self.controller.dismiss_playback_panels(self.ui.playlist);
                    self.after_command(cx);
                } else if self.ui.playlist {
                    self.send("togglePlaylist", Value::Null, cx);
                } else if window.is_fullscreen() {
                    self.toggle_fullscreen(window, cx);
                }
            }
            self.activity(cx);
            cx.notify();
            return;
        }
        if self.ui.context.is_some() || self.ui.stream.is_some() {
            return;
        }
        let Some(action) = self.shortcut_action(event) else {
            return;
        };
        cx.stop_propagation();
        if action.starts_with("plugin:") {
            if !event.is_held {
                self.invoke_plugin_shortcut(&action, cx);
            }
            return;
        }
        let seek = seek_binding(&action);
        let repeating = seek.is_some()
            || matches!(
                action.as_str(),
                "volumeDown" | "volumeUp" | "frameBackward" | "frameForward"
            );
        if event.is_held && !repeating {
            return;
        }
        let quiet = self.ui.quiet_keyboard
            && (seek.is_some() || matches!(action.as_str(), "volumeDown" | "volumeUp"));
        if !quiet {
            self.activity(cx);
        }
        if let Some((tier, direction)) = seek {
            self.seek_input(tier, direction, Some(event), cx);
            return;
        }
        match action.as_str() {
            "openMedia" => self.send("openMedia", Value::Null, cx),
            "togglePlayback" => self.send("togglePlayback", Value::Null, cx),
            "restart" => self.playback(PlaybackCommand::Restart, cx),
            "togglePlaylist" => self.send("togglePlaylist", Value::Null, cx),
            "toggleShuffle" => {
                self.send("toggleShuffle", Value::Null, cx);
                self.show_indicator(
                    if self.ui.shuffle {
                        "shuffle"
                    } else {
                        "listPlay"
                    },
                    self.ui.label(if self.ui.shuffle {
                        "loop.shuffle"
                    } else {
                        "loop.sequence"
                    }),
                    cx,
                );
            }
            "frameBackward" => self.playback(PlaybackCommand::FrameBackward, cx),
            "frameForward" => self.playback(PlaybackCommand::FrameForward, cx),
            "volumeDown" => self.change_volume(-VOLUME_STEP, !quiet, cx),
            "volumeUp" => self.change_volume(VOLUME_STEP, !quiet, cx),
            "toggleFullscreen" => self.toggle_fullscreen(window, cx),
            #[cfg(windows)]
            "toggleFrameGeneration" | "toggleNeuralRendering" => {
                self.toggle_enhancement(&action, cx)
            }
            "performanceMonitor" => self.set_monitor(!self.monitor, cx),
            "fitWindowToVideo" => self.request_window_fit(cx),
            "toggleAlwaysOnTop" => self.toggle_topmost(window, cx),
            "openSettings" => self.send("openSettings", Value::Null, cx),
            _ => {}
        }
    }

    fn seek_input(
        &mut self,
        tier: usize,
        direction: f64,
        event: Option<&KeyDownEvent>,
        cx: &mut Context<Self>,
    ) {
        let step = self.ui.seek_steps[tier];
        if step.by_frames
            && step.frames == 1
            && direction.abs() == 1.
            && self.ui.loaded
            && !self.ui.audio_only
            && !self.ui.playing
        {
            self.playback(
                if direction > 0. {
                    PlaybackCommand::FrameForward
                } else {
                    PlaybackCommand::FrameBackward
                },
                cx,
            );
            return;
        }
        let delta = self.ui.seek_step(tier) * direction;
        if let Some(event) = event {
            self.seek_key(delta, event, cx);
        } else {
            self.playback(PlaybackCommand::SeekBy(delta), cx);
        }
    }

    fn seek_key(&mut self, delta: f64, event: &KeyDownEvent, cx: &mut Context<Self>) {
        if let Err(error) = self.controller.key_seek(delta, Instant::now()) {
            self.controller.report_error(error);
            self.after_command(cx);
            return;
        }
        // Only auto-repeat has a meaningful final key-up. A series of taps
        // has a release between every pair of presses.
        self.held_seek_key = event.is_held.then(|| event.keystroke.key.clone());
        self.key_seek_timer = self.controller.key_seek_deadline().map(|deadline| {
            let executor = cx.background_executor().clone();
            cx.spawn(async move |view, cx| {
                executor
                    .timer(deadline.saturating_duration_since(Instant::now()))
                    .await;
                let _ = view.update(cx, |view, cx| {
                    if view.controller.key_seek_deadline() == Some(deadline) {
                        view.settle_key_seek(cx);
                    }
                });
            })
        });
        // Show the requested time now. Let the normal sampler read the media
        // clock instead of waiting for another round trip on each key event.
        self.apply(self.controller.snapshot(), cx, true);
        self.sample_until = Instant::now() + super::SETTLE_TIME;
        self.schedule_samples(cx);
    }

    pub(super) fn release_seek_key(
        &mut self,
        event: &gpui::KeyUpEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.held_seek_key.as_ref() == Some(&event.keystroke.key) {
            self.held_seek_key = None;
            self.key_seek_timer = None;
            if self.controller.key_seek_deadline().is_some() {
                self.settle_key_seek(cx);
            }
        }
    }

    fn settle_key_seek(&mut self, cx: &mut Context<Self>) {
        if let Err(error) = self.controller.finish_key_seek() {
            self.controller.report_error(error);
        }
        self.apply(self.controller.snapshot(), cx, true);
        self.sample_until = Instant::now() + super::SETTLE_TIME;
        self.schedule_samples(cx);
    }

    pub(in crate::player) fn toggle_fullscreen(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A focused switch in the sidebar disappears in immersive mode.
        // Keep Escape and F11 routed to the player after the panel unmounts.
        if self.has_inline_guest() {
            self.focus.focus(window, cx);
        }
        self.slider_drag = None;
        self.seek_preview = None;
        self.drag_origin = None;
        self.over_controls = [false; 2];
        window.toggle_fullscreen();
        self.activity(cx);
        cx.notify();
    }

    #[cfg(windows)]
    pub(super) fn toggle_topmost(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Ok(hwnd) = hwnd(window) else { return };
        let enabled = !self.topmost;
        let insert_after = if enabled {
            HWND_TOPMOST
        } else {
            HWND_NOTOPMOST
        };
        let applied = unsafe {
            SetWindowPos(
                hwnd as _,
                insert_after,
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
            )
        };
        if applied != 0 {
            self.topmost = enabled;
            let label = self.ui.label(if enabled {
                "status.alwaysOnTopEnabled"
            } else {
                "status.alwaysOnTopDisabled"
            });
            self.show_indicator("pin", label, cx);
        }
    }

    #[cfg(unix)]
    pub(super) fn toggle_topmost(&mut self, window: &Window, cx: &mut Context<Self>) {
        if super::super::unix_window::set_above(window, !self.topmost).is_ok() {
            self.topmost = !self.topmost;
            let label = self.ui.label(if self.topmost {
                "status.alwaysOnTopEnabled"
            } else {
                "status.alwaysOnTopDisabled"
            });
            self.show_indicator("pin", label, cx);
        }
    }

    fn change_volume(&mut self, delta: f64, feedback: bool, cx: &mut Context<Self>) {
        let next = (self.ui.volume + delta).clamp(0., 1.);
        self.send("volume", json!(next), cx);
        if feedback {
            self.show_volume(cx);
        }
    }
}

#[cfg(unix)]
fn begin_native_move(window: &Window, _: &MouseMoveEvent) {
    window.start_window_move();
}

#[cfg(windows)]
fn begin_native_move(window: &Window, event: &MouseMoveEvent) {
    let Ok(hwnd) = hwnd(window) else { return };
    let scale = window.scale_factor();
    let mut cursor = POINT {
        x: (f32::from(event.position.x) * scale).round() as i32,
        y: (f32::from(event.position.y) * scale).round() as i32,
    };
    unsafe {
        if ClientToScreen(hwnd as _, &mut cursor) == 0 {
            return;
        }
        // GPUI translates WM_NCLBUTTONDOWN back into a second mouse press.
        // A wall tile can consume that press before DefWindowProc starts moving.
        // Queue the move command itself so the native loop runs outside GPUI.
        ReleaseCapture();
        let packed = (u32::from(cursor.x as u16) | u32::from(cursor.y as u16) << 16) as isize;
        PostMessageW(
            hwnd as _,
            WM_SYSCOMMAND,
            (SC_MOVE | HTCAPTION) as usize,
            packed,
        );
    }
}

fn shortcut_chord(keystroke: &Keystroke) -> Option<String> {
    let raw = keystroke.key.as_str();
    let key = match raw {
        "alt" | "ctrl" | "control" | "meta" | "shift" | "win" => return None,
        " " | "space" => "Space".into(),
        "escape" => "Escape".into(),
        "left" => "ArrowLeft".into(),
        "right" => "ArrowRight".into(),
        "up" => "ArrowUp".into(),
        "down" => "ArrowDown".into(),
        "enter" => "Enter".into(),
        "backspace" => "Backspace".into(),
        "delete" => "Delete".into(),
        "tab" => "Tab".into(),
        "home" => "Home".into(),
        "end" => "End".into(),
        "pageup" => "PageUp".into(),
        "pagedown" => "PageDown".into(),
        _ if raw.len() == 1
            || raw
                .strip_prefix('f')
                .is_some_and(|rest| rest.parse::<u8>().is_ok()) =>
        {
            raw.to_ascii_uppercase()
        }
        _ => raw.to_owned(),
    };
    let modifiers = keystroke.modifiers;
    let mut parts = Vec::with_capacity(5);
    for (pressed, name) in [
        (modifiers.control, "Ctrl"),
        (modifiers.platform, "Meta"),
        (modifiers.alt, "Alt"),
        (modifiers.shift, "Shift"),
    ] {
        if pressed {
            parts.push(name);
        }
    }
    parts.push(&key);
    Some(parts.join("+"))
}
