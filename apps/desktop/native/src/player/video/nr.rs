#[path = "nr/abi.rs"]
mod abi;
#[path = "nr/gpu.rs"]
mod gpu;
#[path = "nr/settings.rs"]
mod settings;

use std::{
    ffi::c_void,
    ptr::NonNull,
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use windows::Win32::Graphics::{
    Direct3D12::{ID3D12CommandQueue, ID3D12Device, ID3D12GraphicsCommandList, ID3D12Resource},
    Dxgi::{Common::DXGI_FORMAT_R8G8B8A8_UNORM, CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory4},
};

pub(in crate::player) use abi::{NeuralRuntimeBusy, VerifiedNrRuntime};
use abi::{Ngx, Parameters, scaling_ratio};
use gpu::{GuideUpload, SetupCommands, Textures};
pub(in crate::player) use settings::{
    NR_FRAME_LIMITS, NeuralRenderingParameters, NeuralRenderingStyle,
};

const INITIALIZATION_WAIT_MS: u32 = 300;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u32)]
pub(in crate::player) enum NrPreset {
    #[default]
    Standard = 1,
    Small = 2,
}

struct Frame {
    width: u32,
    height: u32,
    textures: Textures,
    params: Parameters,
    feature: NonNull<c_void>,
    reset_pending: bool,
}

pub(in crate::player) struct NrProcessor(Option<Session>);

struct Initialization {
    commands: SetupCommands,
    _upload: GuideUpload,
}

struct Session {
    frame: Option<Frame>,
    initialization: Option<Initialization>,
    ngx: Ngx,
    _runtime: Arc<VerifiedNrRuntime>,
    device: ID3D12Device,
    queue: ID3D12CommandQueue,
    preset: NrPreset,
    parameters: NeuralRenderingParameters,
}

// The vendor's parameter and feature pointers belong to this exclusive NGX session.
// Callers drain the D3D12 queue before moving the owner to a retirement thread.
unsafe impl Send for Session {}

impl NrProcessor {
    pub(in crate::player) fn new(
        runtime: Arc<VerifiedNrRuntime>,
        device: &ID3D12Device,
        queue: &ID3D12CommandQueue,
        width: u32,
        height: u32,
        preset: NrPreset,
    ) -> Result<Self> {
        validate_size(width, height)?;
        let factory: IDXGIFactory4 = unsafe { CreateDXGIFactory1() }?;
        let adapter: IDXGIAdapter1 = unsafe { factory.EnumAdapterByLuid(device.GetAdapterLuid()) }?;
        ensure!(
            unsafe { adapter.GetDesc1()?.VendorId } == 0x10de,
            "DLSS NR requires an NVIDIA adapter"
        );
        let ngx = Ngx::open(&runtime, device)?;
        let preset = runtime.preset(preset);
        let mut processor = Self(Some(Session {
            frame: None,
            initialization: None,
            ngx,
            _runtime: runtime,
            device: device.clone(),
            queue: queue.clone(),
            preset,
            parameters: NeuralRenderingParameters::default(),
        }));
        processor.resize(width, height)?;
        Ok(processor)
    }

    /// Recreate the feature after the presenter drains GPU work that uses the old dimensions.
    pub(in crate::player) fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        validate_size(width, height)?;
        self.0.as_mut().unwrap().resize(width, height)
    }

    pub(in crate::player) fn set_parameters(
        &mut self,
        parameters: NeuralRenderingParameters,
    ) -> bool {
        let session = self.0.as_mut().unwrap();
        let parameters = parameters.bounded();
        let previous = std::mem::replace(&mut session.parameters, parameters);
        previous != parameters
    }

    /// Record NR on the presentation queue's open direct list. Both resources are RGBA8 COMMON.
    pub(in crate::player) fn process(
        &mut self,
        list: &ID3D12GraphicsCommandList,
        input: &ID3D12Resource,
        reset: bool,
    ) -> Result<ID3D12Resource> {
        self.0.as_mut().unwrap().process(list, input, reset)
    }
}

impl Session {
    fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        self.wait_initialization()?;
        if self
            .frame
            .as_ref()
            .is_some_and(|frame| (frame.width, frame.height) == (width, height))
        {
            return Ok(());
        }
        self.release_frame();
        let textures = Textures::new(&self.device, width, height)?;
        let upload = GuideUpload::new(&self.device, width, height)?;
        let commands = SetupCommands::new(&self.device)?;
        textures.record_guides(&commands.list, &upload);
        let mut params = self.ngx.allocate()?;
        create_parameters(&mut params, width, height, self.preset);
        eprintln!(
            "DLSS NR: creating the runtime feature at {width}×{height} ({:?} preset)",
            self.preset
        );
        let feature = match self.ngx.create(&commands.list, &mut params) {
            Ok(feature) => feature,
            Err(error) => {
                self.ngx.destroy(params);
                return Err(error);
            }
        };
        eprintln!("DLSS NR: runtime feature returned");
        self.frame = Some(Frame {
            width,
            height,
            textures,
            params,
            feature,
            reset_pending: true,
        });
        let initialization = self.initialization.insert(Initialization {
            commands,
            _upload: upload,
        });
        if let Err(error) = initialization.commands.submit(&self.queue) {
            self.initialization = None;
            self.release_frame();
            return Err(error);
        }
        self.wait_initialization()
    }

    fn process(
        &mut self,
        list: &ID3D12GraphicsCommandList,
        input: &ID3D12Resource,
        reset: bool,
    ) -> Result<ID3D12Resource> {
        self.wait_initialization()?;
        let frame = self
            .frame
            .as_mut()
            .context("DLSS NR feature is unavailable")?;
        let description = unsafe { input.GetDesc() };
        ensure!(
            description.Format == DXGI_FORMAT_R8G8B8A8_UNORM
                && description.Width == u64::from(frame.width)
                && description.Height == frame.height,
            "DLSS NR requires same-size RGBA8 video"
        );
        if self.parameters.strength == 0 {
            frame.reset_pending = true;
            return Ok(input.clone());
        }
        frame.textures.copy_input(list, input);
        evaluation_parameters(frame, self.parameters);
        frame
            .params
            .u32(c"DLSSNR.Reset", u32::from(reset || frame.reset_pending));
        self.ngx.evaluate(list, frame.feature, &mut frame.params)?;
        frame.reset_pending = false;
        Ok(frame.textures.output.clone())
    }

    fn wait_initialization(&mut self) -> Result<()> {
        if let Some(initialization) = &mut self.initialization {
            initialization
                .commands
                .wait(&self.queue, INITIALIZATION_WAIT_MS)?;
            self.initialization = None;
            eprintln!("DLSS NR: initialization fence completed");
        }
        Ok(())
    }

    fn safe_to_release(&self) -> bool {
        self.initialization
            .as_ref()
            .is_none_or(|setup| setup.commands.safe_to_release(&self.device))
    }

    fn retire(self) {
        let owner = Arc::new(Mutex::new(Some(self)));
        let worker_owner = owner.clone();
        let worker = thread::Builder::new()
            .name("dlss-nr-retirement".into())
            .spawn(move || {
                let mut session = worker_owner.lock().unwrap().take().unwrap();
                while !session.safe_to_release() {
                    if session.wait_initialization().is_err() {
                        thread::sleep(Duration::from_millis(10));
                    }
                }
            });
        if let Err(error) = worker {
            // Keep in-flight GPU resources alive if the OS cannot start the retirement thread.
            eprintln!("Could not retire DLSS NR resources: {error}");
            std::mem::forget(owner);
        }
    }

    fn release_frame(&mut self) {
        if let Some(frame) = self.frame.take() {
            self.ngx.release(frame.feature);
            self.ngx.destroy(frame.params);
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.release_frame();
    }
}

impl Drop for NrProcessor {
    fn drop(&mut self) {
        if let Some(session) = self.0.take()
            && !session.safe_to_release()
        {
            session.retire();
        }
    }
}

fn validate_size(width: u32, height: u32) -> Result<()> {
    ensure!(
        (1..=3840).contains(&width) && (1..=2160).contains(&height),
        "DLSS NR requires video at 3840 × 2160 or smaller"
    );
    Ok(())
}

fn create_parameters(params: &mut Parameters, width: u32, height: u32, preset: NrPreset) {
    for key in [
        c"Width",
        c"DLSSNR.Width",
        c"DLSSNR.InputWidth",
        c"DLSSNR.OutputWidth",
        c"DLSSNR.Output.Width",
    ] {
        params.i32(key, width as i32);
    }
    for key in [
        c"Height",
        c"DLSSNR.Height",
        c"DLSSNR.InputHeight",
        c"DLSSNR.OutputHeight",
        c"DLSSNR.Output.Height",
    ] {
        params.i32(key, height as i32);
    }
    params.i32(c"DLSSNR.Upscaling", 0);
    params.f32(c"DLSSNR.Scale", 1.0);
    params.f32(c"DLSSNR.ScalingRatio", 1.0);
    params.u64(
        c"DLSSNRComputeScalingRatioCallback",
        scaling_ratio as *const () as u64,
    );
    params.u32(c"DLSSNR.Hint.Render.Preset", preset as u32);
    params.u32(c"PerfQualityValue", 2);
    params.i32(c"CreationNodeMask", 1);
    params.i32(c"VisibilityNodeMask", 1);
    params.i32(c"DLSS.Feature.Create.Flags", 0);
}

fn evaluation_parameters(frame: &mut Frame, controls: NeuralRenderingParameters) {
    let Frame {
        width,
        height,
        textures,
        params,
        ..
    } = frame;
    params.resource(c"DLSSNR.Color", &textures.color);
    params.resource(c"DLSSNR.Output", &textures.output);
    params.resource(c"DLSSNR.MVec", &textures.motion);
    params.resource(c"DLSSNR.Depth", &textures.depth);
    for [x, y, w, h] in [
        [
            c"DLSSNR.ColorSubrectBaseX",
            c"DLSSNR.ColorSubrectBaseY",
            c"DLSSNR.ColorSubrectWidth",
            c"DLSSNR.ColorSubrectHeight",
        ],
        [
            c"DLSSNR.OutputSubrectBaseX",
            c"DLSSNR.OutputSubrectBaseY",
            c"DLSSNR.OutputSubrectWidth",
            c"DLSSNR.OutputSubrectHeight",
        ],
        [
            c"DLSSNR.MVecSubrectBaseX",
            c"DLSSNR.MVecSubrectBaseY",
            c"DLSSNR.MVecSubrectWidth",
            c"DLSSNR.MVecSubrectHeight",
        ],
        [
            c"DLSSNR.DepthSubrectBaseX",
            c"DLSSNR.DepthSubrectBaseY",
            c"DLSSNR.DepthSubrectWidth",
            c"DLSSNR.DepthSubrectHeight",
        ],
    ] {
        params.i32(x, 0);
        params.i32(y, 0);
        params.i32(w, *width as i32);
        params.i32(h, *height as i32);
    }
    for key in [
        c"DLSSNR.MVecScaleX",
        c"DLSSNR.MVecScaleY",
        c"DLSS.Pre.Exposure",
        c"DLSS.Exposure.Scale",
    ] {
        params.f32(key, 1.0);
    }
    for key in [
        c"DLSSNR.Indicator.Invert.X.Axis",
        c"DLSSNR.Indicator.Invert.Y.Axis",
        c"DLSSNR.UICorrection",
    ] {
        params.u32(key, 0);
    }
    let strength = |percent| f32::from(percent) / 100.0;
    params.f32(c"DLSSNR.Intensity", strength(controls.strength));
    params.f32(c"DLSSNR.LocalStructureStrength", strength(controls.detail));
    params.f32(c"DLSSNR.LocalToneStrength", strength(controls.tone));
    params.f32(
        c"DLSSNR.SkinStructureStrength",
        strength(controls.skin_detail),
    );
    params.u32(c"DLSSNR.Style", controls.style as u32);
    params.u32(c"DLSSNR.UseAutoMask", u32::from(controls.skin_mask));
    params.u32(c"DLSSNR.DepthInverted", 1);
    params.u32(c"DLSSNR.Enabled", 1);
}
