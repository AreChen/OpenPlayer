use super::*;
use crate::player::{
    player_view::quick_open::address::input_field,
    widgets::{item_id, text_button},
};
use gpui::{Div, FontWeight, MouseButton, Window, div, px};
use openplayer_plugin_sdk::Placement;

impl PlayerView {
    pub(in crate::player::player_view) fn guest_panel(
        &mut self,
        now: Duration,
        reduced: bool,
        window: &mut Window,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let view = self.plugins.view.as_mut()?;
        let devices = vec![if locale::resolve_language(&self.ui.language) == "zh-CN" {
            "自动".to_string()
        } else {
            "Auto".to_string()
        }];
        #[cfg(windows)]
        let devices = {
            let mut list = devices;
            if let Some(Ok(adapters)) = &self.plugins.compute_adapters {
                list.extend(
                    adapters
                        .iter()
                        .enumerate()
                        .map(|(index, gpu)| format!("{} · {} {}", index + 1, gpu.name, gpu.pci)),
                );
            }
            list
        };
        let palette = self.palette;
        let frame = view.entrance.frame(Some(&()), now, reduced, window);
        let viewport = window.viewport_size();
        let side = view.spec.placement != Placement::Panel;
        let bottom = view.spec.placement == Placement::QuickPanel;
        let overlay = view.spec.placement == Placement::Overlay;
        let detached = view.spec.placement == Placement::Window;
        let width = (viewport.width - px(24.))
            .min(px(if side { 366. } else { 430. }))
            .max(px(120.));
        let height = if detached {
            viewport.height
        } else {
            (viewport.height - px(124.)).max(px(108.))
        };
        let mut body = div()
            .id("guest-content")
            .flex()
            .flex_col()
            .gap_2()
            .min_h_0()
            .overflow_y_scroll();
        let busy = view.working || view.job.is_some();
        let mut buttons = Vec::new();
        for component in view
            .controls
            .visible(&view.components)
            .map(Some)
            .chain(std::iter::once(None))
        {
            if !matches!(component, Some(Component::Button { .. })) && !buttons.is_empty() {
                body = body.child(
                    div()
                        .flex_none()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .children(std::mem::take(&mut buttons)),
                );
            }
            match component {
                Some(Component::Control(c)) => {
                    body = body.child(
                        controls::Controls {
                            target: controls::Target::Guest,
                            form: &view.controls,
                            devices: &devices,
                            palette,
                            busy,
                            cx,
                        }
                        .render(c),
                    );
                }
                Some(Component::Label { text }) => {
                    body = body.child(
                        div()
                            .flex_none()
                            .text_color(palette.muted)
                            .child(text.clone()),
                    )
                }
                Some(Component::Input { id, label, .. }) => {
                    body = body.child(
                        div()
                            .flex_none()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_color(palette.muted)
                                    .text_size(px(12.))
                                    .child(label.clone()),
                            )
                            .child(
                                div()
                                    .h(px(33.))
                                    .flex()
                                    .min_w_0()
                                    .rounded(px(9.))
                                    .border_1()
                                    .border_color(palette.line)
                                    .bg(palette.control)
                                    .child(input_field(view.inputs.get(id)?, None, palette, cx)),
                            ),
                    );
                }
                Some(Component::Button { id, label, primary }) => {
                    let id = id.clone();
                    buttons.push(
                        text_button(
                            item_id("view-button", &id),
                            label.clone(),
                            palette,
                            *primary,
                        )
                        .max_w_full()
                        .overflow_hidden()
                        .when(!busy, |button| {
                            button
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.guest_event(ViewEvent::Click { id: id.clone() }, cx)
                                }))
                        }),
                    );
                }
                Some(Component::Row { id, label, detail }) => {
                    let id = id.clone();
                    body = body.child(
                        div()
                            .id(item_id("view-item", &id))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_3()
                            .py_2()
                            .rounded(px(9.))
                            .bg(palette.control)
                            .hover(|el| el.bg(palette.accent_soft))
                            .child(div().flex_1().min_w_0().truncate().child(label.clone()))
                            .child(
                                div()
                                    .max_w(px(112.))
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(palette.muted)
                                    .child(detail.clone()),
                            )
                            .when(!busy, |row| {
                                row.cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.guest_event(ViewEvent::Click { id: id.clone() }, cx)
                                    }))
                            }),
                    );
                }
                None => {}
            }
        }
        let panel = div()
            .id("guest-panel")
            .absolute()
            .right(if side {
                px(12.)
            } else {
                (viewport.width - width) * 0.5
            })
            .when(bottom, |el| el.bottom(px(96. - frame.target().y_px())))
            .when(!bottom, |el| el.top(px(46. + frame.target().y_px())))
            .w(width)
            .max_h(height)
            .when(detached, |el| el.top_0().right_0().w_full().h_full())
            .opacity(frame.target().alpha().clamp(0., 1.))
            .overflow_hidden()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .rounded(px(16.))
            .when(detached, |el| el.rounded_none())
            .bg(if overlay {
                gpui::Rgba {
                    a: 0.78,
                    ..palette.strong
                }
            } else {
                palette.strong
            })
            .border_1()
            .border_color(palette.line)
            .text_size(px(13.))
            .text_color(palette.text)
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(16.))
                            .child(view.title.clone()),
                    )
                    .child(
                        text_button("close-guest", self.ui.label("common.close"), palette, false)
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.plugins.view = None;
                                cx.notify();
                            })),
                    ),
            )
            .child(body)
            .when_some(view.notice.as_ref(), |el, message| {
                el.child(
                    div()
                        .max_h(px(64.))
                        .overflow_hidden()
                        .text_color(palette.accent)
                        .child(message.clone()),
                )
            })
            .when_some(view.job.as_ref(), |el, work| {
                let value = work.progress.load(Ordering::Relaxed);
                el.when(value > 0, |el| {
                    el.child(controls::progress("work", &view.title, value, palette))
                })
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(if value == 0 {
                            format!("{}…", self.ui.label("common.loading"))
                        } else {
                            format!("{value}%")
                        })
                        .child(
                            text_button(
                                "cancel-guest-job",
                                self.ui.label("common.cancel"),
                                palette,
                                false,
                            )
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(work) =
                                    this.plugins.view.as_ref().and_then(|v| v.job.as_ref())
                                {
                                    work.cancelled.store(true, Ordering::Relaxed);
                                }
                                cx.notify();
                            })),
                        ),
                )
            });
        Some(div().absolute().inset_0().child(panel))
    }
}
