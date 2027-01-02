pub(super) mod catalog;
pub(super) mod design;
pub(super) mod icons;
mod system_icon;
pub(super) fn keys() -> Vec<String> {
    ICON_PATHS.keys().cloned().collect()
}
pub(super) mod picker;
use std::{borrow::Cow, collections::HashMap, sync::LazyLock};

use gpui::{AnyElement, AssetSource, Rgba, SharedString, prelude::*, px, rgba, svg};
use serde::Deserialize;

pub(super) const LOGO: &str = "openplayer-logo-transparent.svg";
const LOGO_SVG: &[u8] = include_bytes!("../../icons/openplayer-logo-transparent.svg");

#[derive(Deserialize)]
struct IconPath {
    path: String,
    #[serde(default)]
    filled: bool,
}

static ICON_PATHS: LazyLock<HashMap<String, IconPath>> = LazyLock::new(|| {
    let shared: HashMap<String, String> =
        serde_json::from_str(include_str!("theme/icon-paths.json"))
            .expect("valid shared OpenPlayer icon paths");
    let native: HashMap<String, IconPath> =
        serde_json::from_str(include_str!("theme/native-icon-paths.json"))
            .expect("valid native OpenPlayer icon paths");
    shared
        .into_iter()
        .map(|(name, path)| {
            (
                name,
                IconPath {
                    path,
                    filled: false,
                },
            )
        })
        .chain(native)
        .collect()
});

pub(super) struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        if let Some(d) = path.strip_prefix("plugin-icon:") {
            return Ok(openplayer_plugin_sdk::valid_icon_path(d).then(||Cow::Owned(format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="white" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="{d}"/></svg>"#
            ).into_bytes())));
        }
        if path == LOGO {
            return Ok(Some(Cow::Borrowed(LOGO_SVG)));
        }
        if path == "transport-fillet.svg" {
            return Ok(Some(Cow::Borrowed(
                br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 14 14"><path fill="white" d="M0 0A14 14 0 0 0 14 14H0Z"/></svg>"#,
            )));
        }
        let name = match path {
            "tracks" => "mediaTracks",
            "volume" => "volumeHigh",
            name => name,
        };
        Ok(ICON_PATHS.get(name).map(|icon| {
            let paint = if icon.filled {
                r#"fill="white""#
            } else {
                r#"fill="none" stroke="white" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round""#
            };
            Cow::Owned(format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" {paint}><path d="{}"/></svg>"#,
                icon.path,
            ).into_bytes())
        }))
    }

    fn list(&self, _path: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(ICON_PATHS
            .keys()
            .map(|name| name.clone().into())
            .chain([LOGO.into()])
            .collect())
    }
}

pub(super) fn icon(name: impl Into<SharedString>, color: Rgba, size: f32) -> AnyElement {
    let name = name.into();
    let (key, fallback) = name.split_once('|').unwrap_or((&name, &name));
    let key = if key == LOGO { "logo" } else { key };
    let image = icons::lookup(key, color)
        .or_else(|| {
            (fallback == LOGO)
                .then(|| icons::lookup("logo", color))
                .flatten()
        })
        .or_else(|| {
            key.strip_prefix("plugin:")
                .and_then(|id| id.split_once(':'))
                .and_then(|(id, _)| icons::lookup(&format!("plugin:{id}:icon"), color))
        })
        .or_else(|| {
            (fallback != key)
                .then(|| icons::lookup(fallback, color))
                .flatten()
        });
    if let Some(image) = image {
        return gpui::img(image)
            .object_fit(gpui::ObjectFit::Contain)
            .size(px(size))
            .flex_none()
            .into_any_element();
    }
    let path = if fallback == name.as_ref() {
        name
    } else {
        SharedString::from(fallback.to_owned())
    };
    svg()
        .path(path)
        .size(px(size))
        .flex_none()
        .text_color(color)
        .into_any_element()
}

pub(super) fn caret(color: Rgba, angle: f32) -> AnyElement {
    if icons::lookup("chevronRight", color).is_some() {
        return icon(
            if angle > std::f32::consts::FRAC_PI_4 {
                "chevronDown"
            } else {
                "chevronRight"
            },
            color,
            13.,
        );
    }
    svg()
        .path("chevronRight")
        .size(px(13.))
        .flex_none()
        .text_color(color)
        .with_transformation(gpui::Transformation::rotate(gpui::radians(angle)))
        .into_any_element()
}

pub(super) fn about_logo(accent: Rgba, size: f32) -> AnyElement {
    icon(format!("aboutLogo|{LOGO}"), accent, size)
}

pub(super) fn logo(accent: Rgba, size: f32) -> AnyElement {
    icon(LOGO, accent, size)
}

#[derive(Clone, Copy)]
pub(super) struct Palette {
    pub surface: Rgba,
    pub strong: Rgba,
    pub titlebar: Rgba,
    pub transport: Rgba,
    pub text: Rgba,
    pub muted: Rgba,
    pub faint: Rgba,
    pub accent: Rgba,
    pub accent_soft: Rgba,
    pub accent_muted: Rgba,
    pub accent_border: Rgba,
    pub danger: Rgba,
    pub line: Rgba,
    pub control: Rgba,
    pub hover: Rgba,
    pub pressed: Rgba,
    pub selected: Option<Rgba>,
    pub disabled: Rgba,
    pub warning: Rgba,
    pub success: Rgba,
    pub progress: Rgba,
    pub thumb: Rgba,
    pub volume: Rgba,
    pub sidebar: Rgba,
    pub card: Rgba,
    pub input: Rgba,
    pub menu: Rgba,
    pub tooltip: Rgba,
    pub overlay: Rgba,
    pub on_accent: Rgba,
    pub focus: Rgba,
    pub radius: f32,
    pub border: f32,
    pub shadow: f32,
    pub track: f32,
    pub knob: f32,
    pub playback_panel: Rgba,
}

impl Palette {
    /// Keep the raised menu distinct from both the settings surface and video.
    pub(super) fn popup_surface(self) -> Rgba {
        let raised = |surface: f32, fg: f32| surface * 0.92 + fg * 0.08;
        Rgba {
            r: raised(self.menu.r, self.text.r),
            g: raised(self.menu.g, self.text.g),
            b: raised(self.menu.b, self.text.b),
            a: 1.,
        }
    }

    pub(super) fn elevation(self) -> Vec<gpui::BoxShadow> {
        if self.shadow == 0. {
            return Vec::new();
        }
        vec![gpui::BoxShadow {
            inset: false,
            offset: gpui::point(px(0.), px(self.shadow * 0.33)),
            blur_radius: px(self.shadow),
            spread_radius: px(0.),
            color: rgba(0x0000004d).into(),
        }]
    }

    // Composite the selected tint over the control surface, so an active button
    // remains legible on bright video without darkening the entire panel.
    pub(super) fn selected_control(self) -> Rgba {
        if let Some(c) = self.selected {
            return c;
        }
        let tint = self.accent_soft;
        let base = self.control;
        let a = tint.a + (1. - tint.a) * base.a;
        let blend = |x, y| (x * tint.a + y * base.a * (1. - tint.a)) / a.max(f32::EPSILON);
        Rgba {
            r: blend(tint.r, base.r),
            g: blend(tint.g, base.g),
            b: blend(tint.b, base.b),
            a,
        }
    }

    pub fn new(
        tokens: Option<&HashMap<String, String>>,
        titlebar_opacity: f64,
        transport_opacity: f64,
    ) -> Self {
        let color = |name, fallback| {
            tokens
                .and_then(|tokens| tokens.get(name))
                .and_then(|value| parse(value))
                .unwrap_or_else(|| rgba(fallback))
        };
        let custom = |k: &str| tokens.and_then(|t| t.get(k)).and_then(|s| parse(s));
        let metric = |k: &str, v: f32| {
            tokens
                .and_then(|t| t.get(k))
                .and_then(|s| s.parse::<f32>().ok())
                .filter(|n| n.is_finite())
                .unwrap_or(v)
        };
        let accent = color("--accent", 0xcaa05dff);
        let panel = color("--panel", 0x080a0cb8);
        let strong = color("--panel-strong", 0x080a0ce0);
        let control = color("--control", 0x121519b8);
        let surface = color("--surface", 0x050607ff);
        let transport = Rgba {
            a: metric("transportOpacity", transport_opacity.clamp(0., 1.) as f32),
            ..custom("--transport").unwrap_or(strong)
        };
        Self {
            surface,
            hover: custom("--hover").unwrap_or(Rgba { a: 0.26, ..accent }),
            pressed: custom("--pressed").unwrap_or(Rgba { a: 0.38, ..accent }),
            selected: custom("--selected"),
            disabled: color("--disabled", 0x999999aa),
            warning: color("--warning", 0xf8b961ff),
            success: color("--success", 0x59c79aff),
            progress: custom("--progress").unwrap_or(accent),
            thumb: custom("--thumb").unwrap_or(accent),
            volume: custom("--volume").unwrap_or(accent),
            sidebar: custom("--sidebar").unwrap_or(surface),
            card: custom("--card").unwrap_or(control),
            input: custom("--input").unwrap_or(control),
            menu: custom("--menu").unwrap_or(strong),
            tooltip: custom("--tooltip").unwrap_or(Rgba { a: 1., ..surface }),
            overlay: color("--overlay", 0x0c0e10a3),
            on_accent: custom("--onAccent").unwrap_or_else(|| {
                if luminance(accent) > 0.179 {
                    rgba(0x08090bff)
                } else {
                    rgba(0xffffffff)
                }
            }),
            focus: custom("--focus").unwrap_or(accent),
            radius: metric("radius", 9.),
            border: metric("borderWidth", 1.),
            shadow: metric("shadow", 9.),
            track: metric("trackHeight", 4.),
            knob: metric("thumbSize", 10.),
            playback_panel: Rgba {
                a: metric("panelOpacity", transport.a),
                ..transport
            },
            strong,
            titlebar: Rgba {
                a: metric("titlebarOpacity", titlebar_opacity.clamp(0., 1.) as f32),
                ..custom("--titlebar").unwrap_or(panel)
            },
            transport,
            text: color("--text", 0xece7ddff),
            muted: color("--muted", 0xccc4b8ff),
            faint: color("--faint", 0xaaa294ff),
            accent,
            accent_soft: Rgba { a: 0.16, ..accent },
            accent_muted: Rgba { a: 0.22, ..accent },
            accent_border: Rgba { a: 0.42, ..accent },
            danger: color("--danger", 0xd78372ff),
            line: color("--line", 0xece7dd1f),
            control,
        }
    }
}

pub(super) fn luminance(c: Rgba) -> f32 {
    let linear = |x: f32| {
        if x <= 0.04045 {
            x / 12.92
        } else {
            ((x + 0.055) / 1.055).powf(2.4)
        }
    };
    linear(c.r) * 0.2126 + linear(c.g) * 0.7152 + linear(c.b) * 0.0722
}

pub(super) fn parse(value: &str) -> Option<Rgba> {
    if let Some(hex) = value.strip_prefix('#') {
        let number = u32::from_str_radix(hex, 16).ok()?;
        return match hex.len() {
            3 => Some(Rgba {
                r: ((number >> 8) & 15) as f32 / 15.,
                g: ((number >> 4) & 15) as f32 / 15.,
                b: (number & 15) as f32 / 15.,
                a: 1.,
            }),
            6 => Some(rgba((number << 8) | 255)),
            8 => Some(rgba(number)),
            _ => None,
        };
    }
    let (parts, has_alpha) = match value.strip_prefix("rgba(") {
        Some(parts) => (parts, true),
        None => (value.strip_prefix("rgb(")?, false),
    };
    let mut parts = parts
        .strip_suffix(')')?
        .split(',')
        .map(|part| part.trim().parse::<f32>());
    Some(Rgba {
        r: parts.next()?.ok()? / 255.,
        g: parts.next()?.ok()? / 255.,
        b: parts.next()?.ok()? / 255.,
        a: if has_alpha { parts.next()?.ok()? } else { 1. },
    })
}
