use std::{cell::Cell, rc::Rc};

mod confirmation;
mod scrollbar;
pub(super) use confirmation::confirm_action;
pub(super) use scrollbar::scrollbar;

use gpui::{
    Bounds, Context, Div, ElementId, IntoElement, MouseButton, MouseDownEvent, Pixels, Render,
    SharedString, Stateful, Window, canvas, div, prelude::*, px, relative, transparent_black,
};
use openplayer_core::PlaybackCommand;
use serde_json::Value;

use super::{
    player_view::PlayerView,
    theme::{Palette, icon},
};

pub(super) fn chrome_fill(panel: Div, color: gpui::Rgba, window: &Window) -> Div {
    // On 1x displays the quad edge covers only one sample. Use the
    // rounded shadow shader as the fill, not a second translucent layer.
    if window.scale_factor() == 1.0 {
        return panel.shadow(vec![
            gpui::BoxShadow::new(px(0.), px(0.), color.into()).blur_radius(px(0.72)),
        ]);
    }
    panel.bg(color)
}

pub(super) fn download_progress(
    progress: &super::updates::DownloadProgress,
    palette: Palette,
) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .w_full()
        .child(
            div()
                .w_full()
                .h(px(5.))
                .rounded_full()
                .bg(palette.line)
                .child(
                    div()
                        .h_full()
                        .rounded_full()
                        .bg(palette.accent)
                        .w(relative(progress.fraction())),
                ),
        )
        .child(
            div()
                .text_sm()
                .text_color(palette.text)
                .child(progress.details()),
        )
}

pub(super) fn item_id(category: &str, id: &str) -> SharedString {
    format!("{category}:{id}").into()
}

pub(super) fn tooltip(
    element: Stateful<Div>,
    label: impl Into<SharedString>,
    palette: Palette,
) -> Stateful<Div> {
    let label = label.into();
    element.tooltip(move |_, cx| {
        cx.new(|_| Tooltip {
            label: label.clone(),
            palette,
        })
        .into()
    })
}

struct Tooltip {
    label: SharedString,
    palette: Palette,
}

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .max_w(px(470.))
            .rounded(px(7.))
            .bg(self.palette.tooltip)
            .border(px(self.palette.border))
            .border_color(self.palette.line)
            .shadow(self.palette.elevation())
            .px_2()
            .py_1()
            .text_color(self.palette.text)
            .text_size(px(12.))
            .child(self.label.clone())
    }
}

pub(super) fn command(
    el: Stateful<Div>,
    kind: &'static str,
    value: Value,
    enabled: bool,
    cx: &Context<PlayerView>,
) -> Stateful<Div> {
    if enabled {
        el.cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.send_in_window(kind, value.clone(), window, cx);
            }))
    } else {
        disabled(el)
    }
}

/// Keep layout and identity, but discard all pointer/keyboard handlers and
/// interactive styles. Attach an optional explanation after disabling the button.
pub(super) fn disabled(mut el: Stateful<Div>) -> Stateful<Div> {
    let state = el.interactivity();
    let old = std::mem::take(state);
    state.element_id = old.element_id;
    state.base_style = old.base_style;
    el.opacity(0.58).cursor_default()
}

pub(super) fn status_line(
    p: Palette,
    label: impl Into<SharedString>,
    detail: impl Into<SharedString>,
    warning: bool,
) -> Div {
    div()
        .w_full()
        .min_w_0()
        .flex_none()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_1()
        .rounded(px(7.))
        .px_2()
        .py_1()
        .bg(p.control)
        .text_size(px(12.))
        .line_height(px(18.))
        .child(div().text_color(p.muted).child(label.into()))
        .child(
            div()
                .min_w_0()
                .text_color(if warning { p.warning } else { p.text })
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(detail.into()),
        )
}

pub(super) fn icon_button(
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
    palette: Palette,
    active: bool,
) -> Stateful<Div> {
    icon_button_box(id, palette, active).child(icon(name, palette.accent, 17.))
}

pub(super) fn icon_button_box(
    id: impl Into<ElementId>,
    palette: Palette,
    active: bool,
) -> Stateful<Div> {
    button_feedback(
        div()
            .id(id)
            .flex_none()
            .w(px(36.))
            .h(px(34.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(palette.radius))
            .border(px(palette.border))
            .border_color(transparent_black())
            .when(active, |el| el.bg(palette.accent_muted)),
        palette,
    )
}

pub(super) fn button_feedback(el: Stateful<Div>, palette: Palette) -> Stateful<Div> {
    el.hover(move |style| style.bg(palette.hover).border_color(palette.accent_border))
        .active(move |style| style.bg(palette.pressed).border_color(palette.accent))
}

pub(super) fn text_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    palette: Palette,
    active: bool,
) -> Stateful<Div> {
    text_button_content(id, label.into(), palette, active)
}

pub(super) fn text_button_content(
    id: impl Into<ElementId>,
    label: impl IntoElement,
    palette: Palette,
    active: bool,
) -> Stateful<Div> {
    button_feedback(
        div()
            .id(id)
            .flex_none()
            .min_h(px(30.))
            .px_3()
            .py_1()
            .rounded(px(palette.radius))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(13.))
            .text_color(if active { palette.accent } else { palette.text })
            .bg(if active {
                palette.selected_control()
            } else {
                palette.control
            })
            .border(px(palette.border))
            .border_color(if active {
                palette.accent_border
            } else {
                palette.line
            })
            .child(label),
        palette,
    )
}

pub(super) fn row(id: impl Into<ElementId>, palette: Palette, active: bool) -> Stateful<Div> {
    button_feedback(
        div()
            .id(id)
            .flex()
            .items_center()
            .gap_2()
            .min_w_0()
            .min_h(px(32.))
            .px_3()
            .py_1()
            .rounded(px(palette.radius))
            .when(active, |el| {
                el.bg(palette.accent_soft).text_color(palette.accent)
            }),
        palette,
    )
}

pub(super) fn slider(
    kind: &'static str,
    value: f64,
    max: f64,
    palette: Palette,
    cx: &Context<PlayerView>,
) -> Stateful<Div> {
    let ratio = if max > 0. {
        (value / max).clamp(0., 1.) as f32
    } else {
        0.
    };
    let bounds: Rc<Cell<Bounds<Pixels>>> = Rc::default();
    let measured = bounds.clone();
    let el =
        div()
            .id(kind)
            .relative()
            .min_w(px(20.))
            .h(px(18.))
            .flex_1()
            .flex()
            .items_center()
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(palette.track))
                    .rounded_full()
                    .bg(palette.line)
                    .child(div().w(relative(ratio)).h_full().rounded_full().bg(
                        if kind == "volume" {
                            palette.volume
                        } else {
                            palette.progress
                        },
                    ))
                    .when(max > 0., |el| {
                        el.child(
                            div()
                                .absolute()
                                .top(px((palette.track - palette.knob) / 2.))
                                .left(relative(ratio))
                                .ml(px(-palette.knob / 2.))
                                .size(px(palette.knob))
                                .rounded_full()
                                .bg(palette.thumb),
                        )
                    }),
            )
            .child(
                canvas(move |rect, _, _| measured.set(rect), |_, _, _, _| {})
                    .absolute()
                    .inset_0()
                    .size_full(),
            );
    if max <= 0. {
        return el;
    }
    let el = if kind == "seek" {
        let track = bounds.clone();
        el.on_mouse_move(
            cx.listener(move |view, event: &gpui::MouseMoveEvent, _, cx| {
                view.preview_timeline(track.get(), event.position, cx);
            }),
        )
    } else {
        el
    };
    el.cursor_pointer().on_mouse_down(
        MouseButton::Left,
        cx.listener(move |this, event: &MouseDownEvent, _, cx| {
            if kind == "seek" {
                this.dismiss_temporary_panels(cx);
            }
            this.slider_drag = Some(SliderDrag {
                kind,
                max,
                bounds: bounds.get(),
                last: None,
            });
            this.move_slider(event.position.x, cx);
            cx.stop_propagation();
        }),
    )
}

// Capture the original track until release. Crossing a neighboring slider must
// never start another adjustment, and dragging outside clamps to the endpoint.
pub(super) struct SliderDrag {
    kind: &'static str,
    max: f64,
    bounds: Bounds<Pixels>,
    last: Option<f64>,
}

impl PlayerView {
    pub(super) fn move_slider(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let Some(drag) = &mut self.slider_drag else {
            return;
        };
        let value = slider_value(x, drag.bounds, drag.max);
        if drag.last == Some(value) {
            return;
        }
        drag.last = Some(value);
        if matches!(drag.kind, "live-in" | "live-out") {
            let kind = drag.kind;
            self.scrub_live(kind, value, cx);
        } else if drag.kind == "export-split" {
            self.split_export(value, cx);
        } else if drag.kind == "export-scrub" {
            self.scrub_export(value, cx);
        } else if drag.kind == "seek" {
            self.seek_preview = Some(value);
            cx.notify();
        } else {
            let kind = drag.kind;
            self.send(kind, Value::from(value), cx);
        }
    }

    pub(super) fn release_slider(&mut self, x: Pixels, cx: &mut Context<Self>) {
        self.move_slider(x, cx);
        self.slider_drag = None;
        if let Some(target) = self.seek_preview.take() {
            self.playback(PlaybackCommand::SeekTo(target), cx);
        }
    }
}

fn slider_value(x: Pixels, bounds: Bounds<Pixels>, max: f64) -> f64 {
    let width = f64::from(bounds.size.width);
    if width > 0. {
        (f64::from(x - bounds.origin.x) / width).clamp(0., 1.) * max
    } else {
        0.
    }
}

pub(super) fn heading(label: impl IntoElement, palette: Palette) -> impl IntoElement {
    div()
        .text_size(px(15.))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(palette.text)
        .child(label)
}

#[test]
fn dragged_slider_keeps_original_range_and_clamps_to_track() {
    let track = Bounds::new(gpui::point(px(25.), px(30.)), gpui::size(px(200.), px(18.)));
    assert_eq!(slider_value(px(-3.), track, 60.), 0.);
    assert_eq!(slider_value(px(125.), track, 60.), 30.);
    assert_eq!(slider_value(px(226.), track, 60.), 60.);
}
