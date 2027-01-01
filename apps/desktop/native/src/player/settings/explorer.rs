use std::collections::HashSet;

use gpui::{Context, Div, ElementId, SharedString, Stateful, div, prelude::*, px};

use crate::shell_preview::{
    AssociationResult, ShellPreviewDefaultStatus, ShellPreviewFormatInfo, apply_default_formats,
    play_verb_enabled, set_play_verb_enabled, shell_preview_default_status, shell_preview_formats,
    shell_preview_open_default_apps_settings, shell_preview_register_formats,
};

use super::card;
use crate::player::{
    player_view::PlayerView,
    theme::icon,
    widgets::{heading, item_id, text_button, tooltip},
};

pub(in crate::player) struct ExplorerPreview {
    formats: Vec<ShellPreviewFormatInfo>,
    selected: HashSet<&'static str>,
    customizing: bool,
    registering: bool,
    status: Option<Status>,
    defaults: Option<ShellPreviewDefaultStatus>,
    checking_defaults: bool,
    requested: HashSet<&'static str>,
    prompt: Prompt,
    verb_enabled: Option<bool>,
    verb_busy: bool,
    verb_error: Option<String>,
}

enum Prompt {
    Idle,
    Opening,
    Applied {
        formats: Vec<&'static str>,
        result: AssociationResult,
    },
    Failed(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Preset {
    All,
    Common,
    Video,
    Audio,
    Other,
    Unassigned,
    Clear,
}

enum Status {
    Registered(usize),
    RegisterFailed(String),
}

#[derive(Clone, Copy)]
enum Action {
    Toggle(&'static str),
    ToggleAll,
    Customize,
    RestoreDefaults,
    Register,
    DefaultApps,
    Select(Preset),
    Format(&'static str),
    Apply,
    TogglePlayVerb,
}

impl ExplorerPreview {
    pub(in crate::player) fn new() -> Self {
        let mut formats = shell_preview_formats();
        // Keep popular formats at the start of each group for a short path
        // to everyday types even on a narrow window.
        formats.sort_by_key(|f| !f.common);
        Self {
            selected: formats.iter().map(|f| f.extension).collect(),
            formats,
            customizing: false,
            registering: false,
            status: None,
            defaults: None,
            checking_defaults: false,
            requested: HashSet::new(),
            prompt: Prompt::Idle,
            verb_enabled: None,
            verb_busy: false,
            verb_error: None,
        }
    }

    fn all_selected(&self) -> bool {
        self.selected.len() == self.formats.len()
    }

    fn ready(&self) -> bool {
        self.defaults.is_some()
            && !self.checking_defaults
            && !matches!(self.prompt, Prompt::Opening)
    }

    fn set_defaults(&mut self, status: ShellPreviewDefaultStatus) {
        if let Prompt::Applied { formats, result } = &mut self.prompt {
            // A Windows confirmation can arrive after our initial result.
            // Count only the formats from this specific request.
            self.requested = formats
                .iter()
                .copied()
                .filter(|ext| !status.is_default(ext))
                .collect();
            result.pending = self.requested.len();
            result.changed = formats.len() - result.pending;
        } else {
            self.requested.retain(|ext| !status.is_default(ext));
        }
        self.defaults = Some(status);
    }

    fn select_defaults(&mut self, preset: Preset) {
        if !self.ready() {
            return;
        }
        let Some(status) = &self.defaults else { return };
        self.prompt = Prompt::Idle;
        self.requested = self
            .formats
            .iter()
            .filter(|f| !status.is_default(f.extension))
            .filter(|f| match preset {
                Preset::All => true,
                Preset::Common => f.common,
                Preset::Video => f.kind == "video",
                Preset::Audio => f.kind == "audio",
                Preset::Other => status.has_other_app(f.extension),
                Preset::Unassigned => status.is_unassigned(f.extension),
                Preset::Clear => false,
            })
            .map(|f| f.extension)
            .collect();
    }

    fn toggle_default(&mut self, ext: &'static str) {
        if !self.ready() || self.defaults.as_ref().is_some_and(|s| s.is_default(ext)) {
            return;
        }
        self.prompt = Prompt::Idle;
        if !self.requested.remove(ext) {
            self.requested.insert(ext);
        }
    }

    fn request_formats(&self) -> Vec<&'static str> {
        self.formats
            .iter()
            .map(|f| f.extension)
            .filter(|ext| self.requested.contains(ext))
            .collect()
    }

    fn set_all(&mut self, enabled: bool) {
        self.selected.clear();
        if enabled {
            self.selected
                .extend(self.formats.iter().map(|f| f.extension));
        }
    }
}

impl PlayerView {
    pub(in crate::player) fn default_app_settings(&self, cx: &Context<Self>) -> Stateful<Div> {
        let palette = self.palette;
        let preview = &self.explorer_preview;
        if !crate::distribution::current().direct() {
            return card(palette)
                .id("find-default-player")
                .anchor_scroll(self.search_anchor("settings.shellPreview.defaultPlayerTitle"))
                .child(heading(self.explorer_label("defaultPlayerTitle"), palette))
                .child(self.explorer_button(
                    "explorer-default-apps",
                    self.explorer_label("defaultApps"),
                    false,
                    Action::DefaultApps,
                    cx,
                ))
                .when_some(
                    match &preview.prompt {
                        Prompt::Failed(error) => Some(error.clone()),
                        _ => None,
                    },
                    |card, error| card.child(error),
                );
        }
        let coverage = if let Some(defaults) = &preview.defaults {
            self.explorer_label("defaultCoverage")
                .replace("{active}", &defaults.openplayer_count.to_string())
                .replace("{total}", &defaults.total_count.to_string())
        } else {
            self.explorer_label("checkingDefaults").to_string()
        };
        let apply = if matches!(preview.prompt, Prompt::Opening) {
            self.explorer_label("openingPicker")
        } else {
            self.explorer_label("applyDefaults")
                .replace("{count}", &preview.requested.len().to_string())
                .into()
        };
        card(palette)
            .id("find-default-player")
            .anchor_scroll(self.search_anchor("settings.shellPreview.defaultPlayerTitle"))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(heading(self.explorer_label("defaultPlayerTitle"), palette))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .text_color(palette.muted)
                                    .child(icon("play", palette.accent, 12.))
                                    .child(coverage),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .child(
                                self.explorer_button(
                                    "explorer-default-apps",
                                    self.explorer_label("defaultApps"),
                                    false,
                                    Action::DefaultApps,
                                    cx,
                                )
                                .gap_1()
                                .px_2()
                                .text_color(palette.muted)
                                .child(icon(
                                    "externalLink",
                                    palette.muted,
                                    12.,
                                )),
                            )
                            .child(self.explorer_button(
                                "explorer-apply-defaults",
                                apply,
                                true,
                                Action::Apply,
                                cx,
                            )),
                    ),
            )
            .child(
                div()
                    .text_color(palette.muted)
                    .child(self.explorer_label("defaultPlayerDescription")),
            )
            .child(
                div().flex().flex_wrap().gap_1().children(
                    [
                        ("all", Preset::All),
                        ("common", Preset::Common),
                        ("video", Preset::Video),
                        ("audio", Preset::Audio),
                        ("other", Preset::Other),
                        ("unassigned", Preset::Unassigned),
                        ("clearAll", Preset::Clear),
                    ]
                    .into_iter()
                    .map(|(key, preset)| {
                        let count = preview.defaults.as_ref().and_then(|d| match preset {
                            Preset::Other => Some(d.other_count),
                            Preset::Unassigned => Some(d.unassigned_count),
                            _ => None,
                        });
                        let label = self.explorer_label(key);
                        let label =
                            count.map_or_else(|| label.clone(), |n| format!("{label} {n}").into());
                        self.explorer_button(
                            item_id("format-preset", key),
                            label,
                            false,
                            Action::Select(preset),
                            cx,
                        )
                        .px_2()
                    }),
                ),
            )
            .when_some(
                preview.defaults.as_ref().filter(|d| d.unknown_count > 0),
                |el, d| {
                    el.child(
                        div().text_color(palette.muted).child(
                            self.explorer_label("defaultCoverageUnknown")
                                .replace("{count}", &d.unknown_count.to_string()),
                        ),
                    )
                },
            )
            .map(|el| match &preview.prompt {
                Prompt::Idle | Prompt::Opening => el,
                Prompt::Failed(error) => el.child(
                    div().text_color(palette.danger).child(
                        self.explorer_label("openDefaultAppsFailed")
                            .replace("{error}", error),
                    ),
                ),
                Prompt::Applied { result, .. } => {
                    let label = match (result.pending, result.open_error.is_some()) {
                        (0, _) => "defaultsApplied",
                        (_, false) => "defaultsPending",
                        (_, true) => "defaultsManual",
                    };
                    el.child(
                        div().text_color(palette.accent).child(
                            self.explorer_label(label)
                                .replace("{changed}", &result.changed.to_string())
                                .replace("{pending}", &result.pending.to_string())
                                .replace(
                                    "{error}",
                                    result.open_error.as_deref().unwrap_or_default(),
                                ),
                        ),
                    )
                }
            })
            .children(["video", "audio"].map(|kind| {
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(palette.muted)
                            .child(self.explorer_label(kind)),
                    )
                    .child(
                        div().flex().flex_wrap().gap_1().children(
                            preview
                                .formats
                                .iter()
                                .filter(|f| f.kind == kind)
                                .map(|f| self.default_format_button(f.extension, cx)),
                        ),
                    )
            }))
    }

    fn default_format_button(&self, ext: &'static str, cx: &Context<Self>) -> Stateful<Div> {
        let palette = self.palette;
        let state = &self.explorer_preview;
        let status = state.defaults.as_ref();
        let active = status.is_some_and(|s| s.is_default(ext));
        let selected = state.requested.contains(ext);
        let id = item_id("explorer-default", ext);
        let button = if active {
            // An effective association is a read-only status, not a checkbox.
            div()
                .id(id)
                .flex_none()
                .flex()
                .items_center()
                .gap_1()
                .min_h(px(30.))
                .px_2()
                .py_1()
                .rounded(px(9.))
                .text_size(px(13.))
                .text_color(palette.muted)
                .child(format!(".{ext}"))
                .child(icon("play", palette.accent, 12.))
        } else {
            self.explorer_button(
                id,
                format!(".{ext}").into(),
                selected,
                Action::Format(ext),
                cx,
            )
            .px_2()
            .gap_1()
            .child(
                div()
                    .size(px(13.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(3.))
                    .border_1()
                    .border_color(palette.faint)
                    .when(selected, |mark| {
                        mark.bg(palette.accent)
                            .border_color(palette.accent)
                            .child(icon("check", palette.surface, 12.))
                    }),
            )
        };
        let Some(status) = status else {
            return button;
        };
        let hint = match status.app_name(ext) {
            Some(app) => format!(".{ext}  ·  {app}"),
            None => format!(
                ".{ext}  ·  {}",
                self.explorer_label(if status.is_unassigned(ext) {
                    "unassigned"
                } else {
                    "noAppName"
                })
            ),
        };
        tooltip(button, hint, palette)
    }

    pub(in crate::player) fn refresh_default_app_status(&mut self, cx: &mut Context<Self>) {
        if !crate::distribution::current().direct()
            || self.explorer_preview.checking_defaults
            || matches!(self.explorer_preview.prompt, Prompt::Opening)
        {
            return;
        }
        self.explorer_preview.checking_defaults = true;
        let query = cx
            .background_executor()
            .spawn(async { (shell_preview_default_status(), play_verb_enabled()) });
        cx.spawn(async move |view, cx| {
            let (status, verb) = query.await;
            let _ = view.update(cx, |view, cx| {
                let preview = &mut view.explorer_preview;
                preview.set_defaults(status);
                if !preview.verb_busy {
                    preview.verb_enabled = Some(verb);
                }
                preview.checking_defaults = false;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn play_verb_settings(&self, cx: &Context<Self>) -> Stateful<Div> {
        let palette = self.palette;
        let state = &self.explorer_preview;
        let enabled = state.verb_enabled.unwrap_or(false);
        let action = if state.verb_busy {
            "verbBusy"
        } else if enabled {
            "verbRemove"
        } else {
            "verbAdd"
        };
        card(palette)
            .id("find-play-verb")
            .anchor_scroll(self.search_anchor("settings.shellPreview.verbTitle"))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .child(heading(self.explorer_label("verbTitle"), palette))
                    .child(self.explorer_button(
                        "play-verb",
                        self.explorer_label(action),
                        !enabled,
                        Action::TogglePlayVerb,
                        cx,
                    )),
            )
            .child(
                div().text_color(palette.muted).child(
                    self.explorer_label("verbDescription")
                        .replace("{count}", &state.formats.len().to_string()),
                ),
            )
            .when_some(state.verb_error.as_ref(), |el, err| {
                el.child(
                    div()
                        .text_color(palette.danger)
                        .child(self.explorer_label("verbFailed").replace("{error}", err)),
                )
            })
    }

    fn toggle_play_verb(&mut self, cx: &mut Context<Self>) {
        let Some(enabled) = self.explorer_preview.verb_enabled else {
            return;
        };
        self.explorer_preview.verb_busy = true;
        self.explorer_preview.verb_error = None;
        let label = self.explorer_label("verbLabel");
        let task = cx.background_executor().spawn(async move {
            let result = set_play_verb_enabled(!enabled, &label);
            (play_verb_enabled(), result.err())
        });
        cx.spawn(async move |view, cx| {
            let (enabled, error) = task.await;
            let _ = view.update(cx, |view, cx| {
                let state = &mut view.explorer_preview;
                state.verb_busy = false;
                state.verb_enabled = Some(enabled);
                state.verb_error = error;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn explorer_settings(&self, cx: &Context<Self>) -> gpui::Stateful<Div> {
        let preview = &self.explorer_preview;
        let palette = self.palette;
        let count = preview.selected.len();
        let register_label = if preview.registering {
            self.explorer_label("registering")
        } else {
            self.explorer_label("register")
                .replace("{count}", &count.to_string())
                .into()
        };
        let status = preview.status.as_ref().map(|status| match status {
            Status::Registered(count) => self
                .explorer_label("registered")
                .replace("{count}", &count.to_string()),
            Status::RegisterFailed(error) => {
                self.explorer_label("failed").replace("{error}", error)
            }
        });
        card(palette)
            .id("find-shell")
            .anchor_scroll(
                self.search_anchor("settings.shellPreview.title")
                    .or_else(|| self.search_anchor("settings.shellPreview.register")),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap_2()
                    .child(heading(self.explorer_label("title"), palette))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .child(self.explorer_button(
                                "explorer-customize",
                                self.explorer_label(if preview.customizing {
                                    "all"
                                } else {
                                    "customize"
                                }),
                                false,
                                Action::Customize,
                                cx,
                            ))
                            .child(self.explorer_button(
                                "explorer-register",
                                register_label,
                                count != 0,
                                Action::Register,
                                cx,
                            )),
                    ),
            )
            .child(
                div()
                    .text_color(palette.muted)
                    .child(self.explorer_label("description")),
            )
            .when_some(status, |el, status| {
                el.child(div().text_color(palette.muted).child(status))
            })
            .when(preview.customizing, |el| {
                el.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .child(self.explorer_button(
                            "explorer-toggle-all",
                            self.explorer_label(if preview.all_selected() {
                                "clearAll"
                            } else {
                                "selectAll"
                            }),
                            false,
                            Action::ToggleAll,
                            cx,
                        ))
                        .child(self.explorer_button(
                            "explorer-defaults",
                            self.explorer_label("defaults"),
                            false,
                            Action::RestoreDefaults,
                            cx,
                        )),
                )
                .children(["video", "audio"].map(|kind| {
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(heading(self.explorer_label(kind), palette))
                        .child(
                            div().flex().flex_wrap().gap_1().children(
                                preview
                                    .formats
                                    .iter()
                                    .filter(|format| format.kind == kind)
                                    .map(|format| {
                                        self.explorer_button(
                                            item_id("explorer-format", format.extension),
                                            format!(".{}", format.extension).into(),
                                            preview.selected.contains(format.extension),
                                            Action::Toggle(format.extension),
                                            cx,
                                        )
                                    }),
                            ),
                        )
                }))
            })
    }

    fn explorer_label(&self, key: &str) -> SharedString {
        self.ui.label(&format!("settings.shellPreview.{key}"))
    }

    fn explorer_button(
        &self,
        id: impl Into<ElementId>,
        label: SharedString,
        active: bool,
        action: Action,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let button = text_button(id, label, self.palette, active);
        let preview = &self.explorer_preview;
        let enabled = match action {
            Action::Apply | Action::Select(Preset::Clear) => {
                preview.ready() && !preview.requested.is_empty()
            }
            Action::Select(Preset::Other) => {
                preview.ready() && preview.defaults.as_ref().is_some_and(|d| d.other_count > 0)
            }
            Action::Select(Preset::Unassigned) => {
                preview.ready()
                    && preview
                        .defaults
                        .as_ref()
                        .is_some_and(|d| d.unassigned_count > 0)
            }
            Action::DefaultApps if !crate::distribution::current().direct() => {
                !matches!(preview.prompt, Prompt::Opening)
            }
            Action::DefaultApps | Action::Format(_) | Action::Select(_) => preview.ready(),
            Action::TogglePlayVerb => {
                preview.verb_enabled.is_some() && !preview.verb_busy && !preview.checking_defaults
            }
            Action::Register => !preview.registering && !preview.selected.is_empty(),
            _ => !preview.registering,
        };
        if !enabled {
            button.opacity(0.42)
        } else {
            button
                .cursor_pointer()
                .on_click(cx.listener(move |view, _, _, cx| view.explorer_action(action, cx)))
        }
    }

    fn explorer_action(&mut self, action: Action, cx: &mut Context<Self>) {
        if !crate::distribution::current().direct() && !matches!(action, Action::DefaultApps) {
            return;
        }
        let preview = &mut self.explorer_preview;
        match action {
            Action::Toggle(extension) => {
                preview.status = None;
                if !preview.selected.remove(extension) {
                    preview.selected.insert(extension);
                }
            }
            Action::ToggleAll => {
                preview.status = None;
                preview.set_all(!preview.all_selected());
            }
            Action::Customize => {
                preview.status = None;
                preview.customizing = !preview.customizing;
                if !preview.customizing {
                    preview.set_all(true);
                }
            }
            Action::RestoreDefaults => {
                preview.status = None;
                preview.selected = preview
                    .formats
                    .iter()
                    .filter(|f| f.common)
                    .map(|f| f.extension)
                    .collect();
            }
            Action::Select(preset) => preview.select_defaults(preset),
            Action::Format(ext) => preview.toggle_default(ext),
            Action::DefaultApps => self.launch_default_picker(None, cx),
            Action::Apply => {
                let formats = preview.request_formats();
                if preview.ready() && !formats.is_empty() {
                    self.launch_default_picker(Some(formats), cx);
                }
            }
            Action::TogglePlayVerb => self.toggle_play_verb(cx),
            Action::Register => {
                preview.status = None;
                preview.registering = true;
                let selected = preview
                    .selected
                    .iter()
                    .map(|value| (*value).into())
                    .collect();
                let registration = cx
                    .background_executor()
                    .spawn(async move { shell_preview_register_formats(selected) });
                cx.spawn(async move |view, cx| {
                    let result = registration.await;
                    let _ = view.update(cx, |view, cx| {
                        let preview = &mut view.explorer_preview;
                        preview.registering = false;
                        preview.status = Some(match result {
                            Ok(summary) => Status::Registered(summary.registered_count),
                            Err(error) => Status::RegisterFailed(error),
                        });
                        cx.notify();
                    });
                })
                .detach();
            }
        }
        cx.notify();
    }

    fn launch_default_picker(
        &mut self,
        formats: Option<Vec<&'static str>>,
        cx: &mut Context<Self>,
    ) {
        self.explorer_preview.prompt = Prompt::Opening;
        // Keep UI Automation's COM apartment separate from GPUI.
        let (tx, picker) = tokio::sync::oneshot::channel();
        if let Err(error) = std::thread::Builder::new()
            .name("OpenPlayer default apps".into())
            .spawn(move || {
                let result = match formats {
                    Some(formats) => apply_default_formats(formats.clone())
                        .map(|result| Prompt::Applied { formats, result }),
                    None => shell_preview_open_default_apps_settings().map(|()| Prompt::Idle),
                };
                let _ = tx.send(result);
            })
        {
            self.explorer_preview.prompt = Prompt::Failed(error.to_string());
            return;
        }
        cx.spawn(async move |view, cx| {
            let result = picker.await.unwrap_or_else(|err| Err(err.to_string()));
            let _ = view.update(cx, |view, cx| {
                view.explorer_preview.prompt = result.unwrap_or_else(Prompt::Failed);
                view.refresh_default_app_status(cx);
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_select_without_hiding_or_changing_preview_formats() {
        let mut state = ExplorerPreview::new();
        assert!(state.all_selected());
        assert!(!state.customizing);
        let total = state.formats.len();
        state.select_defaults(Preset::All);
        assert!(state.requested.is_empty());
        state.set_defaults(ShellPreviewDefaultStatus::fixture(
            &["mov"],
            &["avi", "wav"],
        ));
        for (preset, include, exclude) in [
            (Preset::Common, "mp4", "y4m"),
            (Preset::Video, "mkv", "flac"),
            (Preset::Audio, "flac", "mp4"),
            (Preset::Other, "wav", "mp4"),
            (Preset::Unassigned, "mkv", "avi"),
        ] {
            state.select_defaults(preset);
            assert!(state.requested.contains(include));
            assert!(!state.requested.contains(exclude));
            assert!(!state.requested.contains("mov"));
            assert_eq!(state.formats.len(), total);
            assert!(state.all_selected());
        }
        state.select_defaults(Preset::All);
        assert_eq!(state.requested.len(), total - 1);
        state.toggle_default("mov");
        assert!(!state.requested.contains("mov"));
        state.toggle_default("mkv");
        assert_eq!(state.requested.len(), total - 2);
        state.select_defaults(Preset::Clear);
        assert!(state.requested.is_empty());
        state.toggle_default("mp4");
        assert_eq!(state.request_formats(), ["mp4"]);
        state.set_all(false);
        assert!(state.selected.is_empty());
        assert_eq!(state.request_formats(), ["mp4"]);
        state.set_all(true);
        assert!(state.all_selected());
    }

    #[test]
    fn refresh_keeps_only_pending_choices_and_reports_the_actual_result() {
        let mut state = ExplorerPreview::new();
        state.set_defaults(ShellPreviewDefaultStatus::fixture(
            &["avi"],
            &["mp4", "mkv"],
        ));
        state.select_defaults(Preset::Other);
        state.prompt = Prompt::Applied {
            formats: state.request_formats(),
            result: AssociationResult {
                changed: 0,
                pending: 2,
                open_error: None,
            },
        };
        state.set_defaults(ShellPreviewDefaultStatus::fixture(
            &["avi", "mp4", "flac"],
            &["mkv"],
        ));
        assert_eq!(state.request_formats(), ["mkv"]);
        assert!(matches!(
            state.prompt,
            Prompt::Applied {
                result: AssociationResult {
                    changed: 1,
                    pending: 1,
                    ..
                },
                ..
            }
        ));
        state.set_defaults(ShellPreviewDefaultStatus::fixture(
            &["avi", "mp4", "mkv"],
            &[],
        ));
        assert!(state.requested.is_empty());
        assert!(matches!(
            state.prompt,
            Prompt::Applied {
                result: AssociationResult {
                    changed: 2,
                    pending: 0,
                    ..
                },
                ..
            }
        ));
        state.toggle_default("wav");
        assert!(matches!(state.prompt, Prompt::Idle));
        state.set_defaults(ShellPreviewDefaultStatus::fixture(&["wav"], &[]));
        assert!(state.requested.is_empty());
    }
}
