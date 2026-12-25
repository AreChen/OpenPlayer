use super::*;
use crate::player::{
    player_view::quick_open::address::input_field,
    theme::Palette,
    widgets::{disabled, item_id, text_button, tooltip},
};
use gpui::{Bounds, Div, MouseButton, Pixels, canvas, div, px, relative};
use gpui_base::Progress;
use openplayer_plugin_sdk::{Control, Widget};
use std::{cell::Cell, rc::Rc};

#[derive(Default)]
pub(in crate::player::player_view::plugins) struct Form {
    pub(in crate::player::player_view::plugins) values: BTreeMap<String, String>,
    sections: BTreeMap<String, bool>,
    menu: Option<(String, gpui::ScrollHandle)>,
    edit: Option<(String, Entity<AddressInput>)>,
    // Preview locally. Commit one event on release, including outside the track.
    drag: Option<(String, u32, String)>,
}

impl Form {
    pub(in crate::player::player_view::plugins) fn close_menu(&mut self) {
        self.menu = None;
        self.edit = None;
    }
    pub(in crate::player::player_view::plugins) fn refresh(&mut self, components: &[Component]) {
        let mut sections = BTreeMap::new();
        self.values.clear();
        self.drag = None;
        self.close_menu();
        for component in components {
            if let Component::Control(c) = component {
                if let Some(value) = c.value() {
                    self.values.insert(c.id.clone(), value);
                }
                if let Widget::Collapsible { expanded } = c.widget {
                    sections.insert(
                        c.id.clone(),
                        self.sections.remove(&c.id).unwrap_or(expanded),
                    );
                }
            }
        }
        self.sections = sections;
    }
    pub(in crate::player::player_view::plugins) fn visible<'a>(
        &'a self,
        components: &'a [Component],
    ) -> impl Iterator<Item = &'a Component> {
        let mut show = true;
        components.iter().filter(move |item| {
            if let Component::Control(c) = item
                && matches!(c.widget, Widget::Group | Widget::Collapsible { .. })
            {
                show = self.sections.get(&c.id).copied().unwrap_or(true);
                return true;
            }
            show
        })
    }
}

#[derive(Clone, Copy)]
pub(in crate::player::player_view::plugins) enum Target {
    Guest,
    #[cfg(windows)]
    Video(super::super::VideoEffect),
}

impl PlayerView {
    fn form_mut(&mut self, target: Target) -> Option<&mut Form> {
        match target {
            Target::Guest => Some(&mut self.plugins.view.as_mut()?.controls),
            #[cfg(windows)]
            Target::Video(effect) => {
                Some(&mut self.plugins.providers_mut(effect).viewed_mut()?.form)
            }
        }
    }
    fn change_control(
        &mut self,
        target: Target,
        id: String,
        value: String,
        cx: &mut Context<Self>,
    ) {
        #[cfg(windows)]
        if let Target::Video(effect) = target {
            return self.configure_video_option(effect, id, value, cx);
        }
        #[cfg(unix)]
        let _ = target;
        if let Some(view) = self.plugins.view.as_mut()
            && !view.working
            && view.job.is_none()
            && let Some(old) = view.controls.values.get_mut(&id)
            && *old != value
        {
            *old = value;
            view.controls.close_menu();
            self.guest_event(ViewEvent::Click { id }, cx);
        }
    }
}

pub(in crate::player::player_view::plugins) fn progress(
    id: &str,
    label: &str,
    value: u8,
    p: Palette,
) -> Progress {
    Progress::new(item_id("progress", id))
        .accessibility_label(label.to_owned())
        .value(value as f32)
        .h(px(5.))
        .w_full()
        .rounded_full()
        .bg(p.line)
        .child(
            div()
                .rounded_full()
                .bg(p.accent)
                .h_full()
                .w(relative(value as f32 / 100.)),
        )
}

#[derive(Clone, Copy)]
struct Range {
    min: i32,
    max: i32,
    step: u32,
    value: i32,
    channel: Option<(u32, u32)>,
}
impl Range {
    fn map(&self, f: f64) -> String {
        let steps = self.max.abs_diff(self.min) / self.step;
        let value = self
            .min
            .saturating_add_unsigned(((steps as f64 * f.clamp(0., 1.)).round() as u32) * self.step);
        match self.channel {
            Some((color, shift)) => format!(
                "#{:06x}",
                (color & !(255 << shift)) | ((value as u32) << shift)
            ),
            None => value.to_string(),
        }
    }
    fn slider(
        self,
        target: Target,
        id: String,
        busy: bool,
        p: Palette,
        cx: &Context<PlayerView>,
    ) -> impl IntoElement {
        let ratio = self.value.abs_diff(self.min) as f32 / self.max.abs_diff(self.min) as f32;
        if busy {
            return div()
                .flex_1()
                .h(px(22.))
                .flex()
                .items_center()
                .opacity(0.58)
                .child(
                    div().w_full().h(px(4.)).rounded_full().bg(p.line).child(
                        div()
                            .h_full()
                            .rounded_full()
                            .bg(p.accent)
                            .w(relative(ratio)),
                    ),
                )
                .into_any_element();
        }
        let bounds: Rc<Cell<Bounds<Pixels>>> = Rc::default();
        let measured = bounds.clone();
        let shift = self.channel.map(|(_, s)| s).unwrap_or(0);
        let preview = {
            let id = id.clone();
            move |view: &mut PlayerView, x: Pixels, start: bool, cx: &mut Context<PlayerView>| {
                let Some(form) = view.form_mut(target) else {
                    return;
                };
                if !start && !matches!(&form.drag,Some((key,axis,_)) if key==&id && *axis==shift) {
                    return;
                }
                let b = bounds.get();
                let fraction = f32::from(x - b.origin.x) / f32::from(b.size.width).max(1.);
                form.drag = Some((id.clone(), shift, self.map(fraction as f64)));
                cx.notify();
            }
        };
        let begin = preview.clone();
        let commit = {
            let id = id.clone();
            move |view: &mut PlayerView,
                  _: &gpui::MouseUpEvent,
                  _: &mut gpui::Window,
                  cx: &mut Context<PlayerView>| {
                let Some(form) = view.form_mut(target) else {
                    return;
                };
                if matches!(&form.drag,Some((key,axis,_)) if key==&id && *axis==shift)
                    && let Some((key, _, value)) = form.drag.take()
                {
                    view.change_control(target, key, value, cx);
                    cx.notify();
                }
            }
        };
        let color = if self.channel.is_some() {
            gpui::rgb(0xff << shift)
        } else {
            p.accent
        };
        div()
            .id(item_id("range", &format!("{id}-{shift}")))
            .relative()
            .h(px(22.))
            .min_w(px(56.))
            .flex_1()
            .flex()
            .items_center()
            .cursor_pointer()
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(4.))
                    .rounded_full()
                    .bg(p.line)
                    .child(div().bg(color).rounded_full().h_full().w(relative(ratio)))
                    .child(
                        div()
                            .absolute()
                            .top(px(-3.))
                            .left(relative(ratio))
                            .ml(px(-5.))
                            .size(px(10.))
                            .rounded_full()
                            .bg(color),
                    ),
            )
            .child(
                canvas(move |rect, _, _| measured.set(rect), |_, _, _, _| {})
                    .absolute()
                    .inset_0()
                    .size_full(),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                    begin(this, event.position.x, true, cx)
                }),
            )
            .on_mouse_move(
                cx.listener(move |this, event: &gpui::MouseMoveEvent, _, cx| {
                    if event.dragging() {
                        preview(this, event.position.x, false, cx);
                    }
                }),
            )
            .on_mouse_up(MouseButton::Left, cx.listener(commit.clone()))
            .on_mouse_up_out(MouseButton::Left, cx.listener(commit))
            .into_any_element()
    }
}

pub(in crate::player::player_view::plugins) struct Controls<'a> {
    pub target: Target,
    pub form: &'a Form,
    pub devices: &'a [String],
    pub palette: Palette,
    pub busy: bool,
    pub cx: &'a Context<'a, PlayerView>,
}

fn validated_value(control: &Control, raw: &str) -> Option<String> {
    let mut next = control.clone();
    let raw = raw.trim();
    if matches!(next.widget, Widget::ColorPicker { .. }) && raw.len() != 7 {
        return None;
    }
    next.set_value(raw)?;
    next.value()
}

impl Controls<'_> {
    fn editable_value(&self, c: &Control, display: String) -> gpui::AnyElement {
        let Self {
            target,
            form,
            palette: p,
            busy,
            cx,
            ..
        } = *self;
        let key = c.id.clone();
        if let Some((_, field)) = form.edit.as_ref().filter(|(id, _)| id == &key && !busy) {
            let field = field.clone();
            let valid = validated_value(c, field.read(cx).text()).is_some();
            let control = c.clone();
            let apply = {
                let field = field.clone();
                move |view: &mut PlayerView,
                      window: &mut gpui::Window,
                      cx: &mut Context<PlayerView>| {
                    let Some(value) = field
                        .read(cx)
                        .unmarked_text()
                        .and_then(|s| validated_value(&control, s))
                    else {
                        return;
                    };
                    if let Some(form) = view.form_mut(target) {
                        form.close_menu();
                    }
                    view.focus.focus(window, cx);
                    view.change_control(target, key.clone(), value, cx);
                    cx.notify();
                }
            };
            let click = apply.clone();
            return div()
                .flex()
                .items_center()
                .h(px(31.))
                .w(px(114.))
                .rounded(px(7.))
                .border_1()
                .border_color(if valid { p.accent } else { p.danger })
                .bg(p.control)
                .on_key_down(
                    cx.listener(move |view, e: &gpui::KeyDownEvent, window, cx| {
                        match e.keystroke.key.as_str() {
                            "enter" => apply(view, window, cx),
                            "escape" => {
                                if let Some(form) = view.form_mut(target) {
                                    form.close_menu();
                                }
                                view.focus.focus(window, cx);
                                cx.notify();
                            }
                            _ => return,
                        }
                        cx.stop_propagation();
                    }),
                )
                .child(input_field(&field, None, p, cx))
                .child(
                    text_button(item_id("commit-control", &c.id), "✓", p, false)
                        .px_1()
                        .when(valid, |el| {
                            el.cursor_pointer()
                                .on_click(cx.listener(move |v, _, w, cx| click(v, w, cx)))
                        })
                        .when(!valid, disabled),
                )
                .into_any_element();
        }
        text_button(item_id("edit-control", &key), display.clone(), p, false)
            .px_2()
            .when(busy, disabled)
            .when(!busy, |el| {
                el.cursor_pointer()
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if let Some(form) = view.form_mut(target) {
                            let field = AddressInput::inline(display.clone(), cx);
                            field.update(cx, |input, cx| input.focus(window, cx));
                            form.menu = None;
                            form.edit = Some((key.clone(), field));
                            cx.notify();
                        }
                    }))
            })
            .into_any_element()
    }

    pub(in crate::player::player_view::plugins) fn render(&self, c: &Control) -> Div {
        use Widget::*;
        let Self {
            target,
            form,
            devices,
            palette: p,
            busy,
            cx,
        } = *self;
        let mut draft;
        let c = if let Some((id, _, value)) = &form.drag
            && id == &c.id
        {
            draft = c.clone();
            draft.set_value(value);
            &draft
        } else {
            c
        };
        let id = c.id.clone();
        let title = div()
            .id(item_id("title", &id))
            .min_w_0()
            .truncate()
            .child(c.label.clone());
        let title = if c.tooltip.is_empty() {
            title
        } else {
            tooltip(title, c.tooltip.clone(), p)
        };
        let row = div()
            .flex_none()
            .flex()
            .items_center()
            .gap_2()
            .justify_between()
            .child(title);
        let mut column = div().flex_none().flex().flex_col().gap_1().py_1();
        let toggle = |id: String| {
            cx.listener(move |this, _, _, cx| {
                if let Some(form) = this.form_mut(target)
                    && let Some(open) = form.sections.get_mut(&id)
                {
                    *open = !*open;
                    form.close_menu();
                    cx.notify();
                }
            })
        };
        let option = |index: usize, label: String, selected: bool| {
            let key = id.clone();
            text_button(
                item_id("option", &format!("{key}-{index}")),
                label,
                p,
                selected,
            )
            .when(matches!(c.widget, Widget::SegmentedControl { .. }), |e| {
                e.flex_1().min_w(px(34.)).px_1()
            })
            .when(busy, disabled)
            .when(!busy, |el| {
                el.cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.change_control(target, key.clone(), index.to_string(), cx)
                    }))
            })
        };
        match &c.widget {
            Group => column.child(row.pt_2().text_color(p.accent)),
            Collapsible { .. } => column.child(
                row.id(item_id("group", &id))
                    .text_color(p.accent)
                    .cursor_pointer()
                    .child(if form.sections[&id] { "−" } else { "+" })
                    .on_click(toggle(id)),
            ),
            Status { text } => column.child(
                row.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(p.muted)
                        .child(text.clone()),
                ),
            ),
            Progress { percent } => column
                .child(row.child(format!("{percent}%")))
                .child(progress(&id, &c.label, *percent, p)),
            Switch { checked } => {
                let view = cx.weak_entity();
                column.child(
                    row.child(
                        gpui_base::Switch::new(item_id("switch", &id))
                            .accessibility_label(c.label.clone())
                            .checked(*checked)
                            .disabled(busy)
                            .w(px(34.))
                            .h(px(19.))
                            .p(px(3.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .bg(if *checked { p.accent } else { p.line })
                            .when(*checked, |el| el.justify_end())
                            .child(div().size(px(13.)).rounded_full().bg(if *checked {
                                p.strong
                            } else {
                                p.text
                            }))
                            .on_change(move |checked, _, _, cx| {
                                let _ = view.update(cx, |this, cx| {
                                    this.change_control(target, id.clone(), checked.to_string(), cx)
                                });
                            }),
                    ),
                )
            }
            Slider {
                value,
                min,
                max,
                step,
            } => column.child(row.child(format!("{value}"))).child(
                div().flex().px_1().child(
                    Range {
                        min: *min,
                        max: *max,
                        step: *step,
                        value: *value,
                        channel: None,
                    }
                    .slider(target, id, busy, p, cx),
                ),
            ),
            NumberInput {
                value,
                min,
                max,
                step,
            } => {
                let button = |label: &'static str, v: i32| {
                    let key = id.clone();
                    let enabled =
                        !busy && (*min..=*max).contains(&v) && v.abs_diff(*value) == *step;
                    text_button(item_id(label, &key), label, p, false)
                        .px_2()
                        .when(!enabled, disabled)
                        .when(enabled, |el| {
                            el.cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.change_control(target, key.clone(), v.to_string(), cx)
                                }))
                        })
                };
                column.child(
                    row.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(button("−", value.saturating_sub_unsigned(*step)))
                            .child(self.editable_value(c, value.to_string()))
                            .child(button("+", value.saturating_add_unsigned(*step))),
                    ),
                )
            }
            ColorPicker { rgb } => {
                column = column.child(
                    row.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(self.editable_value(c, format!("#{rgb:06X}")))
                            .child(div().size(px(18.)).rounded(px(5.)).bg(gpui::rgb(*rgb))),
                    ),
                );
                if !busy {
                    let key = format!("guest-{id}");

                    let picker = PlayerView::color_picker(
                        &key,
                        gpui::rgb(*rgb),
                        false,
                        false,
                        p,
                        cx,
                        move |v, color, done, cx| {
                            if done {
                                v.change_control(
                                    target,
                                    id.clone(),
                                    crate::player::theme::picker::hex(color, false),
                                    cx,
                                );
                            }
                        },
                    );
                    column = column.child(picker);
                }
                column
            }
            SegmentedControl { index, options } => column.child(row).child(
                div().flex().flex_wrap().gap_1().children(
                    options
                        .iter()
                        .enumerate()
                        .map(|(i, s)| option(i, s.clone(), i == *index)),
                ),
            ),
            Select { index, .. } | DevicePicker { index } => {
                let choices = if let Select { options, .. } = &c.widget {
                    options.as_slice()
                } else {
                    devices
                };
                let label = choices
                    .get(*index)
                    .or_else(|| choices.first())
                    .cloned()
                    .unwrap_or_default();
                column = column.child(
                    row.child(
                        text_button(item_id("select", &id), format!("{label}  ▾"), p, false)
                            .max_w_full()
                            .when(busy, disabled)
                            .when(!busy, |el| {
                                let searchable = choices.len() > 6;
                                let id = id.clone();
                                el.cursor_pointer().on_click(cx.listener(
                                    move |view, _, window, cx| {
                                        if let Some(form) = view.form_mut(target) {
                                            let open = form
                                                .menu
                                                .as_ref()
                                                .is_none_or(|(key, _)| key != &id);
                                            form.close_menu();
                                            if open {
                                                form.menu =
                                                    Some((id.clone(), gpui::ScrollHandle::new()));
                                                if searchable {
                                                    let field =
                                                        AddressInput::inline(String::new(), cx);
                                                    field.update(cx, |i, cx| i.focus(window, cx));
                                                    form.edit = Some((id.clone(), field));
                                                }
                                            }
                                            cx.notify();
                                        }
                                    },
                                ))
                            }),
                    ),
                );
                if !busy && let Some((_, scroll)) = form.menu.as_ref().filter(|(key, _)| key == &id)
                {
                    let mut query = String::new();
                    if let Some((_, input)) = form.edit.as_ref().filter(|(key, _)| key == &id) {
                        query = input
                            .read(cx)
                            .unmarked_text()
                            .unwrap_or_default()
                            .to_lowercase();
                        let first = choices
                            .iter()
                            .position(|s| s.to_lowercase().contains(&query));
                        let key = id.clone();
                        column = column.child(
                            div()
                                .h(px(32.))
                                .rounded(px(7.))
                                .border_1()
                                .border_color(p.accent)
                                .bg(p.control)
                                .child(input_field(input, Some("…".into()), p, cx))
                                .on_key_down(cx.listener(
                                    move |view, e: &gpui::KeyDownEvent, window, cx| {
                                        let submit = e.keystroke.key == "enter" && first.is_some();
                                        if e.keystroke.key == "escape" || submit {
                                            if let Some(f) = view.form_mut(target) {
                                                f.close_menu();
                                            }
                                            view.focus.focus(window, cx);
                                            if submit && let Some(index) = first {
                                                view.change_control(
                                                    target,
                                                    key.clone(),
                                                    index.to_string(),
                                                    cx,
                                                );
                                            }
                                            cx.stop_propagation();
                                            cx.notify();
                                        }
                                    },
                                )),
                        );
                    }
                    column = column.child(
                        div()
                            .id(item_id("choices", &id))
                            .flex()
                            .flex_col()
                            .gap_1()
                            .max_h(px(182.))
                            .overflow_y_scroll()
                            .track_scroll(scroll)
                            .map(|el| super::panel::nested_scroll(el, scroll.clone()))
                            .children(
                                choices
                                    .iter()
                                    .enumerate()
                                    .filter(|(_, s)| {
                                        query.is_empty() || s.to_lowercase().contains(&query)
                                    })
                                    .map(|(i, s)| option(i, s.clone(), i == *index)),
                            ),
                    );
                }
                column
            }
        }
    }
}

#[test]
fn typed_controls_validate_partial_values_and_step_before_commit() {
    let mut c = Control {
        id: "value".into(),
        label: "Value".into(),
        tooltip: String::new(),
        widget: Widget::NumberInput {
            min: -10,
            max: 10,
            step: 2,
            value: 0,
        },
    };
    for invalid in ["-", "1", "12", "3.2"] {
        assert!(validated_value(&c, invalid).is_none());
    }
    assert_eq!(validated_value(&c, " -2 ").as_deref(), Some("-2"));
    c.widget = Widget::ColorPicker { rgb: 0 };
    assert!(validated_value(&c, "#123").is_none());
    assert!(validated_value(&c, "#abcDEF").is_some());
    assert_eq!(
        Range {
            value: 0,
            min: 0,
            max: 10,
            step: 2,
            channel: None
        }
        .map(0.77),
        "8"
    );
}
