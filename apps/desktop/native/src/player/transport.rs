use gpui::{AnyElement, Context, Div, FontWeight, Stateful, Window, div, prelude::*, px};
use serde_json::{Value, json};

use super::{
    player_view::PlayerView,
    theme::Palette,
    toolbar::{ControlPosition, NativePlaybackControl},
    ui_state::MediaPanel,
    widgets::{button_feedback, command, icon_button, slider, text_button, tooltip},
};

impl PlayerView {
    pub(super) fn transport(
        &mut self,
        slide: f32,
        volume_allowed: bool,
        filename: Option<gpui::SharedString>,
        tab_alpha: f32,
        window: &mut Window,
        cx: &Context<Self>,
    ) -> Div {
        let layout = self.playback_toolbar_layout(window.viewport_size().width);
        let compact = layout.compact;
        let width = window.viewport_size().width;
        let inline = self.ui.filename_position == super::ui_state::FilenamePosition::InBar
            && layout.filename_space(width) >= 110.;
        let (inside, above) = if inline {
            (filename, None)
        } else {
            (None, filename.filter(|_| tab_alpha > 0.))
        };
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
            .when(above.is_some(), |bar| {
                bar.rounded_tl(px(14. * (1. - tab_alpha)))
            })
            .px(px(if compact { 8. } else { 14. }))
            .py(px(if compact { 8. } else { 12. }))
            .map(|panel| {
                // The tab and bar share an edge. Blurring either fill there
                // would leave a visible seam on translucent themes.
                if above.is_some() {
                    panel.bg(palette.transport)
                } else {
                    super::widgets::chrome_fill(panel, palette.transport, window)
                }
            })
            .occlude()
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|view, _, _, cx| {
                    view.dismiss_temporary_panels(cx);
                }),
            )
            .when_some(above, |el, name| {
                let animate = self.ui.advancing
                    && !self.ui.loading
                    && !self.reduced_motion
                    && !cx.reduce_motion()
                    && self.seek_preview.is_none();
                el.child(
                    filename_tab(
                        name,
                        f32::from(width),
                        compact,
                        palette,
                        f32::from(self.ui.filename_size),
                        animate.then_some(position),
                    )
                    .opacity(tab_alpha),
                )
            })
            .child(timeline)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(gap)
                    .child(leading.flex_none())
                    .when_some(inside, |el, name| {
                        el.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .px(px(6.))
                                .text_center()
                                .text_size(px(f32::from(self.ui.filename_size)))
                                .text_color(palette.text)
                                .truncate()
                                .text_ellipsis_middle()
                                .child(name),
                        )
                    })
                    .child(tail.flex_none()),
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

// Anchor to the bar without moving the seek target or the subtitle baseline.
fn filename_tab(
    name: gpui::SharedString,
    width: f32,
    compact: bool,
    palette: Palette,
    font: f32,
    position: Option<f64>,
) -> Div {
    let height = px(font + 14.);
    let radius = px((font * 0.85).round().min(14.));
    let limit = if compact { width - 58. } else { width * 0.53 };
    div()
        .absolute()
        .left_0()
        .top(-height)
        .h(height)
        .max_w(px(limit.clamp(0., 800.)))
        .flex()
        .items_center()
        .gap(px((font * 0.45).round()))
        .px(px(font.min(14.)))
        .rounded_t(radius)
        .bg(palette.transport)
        .child(filename_wave(font, position, palette.accent))
        .child(
            div()
                .min_w_0()
                .text_color(palette.text)
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(font))
                .line_height(px(font + 5.))
                .truncate()
                .text_ellipsis_middle()
                .child(name),
        )
        .child(
            gpui::svg()
                .path("transport-fillet.svg")
                .absolute()
                .bottom_0()
                .right(-radius)
                .size(radius)
                .text_color(palette.transport),
        )
}

// Reuse the interpolated timeline already sampled by the playback bar.
// No audio tap, separate animation clock or frame requests.
fn wave_heights(position: Option<f64>) -> [f32; 5] {
    const KEYS: [[f32; 5]; 6] = [
        [0.30, 0.65, 1.00, 0.65, 0.30],
        [0.45, 0.95, 0.65, 0.40, 0.55],
        [0.25, 0.55, 0.80, 1.00, 0.45],
        [0.55, 0.75, 0.45, 0.70, 0.25],
        [0.35, 1.00, 0.75, 0.45, 0.50],
        [0.25, 0.50, 0.60, 0.90, 0.40],
    ];
    let Some(seconds) = position.filter(|v| v.is_finite()) else {
        return KEYS[0];
    };
    let phase = (seconds * 6.).rem_euclid(KEYS.len() as f64);
    let i = phase as usize % KEYS.len();
    let a = KEYS[i];
    let b = KEYS[(i + 1) % KEYS.len()];
    std::array::from_fn(|k| a[k] + (b[k] - a[k]) * phase.fract() as f32)
}

fn filename_wave(font: f32, position: Option<f64>, color: gpui::Rgba) -> impl IntoElement {
    use gpui::{Bounds, canvas, fill, point, size};
    let side = (font + 2.).min(22.);
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let step = side / 5.;
            let stroke = px(step * 0.52);
            for (i, level) in wave_heights(position).into_iter().enumerate() {
                let h = px((side * level).round());
                let x = bounds.origin.x + px((i as f32 + 0.5) * step) - stroke * 0.5;
                let y = bounds.origin.y + (bounds.size.height - h) * 0.5;
                window.paint_quad(
                    fill(Bounds::new(point(x, y), size(stroke, h)), color)
                        .corner_radii(stroke * 0.5),
                );
            }
        },
    )
    .size(px(side))
    .flex_none()
}

// A trigger resolves its own toggle on release. Closing on press as well
// would immediately reopen the same panel.
fn panel_trigger(button: Stateful<Div>) -> Stateful<Div> {
    button.on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

#[cfg(test)]
mod tests {
    use super::wave_heights;

    #[test]
    fn filename_wave_is_bounded_and_loops_without_a_jump() {
        assert_eq!(wave_heights(None), wave_heights(Some(0.)));
        assert_ne!(wave_heights(Some(0.)), wave_heights(Some(0.25)));
        assert_eq!(wave_heights(Some(0.25)), wave_heights(Some(1.25)));
        for frame in 0..60 {
            let v = wave_heights(Some(frame as f64 / 60.));
            assert!(v.iter().all(|h| (0.25..=1.).contains(h)));
        }
    }
}
