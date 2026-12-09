use std::ops::RangeInclusive;

use gpui::{ClickEvent, Context, Div, Entity, KeyDownEvent, Window, div, prelude::*, px, rgb};
use openplayer_plugin_sdk::SubtitleStyleSetting;
use serde_json::{Value, json};

use super::super::{
    PlayerView,
    quick_open::address::{AddressInput, input_field},
};
use crate::player::widgets::{button_feedback, command, item_id, text_button, tooltip};

const COLOR_PRESETS: [(&str, u32); 4] = [
    ("#FFFFFF", 0xffffff),
    ("#FFE277", 0xffe277),
    ("#84E8FF", 0x84e8ff),
    ("#FFBFD3", 0xffbfd3),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum StyleInput {
    Font,
    Color,
}

impl StyleInput {
    fn label(self) -> &'static str {
        match self {
            Self::Font => "plugins.subtitleFont",
            Self::Color => "plugins.subtitleColor",
        }
    }

    fn error_label(self) -> &'static str {
        match self {
            Self::Font => "plugins.subtitleFontFormat",
            Self::Color => "plugins.subtitleColorFormat",
        }
    }

    fn setting(self, text: &str) -> SubtitleStyleSetting {
        let value = text.trim().into();
        match self {
            Self::Font => SubtitleStyleSetting::Font { value },
            Self::Color => SubtitleStyleSetting::TextColor { value },
        }
    }
}

pub(super) struct StyleEditor {
    font: Entity<AddressInput>,
    color: Entity<AddressInput>,
    invalid: Option<StyleInput>,
}

impl StyleEditor {
    fn input(&self, field: StyleInput) -> &Entity<AddressInput> {
        match field {
            StyleInput::Font => &self.font,
            StyleInput::Color => &self.color,
        }
    }

    fn input_mut(&mut self, field: StyleInput) -> &mut Entity<AddressInput> {
        match field {
            StyleInput::Font => &mut self.font,
            StyleInput::Color => &mut self.color,
        }
    }
}

struct NumberField {
    label: &'static str,
    value: f64,
    bounds: RangeInclusive<f64>,
    step: f64,
    suffix: &'static str,
    setting: fn(f64) -> SubtitleStyleSetting,
}

impl PlayerView {
    pub(in crate::player::player_view) fn open_subtitle_style_editor(
        &mut self,
        cx: &mut Context<Self>,
    ) {
        if self.plugins.subtitle_editor.is_none() {
            let style = self.controller.subtitle_style();
            let font = style.font.clone();
            let color = style.text_color.clone();
            self.plugins.subtitle_editor = Some(StyleEditor {
                font: cx.new(|cx| AddressInput::new(font, cx)),
                color: cx.new(|cx| AddressInput::new(color, cx)),
                invalid: None,
            });
        }
    }

    pub(in crate::player::player_view) fn close_subtitle_style_editor(
        &mut self,
        cx: &mut Context<Self>,
    ) {
        if self.plugins.subtitle_editor.take().is_some() {
            self.restore_quick_focus = true;
            cx.notify();
        }
    }

    pub(in crate::player) fn subtitle_style_fields(&self, cx: &Context<Self>) -> Div {
        let Some(editor) = self.plugins.subtitle_editor.as_ref() else {
            return div();
        };
        let palette = self.palette;
        let style = self.controller.subtitle_style();
        let number_fields = [
            NumberField {
                label: "plugins.subtitleFontSize",
                value: style.font_size,
                bounds: 12. ..=96.,
                step: 1.,
                suffix: "",
                setting: |value| SubtitleStyleSetting::FontSize { value },
            },
            NumberField {
                label: "plugins.subtitleScale",
                value: style.scale,
                bounds: 0.25..=4.,
                step: 0.05,
                suffix: "×",
                setting: |value| SubtitleStyleSetting::Scale { value },
            },
            NumberField {
                label: "plugins.subtitleSpacing",
                value: style.letter_spacing,
                bounds: -10. ..=10.,
                step: 1.,
                suffix: "",
                setting: |value| SubtitleStyleSetting::LetterSpacing { value },
            },
            NumberField {
                label: "plugins.subtitlePosition",
                value: style.position,
                bounds: 0. ..=100.,
                step: 1.,
                suffix: "%",
                setting: |value| SubtitleStyleSetting::Position { value },
            },
            NumberField {
                label: "plugins.subtitleOutline",
                value: style.outline,
                bounds: 0. ..=12.,
                step: 0.5,
                suffix: "",
                setting: |value| SubtitleStyleSetting::Outline { value },
            },
            NumberField {
                label: "plugins.subtitleShadow",
                value: style.shadow,
                bounds: 0. ..=12.,
                step: 0.5,
                suffix: "",
                setting: |value| SubtitleStyleSetting::Shadow { value },
            },
        ];
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(self.subtitle_text_field(editor, StyleInput::Font, cx))
            .children(
                number_fields
                    .into_iter()
                    .map(|field| self.subtitle_number_field(field, cx)),
            )
            .child(self.subtitle_text_field(editor, StyleInput::Color, cx))
            .child(
                div()
                    .flex()
                    .gap_1()
                    .children(COLOR_PRESETS.map(|(color, fill)| {
                        let active = style.text_color.eq_ignore_ascii_case(color);
                        tooltip(
                            button_feedback(
                                div()
                                    .id(item_id("subtitle-color-preset", color))
                                    .size(px(27.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(8.))
                                    .border_1()
                                    .border_color(if active {
                                        palette.accent
                                    } else {
                                        palette.line
                                    })
                                    .bg(if active {
                                        palette.accent_soft
                                    } else {
                                        palette.control
                                    })
                                    .child(div().size(px(13.)).rounded_full().bg(rgb(fill))),
                                palette,
                            ),
                            color,
                            palette,
                        )
                        .cursor_pointer()
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.send(
                                    "subtitleStyle",
                                    json!(StyleInput::Color.setting(color)),
                                    cx,
                                );
                                this.reset_subtitle_text_field(StyleInput::Color, window, cx);
                            },
                        ))
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(command(
                        tooltip(
                            text_button(
                                "subtitle-override-ass",
                                self.ui.label("plugins.subtitleOverrideAss"),
                                palette,
                                style.ass_override,
                            ),
                            self.ui.label("plugins.subtitleOverrideHelp"),
                            palette,
                        ),
                        "subtitleStyle",
                        json!(SubtitleStyleSetting::AssOverride {
                            value: !style.ass_override
                        }),
                        true,
                        cx,
                    ))
                    .child(
                        text_button(
                            "subtitle-reset-typography",
                            self.ui.label("common.reset"),
                            palette,
                            false,
                        )
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.send("resetSubtitleStyle", Value::Null, cx);
                            this.reset_subtitle_text_field(StyleInput::Font, window, cx);
                            this.reset_subtitle_text_field(StyleInput::Color, window, cx);
                        })),
                    ),
            )
    }

    fn subtitle_number_field(&self, field: NumberField, cx: &Context<Self>) -> Div {
        let palette = self.palette;
        let label = self.ui.label(field.label);
        let step = |id, glyph, key, delta: f64| {
            let (min, max) = (*field.bounds.start(), *field.bounds.end());
            let value = field.value;
            let setting = field.setting;
            let adjust = move |steps| {
                let next: f64 = value + delta * steps;
                ((next * 100.).round() / 100.).clamp(min, max)
            };
            let element = tooltip(
                text_button(item_id(id, field.label), glyph, palette, false)
                    .w(px(28.))
                    .px_0(),
                self.ui.label(key).replace("{setting}", &label),
                palette,
            );
            if (adjust(1.) - value).abs() <= f64::EPSILON {
                element.opacity(0.42)
            } else {
                element.cursor_pointer().on_click(cx.listener(
                    move |this, event: &ClickEvent, _, cx| {
                        let steps = if event.modifiers().shift { 5. } else { 1. };
                        this.send("subtitleStyle", json!(setting(adjust(steps))), cx);
                    },
                ))
            }
        };
        let value = format!("{:.2}", field.value);
        let value = value.trim_end_matches('0').trim_end_matches('.');
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(div().min_w_0().text_size(px(13.)).child(label.clone()))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .child(step(
                        "subtitle-decrease",
                        "−",
                        "plugins.subtitleDecrease",
                        -field.step,
                    ))
                    .child(
                        div()
                            .w(px(52.))
                            .text_center()
                            .text_size(px(12.))
                            .text_color(palette.muted)
                            .child(format!("{value}{}", field.suffix)),
                    )
                    .child(step(
                        "subtitle-increase",
                        "+",
                        "plugins.subtitleIncrease",
                        field.step,
                    )),
            )
    }

    fn subtitle_text_field(
        &self,
        editor: &StyleEditor,
        field: StyleInput,
        cx: &Context<Self>,
    ) -> Div {
        let palette = self.palette;
        let label = self.ui.label(field.label());
        let placeholder = match field {
            StyleInput::Font => label.clone(),
            StyleInput::Color => "#RRGGBB".into(),
        };
        let invalid = editor.invalid == Some(field);
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().text_size(px(13.)).child(label))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                        match event.keystroke.key.as_str() {
                            "enter" => this.submit_subtitle_text_field(field, window, cx),
                            "escape" => this.reset_subtitle_text_field(field, window, cx),
                            _ => {}
                        }
                        cx.stop_propagation();
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .h(px(30.))
                            .rounded(px(9.))
                            .bg(palette.control)
                            .border_1()
                            .border_color(if invalid {
                                palette.danger
                            } else {
                                palette.line
                            })
                            .child(input_field(
                                editor.input(field),
                                Some(placeholder),
                                palette,
                                cx,
                            )),
                    )
                    .child(
                        text_button(
                            item_id("subtitle-apply", field.label()),
                            self.ui.label("plugins.subtitleApply"),
                            palette,
                            false,
                        )
                        .cursor_pointer()
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.submit_subtitle_text_field(field, window, cx);
                            },
                        )),
                    ),
            )
            .when(invalid, |el| {
                el.child(
                    div()
                        .text_size(px(12.))
                        .text_color(palette.danger)
                        .child(self.ui.label(field.error_label())),
                )
            })
    }

    fn submit_subtitle_text_field(
        &mut self,
        field: StyleInput,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.plugins.subtitle_editor.as_mut() else {
            return;
        };
        let Some(draft) = editor.input(field).read(cx).unmarked_text() else {
            return;
        };
        let setting = field.setting(draft);
        if setting.validate().is_err() {
            editor.invalid = Some(field);
            cx.notify();
            return;
        }
        self.send("subtitleStyle", json!(setting), cx);
        self.reset_subtitle_text_field(field, window, cx);
    }

    fn reset_subtitle_text_field(
        &mut self,
        field: StyleInput,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.plugins.subtitle_editor.as_mut() else {
            return;
        };
        let style = self.controller.subtitle_style();
        let text = match field {
            StyleInput::Font => style.font.clone(),
            StyleInput::Color => style.text_color.clone(),
        };
        *editor.input_mut(field) = cx.new(|cx| AddressInput::new(text, cx));
        if editor.invalid == Some(field) {
            editor.invalid = None;
        }
        self.focus.focus(window, cx);
        cx.notify();
    }
}
