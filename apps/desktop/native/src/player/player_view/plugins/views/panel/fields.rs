use super::*;
use crate::player::{theme::Palette, widgets::status_line};
use openplayer_plugin_sdk::{RangeError, ViewAction};

pub(super) fn tabs(component: &Component, legacy_library: bool) -> Vec<(&str, &str, Option<&str>)> {
    match component {
        Component::IconTabs { items, .. } => items
            .iter()
            .map(|item| {
                (
                    item.id.as_str(),
                    item.label.as_str(),
                    Some(item.icon.as_str()),
                )
            })
            .collect(),
        Component::Tabs { items, .. } => items
            .iter()
            .map(|(id, title)| {
                let icon = legacy_library.then_some(match id.as_str() {
                    "home" => "home",
                    "browse" => "frames",
                    "collections" => "bookmark",
                    "sources" => "drive",
                    "settings" => "settings",
                    _ => "plugin",
                });
                (id.as_str(), title.as_str(), icon)
            })
            .collect(),
        _ => vec![],
    }
}

pub(super) struct FormView<'a, 'cx> {
    pub(super) view: &'a Session,
    pub(super) ui: &'a UiState,
    pub(super) palette: Palette,
    pub(super) cx: &'a Context<'cx, PlayerView>,
}
impl FormView<'_, '_> {
    fn busy(&self) -> bool {
        self.view.working || self.view.job.is_some()
    }

    pub(super) fn field(
        &self,
        component: &Component,
        window: &Window,
    ) -> Option<gpui::Stateful<Div>> {
        let (id, label) = match component {
            Component::Search { id, label, .. }
            | Component::Input { id, label, .. }
            | Component::TextArea { id, label, .. } => (id, label),
            _ => return None,
        };
        let p = self.palette;
        let input = self.view.inputs.get(id)?;
        let state = input.read(self.cx);
        let focus = state.is_focused(window);
        let error = self
            .view
            .drafts
            .errors
            .get(id)
            .filter(|(revision, _)| *revision == state.revision());
        let multiline = matches!(component, Component::TextArea { .. });
        let mut row = div()
            .min_w_0()
            .w_full()
            .flex()
            .gap_1()
            .items_center()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .h(px(if multiline { 104. } else { 34. }))
                    .rounded(px(8.))
                    .bg(p.control)
                    .border_1()
                    .border_color(if error.is_some() {
                        p.danger
                    } else if focus {
                        p.accent
                    } else {
                        p.line
                    })
                    .child(input_field(input, None, p, self.cx)),
            );
        if let Component::Search {
            submit,
            clear,
            value,
            ..
        } = component
        {
            let action = |id: &str, symbol: &'static str, hint: &str| {
                let id = id.to_owned();
                let blocked = self.busy() || state.unmarked_text().is_none();
                tooltip(
                    icon_button_box(item_id("search-action", &id), p, symbol == "search")
                        .size(px(34.))
                        .child(icon(symbol, p.accent, 16.))
                        .when(blocked, disabled)
                        .when(!blocked, |e| {
                            e.cursor_pointer()
                                .on_click(self.cx.listener(move |v, _, _, cx| {
                                    v.guest_event(ViewEvent::Click { id: id.clone() }, cx);
                                }))
                        }),
                    self.ui.label(hint),
                    p,
                )
            };
            if let Some(clear) = clear
                && (!state.text().is_empty() || !value.is_empty())
            {
                row = row.child(action(clear, "close", "common.clear"));
            }
            row = row.child(action(submit, "search", "plugins.submitSearch"));
        }
        Some(
            div()
                .id(item_id("view-field", id))
                .flex_none()
                .min_w_0()
                .w_full()
                .flex()
                .flex_col()
                .gap_1()
                .anchor_scroll(self.view.drafts.anchors.get(id).cloned())
                .child(
                    div()
                        .text_color(if focus { p.accent } else { p.muted })
                        .text_size(px(12.))
                        .line_height(px(17.))
                        .child(label.clone()),
                )
                .child(row)
                .when_some(error, |e, (_, message)| {
                    e.child(
                        div()
                            .text_color(p.danger)
                            .text_size(px(12.))
                            .line_height(px(18.))
                            .child(message.clone()),
                    )
                }),
        )
    }

    pub(super) fn range(&self) -> Option<Div> {
        let (_, range, minimum) = self.view.range(self.cx)?;
        let detail = match range {
            Ok((start, end)) => editor::timestamp(end - start),
            Err(RangeError::Start) => self.ui.label("plugins.rangeStart").into(),
            Err(RangeError::End) => self.ui.label("plugins.rangeEnd").into(),
            Err(RangeError::Reversed) => self.ui.label("plugins.rangeOrder").into(),
            Err(RangeError::OutOfBounds) => self.ui.label("plugins.rangeLimit").into(),
            Err(RangeError::TooShort) => {
                format!("{} {} ms", self.ui.label("plugins.rangeMinimum"), minimum)
            }
        };
        Some(status_line(
            self.palette,
            self.ui.label("plugins.exportDuration"),
            detail,
            range.is_err(),
        ))
    }

    pub(super) fn actions(&self, items: &[ViewAction], short_export: bool) -> Div {
        let p = self.palette;
        let mut row = div()
            .flex_none()
            .flex()
            .flex_wrap()
            .w_full()
            .min_w_0()
            .gap_2();
        let mut footer = div().flex().flex_col().flex_none().w_full().gap_1();
        for item in items {
            let id = item.id.clone();
            let blocked = self.busy() || self.view.disabled_action(&id, self.cx);
            let title = if short_export
                && item.primary
                && let Some(options) = &self.view.export_options
            {
                format!("{} · {}", item.label, export::output_summary(options))
            } else {
                item.label.clone()
            };
            let button = text_button(item_id("view-button", &id), title, p, item.primary)
                .min_w(px(76.))
                .max_w_full()
                .min_h(px(36.))
                .overflow_hidden()
                .when(item.primary, |e| e.flex_1())
                .when(blocked, disabled)
                .when(!blocked, |e| {
                    e.cursor_pointer()
                        .on_click(self.cx.listener(move |v, _, _, cx| {
                            v.guest_event(ViewEvent::Click { id: id.clone() }, cx);
                        }))
                });
            row = row.child(button);
            if let Some(reason) = &item.disabled_reason {
                footer = footer.child(status_line(p, item.label.clone(), reason.clone(), false));
            }
        }
        footer.child(row)
    }
}
