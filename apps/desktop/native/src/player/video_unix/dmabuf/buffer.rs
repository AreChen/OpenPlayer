//! Dedicated allocations on GPUI's own Vulkan device. The broker only exports
//! bytes it owns. Neither a Vk handle nor an fd from the worker is accepted.
use anyhow::{Context, Result, ensure};
use ash::{khr::external_memory_fd, vk};
use gpui_wgpu::{
    WgpuContext,
    wgpu::{self, hal::api::Vulkan},
};
use openplayer_renderer::vulkan::DeviceId;
use std::{
    os::fd::{FromRawFd, OwnedFd},
    time::Duration,
};

const HANDLE: vk::ExternalMemoryHandleTypeFlags = vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT;
const USAGE: vk::BufferUsageFlags = vk::BufferUsageFlags::from_raw(
    vk::BufferUsageFlags::TRANSFER_DST.as_raw()
        | vk::BufferUsageFlags::TRANSFER_SRC.as_raw()
        | vk::BufferUsageFlags::STORAGE_BUFFER.as_raw(),
);

pub(super) struct Device {
    pub(super) ui: WgpuContext,
    raw: ash::Device,
    external: external_memory_fd::Device,
    family: u32,
    memory: vk::PhysicalDeviceMemoryProperties,
}

struct Allocation {
    raw: ash::Device,
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
}

impl Drop for Allocation {
    fn drop(&mut self) {
        // SAFETY: on construction failure the objects are idle. After import
        // the HAL drop callback runs when this device retires the buffer.
        unsafe {
            self.raw.destroy_buffer(self.buffer, None);
            self.raw.free_memory(self.memory, None);
        }
    }
}

pub(super) struct Buffer {
    pub(super) data: wgpu::Buffer,
    pub(super) fd: OwnedFd,
    handle: vk::Buffer,
}

pub(super) fn identity(ui: &WgpuContext) -> Option<DeviceId> {
    if ui.device_lost() {
        return None;
    }
    // SAFETY: the HAL guard keeps the instance and adapter alive. We only
    // copy immutable UUID bytes, never a GPU object, to the worker.
    unsafe {
        let dev = ui.device.as_hal::<Vulkan>()?;
        let mut ids = vk::PhysicalDeviceIDProperties::default();
        dev.shared_instance()
            .raw_instance()
            .get_physical_device_properties2(
                dev.raw_physical_device(),
                &mut vk::PhysicalDeviceProperties2::default().push_next(&mut ids),
            );
        if ids.device_uuid == [0; 16] || ids.driver_uuid == [0; 16] {
            return None;
        }
        let mut id = [0; 32];
        id[..16].copy_from_slice(&ids.device_uuid);
        id[16..].copy_from_slice(&ids.driver_uuid);
        Some(id)
    }
}

impl Device {
    pub(super) fn new(ui: WgpuContext, expected: DeviceId) -> Result<Self> {
        ensure!(
            identity(&ui) == Some(expected),
            "different Vulkan adapters or drivers"
        );
        let limits = ui.device.limits();
        ensure!(
            limits.max_storage_buffers_per_shader_stage > 0
                && ui
                    .adapter
                    .get_downlevel_capabilities()
                    .flags
                    .contains(wgpu::DownlevelFlags::FRAGMENT_STORAGE),
            "no fragment storage buffers"
        );
        // SAFETY: all borrowed handles belong to the live GPUI device. The
        // ash dispatch tables are retained with that same WgpuContext.
        unsafe {
            let dev = ui
                .device
                .as_hal::<Vulkan>()
                .context("GPUI is not using Vulkan")?;
            let extensions = dev.enabled_device_extensions();
            ensure!(
                extensions.contains(&external_memory_fd::NAME)
                    && extensions.contains(&ash::ext::external_memory_dma_buf::NAME),
                "DMA-BUF unavailable"
            );
            let instance = dev.shared_instance().raw_instance();
            let physical = dev.raw_physical_device();
            let mut props = vk::ExternalBufferProperties::default();
            instance.get_physical_device_external_buffer_properties(
                physical,
                &vk::PhysicalDeviceExternalBufferInfo::default()
                    .usage(USAGE)
                    .handle_type(HANDLE),
                &mut props,
            );
            let required = vk::ExternalMemoryFeatureFlags::IMPORTABLE
                | vk::ExternalMemoryFeatureFlags::EXPORTABLE;
            let flags = props.external_memory_properties.external_memory_features;
            ensure!(
                flags.contains(required)
                    && !flags.contains(vk::ExternalMemoryFeatureFlags::DEDICATED_ONLY),
                "unsupported DMA-BUF memory type"
            );
            Ok(Self {
                external: external_memory_fd::Device::new(instance, dev.raw_device()),
                raw: dev.raw_device().clone(),
                family: dev.queue_family_index(),
                memory: instance.get_physical_device_memory_properties(physical),
                ui: ui.clone(),
            })
        }
    }

    pub(super) fn allocate(&self, bytes: u64) -> Result<Buffer> {
        let limits = self.ui.device.limits();
        ensure!(
            bytes > 0
                && bytes <= limits.max_storage_buffer_binding_size
                && bytes <= limits.max_buffer_size,
            "video exceeds the device buffer limit"
        );
        // SAFETY: Vulkan buffer and memory are created on the same device,
        // with an external handle type checked above. Use a separate allocation
        // per slot, never a sub-range of a wgpu allocation. Reject driver
        // padding so that zeroing covers every byte shared across the boundary.
        unsafe {
            let mut external = vk::ExternalMemoryBufferCreateInfo::default().handle_types(HANDLE);
            let desc = vk::BufferCreateInfo::default()
                .size(bytes)
                .usage(USAGE)
                .sharing_mode(vk::SharingMode::EXCLUSIVE)
                .push_next(&mut external);
            let mut alloc = Allocation {
                raw: self.raw.clone(),
                buffer: self.raw.create_buffer(&desc, None)?,
                memory: vk::DeviceMemory::null(),
            };
            let req = self.raw.get_buffer_memory_requirements(alloc.buffer);
            ensure!(req.size == bytes, "padded DMA-BUF");
            let index = (0..self.memory.memory_type_count)
                .find(|&i| {
                    let flags = self.memory.memory_types[i as usize].property_flags;
                    req.memory_type_bits & (1 << i) != 0
                        && flags.contains(vk::MemoryPropertyFlags::DEVICE_LOCAL)
                        && !flags.intersects(
                            vk::MemoryPropertyFlags::PROTECTED
                                | vk::MemoryPropertyFlags::LAZILY_ALLOCATED,
                        )
                })
                .context("no local DMA-BUF memory")?;
            let mut export = vk::ExportMemoryAllocateInfo::default().handle_types(HANDLE);
            let memory = vk::MemoryAllocateInfo::default()
                .allocation_size(bytes)
                .memory_type_index(index)
                .push_next(&mut export);
            alloc.memory = self.raw.allocate_memory(&memory, None)?;
            self.raw.bind_buffer_memory(alloc.buffer, alloc.memory, 0)?;
            let get = vk::MemoryGetFdInfoKHR::default()
                .memory(alloc.memory)
                .handle_type(HANDLE);
            let fd = OwnedFd::from_raw_fd(self.external.get_memory_fd(&get)?);
            let handle = alloc.buffer;
            let init = self.barrier(handle, Transfer::Initialize)?;
            let submitted = self
                .ui
                .queue
                .submit([init])
                .context("cannot initialize shared buffer")?;
            // This is the only allocation-time wait. It runs on the renderer
            // thread, never the GPUI thread. Keep the allocation alive on
            // every failure path until the queue has finished using it.
            if let Err(err) = self.wait(submitted) {
                self.ui.queue.on_submitted_work_done(move || drop(alloc));
                return Err(err);
            }
            let raw = wgpu::hal::vulkan::Buffer::from_raw_externally_owned(
                handle,
                Box::new(move || drop(alloc)),
            );
            let data = self.ui.device.create_buffer_from_hal::<Vulkan>(
                raw,
                &wgpu::BufferDescriptor {
                    label: Some("OpenPlayer video DMA-BUF"),
                    size: bytes,
                    usage: wgpu::BufferUsages::STORAGE,
                    mapped_at_creation: false,
                },
            );
            Ok(Buffer { data, fd, handle })
        }
    }

    pub(super) fn wait(&self, index: wgpu::SubmissionIndex) -> Result<()> {
        self.ui.device.poll(wgpu::PollType::Wait {
            submission_index: Some(index),
            timeout: Some(Duration::from_secs(1)),
        })?;
        Ok(())
    }

    // The worker releases to EXTERNAL and waits on its transfer fence before
    // replying. Acquire before sampling, then release on the same queue.
    // The worker cannot write again until the release submission completes.
    fn barrier(&self, handle: vk::Buffer, op: Transfer) -> Result<wgpu::CommandBuffer> {
        use vk::{
            AccessFlags as Access, PipelineStageFlags as Stage, QUEUE_FAMILY_EXTERNAL as EXTERNAL,
        };
        let (src, dst, before, after, read, write) = match op {
            Transfer::Initialize => (
                self.family,
                EXTERNAL,
                Stage::TRANSFER,
                Stage::BOTTOM_OF_PIPE,
                Access::TRANSFER_WRITE,
                Access::empty(),
            ),
            Transfer::Acquire => (
                EXTERNAL,
                self.family,
                Stage::TOP_OF_PIPE,
                Stage::FRAGMENT_SHADER,
                Access::empty(),
                Access::SHADER_READ,
            ),
            Transfer::Release => (
                self.family,
                EXTERNAL,
                Stage::FRAGMENT_SHADER,
                Stage::BOTTOM_OF_PIPE,
                Access::SHADER_READ,
                Access::empty(),
            ),
        };
        let barrier = vk::BufferMemoryBarrier::default()
            .buffer(handle)
            .size(vk::WHOLE_SIZE)
            .src_queue_family_index(src)
            .dst_queue_family_index(dst)
            .src_access_mask(read)
            .dst_access_mask(write);
        let mut encoder = self.ui.device.create_command_encoder(&Default::default());
        // SAFETY: a fresh encoder with no wgpu commands, on the same queue
        // family as this buffer. wgpu owns ending and submitting the encoder.
        unsafe {
            encoder.as_hal_mut::<Vulkan, _, _>(|encoder| -> Result<()> {
                let cmd = encoder
                    .context("missing Vulkan command encoder")?
                    .raw_handle();
                if matches!(op, Transfer::Initialize) {
                    self.raw.cmd_fill_buffer(cmd, handle, 0, vk::WHOLE_SIZE, 0);
                }
                self.raw.cmd_pipeline_barrier(
                    cmd,
                    before,
                    after,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[barrier],
                    &[],
                );
                Ok(())
            })?;
        }
        Ok(encoder.finish())
    }

    pub(super) fn submit(
        &self,
        buffer: &Buffer,
        draw: wgpu::CommandBuffer,
    ) -> Result<wgpu::SubmissionIndex> {
        let acquire = self.barrier(buffer.handle, Transfer::Acquire)?;
        let release = self.barrier(buffer.handle, Transfer::Release)?;
        self.ui
            .queue
            .submit([acquire, draw, release])
            .context("cannot present shared video")
    }
}

enum Transfer {
    Initialize,
    Acquire,
    Release,
}
