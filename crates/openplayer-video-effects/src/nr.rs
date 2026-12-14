mod settings;
use super::native::{Provider, Session};
use anyhow::{Result, ensure};
use openplayer_plugin_sdk::native::{Call, op};
pub use settings::{NR_FRAME_LIMITS, NeuralRenderingParameters, NeuralRenderingStyle};
use windows::{
    Win32::Graphics::{
        Direct3D12::{ID3D12CommandQueue, ID3D12Device, ID3D12GraphicsCommandList, ID3D12Resource},
        Dxgi::Common::DXGI_FORMAT_R8G8B8A8_UNORM,
    },
    core::Interface,
};

pub type VerifiedNrRuntime = Provider;
#[derive(Debug)]
pub struct NeuralRuntimeBusy;
impl std::fmt::Display for NeuralRuntimeBusy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("The filter is still retiring a previous session")
    }
}
impl std::error::Error for NeuralRuntimeBusy {}

pub(super) struct NrProcessor {
    pub(crate) session: Session,
    extent: [u32; 2],
    parameters: NeuralRenderingParameters,
    frame: u32,
}
impl NrProcessor {
    pub(super) fn new(
        runtime: &Provider,
        device: &ID3D12Device,
        queue: &ID3D12CommandQueue,
        width: u32,
        height: u32,
    ) -> Result<Self> {
        let mut c = Call::new(op::CREATE);
        c.device = device.as_raw();
        c.queue = queue.as_raw();
        c.width = width;
        c.height = height;
        Ok(Self {
            session: runtime.start(c)?,
            extent: [width, height],
            parameters: Default::default(),
            frame: 0,
        })
    }
    pub(super) fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        if self.extent != [width, height] {
            let mut c = Call::new(op::RESIZE);
            c.width = width;
            c.height = height;
            self.session.run(c)?;
            self.extent = [width, height];
        }
        Ok(())
    }
    pub(super) fn set_parameters(&mut self, parameters: NeuralRenderingParameters) -> bool {
        let parameters = parameters.bounded();
        std::mem::replace(&mut self.parameters, parameters) != parameters
    }
    pub(super) fn process(
        &mut self,
        list: &ID3D12GraphicsCommandList,
        input: &ID3D12Resource,
        reset: bool,
    ) -> Result<ID3D12Resource> {
        let p = self.parameters;
        let mut c = Call::new(op::PROCESS);
        c.list = list.as_raw();
        c.input = input.as_raw();
        c.reset = reset as u32;
        [c.width, c.height] = self.extent;
        self.frame = self.frame.wrapping_add(1);
        c.frame = self.frame;
        c.parameters = [
            p.strength,
            p.detail,
            p.tone,
            p.skin_detail,
            p.skin_mask as u8,
            p.style as u8,
            p.max_fps,
            u8::from(p.strength == 0),
        ];
        let output: ID3D12Resource = self.session.output(c)?;
        let desc = unsafe { output.GetDesc() };
        ensure!(
            desc.Format == DXGI_FORMAT_R8G8B8A8_UNORM
                && desc.Width == self.extent[0] as u64
                && desc.Height == self.extent[1],
            "Invalid filter output"
        );
        Ok(output)
    }
}
