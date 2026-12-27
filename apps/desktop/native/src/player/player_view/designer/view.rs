use super::*;
use crate::player::theme::catalog::tokens;
use gpui::{FontWeight, Stateful, linear_color_stop as stop, linear_gradient, relative};

const METRICS: [(&str, f32, f32, f32, f32); 8] = [
    ("radius", 9., 0., 32., 1.),
    ("borderWidth", 1., 0., 4., 0.5),
    ("shadow", 9., 0., 32., 1.),
    ("trackHeight", 4., 1., 12., 1.),
    ("thumbSize", 10., 4., 24., 1.),
    ("titlebarOpacity", 0.65, 0., 1., 0.05),
    ("transportOpacity", 0.82, 0., 1., 0.05),
    ("panelOpacity", 0.82, 0., 1., 0.05),
];
pub(super) fn adjust(b: &mut ThemeBundle, arg: &str) {
    let Some((key, action)) = arg.split_once('.') else {
        return;
    };
    let Some((_, default, min, max, by)) = METRICS.into_iter().find(|m| m.0 == key) else {
        return;
    };
    let c = &mut b.theme.controls;
    let opt = match key {
        "radius" => &mut c.radius,
        "borderWidth" => &mut c.border_width,
        "shadow" => &mut c.shadow,
        "trackHeight" => &mut c.track_height,
        "thumbSize" => &mut c.thumb_size,
        "titlebarOpacity" => &mut c.titlebar_opacity,
        "transportOpacity" => &mut c.transport_opacity,
        _ => &mut c.panel_opacity,
    };
    *opt = match action {
        "reset" => None,
        _ => {
            Some((opt.unwrap_or(default) + if action == "add" { by } else { -by }).clamp(min, max))
        }
    };
}

fn stack() -> Div {
    div().flex().flex_col().min_w_0().gap_2()
}
fn row() -> Div {
    div().flex().items_center().flex_wrap().gap_2()
}
fn field(input: &Input, p: Palette, cx: &Context<PlayerView>) -> Div {
    div()
        .min_w_0()
        .flex_1()
        .h(px(34.))
        .bg(p.input)
        .rounded_md()
        .border_1()
        .border_color(p.line)
        .hover(move |el| el.border_color(p.focus))
        .child(input_field(input, None, p, cx))
}
fn region(id: &'static str, p: Palette) -> Stateful<Div> {
    stack()
        .id(id)
        .bg(p.sidebar)
        .rounded(px(13.))
        .p_3()
        .h_full()
        .min_h_0()
        .overflow_y_scroll()
        .border_1()
        .border_color(p.line)
}

pub(super) struct View<'a, 'b> {
    pub(super) editor: &'a Session,
    pub(super) host: &'a PlayerView,
    pub(super) cx: &'a Context<'b, PlayerView>,
    pub(super) p: Palette,
    sample: Palette,
}
impl View<'_, '_> {
    pub(super) fn label(&self, key: &str) -> SharedString {
        self.host.ui.label(&format!("design.{key}"))
    }
    pub(super) fn button(
        &self,
        action: &str,
        arg: &str,
        title: impl Into<SharedString>,
        active: bool,
    ) -> Stateful<Div> {
        let button = text_button(
            item_id(&format!("design-{action}"), arg),
            title,
            self.p,
            active,
        );
        if self.editor.busy {
            return disabled(button);
        }
        let (op, value) = (action.to_owned(), arg.to_owned());
        button.cursor_pointer().on_click(
            self.cx
                .listener(move |v, _, _, cx| v.design_action(&op, &value, cx)),
        )
    }
    fn tool(&self, action: &str) -> Stateful<Div> {
        self.button(action, "", self.label(action), false)
    }
    fn scene(&self) -> Div {
        let e = self.editor;
        let p = self.sample;
        let name = e.form[0].read(self.cx).text().to_string();
        let top = row()
            .px_3()
            .py_2()
            .bg(p.titlebar)
            .text_color(p.text)
            .child(icon("play", p.accent, 14.))
            .child(div().min_w_0().flex_1().truncate().child(name))
            .child(icon("settings", p.muted, 16.))
            .child(icon("close", p.muted, 14.));
        let bar = div()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .py_3()
            .bg(p.transport)
            .child(icon("pause", p.text, 18.))
            .child(
                div()
                    .flex_1()
                    .rounded_full()
                    .bg(p.line)
                    .h(px(p.track))
                    .child(
                        div()
                            .w(relative(0.61))
                            .h_full()
                            .bg(p.progress)
                            .rounded_full()
                            .relative()
                            .child(
                                div()
                                    .absolute()
                                    .right(px(-p.knob / 2.))
                                    .top(px((p.track - p.knob) / 2.))
                                    .size(px(p.knob))
                                    .rounded_full()
                                    .bg(p.thumb),
                            ),
                    ),
            )
            .child(icon("volume", p.volume, 17.))
            .child(icon("settings", p.text, 17.));
        let content = if e.scene == 0 {
            stack()
                .flex_1()
                .items_center()
                .justify_center()
                .child(theme::logo(p.accent, 80.))
        } else {
            let bg = match e.scene {
                1 => p.menu,
                2 => p.playback_panel,
                _ => p.card,
            };
            stack().flex_1().p_3().justify_center().child(
                stack()
                    .bg(bg)
                    .rounded(px(p.radius))
                    .border(px(p.border))
                    .border_color(p.line)
                    .p_3()
                    .shadow(p.elevation())
                    .child(row().child(icon("settings", p.accent, 18.)).child(
                        self.label(["", "sceneMenu", "scenePanel", "sceneSettings"][e.scene]),
                    ))
                    .child(div().w_full().h(px(1.)).bg(p.line))
                    .child(
                        row()
                            .child(div().text_color(p.muted).child(self.label("colors")))
                            .children(
                                [p.accent, p.success, p.warning, p.danger]
                                    .map(|c| div().rounded_full().size(px(14.)).bg(c)),
                            ),
                    )
                    .child(
                        row()
                            .child(
                                div()
                                    .px_3()
                                    .py_1()
                                    .rounded(px(p.radius))
                                    .bg(p.accent)
                                    .text_color(p.on_accent)
                                    .child(self.label("apply")),
                            )
                            .child(div().text_color(p.disabled).child(self.label("reset"))),
                    ),
            )
        };
        stack()
            .h(px(284.))
            .flex_none()
            .gap_0()
            .rounded(px(p.radius))
            .overflow_hidden()
            .text_color(p.text)
            .bg(linear_gradient(
                143.,
                stop(p.surface, 0.),
                stop(p.accent_muted, 1.),
            ))
            .child(top)
            .child(content)
            .child(bar)
    }

    fn center(&self) -> Div {
        let e = self.editor;
        let p = self.sample;
        let ratio = design::ratio(p.text, p.surface);
        stack()
            .child(
                row().children(
                    ["scenePlayer", "sceneMenu", "scenePanel", "sceneSettings"]
                        .into_iter()
                        .enumerate()
                        .map(|(i, k)| {
                            self.button("scene", &i.to_string(), self.label(k), e.scene == i)
                        }),
                ),
            )
            .child(self.scene())
            .child(
                row()
                    .child(div().text_color(self.p.muted).child(self.label("contrast")))
                    .child(
                        div()
                            .text_color(if ratio >= 4.5 {
                                self.p.success
                            } else {
                                self.p.warning
                            })
                            .child(format!("{ratio:.2} ∶ 1")),
                    )
                    .child(self.tool("repair")),
            )
            .child(
                row().children(
                    [
                        "surface", "text", "accent", "control", "danger", "success", "warning",
                    ]
                    .into_iter()
                    .map(|key| {
                        let c = design::value(p, key);
                        div()
                            .id(item_id("scene-swatch", key))
                            .h(px(36.))
                            .min_w(px(24.))
                            .flex_1()
                            .rounded_md()
                            .bg(c)
                            .border_1()
                            .border_color(self.p.line)
                            .cursor_pointer()
                            .hover(|d| d.border_color(self.p.text))
                            .on_click(
                                self.cx
                                    .listener(move |v, _, _, cx| v.design_action("pick", key, cx)),
                            )
                    }),
                ),
            )
            .child(
                div()
                    .mt_3()
                    .text_color(self.p.muted)
                    .child(self.label("export")),
            )
            .child(
                row().children(
                    ["complete", "colors", "icons", "mixed"]
                        .into_iter()
                        .enumerate()
                        .map(|(i, key)| {
                            let kind = [
                                ThemeKind::Complete,
                                ThemeKind::Colors,
                                ThemeKind::Icons,
                                ThemeKind::Mixed,
                            ][i];
                            let button = self.button(
                                "kind",
                                &i.to_string(),
                                self.label(key),
                                e.kind == kind,
                            );
                            if kind == ThemeKind::Icons && e.draft.theme.icons.is_empty() {
                                disabled(button)
                            } else {
                                button
                            }
                        }),
                ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(self.p.muted)
                    .child(self.label("notice")),
            )
    }

    fn list(&self) -> Div {
        let e = self.editor;
        let mut out = stack().gap_1();
        if e.tab == 2 {
            return out
                .child(
                    div()
                        .text_xs()
                        .text_color(self.p.muted)
                        .pb_1()
                        .child(self.label("replaceIcon")),
                )
                .children(e.slots.iter().map(|key| {
                    let k = key.clone();
                    let label = library::label(key, &self.host.ui.language);
                    div()
                        .id(item_id("icon-slot", key))
                        .flex()
                        .items_center()
                        .gap_2()
                        .p_2()
                        .rounded_md()
                        .when(key == &e.slot, |d| d.bg(self.p.selected_control()))
                        .hover(|s| s.bg(self.p.hover))
                        .cursor_pointer()
                        .child(icon(
                            if matches!(key.as_str(), "logo" | "aboutLogo" | "appIcon")
                                || key.starts_with("plugin:")
                            {
                                "plugin".to_owned()
                            } else {
                                key.clone()
                            },
                            self.p.accent,
                            15.,
                        ))
                        .child(div().flex_1().min_w_0().truncate().child(label.to_owned()))
                        .when(e.draft.theme.icons.contains_key(key), |d| {
                            d.child(icon("check", self.p.success, 12.))
                        })
                        .on_click(
                            self.cx
                                .listener(move |v, _, _, cx| v.design_action("slot", &k, cx)),
                        )
                }));
        }
        for &key in COLORS {
            out = out.child(
                div()
                    .id(item_id("token", key))
                    .flex()
                    .items_center()
                    .p_2()
                    .gap_2()
                    .cursor_pointer()
                    .rounded_md()
                    .when(key == e.key, |d| d.bg(self.p.selected_control()))
                    .hover(|d| d.bg(self.p.hover))
                    .child(
                        div()
                            .size(px(18.))
                            .rounded_md()
                            .bg(design::value(self.sample, key))
                            .border_1()
                            .border_color(self.p.line),
                    )
                    .child(div().min_w_0().flex_1().truncate().child(self.label(key)))
                    .when(e.draft.theme.colors.contains_key(key), |d| {
                        d.child(div().size(px(5.)).rounded_full().bg(self.p.accent))
                    })
                    .on_click(
                        self.cx
                            .listener(move |v, _, _, cx| v.design_action("pick", key, cx)),
                    ),
            );
        }
        out
    }
    fn inspector(&self) -> Div {
        let e = self.editor;
        match e.tab {
            1 => {
                let values = tokens(&e.draft);
                stack()
                    .gap_3()
                    .children(METRICS.into_iter().map(|(key, default, ..)| {
                        let val = values
                            .get(key)
                            .and_then(|v| v.parse::<f32>().ok())
                            .unwrap_or(default);
                        let display = if key.ends_with("Opacity") {
                            format!("{:.0}%", val * 100.)
                        } else {
                            format!("{val:.1} px")
                        };
                        stack().gap_1().child(self.label(key)).child(
                            row()
                                .child(self.button("control", &format!("{key}.sub"), "−", false))
                                .child(div().flex_1().text_center().child(display))
                                .child(self.button("control", &format!("{key}.add"), "+", false))
                                .child(self.button("control", &format!("{key}.reset"), "↺", false)),
                        )
                    }))
            }
            2 => stack()
                .child(library::label(&e.slot, &self.host.ui.language))
                .child(
                    div()
                        .text_xs()
                        .text_color(self.p.muted)
                        .truncate()
                        .child(e.slot.clone()),
                )
                .child(
                    div()
                        .h(px(116.))
                        .rounded_lg()
                        .bg(self.p.control)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(if let Some(image) = &e.thumbnail {
                            gpui::img(image.clone())
                                .object_fit(gpui::ObjectFit::Contain)
                                .size(px(68.))
                                .into_any_element()
                        } else {
                            let path = match e.slot.as_str() {
                                "logo" | "aboutLogo" | "appIcon" => theme::LOGO,
                                k if k.starts_with("plugin:") => "plugin",
                                k => k,
                            };
                            gpui::svg()
                                .path(SharedString::from(path.to_owned()))
                                .text_color(self.sample.accent)
                                .size(px(68.))
                                .into_any_element()
                        }),
                )
                .child(div().text_color(self.p.muted).child("SVG  /  PNG  /  WebP"))
                .child(
                    row()
                        .child(self.tool("import"))
                        .child(self.tool("resetItem")),
                )
                .child(self.button("original", "", self.label("original"), e.original)),
            3 => stack()
                .gap_3()
                .children(
                    ["name", "version", "author", "description", "license"]
                        .into_iter()
                        .zip(&e.form)
                        .map(|(key, f)| {
                            stack()
                                .gap_1()
                                .child(self.label(key))
                                .child(row().child(field(f, self.p, self.cx)))
                        }),
                )
                .child(div().text_color(self.p.muted).text_xs().child(e.id.clone())),
            _ => {
                let c = design::value(self.sample, &e.key);
                stack()
                    .child(self.label(&e.key))
                    .child(
                        div()
                            .text_color(self.p.muted)
                            .text_xs()
                            .child(e.key.clone()),
                    )
                    .child(PlayerView::color_picker(
                        "designer",
                        c,
                        true,
                        true,
                        self.p,
                        self.cx,
                        |v, c, done, cx| {
                            let Some(s) = &mut v.designer else { return };
                            if s.busy {
                                return;
                            }
                            s.drag.get_or_insert_with(|| s.draft.clone());
                            let mut next = (*s.draft).clone();
                            next.theme.colors.insert(s.key.clone(), hex(c, true));
                            if done {
                                s.push(Arc::new(next));
                            } else {
                                s.draft = Arc::new(next);
                            }
                            s.sync(cx);
                            v.preview_design(cx);
                        },
                    ))
                    .child(
                        row()
                            .child(field(&e.code, self.p, self.cx))
                            .child(self.tool("apply")),
                    )
                    .child(self.tool("resetItem"))
            }
        }
    }
}

impl Session {
    pub(super) fn render(
        &self,
        host: &PlayerView,
        window: &Window,
        cx: &Context<PlayerView>,
    ) -> Div {
        // Keep the workbench readable even for a draft with invisible text.
        let p = Palette::new(None, 0.7, 0.85);
        let v = View {
            editor: self,
            host,
            cx,
            p,
            sample: design::palette(&self.draft),
        };
        let wide = f32::from(window.viewport_size().width) > 940.;
        let drag = div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap_2()
            .h_full()
            .window_control_area(gpui::WindowControlArea::Drag)
            .child(icon("settings", p.accent, 19.))
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .text_base()
                    .child(v.label("designer")),
            )
            .child(div().flex_1());
        #[cfg(unix)]
        let drag = drag.on_mouse_down(gpui::MouseButton::Left, |event, w, _| {
            if event.click_count == 2 {
                w.zoom_window()
            } else {
                w.start_window_move()
            }
        });
        let button = |key| super::super::caption(key, p);
        let min = button("minimize");
        let max = button(if window.is_maximized() {
            "restore"
        } else {
            "maximize"
        });
        let close = button("close");
        #[cfg(windows)]
        let controls = [
            min.window_control_area(gpui::WindowControlArea::Min),
            max.window_control_area(gpui::WindowControlArea::Max),
            close.window_control_area(gpui::WindowControlArea::Close),
        ];
        #[cfg(unix)]
        let controls = [
            min.on_click(|_, w, _| w.minimize_window()),
            max.on_click(|_, w, _| w.zoom_window()),
            close.on_click(|_, w, _| w.remove_window()),
        ];
        let mut header = div()
            .flex()
            .items_center()
            .gap_2()
            .h(px(34.))
            .flex_none()
            .child(drag);
        let mut actions = row().flex_none();
        for (k, enabled) in [
            ("undo", !self.history.is_empty()),
            ("redo", !self.future.is_empty()),
            ("reset", true),
        ] {
            let b = v.tool(k);
            actions = actions.child(if enabled { b } else { disabled(b) });
        }
        actions = actions
            .child(v.button("live", "", v.label("live"), self.live))
            .child(v.tool("export"))
            .child(v.button("save", "", v.label("save"), true));
        let extra = if wide {
            header = header.child(actions);
            None
        } else {
            Some(actions)
        };
        let header = header.child(
            div()
                .flex()
                .flex_none()
                .h(px(30.))
                .rounded(px(9.))
                .bg(p.titlebar)
                .children(controls),
        );
        let mut tabs = row().children(
            ["colors", "controls", "icons", "metadata"]
                .into_iter()
                .enumerate()
                .map(|(i, key)| v.button("tab", &i.to_string(), v.label(key), self.tab == i)),
        );
        tabs = tabs
            .child(div().flex_1())
            .child(v.button(
                "dark",
                "",
                v.label("dark"),
                self.draft.theme.appearance == Appearance::Dark,
            ))
            .child(v.button(
                "light",
                "",
                v.label("light"),
                self.draft.theme.appearance == Appearance::Light,
            ));
        stack()
            .size_full()
            .px_4()
            .py_3()
            .overflow_hidden()
            .when(
                !cfg!(windows) && !window.is_maximized() && !window.is_fullscreen(),
                |root| root.rounded(px(13.)).border_1().border_color(p.line),
            )
            .bg(gpui::rgb(0x0c0e12))
            .text_color(p.text)
            .text_sm()
            .gap_3()
            .child(header)
            .children(extra)
            .child(tabs)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap_3()
                    .when(matches!(self.tab, 0 | 2), |d| {
                        d.child(
                            region(if self.tab == 0 { "palette" } else { "assets" }, p)
                                .w(px(if wide { 192. } else { 150. }))
                                .flex_none()
                                .child(v.list()),
                        )
                    })
                    .when_else(
                        self.tab == 2,
                        |d| d.child(v.browser(f32::from(window.viewport_size().width))),
                        |d| d.child(region("canvas", p).flex_1().child(v.center())),
                    )
                    .child(
                        region("inspector", p)
                            .w(px(if wide { 316. } else { 263. }))
                            .flex_none()
                            .child(v.inspector()),
                    ),
            )
            .child(
                row()
                    .text_xs()
                    .text_color(p.muted)
                    .child(if self.busy {
                        "…".into()
                    } else {
                        self.status.clone()
                    })
                    .child(div().flex_1())
                    .child(format!("{}   ·   .opplugin", self.form[1].read(cx).text())),
            )
    }
}
