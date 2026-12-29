use anyhow::Result;
use openplayer_backend_mpv::Mpv;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Mapping {
    #[default]
    Auto,
    Reinhard,
    Hable,
}
impl Mapping {
    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Reinhard => "reinhard",
            Self::Hable => "hable",
        }
    }
}

pub(super) const CHANNELS: [&str; 6] = [
    "brightness",
    "contrast",
    "saturation",
    "hue",
    "gamma",
    "sharpen",
];

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Picture {
    pub levels: [i32; 6],
    pub sdr_only: bool,
    pub mapping: Mapping,
}

impl Picture {
    pub fn restore(value: Option<&String>) -> Self {
        let mut settings: Self = value
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or_default();
        for (i, level) in settings.levels.iter_mut().enumerate() {
            *level = (*level).clamp(Self::min(i), 100);
        }
        settings
    }
    pub fn min(index: usize) -> i32 {
        if CHANNELS[index] == "sharpen" {
            0
        } else {
            -100
        }
    }

    fn apply(self, mpv: &Mpv, prev: Self) -> Result<()> {
        for (index, key) in CHANNELS.iter().enumerate() {
            let value = self.levels[index];
            if value != prev.levels[index] {
                let text = if *key == "sharpen" {
                    (value as f64 / 100.).to_string()
                } else {
                    value.to_string()
                };
                mpv.set_property(key, text.as_str())?;
            }
        }
        if self.mapping != prev.mapping {
            mpv.set_property("tone-mapping", self.mapping.name())?;
        }
        Ok(())
    }

    pub fn apply_changes(self, mpv: &Mpv, prev: Self) -> Result<()> {
        if let Err(error) = self.apply(mpv, prev) {
            let _ = prev.apply(mpv, self);
            return Err(error);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_preferences_and_mpv_round_trip() -> Result<()> {
        let mut pic = Picture::restore(Some(
            &r#"{"levels":[-201,104,2,3,4,-5],"sdrOnly":true,"mapping":"hable"}"#.to_string(),
        ));
        assert_eq!(pic.levels, [-100, 100, 2, 3, 4, 0]);
        assert!(pic.sdr_only);
        pic.levels[5] = 40;
        assert_eq!(pic, Picture::restore(Some(&serde_json::to_string(&pic)?)));
        let mpv = openplayer_backend_mpv::create_player()?;
        pic.apply_changes(&mpv, Picture::default())?;
        assert_eq!(mpv.get_property::<i64>("brightness")?, -100);
        assert_eq!(mpv.get_property::<String>("tone-mapping")?, "hable");
        assert!((mpv.get_property::<f64>("sharpen")? - 0.4).abs() < 0.001);
        Picture::default().apply_changes(&mpv, pic)?;
        assert_eq!(mpv.get_property::<i64>("contrast")?, 0);
        Ok(())
    }
}
