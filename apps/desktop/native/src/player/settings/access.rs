use super::*;
use gpui::KeyDownEvent;
use openplayer_isolation::AccessMode;

impl PlayerView {
    // All entry points, including search, keyboard selection and undo, use
    // this handler. The only positive answer is the explicit second button.
    pub(super) fn request_media_access(
        &mut self,
        full: Option<bool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(full) = full else {
            return false;
        };
        if crate::distribution::current().requires_media_sandbox()
            || !self.settings_in(window)
            || self.preferences.confirming_access
            || self.controller.media_access.full_requested() == full
        {
            return false;
        }
        if !full {
            let saved = self.controller.save_media_access(AccessMode::Sandbox);
            cx.notify();
            return saved;
        }

        self.preferences.confirming_access = true;
        let parent = window.window_handle();
        let settings_window = self.preferences.window;
        let answer = crate::player::widgets::confirm_action(
            window,
            cx,
            self.palette,
            self.ui.label("settings.access.fullTitle"),
            self.ui.label(if cfg!(target_os = "linux") {
                "settings.access.linuxFullBody"
            } else {
                "settings.access.fullBody"
            }),
            self.ui.label("settings.access.cancel"),
            self.ui.label("settings.access.allow"),
        );
        cx.spawn(async move |owner, cx| {
            let allowed = answer.await;
            let _ = owner.update(cx, |v, cx| {
                v.preferences.confirming_access = false;
                if allowed
                    && v.ui.settings.is_some()
                    && v.preferences.window == settings_window
                    && settings_window.is_none_or(|handle| handle == parent)
                    && v.controller.save_media_access(AccessMode::FullAccess)
                {
                    v.restart_for_access(cx);
                }
                v.preferences.invalidate();
                cx.notify();
            });
        })
        .detach();
        false
    }

    // This notice is part of the player overlay, never a modal dialog on
    // launch. The acknowledgement cannot opt a user into full access.
    pub(in crate::player) fn access_notice(&self, window: &Window, cx: &Context<Self>) -> Div {
        let p = self.palette;
        let ui = &self.ui;
        let viewport = window.viewport_size();
        let width = (f32::from(viewport.width) - 24.).clamp(150., 384.);
        let height = (f32::from(viewport.height) - 64.).max(80.);
        let warning = self.controller.media_access.status();
        let tone = if warning.is_some() {
            p.warning
        } else {
            p.accent
        };
        let ack = ui.label("settings.access.ack");
        div()
            .absolute()
            .top(px(52.))
            .right(px(12.))
            .w(px(width))
            .rounded(px(p.radius + 4.))
            .bg(p.strong)
            .shadow_lg()
            .border_1()
            .border_color(p.line)
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .id("media-access-notice")
                    .max_h(px(height))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(icon("info", tone, 16.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(14.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text)
                                    .child(ui.label("settings.access.sandboxTitle")),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(13.))
                            .line_height(px(19.))
                            .text_color(p.muted)
                            .child(ui.label(warning.unwrap_or(
                                if crate::distribution::current().requires_media_sandbox() {
                                    "settings.about.flatpakSandbox"
                                } else if cfg!(target_os = "linux") {
                                    "settings.access.linuxSandboxBody"
                                } else {
                                    "settings.access.sandboxBody"
                                },
                            ))),
                    )
                    .child(
                        div().flex_none().flex().justify_end().child(
                            text_button("dismiss-access-notice", ack.clone(), p, true)
                                .tab_stop(true)
                                .aria_label(ack)
                                .cursor_pointer()
                                .focus_visible(move |s| s.border_color(p.focus))
                                .on_key_down(cx.listener(|v, e: &KeyDownEvent, _, cx| {
                                    if matches!(
                                        e.keystroke.key.as_str(),
                                        "enter" | "space" | "escape"
                                    ) {
                                        cx.stop_propagation();
                                        v.controller.dismiss_access_notice();
                                        cx.notify();
                                    }
                                }))
                                .on_click(cx.listener(|v, _, _, cx| {
                                    cx.stop_propagation();
                                    v.controller.dismiss_access_notice();
                                    cx.notify();
                                })),
                        ),
                    ),
            )
    }
}
