//! One countdown per episode. All delayed actions belong to the media
//! generation that scheduled them, including a slow remote resolution.
use super::*;
use crate::player::{theme::icon, widgets::text_button};
use gpui::{Div, FontWeight, MouseButton, Window, div, px};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Advance {
    Waiting,
    Counting(u8),
    Preparing,
    Cancelled,
}

impl Playing {
    fn at_credits(&self) -> bool {
        self.report.done
            || self.media.markers.as_ref().is_some_and(|m| {
                m.credits > 0
                    && m.credits < self.report.duration
                    && self.report.position >= m.credits
            })
    }
}

impl PlayerView {
    pub(super) fn catalog_autoplay_blocked(&self) -> bool {
        self.catalog_wall_active()
            || self.ui.queue.len() > 1
            || matches!(self.ui.loop_mode.as_str(), "one" | "all" | "off")
    }

    pub(super) fn update_next_episode(&mut self, blocked: bool, cx: &mut Context<Self>) {
        let Some(current) = &mut self.plugins.catalog_playback else {
            return;
        };
        if current.media.next.is_none() || current.advance == Advance::Cancelled {
            return;
        }
        if blocked || !current.at_credits() {
            if current.advance != Advance::Waiting {
                current.advance = Advance::Cancelled;
                cx.notify();
            }
            return;
        }
        if current.advance != Advance::Waiting || (!self.ui.advancing && !current.report.done) {
            return;
        }
        current.advance = Advance::Counting(6);
        let generation = current.generation;
        cx.notify();
        cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let again = view.update(cx, |view, cx| {
                    let blocked = view.catalog_autoplay_blocked();
                    let settings_overlay = view.inline_settings();
                    let Some(current) = &mut view.plugins.catalog_playback else {
                        return false;
                    };
                    let Advance::Counting(seconds) = current.advance else {
                        return false;
                    };
                    if current.generation != generation {
                        return false;
                    }
                    if blocked || !current.at_credits() {
                        current.advance = Advance::Cancelled;
                        cx.notify();
                        return false;
                    }
                    if (!current.report.done && !view.ui.advancing)
                        || view.picker_open
                        || view.quick_open.is_some()
                        || view.media_properties.is_some()
                        || settings_overlay
                        || view.ui.stream.is_some()
                    {
                        return true;
                    }
                    if seconds <= 1 {
                        view.start_next_episode(cx);
                        return false;
                    }
                    current.advance = Advance::Counting(seconds - 1);
                    cx.notify();
                    true
                });
                if !again.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
    }

    fn start_next_episode(&mut self, cx: &mut Context<Self>) {
        if self.catalog_autoplay_blocked() {
            return;
        }
        let Some(current) = &mut self.plugins.catalog_playback else {
            return;
        };
        let Some((id, _)) = current.media.next.clone() else {
            return;
        };
        if !matches!(current.advance, Advance::Counting(_)) {
            return;
        }
        current.advance = Advance::Preparing;
        let generation = current.generation;
        let plugin = current.plugin.clone();
        let store = current.media.store.clone();
        let network = current.media.network;
        let private = current.report.private || self.controller.private_session();
        let queue = current.media.queue.as_mut().map(std::mem::take);
        let next = cx.background_executor().spawn(async move {
            match queue {
                Some(ids) => prepare_ordered(&store, ids, network, private),
                None => prepare(&store, &id, false, network, "", private),
            }
        });
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = next.await;
            let _ = view.update(cx, |view, cx| {
                let allowed = view.controller.media_generation() == generation
                    && !view.catalog_autoplay_blocked()
                    && view
                        .plugins
                        .registry
                        .as_ref()
                        .is_some_and(|r| view.is_plugin_enabled(r, &plugin));
                let Some(current) = view
                    .plugins
                    .catalog_playback
                    .as_mut()
                    .filter(|p| p.generation == generation && p.advance == Advance::Preparing)
                else {
                    return;
                };
                current.advance = Advance::Cancelled;
                if allowed
                    && current.at_credits()
                    && let Err(error) =
                        result.and_then(|media| view.open_catalog_media(media, plugin, true, cx))
                {
                    view.plugins.message = Some(error.to_string());
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::player::player_view) fn next_episode_card(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<gpui::Stateful<Div>> {
        let current = self.plugins.catalog_playback.as_ref()?;
        let (_, title) = current.media.next.as_ref()?;
        let countdown = match current.advance {
            Advance::Counting(seconds) => format!("0:{seconds:02}"),
            Advance::Preparing => self.ui.label("common.loading").to_string(),
            _ => return None,
        };
        if self.catalog_autoplay_blocked() || self.inline_settings() || self.ui.stream.is_some() {
            return None;
        }
        let p = self.palette;
        let workspace = self.workspace_expanded();
        let bottom = if workspace {
            self.workspace_footer_height(window) + 16.
        } else {
            118.
        };
        let viewport = window.viewport_size();
        Some(
            div()
                .id("catalog-next")
                .absolute()
                .left(px(16.))
                .bottom(px(bottom).min((viewport.height - px(132.)).max(px(0.))))
                .w((viewport.width - px(32.)).min(px(312.)).max(px(1.)))
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .rounded(px(13.))
                .border_1()
                .border_color(p.accent_border)
                .bg(self.plugin_panel_background(&current.plugin))
                .shadow_md()
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_size(px(12.))
                        .text_color(p.accent)
                        .child(icon("next", p.accent, 14.))
                        .child(self.ui.label(if current.media.queue.is_some() {
                            "controls.nextVideo"
                        } else {
                            "plugins.upNext"
                        }))
                        .child(div().flex_1())
                        .child(countdown),
                )
                .child(
                    div()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title.clone()),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            text_button("cancel-next", self.ui.label("common.cancel"), p, false)
                                .cursor_pointer()
                                .on_click(cx.listener(|view, _, _, cx| {
                                    if let Some(current) = &mut view.plugins.catalog_playback {
                                        current.advance = Advance::Cancelled;
                                    }
                                    cx.notify();
                                })),
                        )
                        .when(current.advance != Advance::Preparing, |el| {
                            el.child(
                                text_button("play-next", self.ui.label("plugins.playNow"), p, true)
                                    .cursor_pointer()
                                    .on_click(
                                        cx.listener(|view, _, _, cx| view.start_next_episode(cx)),
                                    ),
                            )
                        }),
                ),
        )
    }
}
