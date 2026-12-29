use std::collections::BTreeSet;

use anyhow::{Error, Result};
use openplayer_backend_mpv::Mpv;
use openplayer_plugin_sdk::SubtitleStyleSetting;
use serde::{Deserialize, Serialize};

// Remember deliberate selections even if they equal the plain-text default
// (e.g. choosing white or removing the shadow on a styled track).
#[derive(Clone, Copy, Debug, Deserialize, Serialize, Eq, PartialEq, Ord, PartialOrd)]
#[serde(rename_all = "camelCase")]
pub(super) enum AssField {
    Font,
    FontSize,
    LetterSpacing,
    TextColor,
    Outline,
    Shadow,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct SubtitleStyle {
    pub(super) font: String,
    pub(super) font_size: f64,
    pub(super) scale: f64,
    pub(super) letter_spacing: f64,
    pub(super) position: f64,
    pub(super) text_color: String,
    pub(super) outline: f64,
    pub(super) shadow: f64,
    pub(super) background: bool,
    pub(super) background_color: String,
    pub(super) background_opacity: f64,
    pub(super) background_radius: f64,
    pub(super) background_padding: f64,
    pub(super) line_spacing: f64,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub(super) ass_edits: BTreeSet<AssField>,
}

impl Default for SubtitleStyle {
    fn default() -> Self {
        Self {
            font: "sans-serif".into(),
            font_size: 38.,
            scale: 1.,
            letter_spacing: 0.,
            position: 100.,
            text_color: "#FFFFFF".into(),
            outline: 1.65,
            shadow: 0.,
            background: false,
            background_color: "#101014".into(),
            background_opacity: 70.,
            background_radius: 8.,
            background_padding: 8.,
            line_spacing: 0.,
            ass_edits: BTreeSet::new(),
        }
    }
}

impl SubtitleStyle {
    /// A deliberate edit may equal the default but still override native ASS.
    pub(super) fn reset_field(&mut self, id: &str) -> bool {
        let defaults = Self::default();
        match id {
            "font" => {
                self.font = defaults.font;
                self.ass_edits.remove(&AssField::Font);
            }
            "fontSize" => {
                self.font_size = defaults.font_size;
                self.ass_edits.remove(&AssField::FontSize);
            }
            "scale" => {
                self.scale = defaults.scale;
            }
            "letterSpacing" => {
                self.letter_spacing = defaults.letter_spacing;
                self.ass_edits.remove(&AssField::LetterSpacing);
            }
            "position" => {
                self.position = defaults.position;
            }
            "textColor" => {
                self.text_color = defaults.text_color;
                self.ass_edits.remove(&AssField::TextColor);
            }
            "outline" => {
                self.outline = defaults.outline;
                self.ass_edits.remove(&AssField::Outline);
            }
            "shadow" => {
                self.shadow = defaults.shadow;
                self.ass_edits.remove(&AssField::Shadow);
            }
            "background" => {
                self.background = defaults.background;
            }
            "backgroundColor" => {
                self.background_color = defaults.background_color;
            }
            "backgroundOpacity" => {
                self.background_opacity = defaults.background_opacity;
            }
            "backgroundRadius" => {
                self.background_radius = defaults.background_radius;
            }
            "backgroundPadding" => {
                self.background_padding = defaults.background_padding;
            }
            "lineSpacing" => {
                self.line_spacing = defaults.line_spacing;
            }
            _ => return false,
        }
        true
    }

    pub(super) fn modified(&self, id: &str) -> bool {
        let mut restored = self.clone();
        restored.reset_field(id) && restored != *self
    }

    pub(super) fn needs_overlay(&self) -> bool {
        (self.background && self.background_opacity > 0.) || self.line_spacing != 0.
    }

    pub(super) fn validate(&self) -> Result<()> {
        self.settings().iter().try_for_each(validate)
    }

    pub(super) fn set(&mut self, setting: SubtitleStyleSetting) -> Result<()> {
        validate(&setting)?;
        match setting {
            SubtitleStyleSetting::Font { value } => {
                self.ass_edits.insert(AssField::Font);
                self.font = value.trim().into();
            }
            SubtitleStyleSetting::FontSize { value } => {
                self.ass_edits.insert(AssField::FontSize);
                self.font_size = value;
            }
            SubtitleStyleSetting::Scale { value } => self.scale = value,
            SubtitleStyleSetting::LetterSpacing { value } => {
                self.ass_edits.insert(AssField::LetterSpacing);
                self.letter_spacing = value;
            }
            SubtitleStyleSetting::Position { value } => self.position = value,
            SubtitleStyleSetting::TextColor { value } => {
                self.ass_edits.insert(AssField::TextColor);
                self.text_color = value.to_ascii_uppercase();
            }
            SubtitleStyleSetting::Outline { value } => {
                self.ass_edits.insert(AssField::Outline);
                self.outline = value;
            }
            SubtitleStyleSetting::Shadow { value } => {
                self.ass_edits.insert(AssField::Shadow);
                self.shadow = value;
            }
            SubtitleStyleSetting::Background { value } => self.background = value,
            SubtitleStyleSetting::BackgroundColor { value } => {
                self.background_color = value.to_ascii_uppercase()
            }
            SubtitleStyleSetting::BackgroundOpacity { value } => self.background_opacity = value,
            SubtitleStyleSetting::BackgroundRadius { value } => self.background_radius = value,
            SubtitleStyleSetting::BackgroundPadding { value } => self.background_padding = value,
            SubtitleStyleSetting::LineSpacing { value } => self.line_spacing = value,
            // API 2 compatibility: never switch libass to a blanket override.
            SubtitleStyleSetting::AssOverride { .. } => {}
        }
        Ok(())
    }

    pub(super) fn apply(&self, mpv: &Mpv) -> Result<()> {
        self.validate()?;
        for setting in &self.settings() {
            write_to_mpv(mpv, setting)?;
        }
        self.apply_ass(mpv)
    }

    pub(super) fn apply_change(&self, mpv: &Mpv, setting: &SubtitleStyleSetting) -> Result<()> {
        write_to_mpv(mpv, setting)?;
        self.apply_ass(mpv)
    }

    fn ass_overrides(&self) -> String {
        // Older profiles only stored the values. Infer their edits from differences
        // with the defaults, ignoring the obsolete all-or-nothing switch.
        let defaults = Self::default();
        let mut fields = Vec::new();
        if self.ass_edits.contains(&AssField::Font) || self.font != defaults.font {
            let font = self.font.replace('\\', "\\\\").replace(',', "\\,");
            fields.push(format!("FontName={font}"));
        }
        if self.ass_edits.contains(&AssField::FontSize) || self.font_size != defaults.font_size {
            fields.push(format!("FontSize={}", self.font_size));
        }
        if self.ass_edits.contains(&AssField::LetterSpacing)
            || self.letter_spacing != defaults.letter_spacing
        {
            fields.push(format!("Spacing={}", self.letter_spacing));
        }
        if self.ass_edits.contains(&AssField::TextColor) || self.text_color != defaults.text_color {
            fields.push(format!(
                "PrimaryColour={}",
                ass_color(&self.text_color, 100.)
            ));
        }
        if self.ass_edits.contains(&AssField::Outline) || self.outline != defaults.outline {
            fields.push(format!("Outline={}", self.outline));
        }
        if self.ass_edits.contains(&AssField::Shadow) || self.shadow != defaults.shadow {
            fields.push(format!("Shadow={}", self.shadow));
        }
        if self.background && self.background_opacity > 0. {
            fields.push("BorderStyle=4".into());
            fields.push(format!(
                "BackColour={}",
                ass_color(&self.background_color, self.background_opacity)
            ));
        }
        fields.join(",")
    }

    fn apply_ass(&self, mpv: &Mpv) -> Result<()> {
        const OPTION: &str = "sub-ass-style-overrides";
        let overrides = self.ass_overrides();
        if mpv.get_property::<String>(OPTION)? == overrides {
            return Ok(());
        }
        // A decoder rebuild can drop overlapping embedded events on a paused
        // frame. Refresh that frame only if active text was actually lost.
        let before = (mpv.get_property::<bool>("pause").unwrap_or(false)
            && matches!(
                mpv.get_property::<String>("current-tracks/sub/codec")
                    .as_deref(),
                Ok("ass" | "ssa")
            )
            && !mpv
                .get_property::<bool>("current-tracks/sub/external")
                .unwrap_or(true)
            && mpv.get_property::<bool>("seekable").unwrap_or(false)
            && !mpv.get_property::<bool>("seeking").unwrap_or(true))
        .then(|| mpv.get_property::<String>("sub-text").unwrap_or_default());
        mpv.set_property(OPTION, overrides.as_str())?;
        if let Some(text) = before
            && text.len()
                > mpv
                    .get_property::<String>("sub-text")
                    .unwrap_or_default()
                    .len()
        {
            let _ = mpv.command("seek", &["0", "relative+exact"]);
        }
        Ok(())
    }

    fn settings(&self) -> [SubtitleStyleSetting; 14] {
        [
            SubtitleStyleSetting::Font {
                value: self.font.clone(),
            },
            SubtitleStyleSetting::FontSize {
                value: self.font_size,
            },
            SubtitleStyleSetting::Scale { value: self.scale },
            SubtitleStyleSetting::LetterSpacing {
                value: self.letter_spacing,
            },
            SubtitleStyleSetting::Position {
                value: self.position,
            },
            SubtitleStyleSetting::TextColor {
                value: self.text_color.clone(),
            },
            SubtitleStyleSetting::Outline {
                value: self.outline,
            },
            SubtitleStyleSetting::Shadow { value: self.shadow },
            SubtitleStyleSetting::Background {
                value: self.background,
            },
            SubtitleStyleSetting::BackgroundColor {
                value: self.background_color.clone(),
            },
            SubtitleStyleSetting::BackgroundOpacity {
                value: self.background_opacity,
            },
            SubtitleStyleSetting::BackgroundRadius {
                value: self.background_radius,
            },
            SubtitleStyleSetting::BackgroundPadding {
                value: self.background_padding,
            },
            SubtitleStyleSetting::LineSpacing {
                value: self.line_spacing,
            },
        ]
    }
}

fn validate(setting: &SubtitleStyleSetting) -> Result<()> {
    setting.validate().map_err(Error::msg)
}

// ASS encodes transparency and BGR, the editor stores opacity and RGB.
fn ass_color(rgb: &str, opacity: f64) -> String {
    let alpha = ((100. - opacity) * 255. / 100.).round() as u8;
    format!("&H{alpha:02X}{}{}{}", &rgb[5..7], &rgb[3..5], &rgb[1..3])
}

fn write_to_mpv(mpv: &Mpv, setting: &SubtitleStyleSetting) -> Result<()> {
    match setting {
        SubtitleStyleSetting::Font { value } => mpv.set_property("sub-font", value.trim())?,
        SubtitleStyleSetting::FontSize { value } => mpv.set_property("sub-font-size", *value)?,
        SubtitleStyleSetting::Scale { value } => mpv.set_property("sub-scale", *value)?,
        SubtitleStyleSetting::LetterSpacing { value } => mpv.set_property("sub-spacing", *value)?,
        SubtitleStyleSetting::Position { value } => mpv.set_property("sub-pos", *value)?,
        SubtitleStyleSetting::TextColor { value } => {
            mpv.set_property("sub-color", value.as_str())?
        }
        // mpv also calls this sub-outline-size. The alias supports older Linux libmpv releases.
        SubtitleStyleSetting::Outline { value } => mpv.set_property("sub-border-size", *value)?,
        SubtitleStyleSetting::Shadow { value } => mpv.set_property("sub-shadow-offset", *value)?,
        SubtitleStyleSetting::LineSpacing { value } => {
            mpv.set_property("sub-ass-line-spacing", *value)?
        }
        // Background geometry for plain text belongs to the shared overlay.
        SubtitleStyleSetting::Background { .. }
        | SubtitleStyleSetting::BackgroundColor { .. }
        | SubtitleStyleSetting::BackgroundOpacity { .. }
        | SubtitleStyleSetting::BackgroundRadius { .. }
        | SubtitleStyleSetting::BackgroundPadding { .. }
        | SubtitleStyleSetting::AssOverride { .. } => (),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resetting_a_single_ass_property_leaves_every_other_edit_intact() {
        let mut style = SubtitleStyle::default();
        style
            .set(SubtitleStyleSetting::TextColor {
                value: "#FFFFFF".into(),
            })
            .unwrap();
        style
            .set(SubtitleStyleSetting::FontSize { value: 46. })
            .unwrap();
        assert!(style.modified("textColor"));
        assert!(style.reset_field("textColor"));
        assert!(!style.modified("textColor"));
        assert!(!style.ass_overrides().contains("PrimaryColour"));
        assert!(style.ass_overrides().contains("FontSize=46"));
        assert!(!style.reset_field("unknown"));
    }

    #[test]
    fn applies_and_restores_subtitle_style_in_libmpv() -> Result<()> {
        let mpv = Mpv::with_initializer(|init| {
            init.set_option("config", false)?;
            init.set_option("vo", "null")?;
            init.set_option("ao", "null")
        })?;
        // libmpv 0.37 defaults to "yes", newer builds default to "scale".
        // Editing a field and resetting must both leave this mode untouched.
        let native_mode = mpv.get_property::<String>("sub-ass-override")?;
        assert!(matches!(native_mode.as_str(), "yes" | "scale"));
        let mut style = SubtitleStyle::default();
        for setting in [
            SubtitleStyleSetting::Font {
                value: "serif".into(),
            },
            SubtitleStyleSetting::Background { value: true },
            SubtitleStyleSetting::BackgroundColor {
                value: "#aabbcc".into(),
            },
            SubtitleStyleSetting::BackgroundOpacity { value: 46. },
            SubtitleStyleSetting::BackgroundPadding { value: 6.3 },
            SubtitleStyleSetting::BackgroundRadius { value: 8.5 },
            SubtitleStyleSetting::LineSpacing { value: 1.7 },
            SubtitleStyleSetting::FontSize { value: 54. },
            SubtitleStyleSetting::Scale { value: 1.5 },
            SubtitleStyleSetting::LetterSpacing { value: -1. },
            SubtitleStyleSetting::Position { value: 90. },
            SubtitleStyleSetting::TextColor {
                value: "#f4d264".into(),
            },
            SubtitleStyleSetting::Outline { value: 2.5 },
            SubtitleStyleSetting::Shadow { value: 1. },
            SubtitleStyleSetting::AssOverride { value: true },
        ] {
            style.set(setting.clone())?;
            style.apply_change(&mpv, &setting)?;
        }
        assert_eq!(mpv.get_property::<String>("sub-font")?, "serif");
        assert_eq!(mpv.get_property::<String>("sub-color")?, "#FFF4D264");
        assert_eq!(mpv.get_property::<String>("sub-ass-override")?, native_mode);
        assert_eq!(
            mpv.get_property::<String>("sub-ass-style-overrides")?,
            "FontName=serif,FontSize=54,Spacing=-1,PrimaryColour=&H0064D2F4,Outline=2.5,Shadow=1,BorderStyle=4,BackColour=&H8ACCBBAA"
        );
        for (property, expected) in [
            ("sub-font-size", 54.),
            ("sub-scale", 1.5),
            ("sub-spacing", -1.),
            ("sub-pos", 90.),
            ("sub-border-size", 2.5),
            ("sub-shadow-offset", 1.),
        ] {
            assert!((mpv.get_property::<f64>(property)? - expected).abs() < 0.0001);
        }
        let restored = serde_json::from_str::<SubtitleStyle>(&serde_json::to_string(&style)?)?;
        assert_eq!(restored, style);
        SubtitleStyle::default().apply(&mpv)?;
        assert_eq!(mpv.get_property::<String>("sub-ass-override")?, native_mode);
        assert_eq!(mpv.get_property::<String>("sub-ass-style-overrides")?, "");
        assert_eq!(mpv.get_property::<f64>("sub-ass-line-spacing")?, 0.);
        assert!((mpv.get_property::<f64>("sub-border-size")? - 1.65).abs() < 0.0001);
        Ok(())
    }

    #[test]
    fn ass_edits_are_independent_and_survive_reload() -> Result<()> {
        let mut style: SubtitleStyle = serde_json::from_str(r#"{"assOverride":true}"#)?;
        assert_eq!(style, SubtitleStyle::default());
        assert_eq!(style.ass_overrides(), "");
        style.set(SubtitleStyleSetting::TextColor {
            value: "#ffffff".into(),
        })?;
        assert_eq!(style.ass_overrides(), "PrimaryColour=&H00FFFFFF");
        style.set(SubtitleStyleSetting::Shadow { value: 0. })?;
        style.set(SubtitleStyleSetting::Scale { value: 1.25 })?;
        style.set(SubtitleStyleSetting::AssOverride { value: false })?;
        let restored: SubtitleStyle = serde_json::from_str(&serde_json::to_string(&style)?)?;
        assert_eq!(
            restored.ass_overrides(),
            "PrimaryColour=&H00FFFFFF,Shadow=0"
        );
        let legacy: SubtitleStyle = serde_json::from_str(r#"{"fontSize":52,"assOverride":false}"#)?;
        assert_eq!(legacy.ass_overrides(), "FontSize=52");
        Ok(())
    }

    #[test]
    #[ignore = "requires ffmpeg with the Matroska muxer and a system font"]
    fn preserves_overlapping_ass_events_on_edit_and_reset() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let ass = temp.path().join("style.ass");
        let video = temp.path().join("test.mkv");
        std::fs::write(&ass, include_str!("subtitle_style/test.ass"))?;
        let status = std::process::Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=0x202020:s=640x360:r=5:d=10",
                "-i",
            ])
            .arg(&ass)
            .args(["-c:v", "ffv1", "-c:s", "ass", "-disposition:s:0", "default"])
            .arg(&video)
            .status()?;
        assert!(status.success());
        let mpv = Mpv::with_initializer(|init| {
            init.set_option("config", false)?;
            init.set_option("vo", "null")?;
            init.set_option("ao", "null")?;
            init.set_option("sub-auto", "no")?;
            init.set_option("vd-lavc-threads", 1i64)?;
            init.set_option("pause", true)
        })?;
        // mpv can expose the updated text before the new frame is visible.
        let green =
            |im: &image::RgbImage| im.pixels().any(|p| p[1] > 200 && p[2] < 40 && p[0] < 40);
        let blue = |im: &image::RgbImage| im.pixels().any(|p| p[2] > 200 && p[1] < 40);
        let capture = |name: &str, ready: fn(&image::RgbImage) -> bool| -> Result<_> {
            let path = temp.path().join(format!("{name}.png"));
            for _ in 0..20 {
                std::thread::sleep(std::time::Duration::from_millis(30));
                let text = mpv.get_property::<String>("sub-text").unwrap_or_default();
                if text.contains("Corner FX")
                    && text.contains("Hello World")
                    && !mpv.get_property::<bool>("seeking").unwrap_or(true)
                    && mpv
                        .command("screenshot-to-file", &[path.to_str().unwrap(), "subtitles"])
                        .is_ok()
                {
                    let frame = image::open(&path)?.into_rgb8();
                    // A paused seek can briefly return a neutral decoder surface.
                    if frame.get_pixel(0, 0)[0] < 50 && ready(&frame) {
                        return Ok(frame);
                    }
                }
            }
            anyhow::bail!(
                "ASS frame did not update at {name}: {:?}",
                mpv.get_property::<String>("sub-text")
            )
        };
        mpv.command("loadfile", &[video.to_str().unwrap()])?;
        capture("loaded", green)?;
        for source in ["embedded", "external"] {
            if source == "external" {
                mpv.command("sub-add", &[ass.to_str().unwrap(), "select"])?;
            }
            let original = capture(&format!("{source}-before"), green)?;
            let mut style = SubtitleStyle::default();
            let color = SubtitleStyleSetting::TextColor {
                value: "#0000FF".into(),
            };
            style.set(color.clone())?;
            style.apply_change(&mpv, &color)?;
            let changed = capture(&format!("{source}-color"), blue)?;
            let top =
                |im: &image::RgbImage| image::imageops::crop_imm(im, 0, 0, 640, 180).to_image();
            assert!(top(&original).pixels().any(|p| p[0] > 200 && p[1] > 200));
            assert!(top(&original) == top(&changed));
            SubtitleStyle::default().apply(&mpv)?;
            let after = capture(&format!("{source}-reset"), green)?;
            assert!(after == original, "{source} reset changed pixels");
        }
        Ok(())
    }

    #[test]
    fn validates_stored_styles_before_applying() -> Result<()> {
        let invalid: SubtitleStyle = serde_json::from_str(r#"{"fontSize":1000}"#)?;
        assert!(invalid.validate().is_err());
        let mut style = SubtitleStyle::default();
        assert!(
            style
                .set(SubtitleStyleSetting::TextColor {
                    value: "tomato".into()
                })
                .is_err()
        );
        assert_eq!(style.text_color, "#FFFFFF");
        Ok(())
    }
}
