//! Explicit, portable desktop preferences. No automatic discovery or merging
//! of another channel's database, plugin IDs, paths, grants or playback state.
use super::*;
use crate::player::controller::preferences::encode_chords;
use anyhow::ensure;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs::File,
    io::{Read, Write},
};

const MAX_BYTES: u64 = 16 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(in crate::player) struct Portable {
    open_player_preferences: u8,
    language: String,
    theme: Option<String>,
    accent: Option<String>,
    panel_opacity: Option<f32>,
    monitor_opacity: Option<f64>,
    titlebar_opacity: Option<f64>,
    transport_opacity: Option<f64>,
    shortcuts: BTreeMap<String, Option<String>>,
}

fn portable_actions() -> impl Iterator<Item = &'static str> {
    DEFAULT_CHORDS
        .into_iter()
        .map(|(id, _)| id)
        .filter(|id| !matches!(*id, "toggleFrameGeneration" | "toggleNeuralRendering"))
}

fn builtin(name: &str) -> bool {
    matches!(name, catalog::DARK | catalog::LIGHT | "system")
}

impl Portable {
    pub(in crate::player) fn read(path: &Path) -> Result<Self> {
        let mut bytes = Vec::new();
        ensure!(path.is_file());
        File::open(path)?
            .take(MAX_BYTES + 1)
            .read_to_end(&mut bytes)?;
        ensure!(bytes.len() as u64 <= MAX_BYTES);
        let settings: Self = serde_json::from_slice(&bytes)?;
        settings.validate()?;
        Ok(settings)
    }

    pub(in crate::player) fn write(&self, mut path: PathBuf) -> Result<()> {
        if path.extension().is_none() {
            path.set_extension("json");
        }
        ensure!(
            path.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("json"))
        );
        self.validate()?;
        let bytes = serde_json::to_vec_pretty(self)?;
        ensure!(bytes.len() as u64 <= MAX_BYTES);
        // Never truncate a database or an existing backup chosen by mistake.
        File::create_new(path)?.write_all(&bytes)?;
        Ok(())
    }

    pub(in crate::player) fn language(&self) -> &str {
        &self.language
    }

    fn validate(&self) -> Result<()> {
        ensure!(self.open_player_preferences == 1 && locale::supported(&self.language));
        ensure!(self.theme.as_deref().is_none_or(builtin));
        ensure!(
            self.accent
                .as_deref()
                .is_none_or(|s| valid_accent(s).as_deref() == Some(s))
        );
        for value in [
            self.panel_opacity.map(f64::from),
            self.monitor_opacity,
            self.titlebar_opacity,
            self.transport_opacity,
        ]
        .into_iter()
        .flatten()
        {
            ensure!((0.0..=1.0).contains(&value));
        }
        // Every action is explicit, including unbound keys. Unknown IDs must
        // never turn a settings file into a source of plugin bindings.
        // 4.5.0 exports predate the optional medium and long seek actions.
        ensure!(
            self.shortcuts
                .keys()
                .all(|key| portable_actions().any(|id| key == id))
        );
        let mut assigned = BTreeSet::new();
        for id in portable_actions() {
            if !self.shortcuts.contains_key(id)
                && matches!(
                    id,
                    "seekMediumBackward"
                        | "seekMediumForward"
                        | "seekLongBackward"
                        | "seekLongForward"
                )
            {
                continue;
            }
            if let Some(chord) = self
                .shortcuts
                .get(id)
                .ok_or_else(|| anyhow!("missing setting"))?
            {
                ensure!(
                    !chord.trim().is_empty()
                        && chord.len() <= 64
                        && !chord.chars().any(char::is_control)
                );
                ensure!(assigned.insert(chord));
            }
        }
        Ok(())
    }
}

impl Controller {
    pub(in crate::player) fn portable(&self) -> Portable {
        let ui = &self.ui;
        let selected = &ui.choice.selected;
        Portable {
            open_player_preferences: 1,
            language: ui.language.clone(),
            theme: builtin(selected).then(|| selected.clone()),
            accent: ui.accent_override.clone(),
            panel_opacity: ui.choice.panel_opacity,
            monitor_opacity: Some(ui.monitor_opacity),
            titlebar_opacity: ui.opacity_custom[0].then_some(ui.titlebar_opacity),
            transport_opacity: ui.opacity_custom[1].then_some(ui.transport_opacity),
            shortcuts: portable_actions()
                .map(|id| (id.into(), ui.shortcut_bindings.get(id).cloned()))
                .collect(),
        }
    }

    pub(in crate::player) fn import_portable(&mut self, settings: Portable) -> Result<()> {
        settings.validate()?;
        let mut bindings = (*self.ui.shortcut_bindings).clone();
        bindings.retain(|id, _| !settings.shortcuts.contains_key(id));
        for (id, binding) in settings.shortcuts {
            if let Some(chord) = binding {
                ensure!(
                    !bindings.values().any(|existing| existing == &chord),
                    "Shortcut already assigned"
                );
                bindings.insert(id, chord);
            }
        }
        let mut choice = self.ui.choice.clone();
        if let Some(theme) = settings.theme {
            choice.selected = theme;
        }
        choice.panel_opacity = settings.panel_opacity;
        let monitor = settings
            .monitor_opacity
            .unwrap_or_else(|| initial_monitor_opacity(choice.panel_opacity));
        let title = settings.titlebar_opacity;
        let transport = settings.transport_opacity;
        self.preferences.commit_transfer(BTreeMap::from([
            (LANGUAGE, Some(settings.language.clone())),
            (APPEARANCE, Some(serde_json::to_string(&choice)?)),
            (ACCENT, settings.accent.clone()),
            (TITLEBAR_OPACITY, title.map(|v| v.to_string())),
            (TRANSPORT_OPACITY, transport.map(|v| v.to_string())),
            (MONITOR_OPACITY, Some(monitor.to_string())),
            (SHORTCUTS, Some(encode_chords(&bindings)?)),
        ]))?;
        self.ui.language = settings.language;
        self.ui.choice = choice;
        self.ui.preview_theme = None;
        self.ui.opacity_custom = [title.is_some(), transport.is_some()];
        self.ui.titlebar_opacity = title.unwrap_or(DEFAULT_TITLEBAR_OPACITY);
        self.ui.transport_opacity = transport.unwrap_or(DEFAULT_TRANSPORT_OPACITY);
        self.ui.monitor_opacity = monitor;
        self.ui.accent_override = settings.accent;
        self.ui.shortcut_bindings = Arc::new(bindings);
        self.ui.recording_shortcut = None;
        self.load_local_labels();
        self.refresh_appearance();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::controller::preferences::{
        INCOGNITO, LAST_MEDIA_DIRECTORY, PLUGIN_DATA, Preferences,
    };

    fn fresh(dir: &Path) -> Result<Controller> {
        let mut pref = Preferences::new(dir.join("openplayer-settings.redb"));
        pref.save_shortcuts(&default_chords())?;
        pref.flush()?;
        Ok(Controller::with_storage(dir.into(), vec![]))
    }

    #[test]
    fn live_preferences_follow_native_rows_and_persist_without_exposing_private_controls()
    -> Result<()> {
        use crate::player::settings::control::request;
        use serde_json::json;
        let dir = tempfile::tempdir()?;
        let mut app = fresh(dir.path())?;
        let before = request(&mut app, &json!({})).unwrap();
        assert_eq!(
            request(&mut app, &json!({"key":"showFilename"})).unwrap()["value"],
            true
        );
        assert_eq!(
            request(&mut app, &json!({"key":"filenamePosition"})).unwrap()["value"],
            "aboveTimeline"
        );
        let size = request(&mut app, &json!({"key":"filenameSize"})).unwrap();
        assert_eq!(size["value"], 12);
        assert_eq!(size["default"], 12);
        assert_eq!(
            size["schema"],
            json!({"type":"integer","minimum":10,"maximum":22,"multipleOf":1,"unit":"px"})
        );
        let entries = before["settings"].as_array().unwrap();
        let mut seen = std::collections::HashSet::new();
        for row in entries {
            let key = row["key"].as_str().unwrap();
            assert!(seen.insert(key));
            assert_eq!(&request(&mut app, &json!({"key":key})).unwrap(), row);
            assert_eq!(
                &request(&mut app, &json!({"key":key,"value":row["value"]})).unwrap(),
                row,
                "{key}"
            );
        }
        for key in [
            "incognito",
            "windowsMediaAccess",
            "mediaAccess",
            "ai",
            "control",
            "windowsPlaybackGpu",
            "assignShortcut",
            "pluginData",
            "clearHistory",
        ] {
            assert!(!seen.contains(key));
            assert!(request(&mut app, &json!({"key":key,"value":true})).is_err());
        }
        for args in [
            json!({"value":true}),
            json!({"key":"seekShort","value":{"amount":-1,"unit":"frames"}}),
            json!({"key":"seekLong","value":{"amount":601,"unit":"seconds"}}),
            json!({"key":"seekMedium","value":{"amount":3601,"unit":"frames"}}),
            json!({"key":"seekMedium","value":{"amount":1,"unit":"frames","seconds":4}}),
            json!({"key":"wheelSensitivity","value":24}),
            json!({"key":"wheelSensitivity","value":201}),
            json!({"key":"wheelSensitivity","value":100.5}),
            json!({"key":"queueProperties","value":true}),
            json!({"key":"browserAppend","value":1}),
            json!({"key":"showFilename","value":1}),
            json!({"key":"filenamePosition","value":"other"}),
            json!({"key":"filenameSize","value":9}),
            json!({"key":"filenameSize","value":23}),
            json!({"key":"filenameSize","value":14.5}),
            json!({"key":"mouse.wheel","value":"menu"}),
            json!({"key":"shortcut.seekMediumForward","value":"ArrowRight"}),
            json!({"key":"shortcut.seekLongBackward","value":"extra+meta"}),
            json!({"key":"monitorOpacity","value":2.0}),
        ] {
            assert!(request(&mut app, &args).is_err(), "{args}");
        }
        assert_eq!(request(&mut app, &json!({})).unwrap(), before);
        let changes = [
            ("seekShort", json!({"amount":7,"unit":"seconds"})),
            ("seekMedium", json!({"amount":12,"unit":"frames"})),
            ("seekLong", json!({"amount":3600,"unit":"frames"})),
            ("shortcut.seekMediumForward", json!("Ctrl+ArrowRight")),
            ("mouse.wheel", json!("seek")),
            ("wheelSensitivity", json!(101)),
            ("timelinePreview", json!(false)),
            ("monitorOpacity", json!(0.66)),
            ("controlsIdle", json!(5)),
            ("browserAppend", json!(true)),
            ("filenamePosition", json!("inBar")),
            ("showFilename", json!(false)),
            ("filenameSize", json!(17)),
            ("restoreQueue", json!(true)),
        ];
        for (key, value) in &changes {
            assert_eq!(
                request(&mut app, &json!({"key":key,"value":value})).unwrap()["value"],
                *value,
                "{key}"
            );
        }
        assert_eq!(app.ui.seek_steps[1].seconds, 30);
        drop(app);
        let mut app = Controller::with_storage(dir.path().into(), vec![]);
        for (key, value) in changes {
            assert_eq!(
                request(&mut app, &json!({"key":key})).unwrap()["value"],
                value,
                "{key}"
            );
        }
        app.action("incognito", json!(true))?;
        assert!(request(&mut app, &json!({})).is_err());
        assert!(request(&mut app, &json!({"key":"restoreQueue","value":false})).is_err());
        Ok(())
    }

    #[test]
    fn independent_seek_steps_survive_restart_and_legacy_key_import() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut app = fresh(dir.path())?;
        assert_eq!(app.ui.seek_steps, DEFAULT_SEEKS);
        assert_eq!(app.ui.shortcut_bindings["seekForward"], "ArrowRight");
        assert!(!app.ui.shortcut_bindings.contains_key("seekMediumBackward"));
        let mut legacy = app.portable();
        legacy
            .shortcuts
            .retain(|k, _| !k.starts_with("seekMedium") && !k.starts_with("seekLong"));
        app.import_portable(legacy)?;
        let mut edited = app.portable();
        edited
            .shortcuts
            .insert("seekMediumForward".into(), Some("Ctrl+ArrowRight".into()));
        app.import_portable(edited)?;
        app.dispatch(
            "seekMedium",
            serde_json::json!({"seconds":18,"frames":12,"by_frames":true}),
        );
        app.dispatch(
            "seekLong",
            serde_json::json!({"seconds":105,"frames":1,"by_frames":false}),
        );
        app.dispatch(
            "seekShort",
            serde_json::json!({"seconds":0,"frames":1,"by_frames":false}),
        );
        app.dispatch("wheelSensitivity", serde_json::json!(125));
        drop(app);
        let mut app = Controller::with_storage(dir.path().into(), vec![]);
        let ui = &mut app.ui;
        assert_eq!(ui.shortcut_bindings["seekMediumForward"], "Ctrl+ArrowRight");
        assert_eq!(ui.wheel_sensitivity, 125);
        assert_eq!(ui.seek_step(0), 5.);
        assert_eq!(ui.seek_step(1), 18.);
        ui.fps = Some(24.);
        assert_eq!(ui.seek_step(1), 0.5);
        assert_eq!(ui.seek_step(2), 105.);
        ui.audio_only = true;
        assert_eq!(ui.seek_step(1), 18.);
        Ok(())
    }

    #[test]
    fn monitor_opacity_is_independent_after_upgrade_reset_and_import() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut app = fresh(dir.path())?;
        assert_eq!(app.ui.monitor_opacity, DEFAULT_MONITOR_OPACITY);
        let mut legacy = app.ui.choice.clone();
        legacy.panel_opacity = Some(0.625);
        app.preferences
            .set(APPEARANCE, Some(serde_json::to_string(&legacy)?));
        app.preferences.set(TRANSPORT_OPACITY, Some("0.05".into()));
        app.preferences.flush()?;
        drop(app);
        let mut app = Controller::with_storage(dir.path().into(), vec![]);
        assert_eq!(app.ui.monitor_opacity, 0.625);
        app.action("panelOpacity", Value::from(0.5))?;
        app.action("transportOpacity", Value::from(0.0))?;
        app.preferences.flush()?;
        drop(app);
        let mut app = Controller::with_storage(dir.path().into(), vec![]);
        assert_eq!(app.ui.monitor_opacity, 0.625);
        app.action("monitorOpacity", Value::from(0.91))?;
        assert_eq!(app.ui.monitor_opacity, 0.91);
        assert_eq!(app.ui.choice.panel_opacity, Some(0.5));
        assert_eq!(app.ui.transport_opacity, 0.);
        let mut old = serde_json::to_value(app.portable())?;
        old.as_object_mut().unwrap().remove("monitorOpacity");
        app.import_portable(serde_json::from_value(old)?)?;
        assert_eq!(app.ui.monitor_opacity, 0.5);
        app.action("resetAppearance", Value::Null)?;
        assert_eq!(app.ui.monitor_opacity, DEFAULT_MONITOR_OPACITY);
        Ok(())
    }

    #[test]
    fn portable_transfer_preserves_unrelated_data_across_restarts() -> Result<()> {
        let a = tempfile::tempdir()?;
        let b = tempfile::tempdir()?;
        let mut source = fresh(a.path())?;
        source.ui.language = "zh-Hant".into();
        source.ui.incognito = true;
        source.ui.choice.selected = catalog::LIGHT.into();
        source.ui.choice.icons = Some("private.icon.theme".into());
        source.ui.choice.panel_opacity = Some(0.65);
        source.ui.monitor_opacity = 0.92;
        source.ui.titlebar_opacity = 0.3;
        source.ui.opacity_custom[0] = true;
        let bindings = Arc::make_mut(&mut source.ui.shortcut_bindings);
        bindings.insert("private.plugin.action".into(), "Ctrl+K".into());
        bindings.remove("openMedia");
        bindings.insert("togglePlayback".into(), "Shift+Space".into());
        let file = a.path().join("share.json");
        let backup = source.portable();
        backup.write(file.clone())?;
        assert!(backup.write(file.clone()).is_err());
        assert!(backup.write(a.path().join("wrong.redb")).is_err());
        let json = std::fs::read_to_string(&file)?;
        for token in [
            "private.",
            "Ctrl+K",
            "incognito",
            "plugin",
            "access",
            "history",
        ] {
            assert!(!json.contains(token), "{token}");
        }
        let mut target = fresh(b.path())?;
        let key = "my.plugin";
        Arc::make_mut(&mut target.ui.shortcut_bindings).insert(key.into(), "Ctrl+Q".into());
        target.preferences.set(LANGUAGE, Some("ja-JP".into()));
        target.preferences.set(INCOGNITO, Some("true".into()));
        target.preferences.set(PLUGIN_DATA, Some("{}".into()));
        target
            .preferences
            .set(LAST_MEDIA_DIRECTORY, Some("kept".into()));
        let parsed = Portable::read(&file)?;
        assert_ne!(target.ui.language, "zh-Hant");
        target.import_portable(parsed)?;
        assert_eq!(target.ui.language, "zh-Hant");
        target.preferences.flush()?;
        drop(target);
        let loaded = Controller::with_storage(b.path().into(), vec![]);
        assert_eq!(loaded.ui.language, "zh-Hant");
        assert_eq!(loaded.ui.choice.selected, catalog::LIGHT);
        assert_eq!(loaded.ui.choice.panel_opacity, Some(0.65));
        assert_eq!(loaded.ui.monitor_opacity, 0.92);
        assert_eq!(loaded.ui.titlebar_opacity, 0.3);
        assert!(loaded.ui.incognito);
        assert!(!loaded.ui.shortcut_bindings.contains_key("openMedia"));
        assert_eq!(loaded.ui.shortcut_bindings["togglePlayback"], "Shift+Space");
        assert_eq!(loaded.ui.shortcut_bindings[key], "Ctrl+Q");
        let stored = loaded.preferences.read()?;
        assert_eq!(stored[LAST_MEDIA_DIRECTORY], "kept");
        assert_eq!(stored[PLUGIN_DATA], "{}");
        Ok(())
    }

    #[test]
    fn portable_rejects_untrusted_settings_or_conflicts_before_changes() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut app = fresh(dir.path())?;
        let rev = app.preferences.revision();
        let mut transfer = app.portable();
        transfer.language = "fr-FR".into();
        let value = serde_json::to_value(&transfer)?;
        let path = dir.path().join("input.json");
        for (key, bad) in [
            ("mediaAccess", serde_json::json!("full")),
            ("theme", serde_json::json!("../../outside")),
            ("titlebarOpacity", serde_json::json!(1.1)),
            ("monitorOpacity", serde_json::json!(-0.1)),
            ("language", serde_json::json!("bad")),
            ("openPlayerPreferences", serde_json::json!(2)),
            ("shortcuts", serde_json::json!({"openMedia":"Z"})),
        ] {
            let mut json = value.clone();
            json[key] = bad;
            std::fs::write(&path, serde_json::to_vec(&json)?)?;
            assert!(Portable::read(&path).is_err(), "{key}");
        }
        std::fs::write(&path, vec![b' '; MAX_BYTES as usize + 1])?;
        assert!(Portable::read(&path).is_err());
        transfer
            .shortcuts
            .insert("openMedia".into(), Some("Alt+U".into()));
        Arc::make_mut(&mut app.ui.shortcut_bindings).insert("local.plugin".into(), "Alt+U".into());
        let before = app.preferences.read()?;
        assert!(app.import_portable(transfer).is_err());
        assert_eq!(app.preferences.read()?, before);
        assert_eq!(app.preferences.revision(), rev);
        assert_eq!(app.ui.shortcut_bindings["local.plugin"], "Alt+U");
        Ok(())
    }
}
