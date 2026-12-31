//! The editor never invokes a contribution. Only visibility and order change.
use super::*;
use crate::player::{
    menu,
    toolbar::{ControlPosition, NativePlaybackControl, Order, PlaybackToolbarLayout},
    widgets::{disabled, icon_button_box},
};
use gpui::{CursorStyle, KeyDownEvent};

#[derive(Default)]
pub(in crate::player) struct State {
    open: Option<bool>,
    narrow: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Group {
    Menu(usize),
    MenuPlugins,
    Bar(ControlPosition),
    BarPlugins,
}

impl Group {
    fn groups(menu: bool) -> &'static [Self] {
        use ControlPosition::*;
        if menu {
            &[
                Self::Menu(0),
                Self::MenuPlugins,
                Self::Menu(1),
                Self::Menu(2),
            ]
        } else {
            &[
                Self::Bar(Timeline),
                Self::Bar(BeforePlay),
                Self::Bar(AfterPlay),
                Self::BarPlugins,
                Self::Bar(Tail),
            ]
        }
    }

    fn title(self) -> &'static str {
        use ControlPosition::*;
        match self {
            Self::Menu(0) => "contextMenu.openMedia",
            Self::Menu(1) => "settings.nav.playback",
            Self::Menu(_) => "settings.menu.window",
            Self::MenuPlugins => "settings.menu.plugins",
            Self::Bar(Timeline) => "layout.timeline",
            Self::Bar(BeforePlay) => "layout.beforePlay",
            Self::Bar(AfterPlay) => "layout.afterPlay",
            Self::Bar(Tail) => "layout.end",
            Self::BarPlugins => "settings.toolbar.plugins",
        }
    }

    fn menu(self) -> bool {
        matches!(self, Self::Menu(_) | Self::MenuPlugins)
    }

    fn toggle(self) -> &'static str {
        match self {
            Self::Menu(_) | Self::MenuPlugins => "toggleMenuItem",
            Self::Bar(_) => "toggleNativePlaybackControl",
            Self::BarPlugins => "togglePluginPlaybackControl",
        }
    }
}

struct Choice {
    key: String,
    plugin: Option<String>,
    label: SharedString,
    glyph: SharedString,
    shown: bool,
    default: bool,
    enabled: bool,
    anchor: Option<gpui::ScrollAnchor>,
}

struct Section {
    group: Group,
    // Keep the host's default order to compare and restore without losing hidden slots.
    choices: Vec<Choice>,
}

impl Section {
    fn visible(&self, order: &Order) -> Vec<&Choice> {
        let mut items: Vec<_> = self
            .choices
            .iter()
            .filter(|c| c.enabled && c.shown)
            .collect();
        items.sort_by_key(|c| order.rank(&c.key));
        items
    }

    fn modified(&self, order: &Order) -> bool {
        self.choices.iter().any(|c| c.shown != c.default)
            || !self
                .choices
                .iter()
                .filter(|c| c.enabled && c.shown)
                .map(|c| &c.key)
                .eq(self.visible(order).into_iter().map(|c| &c.key))
    }

    fn preview(&self, order: &Order, bar: Option<&PlaybackToolbarLayout>) -> Vec<&Choice> {
        let mut items = self.visible(order);
        if let Some(bar) = bar {
            match self.group {
                Group::BarPlugins => items.truncate(bar.inline_plugin_count),
                Group::Bar(_) => {
                    items.retain(|c| !bar.native_overflow.iter().any(|i| i.action() == c.key))
                }
                _ => {}
            }
        }
        items
    }

    fn moved(&self, order: &Order, key: &str, movement: Movement) -> Option<Order> {
        // Previous and next flank the scrubber, not each other.
        if self.group == Group::Bar(ControlPosition::Timeline) {
            return None;
        }
        let defaults = self
            .choices
            .iter()
            .map(|c| c.key.as_str())
            .collect::<Vec<_>>();
        let visible = self
            .visible(order)
            .into_iter()
            .map(|c| c.key.as_str())
            .collect::<Vec<_>>();
        let at = visible.iter().position(|id| *id == key)?;
        let to = match movement {
            Movement::Up => *visible.get(at.checked_sub(1)?)?,
            Movement::Down => *visible.get(at + 1)?,
            Movement::Drop(ref target) => target,
        };
        order.moved(&defaults, &visible, key, to)
    }
}

enum Movement {
    Up,
    Down,
    Drop(String),
}

impl Movement {
    fn key(key: &str) -> Option<Self> {
        match key {
            "up" => Some(Self::Up),
            "down" => Some(Self::Down),
            _ => None,
        }
    }
}

#[derive(Clone)]
struct Drag {
    group: Group,
    key: String,
    label: SharedString,
    palette: Palette,
}

impl Render for Drag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .rounded(px(self.palette.radius))
            .px_3()
            .py_1()
            .text_size(px(13.))
            .bg(self.palette.tooltip)
            .text_color(self.palette.text)
            .shadow(self.palette.elevation())
            .child(self.label.clone())
    }
}

fn tab_stop(el: Stateful<Div>, p: Palette) -> Stateful<Div> {
    el.tab_index(0)
        .focus_visible(move |s| s.border_color(p.focus).bg(p.accent_soft))
}

impl PlayerView {
    fn layout_section(&self, group: Group) -> Section {
        let ui = &self.ui;
        let choices = match group {
            Group::Menu(index) => menu::ITEMS
                .iter()
                .filter(|item| item.group == index)
                .map(|item| {
                    let key = format!("contextMenu.{}", item.label);
                    Choice {
                        key: item.action.into(),
                        plugin: None,
                        label: if item.action == "togglePlayback" {
                            format!(
                                "{} / {}",
                                ui.label("contextMenu.play"),
                                ui.label("contextMenu.pause")
                            )
                            .into()
                        } else {
                            ui.label(&key)
                        },
                        glyph: item.icon.into(),
                        shown: ui.menu.visible(item.action),
                        default: menu::Preferences::default_visible(item.action),
                        enabled: true,
                        anchor: self.search_anchor(&key),
                    }
                })
                .collect(),
            Group::MenuPlugins => self
                .menu_choices()
                .into_iter()
                .map(|(key, label, glyph)| Choice {
                    shown: ui.menu.visible(&key),
                    key,
                    plugin: None,
                    label: label.into(),
                    glyph,
                    default: false,
                    enabled: true,
                    anchor: None,
                })
                .collect(),
            Group::Bar(position) => NativePlaybackControl::ALL
                .into_iter()
                .filter(|c| c.position() == position)
                .map(|c| Choice {
                    key: c.action().into(),
                    plugin: None,
                    label: ui.label(c.label()),
                    glyph: c.glyph().into(),
                    shown: self.native_playback_control_visible(c),
                    default: c.default_visible(),
                    enabled: true,
                    anchor: self.search_anchor(c.label()),
                })
                .collect(),
            Group::BarPlugins => self
                .plugin_toolbar_choices()
                .into_iter()
                .map(|c| Choice {
                    key: c.key,
                    plugin: Some(c.plugin),
                    label: c.label.into(),
                    glyph: c.glyph,
                    shown: c.visible,
                    default: c.default_visible,
                    enabled: c.enabled,
                    anchor: None,
                })
                .collect(),
        };
        Section { group, choices }
    }

    fn layout_order(&self, menu: bool) -> &Order {
        if menu {
            &self.ui.menu_order
        } else {
            &self.ui.toolbar_order
        }
    }

    pub(in crate::player) fn layout_modified(&self, menu: bool) -> bool {
        if menu && !self.ui.menu.is_default() {
            return true;
        }
        if self.layout_order(menu).is_empty() {
            if menu {
                return false;
            }
            return NativePlaybackControl::ALL.into_iter().any(|control| {
                self.native_playback_control_visible(control) != control.default_visible()
            }) || self
                .plugin_toolbar_choices()
                .iter()
                .any(|button| button.visible != button.default_visible);
        }
        Group::groups(menu)
            .iter()
            .any(|&g| self.layout_section(g).modified(self.layout_order(menu)))
    }

    fn move_item(&mut self, group: Group, key: &str, movement: Movement, cx: &mut Context<Self>) {
        if matches!(group, Group::BarPlugins | Group::MenuPlugins) && self.layout_plugins_busy() {
            return;
        }
        let menu = group.menu();
        // Resolve by ID again on drop in case the registry changed during the drag.
        if let Some(order) =
            self.layout_section(group)
                .moved(self.layout_order(menu), key, movement)
        {
            self.controller.set_layout_order(menu, order);
            self.after_command(cx);
        }
    }

    pub(super) fn layout_settings(
        &self,
        menu: bool,
        content_width: gpui::Pixels,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.palette;
        let ui = &self.ui;
        let (title, description, reset) = if menu {
            (
                "settings.nav.menu",
                "settings.menu.description",
                "resetMenu",
            )
        } else {
            (
                "settings.nav.toolbar",
                "settings.toolbar.description",
                "resetPlaybackBar",
            )
        };
        let sections = Group::groups(menu)
            .iter()
            .map(|&g| self.layout_section(g))
            .collect::<Vec<_>>();
        let expanded = self.layout_editor.open == Some(menu)
            || sections.iter().any(|section| {
                self.search_anchor(section.group.title()).is_some()
                    || section.choices.iter().any(|item| item.anchor.is_some())
            })
            || self.search_anchor(title).is_some()
            || (!menu && self.search_anchor("settings.toolbar.native").is_some());
        let edit = text_button(
            "layout-edit",
            ui.label(if expanded {
                "layout.done"
            } else {
                "layout.customize"
            }),
            p,
            !expanded,
        )
        .cursor_pointer()
        .on_click(cx.listener(move |v, _, _, cx| {
            v.search_jump = None;
            v.layout_editor.open = (!expanded).then_some(menu);
            v.preferences.dirty.set(true);
            cx.notify();
        }));
        let mut page = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(heading(ui.label(title), p))
                    .child(tab_stop(edit, p)),
            )
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(p.muted)
                    .child(ui.label(description)),
            )
            .child(self.layout_preview(menu, &sections, content_width, cx));
        if expanded {
            page = page.child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(132.))
                            .text_size(px(12.))
                            .text_color(p.muted)
                            .child(ui.label("layout.hint")),
                    )
                    .child(command(
                        tab_stop(
                            text_button("layout-reset", ui.label("common.reset"), p, false),
                            p,
                        ),
                        reset,
                        Value::Null,
                        true,
                        cx,
                    )),
            );
            for section in &sections {
                page = page.child(self.layout_panel(section, cx));
            }
        }
        page
    }

    fn layout_preview(
        &self,
        menu: bool,
        sections: &[Section],
        content_width: gpui::Pixels,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.palette;
        let narrow = !menu && self.layout_editor.narrow;
        let order = self.layout_order(menu);
        // Use the same width for the preview and the overflow decision. Keep
        // the toggle outside the simulated bar so it stays under the pointer.
        let width = if narrow {
            content_width.min(px(340.))
        } else {
            content_width
        };
        let layout = (!menu).then(|| self.playback_toolbar_layout(width));
        let preview_icon = |key: &str, glyph: SharedString, label: SharedString| {
            tooltip(
                div()
                    .id(item_id("layout-preview", key))
                    .size(px(26.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(
                        glyph,
                        if key == "togglePlayback" {
                            p.accent
                        } else {
                            p.text
                        },
                        15.,
                    )),
                label,
                p,
            )
        };
        let mut panel = div().flex().flex_col().gap_1().w(width).max_w_full();
        let mut strip = div().flex().flex_wrap().items_center().gap_1();
        let mut first = true;
        for section in sections {
            let items = section.preview(order, layout.as_ref());
            if section.group == Group::Bar(ControlPosition::Timeline) {
                let button = |c: NativePlaybackControl| {
                    items
                        .iter()
                        .find(|i| i.key == c.action())
                        .map(|i| preview_icon(&i.key, i.glyph.clone(), i.label.clone()))
                };
                panel = panel.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .min_h(px(20.))
                        .children(button(NativePlaybackControl::Previous))
                        .child(
                            div().flex_1().rounded_full().h(px(3.)).bg(p.line).child(
                                div()
                                    .w(gpui::relative(1. / 3.))
                                    .rounded_full()
                                    .h_full()
                                    .bg(p.accent),
                            ),
                        )
                        .children(button(NativePlaybackControl::Next)),
                );
                continue;
            }
            if menu && !first && !items.is_empty() {
                strip = strip.child(div().w(px(1.)).h(px(16.)).bg(p.line));
            }
            first &= items.is_empty();
            strip = strip.children(
                items
                    .into_iter()
                    .map(|i| preview_icon(&i.key, i.glyph.clone(), i.label.clone())),
            );
            if section.group == Group::Bar(ControlPosition::BeforePlay) {
                strip = strip.child(preview_icon(
                    "togglePlayback",
                    "play".into(),
                    self.ui.label("controls.play"),
                ));
            }
            if section.group == Group::Bar(ControlPosition::AfterPlay) {
                strip = strip.child(div().flex_1());
            }
        }
        if layout.is_some_and(|l| l.has_overflow) {
            strip = strip.child(preview_icon(
                "more",
                "more".into(),
                self.ui.label("controls.morePlaybackControls"),
            ));
        }
        card(p)
            .gap_1()
            .child(div().flex().justify_center().child(panel.child(strip)))
            .when(!menu, |panel| {
                let toggle =
                    text_button("layout-narrow", self.ui.label("layout.narrow"), p, narrow)
                        .cursor_pointer()
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.layout_editor.narrow = !v.layout_editor.narrow;
                            v.preferences.dirty.set(true);
                            cx.notify();
                        }));
                panel.child(div().flex().justify_end().child(tab_stop(toggle, p)))
            })
    }

    fn layout_panel(&self, section: &Section, cx: &Context<Self>) -> Stateful<Div> {
        let p = self.palette;
        let group = section.group;
        let visible = section.visible(self.layout_order(group.menu()));
        let anchor = match group {
            Group::Menu(0) => None, // "Open media" already anchors its own row.
            Group::Bar(ControlPosition::Timeline) => self.search_anchor("settings.toolbar.native"),
            _ => self.search_anchor(group.title()),
        };
        let mut panel = card(p)
            .id(item_id("layout-panel", group.title()))
            .gap_1()
            .anchor_scroll(anchor)
            .child(heading(self.ui.label(group.title()), p));
        if section.choices.is_empty() {
            let empty = if group.menu() {
                "settings.menu.empty"
            } else {
                "settings.toolbar.emptyPlugins"
            };
            panel = panel.child(
                div()
                    .text_color(p.muted)
                    .text_size(px(13.))
                    .child(self.ui.label(empty)),
            );
        }
        for (index, item) in visible.iter().enumerate() {
            panel = panel.child(self.layout_row(group, item, index, visible.len(), cx));
        }
        let hidden = section.choices.iter().filter(|c| !c.shown || !c.enabled);
        if hidden.clone().next().is_some() {
            panel = panel.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .children(hidden.map(|c| self.layout_toggle(group, c, false, cx))),
            );
        }
        panel
    }

    fn layout_toggle(
        &self,
        group: Group,
        c: &Choice,
        remove: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let label = self.ui.label(if !c.enabled {
            "plugins.disabled"
        } else if remove {
            "layout.remove"
        } else {
            "layout.add"
        });
        let button = if remove {
            icon_button_box(item_id("layout-remove", &c.key), p, false)
                .size(px(26.))
                .child("−")
        } else {
            row(item_id("layout-add", &c.key), p, false)
                .gap_1()
                .px_2()
                .text_size(px(13.))
                .max_w_full()
                .border_1()
                .border_color(p.line)
                .anchor_scroll(c.anchor.clone())
                .child("+")
                .child(icon(c.glyph.clone(), p.muted, 14.))
                .child(div().min_w_0().truncate().child(c.label.clone()))
        };
        let tip = format!("{} · {}", label, c.label);
        let enabled = c.enabled
            && (!matches!(group, Group::MenuPlugins | Group::BarPlugins)
                || !self.layout_plugins_busy());
        let toggle = command(
            tab_stop(button.aria_label(tip.clone()), p),
            group.toggle(),
            json!(c.plugin.as_ref().unwrap_or(&c.key)),
            enabled,
            cx,
        );
        tooltip(toggle, tip, p)
    }

    fn layout_row(
        &self,
        group: Group,
        c: &Choice,
        index: usize,
        len: usize,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let key = c.key.clone();
        let movable = len > 1
            && group != Group::Bar(ControlPosition::Timeline)
            && (!matches!(group, Group::MenuPlugins | Group::BarPlugins)
                || !self.layout_plugins_busy());
        let mut line = div()
            .id(item_id("layout-row", &key))
            .anchor_scroll(c.anchor.clone())
            .flex()
            .items_center()
            .gap_1()
            .min_h(px(32.))
            .rounded(px(p.radius))
            .text_size(px(13.))
            .border_1()
            .border_color(gpui::transparent_black());
        let title = div()
            .id(item_id("layout-title", &key))
            .min_w_0()
            .flex_1()
            .flex()
            .items_center()
            .gap_2()
            .when(movable, |d| d.child(div().text_color(p.faint).child("≡")))
            .child(icon(c.glyph.clone(), p.accent, 15.))
            .child(div().min_w_0().truncate().child(c.label.clone()));
        let title = tooltip(title, c.label.clone(), p);
        if movable {
            let drag = Drag {
                group,
                key: key.clone(),
                label: c.label.clone(),
                palette: p,
            };
            let target = key.clone();
            let source = key.clone();
            line = line
                .child(
                    title
                        .cursor(CursorStyle::OpenHand)
                        .on_drag(drag, |d, _, _, cx| cx.new(|_| d.clone())),
                )
                .drag_over::<Drag>(move |s, d, _, _| {
                    if group == d.group {
                        s.bg(p.accent_soft).border_color(p.accent_border)
                    } else {
                        s
                    }
                })
                .on_drop(cx.listener(move |v, d: &Drag, _, cx| {
                    if group == d.group {
                        v.move_item(group, &d.key, Movement::Drop(target.clone()), cx);
                    }
                }))
                .on_key_down(cx.listener(move |v, e: &KeyDownEvent, _, cx| {
                    if e.keystroke.modifiers == Default::default()
                        && let Some(movement) = Movement::key(&e.keystroke.key)
                    {
                        cx.stop_propagation();
                        v.move_item(group, &source, movement, cx);
                    }
                }));
            for (name, glyph, enabled) in [
                ("layout.up", "↑", index > 0),
                ("layout.down", "↓", index + 1 < len),
            ] {
                let key = key.clone();
                let tip = format!("{} · {}", self.ui.label(name), c.label);
                let button = icon_button_box(item_id(name, &key), p, false)
                    .size(px(26.))
                    .aria_label(tip.clone())
                    .child(glyph);
                let button = if enabled {
                    tab_stop(button, p).cursor_pointer().on_click(cx.listener(
                        move |v, _, _, cx| {
                            v.move_item(
                                group,
                                &key,
                                if name == "layout.up" {
                                    Movement::Up
                                } else {
                                    Movement::Down
                                },
                                cx,
                            );
                        },
                    ))
                } else {
                    disabled(button)
                };
                line = line.child(tooltip(button, tip, p));
            }
        } else {
            line = line.child(title);
        }
        if key == "openSettings" {
            line.child(
                div()
                    .text_size(px(12.))
                    .text_color(p.muted)
                    .child(self.ui.label("layout.always")),
            )
        } else {
            line.child(self.layout_toggle(group, c, true, cx))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn section(group: Group, ids: &[&str]) -> Section {
        Section {
            group,
            choices: ids
                .iter()
                .map(|&key| Choice {
                    key: key.into(),
                    plugin: None,
                    label: key.to_owned().into(),
                    glyph: "plugin".into(),
                    shown: true,
                    default: true,
                    enabled: true,
                    anchor: None,
                })
                .collect(),
        }
    }

    fn keys(items: Vec<&Choice>) -> Vec<&str> {
        items.into_iter().map(|c| c.key.as_str()).collect()
    }

    #[test]
    fn keyboard_and_drag_use_the_same_slots_and_restore_the_default() {
        let mut plugins = section(Group::BarPlugins, &["plugin:a", "plugin:b", "plugin:c"]);
        plugins.choices[1].shown = false;
        plugins.choices[1].default = false;
        let default = Order::default();
        assert!(!plugins.modified(&default));
        assert!(Movement::key("enter").is_none());
        assert!(plugins.moved(&default, "plugin:a", Movement::Up).is_none());
        assert!(plugins.moved(&default, "plugin:b", Movement::Up).is_none());
        assert!(
            plugins
                .moved(&default, "plugin:a", Movement::Drop("other".into()))
                .is_none()
        );
        let down = plugins
            .moved(&default, "plugin:a", Movement::key("down").unwrap())
            .unwrap();
        assert_eq!(
            Some(down.clone()),
            plugins.moved(&default, "plugin:a", Movement::Drop("plugin:c".into()))
        );
        assert!(plugins.modified(&down));
        assert_eq!(
            keys(plugins.visible(&Order::restore(down.save().as_ref()))),
            ["plugin:c", "plugin:a"]
        );
        let reset = plugins
            .moved(&down, "plugin:a", Movement::key("up").unwrap())
            .unwrap();
        assert!(!plugins.modified(&reset));
        assert!(reset.save().is_none());
        plugins.choices[1].shown = true;
        assert!(plugins.modified(&reset));
        assert_eq!(
            keys(plugins.visible(&down)),
            ["plugin:c", "plugin:b", "plugin:a"]
        );
    }

    #[test]
    fn preview_tracks_the_live_strip_and_overflow_without_changing_visibility() {
        let native = section(
            Group::Bar(ControlPosition::AfterPlay),
            &[
                "toggleLoop",
                "toggleMute",
                "toggleSpeed",
                "toggleDecode",
                "toggleTracks",
            ],
        );
        let timeline = section(Group::Bar(ControlPosition::Timeline), &["previous", "next"]);
        let mut plugins = section(
            Group::BarPlugins,
            &["plugin:a", "plugin:b", "plugin:c", "plugin:d"],
        );
        plugins.choices[0].enabled = false;
        let order = native
            .moved(&Order::default(), "toggleSpeed", Movement::Up)
            .unwrap();
        assert!(timeline.moved(&order, "next", Movement::Up).is_none());
        let regular = PlaybackToolbarLayout::new(px(960.), &Default::default(), 3, &order);
        let narrow = PlaybackToolbarLayout::new(px(340.), &Default::default(), 3, &order);
        assert_eq!(
            keys(native.preview(&order, Some(&regular))),
            regular
                .controls_at(ControlPosition::AfterPlay)
                .map(NativePlaybackControl::action)
                .collect::<Vec<_>>()
        );
        assert_eq!(keys(native.preview(&order, Some(&narrow))), ["toggleMute"]);
        assert!(timeline.preview(&order, Some(&narrow)).is_empty());
        assert_eq!(
            keys(plugins.preview(&order, Some(&narrow))),
            ["plugin:b", "plugin:c"]
        );
        assert_eq!(
            keys(plugins.preview(&order, Some(&regular))),
            ["plugin:b", "plugin:c", "plugin:d"]
        );
        assert!(!plugins.modified(&order));
    }
}
