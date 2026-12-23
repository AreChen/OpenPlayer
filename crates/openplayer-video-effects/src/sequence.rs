//! Fixed-depth, off-UI presentation for providers producing textures.
//! Only one input is outstanding. Resize and discontinuities drain that input.
use crate::{
    native::Provider,
    xefg::{EnhancementQueueStalled, PresentStatus},
};
use anyhow::{Context, Result, ensure};
use openplayer_plugin_sdk::{
    FrameGenerationFactor,
    native::{Call, Settings, op},
};
use std::{
    sync::mpsc::{self, Receiver, SyncSender, TryRecvError},
    thread,
    time::{Duration, Instant},
};
use windows::{
    Win32::Graphics::{
        Direct3D12::{ID3D12CommandQueue, ID3D12Device, ID3D12Resource},
        Dxgi::{DXGI_PRESENT, IDXGISwapChain4},
    },
    core::Interface,
};

struct Input {
    frame: u32,
    ms: f32,
    reset: bool,
    factor: FrameGenerationFactor,
    settings: Settings,
    size: [u32; 2],
    submitted: Instant,
    outputs: Vec<crate::xefg::output::Tap>,
}

pub(crate) struct Sequence {
    send: SyncSender<Input>,
    result: Receiver<Result<u32>>,
    pending: Option<Instant>,
    presented: u32,
    pub factor: FrameGenerationFactor,
    pub settings: Settings,
}

impl Sequence {
    pub fn new(
        runtime: &Provider,
        device: &ID3D12Device,
        queue: &ID3D12CommandQueue,
        chain: IDXGISwapChain4,
        factor: FrameGenerationFactor,
        extent: [u32; 2],
        settings: Settings,
    ) -> Result<Self> {
        let mut create = Call::new(op::CREATE);
        create.device = device.as_raw();
        create.queue = queue.as_raw();
        [create.width, create.height] = extent;
        create.value = factor.multiplier();
        create.settings = settings;
        let provider = runtime.start(create)?;
        let (send, inputs) = mpsc::sync_channel::<Input>(1);
        let (results, result) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("interpolation-present".into())
            .spawn(move || {
                while let Ok(input) = inputs.recv() {
                    let outcome = present(&provider, &chain, input);
                    let failed = outcome.is_err();
                    if results.send(outcome).is_err() || failed {
                        break;
                    }
                }
            })?;
        Ok(Self {
            send,
            result,
            pending: None,
            presented: 1,
            factor,
            settings,
        })
    }

    pub fn ready(&mut self) -> Result<bool> {
        let Some(start) = self.pending else {
            return Ok(true);
        };
        match self.result.try_recv() {
            Ok(count) => {
                self.pending = None;
                self.presented = count?;
                Ok(true)
            }
            Err(TryRecvError::Empty) if start.elapsed() < Duration::from_secs(8) => Ok(false),
            Err(TryRecvError::Empty) => Err(EnhancementQueueStalled.into()),
            Err(TryRecvError::Disconnected) => anyhow::bail!("Interpolation worker exited"),
        }
    }
    pub fn submit(
        &mut self,
        frame: u32,
        ms: f32,
        reset: bool,
        size: [u32; 2],
        outputs: Vec<crate::xefg::output::Tap>,
    ) -> Result<PresentStatus> {
        ensure!(
            ms.is_finite() && ms > 0. && self.pending.is_none(),
            "Invalid interpolation submission"
        );
        let submitted = Instant::now();
        self.send
            .try_send(Input {
                frame,
                ms,
                reset,
                size,
                submitted,
                outputs,
                factor: self.factor,
                settings: self.settings,
            })
            .map_err(|_| anyhow::anyhow!("Interpolation worker unavailable"))?;
        self.pending = Some(submitted);
        // Report the last completed batch, never count unconfirmed frames.
        Ok(PresentStatus {
            frames_presented: self.presented,
            frame_generation_result: 0,
            generation_enabled: !reset && self.presented > 1,
        })
    }
}

fn present(
    provider: &crate::native::Session,
    chain: &IDXGISwapChain4,
    input: Input,
) -> Result<u32> {
    let buffer = || unsafe { chain.GetBuffer::<ID3D12Resource>(chain.GetCurrentBackBufferIndex()) };
    let source = buffer()?;
    let mut call = Call::new(op::INTERPOLATE);
    call.input = source.as_raw();
    call.value = input.factor.multiplier();
    call.frame = input.frame;
    call.frame_ms = input.ms;
    call.reset = u32::from(input.reset);
    call.settings = input.settings;
    [call.width, call.height] = input.size;
    let count = provider.run(call)?.value;
    ensure!(
        count == 1 || (!input.reset && count == input.factor.multiplier()),
        "Invalid interpolation batch"
    );
    drop(source);
    let interval =
        Duration::from_secs_f64(f64::from(input.ms.clamp(1., 250.)) / 1000. / f64::from(count));
    let mut shown = 0;
    for i in 0..count {
        let deadline = input.submitted + interval * i;
        if i + 1 < count && Instant::now() >= deadline + interval {
            continue;
        }
        let target = buffer()?;
        let mut copy = Call::new(op::COPY_FRAME);
        copy.input = target.as_raw();
        copy.value = i;
        provider.run(copy)?;
        for tap in &input.outputs {
            tap.submit(&target, deadline, i, count);
        }
        drop(target);
        if let Some(delay) = deadline.checked_duration_since(Instant::now()) {
            thread::sleep(delay)
        }
        unsafe { chain.Present(0, DXGI_PRESENT(0)).ok() }
            .context("Present interpolated texture")?;
        shown += 1;
    }
    Ok(shown)
}
