use super::{
    adapters::{ComputeGpuPreferences, ComputeGpuUnavailable},
    nr::VerifiedNrRuntime,
    xefg::FrameGenerationResolution,
};
use openplayer_plugin_sdk::FrameGenerationFactor;
use std::sync::Arc;
pub type VerifiedInterpolator = super::native::Provider;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum VideoEffect {
    FrameGeneration,
    NeuralRendering,
}

impl VideoEffect {
    pub fn runtime_folder(self) -> &'static str {
        match self {
            Self::FrameGeneration => "xefg",
            Self::NeuralRendering => "dlssnr",
        }
    }

    pub fn failed(error: &anyhow::Error) -> Option<Self> {
        error
            .downcast_ref::<ComputeGpuUnavailable>()
            .map(|error| error.0)
            .or_else(|| {
                error
                    .is::<super::xefg::NeuralRenderingFailed>()
                    .then_some(Self::NeuralRendering)
            })
    }

    pub fn queue_stalled(error: &anyhow::Error) -> bool {
        error.is::<super::xefg::EnhancementQueueStalled>()
    }

    pub fn unavailable(self) -> impl std::error::Error + Send + Sync + 'static {
        ComputeGpuUnavailable(self)
    }
}

#[derive(Clone, Default)]
pub struct EnhancementConfig {
    pub frame_generation: Option<(Arc<VerifiedInterpolator>, FrameGenerationFactor)>,
    pub interpolation_settings: openplayer_plugin_sdk::native::Settings,
    pub frame_generation_resolution: FrameGenerationResolution,
    pub neural_rendering: Option<Arc<VerifiedNrRuntime>>,
    pub gpus: ComputeGpuPreferences,
}

impl EnhancementConfig {
    pub fn frame_generation(&self) -> Option<(&VerifiedInterpolator, FrameGenerationFactor)> {
        self.frame_generation
            .as_ref()
            .map(|(runtime, factor)| (runtime.as_ref(), *factor))
    }

    pub fn neural_rendering(&self) -> Option<&Arc<VerifiedNrRuntime>> {
        self.neural_rendering.as_ref()
    }

    /// Composed effects can only supply outputs supported by every active stage.
    pub fn supports_output(&self, usage: u32) -> bool {
        (self.frame_generation.is_some() || self.neural_rendering.is_some())
            && self
                .frame_generation()
                .is_none_or(|(p, _)| p.outputs & usage == usage)
            && self
                .neural_rendering()
                .is_none_or(|p| p.outputs & usage == usage)
    }

    pub fn contains(&self, effect: VideoEffect) -> bool {
        match effect {
            VideoEffect::FrameGeneration => self.frame_generation.is_some(),
            VideoEffect::NeuralRendering => self.neural_rendering.is_some(),
        }
    }
}

impl EnhancementConfig {
    pub fn same_runtimes(&self, other: &Self) -> bool {
        if self.gpus != other.gpus {
            return false;
        }
        let frame_generation = match (&self.frame_generation, &other.frame_generation) {
            (Some((left, _)), Some((right, _))) => Arc::ptr_eq(left, right),
            (None, None) => true,
            _ => false,
        };
        frame_generation
            && match (&self.neural_rendering, &other.neural_rendering) {
                (Some(left), Some(right)) => Arc::ptr_eq(left, right),
                (None, None) => true,
                _ => false,
            }
    }
}
