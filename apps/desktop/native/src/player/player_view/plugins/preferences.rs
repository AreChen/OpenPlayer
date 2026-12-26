//! Settings can inspect installed manifests without opening a guest or a caption service.
use super::{PlayerView, forms, studio};
use crate::player::{locale, subtitle_style::SubtitleStyle};
use gpui::Context;
use openplayer_plugin_sdk::{
    Binding, Permission, PluginManifest, Runtime, Setting, SettingWidget, SettingsSection,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};

#[derive(Clone)]
pub(in crate::player) struct PluginPreference {
    pub owner: String,
    pub name: String,
    pub glyph: gpui::SharedString,
    pub field: Setting,
    pub value: String,
    pub section: Option<SettingsSection>,
    pub presentation: Option<openplayer_plugin_sdk::SettingUi>,
}

impl PluginPreference {
    pub fn modified(&self) -> bool {
        !equivalent(&self.field.widget, &self.value, &self.field.default)
    }
}

fn equivalent(widget: &SettingWidget, a: &str, b: &str) -> bool {
    match widget {
        SettingWidget::Decimal { .. } => {
            matches!((a.parse::<f64>(), b.parse::<f64>()), (Ok(x), Ok(y)) if x == y)
        }
        SettingWidget::Color { .. } => a.eq_ignore_ascii_case(b),
        _ => a == b,
    }
}

fn allowed(manifest: &PluginManifest, field: &Setting, value: &str) -> bool {
    let has = |permission| manifest.permissions.contains(&permission);
    let service = manifest.runtime == Some(Runtime::Service);
    field.accepts(value)
        && match field.binding {
            Binding::Preference => {
                has(Permission::Storage) && (service || has(Permission::NativeView))
            }
            Binding::SubtitleStyle => field.id != "assOverride" && has(Permission::SubtitleStyle),
            Binding::Presentation => service && has(Permission::SubtitleWrite),
            Binding::Suggestions => {
                service
                    && has(Permission::SubtitleWrite)
                    && (field.id != "mode" || value != "speech" || has(Permission::AudioRead))
            }
        }
}

fn service_value(field: &Setting, cfg: &studio::Options, running: bool) -> Option<String> {
    // Changing the source of a running service would require restarting its workers.
    match (field.binding, field.id.as_str()) {
        (Binding::Presentation, _) => Some(cfg.alternate.to_string()),
        (Binding::Suggestions, "dual") => {
            Some(if cfg.bilingual { "both" } else { "translated" }.into())
        }
        (Binding::Suggestions, "mode") if !running => {
            Some(if cfg.speech { "speech" } else { "track" }.into())
        }
        (Binding::Suggestions, "source") if !running => Some(cfg.language.clone()),
        (Binding::Suggestions, "target") if !running => Some(cfg.target.clone()),
        _ => None,
    }
}

fn visible_fields<'a>(
    manifest: &'a PluginManifest,
    saved: &BTreeMap<String, String>,
    style: &Value,
    service: Option<&studio::Options>,
    running: bool,
) -> Vec<(&'a Setting, String)> {
    // The SDK restricts "when" to an earlier toggle with the same binding. Do
    // not let a saved value on a hidden toggle enable one of its descendants.
    let mut enabled = HashSet::new();
    manifest
        .settings
        .iter()
        .filter_map(|field| {
            if let Some(parent) = &field.when
                && !enabled.contains(&(field.binding, parent.as_str()))
            {
                return None;
            }
            let value = match field.binding {
                Binding::Preference => saved
                    .get(&field.id)
                    .filter(|v| field.accepts(v))
                    .unwrap_or(&field.default)
                    .clone(),
                Binding::SubtitleStyle => forms::scalar(style.get(&field.id)?),
                Binding::Presentation | Binding::Suggestions => {
                    service_value(field, service?, running)?
                }
            };
            // Custom languages and values outside a newer manifest's schema cannot
            // be restored safely by its choice buttons. Leave them in their editor.
            if !allowed(manifest, field, &value) {
                return None;
            }
            if matches!(field.widget, SettingWidget::Toggle) && value == "true" {
                enabled.insert((field.binding, field.id.as_str()));
            }
            Some((field, value))
        })
        .collect()
}

// Mutate just the selected in-memory option. In particular, never serialize a
// live studio config, which may hold a temporary connection.
fn apply_option(
    config: &mut studio::Options,
    field: &Setting,
    value: &str,
) -> Option<(&'static str, Value)> {
    Some(match (field.binding, field.id.as_str()) {
        (Binding::Presentation, _) => {
            config.alternate = value == "true";
            ("alternate", config.alternate.into())
        }
        (Binding::Suggestions, "dual") => {
            config.bilingual = value == "both";
            ("bilingual", config.bilingual.into())
        }
        (Binding::Suggestions, "mode") => {
            config.source_chosen = true;
            config.speech = value == "speech";
            ("speech", config.speech.into())
        }
        (Binding::Suggestions, "source") => {
            config.language = value.into();
            ("language", value.into())
        }
        (Binding::Suggestions, "target") => {
            config.target = value.into();
            ("target", value.into())
        }
        _ => return None,
    })
}

fn service_data(
    manifest: &PluginManifest,
    stored: Option<&str>,
    field: &Setting,
    value: &str,
) -> Option<String> {
    let (mut config, mut data) = if let Some(text) = stored {
        // A malformed profile must never be replaced with a partial one.
        (
            serde_json::from_str::<studio::Options>(text).ok()?,
            serde_json::from_str::<Value>(text).ok()?,
        )
    } else {
        // Once a profile exists, missing keys fall back to the host defaults.
        // Preserve the manifest's defaults on the first write.
        let config = studio::options_for(Some(manifest), None);
        let data = json!({
            "speech": config.speech, "language": config.language, "target": config.target,
            "bilingual": config.bilingual, "alternate": config.alternate
        });
        (config, data)
    };
    let data = data.as_object_mut()?;
    let (key, new_value) = apply_option(&mut config, field, value)?;
    if key == "alternate" {
        data.remove("spacePunctuation");
    } else if key == "speech" {
        data.insert("sourceChosen".into(), true.into());
    }
    data.insert(key.into(), new_value);
    serde_json::to_string(data).ok()
}

impl PlayerView {
    fn declared_fields<'a>(&self, manifest: &'a PluginManifest) -> Vec<(&'a Setting, String)> {
        let has = |binding| manifest.settings.iter().any(|f| f.binding == binding);
        let saved = if has(Binding::Preference) {
            forms::stored(&self.controller, &manifest.id)
        } else {
            BTreeMap::new()
        };
        let style = if has(Binding::SubtitleStyle) {
            serde_json::to_value(self.controller.subtitle_style()).unwrap_or_default()
        } else {
            Value::Null
        };
        let studio = &self.plugins.studio;
        let inactive;
        let active = studio.id == manifest.id;
        let config = if active {
            Some(&studio.config)
        } else if has(Binding::Presentation) || has(Binding::Suggestions) {
            let stored = self
                .controller
                .plugin_preference(&format!("service:{}", manifest.id));
            inactive = studio::options_for(Some(manifest), stored.as_deref());
            Some(&inactive)
        } else {
            None
        };
        visible_fields(manifest, &saved, &style, config, active && studio.running())
    }

    pub(in crate::player) fn installed_manifests(&self) -> impl Iterator<Item = &PluginManifest> {
        self.plugins
            .registry
            .iter()
            .flat_map(|registry| registry.plugins())
    }

    pub(in crate::player) fn plugin_preferences(&self) -> Vec<PluginPreference> {
        let Some(registry) = &self.plugins.registry else {
            return Vec::new();
        };
        let language = locale::resolve_language(&self.ui.language);
        let mut rows = Vec::new();
        for manifest in registry.plugins() {
            if manifest.settings.is_empty() || !self.is_plugin_enabled(registry, &manifest.id) {
                continue;
            }
            for (field, value) in self.declared_fields(manifest) {
                rows.push(PluginPreference {
                    owner: manifest.id.clone(),
                    name: manifest.name.for_locale(language).to_owned(),
                    glyph: super::playback_controls::playback_icon(manifest),
                    presentation: manifest
                        .settings_ui
                        .as_ref()
                        .and_then(|s| s.field(&field.id))
                        .cloned(),
                    field: field.clone(),
                    value,
                    section: manifest
                        .settings_ui
                        .as_ref()
                        .filter(|_| field.binding == Binding::Preference)
                        .and_then(|ui| ui.section),
                });
            }
        }
        rows
    }

    pub(in crate::player) fn set_plugin_field(
        &mut self,
        owner: &str,
        id: &str,
        value: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        // Undo and delayed clicks must obey the current approval, visibility,
        // schema and service state, even after a package rescan.
        let Some(registry) = self.plugins.registry.clone() else {
            return false;
        };
        if self.plugins.busy || !self.is_plugin_enabled(&registry, owner) {
            return false;
        }
        let Some(manifest) = registry.plugin(owner) else {
            return false;
        };
        let Some((field, _)) = self
            .declared_fields(manifest)
            .into_iter()
            .find(|(field, _)| field.id == id && allowed(manifest, field, value))
        else {
            return false;
        };
        let (key, data) = match field.binding {
            Binding::SubtitleStyle => {
                let Some(change) = field.style_change(value) else {
                    return false;
                };
                // Restoring a host default also clears its explicit ASS override.
                let defaults = serde_json::to_value(SubtitleStyle::default()).unwrap_or_default();
                let result = if equivalent(&field.widget, value, &forms::scalar(&defaults[id])) {
                    self.controller.reset_subtitle_field(id)
                } else {
                    self.controller.set_subtitle_style(change)
                };
                let ok = result.is_ok();
                self.finish_subtitle_change(result, cx);
                return ok;
            }
            Binding::Preference => {
                let key = format!("settings:{owner}");
                let mut values = match self.controller.plugin_preference(&key) {
                    Some(old) => {
                        let Ok(values) = serde_json::from_str::<BTreeMap<String, String>>(&old)
                        else {
                            return false;
                        };
                        values
                    }
                    None => BTreeMap::new(),
                };
                values.insert(id.into(), value.into());
                let Ok(data) = serde_json::to_string(&values) else {
                    return false;
                };
                (key, data)
            }
            Binding::Presentation | Binding::Suggestions => {
                let key = format!("service:{owner}");
                let old = self.controller.plugin_preference(&key);
                let Some(data) = service_data(manifest, old.as_deref(), field, value) else {
                    return false;
                };
                (key, data)
            }
        };
        self.controller.save_plugin_preference(&key, data.clone());
        // save_plugin_preference can reject writes at the preference limits.
        if self.controller.plugin_preference(&key).as_ref() != Some(&data) {
            return false;
        }
        if self.plugins.studio.id == owner
            && matches!(field.binding, Binding::Presentation | Binding::Suggestions)
        {
            let _ = apply_option(&mut self.plugins.studio.config, field, value);
        }
        cx.notify();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openplayer_plugin_sdk::{Choice, LocalizedText};

    fn toggle(id: &str, binding: Binding, when: Option<&str>) -> Setting {
        Setting {
            id: id.into(),
            label: LocalizedText::new(id, id),
            default: "false".into(),
            binding,
            when: when.map(str::to_owned),
            widget: SettingWidget::Toggle,
        }
    }

    fn choices(id: &str, values: &[&str]) -> Setting {
        Setting {
            default: values[0].into(),
            widget: SettingWidget::Choices {
                items: values
                    .iter()
                    .map(|&v| Choice {
                        value: v.into(),
                        label: LocalizedText::new(v, v),
                    })
                    .collect(),
            },
            ..toggle(id, Binding::Suggestions, None)
        }
    }

    #[test]
    fn modified_compares_widget_values() {
        let mut row = PluginPreference {
            presentation: None,
            owner: "demo".into(),
            name: "Demo".into(),
            glyph: "plugin".into(),
            section: None,
            field: Setting {
                default: "0.50".into(),
                widget: SettingWidget::Decimal {
                    min: 0.,
                    max: 1.,
                    step: 0.1,
                    unit: String::new(),
                },
                ..toggle("gain", Binding::Preference, None)
            },
            value: "0.5".into(),
        };
        assert!(!row.modified());
        row.value = "0.51".into();
        assert!(row.modified());
        row.field.widget = SettingWidget::Color { presets: vec![] };
        row.field.default = "#AaBbCC".into();
        row.value = "#aabbcc".into();
        assert!(!row.modified());
        row.field.widget = SettingWidget::Font;
        assert!(row.modified());
    }

    #[test]
    fn visibility_rechecks_permissions_and_all_ancestors() {
        let mut manifest = PluginManifest {
            settings: vec![
                toggle("parent", Binding::Preference, None),
                toggle("child", Binding::Preference, Some("parent")),
                toggle("last", Binding::Preference, Some("child")),
                toggle("background", Binding::SubtitleStyle, None),
                toggle("assOverride", Binding::SubtitleStyle, None),
            ],
            permissions: vec![
                Permission::Storage,
                Permission::NativeView,
                Permission::SubtitleStyle,
            ],
            ..Default::default()
        };
        let mut saved = BTreeMap::from([
            ("parent".into(), "invalid".into()),
            ("child".into(), "true".into()),
        ]);
        let style = json!({"background":true, "assOverride":true});
        let rows = visible_fields(&manifest, &saved, &style, None, false);
        assert_eq!(
            rows,
            vec![
                (&manifest.settings[0], "false".to_owned()),
                (&manifest.settings[3], "true".to_owned())
            ]
        );
        saved.insert("parent".into(), "true".into());
        assert_eq!(
            visible_fields(&manifest, &saved, &style, None, false).len(),
            4
        );
        manifest.permissions = vec![Permission::NativeView];
        assert!(visible_fields(&manifest, &saved, &style, None, false).is_empty());
    }

    #[test]
    fn service_edits_preserve_unrelated_keys_and_support_undo() {
        let punctuation = toggle("punctuation", Binding::Presentation, None);
        let dual = choices("dual", &["both", "translated"]);
        let mode = choices("mode", &["track", "speech"]);
        let mut manifest = PluginManifest {
            runtime: Some(Runtime::Service),
            permissions: vec![Permission::SubtitleWrite, Permission::AudioRead],
            settings: vec![punctuation.clone(), dual.clone(), mode.clone()],
            ..Default::default()
        };
        let old = r#"{"spacePunctuation":true,"target":"off","language":"fr","device":"cpu","savedKey":true,"customModel":"existing"}"#;
        let patch =
            |prev: &str, f: &Setting, v: &str| service_data(&manifest, Some(prev), f, v).unwrap();
        let updated = patch(old, &punctuation, "false");
        let updated = patch(&updated, &dual, "translated");
        let updated = patch(&updated, &mode, "speech");
        let updated = patch(&updated, &punctuation, "true");
        let profile: Value = serde_json::from_str(&updated).unwrap();
        assert_eq!(
            profile,
            json!({
                "alternate": true, "target": "off", "language":"fr", "device":"cpu",
                "savedKey":true, "customModel":"existing", "bilingual":false, "speech":true, "sourceChosen":true
            })
        );
        let cfg = studio::options_for(Some(&manifest), Some(&updated));
        assert_eq!(
            service_value(&punctuation, &cfg, true).as_deref(),
            Some("true")
        );
        assert_eq!(
            service_value(&dual, &cfg, true).as_deref(),
            Some("translated")
        );
        assert!(service_value(&mode, &cfg, true).is_none());
        assert!(allowed(&manifest, &mode, "speech"));
        manifest.permissions = vec![Permission::SubtitleWrite];
        assert!(!allowed(&manifest, &mode, "speech"));
        assert!(!allowed(&manifest, &mode, "unknown"));
        assert!(service_data(&manifest, Some("{"), &dual, "both").is_none());
    }

    #[test]
    fn first_edit_preserves_service_defaults_and_hides_custom_values() {
        let dual = choices("dual", &["both", "translated"]);
        let source = choices("source", &["fr", "en"]);
        let manifest = PluginManifest {
            runtime: Some(Runtime::Service),
            permissions: vec![Permission::SubtitleWrite],
            settings: vec![dual.clone(), source],
            ..Default::default()
        };
        let data = service_data(&manifest, None, &dual, "translated").unwrap();
        let mut cfg = studio::options_for(Some(&manifest), Some(&data));
        assert_eq!(cfg.language, "fr");
        assert!(!cfg.bilingual);
        assert!(!data.contains("customBase") && !data.contains("savedKey"));
        cfg.language = "custom".into();
        let rows = visible_fields(&manifest, &BTreeMap::new(), &Value::Null, Some(&cfg), false);
        assert_eq!(rows, vec![(&dual, "translated".to_owned())]);
    }
}
