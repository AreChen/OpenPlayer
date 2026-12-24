//! Input ownership stays with the host between requests. A job can span a
//! click, a network operation and a completion event, all for one submission.
use super::*;
use gpui::{KeyDownEvent, ScrollAnchor, ScrollHandle, Window};
use openplayer_plugin_sdk::{RangeError, validate_time_range};

type RangeValidation<'a> = (&'a str, Result<(u64, u64), RangeError>, u64);

#[derive(Default)]
pub(super) struct Drafts {
    // Only revision counters are retained for native credentials.
    revisions: BTreeMap<String, u64>,
    submitted: BTreeMap<String, String>,
    refreshing_language: bool,
    pub(super) scroll: ScrollHandle,
    pub(super) anchors: BTreeMap<String, ScrollAnchor>,
    pub(super) errors: BTreeMap<String, (u64, String)>,
}

fn scope(components: &[Component]) -> Option<&str> {
    components.iter().find_map(|component| match component {
        Component::FormScope { id } => Some(id.as_str()),
        _ => None,
    })
}

fn keep_input(same_scope: bool, same_kind: bool, changed: bool, echo: bool) -> bool {
    same_scope && same_kind && (changed || echo)
}

impl Session {
    pub(super) fn submit_fields(
        &mut self,
        event: &ViewEvent,
        cx: &Context<PlayerView>,
    ) -> Option<BTreeMap<String, String>> {
        if matches!(event, ViewEvent::LanguageChanged) {
            // Re-render labels without submitting a draft or interrupting an IME.
            self.drafts.refreshing_language = true;
            return Some(self.drafts.submitted.clone());
        }
        // Never let an asynchronous reply submit a newer, unfinished draft.
        if matches!(
            event,
            ViewEvent::Completed { .. } | ViewEvent::Cancelled | ViewEvent::Failed
        ) {
            return Some(self.drafts.submitted.clone());
        }
        self.drafts.refreshing_language = false;
        let mut values = BTreeMap::new();
        let mut revisions = BTreeMap::new();
        for (id, input) in &self.inputs {
            let input = input.read(cx);
            let text = input.unmarked_text()?;
            if text.len() > 4096 {
                return None;
            }
            revisions.insert(id.clone(), input.revision());
            if self.catalog.is_none() || id != "catalog-secret" {
                values.insert(id.clone(), text.to_owned());
            }
        }
        self.drafts.revisions = revisions;
        self.drafts.submitted = values.clone();
        Some(values)
    }

    pub(super) fn edited(&self, id: &str, cx: &Context<PlayerView>) -> bool {
        self.inputs.get(id).is_some_and(|input| {
            self.drafts
                .revisions
                .get(id)
                .is_some_and(|old| *old != input.read(cx).revision())
        })
    }

    // A field-only error leaves the current form, selection and password in place.
    pub(super) fn refresh_inputs(
        &mut self,
        components: &[Component],
        cx: &mut Context<PlayerView>,
    ) -> bool {
        let refreshing_language = std::mem::take(&mut self.drafts.refreshing_language);
        let errors_only = !components.is_empty()
            && components
                .iter()
                .all(|c| matches!(c, Component::FieldError { .. }));
        let same_scope = errors_only || scope(components) == scope(&self.components);
        self.drafts.errors.clear();
        for component in components {
            if let Component::FieldError { field, message } = component
                && (!same_scope || !self.edited(field, cx))
            {
                self.drafts
                    .errors
                    .insert(field.clone(), (0, message.clone()));
            }
        }
        if !errors_only {
            let mut inputs = BTreeMap::new();
            if !same_scope {
                self.drafts.scroll = ScrollHandle::new();
                self.drafts.anchors.clear();
                // Different views can use the same shelf or grid IDs.
                self.page_scroll = None;
                self.controls = Default::default();
            }
            for component in components {
                let Some((id, value)) = component.input() else {
                    continue;
                };
                let secret = id == "catalog-secret" && self.catalog.is_some();
                let multi = matches!(component, Component::TextArea { .. });
                let same_kind = self
                    .components
                    .iter()
                    .find(|c| c.input().is_some_and(|(key, _)| key == id))
                    .is_some_and(|old| {
                        std::mem::discriminant(old) == std::mem::discriminant(component)
                    });
                let changed = refreshing_language || self.edited(id, cx);
                let input = self
                    .inputs
                    .remove(id)
                    .filter(|old| {
                        keep_input(
                            same_scope,
                            same_kind,
                            changed,
                            !secret && old.read(cx).unmarked_text() == Some(value),
                        )
                    })
                    .unwrap_or_else(|| {
                        if secret {
                            AddressInput::password(cx)
                        } else if multi {
                            AddressInput::multiline(value.to_owned(), cx)
                        } else {
                            AddressInput::inline(value.to_owned(), cx)
                        }
                    });
                inputs.insert(id.to_owned(), input);
                self.drafts
                    .anchors
                    .entry(id.to_owned())
                    .or_insert_with(|| ScrollAnchor::for_handle(self.drafts.scroll.clone()));
            }
            self.inputs = inputs;
            self.drafts
                .anchors
                .retain(|id, _| self.inputs.contains_key(id));
        }
        for (key, (revision, _)) in &mut self.drafts.errors {
            if let Some(input) = self.inputs.get(key) {
                *revision = input.read(cx).revision();
            }
        }
        errors_only
    }

    pub(super) fn range(&self, cx: &Context<PlayerView>) -> Option<RangeValidation<'_>> {
        self.components.iter().find_map(|component| {
            let Component::TimeRange {
                start,
                end,
                submit,
                duration_ms,
                minimum_ms,
            } = component
            else {
                return None;
            };
            let text = |id: &str| {
                self.inputs
                    .get(id)
                    .and_then(|input| input.read(cx).unmarked_text())
                    .unwrap_or_default()
            };
            Some((
                submit.as_str(),
                validate_time_range(text(start), text(end), *duration_ms, *minimum_ms),
                *minimum_ms,
            ))
        })
    }
    pub(super) fn disabled_action(&self, id: &str, cx: &Context<PlayerView>) -> bool {
        self.range(cx).is_some_and(|(submit,result,_)|submit==id && result.is_err())
            || self.components.iter().any(|component|matches!(component,Component::ActionBar{items} if items.iter().any(|a|a.id==id && a.disabled_reason.is_some())))
    }
}

impl PlayerView {
    pub(in crate::player::player_view) fn guest_field_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = event.keystroke.key.as_str();
        if !matches!(key, "tab" | "escape" | "enter") {
            return false;
        }
        if !event.is_held && self.finish_guest_card(key == "enter", cx) && key != "tab" {
            return true;
        }
        let Some(view) = self.plugins.view.as_ref().filter(|v| {
            !v.collapsed
                && v.editor.is_none()
                && !v.live.visible
                && v.export_page == ExportPage::Edit
        }) else {
            return false;
        };
        let fields = view
            .controls
            .visible(&view.components)
            .filter_map(|c| Some((c, view.inputs.get(c.input()?.0)?)))
            .collect::<Vec<_>>();
        if fields.is_empty() {
            return false;
        }
        let current = fields
            .iter()
            .position(|(_, input)| input.read(cx).is_focused(window));
        if let Some(i) = current
            && fields[i].1.read(cx).unmarked_text().is_none()
            && key == "enter"
        {
            return true;
        }
        if key == "tab" {
            let next = if event.keystroke.modifiers.shift {
                current
                    .unwrap_or_default()
                    .checked_sub(1)
                    .unwrap_or(fields.len() - 1)
            } else {
                current.map_or(0, |i| (i + 1) % fields.len())
            };
            let (component, field) = fields[next];
            field.update(cx, |input, cx| input.focus(window, cx));
            if let Some(anchor) = component
                .input()
                .and_then(|(id, _)| view.drafts.anchors.get(id))
            {
                anchor.scroll_to(window, cx);
            }
            cx.notify();
            return true;
        }
        let Some(i) = current else { return false };
        if key == "escape" {
            if view.spec.placement == openplayer_plugin_sdk::Placement::Window {
                window.blur(cx);
            } else {
                self.focus.focus(window, cx);
            }
            cx.notify();
            return true;
        }
        if !event.is_held
            && let Component::Search { submit, .. } = fields[i].0
        {
            self.guest_event(ViewEvent::Click { id: submit.clone() }, cx);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn async_draft_is_local_to_record_and_field_kind() {
        assert!(keep_input(true, true, true, false));
        assert!(keep_input(true, true, false, true));
        assert!(!keep_input(true, true, false, false));
        assert!(!keep_input(false, true, true, true));
        assert!(!keep_input(true, false, true, true));
    }
}
