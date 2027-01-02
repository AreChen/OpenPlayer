//! Sidebar access to the same named playlists used by playback plans.
//! Only explicit local actions can save paths. Remote commands continue
//! through the policy and queue-revision checks in control/.
use super::{
    PlayerView,
    quick_open::address::{AddressInput, input_field},
};
use crate::player::{
    controller::NamedQueue,
    theme::icon,
    widgets::{icon_button, row, text_button, tooltip},
};
use gpui::{Context, Div, Entity, Window, div, prelude::*, px};
use serde_json::{Value, json};
use std::{path::Path, sync::Arc};

pub(super) struct Picker {
    title: Entity<AddressInput>,
    deleting: Option<String>,
    error: Option<&'static str>,
}

fn valid_path(s: &str) -> bool {
    let path = Path::new(s);
    s.len() <= 8192
        && !s.chars().any(char::is_control)
        && !s.starts_with("//")
        && crate::media_paths::local_disk_path(path)
        && crate::media_paths::is_supported_media_path(path)
}

impl PlayerView {
    pub(super) fn attach_title(&mut self, title: String) {
        if !self.controller.control_blocked() {
            self.controller.named_queue = Some(NamedQueue {
                title,
                baseline: self.ui.queue_ids.clone(),
            });
        }
    }

    fn named_lists(&self) -> impl Iterator<Item = (&str, u64)> {
        self.plans.summary["playlists"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|row| Some((row["name"].as_str()?, row["count"].as_u64()?)))
    }

    pub(super) fn check_restored_title(&mut self) {
        if let Some(q) = &self.controller.named_queue
            && !self.named_lists().any(|(s, _)| s == q.title)
        {
            self.controller.named_queue = None;
        }
    }

    fn open_saved_picker(
        &mut self,
        error: Option<&'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.playlist_ui.close_popup();
        let title = AddressInput::inline(String::new(), cx);
        if !self.controller.control_blocked() && !self.ui.queue.is_empty() {
            title.update(cx, |i, cx| i.focus(window, cx));
        }
        self.saved_picker = Some(Picker {
            title,
            deleting: None,
            error,
        });
        cx.notify();
    }

    pub(in crate::player) fn close_saved_picker(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.saved_picker = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn list_command(&mut self, command: &str, args: Value) -> Result<Value, &'static str> {
        self.plans
            .engine
            .as_mut()
            .and_then(|e| e.command(command, args).ok())
            .ok_or("playlist.savedError")
    }

    fn save_queue_as(&mut self, title: &str, update: bool) -> Result<(), &'static str> {
        if title.is_empty() || title.len() > 128 || title.chars().any(char::is_control) {
            return Err("playlist.invalidTitle");
        }
        if self.named_lists().any(|(s, _)| s == title) != update {
            return Err(if update {
                "playlist.savedError"
            } else {
                "playlist.duplicateTitle"
            });
        }
        let entries = self.controller.queue_entries();
        if self.controller.control_blocked()
            || !(1..=1024).contains(&entries.len())
            || !entries.iter().all(|m| !m.network && valid_path(&m.source))
        {
            return Err("playlist.localOnly");
        }
        let items = entries
            .iter()
            .map(|m| m.source.as_str())
            .collect::<Vec<_>>();
        self.list_command("playlist.save", json!({"name":title,"items":items}))?;
        self.attach_title(title.to_owned());
        Ok(())
    }

    pub(super) fn save_named(&mut self, update: bool, window: &mut Window, cx: &mut Context<Self>) {
        let title = if update {
            self.controller
                .named_queue
                .as_ref()
                .map(|q| q.title.clone())
        } else {
            self.saved_picker
                .as_ref()
                .filter(|p| p.deleting.is_none())
                .and_then(|p| p.title.read(cx).unmarked_text())
                .map(|s| s.trim().to_owned())
        };
        let Some(title) = title else {
            return;
        };
        match self.save_queue_as(&title, update) {
            Ok(()) => {
                self.schedule_plan(cx);
                self.close_saved_picker(window, cx);
            }
            Err(error) => {
                if let Some(p) = &mut self.saved_picker {
                    p.error = Some(error);
                    cx.notify();
                } else {
                    self.open_saved_picker(Some(error), window, cx);
                }
            }
        }
    }

    fn load_named(&mut self, name: &str) -> Result<(), &'static str> {
        let data = self.list_command("playlist.get", json!({"name":name}))?;
        let paths: Vec<String> =
            serde_json::from_value(data["items"].clone()).map_err(|_| "playlist.savedError")?;
        if !(1..=1024).contains(&paths.len())
            || !paths.iter().all(|s| valid_path(s))
            || !Path::new(&paths[0]).is_file()
        {
            return Err("playlist.savedError");
        }
        self.controller
            .open_ordered(paths, false)
            .map_err(|_| "playlist.savedError")?;
        self.playlist_ui.show_saved_queue();
        Ok(())
    }

    fn remove_named(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(p) = &mut self.saved_picker else {
            return;
        };
        if p.deleting.as_deref() != Some(name) {
            p.deleting = Some(name.to_owned());
        } else if let Err(error) = self.list_command("playlist.delete", json!({"name":name})) {
            self.saved_picker.as_mut().unwrap().error = Some(error);
        } else {
            self.saved_picker.as_mut().unwrap().deleting = None;
            self.schedule_plan(cx);
            self.check_restored_title();
        }
        cx.notify();
    }

    pub(in crate::player) fn saved_picker_open(&self) -> bool {
        self.saved_picker.is_some()
    }

    pub(in crate::player) fn saved_title(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let p = self.palette;
        let ui = &self.ui;
        let title = self
            .controller
            .named_queue
            .as_ref()
            .map(|q| q.title.clone().into())
            .unwrap_or_else(|| ui.label("media.playlist"));
        tooltip(
            div()
                .id("saved-title")
                .min_h(px(28.))
                .px_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap_1()
                .rounded_md()
                .cursor_pointer()
                .hover(move |e| e.bg(p.hover))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(title),
                )
                .child(icon("chevronDown", p.accent, 14.))
                .on_click(cx.listener(|v, _, w, cx| {
                    if v.saved_picker.is_some() {
                        v.close_saved_picker(w, cx)
                    } else {
                        v.open_saved_picker(None, w, cx)
                    }
                })),
            ui.label(if self.controller.control_blocked() {
                "playlist.privateSave"
            } else {
                "playlist.saveHint"
            }),
            p,
        )
    }

    pub(in crate::player) fn saved_manager(&self, cx: &Context<Self>) -> Option<Div> {
        let picker = self.saved_picker.as_ref()?;
        let p = self.palette;
        let t = |k| self.ui.label(k);
        let mut panel = div().min_h_0().flex_1().flex().flex_col().gap_2();
        if !self.controller.control_blocked() && !self.ui.queue.is_empty() {
            panel = panel.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .bg(p.input)
                            .rounded_md()
                            .px_2()
                            .h(px(32.))
                            .child(input_field(&picker.title, Some(t("playlist.name")), p, cx)),
                    )
                    .child(
                        text_button("saved-new", t("playlist.save"), p, true)
                            .on_click(cx.listener(|v, _, w, cx| v.save_named(false, w, cx))),
                    ),
            );
        }
        if self.controller.control_blocked() {
            panel = panel.child(
                div()
                    .text_size(px(12.))
                    .text_color(p.muted)
                    .child(t("playlist.privateSave")),
            );
        }
        if let Some(key) = picker.error {
            panel = panel.child(div().text_size(px(12.)).text_color(p.danger).child(t(key)));
        }
        panel = panel.child(
            div()
                .text_size(px(12.))
                .text_color(p.muted)
                .child(t("playlist.saved")),
        );
        let mut names = div()
            .id("saved-lists")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        for (index, (name, count)) in self.named_lists().enumerate() {
            let delete = name.to_owned();
            let open = name.to_owned();
            let confirm = picker.deleting.as_deref() == Some(name);
            names = names.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        row(("saved-play", index), p, false)
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(icon("play", p.accent, 14.))
                            .child(div().flex_1().truncate().child(name.to_owned()))
                            .child(
                                div()
                                    .text_color(p.muted)
                                    .text_size(px(12.))
                                    .child(count.to_string()),
                            )
                            .on_click(cx.listener(move |v, _, w, cx| match v.load_named(&open) {
                                Ok(()) => {
                                    v.close_saved_picker(w, cx);
                                    v.after_command(cx);
                                    v.attach_title(open.clone());
                                }
                                Err(key) => {
                                    if let Some(p) = &mut v.saved_picker {
                                        p.error = Some(key);
                                        cx.notify();
                                    }
                                }
                            })),
                    )
                    .when(confirm, |d| {
                        d.child(
                            div()
                                .text_size(px(12.))
                                .text_color(p.danger)
                                .child(t("playlist.confirmRemove")),
                        )
                    })
                    .child(tooltip(
                        icon_button(("saved-delete", index), "close", p, confirm)
                            .on_click(cx.listener(move |v, _, _, cx| v.remove_named(&delete, cx))),
                        t("settings.automation.playlist_delete"),
                        p,
                    )),
            );
        }
        Some(panel.child(names))
    }

    pub(in crate::player) fn saved_footer(&self, cx: &Context<Self>) -> Option<Div> {
        let q = self.controller.named_queue.as_ref()?;
        if self.controller.control_blocked() || Arc::ptr_eq(&q.baseline, &self.ui.queue_ids) {
            return None;
        }
        let p = self.palette;
        Some(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap_1()
                .text_size(px(12.))
                .child(
                    div()
                        .flex_1()
                        .text_color(p.muted)
                        .child(self.ui.label("playlist.changed")),
                )
                .child(
                    text_button(
                        "saved-ignore",
                        self.ui.label("playlist.sessionOnly"),
                        p,
                        false,
                    )
                    .px_2()
                    .on_click(cx.listener(|v, _, _, cx| {
                        // The live queue is now independent of the saved list.
                        v.controller.named_queue = None;
                        cx.notify();
                    })),
                )
                .child(
                    text_button("saved-update", self.ui.label("playlist.update"), p, true)
                        .px_2()
                        .on_click(cx.listener(|v, _, w, cx| v.save_named(true, w, cx))),
                ),
        )
    }
    #[cfg(all(test, windows))]
    pub(super) fn create_saved_probe(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.open_saved_picker(None, w, cx);
        let title = AddressInput::inline("Weekend 周末".into(), cx);
        title.update(cx, |i, cx| i.focus(w, cx));
        self.saved_picker.as_mut().unwrap().title = title;
    }

    #[cfg(all(test, windows))]
    pub(super) fn saved_probe_summary(&self, w: &Window, cx: &Context<Self>) -> String {
        format!(
            "picker={:?} private={} generation={} named={}",
            self.saved_picker
                .as_ref()
                .map(|p| (p.error, p.title.read(cx).is_focused(w))),
            self.controller.control_blocked(),
            self.controller.media_generation(),
            self.controller.named_queue.is_some()
        )
    }
    #[cfg(all(test, windows))]
    pub(super) fn verify_saved_probe(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.saved_footer(cx).is_some(),
            "reorder missing change prompt"
        );
        self.save_named(true, w, cx);
        anyhow::ensure!(
            self.saved_footer(cx).is_none(),
            "prompt retained after update"
        );
        let data = self
            .list_command("playlist.get", json!({"name":"Weekend 周末"}))
            .map_err(anyhow::Error::msg)?;
        anyhow::ensure!(
            data["items"]
                == json!(
                    self.controller
                        .queue_entries()
                        .iter()
                        .map(|m| &m.source)
                        .collect::<Vec<_>>()
                ),
            "playlist not updated"
        );
        Ok(())
    }
}
