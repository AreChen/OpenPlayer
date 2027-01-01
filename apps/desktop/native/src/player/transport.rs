use gpui::{AnyElement, Context, Div, FontWeight, Stateful, Window, div, prelude::*, px};
use serde_json::{Value, json};

use super::{
    player_view::PlayerView,
    toolbar::{ControlPosition, NativePlaybackControl},
    ui_state::MediaPanel,
    widgets::{button_feedback, command, icon_button, slider, text_button, tooltip},
};

impl PlayerView {
    pub(super) fn transport(
        &mut self,
        slide: f32,
        volume_allowed: bool,
        window: &mut Window,
        cx: &Context<Self>,
    ) -> Div {
        let layout = self.playback_toolbar_layout(window.viewport_size().width);
        let compact = layout.compact;
        let palette = self.palette;
        let (position, current_time, total_time) = self.timeline();
        // Reserve the wider label at both ends so the seek bar stays put as
        // the frame number gains digits or thousands separators.
        let digits = current_time.len().max(total_time.len());
        let label_width = (digits as f32 * 7.5 + 14.).ceil().max(48.);
        let toggle_time = |id, value: String| {
            let label = if self.ui.time_display_frames {
                "controls.showTime"
            } else {
                "controls.showFrames"
            };
            command(
                tooltip(
                    button_feedback(
                        div()
                            .id(id)
                            .w(px(label_width))
                            .h(px(22.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_center()
                            .whitespace_nowrap()
                            .line_height(px(16.))
                            .rounded(px(5.))
                            .font_family("Consolas")
                            .text_size(px(12.5))
                            .text_color(palette.accent)
                            .child(value),
                        palette,
                    ),
                    self.ui.label(label),
                    palette,
                ),
                "toggleTime",
                Value::Null,
                self.ui.loaded,
                cx,
            )
        };
        let timeline = div()
            .flex()
            .items_center()
            .gap(px(if compact { 4. } else { 8. }))
            .child(toggle_time("current-time", current_time))
            .when(
                layout.timeline_contains(NativePlaybackControl::Previous),
                |el| {
                    el.child(self.native_toolbar_icon(NativePlaybackControl::Previous, window, cx))
                },
            )
            .child(slider("seek", position, self.ui.duration, palette, cx))
            .when(
                layout.timeline_contains(NativePlaybackControl::Next),
                |el| el.child(self.native_toolbar_icon(NativePlaybackControl::Next, window, cx)),
            )
            .child(toggle_time("duration", total_time));
        let (play_glyph, play_label) = if self.ui.playing {
            ("pause", "controls.pause")
        } else {
            ("play", "controls.play")
        };
        let play = command(
            tooltip(
                icon_button("togglePlayback", play_glyph, palette, true),
                self.ui.label(play_label),
                palette,
            ),
            "togglePlayback",
            Value::Null,
            !self.picker_open || self.ui.loaded,
            cx,
        );
        let gap = px(layout.gap);
        let leading = div()
            .flex()
            .items_center()
            .gap(gap)
            .children(
                layout
                    .controls_at(ControlPosition::BeforePlay)
                    .map(|control| self.native_toolbar_icon(control, window, cx)),
            )
            .child(play)
            .children(
                layout
                    .controls_at(ControlPosition::AfterPlay)
                    .map(|control| self.native_toolbar_button(control, volume_allowed, window, cx)),
            );
        let tail = div()
            .flex()
            .items_center()
            .gap(gap)
            .children(
                self.playback_control_buttons(layout.inline_plugin_count, cx)
                    .into_iter()
                    .map(panel_trigger),
            )
            .children(
                layout
                    .controls_at(ControlPosition::Tail)
                    .map(|control| self.native_toolbar_icon(control, window, cx)),
            )
            .when(layout.has_overflow, |el| {
                el.child(
                    command(
                        tooltip(
                            icon_button(
                                "more-playback-controls",
                                "more",
                                palette,
                                self.playback_overflow_open(),
                            ),
                            self.ui.label("controls.morePlaybackControls"),
                            palette,
                        ),
                        "togglePlaybackPlugin",
                        Value::Null,
                        true,
                        cx,
                    )
                    .map(panel_trigger),
                )
            });
        div()
            .absolute()
            .left(px(if compact { 10. } else { 24. }))
            .right(px(if compact { 10. } else { 24. }))
            .bottom(px(if compact { 10. } else { 24. }) - px(slide))
            .flex()
            .flex_col()
            .gap_2()
            .rounded(px(14.))
            .px(px(if compact { 8. } else { 14. }))
            .py(px(if compact { 8. } else { 12. }))
            .map(|panel| super::widgets::chrome_fill(panel, palette.transport, window))
            .occlude()
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|view, _, _, cx| {
                    view.dismiss_temporary_panels(cx);
                }),
            )
            .child(timeline)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(gap)
                    .child(leading)
                    .child(tail),
            )
    }

    fn native_toolbar_icon(
        &self,
        control: NativePlaybackControl,
        window: &Window,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let (label, glyph, active) = control.presentation(
            &self.ui,
            window.is_fullscreen(),
            window.viewport_size().width,
        );
        let element = icon_button(control.action(), glyph, self.palette, active)
            .when(control.position() == ControlPosition::Timeline, |button| {
                button.w(px(26.)).h(px(22.))
            });
        let label = if control == NativePlaybackControl::Loop
            && let Some(current) = self.ui.loops.iter().find(|m| m.mode == self.ui.loop_mode)
        {
            let order = self.ui.label(if self.ui.shuffle {
                "loop.shuffle"
            } else {
                "loop.sequence"
            });
            format!(
                "{} · {order} · {}",
                self.ui.label("media.loopMode"),
                current.label
            )
            .into()
        } else {
            self.ui.label(label)
        };
        let element = tooltip(element, label, self.palette).when(
            matches!(
                control,
                NativePlaybackControl::Playlist
                    | NativePlaybackControl::Loop
                    | NativePlaybackControl::Tracks
            ),
            panel_trigger,
        );
        if control == NativePlaybackControl::Fullscreen {
            command(element, "contextItem", json!(control.action()), true, cx)
        } else {
            command(
                element,
                control.action(),
                Value::Null,
                control.enabled(&self.ui, self.picker_open),
                cx,
            )
        }
    }

    fn native_toolbar_button(
        &mut self,
        control: NativePlaybackControl,
        volume_allowed: bool,
        window: &mut Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        match control {
            NativePlaybackControl::Volume => self
                .volume_button(volume_allowed, window, cx)
                .into_any_element(),
            NativePlaybackControl::Decode => self.decode_button(window, cx).into_any_element(),
            NativePlaybackControl::Speed => {
                let palette = self.palette;
                let active = self.ui.panel == Some(MediaPanel::Speed);
                let button = text_button(
                    control.action(),
                    self.ui.speed_label.clone(),
                    palette,
                    active,
                )
                .h(px(34.))
                .w(px(36.))
                .px(px(3.))
                .when(!active, |el| {
                    el.bg(gpui::transparent_black())
                        .border_color(gpui::transparent_black())
                })
                .text_color(palette.accent)
                .font_weight(FontWeight::SEMIBOLD);
                command(
                    panel_trigger(tooltip(button, self.ui.label(control.label()), palette)),
                    control.action(),
                    Value::Null,
                    true,
                    cx,
                )
                .into_any_element()
            }
            _ => self
                .native_toolbar_icon(control, window, cx)
                .into_any_element(),
        }
    }
}

// A trigger resolves its own toggle on release. Closing on press as well
// would immediately reopen the same panel.
fn panel_trigger(button: Stateful<Div>) -> Stateful<Div> {
    button.on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
}
