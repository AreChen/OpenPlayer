//! Window-local, host-rendered controls shared by preferences, quick panels and guests.
//! Keep drafts, focus and the open popup in the element tree, never in a plugin or
//! in playback state. Dismounting a panel drops its menus and subscriptions.
mod number;
use super::{
    PlayerView,
    quick_open::address::{AddressInput, input_field},
};
use crate::player::{
    motion,
    search::Query,
    theme::{Palette, icon},
    widgets::item_id,
};
use gpui::{
    Anchor, AnchoredPositionMode, App, Bounds, Context, Div, Entity, FocusHandle, FontWeight,
    KeyDownEvent, MouseButton, Pixels, RenderOnce, Role, ScrollHandle, SharedString, Stateful,
    WeakEntity, Window, anchored, deferred, div, point, prelude::*, px, size,
};
use gpui_ce_motion::{Easing, Motion, MotionState, Target, Transition};
pub(in crate::player) use number::{NumberControl, NumberState, Scale};
use openplayer_plugin_sdk::{SettingUi, SettingsDensity, SettingsVariant};
use std::{rc::Rc, time::Instant};

#[derive(Clone, Copy, Default)]
pub(in crate::player) struct Skin {
    radius: Option<u8>,
    compact: bool,
    variant: SettingsVariant,
}
impl Skin {
    pub(in crate::player) fn from_field(field: Option<&SettingUi>) -> Self {
        field
            .map(|f| Self {
                radius: f.radius,
                compact: f.density == SettingsDensity::Compact,
                variant: f.variant,
            })
            .unwrap_or_default()
    }
    pub(in crate::player) fn radius(self, normal: f32) -> gpui::Pixels {
        px(self.radius.map_or(normal, f32::from))
    }
    pub(in crate::player) fn surface(self, p: Palette) -> gpui::Rgba {
        match self.variant {
            SettingsVariant::Accent => p.accent_soft,
            SettingsVariant::Subtle => p.card,
            SettingsVariant::Standard => p.control,
        }
    }
    pub(in crate::player) fn compact(self) -> bool {
        self.compact
    }
}

type ToggleFn = Box<dyn Fn(&mut PlayerView, bool, &mut Window, &mut Context<PlayerView>)>;
#[derive(IntoElement)]
pub(in crate::player) struct Toggle {
    id: SharedString,
    label: SharedString,
    checked: bool,
    disabled: bool,
    p: Palette,
    owner: WeakEntity<PlayerView>,
    action: ToggleFn,
    skin: Skin,
}
impl Toggle {
    pub(in crate::player) fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        checked: bool,
        p: Palette,
        cx: &Context<PlayerView>,
        action: impl Fn(&mut PlayerView, bool, &mut Window, &mut Context<PlayerView>) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            checked,
            disabled: false,
            p,
            owner: cx.weak_entity(),
            action: Box::new(action),
            skin: Skin::default(),
        }
    }
    pub(in crate::player) fn skin(mut self, skin: Skin) -> Self {
        self.skin = skin;
        self
    }
    pub(in crate::player) fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl RenderOnce for Toggle {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = self.p;
        let on = self.checked;
        let state = window.use_keyed_state(item_id("toggle-motion", &self.id), cx, |_, cx| {
            (Instant::now(), MotionState::default(), cx.focus_handle())
        });
        let (pos, focus) = state.update(cx, |(clock, state, focus), cx| {
            let target = Target::default().x(if on { 1. } else { 0. });
            let frame = state.sample(
                Motion::new(target)
                    .initial(target)
                    .transition(Transition::Tween(
                        std::time::Duration::from_millis(135),
                        Easing::EaseOut,
                    )),
                clock.elapsed(),
                cx.reduce_motion(),
            );
            (
                motion::request_frame(frame, window).target().x_px(),
                focus.clone(),
            )
        });
        let w = if self.skin.compact { 32. } else { 36. };
        let h = if self.skin.compact { 18. } else { 21. };
        let active = focus.is_focused(window);
        let owner = self.owner;
        let action = self.action;
        let tint = if on {
            p.accent
        } else if self.skin.variant == SettingsVariant::Accent {
            p.accent_border
        } else {
            gpui::Rgba { a: 0.42, ..p.muted }
        };
        div()
            .id(item_id("toggle-shell", &self.id))
            .flex_none()
            .flex()
            .items_center()
            .p(px(2.))
            .rounded_full()
            .border_1()
            .border_color(if active {
                p.focus
            } else {
                gpui::Rgba::default()
            })
            .when(!self.disabled, |d| {
                d.hover(|d| d.bg(p.accent_muted)).cursor_pointer()
            })
            .when(self.disabled, |d| d.opacity(0.5))
            .child(
                gpui_base::Switch::new(self.id)
                    .track_focus(&focus)
                    .tab_stop(true)
                    .accessibility_label(self.label)
                    .checked(on)
                    .disabled(self.disabled)
                    .w(px(w))
                    .h(px(h))
                    .rounded(self.skin.radius(h / 2.))
                    .bg(tint)
                    .child(
                        div()
                            .relative()
                            .top(px(3.))
                            .left(px(3. + (w - h) * pos))
                            .size(px(h - 6.))
                            .rounded_full()
                            .bg(if on { p.on_accent } else { p.text }),
                    )
                    .on_change(move |value, _, window, cx| {
                        cx.stop_propagation();
                        let _ = owner.update(cx, |v, cx| action(v, value, window, cx));
                    }),
            )
    }
}

#[derive(Clone)]
pub(in crate::player) struct Choice {
    title: SharedString,
    glyph: Option<&'static str>,
    description: Option<SharedString>,
}
impl Choice {
    pub(in crate::player) fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            glyph: None,
            description: None,
        }
    }
    pub(in crate::player) fn icon(mut self, glyph: &'static str) -> Self {
        self.glyph = Some(glyph);
        self
    }
    pub(in crate::player) fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }
    pub(in crate::player) fn annotated(
        mut self,
        field: Option<&SettingUi>,
        value: &str,
        language: &str,
    ) -> Self {
        if let Some(info) = field.and_then(|f| f.choice(value)) {
            if let Some(glyph) = info.icon {
                self.glyph = Some(super::plugins::playback_controls::control_icon(glyph));
            }
            if let Some(text) = &info.description {
                self.description = Some(text.for_locale(language).to_owned().into());
            }
        }
        self
    }
}

// Earlier service packages already declare these semantic bindings. A plugin's
// own localized description takes precedence in every surface.
pub(in crate::player) fn subtitle_hint(
    ui: &crate::player::ui_state::UiState,
    key: &str,
) -> Option<SharedString> {
    Some(ui.label(match key {
        "mode" => "preferences.modeHint",
        "source" => "preferences.sourceHint",
        "target" => "preferences.targetHint",
        "dual" => "preferences.dualHint",
        "spacePunctuation" => "preferences.punctuationHint",
        _ => return None,
    }))
}

#[derive(Clone, Copy)]
pub(in crate::player) enum DropdownEdge {
    Left,
    Right,
}

const DROPDOWN_GAP: Pixels = px(5.);
const DROPDOWN_MARGIN: Pixels = px(8.);

// Leave room on at least one side of the trigger, including during the entrance.
pub(in crate::player) fn dropdown_max_height(viewport: Pixels, trigger: Pixels) -> Pixels {
    ((viewport - trigger) * 0.5 - DROPDOWN_GAP - DROPDOWN_MARGIN - px(3.)).max(px(72.))
}

pub(in crate::player) fn dropdown(
    trigger: Stateful<Div>,
    height: Pixels,
    edge: DropdownEdge,
    panel: Option<impl IntoElement>,
) -> Div {
    div()
        .relative()
        .child(trigger.h(height))
        .when_some(panel, |root, panel| {
            // A zero-width marker follows the actual edge even if the button is
            // compressed, moves during a scroll, or changes width with the locale.
            let marker = div().absolute().top_0().size(px(0.));
            let (marker, corner, anchor) = match edge {
                DropdownEdge::Left => (marker.left_0(), Anchor::BottomLeft, Anchor::TopLeft),
                DropdownEdge::Right => (marker.right_0(), Anchor::BottomRight, Anchor::TopRight),
            };
            let popup = anchored()
                .position_mode(AnchoredPositionMode::Local)
                .attach(
                    Bounds::new(Default::default(), size(px(0.), height)),
                    corner,
                )
                .anchor(anchor)
                .offset(point(px(0.), DROPDOWN_GAP))
                .snap_to_window_with_margin(DROPDOWN_MARGIN)
                .child(panel);
            root.child(marker.child(deferred(popup).with_priority(gpui_base::POPUP_PRIORITY)))
        })
}

type SelectFn = Rc<dyn Fn(&mut PlayerView, usize, &mut Window, &mut Context<PlayerView>)>;
#[derive(IntoElement)]
pub(in crate::player) struct ChoiceMenu {
    id: SharedString,
    label: SharedString,
    options: Vec<Choice>,
    current: usize,
    p: Palette,
    skin: Skin,
    owner: WeakEntity<PlayerView>,
    select: SelectFn,
    disabled: bool,
    width: f32,
    empty: SharedString,
}

impl ChoiceMenu {
    pub(in crate::player) fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        options: Vec<Choice>,
        current: usize,
        (ui, palette): (&super::UiState, Palette),
        cx: &Context<PlayerView>,
        select: impl Fn(&mut PlayerView, usize, &mut Window, &mut Context<PlayerView>) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            disabled: options.is_empty(),
            options,
            current,
            p: palette,
            skin: Skin::default(),
            owner: cx.weak_entity(),
            select: Rc::new(select),
            width: 156.,
            empty: ui.label("search.empty"),
        }
    }
    pub(in crate::player) fn disabled(mut self, disabled: bool) -> Self {
        self.disabled |= disabled;
        self
    }
    pub(in crate::player) fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }
    pub(in crate::player) fn skin(mut self, skin: Skin) -> Self {
        self.skin = skin;
        self
    }
}

struct MenuState {
    focus: FocusHandle,
    open: Option<OpenMenu>,
}
struct OpenMenu {
    start: Instant,
    motion: motion::Entrance<()>,
    input: Option<Entity<AddressInput>>,
    scroll: ScrollHandle,
    cursor: usize,
    query: Query,
}
impl MenuState {
    fn set_open(
        &mut self,
        owner: &WeakEntity<PlayerView>,
        selected: usize,
        len: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus.focus(window, cx);
        let input = if len > 6 {
            owner
                .update(cx, |_, cx| AddressInput::inline(String::new(), cx))
                .ok()
        } else {
            None
        };
        if let Some(field) = &input {
            field.update(cx, |i, cx| i.focus(window, cx));
        }
        let scroll = ScrollHandle::new();
        scroll.scroll_to_item(selected);
        self.open = Some(OpenMenu {
            start: Instant::now(),
            motion: Default::default(),
            input,
            scroll,
            cursor: selected,
            query: Query::default(),
        });
        cx.notify();
    }
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>, restore: bool) {
        if self.open.take().is_some() {
            if restore {
                self.focus.focus(window, cx);
            }
            cx.notify();
        }
    }
}

fn step(index: usize, len: usize, up: bool) -> usize {
    if len == 0 {
        0
    } else if up {
        (index + len - 1) % len
    } else {
        (index + 1) % len
    }
}

impl RenderOnce for ChoiceMenu {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = self.p;
        let current = self.current.min(self.options.len().saturating_sub(1));
        let selected = self.options.get(current);
        let title = selected.map(|i| i.title.clone()).unwrap_or_default();
        let len = self.options.len();
        let state =
            window.use_keyed_state(item_id("select-state", &self.id), cx, |_, cx| MenuState {
                focus: cx.focus_handle(),
                open: None,
            });
        let focus = state.read(cx).focus.clone();
        let disabled = self.disabled;
        let open = state.update(cx, |state, _| {
            if disabled || !window.is_window_active() {
                state.open = None;
            }
            state.open.is_some()
        });
        let owner = self.owner;
        let pick = self.select;
        let set_open = Rc::new({
            let state = state.clone();
            let owner = owner.clone();
            move |show: bool, w: &mut Window, cx: &mut App| {
                state.update(cx, |s, cx| {
                    if show && !disabled {
                        s.set_open(&owner, current, len, w, cx)
                    } else {
                        s.close(w, cx, true)
                    }
                });
            }
        });
        let trigger_height = px(if self.skin.compact { 29. } else { 34. });
        let trigger = div()
            .id(item_id("select-button", &self.id))
            .flex()
            .items_center()
            .justify_between()
            .w(px(self.width))
            .max_w_full()
            .px_2()
            .gap_2()
            .bg(self.skin.surface(p))
            .rounded(self.skin.radius(10.))
            .border_1()
            .border_color(if open || focus.is_focused(window) {
                p.accent
            } else {
                p.line
            })
            .when(!disabled, |d| {
                d.cursor_pointer()
                    .hover(|d| d.bg(p.hover).border_color(p.accent_border))
                    .on_mouse_down(MouseButton::Left, {
                        let activate = set_open.clone();
                        move |_, window, cx| {
                            cx.stop_propagation();
                            activate(!open, window, cx);
                        }
                    })
            })
            .when(disabled, |d| d.opacity(0.5))
            .when_some(selected.and_then(|s| s.glyph), |d, name| {
                d.child(icon(name, if open { p.accent } else { p.muted }, 15.))
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(13.))
                    .child(title.clone()),
            )
            .child(icon(
                if open { "chevronUp" } else { "chevronDown" },
                if open { p.accent } else { p.muted },
                13.,
            ));
        let mut content = None;
        let mut highlighted = None;
        if open {
            let rich = self.options.iter().any(|c| c.description.is_some());
            let width = px(self.width.max(if rich { 240. } else { 178. }))
                .min(window.viewport_size().width - px(20.));
            let height = (dropdown_max_height(window.viewport_size().height, trigger_height)
                - px(if len > 6 { 48. } else { 12. }))
            .clamp(px(48.), px(278.));
            let items = state.update(cx, |s, cx| {
                let menu = s.open.as_mut().unwrap();
                let query = menu
                    .input
                    .as_ref()
                    .and_then(|i| i.read(cx).unmarked_text())
                    .map(Query::new)
                    .unwrap_or_default();
                let mut indices = Vec::new();
                for (index, item) in self.options.iter().enumerate() {
                    if query.matches(&item.title)
                        || item.description.as_ref().is_some_and(|s| query.matches(s))
                    {
                        indices.push(index);
                    }
                }
                if menu.query != query {
                    menu.cursor = 0;
                    menu.query = query;
                    menu.scroll.scroll_to_item(0);
                }
                menu.cursor = menu.cursor.min(indices.len().saturating_sub(1));
                let frame =
                    menu.motion
                        .frame(Some(&()), menu.start.elapsed(), cx.reduce_motion(), window);
                (
                    indices,
                    menu.cursor,
                    menu.scroll.clone(),
                    menu.input.clone(),
                    frame,
                )
            });
            let (indices, cursor, scroll, input, frame) = items;
            highlighted = Some((indices.get(cursor).copied(), indices.len()));
            let frame = frame.target();
            let panel = div()
                .id(item_id("choice-surface", &self.id))
                .relative()
                .top(px(frame.y_px() * 0.5))
                .opacity(frame.alpha())
                .flex()
                .flex_col()
                .w(width)
                .p(px(5.))
                .gap_1()
                .rounded(self.skin.radius(14.))
                .bg(p.popup_surface())
                .border_1()
                .border_color(p.line)
                .shadow(p.elevation())
                .text_size(px(13.))
                .line_height(px(18.))
                .text_color(p.text)
                .occlude()
                .on_mouse_down_out({
                    let state = state.clone();
                    move |_, w, cx| state.update(cx, |s, cx| s.close(w, cx, false))
                })
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .when_some(input, |menu, input| {
                    menu.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .h(px(32.))
                            .rounded(px(9.))
                            .px_2()
                            .bg(p.input)
                            .child(icon("search", p.muted, 14.))
                            .child(input_field(&input, Some(self.label.clone()), p, cx)),
                    )
                })
                .child(
                    div()
                        .id(item_id("choice-scroll", &self.id))
                        .role(Role::ListBox)
                        .max_h(height)
                        .overflow_y_scroll()
                        .restrict_scroll_to_axis()
                        .track_scroll(&scroll)
                        .when(indices.is_empty(), |d| {
                            d.child(div().p_2().text_color(p.muted).child(self.empty))
                        })
                        .children(indices.into_iter().enumerate().map(|(position, index)| {
                            let item = &self.options[index];
                            let active = index == current;
                            let picker = pick.clone();
                            let state = state.clone();
                            let owner = owner.clone();
                            let fg = if active { p.accent } else { p.text };
                            div()
                                .id(("choice", index))
                                .role(Role::ListBoxOption)
                                .aria_label(item.title.clone())
                                .aria_selected(active)
                                .when(position == cursor, |d| d.aria_active_descendant())
                                .flex()
                                .items_center()
                                .min_h(px(if rich { 52. } else { 33. }))
                                .gap_2()
                                .py_1()
                                .px_2()
                                .rounded(self.skin.radius(9.))
                                .cursor_pointer()
                                .when(active, |d| d.bg(p.selected_control()))
                                .when(!active && position == cursor, |d| d.bg(p.hover))
                                .hover(|d| d.bg(if active { p.accent_muted } else { p.hover }))
                                .when_some(item.glyph, |d, name| {
                                    d.child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .when(rich, |d| {
                                                d.size(px(30.)).rounded(px(8.)).bg(if active {
                                                    p.accent_soft
                                                } else {
                                                    p.control
                                                })
                                            })
                                            .child(icon(name, fg, 16.)),
                                    )
                                })
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .flex()
                                        .flex_col()
                                        .child(
                                            div()
                                                .text_color(fg)
                                                .when(active, |d| {
                                                    d.font_weight(FontWeight::SEMIBOLD)
                                                })
                                                .child(item.title.clone()),
                                        )
                                        .when_some(item.description.clone(), |d, hint| {
                                            d.child(
                                                div()
                                                    .text_size(px(11.))
                                                    .text_color(p.muted)
                                                    .child(hint),
                                            )
                                        }),
                                )
                                .when(active, |d| d.child(icon("check", p.accent, 14.)))
                                .on_click(move |_, w, cx| {
                                    cx.stop_propagation();
                                    state.update(cx, |s, cx| s.close(w, cx, true));
                                    let _ = owner.update(cx, |v, cx| picker(v, index, w, cx));
                                })
                        })),
                );
            content = Some(panel);
        }
        let popup = dropdown(trigger, trigger_height, DropdownEdge::Right, content)
            .id(item_id("choice-popup", &self.id))
            .max_w_full();
        div()
            .id(item_id("choice-keys", &self.id))
            .min_w_0()
            .max_w_full()
            .on_key_down({
                let activate = set_open.clone();
                move |event: &KeyDownEvent, w, cx| {
                    let key = event.keystroke.key.as_str();
                    if disabled {
                        return;
                    }
                    match key {
                        "escape" if open => activate(false, w, cx),
                        "tab" if open => {
                            activate(false, w, cx);
                            return;
                        }
                        "enter" | "space" if open && (key == "enter" || len <= 6) => {
                            if let Some((Some(index), _)) = highlighted {
                                activate(false, w, cx);
                                let _ = owner.update(cx, |v, cx| pick(v, index, w, cx));
                            }
                        }
                        "up" | "down" if open => state.update(cx, |s, cx| {
                            if let (Some(m), Some((_, count))) = (s.open.as_mut(), highlighted) {
                                m.cursor = step(m.cursor, count, key == "up");
                                m.scroll.scroll_to_item(m.cursor);
                                cx.notify();
                            }
                        }),
                        "enter" | "space" | "up" | "down" if !open => activate(true, w, cx),
                        _ => return,
                    }
                    cx.stop_propagation();
                }
            })
            .child(
                gpui_base::Select::new(self.id)
                    .key_context("PlayerChoice")
                    .open(open)
                    .disabled(disabled)
                    .focus_handle(&focus)
                    .accessibility_label(self.label)
                    .accessibility_value(title)
                    .on_open_change(move |open, w, cx| set_open(open, w, cx))
                    .child(popup),
            )
    }
}

#[cfg(test)]
#[test]
fn choice_navigation_wraps_and_ignores_empty_search_results() {
    assert_eq!(step(2, 3, false), 0);
    assert_eq!(step(0, 3, true), 2);
    assert_eq!(step(0, 0, true), 0);
}
