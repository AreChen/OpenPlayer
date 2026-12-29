//! Windows GPU effects. The host owns window composition and calls prepare,
//! draw into the borrowed input texture, then present on the render thread.
//! Runtime leases, command queues and deferred teardown stay in this crate.
#![cfg(windows)]

mod adapters;
mod frame_generation;
mod native;
pub use native::{ApprovedModule, Capabilities};
mod nr;
mod sequence;
pub use xefg::output::OfflineProcessor;
pub use xefg::output::{OutputFrame, OutputStream};
mod source_pacing;
mod xefg;

pub use adapters::{ComputeAdapter, ComputeGpuId, ComputeGpuPreferences, compute_adapters};
pub use frame_generation::{EnhancementConfig, VerifiedInterpolator, VideoEffect};
pub use nr::{
    NR_FRAME_LIMITS, NeuralRenderingParameters, NeuralRenderingStyle, NeuralRuntimeBusy,
    VerifiedNrRuntime,
};
pub use source_pacing::SourcePacing;
pub use xefg::{EnhancementQueueStalled, NeuralRenderingFailed};
pub use xefg::{EnhancementSurface, FrameGenerationResolution, GpuTimes, PresentStatus};
