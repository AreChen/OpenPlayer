use crate::player::ui_state::Theme;
use openplayer_plugin_runtime::theme::ThemeBundle;
use openplayer_plugin_sdk::theme::{Appearance, ThemeKind};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, sync::Arc};

pub(in crate::player) const DARK: &str = "studio-dark";
pub(in crate::player) const LIGHT: &str = "studio-light";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub(in crate::player) struct Choice {
    pub selected: String,
    pub dark: String,
    pub light: String,
    pub icons: Option<String>,
    pub tint_app_icon: bool,
    pub panel_opacity: Option<f32>,
}
impl Default for Choice {
    fn default() -> Self {
        Self {
            selected: DARK.into(),
            dark: DARK.into(),
            light: LIGHT.into(),
            icons: None,
            tint_app_icon: true,
            panel_opacity: None,
        }
    }
}

impl Choice {
    pub fn active<'a>(&'a self, light: bool, themes: &'a [Theme]) -> Option<&'a Theme> {
        let id = match self.selected.as_str() {
            "system" if light => &self.light,
            "system" => &self.dark,
            id => id,
        };
        themes
            .iter()
            .find(|t| t.id == id && t.bundle.theme.kind != ThemeKind::Icons)
            .or_else(|| {
                themes.iter().find(|t| {
                    t.id == if self.selected == "system" && light {
                        LIGHT
                    } else {
                        DARK
                    }
                })
            })
    }
}

pub(in crate::player) fn builtins() -> Vec<Theme> {
    [
        (DARK, "Studio Dark", Appearance::Dark),
        (LIGHT, "Studio Light", Appearance::Light),
    ]
    .into_iter()
    .map(|(id, name, appearance)| {
        let mut bundle = ThemeBundle::default();
        bundle.theme.appearance = appearance;
        bundle.theme.license = "GPL-3.0-only".to_string();
        Theme::new(id, name, Arc::new(bundle))
    })
    .collect()
}

impl Theme {
    pub(in crate::player) fn new(id: &str, name: &str, bundle: Arc<ThemeBundle>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            bundle,
        }
    }
}

pub(in crate::player) fn tokens(bundle: &ThemeBundle) -> HashMap<String, String> {
    let t = &bundle.theme;
    let mut map = HashMap::new();
    if t.appearance == Appearance::Light {
        for (k, v) in [
            ("surface", "#F6F7FA"),
            ("panel", "#FAFBFCDE"),
            ("panel-strong", "#FFFFFFEE"),
            ("text", "#172133"),
            ("muted", "#48566C"),
            ("faint", "#637188"),
            ("accent", "#955809"),
            ("danger", "#B22536"),
            ("line", "#18294128"),
            ("control", "#E5E9F0DB"),
            ("onAccent", "#FFFFFF"),
            ("success", "#12714A"),
            ("warning", "#975000"),
        ] {
            map.insert(format!("--{k}"), v.into());
        }
    }
    for (k, v) in &t.colors {
        let k = if k == "panelStrong" {
            "panel-strong"
        } else {
            k
        };
        map.insert(format!("--{k}"), v.clone());
    }
    let c = &t.controls;
    for (key, n) in [
        ("radius", c.radius),
        ("borderWidth", c.border_width),
        ("shadow", c.shadow),
        ("trackHeight", c.track_height),
        ("thumbSize", c.thumb_size),
        ("titlebarOpacity", c.titlebar_opacity),
        ("transportOpacity", c.transport_opacity),
        ("panelOpacity", c.panel_opacity),
    ] {
        if let Some(v) = n {
            map.insert(key.into(), v.to_string());
        }
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn playback_panels_inherit_bar_color_and_allow_independent_opacity() {
        use super::super::Palette;
        let mut theme = ThemeBundle::default();
        theme
            .theme
            .colors
            .insert("transport".into(), "#123456".into());
        theme.theme.controls.transport_opacity = Some(0.45);
        let palette = Palette::new(Some(&tokens(&theme)), 0.8, 0.7);
        assert_eq!(palette.playback_panel, palette.transport);

        for alpha in [0., 0.7, 1.] {
            theme.theme.controls.panel_opacity = Some(alpha);
            let updated = Palette::new(Some(&tokens(&theme)), 0.8, 0.7);
            assert_eq!(updated.transport, palette.transport);
            assert_eq!(
                updated.playback_panel,
                gpui::Rgba {
                    a: alpha,
                    ..palette.transport
                }
            );
        }
    }

    #[test]
    fn follows_system_and_returns_to_a_readable_builtin() {
        let list = builtins();
        let c = Choice {
            selected: "system".into(),
            light: "missing".into(),
            ..Choice::default()
        };
        assert_eq!(c.active(true, &list).unwrap().id, LIGHT);
        assert_eq!(c.active(false, &list).unwrap().id, DARK);
        let t = tokens(&list[1].bundle);
        assert!(super::super::parse(&t["--text"]).unwrap().r < 0.2);
        assert!(super::super::parse(&t["--panel"]).unwrap().r > 0.8);
    }
}
