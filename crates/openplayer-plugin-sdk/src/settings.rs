//! Declarative, localized form fields. Binding and value are validated independently.
use crate::{LocalizedText, Permission, PluginManifest, Runtime, SubtitleStyleSetting};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Binding {
    #[default]
    Preference,
    SubtitleStyle,
    Presentation,
    Suggestions,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Setting {
    pub id: String,
    pub label: LocalizedText,
    #[serde(default)]
    pub binding: Binding,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<String>,
    pub default: String,
    pub widget: SettingWidget,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Choice {
    pub value: String,
    pub label: LocalizedText,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum SettingWidget {
    Toggle,
    Font,
    Color {
        #[serde(default)]
        presets: Vec<String>,
    },
    Decimal {
        min: f64,
        max: f64,
        step: f64,
        #[serde(default)]
        unit: String,
    },
    Choices {
        items: Vec<Choice>,
    },
}
fn color(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit())
}
fn text(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 128 && !s.chars().any(char::is_control)
}
impl Setting {
    pub fn accepts(&self, v: &str) -> bool {
        if !text(v) {
            return false;
        }
        match &self.widget {
            SettingWidget::Toggle => matches!(v, "true" | "false"),
            SettingWidget::Font => true,
            SettingWidget::Color { .. } => color(v),
            SettingWidget::Decimal { min, max, .. } => {
                v.parse::<f64>().is_ok_and(|v| (*min..=*max).contains(&v))
            }
            SettingWidget::Choices { items } => items.iter().any(|i| i.value == v),
        }
    }
    pub fn style_change(&self, value: &str) -> Option<SubtitleStyleSetting> {
        if self.binding != Binding::SubtitleStyle || !self.accepts(value) {
            return None;
        }
        let value = match self.widget {
            SettingWidget::Toggle => serde_json::Value::Bool(value.parse().ok()?),
            SettingWidget::Decimal { .. } => serde_json::Value::from(value.parse::<f64>().ok()?),
            _ => serde_json::Value::from(value),
        };
        let change: SubtitleStyleSetting =
            serde_json::from_value(serde_json::json!({"property":self.id,"value":value})).ok()?;
        change.validate().ok()?;
        Some(change)
    }
}
pub(crate) fn validate(m: &PluginManifest) -> Result<(), String> {
    if m.settings.len() > 32 {
        return Err("Too many settings".into());
    }
    let mut ids = HashSet::new();
    let mut flags = HashSet::new();
    let mut presentation = false;
    for f in &m.settings {
        let key = f.id.as_str();
        let valid = key.len() <= 48
            && key.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
            && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            && ids.insert(key)
            && f.label.valid()
            && f.accepts(&f.default)
            && f.when
                .as_deref()
                .is_none_or(|id| flags.contains(&(id, f.binding)))
            && match &f.widget {
                SettingWidget::Decimal {
                    min,
                    max,
                    step,
                    unit,
                } => {
                    min < max
                        && min.abs() <= 1e6
                        && max.abs() <= 1e6
                        && *step >= 0.01
                        && *step <= max - min
                        && unit.len() <= 12
                        && !unit.chars().any(char::is_control)
                }
                SettingWidget::Color { presets } => {
                    presets.len() <= 8
                        && presets.iter().all(|c| color(c))
                        && presets.iter().collect::<HashSet<_>>().len() == presets.len()
                }
                SettingWidget::Choices { items } => {
                    items.len() <= 32
                        && items.iter().all(|i| text(&i.value) && i.label.valid())
                        && items.iter().map(|i| &i.value).collect::<HashSet<_>>().len()
                            == items.len()
                }
                _ => true,
            };
        let allowed = match f.binding {
            Binding::Preference => {
                m.permissions.contains(&Permission::Storage)
                    && (m.runtime == Some(Runtime::Service)
                        || m.permissions.contains(&Permission::NativeView))
            }
            Binding::SubtitleStyle => {
                m.permissions.contains(&Permission::SubtitleStyle)
                    && f.style_change(&f.default).is_some()
                    && match &f.widget {
                        SettingWidget::Decimal { min, max, .. } => [min, max]
                            .iter()
                            .all(|n| f.style_change(&n.to_string()).is_some()),
                        SettingWidget::Font => key == "font",
                        SettingWidget::Color { .. } => {
                            matches!(key, "textColor" | "backgroundColor")
                        }
                        SettingWidget::Toggle => true,
                        SettingWidget::Choices { .. } => false,
                    }
            }
            Binding::Suggestions => {
                m.runtime == Some(Runtime::Service)
                    && m.permissions.contains(&Permission::SubtitleWrite)
                    && f.when.is_none()
                    && matches!(&f.widget,SettingWidget::Choices{items} if items.iter().all(|item|{
                       let v=item.value.as_str();
                       match key{
                           "mode"=>v=="track" || (v=="speech" && m.permissions.contains(&Permission::AudioRead)),
                           "dual"=>matches!(v,"both"|"translated"),
                           "source"=>v.bytes().all(|b|b.is_ascii_alphanumeric() || b==b'-') && v.len()<=32,
                           "target"=>v!="off" && v.chars().count()<=64,
                           _=>false,
                       }
                    }))
            }
            Binding::Presentation => {
                m.runtime == Some(Runtime::Service)
                    && m.permissions.contains(&Permission::SubtitleWrite)
                    && matches!(f.widget, SettingWidget::Toggle)
                    && f.when.is_none()
                    && !std::mem::replace(&mut presentation, true)
            }
        };
        if !valid || !allowed {
            return Err(format!("Invalid setting or missing permission: {key}"));
        }
        if matches!(f.widget, SettingWidget::Toggle) {
            flags.insert((key, f.binding));
        }
    }
    Ok(())
}
