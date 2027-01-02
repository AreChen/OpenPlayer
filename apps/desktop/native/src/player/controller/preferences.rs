#[cfg(windows)]
mod legacy_shortcuts;

use std::{collections::BTreeMap, path::PathBuf};

pub(super) const LAYOUT: &str = "emptyWindowLayout";
pub(super) const APPEARANCE: &str = "nativeThemeChoice";
pub(super) const ACCENT: &str = "accentOverride";
pub(super) const LANGUAGE: &str = "languageMode";
pub(super) const INCOGNITO: &str = "incognitoMode";
#[cfg(windows)]
pub(super) const MEDIA_ACCESS: &str = "windowsMediaAccess";
#[cfg(windows)]
pub(super) const ACCESS_NOTICE: &str = "windowsSandboxNotice";
#[cfg(target_os = "macos")]
pub(super) const MEDIA_ACCESS: &str = "macosMediaAccess";
#[cfg(target_os = "macos")]
pub(super) const ACCESS_NOTICE: &str = "macosSandboxNotice";
// A profile copied from another OS must never carry full-access consent.
#[cfg(target_os = "linux")]
pub(super) const MEDIA_ACCESS: &str = "linuxMediaAccess";
#[cfg(target_os = "linux")]
pub(super) const ACCESS_NOTICE: &str = "linuxSandboxNotice";
pub(super) const MOUSE: &str = "stageMouseBindings";
pub(super) const HIDE_DELAY: &str = "playbackControlsIdleSeconds";
pub(super) const QUIET_KEYBOARD: &str = "quietKeyboardControls";
pub(super) const WHEEL_SENSITIVITY: &str = "wheelSensitivity";
pub(super) const SHOW_FILENAME: &str = "showFilename";
pub(super) const FILENAME_SIZE: &str = "filenameSize";
pub(super) const FILENAME_POSITION: &str = "filenamePosition";
pub(super) const BROWSER_APPEND: &str = "browserAppend";
pub(super) const TIMELINE_PREVIEW: &str = "timelinePreview";
#[cfg(windows)]
pub(super) const PLAYBACK_GPU: &str = "windowsPlaybackGpu";
#[cfg(windows)]
pub(super) const VULKAN_VIDEO: &str = "windowsVulkanVideo";
#[cfg(windows)]
pub(super) const VULKAN_RENDERER: &str = "windowsVulkanRenderer";
#[cfg(target_os = "linux")]
pub(super) const HIGH_PRECISION_COLOR: &str = "highPrecisionColor";
pub(super) const TITLEBAR_OPACITY: &str = "titlebarOpacity";
pub(super) const TRANSPORT_OPACITY: &str = "transportOpacity";
pub(super) const MONITOR_OPACITY: &str = "monitorOpacity";
pub(super) const RESTORE_QUEUE: &str = "restoreQueue";
pub(super) const LAST_QUEUE: &str = "lastLocalQueue";
pub(super) const SHORTCUTS: &str = "nativeShortcutBindings";
pub(super) const FAVORITE_DIRECTORIES: &str = "mediaFavoriteDirectories";
pub(super) const FAVORITE_MEDIA: &str = "mediaFavoriteFiles";
pub(super) const LAST_MEDIA_DIRECTORY: &str = "lastMediaBrowserDirectory";
pub(super) const MEDIA_BROWSER_OPTIONS: &str = "mediaBrowserOptions";
pub(super) const PLUGIN_DATA: &str = "nativePluginPreferences";
pub(super) const PLUGIN_ENABLEMENT: &str = "nativePluginEnablement";
pub(super) const PLUGIN_PLAYBACK_CONTROLS: &str = "nativePluginPlaybackControls";
pub(super) const TOOLBAR_ORDER: &str = "playbackToolbarOrder";
pub(super) const MENU_ORDER: &str = "playerMenuOrder";
pub(super) const SETTINGS_WINDOW: &str = "settingsWindow";
pub(super) const MENU: &str = "playerMenuOverrides";
pub(super) const NATIVE_PLAYBACK_CONTROLS: &str = "hiddenNativePlaybackControls";
pub(super) const EXPORT_QUEUE: &str = "nativeVideoExportQueue";
pub(super) const CAPTURE_OPTIONS: &str = "nativeCaptureOptions";
pub(super) const PICTURE: &str = "nativePicture";
pub(super) const SUBTITLE_STYLE: &str = "nativeSubtitleStyle";
pub(super) const FRAME_GENERATION_RESOLUTION: &str = "nativeFrameGenerationResolution";
pub(super) const NEURAL_RENDERING: &str = "nativeNeuralRendering";
pub(super) const COMPUTE_GPUS: &str = "nativeComputeGpus";
pub(super) const DEFAULT_TITLEBAR_OPACITY: f64 = 0.42;
pub(super) const DEFAULT_TRANSPORT_OPACITY: f64 = 0.70;

const FIT_WINDOW: (&str, &str) = ("fitWindowToVideo", "Ctrl+H");

const MONITOR: (&str, &str) = ("performanceMonitor", "Ctrl+Shift+P");
pub(super) const DEFAULT_CHORDS: [(&str, &str);
    20 + 2 * cfg!(all(windows, target_arch = "x86_64")) as usize] = [
    MONITOR,
    #[cfg(all(windows, target_arch = "x86_64"))]
    ("toggleFrameGeneration", ""),
    #[cfg(all(windows, target_arch = "x86_64"))]
    ("toggleNeuralRendering", ""),
    ("openMedia", "Ctrl+O"),
    ("togglePlayback", "Space"),
    ("restart", "R"),
    ("togglePlaylist", "P"),
    ("toggleShuffle", ""),
    ("seekBackward", "ArrowLeft"),
    ("seekForward", "ArrowRight"),
    ("seekMediumBackward", ""),
    ("seekMediumForward", ""),
    ("seekLongBackward", ""),
    ("seekLongForward", ""),
    ("frameBackward", "D"),
    ("frameForward", "F"),
    ("volumeDown", "ArrowDown"),
    ("volumeUp", "ArrowUp"),
    ("toggleFullscreen", "Enter"),
    FIT_WINDOW,
    ("toggleAlwaysOnTop", "\\"),
    ("openSettings", "Ctrl+,"),
];

pub(super) fn default_chords() -> BTreeMap<String, String> {
    DEFAULT_CHORDS
        .into_iter()
        .filter(|(_, chord)| !chord.is_empty())
        .map(|(action, chord)| (action.to_owned(), chord.to_owned()))
        .collect()
}

fn decode_chords(value: &str) -> BTreeMap<String, String> {
    let Ok(mut stored) = serde_json::from_str::<BTreeMap<String, Option<String>>>(value) else {
        return default_chords();
    };
    for (action, chord) in [FIT_WINDOW, MONITOR] {
        // Older native profiles have no entry for the new action. A saved null is an explicit unbind.
        if !stored.contains_key(action)
            && !stored.values().any(|value| value.as_deref() == Some(chord))
        {
            stored.insert(action.to_owned(), Some(chord.to_owned()));
        }
    }
    stored
        .into_iter()
        .filter_map(|(action, chord)| chord.map(|chord| (action, chord)))
        .collect()
}

pub(super) fn encode_chords(bindings: &BTreeMap<String, String>) -> serde_json::Result<String> {
    let mut stored: BTreeMap<_, _> = bindings
        .iter()
        .map(|(action, chord)| (action.as_str(), Some(chord.as_str())))
        .collect();
    stored.entry(FIT_WINDOW.0).or_insert(None);
    stored.entry(MONITOR.0).or_insert(None);
    serde_json::to_string(&stored)
}

fn smoke_profile() -> Option<std::ffi::OsString> {
    let configured = std::env::var_os("OPENPLAYER_WINDOWS_SMOKE_PROFILE");
    #[cfg(windows)]
    if configured.is_none() {
        // Explorer cannot forward test environment variables. The full path
        // is still checked against this user's data directory at startup.
        let mut args = std::env::args_os().skip(1);
        if args.next()?.to_str()? == "--mcp-launch" {
            let path = PathBuf::from(args.next()?);
            let folder = path.parent()?.file_name()?.to_str()?;
            return openplayer_control::smoke_suffix(folder).map(Into::into);
        }
    }
    configured
}

pub(super) fn storage_directory() -> PathBuf {
    let profile = match smoke_profile() {
        Some(value) => match value.to_str() {
            Some(name)
                if !name.is_empty()
                    && name != "1"
                    && name.bytes().all(|byte| {
                        byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')
                    }) =>
            {
                format!("dev.openplayer.gpui-smoke-{name}")
            }
            _ => "dev.openplayer.gpui-smoke".to_owned(),
        },
        None if cfg!(target_os = "macos") => "dev.openplayer.desktop".to_owned(),
        None => "dev.openplayer.app".to_owned(),
    };
    #[cfg(windows)]
    let data = crate::distribution::package_data().or_else(|| {
        std::env::var_os("APPDATA")
            .or_else(|| std::env::var_os("LOCALAPPDATA"))
            .map(PathBuf::from)
    });
    #[cfg(unix)]
    let data = dirs::data_dir();
    data.unwrap_or_else(std::env::temp_dir)
        .join(profile)
        .join("storage")
}

pub(super) struct Preferences {
    path: PathBuf,
    // Refresh the settings index only on configuration edits, never on playback ticks.
    revision: u64,
    directory_write: Option<std::thread::JoinHandle<Option<String>>>,
    pub(super) pending: BTreeMap<&'static str, Option<String>>,
}

impl Preferences {
    pub(super) fn new(path: PathBuf) -> Self {
        Self {
            path,
            revision: 0,
            directory_write: None,
            pending: BTreeMap::new(),
        }
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    pub(super) fn last_queue(&self) -> anyhow::Result<Option<String>> {
        Ok(openplayer_storage::settings(&self.path, [LAST_QUEUE])?.remove(LAST_QUEUE))
    }

    pub(super) fn read(&self) -> anyhow::Result<BTreeMap<&'static str, String>> {
        openplayer_storage::settings(
            &self.path,
            [
                ACCENT,
                APPEARANCE,
                LAYOUT,
                LANGUAGE,
                INCOGNITO,
                #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
                MEDIA_ACCESS,
                #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
                ACCESS_NOTICE,
                QUIET_KEYBOARD,
                MOUSE,
                HIDE_DELAY,
                WHEEL_SENSITIVITY,
                crate::player::ui_state::SEEK_KEYS[0],
                crate::player::ui_state::SEEK_KEYS[1],
                crate::player::ui_state::SEEK_KEYS[2],
                SHOW_FILENAME,
                FILENAME_POSITION,
                FILENAME_SIZE,
                BROWSER_APPEND,
                TIMELINE_PREVIEW,
                RESTORE_QUEUE,
                #[cfg(windows)]
                PLAYBACK_GPU,
                #[cfg(windows)]
                VULKAN_VIDEO,
                #[cfg(windows)]
                VULKAN_RENDERER,
                #[cfg(target_os = "linux")]
                HIGH_PRECISION_COLOR,
                TITLEBAR_OPACITY,
                TRANSPORT_OPACITY,
                MONITOR_OPACITY,
                SHORTCUTS,
                FAVORITE_DIRECTORIES,
                FAVORITE_MEDIA,
                LAST_MEDIA_DIRECTORY,
                MEDIA_BROWSER_OPTIONS,
                PLUGIN_ENABLEMENT,
                PLUGIN_DATA,
                PLUGIN_PLAYBACK_CONTROLS,
                MENU,
                TOOLBAR_ORDER,
                MENU_ORDER,
                SETTINGS_WINDOW,
                NATIVE_PLAYBACK_CONTROLS,
                EXPORT_QUEUE,
                CAPTURE_OPTIONS,
                PICTURE,
                SUBTITLE_STYLE,
                FRAME_GENERATION_RESOLUTION,
                NEURAL_RENDERING,
                COMPUTE_GPUS,
            ],
        )
    }

    pub(super) fn set(&mut self, key: &'static str, value: Option<String>) {
        if !matches!(
            key,
            SETTINGS_WINDOW
                | EXPORT_QUEUE
                | LAST_MEDIA_DIRECTORY
                | MEDIA_BROWSER_OPTIONS
                | FAVORITE_DIRECTORIES
                | FAVORITE_MEDIA
        ) {
            self.revision = self.revision.wrapping_add(1);
        }
        self.pending.insert(key, value);
    }

    // Publish the six allowlisted keys atomically before changing the UI.
    // Drop superseded queued values only after the transaction succeeds.
    pub(super) fn commit_transfer(
        &mut self,
        mut changes: BTreeMap<&'static str, Option<String>>,
    ) -> anyhow::Result<()> {
        self.finish_directory();
        let keys: Vec<_> = changes.keys().copied().collect();
        openplayer_storage::write_settings(&self.path, &mut changes)?;
        for key in keys {
            self.pending.remove(key);
        }
        self.revision = self.revision.wrapping_add(1);
        Ok(())
    }

    pub(super) fn revision(&self) -> u64 {
        self.revision
    }

    // A failed access change must not sit in the normal write-behind queue
    // and silently take effect on a later settings flush.
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    pub(super) fn commit_access(&mut self, value: Option<String>) -> anyhow::Result<()> {
        self.finish_directory();
        openplayer_storage::write_settings(
            &self.path,
            &mut BTreeMap::from([(MEDIA_ACCESS, value)]),
        )?;
        self.revision = self.revision.wrapping_add(1);
        Ok(())
    }

    pub(super) fn load_shortcuts(&self, stored: Option<&str>) -> BTreeMap<String, String> {
        if let Some(value) = stored {
            return decode_chords(value);
        }
        #[cfg(windows)]
        if crate::distribution::current().direct()
            && smoke_profile().is_none()
            && let Some(path) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
        {
            let source = path.join(r"dev.openplayer.app\EBWebView\Default\Local Storage\leveldb");
            match legacy_shortcuts::read(&source) {
                Ok(Some(bindings)) => match self.store_imported_shortcuts(&bindings) {
                    Ok(effective) => return effective,
                    Err(error) => {
                        eprintln!("OpenPlayer shortcut migration: {error:#}");
                        return bindings;
                    }
                },
                Ok(None) => {}
                Err(error) => eprintln!("OpenPlayer shortcut migration: {error:#}"),
            }
        }
        default_chords()
    }

    pub(super) fn save_shortcuts(
        &mut self,
        bindings: &BTreeMap<String, String>,
    ) -> serde_json::Result<()> {
        self.set(SHORTCUTS, Some(encode_chords(bindings)?));
        Ok(())
    }

    #[cfg(windows)]
    fn store_imported_shortcuts(
        &self,
        bindings: &BTreeMap<String, String>,
    ) -> anyhow::Result<BTreeMap<String, String>> {
        let existing = openplayer_storage::insert_if_missing(
            &self.path,
            SHORTCUTS,
            &encode_chords(bindings)?,
        )?;
        Ok(existing
            .as_deref()
            .map(decode_chords)
            .unwrap_or_else(|| bindings.clone()))
    }

    // One short-lived write at a time. Keep a later selection in pending
    // even if an older write fails. No media paths are added to history.
    pub(super) fn persist_directory(&mut self) {
        if self.pending.len() != 1 || !self.pending.contains_key(LAST_MEDIA_DIRECTORY) {
            return;
        }
        self.finish_directory();
        let Some(Some(directory)) = self.pending.get(LAST_MEDIA_DIRECTORY).cloned() else {
            return;
        };
        let path = self.path.clone();
        if let Ok(task) = std::thread::Builder::new()
            .name("save-directory".into())
            .spawn(move || {
                let mut update = BTreeMap::from([(LAST_MEDIA_DIRECTORY, Some(directory))]);
                if let Err(error) = openplayer_storage::write_settings(&path, &mut update) {
                    eprintln!("OpenPlayer directory preference: {error:#}");
                    return update.remove(LAST_MEDIA_DIRECTORY).flatten();
                }
                None
            })
        {
            self.directory_write = Some(task);
            self.pending.remove(LAST_MEDIA_DIRECTORY);
        }
    }

    pub(super) fn finish_directory(&mut self) {
        if let Some(task) = self.directory_write.take()
            && let Ok(Some(directory)) = task.join()
        {
            self.pending
                .entry(LAST_MEDIA_DIRECTORY)
                .or_insert(Some(directory));
        }
    }

    pub(super) fn flush(&mut self) -> anyhow::Result<()> {
        self.finish_directory();
        openplayer_storage::write_settings(&self.path, &mut self.pending)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_directory_write_preserves_newer_edits_and_retries_errors() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let dir = root.path().join("storage");
        let mut preferences = Preferences::new(dir.join("settings.redb"));
        std::fs::write(&dir, b"blocked")?;
        preferences.set(LAST_MEDIA_DIRECTORY, Some("old".into()));
        preferences.persist_directory();
        preferences.finish_directory();
        assert_eq!(
            preferences.pending[LAST_MEDIA_DIRECTORY].as_deref(),
            Some("old")
        );
        std::fs::remove_file(&dir)?;
        preferences.persist_directory();
        preferences.set(LAST_MEDIA_DIRECTORY, Some("latest".into()));
        preferences.flush()?;
        assert_eq!(preferences.read()?[LAST_MEDIA_DIRECTORY], "latest");
        Ok(())
    }

    #[test]
    fn plugin_shortcuts_round_trip_and_reset_without_changing_native_defaults() {
        let mut bindings = default_chords();
        let id = "plugin:example.inspector:inspect";
        bindings.insert(id.into(), "Ctrl+Shift+I".into());
        assert_eq!(decode_chords(&encode_chords(&bindings).unwrap()), bindings);
        assert!(!default_chords().contains_key(id));
    }

    #[test]
    fn performance_monitor_preserves_shortcut_conflicts_and_explicit_unbinds() {
        assert_eq!(default_chords()[MONITOR.0], MONITOR.1);
        assert_eq!(decode_chords("{}")[MONITOR.0], MONITOR.1);
        let conflict = decode_chords(r#"{"openMedia":"Ctrl+Shift+P"}"#);
        assert!(!conflict.contains_key(MONITOR.0));
        let mut reset = default_chords();
        reset.remove(MONITOR.0);
        assert_eq!(decode_chords(&encode_chords(&reset).unwrap()), reset);
    }

    #[test]
    fn supplies_the_new_fit_shortcut_to_existing_profiles() {
        let chords = decode_chords(r#"{"openMedia":"Ctrl+M"}"#);
        assert_eq!(chords["openMedia"], "Ctrl+M");
        assert_eq!(chords[FIT_WINDOW.0], FIT_WINDOW.1);
        assert_eq!(decode_chords("{}")[FIT_WINDOW.0], FIT_WINDOW.1);
    }

    #[test]
    fn keeps_conflicting_and_explicitly_unbound_fit_shortcuts() {
        let chords = decode_chords(r#"{"openMedia":"Ctrl+H"}"#);
        assert!(!chords.contains_key(FIT_WINDOW.0));
        assert_eq!(chords["openMedia"], FIT_WINDOW.1);

        let mut chords = default_chords();
        chords.remove(FIT_WINDOW.0);
        let saved = encode_chords(&chords).unwrap();
        assert_eq!(decode_chords(&saved), chords);
    }
}
