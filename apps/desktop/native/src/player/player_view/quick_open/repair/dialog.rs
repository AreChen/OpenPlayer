use gpui::{Context, Div, FontWeight, MouseButton, Rgba, Window, div, prelude::*, px};

use super::{PlayerView, Repair};
#[cfg(all(test, windows))]
use crate::player::player_view::cadence_probe::package_drop::marker;
use crate::player::{theme::icon, widgets::text_button};

impl PlayerView {
    pub(in crate::player::player_view::quick_open) fn favorite_repair_dialog(
        &self,
        repair: &Repair,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let palette = self.palette;
        let label = |key| self.ui.label(key);
        let size = window.viewport_size();
        let busy = repair.checking.is_some();
        let title = div()
            .flex()
            .items_center()
            .gap_2()
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(px(16.))
            .child(icon("info", palette.warning, 17.))
            .child(label("media.quickOpen.repair"));
        let body = div()
            .id("favorite-repair-preview")
            .overflow_y_scroll()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_2()
            .text_size(px(13.))
            .text_color(palette.muted);
        let body = if let Some(preview) = &repair.preview {
            body.child(
                label("media.quickOpen.reviewRepairs")
                    .replace("{count}", &preview.changes.len().to_string()),
            )
            .children(preview.changes.iter().map(|(from, to)| {
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_2()
                    .bg(palette.control)
                    .rounded(px(7.))
                    .child(from.to_string_lossy().into_owned())
                    .child(
                        div()
                            .text_color(palette.accent)
                            .child(format!("→ {}", to.display())),
                    )
            }))
        } else {
            body.child(label("media.quickOpen.repairHint"))
                .child(
                    div()
                        .flex_none()
                        .p_2()
                        .bg(palette.control)
                        .rounded(px(7.))
                        .text_color(palette.text)
                        .child(repair.original.to_string_lossy().into_owned()),
                )
                .when_some(repair.message, |body, key| {
                    body.child(div().text_color(palette.warning).child(label(key)))
                })
                .when(!busy, |body| {
                    body.child(
                        text_button(
                            "favorite-locate",
                            label("media.quickOpen.locateFile"),
                            palette,
                            true,
                        )
                        .cursor_pointer()
                        .on_click(cx.listener(|view, _, _, cx| view.pick_replacement(false, cx))),
                    )
                    .child(
                        text_button(
                            "favorite-match",
                            label("media.quickOpen.matchFolder"),
                            palette,
                            false,
                        )
                        .cursor_pointer()
                        .on_click(cx.listener(|view, _, _, cx| view.pick_replacement(true, cx))),
                    )
                })
        };
        let actions = div()
            .flex_none()
            .flex()
            .items_center()
            .gap_2()
            .when(busy, |row| row.child(label("common.loading")))
            .when(!busy && repair.preview.is_none(), |row| {
                row.child(
                    text_button(
                        "favorite-retry",
                        label("media.quickOpen.recheck"),
                        palette,
                        false,
                    )
                    .cursor_pointer()
                    .on_click(cx.listener(|view, _, _, cx| view.show_quick_media_favorites(cx))),
                )
            })
            .child(div().flex_1())
            .child(
                text_button("favorite-cancel", label("common.cancel"), palette, false)
                    .cursor_pointer()
                    .on_click(cx.listener(|view, _, _, cx| view.close_favorite_repair(cx))),
            )
            .when(!busy, |row| {
                row.when_some(repair.preview.as_ref(), |row, preview| {
                    let target = preview.destination.clone();
                    let confirm =
                        text_button("favorite-confirm", label("common.confirm"), palette, true)
                            .cursor_pointer()
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.check_replacement(target.clone(), true, cx);
                            }));
                    #[cfg(all(test, windows))]
                    let confirm = confirm.child(marker("browser-repair-confirm"));
                    row.child(confirm)
                })
            });
        #[cfg(all(test, windows))]
        let actions = actions.child(marker("browser-repair"));
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .occlude()
            .bg(Rgba {
                a: 0.6,
                ..palette.strong
            })
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_4()
                    .w((size.width - px(32.)).min(px(560.)))
                    .max_h((size.height - px(32.)).min(px(520.)))
                    .bg(Rgba {
                        a: 1.,
                        ..palette.surface
                    })
                    .text_color(palette.text)
                    .border_1()
                    .border_color(palette.line)
                    .rounded(px(14.))
                    .shadow_lg()
                    .child(title)
                    .child(body)
                    .child(actions),
            )
    }
}
