//! Optional host-rendered presentation for existing manifest settings.
use crate::{Binding, LocalizedText, PlaybackControlIcon, PluginManifest, SettingWidget, Widget};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SettingsSection {
    Playback,
    Appearance,
    Subtitles,
    Picture,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SettingsDensity {
    #[default]
    Standard,
    Compact,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SettingsVariant {
    #[default]
    Standard,
    Subtle,
    Accent,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SettingsUi {
    /// Optional host page for preferences. Other bindings keep their own surfaces.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<SettingsSection>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<SettingUi>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SettingUi {
    /// ID of an existing setting or native video setting.
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub help: Option<LocalizedText>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub density: SettingsDensity,
    #[serde(default, skip_serializing_if = "is_default")]
    pub variant: SettingsVariant,
    /// Corner radius in logical pixels, 0–20 inclusive. Omit to use the theme.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<u8>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<ChoiceUi>,
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChoiceUi {
    /// Declared choice value, or a native option's zero-based index in decimal.
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<LocalizedText>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<PlaybackControlIcon>,
}

impl SettingsUi {
    pub fn field(&self, id: &str) -> Option<&SettingUi> {
        self.fields.iter().find(|field| field.id == id)
    }

    pub(crate) fn validate(&self, manifest: &PluginManifest) -> Result<(), String> {
        let count = manifest.settings.len() + manifest.video_settings.len();
        if count == 0
            || self.fields.len() > count
            || (self.section.is_none() && self.fields.is_empty())
        {
            return Err(
                "settingsUi requires declared settings and a section or field hints".into(),
            );
        }
        if self.section.is_some()
            && !manifest
                .settings
                .iter()
                .any(|s| s.binding == Binding::Preference)
        {
            return Err("settingsUi.section requires a preference".into());
        }
        let mut ids = HashSet::new();
        for field in &self.fields {
            if !ids.insert(&field.id)
                || field.radius.is_some_and(|r| r > 20)
                || field.help.as_ref().is_some_and(|text| !text.valid())
                || !field.matches(manifest)
            {
                return Err(format!(
                    "invalid or duplicate settingsUi field: {}",
                    field.id
                ));
            }
        }
        Ok(())
    }
}

impl SettingUi {
    pub fn choice(&self, value: &str) -> Option<&ChoiceUi> {
        self.choices.iter().find(|choice| choice.value == value)
    }

    fn matches(&self, manifest: &PluginManifest) -> bool {
        let setting = manifest
            .settings
            .iter()
            .find(|s| s.id == self.id)
            .map(|s| &s.widget);
        let video = manifest
            .video_settings
            .iter()
            .find(|s| s.id == self.id)
            .map(|s| &s.widget);
        let mut values = HashSet::new();
        if self.choices.len() > 32
            || self.choices.iter().any(|choice| {
                !values.insert(choice.value.as_str())
                    || (choice.icon.is_none() && choice.description.is_none())
                    || choice
                        .description
                        .as_ref()
                        .is_some_and(|text| !text.valid_with_limit(128))
            })
        {
            return false;
        }
        // Only two kinds of declarations have stable choice values.
        match (setting, video) {
            (Some(SettingWidget::Choices { items }), None) => values
                .into_iter()
                .all(|value| items.iter().any(|item| item.value == value)),
            (
                None,
                Some(Widget::Select { options, .. } | Widget::SegmentedControl { options, .. }),
            ) => values.into_iter().all(|value| {
                value
                    .parse::<usize>()
                    .is_ok_and(|i| i < options.len() && i.to_string() == value)
            }),
            (Some(_), None) | (None, Some(_)) => values.is_empty(),
            _ => false,
        }
    }
}
