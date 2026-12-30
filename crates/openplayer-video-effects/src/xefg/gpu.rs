use std::{
    mem::ManuallyDrop,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    time::Instant,
};

use anyhow::{Context, Result, anyhow, ensure};
use windows::{
    Win32::{
        Foundation::{GENERIC_ALL, HANDLE, LUID, WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT},
        Graphics::{
            Direct3D::D3D_FEATURE_LEVEL_11_0,
            Direct3D11::{
                D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_RESOURCE_MISC_SHARED,
                D3D11_RESOURCE_MISC_SHARED_NTHANDLE, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
                ID3D11Device, ID3D11Device5, ID3D11DeviceContext, ID3D11DeviceContext4,
                ID3D11Fence, ID3D11Texture2D,
            },
            Direct3D12::{
                D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_COMMAND_QUEUE_DESC,
                D3D12_DESCRIPTOR_HEAP_DESC, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, D3D12_FENCE_FLAG_NONE,
                D3D12_FENCE_FLAG_SHARED, D3D12_HEAP_FLAG_NONE, D3D12_HEAP_PROPERTIES,
                D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_BARRIER, D3D12_RESOURCE_BARRIER_0,
                D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
                D3D12_RESOURCE_DESC, D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, D3D12_RESOURCE_STATE_COMMON,
                D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET,
                D3D12_RESOURCE_STATES, D3D12_RESOURCE_TRANSITION_BARRIER, D3D12CreateDevice,
                ID3D12CommandAllocator, ID3D12CommandQueue, ID3D12DescriptorHeap, ID3D12Device,
                ID3D12Fence, ID3D12GraphicsCommandList, ID3D12Resource,
            },
            Dxgi::{
                Common::{
                    DXGI_FORMAT, DXGI_FORMAT_R16G16_FLOAT, DXGI_FORMAT_R32_FLOAT, DXGI_SAMPLE_DESC,
                },
                DXGI_SHARED_RESOURCE_READ, DXGI_SHARED_RESOURCE_WRITE, IDXGIAdapter, IDXGIDevice,
                IDXGIFactory2, IDXGIFactory4, IDXGIResource1,
            },
        },
        System::Threading::{CreateEventW, WaitForSingleObject},
    },
    core::{Interface, PCWSTR},
};

use super::{EnhancementQueueStalled, NeuralRenderingFailed, STALL_LIMIT, trace, trace_frame};

#[path = "transfer.rs"]
pub(super) mod transfer;

use transfer::{CrossAdapterCopy, cross_adapter_fence, local_video_texture};

pub(super) const COLOR_FORMAT: DXGI_FORMAT =
    windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R8G8B8A8_UNORM;
const COMMAND_SLOT_COUNT: usize = 3;

struct CommandSlot {
    allocator: ID3D12CommandAllocator,
    completion: u64,
    timed: bool,
}

struct SourceSubmission {
    ready: Option<u64>,
    transferred: Option<u64>,
    processed: Option<u64>,
    released: u64,
    submitted: Instant,
}

pub(super) struct Gpu {
    pub(super) device: ID3D12Device,
    pub(super) adapter_vendor: u32,
    device11: ID3D11Device,
    source_device: ID3D12Device,
    neural_device: Option<ID3D12Device>,
    immediate: ID3D11DeviceContext,
    context11: ID3D11DeviceContext4,
    source_fence11: ID3D11Fence,
    source_fence: ID3D12Fence,
    source_value: u64,
    staged: Option<u64>,
    source: Option<SourceSubmission>,
    copy_source: Option<ID3D12Resource>,
    capture: Option<Commands>,
    presentation: Commands,
    processing: Option<Commands>,
}

struct Commands {
    device: ID3D12Device,
    label: &'static str,
    profile: bool,
    clock: Option<super::timing::Clock>,
    queue: ID3D12CommandQueue,
    fence: ID3D12Fence,
    peer_fence: Option<ID3D12Fence>,
    last_signal: u64,
    list: ID3D12GraphicsCommandList,
    slots: Vec<CommandSlot>,
    slot_index: usize,
    retirement_event: Option<OwnedHandle>,
}

impl Gpu {
    pub(super) fn new(
        device11: &ID3D11Device,
        immediate: &ID3D11DeviceContext,
        separate_neural_processing: bool,
        [presentation_adapter, neural_adapter]: [Option<LUID>; 2],
    ) -> Result<(Self, IDXGIFactory2)> {
        let dxgi: IDXGIDevice = device11.cast()?;
        let source_adapter = unsafe { dxgi.GetAdapter()? };
        let factory: IDXGIFactory4 = unsafe { source_adapter.GetParent()? };
        let source_luid = unsafe { source_adapter.GetDesc()?.AdapterLuid };
        let presentation_luid = presentation_adapter.unwrap_or(source_luid);
        let present_adapter = if presentation_luid == source_luid {
            source_adapter.clone()
        } else {
            unsafe { factory.EnumAdapterByLuid::<IDXGIAdapter>(presentation_luid) }
                .context("find the selected video presentation GPU")?
        };
        let present_desc = unsafe { present_adapter.GetDesc()? };
        trace("open D3D12 on the original D3D11 video adapter");
        let source_device = create_device(&source_adapter)
            .context("create the D3D12 device on the original video GPU")?;
        let device = if presentation_luid == source_luid {
            source_device.clone()
        } else {
            trace("open D3D12 on the selected presentation adapter");
            create_device(&present_adapter).context("create the selected presentation device")?
        };
        let neural_luid = neural_adapter.unwrap_or(presentation_luid);
        let neural_device = separate_neural_processing
            .then(|| match neural_luid {
                luid if luid == presentation_luid => Ok(device.clone()),
                luid if luid == source_luid => Ok(source_device.clone()),
                luid => {
                    let adapter: IDXGIAdapter = unsafe { factory.EnumAdapterByLuid(luid) }
                        .context("find the selected neural rendering GPU")?;
                    trace("open D3D12 on the selected neural rendering adapter");
                    create_device(&adapter).context("create the selected neural rendering device")
                }
            })
            .transpose()
            .context(NeuralRenderingFailed)?;
        trace("create the presentation command queue");
        let presentation =
            Commands::new(&device, None, "presentation").context("create presentation queue")?;
        let processing = neural_device
            .as_ref()
            .map(|neural_device| {
                trace("create the neural rendering command queue and completion fence");
                let peer = (neural_luid != presentation_luid).then_some(&device);
                Commands::new(neural_device, peer, "NR")
                    .context("create neural rendering queue and fence")
            })
            .transpose()
            .context(NeuralRenderingFailed)?;
        let input_device = neural_device.as_ref().unwrap_or(&device);
        let capture = (unsafe { input_device.GetAdapterLuid() } != source_luid)
            .then(|| {
                trace("create the cross-adapter source copy queue and completion fence");
                Commands::new(&source_device, Some(input_device), "transfer")
                    .context("create cross-adapter video source queue and fence")
            })
            .transpose();
        let capture = if separate_neural_processing {
            capture.context(NeuralRenderingFailed)?
        } else {
            capture?
        };
        trace("open the D3D11 source completion fence on its D3D12 device");
        let source_fence: ID3D12Fence =
            unsafe { source_device.CreateFence(0, D3D12_FENCE_FLAG_SHARED)? };
        let handle = unsafe {
            OwnedHandle::from_raw_handle(
                source_device
                    .CreateSharedHandle(&source_fence, None, GENERIC_ALL.0, PCWSTR::null())?
                    .0,
            )
        };
        let device5: ID3D11Device5 = device11.cast().context("D3D11 shared fences unavailable")?;
        let mut source_fence11 = None;
        unsafe { device5.OpenSharedFence(HANDLE(handle.as_raw_handle()), &mut source_fence11) }
            .context("open the D3D11 source fence")?;
        let source_fence11 = source_fence11.context("missing D3D11 source fence")?;
        Ok((
            Self {
                device,
                adapter_vendor: present_desc.VendorId,
                device11: device11.clone(),
                source_device,
                neural_device,
                immediate: immediate.clone(),
                context11: immediate.cast()?,
                source_fence11,
                source_fence,
                source_value: 0,
                staged: None,
                source: None,
                copy_source: None,
                capture,
                presentation,
                processing,
            },
            factory.cast()?,
        ))
    }

    pub(super) fn presentation_queue(&self) -> &ID3D12CommandQueue {
        &self.presentation.queue
    }

    pub(super) fn neural_queue(&self) -> &ID3D12CommandQueue {
        &self.processing.as_ref().unwrap_or(&self.presentation).queue
    }

    pub(super) fn neural_device(&self) -> &ID3D12Device {
        self.neural_device.as_ref().unwrap_or(&self.device)
    }

    pub(super) fn prepare_input(&mut self, frame_generation: bool) -> Result<bool> {
        let Some(source) = &self.source else {
            return Ok(true);
        };
        // Poll the effect fence so playback and the native UI continue while the GPU is busy.
        let completed = self.presentation.completed()?;
        if completed >= source.released {
            return Ok(true);
        }
        if source.submitted.elapsed() < STALL_LIMIT {
            return Ok(false);
        }
        if let Some(expected) = source.ready {
            let rendered = unsafe { self.source_fence.GetCompletedValue() };
            ensure!(rendered != u64::MAX, "D3D11 video source device removed");
            if rendered < expected {
                return Err(anyhow!(
                    "D3D11 source rendering did not complete within one second (fence {rendered}, expected {expected})"
                ))
                .context(EnhancementQueueStalled);
            }
        }
        if let (Some(expected), Some(capture)) = (source.transferred, &self.capture) {
            let consumed = capture.completed()?;
            if consumed < expected {
                let error = anyhow!(
                    "the cross-adapter source copy did not complete within one second (fence {consumed}, expected {expected})"
                )
                .context(EnhancementQueueStalled);
                return Err(if self.processing.is_some() {
                    error.context(NeuralRenderingFailed)
                } else {
                    error
                });
            }
        }
        if let (Some(expected), Some(processing)) = (source.processed, &self.processing) {
            let processed = processing.completed().context(NeuralRenderingFailed)?;
            if processed < expected {
                return Err(anyhow!(
                    "D3D12 neural rendering did not complete within one second (fence {processed}, expected {expected})"
                )).context(EnhancementQueueStalled).context(NeuralRenderingFailed);
            }
        }
        if !frame_generation {
            return Err(anyhow!(
                "DLSS NR did not complete within one second (fence {completed}, expected {})",
                source.released
            ))
            .context(EnhancementQueueStalled)
            .context(NeuralRenderingFailed);
        }
        Err(anyhow!(
            "Interpolation D3D12 source copy did not complete within one second (fence {completed}, expected {})",
            source.released
        )).context(EnhancementQueueStalled)
    }

    pub(super) fn copy_input(
        &mut self,
        frame: u32,
        textures: &FrameTextures,
        cached: Option<&ID3D12Resource>,
        back_buffer: &ID3D12Resource,
        tag: impl FnOnce(&ID3D12GraphicsCommandList) -> Result<()>,
        evaluate: Option<impl FnOnce(&ID3D12GraphicsCommandList) -> Result<ID3D12Resource>>,
    ) -> Result<Option<ID3D12Resource>> {
        let needs_source = evaluate.is_some() || cached.is_none();
        let transmit_source = needs_source && textures.source_transfer.is_some();
        let execute_processing = self.processing.is_some() && evaluate.is_some();
        if transmit_source {
            let transfer = textures.source_transfer.as_ref().unwrap();
            self.capture
                .as_mut()
                .context("missing cross-adapter source queue")?
                .record(|list| {
                    transfer.send(list, &textures.shared);
                    Ok(())
                })?;
        }
        let processing = self.processing.as_mut();
        let enhanced = self.presentation.record(|list| {
            trace_frame(frame, "tag interpolation resources", || tag(list))?;
            let enhanced = evaluate
                .map(|evaluate| {
                    let filter = |list: &ID3D12GraphicsCommandList| {
                        textures.receive_neural_input(list);
                        let output =
                            trace_frame(frame, "record DLSS NR evaluation", || evaluate(list))?;
                        if let Some(transfer) = &textures.neural_transfer {
                            transfer.send(list, &output);
                        }
                        Ok(output)
                    };
                    match processing {
                        Some(processing) => processing.record(filter),
                        None => filter(list),
                    }
                })
                .transpose()
                .context(NeuralRenderingFailed)?;
            textures.copy_to_back_buffer(list, back_buffer, enhanced.as_ref().or(cached));
            Ok(enhanced)
        })?;
        // The neural processor can retire independently after its queue drains.
        // Keep the source resource alive for an outstanding presentation copy.
        self.copy_source = enhanced.as_ref().or(cached).cloned();
        let ready = self.staged.take();
        ensure!(
            ready.is_some() == needs_source,
            "unexpected D3D11 input lease"
        );
        let transferred = if let (Some(capture), Some(ready), true) =
            (&mut self.capture, ready, transmit_source)
        {
            let transfer = trace_frame(frame, "submit the cross-adapter source copy", || {
                unsafe { capture.queue.Wait(&self.source_fence, ready) }
                    .context("wait for the source on the original video GPU")?;
                capture
                    .execute()
                    .context("send the frame to the selected GPU")
            })?;
            Some(transfer)
        } else {
            None
        };
        let source = match (transferred, self.capture.as_ref()) {
            (Some(value), Some(capture)) => Some((capture.consumer_fence(), value)),
            _ => ready.map(|value| (&self.source_fence, value)),
        };
        let processed = if let Some(processing) = &mut self.processing
            && execute_processing
        {
            let (fence, value) = source.context("missing source for neural rendering")?;
            let processed = trace_frame(frame, "submit the DLSS NR command list", || {
                unsafe { processing.queue.Wait(fence, value) }
                    .context("wait for the source in the neural rendering queue")?;
                processing.execute()
            })
            .context(NeuralRenderingFailed)?;
            trace_frame(frame, "queue the enhanced source dependency", || unsafe {
                self.presentation
                    .queue
                    .Wait(processing.consumer_fence(), processed)
            })
            .context("wait for the enhanced source in the presentation queue")?;
            Some(processed)
        } else {
            if let Some((fence, value)) = source {
                trace_frame(frame, "queue the original source dependency", || unsafe {
                    self.presentation.queue.Wait(fence, value)
                })
                .context("wait for the video source in the presentation queue")?;
            }
            None
        };
        let released = trace_frame(frame, "submit the presentation copy", || {
            self.presentation.execute()
        })?;
        self.source = Some(SourceSubmission {
            ready,
            transferred,
            processed,
            released,
            submitted: Instant::now(),
        });
        Ok(enhanced)
    }

    // The immediate context belongs to the render thread. A staged fence
    // travels with the session if the first vendor submission runs elsewhere.
    pub(super) fn stage_source(&mut self) -> Result<()> {
        ensure!(self.staged.is_none(), "already staged a D3D11 frame");
        self.source_value += 1;
        unsafe {
            self.context11
                .Signal(&self.source_fence11, self.source_value)
                .context("signal the D3D11 video source")?;
            self.immediate.Flush();
        }
        self.staged = Some(self.source_value);
        Ok(())
    }

    pub(super) fn profile(&mut self, enabled: bool) -> super::GpuTimes {
        let transfer = self.capture.as_mut().and_then(|q| q.profile(enabled));
        let nr = self.processing.as_mut().and_then(|q| q.profile(enabled));
        let presentation = self.presentation.profile(enabled);
        super::GpuTimes {
            transfer,
            nr,
            presentation,
        }
    }

    // Only called after the presentation thread has finished submitting.
    pub(super) fn resize_barrier(&mut self, sequence: bool) -> Result<bool> {
        if sequence && let Some(source) = &self.source {
            self.presentation.fence_sequence(source.released)?;
        }
        for commands in [
            Some(&self.presentation),
            self.processing.as_ref(),
            self.capture.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            if commands.completed()? < commands.last_signal {
                return Ok(false);
            }
        }
        self.presentation.record(|_| Ok(()))?;
        if let Some(processing) = &mut self.processing {
            processing
                .record(|_| Ok(()))
                .context(NeuralRenderingFailed)?;
        }
        if let Some(capture) = &mut self.capture {
            capture.record(|_| Ok(()))?;
        }
        self.source = None;
        self.copy_source = None;
        Ok(true)
    }

    pub(super) fn wait_neural_idle(&mut self) -> Result<()> {
        if let Some(capture) = &mut self.capture {
            capture
                .wait_idle()
                .context("drain the original video GPU copy queue")?;
        }
        if let Some(processing) = &mut self.processing {
            processing
                .wait_idle()
                .context("drain the neural rendering queue")
                .context(NeuralRenderingFailed)?;
        }
        Ok(())
    }

    pub(super) fn wait_presentation_idle(&mut self) -> Result<()> {
        self.presentation
            .wait_idle()
            .context("drain the presentation queue")
    }

    pub(super) fn device_removed(&self) -> bool {
        // A second device can still be using the shared heaps after one device is removed.
        [&self.source_device, &self.device, self.neural_device()]
            .into_iter()
            .all(|device| unsafe { device.GetDeviceRemovedReason().is_err() })
    }
}

impl Commands {
    fn new(
        device: &ID3D12Device,
        peer: Option<&ID3D12Device>,
        label: &'static str,
    ) -> Result<Self> {
        let queue = unsafe {
            device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
                ..Default::default()
            })?
        };
        let (fence, peer_fence) = match peer {
            Some(peer) => {
                let (fence, peer_fence) = cross_adapter_fence(device, peer)?;
                (fence, Some(peer_fence))
            }
            None => (
                unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE)? },
                None,
            ),
        };
        let slots = (0..COMMAND_SLOT_COUNT)
            .map(|_| {
                Ok(CommandSlot {
                    allocator: unsafe {
                        device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)?
                    },
                    completion: 0,
                    timed: false,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let list: ID3D12GraphicsCommandList = unsafe {
            device.CreateCommandList(
                0,
                D3D12_COMMAND_LIST_TYPE_DIRECT,
                &slots[0].allocator,
                None,
            )?
        };
        unsafe { list.Close()? };
        let clock = super::abi::tracing_enabled()
            .then(|| {
                super::timing::Clock::new(device, &queue, label, COMMAND_SLOT_COUNT)
                    .map_err(|error| {
                        eprintln!("Video GPU timing unavailable for {label}: {error:#}")
                    })
                    .ok()
            })
            .flatten();
        Ok(Self {
            device: device.clone(),
            label,
            profile: super::abi::tracing_enabled(),
            clock,
            queue,
            fence,
            peer_fence,
            last_signal: 0,
            list,
            slots,
            slot_index: 0,
            retirement_event: None,
        })
    }

    fn profile(&mut self, enabled: bool) -> Option<f64> {
        let requested = enabled || super::abi::tracing_enabled();
        if requested != self.profile {
            // Queries already referenced by an in-flight command list must
            // survive a toggle. Keep the small allocation until retirement.
            if requested && self.clock.is_none() {
                self.clock = super::timing::Clock::new(
                    &self.device,
                    &self.queue,
                    self.label,
                    COMMAND_SLOT_COUNT,
                )
                .ok();
            }
            for slot in &mut self.slots {
                slot.timed = false;
            }
            if let Some(clock) = &mut self.clock {
                clock.sample_ms = None;
            }
            self.profile = requested;
        }
        self.clock.as_mut().and_then(|clock| clock.sample_ms.take())
    }

    fn consumer_fence(&self) -> &ID3D12Fence {
        self.peer_fence.as_ref().unwrap_or(&self.fence)
    }

    fn record<T>(
        &mut self,
        encode: impl FnOnce(&ID3D12GraphicsCommandList) -> Result<T>,
    ) -> Result<T> {
        let slot = &self.slots[self.slot_index];
        // prepare_input has polled the last presentation fence, downstream of
        // capture and NR. Setup uses fresh slots and resize drains all queues.
        // Never reset a live allocator or wait on the window thread here.
        ensure!(
            slot.completion == 0 || self.completed()? >= slot.completion,
            "video effects submission slot still in use"
        );
        unsafe {
            slot.allocator.Reset()?;
            self.list.Reset(&slot.allocator, None)?;
        }
        if self.profile
            && let Some(clock) = &mut self.clock
        {
            if slot.timed {
                clock.sample(self.slot_index);
                self.slots[self.slot_index].timed = false;
            }
            clock.start(&self.list, self.slot_index);
        }
        let recorded = encode(&self.list);
        if self.profile
            && let Some(clock) = &self.clock
        {
            clock.finish(&self.list, self.slot_index);
        }
        let closed = unsafe { self.list.Close() };
        let recorded = recorded?;
        closed.context("close video effects command list")?;
        Ok(recorded)
    }

    fn execute(&mut self) -> Result<u64> {
        unsafe {
            self.queue.ExecuteCommandLists(&[Some(self.list.cast()?)]);
        }
        let value = self.signal()?;
        self.slots[self.slot_index].completion = value;
        self.slots[self.slot_index].timed = self.profile && self.clock.is_some();
        self.slot_index = (self.slot_index + 1) % self.slots.len();
        Ok(value)
    }

    fn signal(&mut self) -> Result<u64> {
        self.last_signal += 1;
        unsafe { self.queue.Signal(&self.fence, self.last_signal)? };
        Ok(self.last_signal)
    }

    // The host copy releases the decoder input *before* the provider's
    // interop waits, generated copies and presents on this same queue. Mark
    // the tail once per batch when resizing, never on each retry or frame.
    fn fence_sequence(&mut self, input_released: u64) -> Result<()> {
        if self.last_signal == input_released {
            self.signal()?;
        }
        Ok(())
    }

    fn completed(&self) -> Result<u64> {
        let completed = unsafe { self.fence.GetCompletedValue() };
        ensure!(completed != u64::MAX, "D3D12 video effects device removed");
        Ok(completed)
    }

    fn wait_idle(&mut self) -> Result<()> {
        let value = self.signal()?;
        if self.completed()? < value {
            let event = unsafe {
                OwnedHandle::from_raw_handle(CreateEventW(None, false, false, PCWSTR::null())?.0)
            };
            let handle = HANDLE(event.as_raw_handle());
            unsafe { self.fence.SetEventOnCompletion(value, handle)? };
            // A timeout is not permission to tear down a driver-owned event.
            // Keep exactly one registration and check for device loss on wake.
            self.retirement_event = Some(event);
            wait_for_retirement(self.label, value, |timeout| {
                match unsafe { WaitForSingleObject(handle, timeout) } {
                    WAIT_OBJECT_0 => {
                        ensure!(
                            self.completed()? >= value,
                            "incomplete video effects GPU fence"
                        );
                        Ok(true)
                    }
                    WAIT_TIMEOUT => {
                        self.completed()?;
                        Ok(false)
                    }
                    WAIT_FAILED => Err(std::io::Error::last_os_error())
                        .context("wait for the video effects GPU fence"),
                    result => Err(anyhow!(
                        "wait for the video effects GPU fence failed ({:#x})",
                        result.0
                    )),
                }
            })?;
            self.retirement_event = None;
        }
        Ok(())
    }
}

fn wait_for_retirement(
    label: &str,
    fence: u64,
    mut signaled: impl FnMut(u32) -> Result<bool>,
) -> Result<()> {
    let warning_ms = STALL_LIMIT.as_millis() as u32;
    if !signaled(warning_ms)? {
        eprintln!(
            "Video effects teardown still waiting for {label} fence {fence} after {warning_ms} ms"
        );
        // This thread owns one of the two session permits. Keep sleeping on
        // the same event even if the host has already fallen back to playback.
        while !signaled(5_000)? {}
    }
    Ok(())
}

pub(super) fn create_device(adapter: &IDXGIAdapter) -> Result<ID3D12Device> {
    let mut device = None;
    unsafe {
        D3D12CreateDevice(adapter, D3D_FEATURE_LEVEL_11_0, &mut device)?;
    }
    let device: ID3D12Device = device.context("missing D3D12 video effects device")?;
    ensure!(
        unsafe { device.GetAdapterLuid() == adapter.GetDesc()?.AdapterLuid },
        "D3D12 returned a different graphics adapter"
    );
    Ok(device)
}

pub(super) struct FrameTextures {
    pub(super) input: ID3D11Texture2D,
    shared: ID3D12Resource,
    source_transfer: Option<CrossAdapterCopy>,
    neural_input: Option<ID3D12Resource>,
    neural_transfer: Option<CrossAdapterCopy>,
    pub(super) extent: [u32; 2],
    pub(super) guides: Option<Guides>,
}

pub(super) struct Guides {
    pub(super) depth: ID3D12Resource,
    pub(super) motion: ID3D12Resource,
    descriptors: ID3D12DescriptorHeap,
}

impl FrameTextures {
    pub(super) fn new(
        gpu: &Gpu,
        width: u32,
        height: u32,
        frame_generation: bool,
        neural_rendering: bool,
    ) -> Result<Self> {
        let (input, shared) = shared_input(gpu, width, height)?;
        let extent = [width, height];
        let source_transfer = gpu
            .capture
            .as_ref()
            .map(|_| {
                CrossAdapterCopy::new(&gpu.source_device, gpu.neural_device(), extent)
                    .context("share the video source with the selected GPU")
            })
            .transpose();
        let source_transfer = if neural_rendering {
            source_transfer.context(NeuralRenderingFailed)?
        } else {
            source_transfer?
        };
        let neural_input = (source_transfer.is_some() && neural_rendering)
            .then(|| local_video_texture(gpu.neural_device(), extent))
            .transpose()
            .context(NeuralRenderingFailed)?;
        let neural_transfer = gpu
            .processing
            .as_ref()
            .filter(|processing| processing.peer_fence.is_some())
            .map(|_| {
                CrossAdapterCopy::new(gpu.neural_device(), &gpu.device, extent)
                    .context("share the enhanced frame with the selected interpolation GPU")
            })
            .transpose()?;
        let guides = frame_generation
            .then(|| Guides::new(gpu, width, height))
            .transpose()?;
        Ok(Self {
            input,
            shared,
            source_transfer,
            neural_input,
            neural_transfer,
            extent,
            guides,
        })
    }

    pub(super) fn neural_input(&self) -> &ID3D12Resource {
        self.neural_input.as_ref().unwrap_or(&self.shared)
    }

    fn receive_neural_input(&self, list: &ID3D12GraphicsCommandList) {
        if let (Some(transfer), Some(input)) = (&self.source_transfer, &self.neural_input) {
            transition(
                list,
                input,
                D3D12_RESOURCE_STATE_COMMON,
                D3D12_RESOURCE_STATE_COPY_DEST,
            );
            transfer.receive(list, input);
            transition(
                list,
                input,
                D3D12_RESOURCE_STATE_COPY_DEST,
                D3D12_RESOURCE_STATE_COMMON,
            );
        }
    }

    fn copy_to_back_buffer(
        &self,
        list: &ID3D12GraphicsCommandList,
        back_buffer: &ID3D12Resource,
        enhanced: Option<&ID3D12Resource>,
    ) {
        transition(
            list,
            back_buffer,
            D3D12_RESOURCE_STATE_PRESENT,
            D3D12_RESOURCE_STATE_COPY_DEST,
        );
        if let Some(transfer) = &self.neural_transfer {
            transfer.receive(list, back_buffer);
        } else if let Some(output) = enhanced {
            unsafe { list.CopyResource(back_buffer, output) };
        } else if let Some(transfer) = &self.source_transfer {
            transfer.receive(list, back_buffer);
        } else {
            unsafe { list.CopyResource(back_buffer, &self.shared) };
        }
        transition(
            list,
            back_buffer,
            D3D12_RESOURCE_STATE_COPY_DEST,
            D3D12_RESOURCE_STATE_PRESENT,
        );
    }

    pub(super) fn initialize_guides(&self, gpu: &mut Gpu) -> Result<()> {
        if let Some(guides) = &self.guides {
            guides.initialize(gpu)?;
        }
        Ok(())
    }
}

impl Guides {
    fn new(gpu: &Gpu, width: u32, height: u32) -> Result<Self> {
        let depth = guide_texture(&gpu.device, width, height, DXGI_FORMAT_R32_FLOAT)?;
        let motion = guide_texture(&gpu.device, width, height, DXGI_FORMAT_R16G16_FLOAT)?;
        let rtv_desc = D3D12_DESCRIPTOR_HEAP_DESC {
            Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
            NumDescriptors: 2,
            ..Default::default()
        };
        let descriptors: ID3D12DescriptorHeap =
            unsafe { gpu.device.CreateDescriptorHeap(&rtv_desc)? };
        Ok(Self {
            depth,
            motion,
            descriptors,
        })
    }

    fn initialize(&self, gpu: &mut Gpu) -> Result<()> {
        let depth_rtv = unsafe { self.descriptors.GetCPUDescriptorHandleForHeapStart() };
        let mut motion_rtv = depth_rtv;
        motion_rtv.ptr += unsafe {
            gpu.device
                .GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_RTV)
        } as usize;
        unsafe {
            gpu.device
                .CreateRenderTargetView(&self.depth, None, depth_rtv);
            gpu.device
                .CreateRenderTargetView(&self.motion, None, motion_rtv);
        }
        gpu.presentation.record(|list| {
            // Decoded video has no engine depth or motion buffers. These constant
            // guides leave the estimation of image motion to XeSS-FG.
            unsafe {
                list.ClearRenderTargetView(depth_rtv, &[0.5, 0., 0., 0.], None);
                list.ClearRenderTargetView(motion_rtv, &[0.; 4], None);
            }
            transition(
                list,
                &self.depth,
                D3D12_RESOURCE_STATE_RENDER_TARGET,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
            );
            transition(
                list,
                &self.motion,
                D3D12_RESOURCE_STATE_RENDER_TARGET,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
            );
            Ok(())
        })?;
        gpu.presentation.execute()?;
        Ok(())
    }
}

fn shared_input(gpu: &Gpu, width: u32, height: u32) -> Result<(ID3D11Texture2D, ID3D12Resource)> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: COLOR_FORMAT,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as u32,
        MiscFlags: (D3D11_RESOURCE_MISC_SHARED | D3D11_RESOURCE_MISC_SHARED_NTHANDLE).0 as u32,
        ..Default::default()
    };
    let mut input = None;
    unsafe { gpu.device11.CreateTexture2D(&desc, None, Some(&mut input)) }
        .context("create shared video D3D11 texture")?;
    let input = input.context("missing shared video D3D11 texture")?;
    let dxgi: IDXGIResource1 = input.cast()?;
    let handle = unsafe {
        OwnedHandle::from_raw_handle(
            dxgi.CreateSharedHandle(
                None,
                (DXGI_SHARED_RESOURCE_READ | DXGI_SHARED_RESOURCE_WRITE).0,
                PCWSTR::null(),
            )?
            .0,
        )
    };
    let mut shared = None;
    unsafe {
        gpu.source_device
            .OpenSharedHandle(HANDLE(handle.as_raw_handle()), &mut shared)
    }
    .context("open video D3D12 texture")?;
    Ok((input, shared.context("missing shared video D3D12 texture")?))
}

fn guide_texture(
    device: &ID3D12Device,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
) -> Result<ID3D12Resource> {
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: u64::from(width),
        Height: height,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
        ..Default::default()
    };
    let heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_DEFAULT,
        CreationNodeMask: 1,
        VisibleNodeMask: 1,
        ..Default::default()
    };
    let mut texture = None;
    unsafe {
        device.CreateCommittedResource(
            &heap,
            D3D12_HEAP_FLAG_NONE,
            &desc,
            D3D12_RESOURCE_STATE_RENDER_TARGET,
            None,
            &mut texture,
        )?;
    }
    texture.context("missing XeFG guide texture")
}

pub(super) fn transition(
    list: &ID3D12GraphicsCommandList,
    buffer: &ID3D12Resource,
    before: D3D12_RESOURCE_STATES,
    after: D3D12_RESOURCE_STATES,
) {
    let mut barrier = D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                pResource: ManuallyDrop::new(Some(buffer.clone())),
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                StateBefore: before,
                StateAfter: after,
            }),
        },
        ..Default::default()
    };
    unsafe {
        list.ResourceBarrier(std::slice::from_ref(&barrier));
        ManuallyDrop::drop(&mut (*barrier.Anonymous.Transition).pResource);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slow_fence_keeps_waiting_until_completion() -> Result<()> {
        let mut waits = Vec::new();
        wait_for_retirement("NR", 17, |timeout| {
            waits.push(timeout);
            Ok(waits.len() == 3)
        })?;
        assert_eq!(waits, [1_000, 5_000, 5_000]);
        Ok(())
    }

    #[test]
    fn device_loss_after_timeout_ends_wait() {
        let mut waits = [Ok(false), Err(anyhow!("device removed"))].into_iter();
        let error = wait_for_retirement("presentation", 5, |_| waits.next().unwrap()).unwrap_err();
        assert_eq!(error.to_string(), "device removed");
    }

    #[test]
    #[ignore = "requires the Windows D3D12 WARP software adapter"]
    fn warp_resize_fences_the_provider_after_the_host_copy() -> Result<()> {
        use windows::Win32::Graphics::Dxgi::CreateDXGIFactory1;

        let factory: IDXGIFactory4 = unsafe { CreateDXGIFactory1()? };
        let adapter: IDXGIAdapter = unsafe { factory.EnumWarpAdapter()? };
        let device = create_device(&adapter)?;
        let mut commands = Commands::new(&device, None, "WARP sequence")?;
        for _ in 0..3 {
            commands.wait_idle()?;
            let input = commands.last_signal;
            let gate: ID3D12Fence = unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE)? };
            unsafe { commands.queue.Wait(&gate, 1)? };
            for _ in 0..8 {
                commands.fence_sequence(input)?;
            }
            let completed = commands.completed()?;
            unsafe { gate.Signal(1)? };
            assert_eq!(completed, input);
            assert_eq!(commands.last_signal, input + 1);
        }
        commands.wait_idle()
    }

    #[test]
    #[ignore = "requires the Windows D3D12 WARP software adapter"]
    fn warp_delayed_fence_retires_without_resubmission() -> Result<()> {
        use std::{sync::mpsc, time::Duration};
        use windows::Win32::Graphics::Dxgi::CreateDXGIFactory1;

        let factory: IDXGIFactory4 = unsafe { CreateDXGIFactory1()? };
        let adapter: IDXGIAdapter = unsafe { factory.EnumWarpAdapter()? };
        let device = create_device(&adapter)?;
        let mut commands = Commands::new(&device, None, "WARP test")?;
        let gate: ID3D12Fence = unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE)? };
        unsafe { commands.queue.Wait(&gate, 1)? };
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let result = commands.wait_idle();
            let _ = tx.send((commands, result));
        });
        std::thread::sleep(STALL_LIMIT + Duration::from_millis(150));
        let early = rx.try_recv();
        unsafe { gate.Signal(1)? };
        assert!(matches!(early, Err(mpsc::TryRecvError::Empty)));
        let (commands, result) = rx.recv_timeout(Duration::from_secs(5))?;
        result?;
        assert_eq!(commands.last_signal, 1);
        assert!(commands.retirement_event.is_none());
        Ok(())
    }
}
