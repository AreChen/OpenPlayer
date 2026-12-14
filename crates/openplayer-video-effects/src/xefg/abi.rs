use crate::native::{Provider, Session};
use anyhow::{Result, ensure};
use openplayer_plugin_sdk::{
    FrameGenerationFactor,
    native::{Call, op},
};
use std::{
    sync::OnceLock,
    time::{Duration, Instant},
};
use windows::{
    Win32::Graphics::{
        Direct3D12::{ID3D12CommandList, ID3D12CommandQueue, ID3D12Device, ID3D12Resource},
        Dxgi::{IDXGISwapChain, IDXGISwapChain4},
    },
    core::Interface,
};
#[repr(i32)]
pub(super) enum ResourceKind {
    Depth = 1,
    MotionVector = 2,
}

#[repr(i32)]
pub(super) enum Marker {
    SimulationStart = 0,
    SimulationEnd = 1,
    RenderSubmitStart = 2,
    RenderSubmitEnd = 3,
    PresentStart = 4,
    PresentEnd = 5,
}

pub(super) struct Engine {
    pub(crate) session: Session,
    multiplier: Option<FrameGenerationFactor>,
}
impl Engine {
    pub(super) fn new(runtime: &Provider, device: &ID3D12Device) -> Result<Self> {
        let mut c = Call::new(op::CREATE);
        c.device = device.as_raw();
        Ok(Self {
            session: runtime.start(c)?,
            multiplier: None,
        })
    }
    pub(super) fn swap_chain(
        &mut self,
        queue: &ID3D12CommandQueue,
        chain: &IDXGISwapChain,
        factor: FrameGenerationFactor,
    ) -> Result<IDXGISwapChain4> {
        let mut c = Call::new(op::WRAP_SWAP_CHAIN);
        c.queue = queue.as_raw();
        c.input = chain.as_raw();
        c.value = factor.multiplier();
        let chain = self.session.output(c)?;
        self.multiplier = Some(factor);
        Ok(chain)
    }
    pub(super) fn multiplier(&self) -> Option<FrameGenerationFactor> {
        self.multiplier
    }
    pub(super) fn set_multiplier(&mut self, factor: FrameGenerationFactor) -> Result<()> {
        let mut c = Call::new(op::MULTIPLIER);
        c.value = factor.multiplier();
        self.session.run(c)?;
        self.multiplier = Some(factor);
        Ok(())
    }
    pub(super) fn set_enabled(&mut self, enabled: bool) -> Result<()> {
        let mut c = Call::new(op::ENABLE);
        c.enabled = enabled as u32;
        self.session.run(c).map(drop)
    }
    pub(super) fn sleep(&self, frame: u32) -> Result<()> {
        let mut c = Call::new(op::PACE);
        c.frame = frame;
        self.session.run(c).map(drop)
    }
    pub(super) fn marker(&self, frame: u32, marker: Marker) -> Result<()> {
        let mut c = Call::new(op::MARKER);
        c.frame = frame;
        c.value = marker as u32;
        self.session.run(c).map(drop)
    }
    pub(super) fn tag_resource(
        &self,
        list: &ID3D12CommandList,
        frame: u32,
        kind: ResourceKind,
        resource: &ID3D12Resource,
        extent: [u32; 2],
    ) -> Result<()> {
        let mut c = Call::new(op::TAG_RESOURCE);
        c.frame = frame;
        c.value = kind as u32;
        c.list = list.as_raw();
        c.input = resource.as_raw();
        [c.width, c.height] = extent;
        self.session.run(c).map(drop)
    }
    pub(super) fn tag_frame(&self, frame: u32, frame_ms: f32, reset: bool) -> Result<()> {
        let mut c = Call::new(op::TAG_FRAME);
        c.frame = frame;
        c.frame_ms = frame_ms;
        c.reset = reset as u32;
        self.session.run(c).map(drop)
    }
    pub(super) fn set_present_id(&self, frame: u32) -> Result<()> {
        let mut c = Call::new(op::PRESENT_ID);
        c.frame = frame;
        self.session.run(c).map(drop)
    }
    pub(super) fn present_status(&self) -> Result<super::PresentStatus> {
        let c = self.session.run(Call::new(op::STATUS))?;
        ensure!(c.value <= 6, "Provider returned an invalid frame count");
        Ok(super::PresentStatus {
            frames_presented: c.value,
            frame_generation_result: c.result,
            generation_enabled: c.enabled != 0,
        })
    }
}
pub(super) fn trace(stage: &str) {
    if tracing_enabled() {
        eprintln!("XeMFG setup: {stage}");
    }
}

pub(super) fn trace_frame<T>(frame: u32, stage: &str, operation: impl FnOnce() -> T) -> T {
    if !tracing_enabled() {
        return operation();
    }
    let start = Instant::now();
    let result = operation();
    let elapsed = start.elapsed();
    if elapsed >= Duration::from_millis(2) {
        eprintln!("Video effects frame {frame}: {stage} took {elapsed:.2?}");
    }
    result
}

pub(super) fn tracing_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::var_os("OPENPLAYER_XEMFG_TRACE").is_some_and(|value| value == "1")
    })
}
