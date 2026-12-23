use std::{
    mem::ManuallyDrop,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
};

use anyhow::{Context, Result, ensure};
use windows::{
    Win32::{
        Foundation::{GENERIC_ALL, HANDLE},
        Graphics::{
            Direct3D12::{
                D3D12_FENCE_FLAG_SHARED, D3D12_FENCE_FLAG_SHARED_CROSS_ADAPTER, D3D12_HEAP_DESC,
                D3D12_HEAP_FLAG_NONE, D3D12_HEAP_FLAG_SHARED, D3D12_HEAP_FLAG_SHARED_CROSS_ADAPTER,
                D3D12_HEAP_PROPERTIES, D3D12_HEAP_TYPE_DEFAULT, D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
                D3D12_RESOURCE_DESC, D3D12_RESOURCE_DIMENSION_BUFFER,
                D3D12_RESOURCE_DIMENSION_TEXTURE2D, D3D12_RESOURCE_FLAG_ALLOW_CROSS_ADAPTER,
                D3D12_RESOURCE_STATE_COMMON, D3D12_TEXTURE_COPY_LOCATION,
                D3D12_TEXTURE_COPY_LOCATION_0, D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                ID3D12Device, ID3D12DeviceChild, ID3D12Fence, ID3D12GraphicsCommandList,
                ID3D12Heap, ID3D12Resource,
            },
            Dxgi::Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC},
        },
    },
    core::{Interface, PCWSTR},
};

/// Each device owns a buffer view of the same shared heap. Using buffers keeps
/// the transfer independent of optional cross-adapter row-major textures.
pub(super) struct CrossAdapterCopy {
    sending: ID3D12Resource,
    receiving: ID3D12Resource,
    _sending_heap: ID3D12Heap,
    _receiving_heap: ID3D12Heap,
    layout: D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
}

impl CrossAdapterCopy {
    pub(super) fn new(
        sending: &ID3D12Device,
        receiving: &ID3D12Device,
        extent: [u32; 2],
    ) -> Result<Self> {
        let texture = video_texture_desc(extent);
        let mut layout = D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default();
        let mut size = 0;
        unsafe {
            sending.GetCopyableFootprints(
                &texture,
                0,
                1,
                0,
                Some(&mut layout),
                None,
                None,
                Some(&mut size),
            );
        }
        ensure!(
            size != 0 && size != u64::MAX,
            "invalid cross-adapter video footprint"
        );
        let buffer = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: size,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: sample(),
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            Flags: D3D12_RESOURCE_FLAG_ALLOW_CROSS_ADAPTER,
            ..Default::default()
        };
        let [send_allocation, receive_allocation] = [sending, receiving].map(|device| unsafe {
            device.GetResourceAllocationInfo(0, std::slice::from_ref(&buffer))
        });
        let size = send_allocation
            .SizeInBytes
            .max(receive_allocation.SizeInBytes);
        ensure!(
            size != 0 && size != u64::MAX,
            "unsupported cross-adapter video buffer"
        );
        let alignment = send_allocation.Alignment.max(receive_allocation.Alignment);
        ensure!(
            alignment.is_power_of_two(),
            "invalid cross-adapter heap alignment"
        );
        let heap_desc = D3D12_HEAP_DESC {
            SizeInBytes: size.next_multiple_of(alignment),
            Properties: default_heap(),
            Alignment: alignment,
            Flags: D3D12_HEAP_FLAG_SHARED | D3D12_HEAP_FLAG_SHARED_CROSS_ADAPTER,
        };
        let mut sending_heap = None;
        unsafe { sending.CreateHeap(&heap_desc, &mut sending_heap) }
            .context("create a shared cross-adapter video heap")?;
        let sending_heap: ID3D12Heap = sending_heap.context("missing cross-adapter video heap")?;
        let receiving_heap = share(sending, receiving, &sending_heap)
            .context("open the video heap on the receiving GPU")?;
        Ok(Self {
            sending: placed_buffer(sending, &sending_heap, &buffer)?,
            receiving: placed_buffer(receiving, &receiving_heap, &buffer)?,
            _sending_heap: sending_heap,
            _receiving_heap: receiving_heap,
            layout,
        })
    }

    pub(super) fn send(&self, list: &ID3D12GraphicsCommandList, texture: &ID3D12Resource) {
        copy(
            list,
            self.buffer_location(&self.sending),
            texture_location(texture),
        );
    }

    pub(super) fn receive(&self, list: &ID3D12GraphicsCommandList, texture: &ID3D12Resource) {
        copy(
            list,
            texture_location(texture),
            self.buffer_location(&self.receiving),
        );
    }

    fn buffer_location(&self, resource: &ID3D12Resource) -> D3D12_TEXTURE_COPY_LOCATION {
        D3D12_TEXTURE_COPY_LOCATION {
            pResource: ManuallyDrop::new(Some(resource.clone())),
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                PlacedFootprint: self.layout,
            },
        }
    }
}

pub(super) fn cross_adapter_fence(
    sending: &ID3D12Device,
    receiving: &ID3D12Device,
) -> Result<(ID3D12Fence, ID3D12Fence)> {
    let producer: ID3D12Fence = unsafe {
        sending.CreateFence(
            0,
            D3D12_FENCE_FLAG_SHARED | D3D12_FENCE_FLAG_SHARED_CROSS_ADAPTER,
        )
    }
    .context("create a cross-adapter GPU fence")?;
    let consumer = share(sending, receiving, &producer)
        .context("open the GPU fence on the receiving adapter")?;
    Ok((producer, consumer))
}

pub(in crate::xefg) fn local_video_texture(
    device: &ID3D12Device,
    extent: [u32; 2],
) -> Result<ID3D12Resource> {
    let mut resource = None;
    unsafe {
        device.CreateCommittedResource(
            &default_heap(),
            D3D12_HEAP_FLAG_NONE,
            &video_texture_desc(extent),
            D3D12_RESOURCE_STATE_COMMON,
            None,
            &mut resource,
        )
    }
    .context("create a local video texture on the receiving GPU")?;
    resource.context("missing receiving GPU video texture")
}

fn share<T: Interface>(
    sending: &ID3D12Device,
    receiving: &ID3D12Device,
    object: &impl Interface,
) -> Result<T> {
    let child: ID3D12DeviceChild = object.cast()?;
    let handle = unsafe {
        OwnedHandle::from_raw_handle(
            sending
                .CreateSharedHandle(&child, None, GENERIC_ALL.0, PCWSTR::null())?
                .0,
        )
    };
    let mut result = None;
    unsafe { receiving.OpenSharedHandle(HANDLE(handle.as_raw_handle()), &mut result)? };
    result.context("missing shared GPU object")
}

fn placed_buffer(
    device: &ID3D12Device,
    heap: &ID3D12Heap,
    desc: &D3D12_RESOURCE_DESC,
) -> Result<ID3D12Resource> {
    let mut buffer = None;
    unsafe {
        device.CreatePlacedResource(
            heap,
            0,
            desc,
            D3D12_RESOURCE_STATE_COMMON,
            None,
            &mut buffer,
        )
    }
    .context("make a buffer view of the cross-adapter video heap")?;
    buffer.context("missing view of the shared video heap")
}

fn default_heap() -> D3D12_HEAP_PROPERTIES {
    D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_DEFAULT,
        CreationNodeMask: 1,
        VisibleNodeMask: 1,
        ..Default::default()
    }
}

fn video_texture_desc([width, height]: [u32; 2]) -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: u64::from(width),
        Height: height,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: sample(),
        ..Default::default()
    }
}

fn sample() -> DXGI_SAMPLE_DESC {
    DXGI_SAMPLE_DESC {
        Count: 1,
        Quality: 0,
    }
}

pub(in crate::xefg) fn texture_location(resource: &ID3D12Resource) -> D3D12_TEXTURE_COPY_LOCATION {
    D3D12_TEXTURE_COPY_LOCATION {
        pResource: ManuallyDrop::new(Some(resource.clone())),
        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
            SubresourceIndex: 0,
        },
    }
}

pub(in crate::xefg) fn copy(
    list: &ID3D12GraphicsCommandList,
    mut dest: D3D12_TEXTURE_COPY_LOCATION,
    mut source: D3D12_TEXTURE_COPY_LOCATION,
) {
    unsafe {
        list.CopyTextureRegion(&dest, 0, 0, 0, &source, None);
        ManuallyDrop::drop(&mut dest.pResource);
        ManuallyDrop::drop(&mut source.pResource);
    }
}
