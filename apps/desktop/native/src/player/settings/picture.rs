use super::*;
use crate::player::picture::{CHANNELS, Mapping, Picture};

impl PlayerView {
    fn picture_choice(
        &self,
        key: &'static str,
        next: Picture,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let current = self.picture();
        let active = match key {
            "hdrAuto" | "sdr" => next.sdr_only == current.sdr_only,
            "auto" | "hable" | "reinhard" => next.mapping == current.mapping,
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

    pub(super) fn picture_settings(&self, cx: &Context<Self>) -> Div {
        let ui = &self.ui;
        let pal = self.palette;
        let current = self.picture();
        let choices = || div().flex().flex_wrap().items_center().gap_1();
        let group = |name: &str| {
            let key = format!("settings.picture.{name}");
            div()
                .id(item_id("picture", name))
                .anchor_scroll(self.search_anchor(&key))
                .flex()
                .flex_col()
                .gap_1()
                .child(div().text_size(px(13.)).child(ui.label(&key)))
        };
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .items_center()
                    .justify_between()
                    .child(heading(ui.label("settings.nav.picture"), pal))
                    .child(self.picture_choice("reset", Picture::default(), cx)),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(pal.muted)
                    .child(ui.label("settings.picture.description")),
            )
            .child(
                choices().children(
                    [
                        ("standard", [0; 6]),
                        ("vivid", [0, 8, 15, 0, 0, 20]),
                        ("soft", [0, -8, -6, 0, 5, 0]),
                    ]
                    .into_iter()
                    .map(|(name, levels)| {
                        self.picture_choice(name, Picture { levels, ..current }, cx)
                    }),
                ),
            )
            .children(CHANNELS.into_iter().enumerate().map(|(i, name)| {
                let val = current.levels[i];
                let min = Picture::min(i);
                group(name).child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(slider(
                            name,
                            (val - min) as f64,
                            (100 - min) as f64,
                            pal,
                            cx,
                        ))
                        .child(
                            div()
                                .w(px(36.))
                                .text_size(px(12.))
                                .text_color(pal.muted)
                                .text_right()
                                .child(val.to_string()),
                        ),
                )
            }))
            .child(
                group("hdr").child(
                    choices()
                        .child(self.picture_choice(
                            "hdrAuto",
                            Picture {
                                sdr_only: false,
                                ..current
                            },
                            cx,
                        ))
                        .child(self.picture_choice(
                            "sdr",
                            Picture {
                                sdr_only: true,
                                ..current
                            },
                            cx,
                        )),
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
            .child(
                group("mapping").child(
                    choices().children(
                        [Mapping::Auto, Mapping::Reinhard, Mapping::Hable]
                            .into_iter()
                            .map(|mapping| {
                                self.picture_choice(
                                    mapping.name(),
                                    Picture { mapping, ..current },
                                    cx,
                                )
                            }),
                    ),
                ),
            )
    }
}
