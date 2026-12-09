use anyhow::{Error, Result};
use libmpv2::Mpv;
use openplayer_plugin_sdk::SubtitleStyleSetting;
use serde::{Deserialize, Serialize};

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
    pub(super) ass_override: bool,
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
            ass_override: false,
        }
    }
}

impl SubtitleStyle {
    pub(super) fn validate(&self) -> Result<()> {
        self.settings().iter().try_for_each(validate)
    }

    pub(super) fn set(&mut self, setting: SubtitleStyleSetting) -> Result<()> {
        validate(&setting)?;
        match setting {
            SubtitleStyleSetting::Font { value } => self.font = value.trim().into(),
            SubtitleStyleSetting::FontSize { value } => self.font_size = value,
            SubtitleStyleSetting::Scale { value } => self.scale = value,
            SubtitleStyleSetting::LetterSpacing { value } => self.letter_spacing = value,
            SubtitleStyleSetting::Position { value } => self.position = value,
            SubtitleStyleSetting::TextColor { value } => {
                self.text_color = value.to_ascii_uppercase()
            }
            SubtitleStyleSetting::Outline { value } => self.outline = value,
            SubtitleStyleSetting::Shadow { value } => self.shadow = value,
            SubtitleStyleSetting::AssOverride { value } => self.ass_override = value,
        }
        Ok(())
    }

    pub(super) fn apply(&self, mpv: &Mpv) -> Result<()> {
        self.validate()?;
        for setting in &self.settings() {
            write_to_mpv(mpv, setting)?;
        }
        Ok(())
    }

    fn settings(&self) -> [SubtitleStyleSetting; 9] {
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
            SubtitleStyleSetting::AssOverride {
                value: self.ass_override,
            },
        ]
    }
}

fn validate(setting: &SubtitleStyleSetting) -> Result<()> {
    setting.validate().map_err(Error::msg)
}

pub(super) fn apply_setting(mpv: &Mpv, setting: &SubtitleStyleSetting) -> Result<()> {
    validate(setting)?;
    write_to_mpv(mpv, setting)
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
        SubtitleStyleSetting::AssOverride { value } => {
            mpv.set_property("sub-ass-override", if *value { "force" } else { "scale" })?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applies_and_restores_subtitle_style_in_libmpv() -> Result<()> {
        let mpv = Mpv::with_initializer(|init| {
            init.set_option("config", false)?;
            init.set_option("vo", "null")?;
            init.set_option("ao", "null")
        })?;
        let mut style = SubtitleStyle::default();
        for setting in [
            SubtitleStyleSetting::Font {
                value: "serif".into(),
            },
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
            apply_setting(&mpv, &setting)?;
            style.set(setting)?;
        }
        assert_eq!(mpv.get_property::<String>("sub-font")?, "serif");
        assert_eq!(mpv.get_property::<String>("sub-color")?, "#FFF4D264");
        assert_eq!(mpv.get_property::<String>("sub-ass-override")?, "force");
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
        assert_eq!(restored.settings(), style.settings());
        SubtitleStyle::default().apply(&mpv)?;
        assert_eq!(mpv.get_property::<String>("sub-ass-override")?, "scale");
        assert!((mpv.get_property::<f64>("sub-border-size")? - 1.65).abs() < 0.0001);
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
