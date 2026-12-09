use serde::{Deserialize, Serialize};

pub(in crate::player) const NR_FRAME_LIMITS: [u8; 6] = [10, 15, 20, 24, 30, 0];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
#[repr(u32)]
pub(in crate::player) enum NeuralRenderingStyle {
    #[default]
    Standard = 0,
    Natural = 1,
    Cinema = 2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub(in crate::player) struct NeuralRenderingParameters {
    pub strength: u8,
    pub detail: u8,
    pub tone: u8,
    pub skin_detail: u8,
    pub skin_mask: bool,
    pub style: NeuralRenderingStyle,
    pub max_fps: u8,
}

impl Default for NeuralRenderingParameters {
    fn default() -> Self {
        Self {
            strength: 75,
            detail: 100,
            tone: 100,
            skin_detail: 50,
            skin_mask: false,
            style: NeuralRenderingStyle::Standard,
            max_fps: 15,
        }
    }
}

impl NeuralRenderingParameters {
    pub(in crate::player) fn bounded(mut self) -> Self {
        self.strength = self.strength.min(100);
        self.detail = self.detail.min(100);
        self.tone = self.tone.min(100);
        self.skin_detail = self.skin_detail.min(100);
        if !NR_FRAME_LIMITS.contains(&self.max_fps) {
            self.max_fps = Self::default().max_fps;
        }
        self
    }

    pub(in crate::player) fn input_fps(self, source_fps: f32) -> f32 {
        if self.max_fps > 0 {
            source_fps.min(f32::from(self.max_fps))
        } else {
            source_fps
        }
    }
}
