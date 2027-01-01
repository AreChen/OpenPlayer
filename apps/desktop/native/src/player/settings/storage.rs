//! Only the media browser's disposable, versioned cache belongs here.
//! Never recurse through arbitrary paths or touch library, runtime or model data.
mod transfer;
use super::*;
use crate::player::player_view::browser_cache_bytes;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Clear {
    Browser,
    History,
}
#[derive(Default)]
pub(super) struct Storage {
    confirm: Option<Clear>,
    transfer: transfer::Transfer,
    bytes: Option<Result<u64, ()>>,
    running: Option<gpui::Task<()>>,
}

impl PlayerView {
    pub(in crate::player) fn refresh_cache_size(&mut self, cx: &mut Context<Self>) {
        self.measure_cache(false, cx);
    }
    fn measure_cache(&mut self, purge: bool, cx: &mut Context<Self>) {
        let storage = &mut self.preferences.storage;
        if storage.running.is_some() {
            return;
        }
        let Some(path) = self.controller.browser_cache_location() else {
            storage.bytes = Some(Err(()));
            return;
        };
        let measurement = cx.background_executor().spawn(async move {
            if purge && browser_cache_bytes(&path, true).is_err() {
                return Err(());
            }
            browser_cache_bytes(&path, false).map_err(|_| ())
        });
        storage.bytes = None;
        storage.running = Some(cx.spawn(async move |owner, cx| {
            let value = measurement.await;
            let _ = owner.update(cx, |v, cx| {
                v.preferences.storage.running = None;
                v.preferences.storage.bytes = Some(value);
                v.preferences.dirty.set(true);
                cx.notify();
            });
        }));
    }
    pub(in crate::player) fn reset_confirmation(&mut self) {
        self.preferences.storage.confirm = None;
        self.preferences.storage.transfer = Default::default();
    }
    pub(super) fn storage_settings(&self, cx: &Context<Self>) -> Div {
        let ui = &self.ui;
        let p = self.palette;
        let storage = &self.preferences.storage;
        let clear = |which| {
            let browser = which == Clear::Browser;
            let key = if browser {
                "preferences.cache"
            } else {
                "settings.playback.clearHistory"
            };
            let info = if browser {
                match storage.bytes {
                    None => ui.label("common.loading"),
                    Some(Err(())) => ui.label("preferences.cacheError"),
                    Some(Ok(bytes)) => format!("{:.2} MiB", bytes as f64 / 1_048_576.).into(),
                }
            } else {
                ui.label("preferences.historyHelp")
            };
            let confirm = storage.confirm == Some(which);
            let enabled = !browser || matches!(storage.bytes,Some(Ok(n)) if n>0);
            let button = text_button(
                item_id("clear", key),
                ui.label(if confirm {
                    "preferences.confirm"
                } else {
                    "common.clear"
                }),
                p,
                confirm,
            )
            .when(!enabled, |d| d.opacity(0.45))
            .when(enabled, |d| {
                d.cursor_pointer()
                    .tab_stop(true)
                    .on_click(cx.listener(move |v, _, _, cx| {
                        if v.preferences.storage.confirm == Some(which) {
                            v.preferences.storage.confirm = None;
                            if browser {
                                v.measure_cache(true, cx);
                            } else {
                                v.send("clearHistory", Value::Null, cx);
                            }
                        } else {
                            v.preferences.storage.confirm = Some(which);
                        }
                        v.preferences.dirty.set(true);
                        cx.notify();
                    }))
            });
            div()
                .id(item_id("storage", key))
                .anchor_scroll(self.search_anchor(key))
                .flex()
                .items_center()
                .flex_wrap()
                .gap_2()
                .py_3()
                .border_b_1()
                .border_color(p.line)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .flex_1()
                        .min_w(px(160.))
                        .child(ui.label(key))
                        .child(div().text_size(px(12.)).text_color(p.muted).child(info)),
                )
                .when(confirm, |d| {
                    d.child(
                        text_button(
                            item_id("cancel-clear", key),
                            ui.label("common.cancel"),
                            p,
                            false,
                        )
                        .cursor_pointer()
                        .tab_stop(true)
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.reset_confirmation();
                            v.preferences.dirty.set(true);
                            cx.notify();
                        })),
                    )
                })
                .child(button)
        };
        div()
            .flex()
            .flex_col()
            .child(self.settings_heading("folder", ui.label("settings.nav.storage"), false))
            .child(clear(Clear::Browser))
            .child(
                div()
                    .mt_2()
                    .text_size(px(12.))
                    .text_color(p.muted)
                    .child(ui.label("preferences.cacheHelp")),
            )
            .child(clear(Clear::History))
            .child(self.transfer_settings(cx))
    }
}
