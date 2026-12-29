//! Window-local, host-owned confirmation for sensitive actions.
use super::{Palette, icon, text_button};
use gpui::{
    App, Context, EventEmitter, FocusHandle, Focusable, FontWeight, KeyDownEvent, MouseButton,
    PromptButton, PromptLevel, PromptResponse, Render, Role, SharedString, Window, div, prelude::*,
    px,
};

/// Only the second button can authorize the pending operation. GPUI owns the
/// response channel and restores focus to the invoking window on dismissal.
pub(in crate::player) fn confirm_action(
    window: &mut Window,
    cx: &mut App,
    palette: Palette,
    title: SharedString,
    detail: SharedString,
    cancel: SharedString,
    accept: SharedString,
) -> impl Future<Output = bool> + use<> {
    let answer = (!window.has_active_prompt()).then(|| {
        // GPUI constructs the prompt synchronously. Keep the builder scoped
        // to this call so other windows never inherit this one's palette.
        cx.set_prompt_builder(move |_, title, detail, actions, handle, window, cx| {
            let view = cx.new(|cx| Confirmation {
                palette,
                title: title.to_owned(),
                detail: detail.unwrap_or_default().to_owned(),
                labels: std::array::from_fn(|i| actions[i].label().clone()),
                focus: [cx.focus_handle(), cx.focus_handle()],
            });
            handle.with_view(view, window, cx)
        });
        let response = window.prompt(
            PromptLevel::Warning,
            &title,
            Some(&detail),
            &[PromptButton::Cancel(cancel), PromptButton::Other(accept)],
            cx,
        );
        cx.reset_prompt_builder();
        response
    });
    async move {
        match answer {
            Some(response) => matches!(response.await, Ok(1)),
            None => false,
        }
    }
}

struct Confirmation {
    palette: Palette,
    title: String,
    detail: String,
    labels: [SharedString; 2],
    focus: [FocusHandle; 2],
}

impl EventEmitter<PromptResponse> for Confirmation {}

impl Focusable for Confirmation {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus[0].clone()
    }
}

fn answer_key(key: &str, held: bool, accept_focused: bool) -> Option<usize> {
    match key {
        "escape" => Some(0),
        "enter" | "space" if !held => Some(usize::from(accept_focused)),
        _ => None,
    }
}

impl Render for Confirmation {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let size = window.viewport_size();
        let buttons = self.labels.iter().enumerate().map(|(i, label)| {
            text_button(
                ("confirmation", i),
                label.clone(),
                p,
                self.focus[i].is_focused(window),
            )
            .role(Role::Button)
            .track_focus(&self.focus[i])
            .focus_visible(move |s| s.border_color(p.focus))
            .aria_label(label.clone())
            .max_w_full()
            .min_h(px(34.))
            .cursor_pointer()
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.stop_propagation();
                cx.emit(PromptResponse(i));
            }))
        });
        let panel = div()
            .id("confirmation-card")
            .role(Role::AlertDialog)
            .aria_label(self.title.clone())
            .w(px((f32::from(size.width) - 24.).clamp(1., 460.)))
            .max_h(px((f32::from(size.height) - 24.).max(1.)))
            .overflow_y_scroll()
            .bg(p.popup_surface())
            .rounded(px(p.radius + 6.))
            .border_1()
            .border_color(p.line)
            .shadow(p.elevation())
            .p_4()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_color(p.text)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(16.))
                    .line_height(px(22.))
                    .child(icon("info", p.warning, 18.))
                    .child(div().min_w_0().flex_1().child(self.title.clone())),
            )
            .child(
                div()
                    .my_3()
                    .text_size(px(14.))
                    .line_height(px(21.))
                    .text_color(p.text)
                    .child(self.detail.clone()),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap_2()
                    .children(buttons),
            );
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(p.overlay)
            .occlude()
            .cursor_default()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .capture_key_down(cx.listener(|v, e: &KeyDownEvent, window, cx| {
                cx.stop_propagation();
                window.prevent_default();
                let accept = v.focus[1].is_focused(window);
                let key = e.keystroke.key.as_str();
                if key == "tab" && !e.is_held {
                    window.focus(&v.focus[usize::from(!accept)], cx);
                } else if let Some(i) = answer_key(key, e.is_held, accept) {
                    cx.emit(PromptResponse(i));
                }
            }))
            .child(panel)
    }
}

#[cfg(test)]
mod tests {
    use super::answer_key;

    #[test]
    fn cancellation_is_default_and_repeated_keys_never_accept() {
        for key in ["enter", "space"] {
            assert_eq!(answer_key(key, false, false), Some(0));
            assert_eq!(answer_key(key, true, true), None);
            assert_eq!(answer_key(key, false, true), Some(1));
        }
        assert_eq!(answer_key("escape", false, true), Some(0));
        assert_eq!(answer_key("tab", false, false), None);
    }
}
