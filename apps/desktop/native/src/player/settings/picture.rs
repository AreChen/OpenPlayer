use super::*;
use crate::player::picture::Picture;
use gpui::{Pixels, Size};

const INSET: Pixels = px(10.);
const PADDING: Pixels = px(12.);
const SIDE_WIDTH: Pixels = px(326.);

pub(super) struct PicturePanel {
    width: Pixels,
    max_height: Pixels,
    bottom: bool,
}

impl PicturePanel {
    pub(super) fn fit(viewport: Size<Pixels>) -> Self {
        let width = (viewport.width - INSET * 2.).max(px(0.));
        let height = (viewport.height - INSET * 2.).max(px(0.));
        // A full-height sidebar would cover most of a portrait video.
        let bottom = width < SIDE_WIDTH * 2.;
        Self {
            width: if bottom { width } else { SIDE_WIDTH },
            max_height: if bottom { height * 0.5 } else { height },
            bottom,
        }
    }

    pub(super) fn content_width(&self) -> Pixels {
        (self.width - PADDING * 2. - px(2.)).max(px(0.))
    }
}

impl PlayerView {
    pub(super) fn picture_panel(
        &self,
        panel: PicturePanel,
        content: Div,
        motion: Frame,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.palette;
        let ui = &self.ui;
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap_2()
            .p_2()
            .border_b_1()
            .border_color(p.line)
            .child(
                text_button_content(
                    "picture-back",
                    self.display_label("settings.title"),
                    p,
                    false,
                )
                .cursor_pointer()
                .tab_stop(true)
                .on_click(cx.listener(|v, _, _, cx| v.sync_settings_window(cx))),
            )
            .child(tooltip(
                div()
                    .id("picture-title")
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(ui.label("settings.nav.picture")),
                ui.label("settings.picture.description"),
                p,
            ))
            .child(command(
                text_button("picture-done", ui.label("settings.picture.done"), p, true),
                "closeSettings",
                Value::Null,
                true,
                cx,
            ));
        let body = div()
            .id("picture-adjustments")
            .min_h_0()
            .min_w_0()
            .overflow_y_scroll()
            .restrict_scroll_to_axis()
            .px(PADDING)
            .py_2()
            .child(
                content
                    .relative()
                    .top(px(motion.target().y_px()))
                    .opacity(motion.target().alpha()),
            );
        div()
            .absolute()
            .inset_0()
            .overflow_hidden()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|v, _, _, cx| v.send("closeSettings", Value::Null, cx)),
            )
            .child(
                div()
                    .absolute()
                    .right(INSET)
                    .when(panel.bottom, |d| d.bottom(INSET))
                    .when(!panel.bottom, |d| d.top(INSET))
                    .flex()
                    .flex_col()
                    .w(panel.width)
                    .max_h(panel.max_height)
                    .overflow_hidden()
                    .rounded(px(14.))
                    .bg(p.transport)
                    .border_1()
                    .border_color(p.line)
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(header)
                    .child(body),
            )
    }

    fn picture_choice(
        &self,
        key: &'static str,
        next: Picture,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let current = self.picture();
        let active = match key {
            "reset" => false,
            _ => current.levels == next.levels,
        };
        text_button(
            item_id("picture-choice", key),
            self.ui.label(&format!("settings.picture.{key}")),
            self.palette,
            active,
        )
        .cursor_pointer()
        .on_click(cx.listener(move |v, _, _, cx| v.change_picture(next, cx)))
    }

    pub(super) fn picture_settings(
        &self,
        entries: &[entries::Entry],
        narrow: bool,
        cx: &Context<Self>,
    ) -> Div {
        let ui = &self.ui;
        let pal = self.palette;
        let current = self.picture();
        let choices = || div().flex().flex_wrap().items_center().gap_1();
        let overlay = self.adjusting_picture();
        let reset = || self.picture_choice("reset", Picture::default(), cx);
        div()
            .flex()
            .flex_col()
            .gap_3()
            .when(!overlay, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .items_center()
                        .justify_between()
                        .child(self.group_heading("tracks", ui.label("settings.nav.picture")))
                        .child(
                            choices()
                                .when(
                                    !self.inline_settings() && ui.loaded && !ui.audio_only,
                                    |row| {
                                        row.child(
                                            text_button(
                                                "adjust-overlay",
                                                ui.label("preferences.inlinePicture"),
                                                pal,
                                                false,
                                            )
                                            .cursor_pointer()
                                            .tab_stop(true)
                                            .on_click(
                                                cx.listener(|v, _, _, cx| {
                                                    v.adjust_picture_in_player(cx)
                                                }),
                                            ),
                                        )
                                    },
                                )
                                .child(reset()),
                        ),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(pal.muted)
                        .child(ui.label("settings.picture.description")),
                )
            })
            .child(
                choices()
                    .children(
                        [
                            ("standard", [0; 6]),
                            ("vivid", [0, 8, 15, 0, 0, 20]),
                            ("soft", [0, -8, -6, 0, 5, 0]),
                        ]
                        .into_iter()
                        .map(|(name, levels)| {
                            self.picture_choice(name, Picture { levels, ..current }, cx)
                        }),
                    )
                    .when(overlay, |d| d.child(reset())),
            )
            .child(
                div().flex().flex_col().children(
                    entries
                        .iter()
                        .filter(|r| r.section == Section::Picture && r.owner.is_none())
                        .map(|r| self.preference_row(r, narrow, cx)),
                ),
            )
            .when_some(self.picture_output(), |d, label| {
                d.child(
                    div()
                        .text_color(pal.accent)
                        .text_size(px(12.))
                        .child(format!("{}  {label}", ui.label("settings.picture.output"))),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::size;

    #[test]
    fn picture_controls_keep_half_the_viewport_clear() {
        for (w, h, bottom) in [
            (340., 360., true),
            (405., 720., true),
            (672., 360., false),
            (1280., 720., false),
        ] {
            let panel = PicturePanel::fit(size(px(w), px(h)));
            assert_eq!(panel.bottom, bottom);
            assert!(panel.width + INSET * 2. <= px(w));
            assert!(panel.max_height + INSET * 2. <= px(h));
            assert!(panel.width <= px(w / 2.) || panel.max_height <= px(h / 2.));
            assert!(panel.content_width() >= px(290.));
        }
    }
}
