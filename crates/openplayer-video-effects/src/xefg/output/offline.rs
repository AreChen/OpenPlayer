//! Headless D3D12 processing. No HWND, swap chain, presentation deadlines or
//! dropped batches. Each transfer retires before a staging resource is reused.
use super::*;
use crate::{
    EnhancementConfig, NeuralRenderingParameters, compute_adapters, native::Session,
    nr::NrProcessor, xefg::gpu::create_device,
};
use openplayer_plugin_sdk::native::{Call, Settings, op};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter, IDXGIFactory4};

pub struct OfflineProcessor {
    filter: Option<NrProcessor>,
    generator: Option<Session>,
    factor: u32,
    settings: Settings,
    frame: u32,
    input: ID3D12Resource,
    upload: Slot,
    download: Slot,
    packed: Vec<u8>,
    queue: ID3D12CommandQueue,
    _device: ID3D12Device,
}

impl OfflineProcessor {
    pub fn new(
        config: &EnhancementConfig,
        params: NeuralRenderingParameters,
        size: [u32; 2],
        ordinal: Option<u8>,
    ) -> Result<Self> {
        let [width, height] = size;
        ensure!(
            width > 0 && height > 0 && u64::from(width) * u64::from(height) <= 32 * 1024 * 1024,
            "Invalid processing dimensions"
        );
        let generation = config.frame_generation();
        ensure!(
            config.supports_output(openplayer_plugin_sdk::native::output::OFFLINE),
            "Active video effects do not support offline export"
        );
        if let Some((provider, factor)) = generation {
            ensure!(
                provider.sequence && provider.supports_factor(factor),
                "Offline interpolation needs a texture sequence provider"
            );
        }
        let factory: IDXGIFactory4 = unsafe { CreateDXGIFactory1()? };
        let preferred = config
            .gpus
            .frame_generation
            .or(config.gpus.neural_rendering);
        let adapter: IDXGIAdapter =
            if ordinal.is_some() || preferred.is_some() || config.neural_rendering.is_some() {
                let adapters = compute_adapters()?;
                let selected = adapters
                    .into_iter()
                    .find(|a| match ordinal {
                        Some(n) => a.cuda_ordinal == i32::from(n),
                        None => preferred.is_none_or(|id| a.id == id),
                    })
                    .context("Selected export GPU unavailable")?;
                unsafe { factory.EnumAdapterByLuid(selected.luid)? }
            } else {
                let default_gpu = unsafe { factory.EnumAdapters(0)? };
                let mut luid = unsafe { default_gpu.GetDesc()?.AdapterLuid };
                let provider = generation.context("Missing interpolator")?.0;
                let key = provider
                    .adapter((u64::from(luid.HighPart as u32) << 32) | u64::from(luid.LowPart))?;
                luid.HighPart = (key >> 32) as i32;
                luid.LowPart = key as u32;
                unsafe { factory.EnumAdapterByLuid(luid)? }
            };
        let device = create_device(&adapter)?;
        let queue: ID3D12CommandQueue = unsafe {
            device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
                ..Default::default()
            })?
        };
        let input = transfer::local_video_texture(&device, size)?;
        let desc = unsafe { input.GetDesc() };
        let upload = Slot::staging(&device, &desc, size, true)?;
        let download = Slot::new(&device, &desc, size)?;
        let filter = config
            .neural_rendering()
            .map(|p| -> Result<_> {
                let mut filter = NrProcessor::new(p, &device, &queue, width, height)?;
                filter.set_parameters(NeuralRenderingParameters {
                    max_fps: 0,
                    ..params
                });
                Ok(filter)
            })
            .transpose()?;
        let factor = generation.map_or(1, |(_, f)| f.multiplier());
        let settings = config.interpolation_settings;
        let generator = generation
            .map(|(p, _)| {
                let mut call = Call::new(op::CREATE);
                call.device = device.as_raw();
                call.queue = queue.as_raw();
                [call.width, call.height] = size;
                call.value = factor;
                call.settings = settings;
                p.start(call)
            })
            .transpose()?;
        Ok(Self {
            filter,
            generator,
            factor,
            settings,
            frame: 0,
            input,
            upload,
            download,
            packed: Vec::new(),
            queue,
            _device: device,
        })
    }

    /// The last output in a batch is the processed source. The callback
    /// consumes each image before the next copy, keeping the working set fixed.
    pub fn process(
        &mut self,
        rgba: &[u8],
        frame_ms: f32,
        reset: bool,
        mut emit: impl FnMut(u32, u32, &[u8]) -> Result<()>,
    ) -> Result<u32> {
        ensure!(
            frame_ms.is_finite() && frame_ms > 0.,
            "Invalid frame interval"
        );
        let reset = reset || self.frame == 0;
        self.upload.write(
            &self.queue,
            &self.input,
            rgba,
            self.filter.as_mut(),
            reset,
            self.generator.is_none().then_some(&self.download),
        )?;
        self.frame = self.frame.checked_add(1).context("Frame limit")?;
        let count = if let Some(provider) = &self.generator {
            let mut call = Call::new(op::INTERPOLATE);
            call.input = self.input.as_raw();
            call.frame = self.frame;
            call.value = self.factor;
            call.frame_ms = frame_ms;
            call.reset = u32::from(reset);
            call.settings = self.settings;
            [call.width, call.height] = self.upload.size;
            let n = provider.run(call)?.value;
            ensure!(
                n == 1 || (!reset && n == self.factor),
                "Invalid output batch"
            );
            n
        } else {
            1
        };
        for i in 0..count {
            if let Some(provider) = &self.generator {
                let mut call = Call::new(op::COPY_FRAME);
                call.input = self.input.as_raw();
                call.value = i;
                provider.run(call)?;
                self.download.copy(&self.queue, &self.input)?;
            }
            self.download
                .read_with(Some(&mut self.packed), |rgba| emit(i, count, &rgba))?;
        }
        Ok(count)
    }
}

impl Slot {
    fn write(
        &mut self,
        queue: &ID3D12CommandQueue,
        texture: &ID3D12Resource,
        rgba: &[u8],
        filter: Option<&mut NrProcessor>,
        reset: bool,
        readback: Option<&Slot>,
    ) -> Result<()> {
        let width = self.size[0] as usize * 4;
        let height = self.size[1] as usize;
        let pitch = self.layout.Footprint.RowPitch as usize;
        ensure!(
            pitch >= width
                && height > 0
                && (height - 1) * pitch + width <= self.bytes
                && rgba.len() == width * height,
            "Invalid upload size"
        );
        let mut mapped = std::ptr::null_mut();
        // SAFETY: the previous submission retired before this slot was returned.
        // The footprint can omit trailing alignment bytes on its last row.
        unsafe {
            self.buffer
                .Map(0, Some(&D3D12_RANGE::default()), Some(&mut mapped))?;
            if pitch == width {
                std::ptr::copy_nonoverlapping(rgba.as_ptr(), mapped.cast::<u8>(), rgba.len());
            } else {
                for (y, row) in rgba.chunks_exact(width).enumerate() {
                    std::ptr::copy_nonoverlapping(
                        row.as_ptr(),
                        mapped.cast::<u8>().add(y * pitch),
                        width,
                    );
                }
            }
            self.buffer.Unmap(0, None);
            self.allocator.Reset()?;
            self.list.Reset(&self.allocator, None)?;
        }
        let common = D3D12_RESOURCE_STATE_COMMON;
        let dest = D3D12_RESOURCE_STATE_COPY_DEST;
        transition(&self.list, texture, common, dest);
        transfer::copy(
            &self.list,
            transfer::texture_location(texture),
            D3D12_TEXTURE_COPY_LOCATION {
                pResource: ManuallyDrop::new(Some(self.buffer.clone())),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    PlacedFootprint: self.layout,
                },
            },
        );
        transition(&self.list, texture, dest, common);
        let output = filter
            .map(|nr| nr.process(&self.list, texture, reset))
            .transpose()?;
        if let Some(readback) = readback {
            // No interpolator needs the input texture. Read the filter result
            // directly in the upload list, covered by this slot's fence below.
            readback.record_copy(&self.list, output.as_ref().unwrap_or(texture));
        } else if let Some(out) = &output
            && out.as_raw() != texture.as_raw()
        {
            transition(&self.list, texture, common, dest);
            unsafe { self.list.CopyResource(texture, out) };
            transition(&self.list, texture, dest, common);
        }
        unsafe {
            self.list.Close()?;
            queue.ExecuteCommandLists(&[Some(self.list.cast()?)]);
            self.value += 1;
            queue.Signal(&self.fence, self.value)?;
        }
        self.retire()
    }
}

#[test]
#[ignore = "requires the Windows D3D12 WARP software adapter"]
fn warp_round_trip_matches_live_capture_at_packed_and_padded_widths() -> Result<()> {
    let factory: IDXGIFactory4 = unsafe { CreateDXGIFactory1()? };
    let adapter: IDXGIAdapter = unsafe { factory.EnumWarpAdapter()? };
    let device = create_device(&adapter)?;
    let queue = unsafe { device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default())? };
    for size in [[64, 7], [65, 7]] {
        let texture = transfer::local_video_texture(&device, size)?;
        let desc = unsafe { texture.GetDesc() };
        let mut upload = Slot::staging(&device, &desc, size, true)?;
        let mut download = Slot::new(&device, &desc, size)?;
        let mut packed = Vec::new();
        for seed in [0, 11] {
            let rgba: Vec<u8> = (0..size[0] * size[1] * 4)
                .map(|i| (i + seed) as u8)
                .collect();
            upload.write(&queue, &texture, &rgba, None, false, Some(&download))?;
            download.read_with(Some(&mut packed), |pixels| {
                assert_eq!(pixels.as_ref(), rgba);
                Ok(())
            })?;
            assert_eq!(packed.is_empty(), size[0] == 64);
            download.copy(&queue, &texture)?;
            assert_eq!(download.read()?, rgba);
        }
    }
    Ok(())
}
