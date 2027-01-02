#[cfg(all(windows, test))]
pub(super) mod probe;

use super::{
    PlayerView, UiState,
    quick_open::address::{AddressInput, input_field},
};
use crate::player::controller::valid_accent;
use gpui::{Context, Entity, KeyDownEvent, Window, div, prelude::*, px};
use serde_json::{Value, json};
use std::ops::Range;

#[derive(Clone, Copy)]
pub(in crate::player) enum EditTarget {
    Stream,
    Accent,
}

pub(super) struct PlayerFields {
    stream: Entity<AddressInput>,
    accent: Entity<AddressInput>,
    focus_stream: bool,
}

impl PlayerFields {
    pub(super) fn new(ui: &UiState, cx: &mut Context<PlayerView>) -> Self {
        Self {
            stream: AddressInput::inline(String::new(), cx),
            accent: AddressInput::inline(ui.accent_override.clone().unwrap_or_default(), cx),
            focus_stream: ui.stream.is_some(),
        }
    }
}

impl PlayerView {
    pub(super) fn sync_fields(&mut self, state: &UiState, cx: &mut Context<Self>) {
        if self.ui.settings != state.settings
            || self.ui.seek_steps != state.seek_steps
            || self.ui.wheel_sensitivity != state.wheel_sensitivity
            || self.ui.filename_size != state.filename_size
            || self.ui.show_filename != state.show_filename
        {
            self.preferences.number = Default::default();
        }
        if self.ui.stream.is_some() != state.stream.is_some() {
            self.fields.focus_stream = state.stream.is_some();
            if state.stream.is_none() {
                // A URL may contain credentials. Do not retain it after closing.
                self.fields.stream = AddressInput::inline(String::new(), cx);
                self.restore_quick_focus = true;
            }
        }
        if self.ui.settings != state.settings || self.ui.accent_override != state.accent_override {
            self.fields.accent =
                AddressInput::inline(state.accent_override.clone().unwrap_or_default(), cx);
            if self.ui.settings != state.settings {
                self.restore_quick_focus = true;
            }
        }
    }

    pub(super) fn focus_pending_stream(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.fields.focus_stream) {
            self.fields
                .stream
                .update(cx, |input, cx| input.focus(window, cx));
        }
    }

    pub(in crate::player) fn invalid_accent(&self, cx: &Context<Self>) -> bool {
        self.fields
            .accent
            .read(cx)
            .unmarked_text()
            .is_some_and(|v| !v.is_empty() && valid_accent(v).is_none())
    }

    pub(in crate::player) fn player_field(
        &self,
        target: EditTarget,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let (id, input, placeholder, invalid) = match target {
            EditTarget::Stream => (
                "stream-url",
                &self.fields.stream,
                "streamDialog.urlLabel",
                false,
            ),
            EditTarget::Accent => (
                "accent-text",
                &self.fields.accent,
                "settings.appearance.freePick",
                self.invalid_accent(cx),
            ),
        };
        let p = self.palette;
        let focused = input.read(cx).is_focused(window);
        div()
            .id(id)
            .flex()
            .min_w_0()
            .when(matches!(target, EditTarget::Accent), |el| el.flex_1())
            .when(matches!(target, EditTarget::Stream), |el| {
                el.w_full().flex_none()
            })
            .h(px(34.))
            .bg(p.input)
            .border_1()
            .border_color(if invalid {
                p.danger
            } else if focused {
                p.accent
            } else {
                p.line
            })
            .rounded_md()
            .hover(move |s| s.border_color(p.focus))
            .child(input_field(input, Some(self.ui.label(placeholder)), p, cx))
    }

    pub(in crate::player) fn commit_field(
        &mut self,
        target: EditTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match target {
            EditTarget::Stream => {
                let Some(text) = self.fields.stream.read(cx).unmarked_text() else {
                    return;
                };
                self.send("submitStream", json!(text), cx);
                if self.ui.stream.is_some() {
                    self.fields.stream.update(cx, |input, cx| {
                        input.select(stream_error_selection(input.text()), window, cx);
                    });
                }
            }
            EditTarget::Accent => {
                let Some(text) = self.fields.accent.read(cx).unmarked_text() else {
                    return;
                };
                if let Some(color) = valid_accent(text) {
                    self.send("accent", json!(color), cx);
                    self.focus.focus(window, cx);
                } else {
                    self.fields
                        .accent
                        .update(cx, |input, cx| input.focus(window, cx));
                }
            }
        }
    }

    pub(super) fn player_field_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = event.keystroke.key.as_str();
        if self.ui.stream.is_some() && !self.settings_in(window) {
            match key {
                "escape" => self.send("closeNetworkStream", Value::Null, cx),
                "enter" if !event.is_held => self.commit_field(EditTarget::Stream, window, cx),
                "tab" => self
                    .fields
                    .stream
                    .update(cx, |input, cx| input.focus(window, cx)),
                _ => return key == "enter",
            }
            return true;
        }
        if !self.settings_in(window) || !self.fields.accent.read(cx).is_focused(window) {
            return false;
        }
        match key {
            "escape" => {
                self.fields.accent =
                    AddressInput::inline(self.ui.accent_override.clone().unwrap_or_default(), cx);
                self.focus.focus(window, cx);
                cx.notify();
            }
            "enter" if !event.is_held => self.commit_field(EditTarget::Accent, window, cx),
            _ => return key == "enter",
        }
        true
    }
}

// Select the part the user can correct, without echoing the URL in a notice.
fn stream_error_selection(text: &str) -> Range<usize> {
    let value = text.trim();
    let offset = text.len() - text.trim_start().len();
    if let Some((at, ch)) = value.char_indices().find(|(_, c)| c.is_whitespace()) {
        return offset + at..offset + at + ch.len_utf8();
    }
    if let Some((scheme, rest)) = value.split_once("://") {
        if rest.trim_matches('/').is_empty() {
            return offset + value.len()..offset + value.len();
        }
        if crate::playback_store::network_stream(value).is_err() {
            return offset..offset + scheme.len();
        }
    }
    offset..offset + value.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_stream_highlights_only_the_editable_fault() {
        for (text, part) in [
            ("  xxx://host?token=private", "xxx"),
            ("https://目录/一 二", " "),
            ("rtsp://", ""),
            ("地址", "地址"),
        ] {
            assert_eq!(&text[stream_error_selection(text)], part);
        }
    }
}
