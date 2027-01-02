use super::*;
use crate::player::player_view::controls::{Choice, ChoiceMenu, Skin, Toggle};
use crate::player::player_view::controls::{NumberControl, NumberState, Scale};
use crate::player::{
    player_view::quick_open::address::input_field,
    theme::Palette,
    widgets::{disabled, item_id, text_button, tooltip},
};
use gpui::{Div, div, px, relative};
use gpui_base::Progress;
use openplayer_plugin_sdk::{Control, Widget};

#[derive(Default)]
pub(in crate::player::player_view::plugins) struct Form {
    pub(in crate::player::player_view::plugins) values: BTreeMap<String, String>,
    sections: BTreeMap<String, bool>,
    edit: Option<(String, Entity<AddressInput>)>,
    number: NumberState,
}

impl Form {
    pub(in crate::player::player_view::plugins) fn close_menu(&mut self) {
        self.edit = None;
        self.number = Default::default();
    }
    pub(in crate::player::player_view::plugins) fn refresh(&mut self, components: &[Component]) {
        let mut sections = BTreeMap::new();
        self.values.clear();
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

pub(in crate::player::player_view::plugins) struct Controls<'a> {
    pub target: Target,
    pub style: Option<&'a openplayer_plugin_sdk::SettingsUi>,
    pub ui: &'a crate::player::ui_state::UiState,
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
            style,
            ui,
            form,
            devices,
            palette: p,
            busy,
            cx,
        } = *self;
        let id = c.id.clone();
        let locale = crate::player::locale::resolve_language(&ui.language);
        let info = style.and_then(|s| s.field(&id));
        let skin = Skin::from_field(info);
        let help = info
            .and_then(|f| f.help.as_ref())
            .map(|h| h.for_locale(locale))
            .unwrap_or(&c.tooltip);
        let title = div()
            .id(item_id("title", &id))
            .min_w_0()
            .flex_1()
            .child(c.label.clone());
        let title = if help.is_empty() {
            title
        } else {
            tooltip(title, help.to_string(), p)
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
            Switch { checked } => column.child(
                row.child(
                    Toggle::new(
                        item_id("switch", &id),
                        c.label.clone(),
                        *checked,
                        p,
                        cx,
                        move |v, value, _, cx| {
                            v.change_control(target, id.clone(), value.to_string(), cx)
                        },
                    )
                    .skin(skin)
                    .disabled(busy),
                ),
            ),
            Slider {
                value,
                min,
                max,
                step,
            }
            | NumberInput {
                value,
                min,
                max,
                step,
            } => {
                let slider = matches!(c.widget, Widget::Slider { .. });
                let control = NumberControl::new(
                    item_id("plugin-number", &id),
                    c.label.clone().into(),
                    *value,
                    Scale::new(*min, *max, *step),
                )
                .track(slider)
                .disabled(busy)
                .render(
                    &form.number,
                    p,
                    cx,
                    move |v| Some(&mut v.form_mut(target)?.number),
                    move |v, n, cx| v.change_control(target, id.clone(), n.to_string(), cx),
                );
                if slider {
                    column.child(row).child(div().flex().px_1().child(control))
                } else {
                    column.child(row.child(control))
                }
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
            SegmentedControl { index, options }
                if options.len() <= 4
                    && options.iter().all(|s| s.chars().count() <= 12)
                    && info.is_none_or(|f| f.choices.is_empty()) =>
            {
                column.child(row).child(
                    div().flex().flex_wrap().gap_1().children(
                        options
                            .iter()
                            .enumerate()
                            .map(|(i, s)| option(i, s.clone(), i == *index)),
                    ),
                )
            }
            Select { index, .. } | SegmentedControl { index, .. } | DevicePicker { index } => {
                let choices = match &c.widget {
                    Select { options, .. } | SegmentedControl { options, .. } => options.as_slice(),
                    _ => devices,
                };
                let items = choices
                    .iter()
                    .enumerate()
                    .map(|(i, s)| Choice::new(s.clone()).annotated(info, &i.to_string(), locale))
                    .collect();
                column.child(
                    row.child(
                        ChoiceMenu::new(
                            item_id("select", &id),
                            c.label.clone(),
                            items,
                            *index,
                            (ui, p),
                            cx,
                            move |v, i, _, cx| {
                                v.change_control(target, id.clone(), i.to_string(), cx)
                            },
                        )
                        .skin(skin)
                        .disabled(busy),
                    ),
                )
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
}
