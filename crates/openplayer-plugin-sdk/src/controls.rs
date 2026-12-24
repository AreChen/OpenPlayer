//! Portable settings shared by native providers and API 2 views.
//! Group and Collapsible start a section that ends at the next section.
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Control {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub tooltip: String,
    pub widget: Widget,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum Widget {
    Switch {
        checked: bool,
    },
    Slider {
        value: i32,
        min: i32,
        max: i32,
        step: u32,
    },
    NumberInput {
        value: i32,
        min: i32,
        max: i32,
        step: u32,
    },
    Select {
        index: usize,
        options: Vec<String>,
    },
    SegmentedControl {
        index: usize,
        options: Vec<String>,
    },
    ColorPicker {
        rgb: u32,
    },
    DevicePicker {
        index: usize,
    },
    Progress {
        percent: u8,
    },
    Status {
        text: String,
    },
    Group,
    Collapsible {
        expanded: bool,
    },
}

impl Control {
    pub fn valid(&self) -> bool {
        use Widget::*;
        let safe =
            |v: &str| !v.trim().is_empty() && v.len() <= 512 && !v.chars().any(char::is_control);
        if !crate::manifest::identifier(&self.id)
            || !safe(&self.label)
            || (!self.tooltip.is_empty() && !safe(&self.tooltip))
        {
            return false;
        }
        match &self.widget {
            Slider {
                value,
                min,
                max,
                step,
            }
            | NumberInput {
                value,
                min,
                max,
                step,
            } => {
                max > min
                    && (*min..=*max).contains(value)
                    && *step > 0
                    && *step <= max.abs_diff(*min)
                    && value.abs_diff(*min).is_multiple_of(*step)
            }
            Select { index, options } | SegmentedControl { index, options } => {
                *index < options.len()
                    && options.len() <= 32
                    && options.iter().all(|s| safe(s))
                    && options.iter().collect::<HashSet<_>>().len() == options.len()
            }
            ColorPicker { rgb } => *rgb <= 0xffffff,
            DevicePicker { index } => *index <= 64,
            Progress { percent } => *percent <= 100,
            Status { text } => safe(text),
            _ => true,
        }
    }
    /// Value transmitted in ViewRequest.fields. Options use zero-based indices.
    pub fn value(&self) -> Option<String> {
        use Widget::*;
        Some(match &self.widget {
            Switch { checked } => checked.to_string(),
            Slider { value, .. } | NumberInput { value, .. } => value.to_string(),
            Select { index, .. } | SegmentedControl { index, .. } | DevicePicker { index } => {
                index.to_string()
            }
            ColorPicker { rgb } => format!("#{rgb:06x}"),
            _ => return None,
        })
    }
}

impl Control {
    /// Update one control from a saved value or an explicit user event.
    pub fn set_value(&mut self, text: &str) -> Option<()> {
        use Widget::*;
        let mut updated = self.clone();
        match &mut updated.widget {
            Switch { checked } => *checked = text.parse().ok()?,
            Slider { value, .. } | NumberInput { value, .. } => *value = text.parse().ok()?,
            Select { index, .. } | SegmentedControl { index, .. } | DevicePicker { index } => {
                *index = text.parse().ok()?
            }
            ColorPicker { rgb } => *rgb = u32::from_str_radix(text.strip_prefix('#')?, 16).ok()?,
            _ => return None,
        }
        if !updated.valid() {
            return None;
        }
        *self = updated;
        Some(())
    }

    pub fn slot(&self) -> u32 {
        use Widget::*;
        match &self.widget {
            Switch { checked } => *checked as u32,
            Slider { value, .. } | NumberInput { value, .. } => *value as u32,
            Select { index, .. } | SegmentedControl { index, .. } | DevicePicker { index } => {
                *index as u32
            }
            ColorPicker { rgb } => *rgb,
            _ => 0,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VideoSetting {
    pub id: String,
    pub label: crate::LocalizedText,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tooltip: Option<crate::LocalizedText>,
    pub widget: Widget,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub zh_options: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub localized_options: Vec<crate::LocalizedText>,
}
impl VideoSetting {
    pub fn control(&self, chinese: bool) -> Control {
        self.control_for_locale(if chinese { "zh-CN" } else { "en-US" })
    }

    /// Option indices stay fixed when the displayed language changes.
    pub fn control_for_locale(&self, locale: &str) -> Control {
        let mut widget = self.widget.clone();
        if let Widget::Select { options, .. } | Widget::SegmentedControl { options, .. } =
            &mut widget
        {
            if !self.localized_options.is_empty() {
                *options = self
                    .localized_options
                    .iter()
                    .map(|o| o.for_locale(locale).to_owned())
                    .collect();
            } else if matches!(locale, "zh-CN" | "zh-Hant") && !self.zh_options.is_empty() {
                options.clone_from(&self.zh_options);
            }
        }
        Control {
            id: self.id.clone(),
            label: self.label.for_locale(locale).into(),
            tooltip: self
                .tooltip
                .as_ref()
                .map_or(String::new(), |t| t.for_locale(locale).into()),
            widget,
        }
    }
    pub(crate) fn valid(&self) -> bool {
        let option_count = match &self.widget {
            Widget::Select { options, .. } | Widget::SegmentedControl { options, .. } => {
                options.len()
            }
            _ => 0,
        };
        if !self.localized_options.is_empty() {
            if self.localized_options.len() != option_count
                || !self
                    .localized_options
                    .iter()
                    .all(|o| o.valid_with_limit(512))
                || !crate::view::LOCALES
                    .iter()
                    .all(|lang| self.control_for_locale(lang).valid())
            {
                return false;
            }
            // Validate the base widget and legacy zhOptions even if they are shadowed.
            let mut base = self.clone();
            base.localized_options.clear();
            return base.valid();
        }
        (self.zh_options.is_empty() || self.zh_options.len() == option_count)
            && self.label.valid_with_limit(512)
            && self
                .tooltip
                .as_ref()
                .is_none_or(|t| t.valid_with_limit(512))
            && self.control(false).valid()
            && self.control(true).valid()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Component, ViewRequest, ViewResponse};

    #[test]
    fn localized_options_preserve_indices_and_reject_ambiguous_translations() {
        let mut setting: VideoSetting = serde_json::from_value(serde_json::json!({
            "id":"style", "label":{"en":"Style"},
            "widget":{"kind":"select","index":1,"options":["Natural", "Cinema"]},
            "localizedOptions":[{"en":"Natural","de":"Natürlich"},{"en":"Cinema","de":"Kino"}]
        }))
        .unwrap();
        assert!(setting.valid());
        let control = setting.control_for_locale("de-DE");
        assert_eq!(control.value().as_deref(), Some("1"));
        assert!(matches!(control.widget, Widget::Select { options, .. } if options[1] == "Kino"));
        setting.localized_options[0].de = "Kino".into();
        assert!(!setting.valid());
        setting.localized_options.pop();
        assert!(!setting.valid());
    }

    #[test]
    fn video_labels_and_tooltips_resolve_and_validate_independently() {
        let mut setting: VideoSetting = serde_json::from_value(serde_json::json!({
            "id":"mode",
            "label":{"en":"Mode","zhHant":"模式","es":"Modo"},
            "tooltip":{"en":"Choose a mode","fr":"Choisir un mode"},
            "widget":{"kind":"select","index":0,"options":["Auto"]},
            "zhOptions":["自动"]
        }))
        .unwrap();
        assert!(setting.valid());
        let control = setting.control_for_locale("es-ES");
        assert_eq!(control.label, "Modo");
        assert_eq!(control.tooltip, "Choose a mode");
        assert_eq!(control.widget, setting.control(false).widget);
        let chinese = setting.control_for_locale("zh-Hant");
        assert_eq!(chinese, setting.control(true));
        assert_eq!(chinese.label, "模式");
        assert_ne!(chinese.widget, control.widget);
        setting.label.es = "x".repeat(513);
        assert!(!setting.valid());
        setting.label.es.pop();
        assert!(setting.valid());
        setting.tooltip.as_mut().unwrap().fr = "a\nb".into();
        assert!(!setting.valid());
    }

    #[test]
    fn fields_are_bounded_and_ids_share_a_namespace() {
        let mut c = Control {
            id: "gain".into(),
            label: "Gain".into(),
            tooltip: String::new(),
            widget: Widget::Slider {
                value: 10,
                min: 0,
                max: 20,
                step: 0,
            },
        };
        assert!(!c.valid());
        c.widget = Widget::Select {
            index: 1,
            options: vec!["A".into(), "A".into()],
        };
        assert!(!c.valid());
        c.widget = Widget::ColorPicker { rgb: 0x1234 };
        assert_eq!(c.value().as_deref(), Some("#001234"));
        let mut response = ViewResponse::default();
        response.components.push(Component::Control(c));
        let bytes = serde_json::to_vec(&response).unwrap();
        let copy: ViewResponse = serde_json::from_slice(&bytes).unwrap();
        assert!(copy.validate(&ViewRequest::default(), &[]).is_ok());
        response.button("gain", "Go", true);
        assert!(response.validate(&ViewRequest::default(), &[]).is_err());
    }
}
