use super::{
    entries::{Entry, Kind, Target},
    *,
};
use crate::player::player_view::controls::{Choice, ChoiceMenu, Skin, Toggle};
use crate::player::player_view::controls::{NumberControl, Scale};
use gpui::{AnyElement, KeyDownEvent};

fn reset_button(button: Stateful<Div>, always: bool, p: Palette) -> Stateful<Div> {
    button
        .tab_stop(true)
        .when(!always, |b| {
            b.opacity(0.).group_hover("setting-row", |s| s.opacity(1.))
        })
        .focus_visible(move |s| s.opacity(1.).border_color(p.focus).bg(p.accent_soft))
}

impl PlayerView {
    pub(in crate::player) fn group_heading(
        &self,
        glyph: &'static str,
        title: impl IntoElement,
    ) -> Div {
        self.settings_heading(glyph, title, false)
    }

    pub(super) fn settings_heading(
        &self,
        glyph: impl Into<SharedString>,
        title: impl IntoElement,
        plugin: bool,
    ) -> Div {
        let p = self.palette;
        div()
            .flex()
            .items_center()
            .gap_2()
            .min_h(px(35.))
            .mb_1()
            .child(icon(glyph, p.accent, 17.))
            .child(
                div()
                    .min_w_0()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(14.))
                    .child(title),
            )
            .when(plugin, |d| {
                d.child(
                    div()
                        .px_1()
                        .text_size(px(11.))
                        .line_height(px(18.))
                        .rounded(px(5.))
                        .bg(p.control)
                        .text_color(p.muted)
                        .child(self.ui.label("settings.nav.plugins")),
                )
            })
    }
    pub(super) fn reset_icon(&self, entry: &Entry, cx: &Context<Self>) -> Option<Stateful<Div>> {
        if !entry.modified {
            return None;
        }
        let p = self.palette;
        let target = entry.target.clone();
        let label = self.ui.label("common.restoreDefaults");
        let button = tooltip(
            icon_button(item_id("restore", &entry.key), "undo", p, false)
                .aria_label(format!("{} · {}", label, entry.title))
                .size(px(27.)),
            label,
            p,
        );
        let key_target = target.clone();
        Some(
            reset_button(button, self.preferences.modified, p)
                .on_key_down(cx.listener(move |v, e: &KeyDownEvent, window, cx| {
                    if matches!(e.keystroke.key.as_str(), "space" | "enter") {
                        cx.stop_propagation();
                        v.restore_one(&key_target, window, cx);
                    }
                }))
                .on_click(cx.listener(move |v, _, window, cx| v.restore_one(&target, window, cx))),
        )
    }
    fn entry_control(&self, r: &Entry, narrow: bool, cx: &Context<Self>) -> AnyElement {
        let p = self.palette;
        let target = r.target.clone();
        let id = item_id("preference", &r.key);
        let skin = Skin::from_field(r.skin.as_ref());
        match &r.kind {
            Kind::Switch => Toggle::new(
                id,
                r.title.clone(),
                r.current == true,
                p,
                cx,
                move |v, value, window, cx| {
                    v.set_entry(&target, json!(value), window, cx);
                },
            )
            .skin(skin)
            .into_any_element(),
            Kind::Options(items) => {
                let index = items
                    .iter()
                    .position(|item| item.value == r.current)
                    .unwrap_or_default();
                let values = items
                    .iter()
                    .map(|item| item.value.clone())
                    .collect::<Vec<_>>();
                let choices = items
                    .iter()
                    .map(|item| {
                        let mut choice = Choice::new(item.label.clone());
                        if let Some(name) = item.icon {
                            choice = choice.icon(name);
                        }
                        if let Some(text) = &item.detail {
                            choice = choice.description(text.clone());
                        }
                        choice.annotated(
                            r.skin.as_ref(),
                            item.value.as_str().unwrap_or_default(),
                            super::super::locale::resolve_language(&self.ui.language),
                        )
                    })
                    .collect();
                ChoiceMenu::new(
                    id,
                    r.title.clone(),
                    choices,
                    index,
                    (&self.ui, p),
                    cx,
                    move |v, index, window, cx| {
                        if let Some(value) = values.get(index) {
                            v.set_entry(&target, value.clone(), window, cx);
                        }
                    },
                )
                .width(if narrow { 168. } else { 196. })
                .skin(skin)
                .into_any_element()
            }
            Kind::Seek(i) => {
                let tier = *i;
                let key = crate::player::ui_state::SEEK_KEYS[*i];
                let step = self.ui.seek_steps[*i];
                let unit = ChoiceMenu::new(
                    id,
                    r.title.clone(),
                    vec![
                        Choice::new(self.ui.label("settings.playback.seconds")),
                        Choice::new(self.ui.label("iconNames.frames")),
                    ],
                    usize::from(step.by_frames),
                    (&self.ui, p),
                    cx,
                    move |v, index, window, cx| {
                        let mut next = v.ui.seek_steps[tier];
                        next.by_frames = index == 1;
                        v.set_entry(&target, json!(next), window, cx);
                    },
                )
                .width(if narrow { 82. } else { 106. });
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .w(px(if narrow { 202. } else { 328. }))
                    .max_w_full()
                    .child(
                        NumberControl::new(
                            item_id("step", key),
                            r.title.clone(),
                            step.amount().into(),
                            Scale::new(1, step.max_amount().into(), 1).quadratic(),
                        )
                        .track(!narrow)
                        .render(
                            &self.preferences.number,
                            p,
                            cx,
                            |v| Some(&mut v.preferences.number),
                            move |v, n, cx| v.send(key, json!(step.with_amount(n as u16)), cx),
                        ),
                    )
                    .child(unit)
                    .into_any_element()
            }
            Kind::Integer(range) => {
                let Target::Native(name) = target else {
                    return div().into_any_element();
                };
                let current = r.current.as_i64().unwrap_or(i64::from(range.default)) as i32;
                div()
                    .flex()
                    .items_center()
                    .w(px(if narrow { 200. } else { 328. }))
                    .max_w_full()
                    .child(
                        NumberControl::new(
                            id,
                            r.title.clone(),
                            current,
                            Scale::new(range.min.into(), range.max.into(), 1)
                                .mark(range.default.into(), range.step / 2),
                        )
                        .increment(range.step)
                        .suffix(range.suffix)
                        .render(
                            &self.preferences.number,
                            p,
                            cx,
                            |v| Some(&mut v.preferences.number),
                            move |v, n, cx| v.send(name, json!(n), cx),
                        ),
                    )
                    .into_any_element()
            }
            Kind::Slider { name, min, max } => {
                let name = *name;
                let (min, max) = (*min, *max);
                let current = match name {
                    "titlebarOpacity" => p.titlebar.a as f64,
                    "transportOpacity" => p.transport.a as f64,
                    "panelOpacity" => p.playback_panel.a as f64,
                    _ => r.current.as_f64().unwrap_or_default(),
                }
                .clamp(min, max);
                let range = max - min;
                let level = current - min;
                let label = if max == 1. {
                    format!("{:.0}%", current * 100.)
                } else {
                    format!("{current:.0}")
                };
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .max_w_full()
                    .min_w(px(96.))
                    .w(px(if narrow { 153. } else { 236. }))
                    .child(
                        slider(name, level, range, p, cx)
                            .tab_stop(true)
                            .aria_label(r.title.clone())
                            .focus_visible(move |s| s.bg(p.accent_muted).rounded(px(8.)))
                            .on_key_down(cx.listener(move |v, event: &KeyDownEvent, _, cx| {
                                let step = if max == 1. { 0.01 } else { 1. };
                                let next = match event.keystroke.key.as_str() {
                                    "left" | "down" => level - step,
                                    "right" | "up" => level + step,
                                    "home" => 0.,
                                    "end" => range,
                                    _ => return,
                                };
                                cx.stop_propagation();
                                v.send(name, json!(next.clamp(0., range)), cx);
                            })),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_right()
                            .w(px(40.))
                            .text_size(px(12.))
                            .text_color(p.muted)
                            .child(label),
                    )
                    .into_any_element()
            }
            Kind::Shortcut => {
                let Target::Shortcut(action) = target else {
                    return div().into_any_element();
                };
                let recording = self.ui.recording_shortcut.as_ref() == Some(&action);
                let label = if recording {
                    self.ui.label("common.inputting")
                } else {
                    r.display(&r.current, &self.ui)
                };
                let button = text_button(id, label, p, recording)
                    .tab_stop(true)
                    .max_w(px(if narrow { 130. } else { 200. }));
                command(
                    tooltip(
                        button,
                        self.ui.label(if recording {
                            "common.cancel"
                        } else {
                            "settings.shortcuts.change"
                        }),
                        p,
                    ),
                    "recordShortcut",
                    if recording {
                        Value::Null
                    } else {
                        json!(action)
                    },
                    true,
                    cx,
                )
                .into_any_element()
            }
            Kind::Detail => {
                let label = if matches!(r.target, Target::Layout(_)) {
                    self.ui.label("layout.customize")
                } else {
                    r.display(&r.current, &self.ui)
                };
                let section = r.section.id();
                let key = r.key.clone();
                text_button_content(
                    id,
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .max_w(px(if narrow { 105. } else { 154. }))
                                .truncate()
                                .child(label),
                        )
                        .child(icon("chevronRight", p.muted, 14.)),
                    p,
                    false,
                )
                .tab_stop(true)
                .cursor_pointer()
                .on_click(
                    cx.listener(move |v, _, window, cx| v.visit_setting(section, &key, window, cx)),
                )
                .into_any_element()
            }
        }
    }

    pub(super) fn preference_row(
        &self,
        r: &Entry,
        narrow: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let filter = self.preferences.modified;
        let reset = self.reset_icon(r, cx);
        let dot = r.modified && !filter;
        let jump = self.search_anchor(&r.key);
        let compact = Skin::from_field(r.skin.as_ref()).compact();
        let outer = div()
            .id(item_id("pref-row", &r.key))
            .group("setting-row")
            .anchor_scroll(jump.clone())
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .py_2()
            .min_h(px(if compact {
                40.
            } else if filter {
                58.
            } else {
                51.
            }))
            .border_b_1()
            .border_color(p.line)
            .when(jump.is_some(), |d| d.bg(p.accent_muted).rounded(px(8.)));
        let default_hint = || {
            div()
                .text_color(p.muted)
                .text_size(px(12.))
                .line_height(px(17.))
                .child(format!(
                    "{} · {}",
                    self.ui.label("preferences.default"),
                    r.display(&r.default, &self.ui)
                ))
        };
        if let Target::Plugin(owner, id, _) = &r.target
            && matches!(r.kind, Kind::Detail)
            && let Some(editor) =
                self.plugin_detail_editor(owner, id, r.current.as_str().unwrap_or_default(), cx)
        {
            return outer
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .child(editor)
                        .when(filter, |d| d.child(default_hint())),
                )
                .children(reset);
        }
        let label = div()
            .id(item_id("setting-label", &r.key))
            .flex()
            .flex_col()
            .gap_1()
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().min_w_0().text_size(px(14.)).child(r.title.clone()))
                    .when(dot, |d| {
                        d.child(div().flex_none().size(px(5.)).rounded_full().bg(p.accent))
                    }),
            )
            .when(r.target == Target::Native("browserAppend"), |d| {
                d.child(
                    div()
                        .text_color(p.muted)
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .child(self.ui.label("settings.toolbar.browserAppendDescription")),
                )
            })
            .when(filter, |d| d.child(default_hint()));
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        let label = label.when(r.target == Target::MediaAccess, |d| {
            d.when_some(self.controller.media_access.status(), |d, key| {
                d.child(
                    div()
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .text_color(p.warning)
                        .child(self.ui.label(key)),
                )
            })
        });
        outer
            .when_some(
                r.help
                    .clone()
                    .filter(|_| r.target != Target::Native("browserAppend")),
                |el, text| tooltip(el, text, p),
            )
            .child(label)
            .children(reset)
            .child(self.entry_control(r, narrow, cx))
    }

    pub(super) fn entries_for<'a>(
        &self,
        entries: impl IntoIterator<Item = &'a Entry>,
        narrow: bool,
        cx: &Context<Self>,
    ) -> Div {
        let mut list = div().flex().flex_col().w_full();
        let mut last = None;
        for r in entries {
            let group = (
                r.section,
                match &r.target {
                    Target::Plugin(owner, ..) => Some(owner),
                    _ => None,
                },
                matches!(
                    r.target,
                    Target::Mouse(_) | Target::Native("wheelSensitivity")
                ),
                matches!(r.target, Target::Native("incognito")),
                r.key == "settings.access.mode",
                matches!(r.target, Target::Native("browserAppend")),
            );
            if last != Some(group) {
                let (glyph, name) = if let Some(owner) = &r.owner {
                    (
                        r.glyph.clone().unwrap_or_else(|| "plugin".into()),
                        owner.clone().into(),
                    )
                } else if group.5 {
                    (
                        "folder".into(),
                        self.ui.label("settings.toolbar.browserTitle"),
                    )
                } else if group.2 {
                    ("keyboard".into(), self.ui.label("settings.shortcuts.mouse"))
                } else if group.3 {
                    ("schedule".into(), self.ui.label("preferences.history"))
                } else if group.4 {
                    ("info".into(), self.ui.label("settings.access.group"))
                } else if r.section == Section::Playback {
                    ("tracks".into(), self.ui.label("preferences.controls"))
                } else {
                    let glyph = Section::ALL
                        .iter()
                        .find(|(s, ..)| s == &r.section)
                        .map_or("settings", |row| row.1);
                    (
                        glyph.into(),
                        self.ui.label(&format!("settings.nav.{}", r.section.id())),
                    )
                };
                list = list.child(
                    self.settings_heading(glyph, name, r.owner.is_some())
                        .when(last.is_some(), |d| d.mt_5()),
                );
                last = Some(group);
            }
            list = list.child(self.preference_row(r, narrow, cx));
        }
        list
    }
    pub(super) fn visit_setting(
        &mut self,
        section: &'static str,
        target: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.preferences.modified = false;
        if target == "settings.appearance.freePick" {
            self.accent_expanded = true;
        }
        self.send("settingsSection", json!(section), cx);
        if section == "plugins" {
            self.go_to_plugin_tab(
                match target {
                    "center.discover" => 1,
                    "center.updates" => 2,
                    _ => 0,
                },
                cx,
            );
            if let Some(id) = target.strip_prefix("installed:") {
                self.reveal_plugin(id, cx);
            } else {
                return;
            }
        }
        let handle = gpui::ScrollHandle::new();
        let anchor = gpui::ScrollAnchor::for_handle(handle.clone());
        self.search_jump = Some(SearchJump {
            handle,
            anchor: anchor.clone(),
            key: target.to_owned(),
        });
        window.on_next_frame(move |window, cx| anchor.scroll_to(window, cx));
        self.preferences.dirty.set(true);
        cx.notify();
    }
    pub(super) fn restore_notice(&self, cx: &Context<Self>) -> Option<Div> {
        let p = self.palette;
        let content = div()
            .flex()
            .items_center()
            .gap_2()
            .px_4()
            .py_2()
            .text_size(px(13.))
            .flex_none()
            .bg(p.control)
            .border_t_1()
            .border_color(p.line);
        if let Some(chord) = self.preferences.conflict.as_ref() {
            return Some(
                content
                    .child(
                        div()
                            .flex_1()
                            .child(format!("{chord} · {}", self.ui.label("preferences.inUse"))),
                    )
                    .child(
                        icon_button("conflict-close", "close", p, false).on_click(cx.listener(
                            |v, _, _, cx| {
                                v.preferences.conflict = None;
                                v.preferences.dirty.set(true);
                                cx.notify();
                            },
                        )),
                    ),
            );
        }
        let undo = self.preferences.undo.as_ref()?;
        Some(
            content
                .child(icon("check", p.accent, 16.))
                .child(div().flex_1().min_w_0().truncate().child(format!(
                    "{} · {}",
                    undo.title,
                    self.ui.label("preferences.restored")
                )))
                .child(
                    text_button("undo-setting", self.ui.label("preferences.undo"), p, true)
                        .tab_stop(true)
                        .cursor_pointer()
                        .on_click(cx.listener(|v, _, window, cx| v.undo_restore(window, cx))),
                ),
        )
    }
}
