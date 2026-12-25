use super::{Palette, catalog::tokens, luminance, picker::hex};
use anyhow::{Result, ensure};
use gpui::Rgba;
use openplayer_plugin_runtime::{catalog::LocalPackage, theme::ThemeBundle};
use openplayer_plugin_sdk::{
    PluginManifest,
    theme::{COLORS, Controls, ThemeKind},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(in crate::player) struct Details {
    pub id: String,
    pub name: String,
    pub author: String,
    pub version: String,
    pub description: String,
    pub license: String,
}

impl Details {
    pub fn personal(name: String, license: String) -> Self {
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        Self {
            id: format!("local.theme.t{time:x}"),
            name,
            version: "1.0.0".into(),
            author: String::new(),
            description: String::new(),
            license,
        }
    }
    pub fn manifest(&self) -> Result<PluginManifest> {
        let mut v = json!({"apiVersion":3,"runtime":"theme","ai":{"supported":false},"minimumHostVersion":"3.7.0",
        "id":self.id,"name":{"en":self.name.trim()},"version":self.version.trim(),"permissions":[],"actions":[]});
        if !self.author.trim().is_empty() {
            v["author"] = json!(self.author.trim());
        }
        if !self.description.trim().is_empty() {
            v["description"] = json!({"en":self.description.trim()});
        }
        PluginManifest::from_json(&serde_json::to_vec(&v)?).map_err(anyhow::Error::msg)
    }
    pub fn increment(&mut self) {
        if let Some((prefix, n)) = self.version.rsplit_once('.')
            && let Ok(patch) = n.parse::<u64>()
        {
            self.version = format!("{prefix}.{}", patch.saturating_add(1));
        }
    }
}

pub(in crate::player) fn palette(src: &ThemeBundle) -> Palette {
    Palette::new(Some(&tokens(src)), 0.65, 0.82)
}

pub(in crate::player) fn value(p: Palette, key: &str) -> Rgba {
    match key {
        "surface" => p.surface,
        "panel" => p.titlebar,
        "panelStrong" => p.strong,
        "text" => p.text,
        "muted" => p.muted,
        "faint" => p.faint,
        "danger" => p.danger,
        "line" => p.line,
        "control" => p.control,
        "hover" => p.hover,
        "pressed" => p.pressed,
        "selected" => p.selected_control(),
        "disabled" => p.disabled,
        "success" => p.success,
        "warning" => p.warning,
        "progress" => p.progress,
        "thumb" => p.thumb,
        "volume" => p.volume,
        "titlebar" => p.titlebar,
        "transport" => p.transport,
        "sidebar" => p.sidebar,
        "card" => p.card,
        "input" => p.input,
        "menu" => p.menu,
        "tooltip" => p.tooltip,
        "overlay" => p.overlay,
        "onAccent" => p.on_accent,
        "focus" => p.focus,
        _ => p.accent,
    }
}
pub(in crate::player) fn ratio(text: Rgba, background: Rgba) -> f32 {
    let blend = |f: f32, b: f32| f * text.a + b * (1. - text.a);
    let a = luminance(Rgba {
        r: blend(text.r, background.r),
        g: blend(text.g, background.g),
        b: blend(text.b, background.b),
        a: 1.,
    });
    let b = luminance(background);
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}
pub(in crate::player) fn repair(bundle: &mut ThemeBundle) {
    let p = palette(bundle);
    for (key, bg) in [
        ("text", p.surface),
        ("muted", p.surface),
        ("faint", p.surface),
        ("onAccent", p.accent),
    ] {
        let old = value(p, key);
        if ratio(old, bg) >= 4.5 {
            continue;
        }
        let dest = if luminance(bg) > 0.179 { 0. } else { 1. };
        for i in 1..=100 {
            let mix = |x: f32| x + (dest - x) * i as f32 / 100.;
            let next = Rgba {
                r: mix(old.r),
                g: mix(old.g),
                b: mix(old.b),
                a: 1.,
            };
            let color = hex(next, false);
            if ratio(super::parse(&color).unwrap(), bg) >= 4.5 {
                bundle.theme.colors.insert(key.into(), color);
                break;
            }
        }
    }
}

/// Compose only immutable resource bytes, never a dependency on another installation.
pub(in crate::player) fn merge_icons(out: &mut ThemeBundle, src: &ThemeBundle) {
    for (key, path) in &src.theme.icons {
        let Some(bytes) = src.assets.get(path) else {
            continue;
        };
        let mut dest = path.clone();
        if out.assets.get(path).is_some_and(|v| v != bytes) {
            let (folder, name) = path.split_once('/').unwrap();
            let ext = name.rsplit_once('.').unwrap().1;
            dest = (0..)
                .map(|i| format!("{folder}/custom-{i}.{ext}"))
                .find(|p| !out.assets.contains_key(p))
                .unwrap();
        }
        out.theme.icons.insert(key.clone(), dest.clone());
        out.assets.insert(dest, bytes.clone());
        out.theme.multicolor.retain(|k| k != key);
        if src.theme.multicolor.contains(key) {
            out.theme.multicolor.push(key.clone());
        }
    }
    out.prune();
}

pub(in crate::player) fn credit(out: &mut ThemeBundle, source: &str, license: &str) {
    let old = out
        .assets
        .get("LICENSE")
        .and_then(|v| std::str::from_utf8(v).ok())
        .unwrap_or("");
    let line = format!("Source  {source}  {license}");
    if !old.contains(&line) {
        out.assets.insert(
            "LICENSE".into(),
            format!("{old}\n{line}\n").into_bytes().into(),
        );
    }
}

pub(in crate::player) fn package(
    src: &ThemeBundle,
    meta: &Details,
    kind: ThemeKind,
    path: &Path,
) -> Result<()> {
    ensure!(
        path.extension()
            .and_then(|e| e.to_str())
            .is_some_and(|v| v.eq_ignore_ascii_case("opplugin")),
        "Expected .opplugin"
    );
    let mut out = src.clone();
    out.assets.remove("preview.webp");
    out.theme.license = meta.license.trim().into();
    out.theme.kind = kind;
    match kind {
        ThemeKind::Colors => {
            let p = palette(src);
            for &key in COLORS {
                out.theme
                    .colors
                    .entry(key.into())
                    .or_insert_with(|| hex(value(p, key), true));
            }
            out.theme.controls = Controls::default();
            out.theme.icons.clear();
        }
        ThemeKind::Icons => {
            out.theme.controls = Controls::default();
            out.theme.colors.clear();
        }
        ThemeKind::Mixed | ThemeKind::Complete => {}
    }
    out.prune();
    LocalPackage::export_theme(&meta.manifest()?, &out, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn contrast_repair_keeps_background() {
        let mut src = ThemeBundle::default();
        src.theme.colors.insert("text".into(), "#121212".into());
        let bg = palette(&src).surface;
        repair(&mut src);
        assert_eq!(bg, palette(&src).surface);
        assert!(ratio(palette(&src).text, bg) >= 4.5);
    }
    #[test]
    fn all_exports_are_standalone() {
        let temp = tempfile::tempdir().unwrap();
        let mut src = ThemeBundle::default();
        src.import_icon(
            "play",
            Path::new(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/icons/openplayer-logo-transparent.svg"
            )),
            false,
        )
        .unwrap();
        let mut meta = Details::personal("My Player".into(), "GPL-3.0-only".into());
        for kind in [
            ThemeKind::Colors,
            ThemeKind::Icons,
            ThemeKind::Complete,
            ThemeKind::Mixed,
        ] {
            let path = temp.path().join(format!("{kind:?}.opplugin"));
            package(&src, &meta, kind, &path).unwrap();
            let loaded = LocalPackage::read(&path).unwrap();
            assert_eq!(loaded.theme().unwrap().unwrap().theme.kind, kind);
            assert_eq!(loaded.manifest().version, meta.version);
            meta.increment();
        }
    }
}
