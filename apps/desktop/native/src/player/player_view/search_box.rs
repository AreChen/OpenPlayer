use super::{
    PlayerView,
    quick_open::address::{AddressInput, input_field},
};
use crate::player::{search::Query, theme::icon, widgets::icon_button};
use gpui::{Context, Div, Entity, Subscription, div, prelude::*, px};

pub(in crate::player) struct SearchBox {
    input: Entity<AddressInput>,
    _changed: Subscription,
    pub(in crate::player) query: Query,
}

impl SearchBox {
    pub(super) fn new(market: bool, cx: &mut Context<PlayerView>) -> Self {
        let input = AddressInput::inline(String::new(), cx);
        let changed = cx.observe(&input, move |view, input, cx| {
            if let Some(text) = input.read(cx).unmarked_text() {
                let field = if market {
                    &mut view.market_search
                } else {
                    &mut view.settings_search
                };
                field.query = Query::new(text);
                if !market {
                    view.reset_confirmation();
                    view.preferences.dirty.set(true);
                }
                cx.notify();
            }
        });
        Self {
            input,
            _changed: changed,
            query: Query::default(),
        }
    }
}

impl PlayerView {
    pub(in crate::player) fn search_box(&self, market: bool, cx: &Context<Self>) -> Div {
        let field = if market {
            &self.market_search
        } else {
            &self.settings_search
        };
        let p = self.palette;
        let placeholder = if market {
            "search.plugins"
        } else {
            "search.settings"
        };
        div()
            .flex()
            .items_center()
            .flex_1()
            .min_w_0()
            .h(px(34.))
            .pl_2()
            .pr_1()
            .rounded(px(9.))
            .border_1()
            .border_color(p.line)
            .bg(p.strong)
            .child(icon("search", p.accent, 15.))
            .child(input_field(
                &field.input,
                Some(self.ui.label(placeholder)),
                p,
                cx,
            ))
            .when(!field.input.read(cx).text().is_empty(), |d| {
                d.child(
                    icon_button(
                        if market {
                            "clear-market"
                        } else {
                            "clear-settings"
                        },
                        "close",
                        p,
                        false,
                    )
                    .on_click(cx.listener(move |v, _, window, cx| {
                        let slot = if market {
                            &mut v.market_search
                        } else {
                            &mut v.settings_search
                        };
                        *slot = SearchBox::new(market, cx);
                        v.preferences.dirty.set(true);
                        slot.input.update(cx, |input, cx| input.focus(window, cx));
                        cx.notify();
                    })),
                )
            })
    }
    pub(super) fn focus_settings_search(&mut self, w: &mut gpui::Window, cx: &mut Context<Self>) {
        self.settings_search
            .input
            .update(cx, |input, cx| input.focus(w, cx));
    }
    pub(super) fn leave_settings_filter(
        &mut self,
        w: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.clear_search_focus(w, cx) {
            w.focus(&self.focus, cx);
        } else if self.preferences.modified {
            self.preferences.modified = false;
        } else {
            return false;
        }
        self.preferences.dirty.set(true);
        cx.notify();
        true
    }
    pub(in crate::player) fn clear_search_focus(
        &mut self,
        window: &gpui::Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.settings_in(window) {
            return false;
        }
        let market = self.market_search.input.read(cx).is_focused(window);
        if market {
            self.market_search = SearchBox::new(true, cx);
        } else if self.settings_search.input.read(cx).is_focused(window)
            || !self.settings_search.query.is_empty()
        {
            self.settings_search = SearchBox::new(false, cx);
        } else {
            return false;
        }
        cx.notify();
        true
    }
}

#[cfg(all(test, windows))]
pub(super) async fn probe_search_boxes(
    window: gpui::WindowHandle<PlayerView>,
    cx: &mut gpui::AsyncApp,
) -> anyhow::Result<()> {
    use super::quick_open::address::type_query;
    for (market, key, target) in [
        (true, "inspector", "Inspector"),
        (false, "whms", "无痕模式"),
    ] {
        let field = window.update(cx, |v, _, _| {
            if market {
                v.market_search.input.clone()
            } else {
                v.settings_search.input.clone()
            }
        })?;
        type_query(window, cx, field, key).await?;
        let matched = window.update(cx, |v, w, cx| {
            let search = if market {
                &v.market_search
            } else {
                &v.settings_search
            };
            let ok = !search.query.is_empty() && search.query.matches(target);
            v.clear_search_focus(w, cx);
            v.focus.focus(w, cx);
            ok
        })?;
        anyhow::ensure!(matched, "Search did not match {target}");
    }
    eprintln!("CADENCE keyboard market=inspector settings=whms");
    Ok(())
}

pub(super) fn picker_search(
    input: &Entity<AddressInput>,
    placeholder: gpui::SharedString,
    p: crate::player::theme::Palette,
    cx: &Context<PlayerView>,
) -> Div {
    div()
        .flex()
        .items_center()
        .h(px(32.))
        .px_2()
        .rounded(px(8.))
        .bg(p.control)
        .child(icon("search", p.muted, 14.))
        .child(input_field(input, Some(placeholder), p, cx))
}
