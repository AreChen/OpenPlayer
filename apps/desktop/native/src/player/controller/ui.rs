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

use super::{
    Controller,
    preferences::{
        ACCENT, DEFAULT_CHORDS, DEFAULT_TITLEBAR_OPACITY, DEFAULT_TRANSPORT_OPACITY,
        FAVORITE_DIRECTORIES, FAVORITE_MEDIA, HIDE_DELAY, INCOGNITO, LANGUAGE,
        LAST_MEDIA_DIRECTORY, MEDIA_BROWSER_OPTIONS, MOUSE, NATIVE_PLAYBACK_CONTROLS,
        PLUGIN_PLAYBACK_CONTROLS, QUIET_KEYBOARD, SHORTCUTS, TIMELINE_PREVIEW, TITLEBAR_OPACITY,
        TRANSPORT_OPACITY, WINDOW_BOUNDS, WINDOW_LAUNCH, default_chords,
    },
};
use crate::player::{
    interaction::{MouseBindings, hide_delay},
    locale,
    toolbar::{NativePlaybackControl, PlaybackToolbarLayout},
    ui_state::{
        ContextMenu, LabeledId, LoopMode, MediaPanel, MenuItem, MenuPosition, NamedItem, Shortcut,
        Speed, StreamDialog, Theme, Version,
    },
    window_memory::{SavedWindow, WindowLaunch},
};

const REPOSITORY: &str = "https://github.com/AreChen/OpenPlayer";
const RELEASES: &str = "https://github.com/AreChen/OpenPlayer/releases";
const CONTRIBUTORS: &str = "https://github.com/AreChen/OpenPlayer/graphs/contributors";
const LICENSE: &str = "https://github.com/AreChen/OpenPlayer/blob/main/LICENSE";
const DEFAULT_THEME: &str = "studio-dark";

impl Controller {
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
        self.ui.titlebar_opacity = opacity(TITLEBAR_OPACITY, DEFAULT_TITLEBAR_OPACITY);
        self.ui.transport_opacity = opacity(TRANSPORT_OPACITY, DEFAULT_TRANSPORT_OPACITY);
        self.ui.language = stored
            .get(LANGUAGE)
            .cloned()
            .unwrap_or_else(|| "system".into());
        self.ui.incognito = stored.get(INCOGNITO).is_some_and(|value| value == "true");
        self.ui.mouse = MouseBindings::load(stored.get(MOUSE));
        self.ui.hide_delay =
            hide_delay(stored.get(HIDE_DELAY).and_then(|s| s.parse().ok())).unwrap_or(3);
        self.ui.quiet_keyboard = stored
            .get(QUIET_KEYBOARD)
            .is_some_and(|value| value == "true");
        self.ui.window_launch = stored
            .get(WINDOW_LAUNCH)
            .and_then(|value| WindowLaunch::parse(value))
            .unwrap_or_default();
        self.saved_window = stored
            .get(WINDOW_BOUNDS)
            .and_then(|value| SavedWindow::parse(value));
        self.ui.timeline_preview = stored
            .get(TIMELINE_PREVIEW)
            .is_none_or(|value| value != "false");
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
        self.favorite_media = favorites(FAVORITE_MEDIA);
        self.favorite_media
            .retain(|path| crate::media_paths::is_supported_media_path(path));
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
        self.ui.theme_id = Some(DEFAULT_THEME.into());
        self.ui.themes = Arc::new([Theme {
            id: DEFAULT_THEME.into(),
            name: "Studio Dark".into(),
            accent: "#caa05d".into(),
        }]);
        self.refresh_appearance();
    }

    pub(super) fn load_local_labels(&mut self) {
        let language = self.ui.language.as_str();
        self.ui.labels = locale::labels(language);
        self.ui.loops = ["off", "one", "all"]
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

    fn refresh_appearance(&mut self) {
        self.ui.appearance = self.ui.accent_override.as_ref().map(|accent| {
            [("--accent".to_string(), accent.clone())]
                .into_iter()
                .collect()
        });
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

    /// Records the main window's bounds; true when a save was scheduled.
    pub(in crate::player) fn remember_window(&mut self, saved: SavedWindow) -> bool {
        if self.ui.window_launch == WindowLaunch::Default || self.saved_window == Some(saved) {
            return false;
        }
        self.saved_window = Some(saved);
        self.preferences.set(WINDOW_BOUNDS, Some(saved.to_json()));
        self.schedule_settings();
        true
    }

    fn set_opacity(&mut self, key: &'static str, opacity: f64) {
        let opacity = opacity.clamp(0., 1.);
        if key == TITLEBAR_OPACITY {
            self.ui.titlebar_opacity = opacity;
        } else {
            self.ui.transport_opacity = opacity;
        }
        self.preferences.set(key, Some(opacity.to_string()));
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
                })
                .collect(),
        });
    }

    fn context_menu(&mut self, position: MenuPosition) {
        struct Row<'a> {
            action: &'a str,
            label: &'a str,
            icon: &'a str,
            shortcut: Option<&'a str>,
            enabled: bool,
        }

        let loaded = self.ui.loaded;
        let fit_window = self.ui.video_aspect_ratio.map(|_| Row {
            action: "fitWindowToVideo",
            label: "fitWindowToVideo",
            icon: "restore",
            shortcut: Some("fitWindowToVideo"),
            enabled: true,
        });
        let mut items = Vec::with_capacity(18);
        let groups = [
            vec![
                Row {
                    action: "openMedia",
                    label: "openMedia",
                    icon: "folder",
                    shortcut: Some("openMedia"),
                    enabled: true,
                },
                Row {
                    action: "appendFiles",
                    label: "appendFiles",
                    icon: "folderAdd",
                    shortcut: None,
                    enabled: true,
                },
                Row {
                    action: "appendFolder",
                    label: "appendFolder",
                    icon: "folderAdd",
                    shortcut: None,
                    enabled: true,
                },
                Row {
                    action: "openNetworkStream",
                    label: "openNetworkStream",
                    icon: "stream",
                    shortcut: None,
                    enabled: true,
                },
            ],
            vec![
                Row {
                    action: "togglePlayback",
                    label: if self.ui.playing { "pause" } else { "play" },
                    icon: if self.ui.playing { "pause" } else { "play" },
                    shortcut: Some("togglePlayback"),
                    enabled: true,
                },
                Row {
                    action: "stopPlayback",
                    label: "stop",
                    icon: "stop",
                    shortcut: None,
                    enabled: loaded,
                },
                Row {
                    action: "restartPlayback",
                    label: "restart",
                    icon: "restart",
                    shortcut: Some("restart"),
                    enabled: loaded,
                },
                Row {
                    action: "toggleTracks",
                    label: "tracksSubtitles",
                    icon: "mediaTracks",
                    shortcut: None,
                    enabled: true,
                },
                Row {
                    action: "togglePlaylist",
                    label: "playlist",
                    icon: "list",
                    shortcut: Some("togglePlaylist"),
                    enabled: true,
                },
                Row {
                    action: "openFileLocation",
                    label: "openFileLocation",
                    icon: "folder",
                    shortcut: None,
                    enabled: self.current.as_ref().is_some_and(|media| !media.network),
                },
                Row {
                    action: "mediaProperties",
                    label: "mediaProperties",
                    icon: "info",
                    shortcut: None,
                    enabled: loaded,
                },
            ]
            .into_iter()
            .chain(fit_window)
            .collect(),
            vec![
                Row {
                    action: "toggleFullscreen",
                    label: "fullscreen",
                    icon: "fullscreen",
                    shortcut: Some("toggleFullscreen"),
                    enabled: true,
                },
                Row {
                    action: "toggleAlwaysOnTop",
                    label: "alwaysOnTop",
                    icon: "pin",
                    shortcut: Some("toggleAlwaysOnTop"),
                    enabled: !cfg!(target_os = "linux")
                        || std::env::var_os("WAYLAND_DISPLAY").is_none(),
                },
                Row {
                    action: "openPlugins",
                    label: "plugins",
                    icon: "plugin",
                    shortcut: None,
                    enabled: true,
                },
                Row {
                    action: "openSettings",
                    label: "settings",
                    icon: "settings",
                    shortcut: Some("openSettings"),
                    enabled: true,
                },
                Row {
                    action: "closeWindow",
                    label: "closeWindow",
                    icon: "close",
                    shortcut: None,
                    enabled: true,
                },
            ],
        ];
        for (index, group) in groups.into_iter().enumerate() {
            if index != 0 {
                items.push(MenuItem {
                    id: format!("divider-{index}"),
                    label: None,
                    icon: None,
                    shortcut: None,
                    disabled: false,
                    divider: true,
                });
            }
            items.extend(group.into_iter().map(|row| {
                MenuItem {
                    id: row.action.into(),
                    label: Some(
                        locale::label(&self.ui.language, &format!("contextMenu.{}", row.label))
                            .into(),
                    ),
                    icon: Some(row.icon.into()),
                    shortcut: row
                        .shortcut
                        .and_then(|action| self.ui.shortcut_bindings.get(action).cloned()),
                    disabled: !row.enabled,
                    divider: false,
                }
            }));
        }
        self.ui.context = Some(ContextMenu { position, items });
    }

    pub(in crate::player) fn native_playback_control_visible(
        &self,
        control: NativePlaybackControl,
    ) -> bool {
        !self.hidden_native_playback_controls.contains(&control)
    }

    pub(in crate::player) fn playback_toolbar_layout(
        &self,
        width: Pixels,
        plugin_count: usize,
    ) -> PlaybackToolbarLayout {
        PlaybackToolbarLayout::new(width, &self.hidden_native_playback_controls, plugin_count)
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
                let software = self.playback.hwdec_mode == "software";
                if let Some(mpv) = &self.mpv {
                    mpv.set_property(
                        "hwdec",
                        if software {
                            openplayer_backend_mpv::AUTO_HWDEC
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
            "loop" => {
                if let Some(mode @ ("off" | "one" | "all")) = value.as_str() {
                    self.playback.loop_mode = mode.into();
                    self.ui.loop_mode = mode.into();
                    self.pending_settings.loop_mode = Some(self.playback.loop_mode.clone());
                    self.refresh_queue();
                    self.schedule_settings();
                }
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
            "openSettings" => self.ui.settings = Some("appearance".into()),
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
            "toggleNativePlaybackControl" => {
                if let Some(control) = value.as_str().and_then(NativePlaybackControl::from_action) {
                    self.toggle_native_playback_control(control)?;
                }
            }
            "resetPlaybackBar" => {
                self.hidden_native_playback_controls.clear();
                self.plugin_playback_controls.clear();
                self.preferences.set(NATIVE_PLAYBACK_CONTROLS, None);
                self.preferences.set(PLUGIN_PLAYBACK_CONTROLS, None);
                self.schedule_settings();
            }
            "theme" => self.refresh_appearance(),
            "accent" => self.set_accent(value.as_str())?,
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
                self.set_accent(None)?;
                self.set_opacity(TITLEBAR_OPACITY, DEFAULT_TITLEBAR_OPACITY);
                self.set_opacity(TRANSPORT_OPACITY, DEFAULT_TRANSPORT_OPACITY);
            }
            "incognito" | "quietKeyboard" | "timelinePreview" => {
                if let Some(enabled) = value.as_bool() {
                    let key = if kind == "incognito" {
                        self.ui.incognito = enabled;
                        self.private_queue |= enabled && !self.queue.entries().is_empty();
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
            "windowLaunch" => {
                if let Some(mode) = value.as_str().and_then(WindowLaunch::parse) {
                    self.ui.window_launch = mode;
                    let stored = (mode != WindowLaunch::Default).then(|| mode.id().to_owned());
                    self.preferences.set(WINDOW_LAUNCH, stored);
                    if mode == WindowLaunch::Default {
                        self.saved_window = None;
                        self.preferences.set(WINDOW_BOUNDS, None);
                    }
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
fn reveal_item(media: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::{
        System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize},
        UI::Shell::{SHOpenFolderAndSelectItems, SHParseDisplayName},
    };
    let name: Vec<_> = media.as_os_str().encode_wide().chain(once(0)).collect();
    let mut item = ptr::null_mut();
    // A zero child count selects the absolute item itself in its parent.
    // Keep the Shell call and PIDL lifetime inside this worker's COM apartment.
    unsafe {
        if CoInitializeEx(ptr::null(), COINIT_APARTMENTTHREADED as u32) < 0 {
            return false;
        }
        let parsed = SHParseDisplayName(
            name.as_ptr(),
            ptr::null_mut(),
            &mut item,
            0,
            ptr::null_mut(),
        );
        let selected = parsed >= 0
            && !item.is_null()
            && SHOpenFolderAndSelectItems(item, 0, ptr::null(), 0) >= 0;
        CoTaskMemFree(item.cast());
        CoUninitialize();
        selected
    }
}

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
