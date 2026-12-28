//! The player owns the preference values. The non-modal window owns its own
//! focus tree, input, scrolling and animations and is closed with its player.
use super::*;
use crate::player::settings::{Section, WindowPreferences};
use gpui::{Bounds, TitlebarOptions, WeakEntity, WindowBounds, WindowOptions, size};

struct SettingsWindow {
    owner: WeakEntity<PlayerView>,
    handle: AnyWindowHandle,
    entrance: Entrance<String>,
    language: String,
}

impl SettingsWindow {
    fn new(
        owner: WeakEntity<PlayerView>,
        focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let handle = window.window_handle();
        if let Some(parent) = owner.upgrade() {
            cx.observe(&parent, |_, view, cx| {
                let player = view.read(cx);
                if player
                    .preferences
                    .needs_refresh(&player.ui, player.controller.settings_revision())
                {
                    cx.notify();
                }
            })
            .detach();
        }
        cx.observe_window_activation(window, |this, window, cx| {
            let _ = this.owner.update(cx, |player, cx| {
                if window.is_window_active() {
                    if !player.focus.contains_focused(window, cx) {
                        player.focus.focus(window, cx);
                    }
                    #[cfg(windows)]
                    if player.ui.settings.as_deref() == Some(ASSOCIATIONS) {
                        player.refresh_default_app_status(cx);
                    }
                } else {
                    player.slider_drag = None;
                }
            });
            cx.notify();
        })
        .detach();
        cx.observe_window_bounds(window, |this, window, cx| {
            if window.is_maximized() || window.is_fullscreen() {
                return;
            }
            let size = window.viewport_size();
            let _ = this.owner.update(cx, |player, _| {
                if let Some(section) = player.ui.settings.as_deref() {
                    let mut prefs = player.preferences.placement;
                    if prefs.resize(size) {
                        prefs.section = Section::from_id(section);
                        player.preferences.placement = prefs;
                        player.controller.remember_settings_window(prefs);
                    }
                }
            });
        })
        .detach();
        cx.on_release(|this: &mut Self, cx| {
            let _ = this.owner.update(cx, |player, cx| {
                if player.preferences.window == Some(this.handle) {
                    player.preferences.window = None;
                    player.slider_drag = None;
                    if player.ui.settings.is_some() {
                        player.send("closeSettings", Value::Null, cx);
                    }
                }
            });
        })
        .detach();
        window.focus(&focus, cx);
        Self {
            owner,
            handle,
            entrance: Default::default(),
            language: String::new(),
        }
    }
}

impl Render for SettingsWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let surface = self
            .owner
            .update(cx, |player, cx| {
                if player.preferences.window != Some(self.handle) {
                    return None;
                }
                let section = player.ui.settings.clone()?;
                if self.language != player.ui.language {
                    self.language.clone_from(&player.ui.language);
                    window.set_window_title(&window_title(&player.ui));
                }
                let now = player.clock.elapsed();
                let reduced = player.reduced_motion || cx.reduce_motion();
                if player.language_reveal.advance(now, reduced) {
                    window.request_animation_frame();
                }
                player.animate_plugin_details(now, reduced, window, cx);
                let frame = self.entrance.frame(Some(&section), now, reduced, window);
                let p = player.palette;
                let mut root = div()
                    .relative()
                    .size_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .bg(p.surface)
                    .text_color(p.text)
                    .text_size(px(14.))
                    .line_height(px(20.))
                    .track_focus(&player.focus)
                    .on_key_down(cx.listener(PlayerView::keyboard))
                    .on_mouse_move(cx.listener(|v, e: &MouseMoveEvent, _, cx| {
                        if v.slider_drag.is_some() && e.dragging() {
                            v.move_slider(e.position.x, cx);
                        }
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|v, e: &MouseUpEvent, _, cx| {
                            if v.slider_drag.is_some() {
                                v.release_slider(e.position.x, cx);
                            }
                        }),
                    )
                    .on_drop(cx.listener(|v, files: &ExternalPaths, w, cx| {
                        if files
                            .0
                            .iter()
                            .any(|path| crate::player::plugin_open::is_package(path))
                        {
                            v.drop_paths(files, w, cx);
                        }
                    }))
                    .child(player.settings_dialog(&section, frame, window, cx));
                if let Some(review) = player.package_overlay(window, cx) {
                    root = root.child(review);
                }
                Some(root)
            })
            .ok()
            .flatten();
        if surface.is_none() {
            window.remove_window();
        }
        div().size_full().children(surface)
    }
}

impl PlayerView {
    pub(in crate::player) fn inline_settings(&self) -> bool {
        self.ui.settings.is_some() && self.preferences.window.is_none() && !self.preferences.opening
    }

    pub(in crate::player) fn adjusting_picture(&self) -> bool {
        cfg!(windows)
            && self.inline_settings()
            && self.ui.settings.as_deref() == Some("picture")
            && self.ui.loaded
            && !self.ui.audio_only
            && !self.preferences.modified
            && self.settings_search.query.is_empty()
    }

    #[cfg(windows)]
    pub(in crate::player) fn adjust_picture_in_player(&mut self, cx: &mut Context<Self>) {
        if self.ui.settings.as_deref() != Some("picture") || !self.ui.loaded || self.ui.audio_only {
            return;
        }
        self.search_jump = None;
        self.detach_settings_window(cx);
        let player = self.playback_window();
        // Removing Settings can activate the store or another app. Restore the
        // actual video window after detaching, even if it was minimized.
        cx.defer(move |cx| {
            let _ = player.update(cx, |v, w, cx| {
                if v.adjusting_picture() {
                    w.activate_window();
                    v.focus.focus(w, cx);
                    cx.notify();
                }
            });
        });
        cx.notify();
    }

    pub(in crate::player) fn settings_in(&self, window: &Window) -> bool {
        self.ui.settings.is_some()
            && (self.inline_settings() || self.preferences.window == Some(window.window_handle()))
    }
    pub(in crate::player) fn bring_preferences_forward(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.preferences.window {
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, w, _| w.activate_window());
            });
        }
    }

    pub(in crate::player) fn detach_settings_window(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.preferences.window.take() {
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, w, _| w.remove_window());
            });
        }
    }
    pub(in crate::player) fn sync_settings_window(&mut self, cx: &mut Context<Self>) {
        self.reset_confirmation();
        let Some(section) = self.ui.settings.as_deref() else {
            self.detach_settings_window(cx);
            self.preferences.closed();
            return;
        };
        let first = self.preferences.window.is_none() && !self.preferences.opening;
        if first {
            self.preferences.placement = self.ui.settings_window;
        }
        self.preferences.placement.section = Section::from_id(section);
        self.controller
            .remember_settings_window(self.preferences.placement);
        self.preferences.section_changed();
        if section == "storage" {
            self.refresh_cache_size(cx);
        }
        if !first {
            return;
        }
        if self.plugins.needs_discovery() {
            self.load_plugins(cx);
        }
        self.preferences.opening = true;
        let owner = cx.weak_entity();
        let focus = self.focus.clone();
        let requested = self.preferences.placement;
        let options = settings_options(requested, window_title(&self.ui), cx);
        let task = cx.open_window(options, move |window, cx| {
            #[cfg(target_os = "macos")]
            window.set_native_titlebar_visibility(false);
            #[cfg(windows)]
            crate::player::window_corners::attach(window);
            let attached = owner
                .update(cx, |v, cx| {
                    v.preferences.opening = false;
                    if v.ui.settings.is_none() {
                        return false;
                    }
                    v.preferences.window = Some(window.window_handle());
                    cx.notify();
                    true
                })
                .unwrap_or(false);
            if !attached {
                window.remove_window();
            }
            cx.new(|cx| SettingsWindow::new(owner, focus, window, cx))
        });
        cx.spawn(async move |owner, cx| {
            if let Err(error) = task.await {
                eprintln!("Could not open preference window: {error}");
                let _ = owner.update(cx, |v, cx| {
                    v.preferences.opening = false;
                    cx.notify();
                });
            }
        })
        .detach();
    }
    pub(in crate::player) fn settings_caption(&self, window: &Window) -> Div {
        let btn = |key| caption(key, self.palette);
        let min = btn("minimize");
        let max = btn(if window.is_maximized() {
            "restore"
        } else {
            "maximize"
        });
        let close = btn("close");
        #[cfg(windows)]
        let controls = [
            min.window_control_area(WindowControlArea::Min),
            max.on_click(|_, w, _| w.zoom_window()),
            close.window_control_area(WindowControlArea::Close),
        ];
        #[cfg(unix)]
        let controls = [
            min.on_click(|_, w, _| w.minimize_window()),
            max.on_click(|_, w, _| w.zoom_window()),
            close.on_click(|_, w, _| w.remove_window()),
        ];
        div().flex().flex_none().h(px(32.)).children(controls)
    }
}

fn window_title(ui: &UiState) -> String {
    format!("OpenPlayer · {}", ui.label("settings.title"))
}

fn settings_options(requested: WindowPreferences, title: String, cx: &App) -> WindowOptions {
    let mut area = size(px(requested.width as f32), px(requested.height as f32));
    if let Some(display) = cx.primary_display() {
        let max = display.bounds().size;
        area.width = area.width.min((max.width - px(28.)).max(px(560.)));
        area.height = area.height.min((max.height - px(80.)).max(px(390.)));
    }
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, area, cx))),
        window_min_size: Some(size(px(560.), px(390.))),
        #[cfg(target_os = "linux")]
        window_decorations: Some(gpui::WindowDecorations::Client),
        // GNOME matches this to dev.openplayer.app.desktop for the dock icon and name.
        #[cfg(target_os = "linux")]
        app_id: Some("dev.openplayer.app".into()),
        #[cfg(target_os = "macos")]
        app_owns_titlebar_drag: true,
        titlebar: Some(TitlebarOptions {
            title: Some(title.into()),
            appears_transparent: true,
            ..Default::default()
        }),
        ..Default::default()
    }
}
