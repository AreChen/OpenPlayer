//! Declarative appearance schema. This module does not load files or execute guest code.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ThemeKind {
    #[default]
    Complete,
    Colors,
    Icons,
    Mixed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Appearance {
    #[default]
    Dark,
    Light,
}

pub const COLORS: &[&str] = &[
    "surface",
    "panel",
    "panelStrong",
    "text",
    "muted",
    "faint",
    "accent",
    "danger",
    "line",
    "control",
    "hover",
    "pressed",
    "selected",
    "disabled",
    "success",
    "warning",
    "progress",
    "thumb",
    "volume",
    "titlebar",
    "transport",
    "sidebar",
    "card",
    "input",
    "menu",
    "tooltip",
    "overlay",
    "onAccent",
    "focus",
];

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Controls {
    pub radius: Option<f32>,
    pub border_width: Option<f32>,
    pub shadow: Option<f32>,
    pub track_height: Option<f32>,
    pub thumb_size: Option<f32>,
    pub titlebar_opacity: Option<f32>,
    pub transport_opacity: Option<f32>,
    pub panel_opacity: Option<f32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Theme {
    pub schema_version: u32,
    #[serde(default)]
    pub kind: ThemeKind,
    #[serde(default)]
    pub appearance: Appearance,
    #[serde(default)]
    pub colors: BTreeMap<String, String>,
    #[serde(default)]
    pub controls: Controls,
    /// Key examples: play, logo, appIcon, plugin:dev.example.player:toolbar.
    #[serde(default)]
    pub icons: BTreeMap<String, String>,
    /// Keep the original colors of these icons rather than tinting the alpha mask.
    #[serde(default)]
    pub multicolor: Vec<String>,
    #[serde(default)]
    pub license: String,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            schema_version: 1,
            kind: ThemeKind::Complete,
            appearance: Appearance::Dark,
            colors: BTreeMap::new(),
            controls: Controls::default(),
            icons: BTreeMap::new(),
            multicolor: Vec::new(),
            license: String::new(),
        }
    }
}

/// Parse portable theme colors into 0xRRGGBBAA. No CSS or external references.
pub fn rgba(s: &str) -> Option<u32> {
    let h = s.strip_prefix('#')?;
    if !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let n = u32::from_str_radix(h, 16).ok()?;
    match h.len() {
        3 => Some(
            (((n >> 8) * 17) << 24) | ((((n >> 4) & 15) * 17) << 16) | (((n & 15) * 17) << 8) | 255,
        ),
        6 => Some(n << 8 | 255),
        8 => Some(n),
        _ => None,
    }
}

pub fn valid_asset(path: &str) -> bool {
    let Some((dir, file)) = path.split_once('/') else {
        return false;
    };
    let Some((name, ext)) = file.rsplit_once('.') else {
        return false;
    };
    matches!(dir, "icons" | "logos")
        && !name.is_empty()
        && name.len() <= 96
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        && matches!(ext, "svg" | "png" | "webp")
}

pub fn valid_icon_key(key: &str) -> bool {
    let valid = |part: &str| {
        !part.is_empty()
            && part.len() <= 96
            && part
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
    };
    if let Some(rest) = key.strip_prefix("plugin:") {
        let Some((plugin, slot)) = rest.split_once(':') else {
            return false;
        };
        super::manifest::identifier(plugin)
            && slot.split(':').count() <= 3
            && slot.split(':').all(valid)
    } else {
        valid(key)
    }
}

impl Theme {
    pub fn validate(&self) -> Result<(), String> {
        if self.schema_version != 1 || self.license.len() > 2048 || self.license.contains('\0') {
            return Err("Invalid theme schema or license".into());
        }
        for (k, v) in &self.colors {
            if !COLORS.contains(&k.as_str()) || rgba(v).is_none() {
                return Err(format!("Invalid theme color {k}"));
            }
        }
        let c = &self.controls;
        for (val, lo, hi) in [
            (c.radius, 0., 32.),
            (c.border_width, 0., 4.),
            (c.shadow, 0., 32.),
            (c.track_height, 1., 12.),
            (c.thumb_size, 4., 24.),
            (c.titlebar_opacity, 0., 1.),
            (c.transport_opacity, 0., 1.),
            (c.panel_opacity, 0., 1.),
        ] {
            if val.is_some_and(|x| !(lo..=hi).contains(&x)) {
                return Err("Theme control value out of range".into());
            }
        }
        if self.icons.len() > 512
            || self.multicolor.len() > self.icons.len()
            || self.multicolor.iter().any(|k| !self.icons.contains_key(k))
            || self
                .icons
                .iter()
                .any(|(k, v)| !valid_icon_key(k) || !valid_asset(v))
        {
            return Err("Invalid theme icon key or asset name".into());
        }
        match self.kind {
            ThemeKind::Colors
                if self.colors.is_empty()
                    || !self.icons.is_empty()
                    || *c != Controls::default() =>
            {
                Err("Expected a color palette".into())
            }
            ThemeKind::Icons
                if self.icons.is_empty()
                    || !self.colors.is_empty()
                    || *c != Controls::default() =>
            {
                Err("Expected an icon pack".into())
            }
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn strict_colors_and_names() {
        assert_eq!(rgba("#fed"), Some(0xffeeddff));
        assert_eq!(rgba("#10101040"), Some(0x10101040));
        for v in ["#+11", "red", "123456", "#ff00gg", "#1234"] {
            assert!(rgba(v).is_none());
        }
        assert!(valid_icon_key(
            "plugin:dev.openplayer.capture.tools:action:open-capture"
        ));
        for name in [
            "../x.svg",
            "icons/../x.svg",
            "icons/a.svg.exe",
            "logos/a\\b.svg",
            "icons/http:x.svg",
        ] {
            assert!(!valid_asset(name));
        }
    }
}
