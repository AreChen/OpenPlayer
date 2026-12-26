//! Shared native form for manifest-defined preferences and permission-bound settings.
use super::super::{
    PlayerView,
    quick_open::address::{AddressInput, input_field},
};
use crate::player::player_view::controls::{Choice, ChoiceMenu, Skin, Toggle};
use crate::player::search::Query;
use crate::player::theme::icon;
use crate::player::{
    controller::Controller,
    locale,
    widgets::{button_feedback, item_id, text_button, tooltip},
};
use gpui::{ClickEvent, Context, Div, Entity, KeyDownEvent, Window, div, prelude::*, px, rgb};
use openplayer_plugin_sdk::{
    Binding, LocalizedText, PluginManifest, Setting, SettingWidget as Widget,
};
use serde_json::Value;
use std::collections::BTreeMap;
mod families;
use families::Family;

struct Picker {
    search: Draft,
    _changes: gpui::Subscription,
    query: Query,
    matches: Vec<usize>,
    scroll: gpui::UniformListScrollHandle,
}
impl Editor {
    fn filter(&mut self) {
        let Some(picker) = self.picker.as_mut() else {
            return;
        };
        picker.matches = self
            .fonts
            .iter()
            .enumerate()
            .filter_map(|(i, f)| picker.query.matches(&f.search).then_some(i))
            .collect();
        picker.scroll = gpui::UniformListScrollHandle::new();
    }
}

#[derive(Default)]
pub(super) struct Editor {
    draft: Option<Draft>,
    fonts: Vec<Family>,
    loading: bool,
    picker: Option<Picker>,
}
struct Draft {
    key: String,
    field: Entity<AddressInput>,
}

type Values = BTreeMap<String, String>;
pub(super) fn stored(controller: &Controller, id: &str) -> Values {
    controller
        .plugin_preference(&format!("settings:{id}"))
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}
pub(super) fn preferences(controller: &Controller, m: &PluginManifest) -> Values {
    if !m.settings.iter().any(|f| f.binding == Binding::Preference) {
        return Values::new();
    }
    let saved = stored(controller, &m.id);
    m.settings
        .iter()
        .filter(|f| f.binding == Binding::Preference)
        .map(|f| {
            (
                format!("settings.{}", f.id),
                saved
                    .get(&f.id)
                    .filter(|v| f.accepts(v))
                    .unwrap_or(&f.default)
                    .clone(),
            )
        })
        .collect()
}

// API 2.0 panels shipped before declarative forms. Keep their original bindings.
static LEGACY_STYLE: std::sync::LazyLock<Vec<Setting>> = std::sync::LazyLock::new(|| {
    let values =
        serde_json::to_value(crate::player::subtitle_style::SubtitleStyle::default()).unwrap();
    let mut result = vec![];
    for (id, key) in [
        ("font", "plugins.subtitleFont"),
        ("fontSize", "plugins.subtitleFontSize"),
        ("scale", "plugins.subtitleScale"),
        ("letterSpacing", "plugins.subtitleSpacing"),
        ("position", "plugins.subtitlePosition"),
        ("textColor", "plugins.subtitleColor"),
        ("outline", "plugins.subtitleOutline"),
        ("shadow", "plugins.subtitleShadow"),
    ] {
        let label = |language| locale::label(language, key).to_owned();
        let widget = match id {
            "font" => Widget::Font,
            "textColor" => Widget::Color { presets: vec![] },
            _ => {
                let (min, max, step) = match id {
                    "fontSize" => (12., 96., 1.),
                    "scale" => (0.25, 4., 0.05),
                    "letterSpacing" => (-10., 10., 1.),
                    "position" => (0., 100., 1.),
                    _ => (0., 12., 0.5),
                };
                Widget::Decimal {
                    min,
                    max,
                    step,
                    unit: String::new(),
                }
            }
        };
        result.push(Setting {
            id: id.into(),
            label: LocalizedText {
                en: label("en-US"),
                zh_cn: label("zh-CN"),
                zh_hant: label("zh-Hant"),
                ja: label("ja-JP"),
                ko: label("ko-KR"),
                es: label("es-ES"),
                pt_br: label("pt-BR"),
                fr: label("fr-FR"),
                de: label("de-DE"),
            },
            binding: Binding::SubtitleStyle,
            widget,
            default: scalar(&values[id]),
            when: None,
        });
    }
    result
});
pub(super) fn scalar(v: &Value) -> String {
    v.as_str()
        .map(str::to_string)
        .unwrap_or_else(|| v.to_string())
}
fn normalized(s: &str, widget: &Widget) -> String {
    let s = s.trim();
    if matches!(widget, Widget::Decimal { .. }) {
        s.replace(',', ".")
    } else {
        s.to_owned()
    }
}

impl PlayerView {
    pub(in crate::player) fn close_form(&mut self, cx: &mut Context<Self>) {
        if self.plugins.form.draft.take().is_some() || self.plugins.form.picker.is_some() {
            self.restore_quick_focus = true;
            self.preferences.dirty.set(true);
        }
        self.plugins.form.picker = None;
        cx.notify();
    }
    pub(super) fn toggle_system_fonts(
        &mut self,
        owner: &str,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.preferences.dirty.set(true);
        let key = format!("{owner}:{id}");
        if self
            .plugins
            .form
            .picker
            .as_ref()
            .is_some_and(|p| p.search.key == key)
        {
            self.close_form(cx);
            self.focus.focus(window, cx);
            return;
        }
        let field = AddressInput::inline(String::new(), cx);
        let changes = cx.observe(&field, |view, input, cx| {
            let Some(text) = input.read(cx).unmarked_text() else {
                return;
            };
            let form = &mut view.plugins.form;
            let Some(picker) = form.picker.as_mut() else {
                return;
            };
            let query = Query::new(text);
            if picker.query != query {
                picker.query = query;
                form.filter();
                view.preferences.dirty.set(true);
            }
            cx.notify();
        });
        let form = &mut self.plugins.form;
        form.draft = None;
        field.update(cx, |i, cx| i.focus(window, cx));
        form.picker = Some(Picker {
            search: Draft { key, field },
            _changes: changes,
            query: Query::default(),
            matches: vec![],
            scroll: gpui::UniformListScrollHandle::new(),
        });
        form.filter();
        if form.fonts.is_empty() && !form.loading {
            form.loading = true;
            let work = cx.background_executor().spawn(async { families::system() });
            cx.spawn(async move |view, cx| {
                let mut fonts = work.await;
                let _ = view.update(cx, |v, cx| {
                    if fonts.is_empty() {
                        fonts = cx
                            .text_system()
                            .all_font_names()
                            .into_iter()
                            .filter_map(Family::fallback)
                            .collect();
                    }
                    let zh = matches!(
                        locale::resolve_language(&v.ui.language),
                        "zh-CN" | "zh-Hant"
                    );
                    fonts.sort_unstable_by(|a, b| {
                        (zh && !a.chinese, &a.name).cmp(&(zh && !b.chinese, &b.name))
                    });
                    fonts.dedup_by(|a, b| a.name == b.name);
                    v.plugins.form.fonts = fonts;
                    v.preferences.dirty.set(true);
                    v.plugins.form.loading = false;
                    v.plugins.form.filter();
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
    }
    pub(super) fn commit_form(
        &mut self,
        owner: &str,
        id: &str,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings_in(window) {
            if !self.set_plugin_field(owner, id, value, cx) {
                return;
            }
            self.preferences.dirty.set(true);
            self.close_form(cx);
            self.focus.focus(window, cx);
            return;
        }
        // Re-resolve the field on click: the plugin may have changed since render.
        let Some(r) = self.plugins.registry.as_ref() else {
            return;
        };
        let Some(m) = r.plugin(owner).filter(|_| self.is_plugin_enabled(r, owner)) else {
            return;
        };
        let active = self.plugins.active_track_plugin.as_deref() == Some(owner);
        let fields = if m.settings.is_empty() && active {
            &*LEGACY_STYLE
        } else {
            &m.settings
        };
        let Some(f) = fields.iter().find(|f| f.id == id && f.accepts(value)) else {
            return;
        };
        match f.binding {
            Binding::SubtitleStyle
                if active
                    && id != "assOverride"
                    && m.permissions
                        .contains(&openplayer_plugin_sdk::Permission::SubtitleStyle) =>
            {
                if let Some(change) = f.style_change(value) {
                    self.update_subtitle_style_control(Some(change), cx);
                }
            }
            Binding::Preference => {
                let mut data = stored(&self.controller, owner);
                data.insert(id.into(), value.into());
                self.controller.save_plugin_preference(
                    &format!("settings:{owner}"),
                    serde_json::to_string(&data).unwrap(),
                );
            }
            _ => return,
        }
        self.close_form(cx);
        self.focus.focus(window, cx);
    }

    pub(super) fn plugin_form(&self, m: &PluginManifest, style: bool, cx: &Context<Self>) -> Div {
        let binding = if style {
            Binding::SubtitleStyle
        } else {
            Binding::Preference
        };
        let fields = if m.settings.is_empty() && style {
            &*LEGACY_STYLE
        } else {
            &m.settings
        };
        let mut values = if style {
            let raw = serde_json::to_value(self.controller.subtitle_style()).unwrap();
            raw.as_object()
                .unwrap()
                .iter()
                .map(|(k, v)| (k.clone(), scalar(v)))
                .collect()
        } else {
            stored(&self.controller, &m.id)
        };
        let mut panel = div().flex().flex_col().gap_2();
        let native_ass = style
            && self.ui.tracks.iter().any(|track| {
                track.kind == "sub"
                    && track.selected
                    && matches!(track.codec.as_deref(), Some("ass" | "ssa"))
            });
        for f in fields.iter().filter(|f| f.binding == binding) {
            // Older packages still declare the global switch. Native libass
            // backgrounds have no separate padding or corner radius.
            if (style && f.id == "assOverride")
                || (native_ass && matches!(f.id.as_str(), "backgroundPadding" | "backgroundRadius"))
            {
                continue;
            }
            if let Some(parent) = &f.when
                && !values.get(parent).is_some_and(|s| s == "true")
            {
                continue;
            }
            let value = values
                .entry(f.id.clone())
                .or_insert_with(|| f.default.clone());
            if !style && !f.accepts(value) {
                value.clone_from(&f.default);
            }
            let field = self.form_row(&m.id, f, value, cx);
            if style && self.controller.subtitle_style().modified(&f.id) {
                let id = f.id.clone();
                let owner = m.id.clone();
                let hint = format!(
                    "{} · {}",
                    self.ui.label("common.reset"),
                    f.label
                        .for_locale(locale::resolve_language(&self.ui.language))
                );
                let reset = tooltip(
                    text_button(item_id("restore-subtitle", &id), "↺", self.palette, true)
                        .px_1()
                        .min_w(px(26.))
                        .cursor_pointer(),
                    hint,
                    self.palette,
                )
                .on_click(cx.listener(move |v, _, _, cx| {
                    if v.plugins.active_track_plugin.as_ref() != Some(&owner) {
                        return;
                    }
                    v.close_form(cx);
                    let result = v.controller.reset_subtitle_field(&id);
                    v.finish_subtitle_change(result, cx);
                }));
                panel = panel.child(
                    div()
                        .flex()
                        .items_start()
                        .gap_1()
                        .child(field.flex_1().min_w_0())
                        .child(reset),
                );
            } else {
                panel = panel.child(field);
            }
        }
        if style {
            panel = panel.child(
                text_button(
                    "reset-style",
                    self.ui.label("common.reset"),
                    self.palette,
                    false,
                )
                .cursor_pointer()
                .on_click(cx.listener(|v, _, _, cx| {
                    v.close_form(cx);
                    v.update_subtitle_style_control(None, cx);
                })),
            );
        }
        panel
    }

    pub(in crate::player) fn plugin_detail_editor(
        &self,
        owner: &str,
        id: &str,
        value: &str,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let m = self.plugins.registry.as_ref()?.plugin(owner)?;
        let f = m.settings.iter().find(|s| s.id == id)?;
        Some(self.form_row(owner, f, value, cx))
    }
    fn form_row(&self, owner: &str, f: &Setting, value: &str, cx: &Context<Self>) -> Div {
        let p = self.palette;
        let language = locale::resolve_language(&self.ui.language);
        let label = f.label.for_locale(language).to_string();
        let key = format!("{owner}:{}", f.id);
        let info = self
            .plugins
            .registry
            .as_ref()
            .and_then(|r| r.plugin(owner))
            .and_then(|m| m.settings_ui.as_ref())
            .and_then(|s| s.field(&f.id));
        let skin = Skin::from_field(info);
        let action = |tag: &str, title: String, next: String, selected: bool| {
            let owner = owner.to_owned();
            let id = f.id.clone();
            text_button(item_id(&key, tag), title, p, selected)
                .cursor_pointer()
                .on_click(cx.listener(move |v, _, window, cx| {
                    v.commit_form(&owner, &id, &next, window, cx)
                }))
        };
        let mut root = div().flex().flex_col().gap_1();
        let row = div().flex().items_center().gap_1().justify_between();
        let heading = div()
            .id(item_id("form-title", &key))
            .flex_1()
            .min_w_0()
            .text_size(px(13.))
            .child(label.clone())
            .when_some(info.and_then(|s| s.help.as_ref()), |d, h| {
                crate::player::widgets::tooltip(d, h.for_locale(language).to_owned(), p)
            });
        match &f.widget {
            Widget::Font => {
                let owner = owner.to_owned();
                let id = f.id.clone();
                let picker = self
                    .plugins
                    .form
                    .picker
                    .as_ref()
                    .filter(|v| v.search.key == key);
                let open = picker.is_some();
                let selected = self
                    .plugins
                    .form
                    .fonts
                    .iter()
                    .find(|f| f.name == value)
                    .map_or(value, |f| f.label(matches!(language, "zh-CN" | "zh-Hant")));
                let trigger = button_feedback(
                    div()
                        .id(item_id(&key, "family"))
                        .flex()
                        .items_center()
                        .gap_2()
                        .w(px(186.))
                        .min_w_0()
                        .h(px(32.))
                        .px_2()
                        .rounded(px(9.))
                        .border_1()
                        .border_color(if open { p.accent } else { p.line })
                        .bg(p.control)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_family(value.to_owned())
                                .text_size(px(13.))
                                .child(selected.to_owned()),
                        )
                        .child(icon("chevronDown", p.accent, 14.)),
                    p,
                )
                .cursor_pointer()
                .on_click(
                    cx.listener(move |v, _, w, cx| v.toggle_system_fonts(&owner, &id, w, cx)),
                );
                root = root.child(row.child(heading).child(trigger));
                if let Some(picker) = picker {
                    root = root.child(self.font_picker(&key, value, picker, cx));
                }
                return root;
            }
            Widget::Toggle => {
                let owner = owner.to_owned();
                let id = f.id.clone();
                return root.child(
                    row.child(heading).child(
                        Toggle::new(
                            item_id(&key, "toggle"),
                            label,
                            value == "true",
                            p,
                            cx,
                            move |v, next, w, cx| {
                                v.commit_form(&owner, &id, &next.to_string(), w, cx);
                            },
                        )
                        .skin(skin),
                    ),
                );
            }
            Widget::Choices { items } => {
                let owner = owner.to_owned();
                let id = f.id.clone();
                let values: Vec<_> = items.iter().map(|item| item.value.clone()).collect();
                let current = values.iter().position(|v| v == value).unwrap_or_default();
                let options = items
                    .iter()
                    .map(|item| {
                        Choice::new(item.label.for_locale(language).to_owned()).annotated(
                            info,
                            &item.value,
                            language,
                        )
                    })
                    .collect();
                return root.child(
                    row.child(heading).child(
                        ChoiceMenu::new(
                            item_id(&key, "choices"),
                            label,
                            options,
                            current,
                            (&self.ui, p),
                            cx,
                            move |v, index, w, cx| {
                                if let Some(next) = values.get(index) {
                                    v.commit_form(&owner, &id, next, w, cx);
                                }
                            },
                        )
                        .skin(skin),
                    ),
                );
            }
            _ => {}
        }
        let id = f.id.clone();
        let editing = self.plugins.form.draft.as_ref().filter(|d| d.key == key);
        let display = if let Widget::Decimal { unit, .. } = &f.widget {
            let n = value.parse::<f64>().unwrap_or_default();
            format!(
                "{}{unit}",
                format!("{n:.2}")
                    .trim_end_matches('0')
                    .trim_end_matches('.')
            )
        } else {
            value.to_owned()
        };
        let input = if let Some(draft) = editing {
            let owner = owner.to_owned();
            let widget = f.widget.clone();
            let field = draft.field.clone();
            let valid = f.accepts(&normalized(field.read(cx).text(), &widget));
            let apply = move |v: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                let Some(raw) = field.read(cx).unmarked_text() else {
                    return;
                };
                v.commit_form(&owner, &id, &normalized(raw, &widget), window, cx);
            };
            let click = apply.clone();
            div()
                .flex()
                .items_center()
                .h(px(30.))
                .w(px(120.))
                .rounded(px(8.))
                .border_1()
                .border_color(if valid { p.accent } else { p.danger })
                .on_key_down(cx.listener(move |v, e: &KeyDownEvent, window, cx| {
                    match e.keystroke.key.as_str() {
                        "enter" => apply(v, window, cx),
                        "escape" => {
                            v.close_form(cx);
                            v.focus.focus(window, cx);
                        }
                        _ => return,
                    }
                    cx.stop_propagation();
                }))
                .child(input_field(&draft.field, None, p, cx))
                .child(
                    text_button(item_id(&key, "apply"), "✓", p, false)
                        .w(px(24.))
                        .px_0()
                        .cursor_pointer()
                        .on_click(cx.listener(move |v, _, w, cx| click(v, w, cx))),
                )
        } else {
            let initial = value.to_owned();
            let key = key.clone();
            div().child(
                tooltip(
                    text_button(item_id(&key, "value"), display, p, false)
                        .w(px(if matches!(f.widget, Widget::Font) {
                            135.
                        } else {
                            88.
                        }))
                        .px_1()
                        .overflow_hidden(),
                    self.ui.label("plugins.subtitleTypeValue"),
                    p,
                )
                .cursor_pointer()
                .on_click(cx.listener(move |v, _, window, cx| {
                    let field = AddressInput::inline(initial.clone(), cx);
                    field.update(cx, |input, cx| input.focus(window, cx));
                    v.preferences.dirty.set(true);
                    v.plugins.form.draft = Some(Draft {
                        key: key.clone(),
                        field,
                    });
                    cx.notify();
                })),
            )
        };
        match &f.widget {
            Widget::Decimal { min, max, step, .. } => {
                let n = value.parse::<f64>().unwrap_or_default();
                let (min, max, step) = (*min, *max, *step);
                let adjust = |glyph: &'static str, sign: f64| {
                    let owner = owner.to_owned();
                    let id = f.id.clone();
                    text_button(item_id(&key, glyph), glyph, p, false)
                        .w(px(28.))
                        .px_0()
                        .cursor_pointer()
                        .on_click(cx.listener(move |v, e: &ClickEvent, w, cx| {
                            let next = n + step * sign * if e.modifiers().shift { 5. } else { 1. };
                            let next = ((next * 100.).round() / 100.).clamp(min, max);
                            v.commit_form(&owner, &id, &next.to_string(), w, cx);
                        }))
                };
                root.child(
                    row.child(heading)
                        .child(adjust("−", -1.))
                        .child(input)
                        .child(adjust("+", 1.)),
                )
            }
            Widget::Color { presets } => {
                root = root.child(row.child(heading).child(input));
                root.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .children(presets.iter().map(|hex| {
                            let fill = u32::from_str_radix(&hex[1..], 16).unwrap_or_default();
                            tooltip(
                                action(
                                    hex,
                                    String::new(),
                                    hex.clone(),
                                    hex.eq_ignore_ascii_case(value),
                                )
                                .size(px(29.))
                                .px_0()
                                .child(div().size(px(14.)).rounded_full().bg(rgb(fill))),
                                hex.clone(),
                                p,
                            )
                        })),
                )
            }
            _ => unreachable!(),
        }
    }

    fn font_picker(&self, key: &str, value: &str, picker: &Picker, cx: &Context<Self>) -> Div {
        let p = self.palette;
        let id = key.to_owned();
        let search = super::super::search_box::picker_search(
            &picker.search.field,
            self.ui.label("plugins.fontSearch"),
            p,
            cx,
        )
        .on_key_down(cx.listener(move |v, event: &KeyDownEvent, w, cx| {
            match event.keystroke.key.as_str() {
                "escape" => {
                    v.close_form(cx);
                    v.focus.focus(w, cx);
                }
                "enter" => {
                    if let Some(f) = &v.plugins.form.picker
                        && let Some(input) = f.search.field.read(cx).unmarked_text()
                        && let Some((owner, key)) = id.split_once(':')
                    {
                        let choice = f
                            .matches
                            .first()
                            .map(|&i| v.plugins.form.fonts[i].name.clone())
                            .unwrap_or_else(|| input.trim().to_owned());
                        if !choice.is_empty() {
                            v.commit_form(owner, key, &choice, w, cx);
                        }
                    }
                }
                _ => return,
            }
            cx.stop_propagation();
        }));
        let list = div()
            .flex()
            .flex_col()
            .gap_1()
            .p_1()
            .rounded(px(10.))
            .bg(p.strong)
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(search);
        if picker.matches.is_empty() {
            return list.child(div().p_2().text_color(p.muted).text_size(px(12.)).child(
                self.ui.label(if self.plugins.form.loading {
                    "plugins.working"
                } else {
                    "plugins.noFonts"
                }),
            ));
        }
        let zh = matches!(
            locale::resolve_language(&self.ui.language),
            "zh-CN" | "zh-Hant"
        );
        list.child({
            let key = key.to_owned();
            let current = value.to_owned();
            gpui::uniform_list(
                item_id("font-list", &key),
                picker.matches.len().div_ceil(3),
                cx.processor(move |view, range: std::ops::Range<usize>, _, cx| {
                    let p = view.palette;
                    let fonts = &view.plugins.form.fonts;
                    let Some(picker) = view.plugins.form.picker.as_ref() else {
                        return vec![];
                    };
                    range
                        .map(|row| {
                            let mut line = div().flex().gap_1().w_full().h(px(75.)).pb_1();
                            for col in 0..3 {
                                let Some(family) = picker
                                    .matches
                                    .get(row * 3 + col)
                                    .and_then(|i| fonts.get(*i))
                                else {
                                    line = line.child(div().flex_1());
                                    continue;
                                };
                                let name = &family.name;
                                let active = name == &current;
                                let tile = button_feedback(
                                    div()
                                        .id(item_id(&key, name))
                                        .flex_1()
                                        .min_w_0()
                                        .h_full()
                                        .rounded(px(11.))
                                        .border_1()
                                        .border_color(if active { p.accent } else { p.line })
                                        .bg(if active { p.accent_soft } else { p.control })
                                        .flex()
                                        .flex_col()
                                        .justify_center()
                                        .items_center()
                                        .overflow_hidden()
                                        .gap_1()
                                        .px_1()
                                        .child(
                                            div()
                                                .text_size(px(19.))
                                                .line_height(px(26.))
                                                .font_family(name.clone())
                                                .child(if family.chinese {
                                                    "Aa 字幕"
                                                } else {
                                                    "Aa 123"
                                                }),
                                        )
                                        .child(
                                            div()
                                                .max_w_full()
                                                .truncate()
                                                .text_size(px(11.))
                                                .text_color(if active { p.accent } else { p.muted })
                                                .child(family.label(zh).to_owned()),
                                        ),
                                    p,
                                );
                                let name = name.clone();
                                let field = key.clone();
                                line = line.child(
                                    tooltip(tile, name.clone(), p).cursor_pointer().on_click(
                                        cx.listener(move |v, _, w, cx| {
                                            if let Some((owner, id)) = field.split_once(':') {
                                                v.commit_form(owner, id, &name, w, cx);
                                            }
                                        }),
                                    ),
                                );
                            }
                            line
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&picker.scroll)
            .w_full()
            .h(px(160.))
            .flex_none()
        })
    }
}

#[cfg(all(test, windows))]
pub(super) async fn probe_picker(
    window: gpui::WindowHandle<PlayerView>,
    cx: &mut gpui::AsyncApp,
) -> anyhow::Result<()> {
    use anyhow::ensure;
    use gpui::InputEvent;
    use std::time::{Duration, Instant};
    let delay = |cx: &gpui::AsyncApp| cx.background_executor().timer(Duration::from_millis(100));
    let now = Instant::now();
    let handle = loop {
        let handle = window
            .update(cx, |v, _, _| {
                v.plugins
                    .form
                    .picker
                    .as_ref()
                    .map(|p| p.scroll.0.borrow().base_handle.clone())
            })?
            .ok_or_else(|| anyhow::anyhow!("Font picker closed"))?;
        if handle.bounds().size.height > px(0.) && handle.max_offset().y > px(0.) {
            break handle;
        }
        ensure!(
            now.elapsed() < Duration::from_secs(5),
            "Font list unavailable {:?} {:?}",
            handle.bounds(),
            handle.max_offset()
        );
        delay(cx).await;
    };
    let before = handle.bounds();
    let any: gpui::AnyWindowHandle = window.into();
    any.update(cx, |_, w, cx| {
        w.dispatch_event(
            gpui::ScrollEvent {
                position: before.center(),
                delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-80.))),
                ..Default::default()
            }
            .to_platform_input(),
            cx,
        );
    })?;
    delay(cx).await;
    ensure!(
        handle.offset().y < px(0.) && handle.bounds().origin.y == before.origin.y,
        "Scroll failed {:?} {:?} {:?}",
        handle.offset(),
        before,
        handle.bounds()
    );
    let (has_yahei, field) = window.update(cx, |v, _, _| {
        let editor = &v.plugins.form;
        let query = editor.fonts.iter().any(|f| f.search.contains("微软雅黑"));
        (query, editor.picker.as_ref().unwrap().search.field.clone())
    })?;
    for (query, name) in [("arial", "arial"), ("wryh", "微软雅黑")] {
        if query == "wryh" && !has_yahei {
            continue;
        }
        super::super::quick_open::address::type_query(window, cx, field.clone(), query).await?;
        window.update(cx, |v, _, _| -> anyhow::Result<()> {
            let editor = &v.plugins.form;
            let filtered = &editor.picker.as_ref().unwrap().matches;
            ensure!(
                filtered.len() < editor.fonts.len()
                    && filtered.iter().any(|i| {
                        let font = &editor.fonts[*i];
                        font.search.to_ascii_lowercase().contains(name)
                            && (query != "wryh" || font.chinese)
                    }),
                "Search failed for {query}"
            );
            eprintln!(
                "CADENCE font_picker scroll=true search={query} matches={}",
                filtered.len()
            );
            Ok(())
        })??;
    }
    Ok(())
}
