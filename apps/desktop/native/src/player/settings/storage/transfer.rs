use super::*;
use crate::player::controller::Portable;

#[derive(Default)]
pub(super) struct Transfer {
    active: Option<gpui::Task<()>>,
    ready: Option<Portable>,
    status: Option<&'static str>,
}

impl PlayerView {
    pub(super) fn transfer_settings(&self, cx: &Context<Self>) -> Stateful<Div> {
        let p = self.palette;
        let ui = &self.ui;
        let state = &self.preferences.storage.transfer;
        let ready = state.ready.is_some();
        let button = |first| {
            let key = match (first, ready) {
                (true, true) => "common.cancel",
                (false, true) => "design.apply",
                (true, false) => "design.export",
                (false, false) => "design.import",
            };
            text_button(item_id("transfer", key), ui.label(key), p, !first && ready)
                .when(state.active.is_some(), |b| b.opacity(0.45))
                .when(state.active.is_none(), |b| {
                    b.tab_stop(true)
                        .cursor_pointer()
                        .on_click(cx.listener(move |v, _, _, cx| {
                            if ready {
                                v.finish_preferences_transfer(!first, cx);
                            } else {
                                v.start_preferences_transfer(first, cx);
                            }
                        }))
                })
        };
        let detail = if let Some(settings) = state.ready.as_ref() {
            let name = ui.label(&format!(
                "settings.appearance.languages.{}",
                settings.language()
            ));
            ui.label("preferences.replaceSettings")
                .replace("{language}", &name)
        } else {
            ui.label("preferences.transferHelp").to_string()
        };
        div()
            .id("settings-transfer")
            .anchor_scroll(self.search_anchor("preferences.transfer"))
            .flex()
            .items_center()
            .flex_wrap()
            .gap_2()
            .py_3()
            .child(
                div()
                    .flex()
                    .flex_1()
                    .flex_col()
                    .gap_1()
                    .min_w(px(196.))
                    .child(ui.label("preferences.transfer"))
                    .child(div().text_size(px(12.)).text_color(p.muted).child(detail))
                    .when_some(state.status, |d, key| {
                        d.child(
                            div()
                                .text_size(px(12.))
                                .text_color(p.accent)
                                .child(ui.label(key)),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(button(true))
                    .child(button(false)),
            )
    }

    fn start_preferences_transfer(&mut self, export: bool, cx: &mut Context<Self>) {
        if self.preferences.storage.transfer.active.is_some() {
            return;
        }
        self.reset_confirmation();
        let save = export.then(|| {
            (
                self.controller.portable(),
                cx.prompt_for_new_path(
                    &dirs::download_dir().unwrap_or_else(std::env::temp_dir),
                    Some("OpenPlayer-settings.json"),
                ),
            )
        });
        let open = (!export).then(|| {
            cx.prompt_for_paths(gpui::PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some(self.ui.label("design.import")),
            })
        });
        self.preferences.storage.transfer.active = Some(cx.spawn(async move |owner, cx| {
            // Parse the complete file before offering to change a setting.
            let outcome = if let Some((settings, prompt)) = save {
                match prompt.await {
                    Ok(Ok(Some(path))) => {
                        cx.background_executor()
                            .spawn(async move {
                                settings.write(path).map(|()| (None, Some("design.saved")))
                            })
                            .await
                    }
                    Ok(Ok(None)) => Ok((None, None)),
                    _ => Err(anyhow::anyhow!("save dialog unavailable")),
                }
            } else if let Some(prompt) = open {
                match prompt.await {
                    Ok(Ok(Some(paths))) if paths.len() == 1 => {
                        cx.background_executor()
                            .spawn(async move {
                                Portable::read(&paths[0]).map(|data| (Some(data), None))
                            })
                            .await
                    }
                    Ok(Ok(_)) => Ok((None, None)),
                    _ => Err(anyhow::anyhow!("open dialog unavailable")),
                }
            } else {
                return;
            };
            let _ = owner.update(cx, |v, cx| {
                let data = &mut v.preferences.storage.transfer;
                data.active = None;
                (data.ready, data.status) = outcome.unwrap_or((
                    None,
                    Some(if export {
                        "preferences.exportError"
                    } else {
                        "preferences.importError"
                    }),
                ));
                v.preferences.dirty.set(true);
                cx.notify();
            });
        }));
        self.preferences.dirty.set(true);
        cx.notify();
    }

    fn finish_preferences_transfer(&mut self, apply: bool, cx: &mut Context<Self>) {
        let Some(settings) = self.preferences.storage.transfer.ready.take() else {
            return;
        };
        if apply {
            let success = self.controller.import_portable(settings).is_ok();
            if success {
                self.apply(self.controller.snapshot(), cx, true);
            }
            self.preferences.storage.transfer.status = Some(if success {
                "design.saved"
            } else {
                "preferences.importError"
            });
        }
        self.preferences.dirty.set(true);
        cx.notify();
    }
}
