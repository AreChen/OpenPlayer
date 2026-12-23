use super::*;
use crate::player::{
    theme::Palette,
    widgets::{item_id, text_button, tooltip},
};
use gpui::{Bounds, Div, MouseButton, Pixels, canvas, div, px, relative};
use gpui_base::Progress;
use openplayer_plugin_sdk::{Control, Widget};
use std::{cell::Cell, rc::Rc};

#[derive(Default)]
pub(in crate::player::player_view::plugins) struct Form {
    pub(in crate::player::player_view::plugins) values: BTreeMap<String, String>,
    sections: BTreeMap<String, bool>,
    menu: Option<String>,
    // Preview locally. Commit one event on release, including outside the track.
    drag: Option<(String, u32, String)>,
}

impl Form {
    #[cfg(windows)]
    pub(in crate::player::player_view::plugins) fn close_menu(&mut self) {
        self.menu = None;
    }
    pub(in crate::player::player_view::plugins) fn refresh(&mut self, components: &[Component]) {
        let mut sections = BTreeMap::new();
        self.values.clear();
        self.drag = None;
        self.menu = None;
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
            view.controls.menu = None;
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
        p: Palette,
        cx: &Context<PlayerView>,
    ) -> impl IntoElement {
        let ratio = self.value.abs_diff(self.min) as f32 / self.max.abs_diff(self.min) as f32;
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

impl Controls<'_> {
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
                if let Some(form) = this.form_mut(target) {
                    if let Some(open) = form.sections.get_mut(&id) {
                        *open = !*open;
                    } else {
                        form.menu = (form.menu.as_ref() != Some(&id)).then(|| id.clone());
                    }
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
                    .slider(target, id, p, cx),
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
                    text_button(item_id(label, &key), label, p, false).when(
                        !busy && (*min..=*max).contains(&v) && v.abs_diff(*value) == *step,
                        |el| {
                            el.cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.change_control(target, key.clone(), v.to_string(), cx)
                                }))
                        },
                    )
                };
                column.child(
                    row.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(button("−", value.saturating_sub_unsigned(*step)))
                            .child(value.to_string())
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
                            .child(format!("#{rgb:06X}"))
                            .child(div().size(px(18.)).rounded(px(5.)).bg(gpui::rgb(*rgb))),
                    ),
                );
                for shift in [16, 8, 0] {
                    column = column.child(
                        div().flex().px_1().child(
                            Range {
                                min: 0,
                                max: 255,
                                step: 1,
                                value: ((rgb >> shift) & 255) as i32,
                                channel: Some((*rgb, shift)),
                            }
                            .slider(target, id.clone(), p, cx),
                        ),
                    );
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
                            .cursor_pointer()
                            .on_click(toggle(id.clone())),
                    ),
                );
                if form.menu.as_ref() == Some(&id) {
                    column = column.children(
                        choices
                            .iter()
                            .enumerate()
                            .map(|(i, s)| option(i, s.clone(), i == *index)),
                    );
                }
                column
            }
        }
    }
}
