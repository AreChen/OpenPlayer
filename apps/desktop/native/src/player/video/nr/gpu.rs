use std::{
    io,
    mem::ManuallyDrop,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr,
};

use anyhow::{Context, Result, bail, ensure};
use windows::Win32::{
    Foundation::{HANDLE, WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT},
    Graphics::{
        Direct3D12::{
            D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_FENCE_FLAG_NONE, D3D12_HEAP_FLAG_NONE,
            D3D12_HEAP_PROPERTIES, D3D12_HEAP_TYPE_DEFAULT, D3D12_HEAP_TYPE_UPLOAD,
            D3D12_PLACED_SUBRESOURCE_FOOTPRINT, D3D12_RANGE, D3D12_RESOURCE_BARRIER,
            D3D12_RESOURCE_BARRIER_0, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
            D3D12_RESOURCE_BARRIER_TYPE_TRANSITION, D3D12_RESOURCE_DESC,
            D3D12_RESOURCE_DIMENSION_BUFFER, D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, D3D12_RESOURCE_FLAG_NONE,
            D3D12_RESOURCE_FLAGS, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_DEST,
            D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_GENERIC_READ,
            D3D12_RESOURCE_STATES, D3D12_RESOURCE_TRANSITION_BARRIER, D3D12_SUBRESOURCE_FOOTPRINT,
            D3D12_TEXTURE_COPY_LOCATION, D3D12_TEXTURE_COPY_LOCATION_0,
            D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            D3D12_TEXTURE_DATA_PITCH_ALIGNMENT, D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ID3D12CommandAllocator, ID3D12CommandList, ID3D12CommandQueue, ID3D12Device,
            ID3D12Fence, ID3D12GraphicsCommandList, ID3D12Resource,
        },
        Dxgi::Common::{
            DXGI_FORMAT, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R16G16_FLOAT,
            DXGI_FORMAT_R32_FLOAT, DXGI_SAMPLE_DESC,
        },
    },
    System::Threading::{CreateEventW, WaitForSingleObject},
};
use windows::core::{Interface, PCWSTR};

pub(super) struct Textures {
    pub(super) color: ID3D12Resource,
    pub(super) output: ID3D12Resource,
    pub(super) motion: ID3D12Resource,
    pub(super) depth: ID3D12Resource,
}

impl Textures {
    pub(super) fn new(device: &ID3D12Device, width: u32, height: u32) -> Result<Self> {
        let color = || {
            texture(
                device,
                width,
                height,
                DXGI_FORMAT_R8G8B8A8_UNORM,
                D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            )
        };
        Ok(Self {
            color: color()?,
            output: color()?,
            motion: texture(
                device,
                width,
                height,
                DXGI_FORMAT_R16G16_FLOAT,
                D3D12_RESOURCE_FLAG_NONE,
            )?,
            depth: texture(
                device,
                width,
                height,
                DXGI_FORMAT_R32_FLOAT,
                D3D12_RESOURCE_FLAG_NONE,
            )?,
        })
    }

    pub(super) fn record_guides(&self, list: &ID3D12GraphicsCommandList, upload: &GuideUpload) {
        upload.copy_to(list, &self.motion, DXGI_FORMAT_R16G16_FLOAT);
        upload.copy_to(list, &self.depth, DXGI_FORMAT_R32_FLOAT);
    }

    pub(super) fn copy_input(&self, list: &ID3D12GraphicsCommandList, input: &ID3D12Resource) {
        transition(
            list,
            input,
            D3D12_RESOURCE_STATE_COMMON,
            D3D12_RESOURCE_STATE_COPY_SOURCE,
        );
        transition(
            list,
            &self.color,
            D3D12_RESOURCE_STATE_COMMON,
            D3D12_RESOURCE_STATE_COPY_DEST,
        );
        unsafe { list.CopyResource(&self.color, input) };
        transition(
            list,
            &self.color,
            D3D12_RESOURCE_STATE_COPY_DEST,
            D3D12_RESOURCE_STATE_COMMON,
        );
        transition(
            list,
            input,
            D3D12_RESOURCE_STATE_COPY_SOURCE,
            D3D12_RESOURCE_STATE_COMMON,
        );
    }
}

fn texture(
    device: &ID3D12Device,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
    flags: D3D12_RESOURCE_FLAGS,
) -> Result<ID3D12Resource> {
    resource(
        device,
        D3D12_HEAP_TYPE_DEFAULT,
        &D3D12_RESOURCE_DESC {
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
            Flags: flags,
            ..Default::default()
        },
        D3D12_RESOURCE_STATE_COMMON,
    )
}

fn resource(
    device: &ID3D12Device,
    heap: windows::Win32::Graphics::Direct3D12::D3D12_HEAP_TYPE,
    desc: &D3D12_RESOURCE_DESC,
    state: D3D12_RESOURCE_STATES,
) -> Result<ID3D12Resource> {
    let heap = D3D12_HEAP_PROPERTIES {
        Type: heap,
        CreationNodeMask: 1,
        VisibleNodeMask: 1,
        ..Default::default()
    };
    let mut resource = None;
    unsafe {
        device.CreateCommittedResource(
            &heap,
            D3D12_HEAP_FLAG_NONE,
            desc,
            state,
            None,
            &mut resource,
        )
    }
    .context("Create DLSS NR D3D12 resource")?;
    resource.context("D3D12 returned no DLSS NR resource")
}

pub(super) struct GuideUpload {
    resource: ID3D12Resource,
    width: u32,
    height: u32,
    pitch: u32,
}

impl GuideUpload {
    pub(super) fn new(device: &ID3D12Device, width: u32, height: u32) -> Result<Self> {
        let pitch = (width * 4).next_multiple_of(D3D12_TEXTURE_DATA_PITCH_ALIGNMENT);
        let size = u64::from(pitch) * u64::from(height);
        let resource = resource(
            device,
            D3D12_HEAP_TYPE_UPLOAD,
            &D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                Width: size,
                Height: 1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                ..Default::default()
            },
            D3D12_RESOURCE_STATE_GENERIC_READ,
        )?;
        let mut mapped = ptr::null_mut();
        unsafe {
            resource.Map(
                0,
                Some(&D3D12_RANGE { Begin: 0, End: 0 }),
                Some(&mut mapped),
            )?;
            mapped.cast::<u8>().write_bytes(0, size as usize);
            resource.Unmap(0, None);
        }
        Ok(Self {
            resource,
            width,
            height,
            pitch,
        })
    }

    fn copy_to(
        &self,
        list: &ID3D12GraphicsCommandList,
        target: &ID3D12Resource,
        format: DXGI_FORMAT,
    ) {
        transition(
            list,
            target,
            D3D12_RESOURCE_STATE_COMMON,
            D3D12_RESOURCE_STATE_COPY_DEST,
        );
        let mut source = D3D12_TEXTURE_COPY_LOCATION {
            pResource: ManuallyDrop::new(Some(self.resource.clone())),
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                    Offset: 0,
                    Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                        Format: format,
                        Width: self.width,
                        Height: self.height,
                        Depth: 1,
                        RowPitch: self.pitch,
                    },
                },
            },
        };
        let mut destination = D3D12_TEXTURE_COPY_LOCATION {
            pResource: ManuallyDrop::new(Some(target.clone())),
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                SubresourceIndex: 0,
            },
        };
        unsafe {
            list.CopyTextureRegion(&destination, 0, 0, 0, &source, None);
            ManuallyDrop::drop(&mut source.pResource);
            ManuallyDrop::drop(&mut destination.pResource);
        }
        transition(
            list,
            target,
            D3D12_RESOURCE_STATE_COPY_DEST,
            D3D12_RESOURCE_STATE_COMMON,
        );
    }
}

pub(super) struct SetupCommands {
    pub(super) list: ID3D12GraphicsCommandList,
    _allocator: ID3D12CommandAllocator,
    fence: ID3D12Fence,
    event: OwnedHandle,
    submitted: bool,
    signaled: bool,
    event_armed: bool,
}

impl SetupCommands {
    pub(super) fn new(device: &ID3D12Device) -> Result<Self> {
        let allocator: ID3D12CommandAllocator =
            unsafe { device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT) }?;
        let list = unsafe {
            device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None)
        }?;
        let fence = unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }?;
        let event = unsafe {
            OwnedHandle::from_raw_handle(CreateEventW(None, false, false, PCWSTR::null())?.0)
        };
        Ok(Self {
            list,
            _allocator: allocator,
            fence,
            event,
            submitted: false,
            signaled: false,
            event_armed: false,
        })
    }

    pub(super) fn submit(&mut self, queue: &ID3D12CommandQueue) -> Result<()> {
        unsafe {
            self.list.Close()?;
            let command_list: ID3D12CommandList = self.list.cast()?;
            queue.ExecuteCommandLists(&[Some(command_list)]);
        }
        self.submitted = true;
        eprintln!("DLSS NR: submitted initialization commands");
        Ok(())
    }

    pub(super) fn safe_to_release(&self, device: &ID3D12Device) -> bool {
        !self.submitted
            || unsafe { self.fence.GetCompletedValue() } != 0
            || unsafe { device.GetDeviceRemovedReason() }.is_err()
    }

    pub(super) fn wait(&mut self, queue: &ID3D12CommandQueue, timeout_ms: u32) -> Result<()> {
        if !self.signaled {
            unsafe { queue.Signal(&self.fence, 1) }.context("Signal DLSS NR initialization")?;
            self.signaled = true;
            eprintln!("DLSS NR: signaled initialization fence");
        }
        let event = HANDLE(self.event.as_raw_handle());
        if !self.event_armed {
            unsafe { self.fence.SetEventOnCompletion(1, event) }
                .context("Arm the DLSS NR initialization event")?;
            self.event_armed = true;
        }
        match unsafe { WaitForSingleObject(event, timeout_ms) } {
            WAIT_OBJECT_0 => {}
            WAIT_TIMEOUT if unsafe { self.fence.GetCompletedValue() } != 0 => {}
            WAIT_TIMEOUT => bail!("DLSS NR initialization GPU fence timed out"),
            WAIT_FAILED => {
                return Err(io::Error::last_os_error()).context("Wait for DLSS NR initialization");
            }
            status => bail!("Wait for DLSS NR initialization returned {:#x}", status.0),
        }
        ensure!(
            unsafe { self.fence.GetCompletedValue() } == 1,
            "DLSS NR D3D12 device was lost during initialization"
        );
        Ok(())
    }
}

pub(super) fn transition(
    list: &ID3D12GraphicsCommandList,
    resource: &ID3D12Resource,
    before: D3D12_RESOURCE_STATES,
    after: D3D12_RESOURCE_STATES,
) {
    let mut barrier = D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                pResource: ManuallyDrop::new(Some(resource.clone())),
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
