//! Optional timestamp pairs bracket application GPU commands. Each queue
//! reuses its own slots only after the corresponding submission fence retires.
//! No polling thread, extra queue waits or readback allocation in normal mode.
use anyhow::{Context, Result, ensure};
use windows::Win32::Graphics::{Direct3D12::*, Dxgi::Common::DXGI_SAMPLE_DESC};

const PAIR_BYTES: usize = std::mem::size_of::<[u64; 2]>();

pub(super) struct Clock {
    label: &'static str,
    heap: ID3D12QueryHeap,
    readback: ID3D12Resource,
    hz: u64,
    pub(super) sample_ms: Option<f64>,
    total_us: f64,
    max_us: f64,
    samples: u32,
}

impl Clock {
    pub(super) fn new(
        device: &ID3D12Device,
        queue: &ID3D12CommandQueue,
        label: &'static str,
        slots: usize,
    ) -> Result<Self> {
        let hz = unsafe { queue.GetTimestampFrequency()? };
        ensure!(hz > 0, "invalid GPU clock");
        let mut heap = None;
        let mut readback = None;
        unsafe {
            device.CreateQueryHeap(
                &D3D12_QUERY_HEAP_DESC {
                    Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP,
                    Count: (slots * 2) as u32,
                    NodeMask: 0,
                },
                &mut heap,
            )?;
            device.CreateCommittedResource(
                &D3D12_HEAP_PROPERTIES {
                    Type: D3D12_HEAP_TYPE_READBACK,
                    CreationNodeMask: 1,
                    VisibleNodeMask: 1,
                    ..Default::default()
                },
                D3D12_HEAP_FLAG_NONE,
                &D3D12_RESOURCE_DESC {
                    Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                    Width: (slots * PAIR_BYTES) as u64,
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
                D3D12_RESOURCE_STATE_COPY_DEST,
                None,
                &mut readback,
            )?;
        }
        Ok(Self {
            label,
            heap: heap.context("missing query heap")?,
            readback: readback.context("missing readback")?,
            hz,
            sample_ms: None,
            total_us: 0.,
            max_us: 0.,
            samples: 0,
        })
    }

    pub(super) fn start(&self, list: &ID3D12GraphicsCommandList, slot: usize) {
        unsafe {
            list.EndQuery(&self.heap, D3D12_QUERY_TYPE_TIMESTAMP, (slot * 2) as u32);
        }
    }

    pub(super) fn finish(&self, list: &ID3D12GraphicsCommandList, slot: usize) {
        let first = (slot * 2) as u32;
        unsafe {
            list.EndQuery(&self.heap, D3D12_QUERY_TYPE_TIMESTAMP, first + 1);
            list.ResolveQueryData(
                &self.heap,
                D3D12_QUERY_TYPE_TIMESTAMP,
                first,
                2,
                &self.readback,
                (slot * PAIR_BYTES) as u64,
            );
        }
    }

    pub(super) fn sample(&mut self, slot: usize) {
        let offset = slot * PAIR_BYTES;
        let mut mapped = std::ptr::null_mut();
        // The slot fence has already completed. Map returns the buffer base,
        // not the offset of the requested range. Other slots may be in use.
        let [begin, end] = unsafe {
            if self
                .readback
                .Map(
                    0,
                    Some(&D3D12_RANGE {
                        Begin: offset,
                        End: offset + PAIR_BYTES,
                    }),
                    Some(&mut mapped),
                )
                .is_err()
            {
                return;
            }
            let pair = mapped.cast::<[u64; 2]>().add(slot).read_unaligned();
            self.readback
                .Unmap(0, Some(&D3D12_RANGE { Begin: 0, End: 0 }));
            pair
        };
        let Some(delta) = end.checked_sub(begin) else {
            return;
        };
        let us = delta as f64 * 1_000_000. / self.hz as f64;
        // Consume each completed query exactly once. Averaging here would hide
        // the tail and count a previous frame again when a queue sits idle.
        self.sample_ms = Some(us / 1000.);
        if !super::abi::tracing_enabled() {
            return;
        }
        self.total_us += us;
        self.max_us = self.max_us.max(us);
        self.samples += 1;
        if self.samples == 30 {
            eprintln!(
                "Video GPU {}: {} lists, mean {:.2} ms, peak {:.2} ms",
                self.label,
                self.samples,
                self.total_us / (1000. * f64::from(self.samples)),
                self.max_us / 1000.
            );
            self.samples = 0;
            self.max_us = 0.;
            self.total_us = 0.;
        }
    }
}
