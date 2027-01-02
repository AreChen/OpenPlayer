use super::{entries::Entry, *};
use gpui::{KeyDownEvent, WindowControlArea};

impl PlayerView {
    fn switch_filter(&mut self, cx: &mut Context<Self>) {
        self.reset_confirmation();
        self.preferences.modified = !self.preferences.modified;
        self.preferences.dirty.set(true);
        self.search_jump = None;
        if self.ui.recording_shortcut.is_some() {
            self.send("recordShortcut", Value::Null, cx);
        }
        cx.notify();
    }
    fn settings_header(&self, count: usize, window: &Window, cx: &Context<Self>) -> Div {
        let ui = &self.ui;
        let p = self.palette;
        let compact = window.viewport_size().width < px(760.);
        let minimal = window.viewport_size().width < px(610.);
        let active = self.preferences.modified;
        let label = ui.label("preferences.modified");
        let toggle = tooltip(
            text_button_content(
                "changed-only",
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(icon("filter", if active { p.accent } else { p.muted }, 15.))
                    .when(!compact, |d| d.child(label.clone()))
                    .child(
                        div()
                            .min_w(px(18.))
                            .px_1()
                            .line_height(px(20.))
                            .text_center()
                            .rounded(px(6.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(12.))
                            .bg(if active { p.accent } else { p.accent_soft })
                            .text_color(if active { p.on_accent } else { p.accent })
                            .child(count.to_string()),
                    ),
                p,
                active,
            )
            .aria_label(label.clone())
            .h(px(34.))
            .tab_stop(true)
            .focus_visible(move |s| s.border_color(p.focus)),
            label,
            p,
        )
        .cursor_pointer()
        .on_key_down(cx.listener(|v, e: &KeyDownEvent, _, cx| {
            if matches!(e.keystroke.key.as_str(), "space" | "enter") {
                cx.stop_propagation();
                v.switch_filter(cx);
            }
        }))
        .on_click(cx.listener(|v, _, _, cx| v.switch_filter(cx)));
        let title = div()
            .flex()
            .items_center()
            .min_w(px(if minimal { 34. } else { 88. }))
            .h_full()
            .flex_1()
            .gap_2()
            .pl(px(if minimal { 10. } else { 19. }))
            .child(crate::player::theme::logo(p.accent, 21.))
            .when(!minimal, |d| {
                d.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::BOLD)
                        .text_size(px(if compact { 15. } else { 18. }))
                        .child(self.display_label("settings.title")),
                )
            });
        let title = if self.inline_settings() {
            title
        } else {
            let drag = title.window_control_area(WindowControlArea::Drag);
            #[cfg(unix)]
            let drag = drag.on_mouse_down(MouseButton::Left, |e, w, _| {
                if e.click_count == 2 {
                    w.zoom_window()
                } else {
                    w.start_window_move()
                }
            });
            drag
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .pr_2()
            .h(px(if compact { 52. } else { 60. }))
            .border_b_1()
            .border_color(p.line)
            .bg(p.surface)
            .child(title)
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .w(px(if compact { 252. } else { 285. }))
                    .child(self.search_box(false, cx)),
            )
            .child(toggle)
            .when(!self.inline_settings(), |d| {
                d.child(div().w(px(1.)).mx_1().h(px(18.)).bg(p.line))
                    .child(self.settings_caption(window))
            })
            .when(self.inline_settings(), |d| {
                d.child(command(
                    tooltip(
                        icon_button("closeSettings", "close", p, false),
                        ui.label("common.close"),
                        p,
                    ),
                    "closeSettings",
                    Value::Null,
                    true,
                    cx,
                ))
            })
    }

    fn nav_item(
        &self,
        section: Section,
        glyph: &'static str,
        active: bool,
        rail: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let palette = self.palette;
        let key = section.id();
        let label = self.ui.label(&format!("settings.nav.{key}"));
        let button = row(key, palette, active)
            .flex_none()
            .min_h(px(34.))
            .gap_2()
            .aria_label(label.clone())
            .tab_stop(true)
            .rounded(px(9.))
            .focus_visible(move |s| s.border_color(palette.focus))
            .text_color(if active { palette.accent } else { palette.text })
            .child(icon(
                glyph,
                if active {
                    palette.accent
                } else {
                    palette.muted
                },
                16.,
            ))
            .when(!rail, |d| {
                d.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(13.))
                        .line_height(px(17.))
                        .child(label.clone()),
                )
            })
            .when(rail, |d| tooltip(d.px_0().justify_center(), label, palette));
        let visit = move |v: &mut PlayerView, cx: &mut Context<PlayerView>| {
            v.preferences.modified = false;
            v.reset_confirmation();
            v.preferences.conflict = None;
            v.search_jump = None;
            v.send("settingsSection", json!(key), cx);
            v.preferences.dirty.set(true);
            cx.notify();
        };
        button
            .cursor_pointer()
            .on_click(cx.listener(move |v, _, _, cx| visit(v, cx)))
            .on_key_down(cx.listener(move |v, e: &KeyDownEvent, _, cx| {
                if matches!(e.keystroke.key.as_str(), "space" | "enter") {
                    cx.stop_propagation();
                    visit(v, cx);
                }
            }))
    }

    fn settings_nav(
        &self,
        current: &str,
        searching: bool,
        width: gpui::Pixels,
        rail: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let mut nav = div()
            .id("settings-navigation")
            .w(width)
            .flex_none()
            .overflow_y_scroll()
            .restrict_scroll_to_axis()
            .p(px(if rail { 7. } else { 10. }))
            .flex()
            .flex_col()
            .gap_1()
            .bg(p.strong)
            .border_r_1()
            .border_color(p.line);
        let mut last = None;
        for &(section, glyph, group) in Section::ALL {
            if last != Some(group) {
                if rail && last.is_some() {
                    nav = nav.child(div().flex_none().h(px(1.)).bg(p.line).mx_1().my_1());
                }
                if !rail {
                    let label = self.ui.label(
                        [
                            "preferences.general",
                            "preferences.interaction",
                            "preferences.extensions",
                            "preferences.system",
                        ][group],
                    );
                    nav = nav.child(
                        div()
                            .flex_none()
                            .pt(px(if last.is_none() { 3. } else { 10. }))
                            .pb_1()
                            .px_2()
                            .text_size(px(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .line_height(px(15.))
                            .text_color(p.muted)
                            .child(label),
                    );
                }
                last = Some(group);
            }
            nav = nav.child(self.nav_item(
                section,
                glyph,
                !searching && section.id() == current,
                rail,
                cx,
            ));
        }
        nav
    }

    fn preferences_content(
        &self,
        section: &str,
        all: &[Entry],
        content_width: gpui::Pixels,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let narrow = content_width < px(490.);
        let modified = self.preferences.modified;
        let query = &self.settings_search.query;
        if modified || !query.is_empty() {
            let visible = all
                .iter()
                .filter(|entry| (!modified || entry.modified) && entry.matches(query, &self.ui))
                .collect::<Vec<_>>();
            let links = if modified {
                Vec::new()
            } else {
                self.setting_links(cx)
            };
            if visible.is_empty() && links.is_empty() {
                return div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_3()
                    .py_12()
                    .text_color(self.palette.muted)
                    .child(icon(
                        if modified { "check" } else { "search" },
                        self.palette.muted,
                        27.,
                    ))
                    .child(self.ui.label(if modified && query.is_empty() {
                        "preferences.clean"
                    } else {
                        "search.empty"
                    }))
                    .when(modified, |d| {
                        d.child(
                            text_button(
                                "show-all",
                                self.ui.label("preferences.allSettings"),
                                self.palette,
                                false,
                            )
                            .cursor_pointer()
                            .tab_stop(true)
                            .on_click(cx.listener(|v, _, w, cx| {
                                v.clear_search_focus(w, cx);
                                v.switch_filter(cx);
                            })),
                        )
                    });
            }
            return self.entries_for(visible, narrow, cx).children(links);
        }
        let page = Section::from_id(section);
        let on_page = || all.iter().filter(|r| r.section == page && r.on_page);
        let native = || on_page().filter(|r| r.owner.is_none());
        let extra = || on_page().filter(|r| r.owner.is_some());
        let ui = &self.ui;
        let p = self.palette;
        let content = match page {
            Section::Appearance => self.appearance(all, narrow, window, cx),
            Section::Playback => {
                let history =
                    |r: &&Entry| matches!(r.target, super::entries::Target::Native("incognito"));
                self.entries_for(native().filter(|r| !history(r)), narrow, cx)
                    .child(
                        div()
                            .py_2()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .min_h(px(51.))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .child(ui.label("preferences.layout")),
                            )
                            .child(
                                text_button_content(
                                    "go-toolbar",
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(ui.label("layout.customize"))
                                        .child(icon("tracks", p.muted, 14.)),
                                    p,
                                    false,
                                )
                                .cursor_pointer()
                                .tab_stop(true)
                                .on_click(cx.listener(
                                    |v, _, w, cx| {
                                        v.visit_setting("toolbar", "settings.nav.toolbar", w, cx)
                                    },
                                )),
                            ),
                    )
                    .child(
                        self.entries_for(native().filter(history), narrow, cx)
                            .mt_5(),
                    )
            }
            Section::Subtitles => div()
                .flex()
                .flex_col()
                .gap_3()
                .when(extra().next().is_none(), |d| {
                    d.child(self.settings_heading(
                        "subtitles",
                        ui.label("settings.nav.subtitles"),
                        false,
                    ))
                    .child(
                        div()
                            .text_color(p.muted)
                            .child(ui.label("preferences.subtitleHelp")),
                    )
                })
                .child(self.entries_for(extra(), narrow, cx))
                .child(div().flex().flex_wrap().gap_2().child(self.setting_button(
                    "subtitle-plugins",
                    "preferences.manageSubtitles",
                    "openPlugins",
                    Value::Null,
                    true,
                    cx,
                ))),
            #[cfg(windows)]
            Section::Associations => div()
                .flex()
                .flex_col()
                .gap_3()
                .child(self.default_app_settings(cx))
                .when(crate::distribution::current().direct(), |section| {
                    section.child(self.explorer_settings(cx))
                }),
            #[cfg(windows)]
            Section::Picture => self.picture_settings(all, narrow, cx),
            Section::Toolbar => div()
                .flex()
                .flex_col()
                .gap_5()
                .child(self.layout_settings(false, content_width, cx))
                .child(self.entries_for(
                    native().filter(|r| {
                        matches!(r.target, super::entries::Target::Native("browserAppend"))
                    }),
                    narrow,
                    cx,
                )),
            Section::Menu => {
                let page = div().flex().flex_col().gap_4();
                #[cfg(windows)]
                let page = page.when(crate::distribution::current().direct(), |page| {
                    page.child(self.play_verb_settings(cx))
                });
                page.child(
                    self.layout_settings(true, content_width, cx)
                        .id("player-menu-editor")
                        .anchor_scroll(self.search_anchor("settings.menu.playerTitle")),
                )
            }
            Section::Shortcuts => div()
                .flex()
                .flex_col()
                .gap_2()
                .child(self.entries_for(native(), narrow, cx))
                .child(div().flex().child(self.setting_button(
                    "reset-shortcuts",
                    "common.restoreDefaults",
                    "resetShortcuts",
                    Value::Null,
                    true,
                    cx,
                ))),
            Section::Plugins => self.plugin_settings(!narrow, cx),
            Section::Automation => self.plan_settings(cx),
            Section::Ai => self.ai_settings(cx),
            Section::Storage => self.storage_settings(cx),
            Section::About => self.about(cx),
        };
        if !matches!(page, Section::Plugins | Section::Subtitles) && extra().next().is_some() {
            content.child(self.entries_for(extra(), narrow, cx).mt_4())
        } else {
            content
        }
    }

    pub(in crate::player) fn settings_dialog(
        &self,
        section: &str,
        motion: Frame,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let palette = self.palette;
        let size = window.viewport_size();
        let inline = self.inline_settings();
        let entries = self.displayed_entries();
        #[cfg(windows)]
        if self.adjusting_picture() {
            let panel = super::picture::PicturePanel::fit(size);
            let content =
                self.preferences_content(section, &entries, panel.content_width(), window, cx);
            return self.picture_panel(panel, content, motion, cx);
        }
        let width = if inline {
            (size.width - px(24.)).min(px(1000.))
        } else {
            size.width
        };
        let rail = width < px(707.);
        let nav_width = px(if rail {
            54.
        } else if width < px(830.) {
            160.
        } else {
            187.
        });
        let padding = px(if rail { 12. } else { 22. });
        let content_width = width - nav_width - padding * 2.;
        let count = entries.iter().filter(|e| e.modified).count();
        let searching = self.preferences.modified || !self.settings_search.query.is_empty();
        let content = self.preferences_content(section, &entries, content_width, window, cx);
        let pane = div().id(SharedString::from(format!(
            "settings-{section}-{searching}-{}",
            self.preferences.modified
        )));
        #[cfg(all(test, windows))]
        let pane = pane.track_scroll(&self.settings_scroll);
        let content = pane
            .when_some(
                self.search_jump.as_ref().filter(|_| !searching),
                |d, jump| d.track_scroll(&jump.handle),
            )
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .restrict_scroll_to_axis()
            .px(padding)
            .py_4()
            .child(
                content
                    .relative()
                    .top(px(motion.target().y_px()))
                    .opacity(motion.target().alpha()),
            );
        #[cfg(windows)]
        let content = content.when(
            !searching && section == "plugins" && self.search_jump.is_none(),
            |d| d.track_scroll(&self.plugin_settings_scroll),
        );
        let shell = div()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(palette.surface)
            .when(inline, |d| {
                // Only an overlay has an outside-click handler to shield.
                // Consuming a caption press in a separate window prevents
                // Windows from starting a drag or arming its close button.
                d.occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .w(width)
                    .h((size.height - px(24.)).min(px(696.)))
                    .rounded(px(14.))
                    .border_1()
                    .border_color(palette.line)
            })
            .when(!inline, |d| d.size_full())
            .child(self.settings_header(count, window, cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(self.settings_nav(section, searching, nav_width, rail, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .child(content)
                            .children(self.restore_notice(cx)),
                    ),
            );
        if inline {
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(palette.overlay)
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| this.send("closeSettings", Value::Null, cx)),
                )
                .child(shell)
        } else {
            shell
        }
    }
}
