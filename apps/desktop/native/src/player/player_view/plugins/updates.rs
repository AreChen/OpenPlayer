use std::sync::Arc;

use gpui::{Context, Div, div, prelude::*, px};
use openplayer_plugin_sdk::PluginManifest;
use serde_json::json;

use super::{PlayerView, settings::METADATA_LABEL_WIDTH};
use crate::{
    player::{
        theme::icon,
        widgets::{button_feedback, command, item_id, text_button, tooltip},
    },
    plugins::{PluginRegistry, PluginUpdate},
};

pub(super) enum UpdateStatus {
    Checking,
    Current,
    Available(Box<PluginUpdate>),
    Installing,
    Updated,
    Failed(String),
}

impl PlayerView {
    pub(super) fn plugin_repository_controls(
        &self,
        manifest: &PluginManifest,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let source = manifest.repository.as_ref()?;
        let palette = self.palette;
        let url = source.url();
        let id = manifest.id.as_str();
        let status = self.plugins.updates.get(id);
        let update_button = match status {
            Some(UpdateStatus::Available(candidate)) => command(
                text_button(
                    item_id("plugin-update", id),
                    self.ui
                        .label("plugins.updateVersion")
                        .replace("{version}", &candidate.version),
                    palette,
                    true,
                ),
                "installPluginUpdate",
                json!(id),
                !self.plugins.busy,
                cx,
            ),
            Some(UpdateStatus::Checking | UpdateStatus::Installing) => text_button(
                item_id("plugin-update", id),
                self.ui.label("plugins.working"),
                palette,
                false,
            )
            .opacity(0.6),
            _ => command(
                text_button(
                    item_id("plugin-update", id),
                    self.ui.label("plugins.checkUpdate"),
                    palette,
                    false,
                ),
                "checkPluginUpdate",
                json!(id),
                !self.plugins.busy,
                cx,
            ),
        }
        .px_2()
        .text_size(px(12.));
        let note = match status {
            Some(UpdateStatus::Current) => Some((
                self.ui.label("plugins.currentVersion").to_string(),
                palette.muted,
            )),
            Some(UpdateStatus::Updated) => {
                Some((self.ui.label("plugins.updated").to_string(), palette.accent))
            }
            Some(UpdateStatus::Failed(error)) => Some((error.clone(), palette.danger)),
            _ => None,
        };
        Some(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_1()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .min_w_0()
                                .gap_1()
                                .child(
                                    div()
                                        .flex_none()
                                        .w(METADATA_LABEL_WIDTH)
                                        .text_size(px(11.))
                                        .text_color(palette.muted)
                                        .child(self.ui.label("plugins.repository")),
                                )
                                .child(tooltip(
                                    button_feedback(
                                        div()
                                            .id(item_id("plugin-repository", id))
                                            .rounded(px(6.))
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .min_w_0()
                                            .px_1()
                                            .py_1()
                                            .text_size(px(12.))
                                            .text_color(palette.accent)
                                            .child(
                                                div().min_w_0().truncate().child(format!(
                                                    "{}/{}",
                                                    source.owner, source.name
                                                )),
                                            )
                                            .child(icon("externalLink", palette.accent, 12.)),
                                        palette,
                                    )
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url))),
                                    self.ui.label("plugins.openRepository"),
                                    palette,
                                )),
                        )
                        .child(update_button),
                )
                .when_some(note, |el, (text, color)| {
                    el.child(div().text_size(px(12.)).text_color(color).child(text))
                }),
        )
    }

    pub(in crate::player::player_view) fn request_plugin_update(
        &mut self,
        id: &str,
        install: bool,
        cx: &mut Context<Self>,
    ) {
        if self.plugins.busy {
            return;
        }
        let Some(registry) = self.plugins.registry.clone() else {
            return;
        };
        if registry
            .plugin(id)
            .and_then(|manifest| manifest.repository.as_ref())
            .is_none()
        {
            return;
        }
        if install {
            if matches!(
                self.plugins.updates.get(id),
                Some(UpdateStatus::Available(_))
            ) && let Some(UpdateStatus::Available(candidate)) = self.plugins.updates.remove(id)
            {
                self.install_plugin_update(id.to_owned(), *candidate, registry, cx);
            }
        } else if !matches!(
            self.plugins.updates.get(id),
            Some(UpdateStatus::Checking | UpdateStatus::Installing)
        ) {
            self.check_plugin_update(id.to_owned(), registry, cx);
        }
    }

    fn check_plugin_update(
        &mut self,
        id: String,
        registry: Arc<PluginRegistry>,
        cx: &mut Context<Self>,
    ) {
        self.plugins
            .updates
            .insert(id.clone(), UpdateStatus::Checking);
        let snapshot = registry.clone();
        let requested = id.clone();
        let task = cx
            .background_executor()
            .spawn(async move { registry.check_update(&requested) });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |view, cx| {
                if view
                    .plugins
                    .registry
                    .as_ref()
                    .is_some_and(|registry| Arc::ptr_eq(registry, &snapshot))
                {
                    let status = match result {
                        Ok(Some(candidate)) => UpdateStatus::Available(Box::new(candidate)),
                        Ok(None) => UpdateStatus::Current,
                        Err(error) => UpdateStatus::Failed(format!("{error:#}")),
                    };
                    view.plugins.updates.insert(id, status);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn install_plugin_update(
        &mut self,
        id: String,
        candidate: PluginUpdate,
        registry: Arc<PluginRegistry>,
        cx: &mut Context<Self>,
    ) {
        self.plugins.busy = true;
        self.plugins
            .updates
            .insert(id.clone(), UpdateStatus::Installing);
        let directory = self.controller.plugin_directory();
        let requested = id.clone();
        let progress = self.begin_install(&id, cx);
        let task = cx.background_executor().spawn(async move {
            registry.install_update_with_progress(&requested, &candidate, &directory, &progress)?;
            let reloaded = PluginRegistry::load(&directory);
            anyhow::ensure!(
                reloaded
                    .plugin(&requested)
                    .is_some_and(|manifest| manifest.version == candidate.version),
                "The updated plugin was unavailable after reloading"
            );
            Ok::<_, anyhow::Error>(reloaded)
        });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |view, cx| {
                view.plugins.busy = false;
                view.end_install();
                let status = match result {
                    Ok(registry) => {
                        view.replace_plugin_registry(registry, cx);
                        UpdateStatus::Updated
                    }
                    Err(error) => UpdateStatus::Failed(format!("{error:#}")),
                };
                view.plugins.updates.insert(id, status);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
