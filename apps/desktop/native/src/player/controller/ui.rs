pub(super) mod transfer;

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
};

#[cfg(windows)]
use anyhow::bail;
use anyhow::{Result, anyhow};
use gpui::Pixels;
use openplayer_core::PlaybackCommand;
use serde_json::Value;
#[cfg(windows)]
use std::{iter::once, ptr};
#[cfg(windows)]
use windows_sys::Win32::{UI::Shell::ShellExecuteW, UI::WindowsAndMessaging::SW_SHOWNORMAL};

#[cfg(target_os = "linux")]
use super::preferences::HIGH_PRECISION_COLOR;
#[cfg(windows)]
use super::preferences::{PLAYBACK_GPU, VULKAN_RENDERER, VULKAN_VIDEO};
use super::{
    Controller,
    preferences::{
        ACCENT, BROWSER_APPEND, DEFAULT_CHORDS, DEFAULT_TITLEBAR_OPACITY,
        DEFAULT_TRANSPORT_OPACITY, FAVORITE_DIRECTORIES, FAVORITE_MEDIA, FILENAME_POSITION,
        FILENAME_SIZE, HIDE_DELAY, INCOGNITO, LANGUAGE, LAST_MEDIA_DIRECTORY,
        MEDIA_BROWSER_OPTIONS, MONITOR_OPACITY, MOUSE, NATIVE_PLAYBACK_CONTROLS,
        PLUGIN_PLAYBACK_CONTROLS, QUIET_KEYBOARD, SHORTCUTS, SHOW_FILENAME, TIMELINE_PREVIEW,
        TITLEBAR_OPACITY, TRANSPORT_OPACITY, WHEEL_SENSITIVITY, default_chords,
    },
};
use crate::player::{
    interaction::{MouseBindings, hide_delay},
    locale,
    toolbar::{NativePlaybackControl, PlaybackToolbarLayout},
    ui_state::{
        ContextMenu, DEFAULT_MONITOR_OPACITY, DEFAULT_SEEKS, FILENAME_SIZE_RANGE, FilenamePosition,
        LabeledId, LoopMode, MediaPanel, MenuItem, MenuPosition, NamedItem, SEEK_KEYS, SeekStep,
        Shortcut, Speed, StreamDialog, Theme, Version, WHEEL_RANGE,
    },
};

const REPOSITORY: &str = "https://github.com/AreChen/OpenPlayer";
const RELEASES: &str = "https://github.com/AreChen/OpenPlayer/releases";
const CONTRIBUTORS: &str = "https://github.com/AreChen/OpenPlayer/graphs/contributors";
const LICENSE: &str = "https://github.com/AreChen/OpenPlayer/blob/main/LICENSE";
use super::preferences::{APPEARANCE, LAYOUT, MENU_ORDER, SETTINGS_WINDOW, TOOLBAR_ORDER};
use crate::player::theme::catalog;
use crate::player::window_layout::placement::Layout;
use crate::player::{settings::WindowPreferences, toolbar::Order};

fn initial_monitor_opacity(panel: Option<f32>) -> f64 {
    panel
        .filter(|v| (0.0..=1.0).contains(v))
        .map_or(DEFAULT_MONITOR_OPACITY, f64::from)
}

#[derive(Clone)]
pub(in crate::player) enum LayoutSnapshot {
    Menu(Order, crate::player::menu::Preferences),
    Bar(
        Order,
        std::collections::BTreeSet<NativePlaybackControl>,
        BTreeMap<String, bool>,
    ),
}

impl Controller {
    pub(in crate::player) fn set_layout_order(&mut self, menu: bool, order: Order) {
        let (dest, key) = if menu {
            (&mut self.ui.menu_order, MENU_ORDER)
        } else {
            (&mut self.ui.toolbar_order, TOOLBAR_ORDER)
        };
        self.preferences.set(key, order.save());
        *dest = order;
        self.schedule_settings();
    }
    pub(in crate::player) fn default_shortcut(id: &str) -> Option<&'static str> {
        DEFAULT_CHORDS
            .iter()
            .find_map(|(key, chord)| (*key == id && !chord.is_empty()).then_some(*chord))
    }
    pub(in crate::player) fn reset_opacity(&mut self, title: bool) {
        let key = if title {
            TITLEBAR_OPACITY
        } else {
            TRANSPORT_OPACITY
        };
        if title {
            self.ui.titlebar_opacity = DEFAULT_TITLEBAR_OPACITY;
        } else {
            self.ui.transport_opacity = DEFAULT_TRANSPORT_OPACITY;
        }
        self.ui.opacity_custom[usize::from(!title)] = false;
        self.preferences.set(key, None);
        self.refresh_appearance();
        self.schedule_settings();
    }
    pub(in crate::player) fn layout_snapshot(&self, menu: bool) -> LayoutSnapshot {
        if menu {
            LayoutSnapshot::Menu(self.ui.menu_order.clone(), self.ui.menu.clone())
        } else {
            LayoutSnapshot::Bar(
                self.ui.toolbar_order.clone(),
                self.hidden_native_playback_controls.clone(),
                self.plugin_playback_controls.clone(),
            )
        }
    }
    pub(in crate::player) fn restore_layout_snapshot(
        &mut self,
        snapshot: LayoutSnapshot,
    ) -> Result<()> {
        match snapshot {
            LayoutSnapshot::Menu(order, menu) => {
                self.preferences.set(super::preferences::MENU, menu.save()?);
                self.ui.menu = menu;
                self.set_layout_order(true, order);
            }
            LayoutSnapshot::Bar(order, hidden, plugins) => {
                let keys = hidden.iter().map(|c| c.action()).collect::<Vec<_>>();
                self.preferences.set(
                    NATIVE_PLAYBACK_CONTROLS,
                    Some(serde_json::to_string(&keys)?),
                );
                self.preferences.set(
                    PLUGIN_PLAYBACK_CONTROLS,
                    Some(serde_json::to_string(&plugins)?),
                );
                self.plugin_playback_controls = plugins;
                self.hidden_native_playback_controls = hidden;
                self.set_layout_order(false, order);
            }
        }
        Ok(())
    }
    pub(in crate::player) fn remember_settings_window(&mut self, preferences: WindowPreferences) {
        if self.ui.settings_window != preferences {
            self.preferences
                .set(SETTINGS_WINDOW, serde_json::to_string(&preferences).ok());
            self.ui.settings_window = preferences;
            self.schedule_settings();
        }
    }

    pub(super) fn version(&mut self) {
        self.ui.version = Some(Version {
            name: "OpenPlayer".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            license: env!("CARGO_PKG_LICENSE").into(),
            license_url: LICENSE.into(),
            contributors_url: CONTRIBUTORS.into(),
            repository: REPOSITORY.into(),
            releases_url: RELEASES.into(),
        });
    }

    pub(super) fn restore_preferences(&mut self) {
        let stored = match self.preferences.read() {
            Ok(stored) => stored,
            Err(error) => {
                eprintln!("OpenPlayer preferences: {error:#}");
                BTreeMap::new()
            }
        };
        let opacity = |key, default| {
            stored
                .get(key)
                .and_then(|value| value.parse::<f64>().ok())
                .filter(|value| value.is_finite())
                .map_or(default, |value| value.clamp(0., 1.))
        };
        self.ui.layout = stored
            .get(LAYOUT)
            .and_then(|v| serde_json::from_str(v).ok())
            .unwrap_or_default();
        self.ui.opacity_custom = [
            stored.contains_key(TITLEBAR_OPACITY),
            stored.contains_key(TRANSPORT_OPACITY),
        ];
        self.ui.titlebar_opacity = opacity(TITLEBAR_OPACITY, DEFAULT_TITLEBAR_OPACITY);
        self.ui.transport_opacity = opacity(TRANSPORT_OPACITY, DEFAULT_TRANSPORT_OPACITY);
        self.ui.language = stored
            .get(LANGUAGE)
            .cloned()
            .unwrap_or_else(|| "system".into());
        self.ui.incognito = stored.get(INCOGNITO).is_some_and(|value| value == "true");
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        self.media_access.restore(&stored);
        self.ui.mouse = MouseBindings::load(stored.get(MOUSE));
        #[cfg(windows)]
        {
            self.ui.playback_gpu = stored.get(PLAYBACK_GPU).cloned();
            self.ui.vulkan_video = stored.get(VULKAN_VIDEO).is_some_and(|v| v == "true");
            self.ui.vulkan_renderer = stored.get(VULKAN_RENDERER).is_some_and(|v| v == "true");
        }
        self.ui.hide_delay =
            hide_delay(stored.get(HIDE_DELAY).and_then(|s| s.parse().ok())).unwrap_or(3);
        self.ui.quiet_keyboard = stored
            .get(QUIET_KEYBOARD)
            .is_some_and(|value| value == "true");
        self.ui.seek_steps = std::array::from_fn(|i| {
            stored
                .get(SEEK_KEYS[i])
                .and_then(|s| serde_json::from_str::<SeekStep>(s).ok())
                .filter(SeekStep::valid)
                .unwrap_or(DEFAULT_SEEKS[i])
        });
        self.ui.wheel_sensitivity = stored
            .get(WHEEL_SENSITIVITY)
            .and_then(|s| s.parse().ok())
            .filter(|n| WHEEL_RANGE.contains(u64::from(*n)))
            .unwrap_or(WHEEL_RANGE.default);
        self.ui.show_filename = stored.get(SHOW_FILENAME).is_none_or(|s| s != "false");
        self.ui.filename_size = stored
            .get(FILENAME_SIZE)
            .and_then(|s| s.parse().ok())
            .filter(|n| FILENAME_SIZE_RANGE.contains(u64::from(*n)))
            .unwrap_or(FILENAME_SIZE_RANGE.default);
        self.ui.filename_position = stored
            .get(FILENAME_POSITION)
            .and_then(|s| FilenamePosition::parse(s))
            .unwrap_or_default();
        self.ui.browser_append = stored.get(BROWSER_APPEND).is_some_and(|s| s == "true");
        self.ui.timeline_preview = stored
            .get(TIMELINE_PREVIEW)
            .is_none_or(|value| value != "false");
        self.ui.restore_queue = stored
            .get(super::preferences::RESTORE_QUEUE)
            .is_some_and(|value| value == "true");
        #[cfg(target_os = "linux")]
        {
            self.ui.high_precision_color = stored
                .get(HIGH_PRECISION_COLOR)
                .is_some_and(|value| value == "true");
        }
        self.ui.accent_override = stored.get(ACCENT).and_then(|value| valid_accent(value));
        self.ui.shortcut_bindings = self
            .preferences
            .load_shortcuts(stored.get(SHORTCUTS).map(String::as_str))
            .into();
        let favorites = |key| {
            let mut paths: Vec<PathBuf> = stored
                .get(key)
                .and_then(|value| serde_json::from_str(value).ok())
                .unwrap_or_default();
            paths.retain(|path| path.is_absolute());
            paths
        };
        self.favorite_directories = favorites(FAVORITE_DIRECTORIES);
        let mut media = favorites(FAVORITE_MEDIA);
        media.retain(|path| crate::media_paths::is_supported_media_path(path));
        *self.favorite_media.paths_mut() = media;
        self.media_browser_options = stored
            .get(MEDIA_BROWSER_OPTIONS)
            .and_then(|value| serde_json::from_str(value).ok())
            .unwrap_or_default();
        self.pending_exports = stored.get(super::preferences::EXPORT_QUEUE).cloned();
        self.plugin_data = stored
            .get(super::preferences::PLUGIN_DATA)
            .and_then(|v| serde_json::from_str(v).ok())
            .unwrap_or_default();
        self.plugin_enablement = stored
            .get(super::preferences::PLUGIN_ENABLEMENT)
            .and_then(|value| serde_json::from_str(value).ok())
            .unwrap_or_default();
        self.plugin_playback_controls = stored
            .get(PLUGIN_PLAYBACK_CONTROLS)
            .and_then(|value| serde_json::from_str(value).ok())
            .unwrap_or_default();
        self.ui.toolbar_order = Order::restore(stored.get(TOOLBAR_ORDER));
        self.ui.menu_order = Order::restore(stored.get(MENU_ORDER));
        self.ui.settings_window = WindowPreferences::restore(stored.get(SETTINGS_WINDOW));
        self.ui.menu = super::super::menu::Preferences::restore(
            stored.get(super::preferences::MENU).map(String::as_str),
        );
        self.hidden_native_playback_controls = stored
            .get(NATIVE_PLAYBACK_CONTROLS)
            .and_then(|value| serde_json::from_str::<Vec<String>>(value).ok())
            .into_iter()
            .flatten()
            .filter_map(|action| NativePlaybackControl::from_action(&action))
            .collect();
        #[cfg(windows)]
        {
            self.picture =
                super::super::picture::Picture::restore(stored.get(super::preferences::PICTURE));
        }
        self.restore_capture_options(stored.get(super::preferences::CAPTURE_OPTIONS));
        self.subtitle_style = stored
            .get(super::preferences::SUBTITLE_STYLE)
            .and_then(|value| serde_json::from_str::<super::SubtitleStyle>(value).ok())
            .filter(|style| style.validate().is_ok())
            .unwrap_or_default();
        #[cfg(windows)]
        if let Some(parameters) = stored
            .get(super::preferences::NEURAL_RENDERING)
            .and_then(|value| serde_json::from_str::<super::NeuralRenderingParameters>(value).ok())
        {
            self.neural_rendering = parameters.bounded();
        }
        #[cfg(windows)]
        {
            self.frame_generation_resolution = stored
                .get(super::preferences::FRAME_GENERATION_RESOLUTION)
                .and_then(|value| serde_json::from_str(value).ok())
                .unwrap_or_default();
            self.compute_gpus = stored
                .get(super::preferences::COMPUTE_GPUS)
                .and_then(|value| serde_json::from_str(value).ok())
                .unwrap_or_default();
        }
        self.last_media_directory = stored
            .get(LAST_MEDIA_DIRECTORY)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute());
        self.ui.accents = [
            "#caa05d", "#78d5b3", "#93b4ff", "#d78372", "#b48cf2", "#e4b95f",
        ]
        .map(str::to_owned)
        .into();
        self.ui.themes = catalog::builtins().into();
        self.ui.choice = stored
            .get(APPEARANCE)
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or_default();
        // Before 4.5 only the panels had an independent user setting. Never
        // inherit the transport bar here, even if it is fully transparent.
        self.ui.monitor_opacity = opacity(
            MONITOR_OPACITY,
            initial_monitor_opacity(self.ui.choice.panel_opacity),
        );
        self.refresh_appearance();
    }

    pub(super) fn load_local_labels(&mut self) {
        let language = self.ui.language.as_str();
        self.ui.labels = locale::labels(language);
        self.ui.loops = ["through", "all", "one", "off"]
            .map(|mode| LoopMode {
                mode: mode.into(),
                label: locale::label(language, &format!("loop.{mode}.label")).into(),
                description: locale::label(language, &format!("loop.{mode}.description")).into(),
            })
            .into();
        self.ui.languages = std::iter::once("system")
            .chain(locale::LANGUAGES.iter().copied())
            .map(|id| LabeledId {
                id: id.into(),
                label: locale::label(language, &format!("settings.appearance.languages.{id}"))
                    .into(),
            })
            .collect();
        self.ui.speeds = [0.5, 0.75, 1., 1.25, 1.5, 2.]
            .map(|value| Speed {
                value,
                label: format!("{value}x"),
            })
            .into();
        self.refresh_shortcuts();
    }

    fn refresh_shortcuts(&mut self) {
        self.ui.shortcut_rows = DEFAULT_CHORDS
            .iter()
            .map(|(id, _)| Shortcut {
                id: (*id).into(),
                label: locale::label(&self.ui.language, &format!("shortcuts.actions.{id}")).into(),
                binding: self.ui.shortcut_bindings.get(*id).cloned(),
            })
            .collect();
    }

    fn save_shortcuts(&mut self) -> Result<()> {
        self.preferences
            .save_shortcuts(&self.ui.shortcut_bindings)?;
        self.refresh_shortcuts();
        self.schedule_settings();
        Ok(())
    }

    pub(in crate::player) fn set_layout(&mut self, layout: Layout) {
        if self.ui.layout == layout {
            return;
        }
        if let Ok(value) = serde_json::to_string(&layout) {
            self.preferences.set(LAYOUT, Some(value));
            self.ui.layout = layout;
            self.schedule_settings();
        }
    }

    pub(in crate::player) fn replace_themes(&mut self, installed: Vec<Theme>) {
        let mut themes = catalog::builtins();
        themes.extend(installed);
        self.ui.themes = themes.into();
        self.refresh_appearance();
    }

    pub(in crate::player) fn system_theme(&mut self, appearance: gpui::WindowAppearance) {
        let light = matches!(
            appearance,
            gpui::WindowAppearance::Light | gpui::WindowAppearance::VibrantLight
        );
        if self.ui.system_light != light {
            self.ui.system_light = light;
            if self.ui.choice.selected == "system" {
                self.refresh_appearance();
            }
        }
    }

    pub(in crate::player) fn preview_theme(
        &mut self,
        preview: Option<Arc<openplayer_plugin_runtime::theme::ThemeBundle>>,
    ) {
        self.ui.preview_theme = preview;
        self.refresh_appearance();
    }

    fn refresh_appearance(&mut self) {
        let Some(active) = self.ui.choice.active(self.ui.system_light, &self.ui.themes) else {
            return;
        };
        self.ui.theme_id = Some(active.id.clone());
        let mut tokens = catalog::tokens(self.ui.preview_theme.as_ref().unwrap_or(&active.bundle));
        if self.ui.preview_theme.is_none() {
            for (flag, key) in self
                .ui
                .opacity_custom
                .into_iter()
                .zip(["titlebarOpacity", "transportOpacity"])
            {
                if flag {
                    tokens.remove(key);
                }
            }
            if let Some(accent) = self.ui.accent_override.as_ref() {
                tokens.insert("--accent".into(), accent.clone());
            }
            if let Some(alpha) = self.ui.choice.panel_opacity {
                tokens.insert("panelOpacity".into(), alpha.to_string());
            }
        }
        self.ui.appearance = Some(Arc::new(tokens));
        self.ui.appearance_generation = self.ui.appearance_generation.wrapping_add(1);
    }

    pub(in crate::player) fn change_theme(&mut self, choice: catalog::Choice) -> Result<()> {
        if choice
            .panel_opacity
            .is_some_and(|v| !(0.0..=1.0).contains(&v))
            || [&choice.dark, &choice.light, &choice.selected]
                .into_iter()
                .chain(choice.icons.iter())
                .any(|s| s.len() > 96 || s.is_empty())
        {
            return Err(anyhow!("Invalid theme settings"));
        }
        let selected = choice.selected != self.ui.choice.selected;
        if choice.panel_opacity != self.ui.choice.panel_opacity {
            // Freeze the pre-upgrade value on the first panel edit. Loading a
            // profile alone should not create any pending database writes.
            self.preferences
                .set(MONITOR_OPACITY, Some(self.ui.monitor_opacity.to_string()));
        }
        self.preferences
            .set(APPEARANCE, Some(serde_json::to_string(&choice)?));
        self.ui.choice = choice;
        self.ui.preview_theme = None;
        if selected {
            self.ui.accent_override = None;
            self.preferences.set(ACCENT, None);
        }
        self.refresh_appearance();
        self.schedule_settings();
        Ok(())
    }

    fn set_accent(&mut self, color: Option<&str>) -> Result<()> {
        let color = color
            .map(|text| {
                valid_accent(text).ok_or_else(|| anyhow!("Expected a hex color such as #caa05d"))
            })
            .transpose()?;
        self.ui.accent_override.clone_from(&color);
        self.preferences.set(ACCENT, color);
        self.refresh_appearance();
        self.schedule_settings();
        Ok(())
    }

    fn set_monitor_opacity(&mut self, opacity: f64) {
        self.ui.monitor_opacity = opacity.clamp(0., 1.);
        self.preferences
            .set(MONITOR_OPACITY, Some(self.ui.monitor_opacity.to_string()));
        self.schedule_settings();
    }

    fn set_opacity(&mut self, key: &'static str, opacity: f64) {
        let opacity = opacity.clamp(0., 1.);
        if key == TITLEBAR_OPACITY {
            self.ui.titlebar_opacity = opacity;
        } else {
            self.ui.transport_opacity = opacity;
        }
        self.preferences.set(key, Some(opacity.to_string()));
        self.ui.opacity_custom[usize::from(key != TITLEBAR_OPACITY)] = true;
        self.refresh_appearance();
        self.schedule_settings();
    }

    pub(super) fn stream_error(&mut self, error: String) {
        if let Some(stream) = self.ui.stream.as_mut() {
            stream.error = Some(error);
        } else {
            self.ui.error = Some(error);
        }
    }

    fn show_stream(&mut self) {
        self.ui.stream = Some(StreamDialog {
            error: None,
            history: self
                .stream_history
                .iter()
                .map(|entry| NamedItem {
                    name: entry.name.clone(),
                    filename: None,
                })
                .collect(),
        });
    }

    fn context_menu(&mut self, position: MenuPosition) {
        let mut items = Vec::new();
        let mut previous = None;
        for row in self.ui.menu_order.menu_items() {
            if !self.ui.menu.visible(row.action) {
                continue;
            }
            let enabled = match row.action {
                "openFileLocation" => self.current.as_ref().is_some_and(|media| !media.network),
                "stopPlayback" | "restartPlayback" | "mediaProperties" => self.ui.loaded,
                "fitWindowToVideo" => self.ui.video_aspect_ratio.is_some(),
                "toggleAlwaysOnTop" => {
                    !cfg!(target_os = "linux") || std::env::var_os("WAYLAND_DISPLAY").is_none()
                }
                _ => true,
            };
            if !enabled
                && matches!(
                    row.action,
                    "openFileLocation" | "mediaProperties" | "fitWindowToVideo"
                )
            {
                continue;
            }
            let index = row.group;
            if previous.replace(index).is_some_and(|last| last != index) {
                items.push(MenuItem {
                    id: format!("divider-{index}"),
                    label: None,
                    icon: None,
                    shortcut: None,
                    disabled: false,
                    divider: true,
                });
            }
            let (label, icon) = if row.action == "togglePlayback" && self.ui.playing {
                ("pause", "pause")
            } else {
                (row.label, row.icon)
            };
            items.push(MenuItem {
                id: row.action.into(),
                label: Some(
                    locale::label(&self.ui.language, &format!("contextMenu.{label}")).into(),
                ),
                icon: Some(icon.into()),
                shortcut: row
                    .shortcut
                    .and_then(|action| self.ui.shortcut_bindings.get(action).cloned()),
                disabled: !enabled,
                divider: false,
            });
        }
        self.ui.context = Some(ContextMenu { position, items });
    }

    pub(in crate::player) fn native_playback_control_visible(
        &self,
        control: NativePlaybackControl,
    ) -> bool {
        control.default_visible() != self.hidden_native_playback_controls.contains(&control)
    }

    pub(in crate::player) fn playback_toolbar_layout(
        &self,
        width: Pixels,
        plugin_count: usize,
    ) -> PlaybackToolbarLayout {
        PlaybackToolbarLayout::new(
            width,
            &self.hidden_native_playback_controls,
            plugin_count,
            &self.ui.toolbar_order,
        )
    }

    fn toggle_native_playback_control(&mut self, control: NativePlaybackControl) -> Result<()> {
        if !self.hidden_native_playback_controls.remove(&control) {
            self.hidden_native_playback_controls.insert(control);
        }
        let hidden: Vec<&str> = self
            .hidden_native_playback_controls
            .iter()
            .map(|control| control.action())
            .collect();
        self.preferences.set(
            NATIVE_PLAYBACK_CONTROLS,
            if hidden.is_empty() {
                None
            } else {
                Some(serde_json::to_string(&hidden)?)
            },
        );
        self.schedule_settings();
        Ok(())
    }

    pub(in crate::player) fn remove_queue_items(&mut self, ids: &[u64]) -> Result<bool> {
        if self.current.is_some() && self.ui.queue_id().is_some_and(|id| ids.contains(&id)) {
            // Keep the old queue intact if the backend rejects the switch.
            // A stopped queue can retain a cursor but must not auto-start.
            if let Some(next) = self.queue.first_remaining(ids).cloned() {
                let paused = self.ui.loaded && !self.ui.playing && !self.session.ended();
                self.load(next, true)?;
                self.resume_paused = paused;
            } else {
                self.execute(PlaybackCommand::Stop)?;
            }
        }
        let changed = self.queue.remove_items(ids);
        if changed {
            self.refresh_queue_items();
        }
        Ok(changed)
    }

    pub(in crate::player) fn drop_queue_items(
        &mut self,
        ids: &[u64],
        gap: usize,
        upcoming: bool,
    ) -> bool {
        let repeat = upcoming.then(|| self.repeat());
        if !self.queue.move_to_gap(ids, gap, repeat) {
            return false;
        }
        if upcoming {
            self.refresh_queue();
        } else {
            self.refresh_queue_items();
        }
        true
    }

    pub(super) fn move_queue_items(&mut self, ids: &[u64], target: u64) -> bool {
        let changed = self.queue.move_items(ids, target);
        if changed {
            self.refresh_queue_items();
        }
        changed
    }

    pub(super) fn action(&mut self, kind: &str, value: Value) -> Result<()> {
        match kind {
            "togglePlayback" => self.execute(PlaybackCommand::TogglePlayback)?,
            "stopPlayback" => self.execute(PlaybackCommand::Stop)?,
            "restartPlayback" => self.execute(PlaybackCommand::Restart)?,
            "previous" => self.execute(PlaybackCommand::Previous)?,
            "next" => self.execute(PlaybackCommand::Next)?,
            "queueItem" => {
                if let Some(index) = value.as_u64().and_then(|index| index.try_into().ok()) {
                    self.execute(PlaybackCommand::Select(index))?;
                }
            }
            "queuePlayNext" => {
                let index = serde_json::from_value(value)?;
                anyhow::ensure!(self.queue.play_next(index), "Invalid next item");
                self.refresh_queue();
            }
            "queueRemove" => {
                let index: usize = serde_json::from_value(value)?;
                // The existing plugin/MCP remove command cannot replace playback.
                anyhow::ensure!(self.queue.remove(index), "Cannot remove this item");
                self.refresh_queue_items();
            }
            "queueMove" => {
                let [from, to]: [usize; 2] = serde_json::from_value(value)?;
                let ids = self.queue.ids();
                anyhow::ensure!(from < ids.len() && to < ids.len(), "Invalid queue position");
                self.move_queue_items(&[ids[from]], ids[to]);
            }
            "historyItem" => {
                if let Some(entry) = value
                    .as_u64()
                    .and_then(|index| self.history.get(index as usize))
                {
                    self.execute(PlaybackCommand::Open(vec![entry.path.clone()]))?;
                }
            }
            "clearHistory" => {
                let history = self.store()?.clear().map_err(anyhow::Error::msg)?;
                self.preferences.set(super::preferences::LAST_QUEUE, None);
                self.schedule_settings();
                self.queue_stopped = false;
                self.cleared_at = self.ui.loaded.then_some(self.ui.position);
                self.set_history(history);
            }
            "frameBackward" => self.execute(PlaybackCommand::FrameBackward)?,
            "frameForward" => self.execute(PlaybackCommand::FrameForward)?,
            "toggleTime" => {
                if self.ui.fps.is_some() && self.ui.duration > 0. {
                    self.ui.time_display_frames = !self.ui.time_display_frames;
                    self.playback.time_display_mode = if self.ui.time_display_frames {
                        "frames"
                    } else {
                        "timecode"
                    }
                    .into();
                    self.pending_settings.time_display_mode =
                        Some(self.playback.time_display_mode.clone());
                    self.schedule_settings();
                }
            }
            "toggleMute" => {
                if let Some(mpv) = &self.mpv {
                    mpv.set_property("mute", !self.ui.muted)?;
                }
                self.ui.muted = !self.ui.muted;
            }
            "volume" => {
                if let Some(value) = value.as_f64() {
                    let volume = value.clamp(0., 1.);
                    let unmute = self.ui.muted && volume > 0.;
                    if let Some(mpv) = &self.mpv {
                        mpv.set_property("volume", volume * 100.)?;
                        if unmute {
                            mpv.set_property("mute", false)?;
                        }
                    }
                    if unmute {
                        self.ui.muted = false;
                    }
                    self.ui.volume = volume;
                    self.playback.volume = volume * 100.;
                    self.pending_settings.volume = Some(self.playback.volume);
                    self.schedule_settings();
                }
            }
            "toggleDecode" => {
                self.finish_key_seek()?;
                let software = self.playback.hwdec_mode == "software";
                if let Some(mpv) = &self.mpv {
                    mpv.set_property(
                        "hwdec",
                        if software {
                            self.preferred_decoder()
                        } else {
                            "no"
                        },
                    )?;
                }
                self.playback.hwdec_mode = if software { "hardware" } else { "software" }.into();
                self.pending_settings.hwdec_mode = Some(self.playback.hwdec_mode.clone());
                self.ui.software_decode = !software;
                self.schedule_settings();
            }
            "speed" => {
                if let Some(value) = value.as_f64() {
                    self.finish_key_seek()?;
                    let speed = value.clamp(0.25, 4.);
                    if let Some(mpv) = &self.mpv {
                        mpv.set_property("speed", speed)?;
                    }
                    self.ui.speed = speed;
                    self.ui.speed_label = format!("{speed}x");
                    self.playback.playback_speed = speed;
                    self.pending_settings.playback_speed = Some(speed);
                    self.reanchor_timeline();
                    self.schedule_settings();
                }
            }
            "shuffle" | "toggleShuffle" | "loop" | "queueMode" => {
                let (enabled, mode): (bool, String) = match kind {
                    "queueMode" => serde_json::from_value(value)?,
                    "loop" => (self.playback.shuffle, serde_json::from_value(value)?),
                    "toggleShuffle" => (!self.playback.shuffle, self.playback.loop_mode.clone()),
                    _ => (
                        serde_json::from_value(value)?,
                        self.playback.loop_mode.clone(),
                    ),
                };
                anyhow::ensure!(
                    matches!(mode.as_str(), "off" | "through" | "one" | "all"),
                    "Invalid playback mode"
                );
                if enabled == self.playback.shuffle && mode == self.playback.loop_mode {
                    return Ok(());
                }
                if enabled != self.playback.shuffle {
                    self.playback.shuffle = enabled;
                    self.ui.shuffle = enabled;
                    self.queue.set_shuffle(enabled);
                    self.pending_settings.shuffle = Some(enabled);
                }
                if mode != self.playback.loop_mode {
                    self.playback.loop_mode.clone_from(&mode);
                    self.ui.loop_mode.clone_from(&mode);
                    self.pending_settings.loop_mode = Some(mode);
                }
                self.refresh_queue();
                self.schedule_settings();
            }
            "videoFill" => {
                if let Some(fill) = value.as_bool() {
                    self.playback.video_fill = fill;
                    if let Some(mpv) = &self.mpv {
                        self.apply_video_layout(mpv)?;
                    }
                    self.ui.video_fill = fill;
                    self.pending_settings.video_fill = Some(fill);
                    self.schedule_settings();
                }
            }
            "subtitleDelay" => {
                if let Some(delay) = value.as_f64()
                    && self.ui.loaded
                    && let Some(mpv) = &self.mpv
                {
                    let delay = delay.clamp(-10., 10.);
                    mpv.set_property("sub-delay", delay)?;
                    self.ui.subtitle_delay = delay;
                }
            }
            "addSubtitlePath" => {
                if let Some(path) = value.as_str().filter(|path| Path::new(path).is_file())
                    && self.ui.loaded
                    && let Some(mpv) = self.mpv.clone()
                {
                    mpv.command("sub-add", &[path, "select"])?;
                    self.subtitle_selected = true;
                    self.refresh_tracks(&mpv);
                }
            }
            "track" => {
                if let Some(track) = value.as_array()
                    && let Some(kind) = track.first().and_then(Value::as_str)
                {
                    self.select_track(kind, track.get(1).and_then(Value::as_i64))?;
                }
            }
            "toggleSpeed" => self.toggle_panel(MediaPanel::Speed),
            "toggleTracks" => self.toggle_panel(MediaPanel::Tracks),
            "openTracks" => {
                if self.ui.panel != Some(MediaPanel::Tracks) {
                    self.toggle_panel(MediaPanel::Tracks);
                }
            }
            "toggleLoop" => self.toggle_panel(MediaPanel::Loop),
            "togglePlaylist" => self.ui.playlist = !self.ui.playlist,
            "closePanels" => {
                self.ui.playlist = false;
                self.ui.panel = None;
            }
            "openSettings" => {
                self.ui
                    .settings
                    .get_or_insert_with(|| self.ui.settings_window.section.id().into());
            }
            "openPlugins" => self.ui.settings = Some("plugins".into()),
            "openPluginDirectory" => {
                let directory = self.plugin_directory();
                std::fs::create_dir_all(&directory)?;
                shell_open(
                    directory
                        .to_str()
                        .ok_or_else(|| anyhow!("Invalid plugin directory"))?,
                )?;
            }
            "closeSettings" => {
                self.ui.settings = None;
                self.ui.recording_shortcut = None;
            }
            "settingsSection" => {
                self.ui.settings = value.as_str().map(str::to_owned);
                self.ui.recording_shortcut = None;
            }
            "toggleMenuItem" | "resetMenu" => {
                if kind == "resetMenu" {
                    self.ui.menu = Default::default();
                    self.set_layout_order(true, Order::default());
                } else if let Some(key) = value.as_str() {
                    self.ui.menu.toggle(key);
                }
                self.preferences
                    .set(super::preferences::MENU, self.ui.menu.save()?);
                self.schedule_settings();
            }
            "toggleNativePlaybackControl" => {
                if let Some(control) = value.as_str().and_then(NativePlaybackControl::from_action) {
                    self.toggle_native_playback_control(control)?;
                }
            }
            "resetPlaybackBar" => {
                self.set_layout_order(false, Order::default());
                self.hidden_native_playback_controls.clear();
                self.plugin_playback_controls.clear();
                self.preferences.set(NATIVE_PLAYBACK_CONTROLS, None);
                self.preferences.set(PLUGIN_PLAYBACK_CONTROLS, None);
                self.schedule_settings();
            }
            "theme" => {
                let id = value.as_str().ok_or_else(|| anyhow!("Missing theme ID"))?;
                let mut choice = self.ui.choice.clone();
                if id == "system" {
                    choice.selected = id.into();
                } else {
                    let theme = self
                        .ui
                        .themes
                        .iter()
                        .find(|t| t.id == id)
                        .ok_or_else(|| anyhow!("Unknown theme"))?;
                    if theme.bundle.theme.kind == openplayer_plugin_sdk::theme::ThemeKind::Icons {
                        choice.icons = Some(id.into());
                    } else {
                        choice.selected = id.into();
                    }
                }
                self.change_theme(choice)?;
            }
            "themeChoice" => self.change_theme(serde_json::from_value(value)?)?,
            "accent" => self.set_accent(value.as_str())?,
            "rememberLayout" => self.set_layout(Layout {
                enabled: value.as_bool().unwrap_or(false),
                ..self.ui.layout.clone()
            }),
            "resetLayout" => self.set_layout(Layout::default()),
            "panelOpacity" => {
                let mut choice = self.ui.choice.clone();
                choice.panel_opacity = value.as_f64().map(|v| v as f32);
                self.change_theme(choice)?;
            }
            "monitorOpacity" => {
                if let Some(opacity) = value.as_f64() {
                    self.set_monitor_opacity(opacity);
                }
            }
            "titlebarOpacity" | "transportOpacity" => {
                if let Some(opacity) = value.as_f64() {
                    let key = if kind == TITLEBAR_OPACITY {
                        TITLEBAR_OPACITY
                    } else {
                        TRANSPORT_OPACITY
                    };
                    self.set_opacity(key, opacity);
                }
            }
            "language" => {
                if let Some(language) = value.as_str().filter(|id| locale::supported(id))
                    && self.ui.language != language
                {
                    self.ui.language = language.into();
                    self.preferences.set(LANGUAGE, Some(language.into()));
                    self.load_local_labels();
                    self.schedule_settings();
                }
            }
            "resetAppearance" => {
                self.change_theme(Default::default())?;
                self.set_accent(None)?;
                self.reset_opacity(true);
                self.reset_opacity(false);
                self.set_monitor_opacity(DEFAULT_MONITOR_OPACITY);
            }
            #[cfg(target_os = "linux")]
            HIGH_PRECISION_COLOR => {
                if let Some(enabled) = value.as_bool()
                    && self.ui.high_precision_color != enabled
                {
                    if let Some(mpv) = &self.mpv {
                        mpv.set_property("sws-fast", !enabled)?;
                    }
                    self.ui.high_precision_color = enabled;
                    self.preferences
                        .set(HIGH_PRECISION_COLOR, enabled.then(|| "true".into()));
                    self.schedule_settings();
                }
            }
            #[cfg(windows)]
            VULKAN_RENDERER => {
                if let Some(enabled) = value.as_bool()
                    && self.ui.vulkan_renderer != enabled
                {
                    self.ui.vulkan_renderer = enabled;
                    self.preferences
                        .set(VULKAN_RENDERER, enabled.then(|| "true".into()));
                    self.schedule_settings();
                }
            }
            #[cfg(windows)]
            VULKAN_VIDEO => {
                if let Some(enabled) = value.as_bool()
                    && self.ui.vulkan_video != enabled
                {
                    if self.playback.hwdec_mode != "software"
                        && let Some(mpv) = &self.mpv
                    {
                        let hwdec = openplayer_backend_mpv::DecodePath::windows(enabled).hwdec();
                        mpv.set_property("hwdec", hwdec)?;
                    }
                    self.ui.vulkan_video = enabled;
                    self.preferences
                        .set(VULKAN_VIDEO, enabled.then(|| "true".into()));
                    self.schedule_settings();
                }
            }
            #[cfg(windows)]
            PLAYBACK_GPU => {
                if let Some(key) = value.as_str().filter(|key| key.len() <= 64) {
                    self.ui.playback_gpu = (!key.is_empty()).then(|| key.to_owned());
                    self.preferences
                        .set(PLAYBACK_GPU, self.ui.playback_gpu.clone());
                    self.schedule_settings();
                }
            }
            "restoreQueue" => {
                if let Some(enabled) = value.as_bool() {
                    self.ui.restore_queue = enabled;
                    self.preferences
                        .set(super::preferences::RESTORE_QUEUE, Some(enabled.to_string()));
                    if !enabled {
                        self.preferences.set(super::preferences::LAST_QUEUE, None);
                    }
                    self.schedule_settings();
                }
            }
            "incognito" | "quietKeyboard" | "timelinePreview" => {
                if let Some(enabled) = value.as_bool() {
                    let key = if kind == "incognito" {
                        self.ui.incognito = enabled;
                        self.private_queue |= enabled && !self.queue.entries().is_empty();
                        if enabled {
                            self.named_queue = None;
                        }
                        // Keep the current playback private until another load.
                        if enabled && self.current.is_some() {
                            self.session.make_private();
                        }
                        INCOGNITO
                    } else if kind == "timelinePreview" {
                        self.ui.timeline_preview = enabled;
                        TIMELINE_PREVIEW
                    } else {
                        self.ui.quiet_keyboard = enabled;
                        QUIET_KEYBOARD
                    };
                    self.preferences.set(key, Some(enabled.to_string()));
                    self.schedule_settings();
                }
            }
            SHOW_FILENAME => {
                if let Some(enabled) = value.as_bool() {
                    self.ui.show_filename = enabled;
                    self.preferences
                        .set(SHOW_FILENAME, Some(enabled.to_string()));
                    self.schedule_settings();
                }
            }
            FILENAME_SIZE => {
                if let Some(n) = value.as_u64().filter(|n| FILENAME_SIZE_RANGE.contains(*n)) {
                    self.ui.filename_size = n as u16;
                    self.preferences.set(FILENAME_SIZE, Some(n.to_string()));
                    self.schedule_settings();
                }
            }
            FILENAME_POSITION => {
                if let Some(position) = value.as_str().and_then(FilenamePosition::parse) {
                    self.ui.filename_position = position;
                    self.preferences
                        .set(FILENAME_POSITION, Some(position.key().into()));
                    self.schedule_settings();
                }
            }
            BROWSER_APPEND => {
                if let Some(enabled) = value.as_bool() {
                    self.ui.browser_append = enabled;
                    self.preferences
                        .set(BROWSER_APPEND, Some(enabled.to_string()));
                    self.schedule_settings();
                }
            }
            WHEEL_SENSITIVITY => {
                if let Some(n) = value.as_u64().filter(|n| WHEEL_RANGE.contains(*n)) {
                    self.ui.wheel_sensitivity = n as u16;
                    self.preferences.set(WHEEL_SENSITIVITY, Some(n.to_string()));
                    self.schedule_settings();
                }
            }
            key if SEEK_KEYS.contains(&key) => {
                let i = SEEK_KEYS.iter().position(|&k| k == key).unwrap();
                let step: SeekStep = serde_json::from_value(value)?;
                if step.valid() {
                    self.ui.seek_steps[i] = step;
                    self.preferences
                        .set(SEEK_KEYS[i], Some(serde_json::to_string(&step)?));
                    self.schedule_settings();
                }
            }
            "controlsIdle" => {
                if let Some(delay) = hide_delay(value.as_u64()) {
                    self.ui.hide_delay = delay;
                    self.preferences.set(HIDE_DELAY, Some(delay.to_string()));
                    self.schedule_settings();
                }
            }
            "assignMouse" => {
                if let Ok((gesture, action)) = serde_json::from_value(value)
                    && self.ui.mouse.set(gesture, action)
                {
                    self.preferences
                        .set(MOUSE, Some(serde_json::to_string(&self.ui.mouse)?));
                    self.ui.recording_shortcut = None;
                    self.schedule_settings();
                }
            }
            "recordShortcut" => self.ui.recording_shortcut = value.as_str().map(str::to_owned),
            "assignShortcut" => {
                if let Some(binding) = value.as_array()
                    && let Some(action) = binding.first().and_then(Value::as_str)
                    && (DEFAULT_CHORDS.iter().any(|(id, _)| *id == action)
                        || action.starts_with("plugin:"))
                {
                    let bindings = Arc::make_mut(&mut self.ui.shortcut_bindings);
                    bindings.remove(action);
                    if let Some(chord) = binding.get(1).and_then(Value::as_str) {
                        bindings.retain(|_, current| current != chord);
                        bindings.insert(action.into(), chord.into());
                    }
                    self.ui.recording_shortcut = None;
                    self.save_shortcuts()?;
                }
            }
            "resetShortcuts" => {
                self.ui.recording_shortcut = None;
                self.ui.mouse = MouseBindings::default();
                self.preferences.set(MOUSE, None);
                self.schedule_settings();
                self.ui.shortcut_bindings = Arc::new(default_chords());
                self.save_shortcuts()?;
            }
            "openNetworkStream" => self.show_stream(),
            "closeNetworkStream" => self.ui.stream = None,
            "submitStream" => self.open_stream(value.as_str().unwrap_or_default())?,
            "clearNetworkHistory" => {
                self.stream_history = Arc::new(
                    self.store()?
                        .clear_network_stream_history()
                        .map_err(anyhow::Error::msg)?,
                );
                self.show_stream();
            }
            "streamHistoryItem" => {
                if let Some(entry) = value
                    .as_u64()
                    .and_then(|index| self.stream_history.get(index as usize))
                {
                    self.open_stream(&entry.url.clone())?;
                }
            }
            "context" => {
                if let (Some(x), Some(y)) = (value["x"].as_f64(), value["y"].as_f64()) {
                    self.context_menu(MenuPosition::Pointer {
                        x: x as f32,
                        y: y as f32,
                    });
                }
            }
            "closeContext" => self.ui.context = None,
            "contextItem" => {
                self.ui.context = None;
                if let Some(action) = value.as_str() {
                    self.action(action, Value::Null)?;
                }
            }
            #[cfg(windows)]
            "storeUpdates"
                if crate::distribution::current() == crate::distribution::Distribution::Store =>
            {
                shell_open("ms-windows-store://downloadsandupdates/")?;
            }
            "externalUrl" => {
                if let Some(url @ (REPOSITORY | RELEASES | CONTRIBUTORS | LICENSE)) = value.as_str()
                {
                    shell_open(url)?;
                }
            }
            "openFileLocation" => {
                if let Some(media) = self.current.as_ref().filter(|media| !media.network) {
                    open_parent_directory(Path::new(&media.source))?;
                }
            }
            "revealBrowserFile" => {
                if let Some(path) = value.as_str() {
                    open_parent_directory(Path::new(path))?;
                }
            }
            "clearError" => self.ui.error = None,
            _ => {}
        }
        Ok(())
    }

    pub(in crate::player) fn dismiss_playback_panels(&mut self, keep_playlist: bool) {
        self.ui.panel = None;
        self.ui.playlist &= keep_playlist;
    }

    fn toggle_panel(&mut self, panel: MediaPanel) {
        self.ui.panel = if self.ui.panel == Some(panel) {
            None
        } else {
            Some(panel)
        };
        if self.ui.panel == Some(MediaPanel::Tracks)
            && self.ui.loaded
            && let Some(mpv) = self.mpv.clone()
        {
            self.refresh_tracks(&mpv);
        }
    }
}

fn open_parent_directory(media: &Path) -> Result<()> {
    if media.is_absolute() && media.parent().is_some() {
        let path = media.to_owned();
        std::thread::Builder::new()
            .name("OpenPlayer reveal".into())
            .spawn(move || {
                if !reveal_item(&path)
                    && let Some(parent) = path.parent().and_then(Path::to_str)
                    && let Err(error) = shell_open(parent)
                {
                    eprintln!("Could not open containing folder: {error}");
                }
            })?;
    }
    Ok(())
}

#[cfg(windows)]
#[path = "reveal_windows.rs"]
mod reveal_windows;
#[cfg(windows)]
use reveal_windows::reveal_item;

#[cfg(target_os = "macos")]
fn reveal_item(media: &Path) -> bool {
    std::process::Command::new("/usr/bin/open")
        .arg("-R")
        .arg(media)
        .status()
        .is_ok_and(|status| status.success())
}

#[cfg(target_os = "linux")]
fn reveal_item(media: &Path) -> bool {
    let Ok(uri) = url::Url::from_file_path(media) else {
        return false;
    };
    std::process::Command::new("gdbus")
        .args([
            "call",
            "--session",
            "--timeout",
            "4",
            "--dest",
            "org.freedesktop.FileManager1",
            "--object-path",
            "/org/freedesktop/FileManager1",
            "--method",
            "org.freedesktop.FileManager1.ShowItems",
        ])
        .arg(format!("[\"{uri}\"]"))
        .arg("''")
        .output()
        .is_ok_and(|out| out.status.success())
}

pub(in crate::player) fn valid_accent(text: &str) -> Option<String> {
    let text = text.trim();
    if let Some(c) = crate::player::theme::picker::exact(text) {
        return Some(crate::player::theme::picker::hex(c, false));
    }
    let value = text.strip_prefix('#').unwrap_or(text);
    (matches!(value.len(), 3 | 6) && value.bytes().all(|digit| digit.is_ascii_hexdigit())).then(
        || {
            let mut hex = String::from("#");
            for digit in value.chars() {
                hex.extend(
                    if value.len() == 3 {
                        [Some(digit), Some(digit)]
                    } else {
                        [Some(digit), None]
                    }
                    .into_iter()
                    .flatten(),
                );
            }
            hex
        },
    )
}

#[cfg(unix)]
pub(super) fn shell_open(target: &str) -> Result<()> {
    let tool = if cfg!(target_os = "macos") {
        "/usr/bin/open"
    } else {
        "xdg-open"
    };
    let mut child = std::process::Command::new(tool).arg(target).spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(windows)]
pub(super) fn shell_open(target: &str) -> Result<()> {
    let text = target.encode_utf16().chain(once(0)).collect::<Vec<u16>>();
    let result = unsafe {
        ShellExecuteW(
            ptr::null_mut(),
            ptr::null(),
            text.as_ptr(),
            ptr::null(),
            ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if result as isize <= 32 {
        bail!("Windows could not open {target}");
    }
    Ok(())
}
