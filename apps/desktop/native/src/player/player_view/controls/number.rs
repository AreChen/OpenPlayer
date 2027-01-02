//! Shared integer controls. A form owns its drafts. Only completed edits
//! reach the application or plugin, never intermediate keystrokes or drags.
use super::{AddressInput, Palette, PlayerView, input_field, item_id};
use crate::player::widgets::{disabled, text_button};
use gpui::{
    Bounds, Context, Div, Entity, KeyDownEvent, MouseButton, Pixels, SharedString, Window, canvas,
    div, prelude::*, px, relative,
};
use std::{cell::Cell, rc::Rc};

#[derive(Clone, Copy, PartialEq, Debug)]
pub(in crate::player) struct Scale {
    min: i32,
    last: i32,
    step: u32,
    quadratic: bool,
    mark: Option<(i32, u32)>,
}

impl Scale {
    // The SDK permits a maximum between steps. End and + must not
    // produce a value outside min + n * step, even for the full i32 range.
    pub(in crate::player) fn new(min: i32, max: i32, step: u32) -> Self {
        debug_assert!(min < max && step != 0 && step <= max.abs_diff(min));
        let last = max.saturating_sub_unsigned(max.abs_diff(min) % step);
        Self {
            min,
            last,
            step,
            quadratic: false,
            mark: None,
        }
    }
    pub(in crate::player) fn quadratic(mut self) -> Self {
        self.quadratic = true;
        self
    }
    pub(in crate::player) fn mark(mut self, value: i32, snap: u32) -> Self {
        if self.accepts(value) {
            self.mark = Some((value, snap));
        }
        self
    }
    fn accepts(self, n: i32) -> bool {
        (self.min..=self.last).contains(&n) && n.abs_diff(self.min).is_multiple_of(self.step)
    }
    fn position(self, n: i32) -> f64 {
        let x = f64::from(n.abs_diff(self.min)) / f64::from(self.last.abs_diff(self.min));
        if self.quadratic { x.sqrt() } else { x }
    }
    fn at(self, x: f64) -> i32 {
        let steps = self.last.abs_diff(self.min) / self.step;
        let x = x.clamp(0., 1.);
        let x = if self.quadratic { x * x } else { x };
        let n = self
            .min
            .saturating_add_unsigned((x * f64::from(steps)).round() as u32 * self.step);
        match self.mark {
            Some((mark, r)) if n.abs_diff(mark) <= r => mark,
            _ => n,
        }
    }
    fn adjust(self, n: i32, up: bool, count: u32) -> i32 {
        let delta = self.step.saturating_mul(count);
        if up {
            n.saturating_add_unsigned(delta).min(self.last)
        } else {
            n.saturating_sub_unsigned(delta).max(self.min)
        }
    }
}

#[derive(Default)]
pub(in crate::player) struct NumberState {
    edit: Option<(Key, Entity<AddressInput>)>,
    drag: Option<(Key, i32)>,
}

#[derive(Clone, PartialEq)]
struct Key {
    id: SharedString,
    scale: Scale,
    original: i32,
}

impl NumberState {
    fn release(&mut self, key: &Key) -> Option<i32> {
        if self.drag.as_ref()?.0 != *key {
            return None;
        }
        self.drag
            .take()
            .map(|(_, v)| v)
            .filter(|v| *v != key.original)
    }
}

pub(in crate::player) struct NumberControl {
    key: Key,
    label: SharedString,
    suffix: &'static str,
    increment: u32,
    track: bool,
    busy: bool,
}
impl NumberControl {
    pub(in crate::player) fn new(
        id: SharedString,
        label: SharedString,
        value: i32,
        scale: Scale,
    ) -> Self {
        Self {
            key: Key {
                id,
                scale,
                original: value,
            },
            label,
            suffix: "",
            increment: 1,
            track: true,
            busy: false,
        }
    }
    pub(in crate::player) fn track(mut self, enabled: bool) -> Self {
        self.track = enabled;
        self
    }
    pub(in crate::player) fn disabled(mut self, busy: bool) -> Self {
        self.busy = busy;
        self
    }
    pub(in crate::player) fn suffix(mut self, s: &'static str) -> Self {
        self.suffix = s;
        self
    }
    pub(in crate::player) fn increment(mut self, n: u32) -> Self {
        self.increment = n;
        self
    }

    fn parse(scale: Scale, suffix: &str, text: &str) -> Option<i32> {
        let text = text.trim();
        text.strip_suffix(suffix)
            .unwrap_or(text)
            .trim_end()
            .parse::<i32>()
            .ok()
            .filter(|&v| scale.accepts(v))
    }

    pub(in crate::player) fn render(
        self,
        state: &NumberState,
        p: Palette,
        cx: &Context<PlayerView>,
        get: impl Fn(&mut PlayerView) -> Option<&mut NumberState> + Copy + 'static,
        apply: impl Fn(&mut PlayerView, i32, &mut Context<PlayerView>) + Clone + 'static,
    ) -> Div {
        let Self {
            key,
            label,
            suffix,
            increment,
            track,
            busy,
        } = self;
        let Key {
            scale, original, ..
        } = key;
        let id = &key.id;
        let editing = state.edit.as_ref().filter(|(k, _)| k == &key && !busy);
        let current = state
            .drag
            .as_ref()
            .filter(|(k, _)| k == &key && !busy)
            .map_or(original, |(_, v)| *v);
        let adjust = |up: bool| {
            let next = scale.adjust(original, up, increment);
            let apply = apply.clone();
            text_button(
                item_id(if up { "more" } else { "less" }, id),
                if up { "+" } else { "−" },
                p,
                false,
            )
            .size(px(25.))
            .min_h(px(25.))
            .px_0()
            .when(busy || next == original, disabled)
            .when(!busy && next != original, |b| {
                b.focusable()
                    .tab_stop(true)
                    .focus_visible(move |s| s.border_color(p.focus))
                    .cursor_pointer()
                    .on_click(cx.listener(move |v, _, _, cx| apply(v, next, cx)))
            })
        };
        let digits = scale
            .last
            .to_string()
            .len()
            .max(scale.min.to_string().len());
        let width = px((24. + digits as f32 * 8. + suffix.len() as f32 * 12.).max(53.));
        let field = if let Some((_, input)) = editing {
            let valid = Self::parse(scale, suffix, input.read(cx).text()).is_some();
            let edit_key = key.clone();
            let apply = apply.clone();
            let finish = move |v: &mut PlayerView,
                               commit: bool,
                               keep_invalid: bool,
                               cx: &mut Context<PlayerView>| {
                let Some(s) = get(v) else { return false };
                let Some((_, field)) = s.edit.as_ref().filter(|(k, _)| k == &edit_key) else {
                    return false;
                };
                let n = field
                    .read(cx)
                    .unmarked_text()
                    .and_then(|text| Self::parse(scale, suffix, text));
                if keep_invalid && n.is_none() {
                    return false;
                }
                s.edit = None;
                if commit
                    && let Some(n) = n
                    && n != original
                {
                    apply(v, n, cx);
                }
                cx.notify();
                true
            };
            let blur = finish.clone();
            div()
                .id(item_id("edit-number", id))
                .w(width)
                .h(px(29.))
                .flex()
                .items_center()
                .rounded_md()
                .border_1()
                .border_color(if valid { p.accent } else { p.danger })
                .bg(p.input)
                .child(input_field(input, None, p, cx))
                .on_mouse_down_out(cx.listener(move |v, _, _, cx| {
                    blur(v, true, false, cx);
                }))
                .on_key_down(cx.listener(move |v, event: &KeyDownEvent, window, cx| {
                    let key = event.keystroke.key.as_str();
                    if !matches!(key, "escape" | "enter" | "tab") {
                        return;
                    }
                    cx.stop_propagation();
                    if finish(v, key != "escape", key == "enter", cx) {
                        v.focus.focus(window, cx);
                    }
                }))
        } else {
            let edit_key = key.clone();
            text_button(
                item_id("number", id),
                format!("{current}{suffix}"),
                p,
                false,
            )
            .w(width)
            .h(px(29.))
            .min_h(px(29.))
            .px_0()
            .aria_label(label.clone())
            .when(busy, disabled)
            .when(!busy, |b| {
                b.focusable()
                    .tab_stop(true)
                    .focus_visible(move |s| s.border_color(p.focus))
                    .cursor_text()
                    .on_click(cx.listener(move |v, _, w, cx| {
                        if let Some(s) = get(v) {
                            let input = AddressInput::inline(original.to_string(), cx);
                            input.update(cx, |f, cx| f.focus(w, cx));
                            s.edit = Some((edit_key.clone(), input));
                            cx.notify();
                        }
                    }))
            })
        };
        let buttons = div()
            .flex_none()
            .flex()
            .items_center()
            .gap_1()
            .child(adjust(false))
            .child(field)
            .child(adjust(true));
        if !track {
            return buttons;
        }
        let ratio = scale.position(current) as f32;
        let bounds: Rc<Cell<Bounds<Pixels>>> = Rc::default();
        let measured = bounds.clone();
        let preview = {
            let key = key.clone();
            move |v: &mut PlayerView, x: Pixels, start: bool, cx: &mut Context<PlayerView>| {
                let Some(s) = get(v) else { return };
                if !start && !matches!(&s.drag,Some((k,_)) if k==&key) {
                    return;
                }
                let b = bounds.get();
                let n = scale.at(f64::from(x - b.origin.x) / f64::from(b.size.width).max(1.));
                if !matches!(&s.drag,Some((k,value)) if k==&key&&*value==n) {
                    s.drag = Some((key.clone(), n));
                    cx.notify();
                }
            }
        };
        let begin = preview.clone();
        let preview_drag = preview.clone();
        let commit = {
            let key = key.clone();
            let apply = apply.clone();
            move |v: &mut PlayerView,
                  e: &gpui::MouseUpEvent,
                  _: &mut Window,
                  cx: &mut Context<PlayerView>| {
                preview(v, e.position.x, false, cx);
                if let Some(n) = get(v).and_then(|s| s.release(&key)) {
                    apply(v, n, cx);
                }
            }
        };
        let bar = div()
            .id(item_id("range", id))
            .relative()
            .flex_1()
            .min_w(px(32.))
            .h(px(24.))
            .flex()
            .items_center()
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(p.track))
                    .rounded_full()
                    .bg(p.line)
                    .child(
                        div()
                            .w(relative(ratio))
                            .h_full()
                            .rounded_full()
                            .bg(p.progress),
                    )
                    .when_some(scale.mark, |el, (n, _)| {
                        el.child(
                            div()
                                .absolute()
                                .left(relative(scale.position(n) as f32))
                                .top(px(-3.))
                                .w(px(1.5))
                                .h(px(p.track + 6.))
                                .rounded_full()
                                .bg(p.muted),
                        )
                    })
                    .child(
                        div()
                            .absolute()
                            .top(px((p.track - p.knob) / 2.))
                            .left(relative(ratio))
                            .ml(px(-p.knob / 2.))
                            .size(px(p.knob))
                            .rounded_full()
                            .bg(p.thumb),
                    ),
            )
            .child(
                canvas(move |b, _, _| measured.set(b), |_, _, _, _| {})
                    .absolute()
                    .inset_0()
                    .size_full(),
            )
            .when(busy, disabled)
            .when(!busy, |el| {
                el.focusable()
                    .tab_stop(true)
                    .aria_label(label)
                    .focus_visible(move |s| s.bg(p.accent_muted).rounded(px(8.)))
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |v, e: &gpui::MouseDownEvent, _, cx| {
                            begin(v, e.position.x, true, cx)
                        }),
                    )
                    .on_mouse_move(cx.listener(move |v, e: &gpui::MouseMoveEvent, _, cx| {
                        if e.dragging() {
                            preview_drag(v, e.position.x, false, cx)
                        }
                    }))
                    .on_mouse_up(MouseButton::Left, cx.listener(commit.clone()))
                    .on_mouse_up_out(MouseButton::Left, cx.listener(commit))
                    .on_key_down(cx.listener(move |v, e: &KeyDownEvent, _, cx| {
                        let next = match e.keystroke.key.as_str() {
                            "left" | "down" => scale.adjust(original, false, 1),
                            "right" | "up" => scale.adjust(original, true, 1),
                            "home" => scale.min,
                            "end" => scale.last,
                            _ => return,
                        };
                        cx.stop_propagation();
                        if next != original {
                            apply(v, next, cx);
                        }
                    }))
            });
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap_2()
            .child(bar)
            .child(buttons)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::ui_state::{SeekStep, WHEEL_RANGE};
    use openplayer_plugin_sdk::{Control, Widget};

    #[test]
    fn snap_only_applies_to_pointer_input() {
        let r = WHEEL_RANGE;
        let scale = Scale::new(r.min.into(), r.max.into(), 1).mark(r.default.into(), 2);
        assert_eq!(scale.at(-1.), 25);
        assert_eq!(scale.at(2.), 200);
        assert_eq!(scale.at(76. / 175.), 100);
        assert_eq!(scale.adjust(100, true, 1), 101);
        assert_eq!(scale.adjust(100, false, r.step), 95);
        for n in 25..=200 {
            assert_eq!(
                NumberControl::parse(scale, "%", &format!(" {n}% ")),
                Some(n)
            );
        }
        for invalid in ["", "24", "201", "100%%", "2.5", "-10"] {
            assert_eq!(NumberControl::parse(scale, "%", invalid), None);
        }
    }

    #[test]
    fn seek_curve_round_trips_each_frame_and_second() {
        for max in [SeekStep::MAX_FRAMES, SeekStep::MAX_SECONDS] {
            let scale = Scale::new(1, max.into(), 1).quadratic();
            for n in 1..=i32::from(max) {
                assert_eq!(scale.at(scale.position(n)), n);
            }
        }
    }

    #[test]
    fn signed_ranges_never_emit_a_partial_step_or_overflow() {
        let scale = Scale::new(i32::MIN, i32::MAX, u32::MAX);
        assert_eq!(scale.at(1.), i32::MAX);
        assert_eq!(scale.adjust(i32::MAX, false, 1), i32::MIN);
        let scale = Scale::new(-10, 11, 4);
        assert_eq!(scale.at(1.), 10);
        assert_eq!(scale.adjust(10, true, 1), 10);
        assert_eq!(NumberControl::parse(scale, "", " -6 "), Some(-6));
        assert_eq!(NumberControl::parse(scale, "", "-5"), None);
        assert_eq!(NumberControl::parse(scale, "", "11"), None);
        assert_eq!(NumberControl::parse(scale, "", "10%"), None);
    }

    #[test]
    fn independent_plugin_forms_commit_once_and_match_the_sdk() {
        for id in ["gain", "subtitle-offset"] {
            let mut c = Control {
                id: id.into(),
                label: id.into(),
                tooltip: String::new(),
                widget: Widget::Slider {
                    value: -2,
                    min: -10,
                    max: 11,
                    step: 4,
                },
            };
            let key = Key {
                id: id.into(),
                scale: Scale::new(-10, 11, 4),
                original: -2,
            };
            let mut state = NumberState::default();
            for x in [0., 0.5, 0.77, 1.] {
                let n = key.scale.at(x);
                assert!(c.set_value(&n.to_string()).is_some());
                state.drag = Some((key.clone(), n));
            }
            assert!(
                state
                    .release(&Key {
                        id: "other".into(),
                        ..key.clone()
                    })
                    .is_none()
            );
            assert!(
                state
                    .release(&Key {
                        original: 2,
                        ..key.clone()
                    })
                    .is_none()
            );
            assert_eq!(state.release(&key), Some(10));
            assert!(state.release(&key).is_none());
            state.drag = Some((key.clone(), -2));
            assert!(state.release(&key).is_none());
        }
    }
}
