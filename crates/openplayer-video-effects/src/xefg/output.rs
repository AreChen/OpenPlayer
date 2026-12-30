//! Optional bounded readback from the real presentation queue. Recycling,
//! fence waits and CPU copies run off the presentation and window threads.
use super::gpu::{COLOR_FORMAT, transfer, transition};
use anyhow::{Context, Result, ensure};
use std::{
    borrow::Cow,
    mem::ManuallyDrop,
    sync::{
        Arc, Mutex, Weak,
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};
use windows::{
    Win32::Graphics::{Direct3D12::*, Dxgi::Common::DXGI_SAMPLE_DESC},
    core::Interface,
};

pub struct OutputFrame {
    pub size: [u32; 2],
    pub rgba: Vec<u8>,
    pub timestamp: Instant,
    pub interpolated: bool,
    pub media_seconds: Option<f64>,
}

pub struct OutputStream {
    frames: Receiver<Result<OutputFrame>>,
    // Dropping the reader stops submission even if playback is paused.
    _owner: Arc<dyn Send + Sync>,
    session: Weak<()>,
}
impl OutputStream {
    /// Adapt a bounded frame receiver to the same consumer API as a GPU
    /// readback tap. Dropping the stream notifies the broker via the weak token.
    pub fn from_receiver(
        frames: Receiver<Result<OutputFrame>>,
        owner: Arc<dyn Send + Sync>,
        session: Weak<()>,
    ) -> Self {
        Self {
            frames,
            _owner: owner,
            session,
        }
    }
    pub fn poll(&self, timeout: Duration) -> Result<Option<OutputFrame>> {
        match self.frames.recv_timeout(timeout) {
            Ok(frame) => frame.map(Some),
            Err(mpsc::RecvTimeoutError::Timeout) if self.session.strong_count() > 0 => Ok(None),
            Err(_) => anyhow::bail!("Enhanced output session ended"),
        }
    }

    pub fn recv_timeout(&self, timeout: Duration) -> Result<OutputFrame> {
        self.frames
            .recv_timeout(timeout)
            .context("Waiting for enhanced video output")?
    }
}

#[derive(Clone)]
pub(crate) struct Tap {
    owner: Weak<Mutex<Producer>>,
    _session: Arc<()>,
    previous: Option<f64>,
    current: Option<f64>,
}

struct Producer {
    queue: ID3D12CommandQueue,
    device: ID3D12Device,
    free: Receiver<Option<Slot>>,
    pending: Option<SyncSender<Result<Pending>>>,
    once: bool,
    cadence: Limit,
}

#[derive(Default)]
struct Limit {
    period: Option<Duration>,
    next: Option<Instant>,
}

impl Limit {
    fn accept(&mut self, now: Instant) -> bool {
        let Some(period) = self.period else {
            return true;
        };
        let next = self.next.unwrap_or(now);
        if now < next {
            return false;
        }
        self.next = Some(if now >= next + period { now } else { next } + period);
        true
    }
}

struct Pending {
    slot: Slot,
    timestamp: Instant,
    interpolated: bool,
    media_seconds: Option<f64>,
}

fn readbacks(
    work: Receiver<Result<Pending>>,
    writer: SyncSender<Result<OutputFrame>>,
    recycle: SyncSender<Option<Slot>>,
) {
    while let Ok(job) = work.recv() {
        match job.and_then(|mut job| {
            let rgba = job.slot.read()?;
            let frame = OutputFrame {
                size: job.slot.size,
                rgba,
                timestamp: job.timestamp,
                interpolated: job.interpolated,
                media_seconds: job.media_seconds,
            };
            Ok((frame, job.slot))
        }) {
            Ok((frame, slot)) => {
                let _ = writer.try_send(Ok(frame));
                let _ = recycle.try_send(Some(slot));
            }
            Err(error) => {
                let _ = writer.try_send(Err(error));
                break;
            }
        }
    }
    // This worker owns the only sender. Even a full frame queue will
    // disconnect once drained, without waiting for a paused producer.
    drop(writer);
    drop(recycle);
    for job in work.into_iter().flatten() {
        let _ = job.slot.retire();
    }
}

impl Tap {
    pub(super) fn new(
        device: &ID3D12Device,
        queue: &ID3D12CommandQueue,
        once: bool,
        max_fps: Option<u32>,
    ) -> Result<(Self, OutputStream)> {
        ensure!(
            max_fps.is_none_or(|n| (1..=240).contains(&n)),
            "Invalid capture frame rate"
        );
        let depth = if once { 1 } else { 3 };
        let (pending, work) = mpsc::sync_channel(depth);
        let (recycle, free) = mpsc::sync_channel(depth);
        let (send, frames) = mpsc::sync_channel(depth);
        for _ in 0..depth {
            recycle.try_send(None).unwrap();
        }
        thread::Builder::new()
            .name("video-output".into())
            .spawn(move || readbacks(work, send, recycle))?;
        let owner = Arc::new(Mutex::new(Producer {
            queue: queue.clone(),
            device: device.clone(),
            free,
            pending: Some(pending),
            once,
            cadence: Limit {
                period: max_fps.map(|n| Duration::from_secs_f64(1. / f64::from(n))),
                next: None,
            },
        }));
        let session = Arc::new(());
        Ok((
            Self {
                owner: Arc::downgrade(&owner),
                _session: session.clone(),
                previous: None,
                current: None,
            },
            OutputStream {
                frames,
                _owner: owner,
                session: Arc::downgrade(&session),
            },
        ))
    }

    pub(super) fn active(&self) -> bool {
        self.owner.strong_count() > 0
    }

    pub(super) fn position(&mut self, seconds: Option<f64>) {
        self.previous = self.current;
        self.current = seconds.filter(|t| t.is_finite());
    }

    pub(crate) fn submit(
        &self,
        texture: &ID3D12Resource,
        timestamp: Instant,
        index: u32,
        count: u32,
    ) {
        let interpolated = index + 1 < count;
        let media_seconds = match (self.previous, self.current) {
            (Some(a), Some(b)) if interpolated && a < b => {
                Some(a + (b - a) * f64::from(index + 1) / f64::from(count))
            }
            (_, pts) => pts,
        };
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        let Ok(mut producer) = owner.try_lock() else {
            return;
        };
        let producer = &mut *producer;
        let Some(pending) = &producer.pending else {
            return;
        };
        if !producer.cadence.accept(timestamp) {
            return;
        }
        let Ok(slot) = producer.free.try_recv() else {
            return;
        };
        let result = (|| -> Result<()> {
            let desc = unsafe { texture.GetDesc() };
            let size = [u32::try_from(desc.Width)?, desc.Height];
            ensure!(
                desc.Format == COLOR_FORMAT
                    && desc.SampleDesc.Count == 1
                    && desc.MipLevels == 1
                    && desc.DepthOrArraySize == 1,
                "Unsupported video texture"
            );
            let mut slot = match slot {
                Some(slot) if slot.size == size => slot,
                _ => Slot::new(&producer.device, &desc, size)?,
            };
            slot.copy(&producer.queue, texture)?;
            // Each submission consumes one free slot. Work can never exceed depth.
            if let Err(e) = pending.try_send(Ok(Pending {
                slot,
                timestamp,
                interpolated,
                media_seconds,
            })) {
                let (mpsc::TrySendError::Full(job) | mpsc::TrySendError::Disconnected(job)) = e;
                let job = job?;
                thread::spawn(move || {
                    let _ = job.slot.retire();
                });
                anyhow::bail!("Video output worker unavailable");
            }
            Ok(())
        })();
        if let Err(e) = result {
            // Close after the already submitted work even if the error
            // itself cannot fit. Never wait for the capture client here.
            if let Some(pending) = producer.pending.take() {
                let _ = pending.try_send(Err(e));
            }
        } else if producer.once {
            producer.pending = None;
        }
    }
}

mod offline;
pub use offline::OfflineProcessor;

struct Slot {
    size: [u32; 2],
    buffer: ID3D12Resource,
    layout: D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
    bytes: usize,
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    fence: ID3D12Fence,
    value: u64,
}

impl Slot {
    fn new(device: &ID3D12Device, desc: &D3D12_RESOURCE_DESC, size: [u32; 2]) -> Result<Self> {
        Self::staging(device, desc, size, false)
    }

    fn staging(
        device: &ID3D12Device,
        desc: &D3D12_RESOURCE_DESC,
        size: [u32; 2],
        upload: bool,
    ) -> Result<Self> {
        let mut layout = D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default();
        let mut bytes = 0;
        let mut buffer = None;
        unsafe {
            device.GetCopyableFootprints(
                desc,
                0,
                1,
                0,
                Some(&mut layout),
                None,
                None,
                Some(&mut bytes),
            );
            ensure!(
                (1..=128 * 1024 * 1024).contains(&bytes),
                "Invalid video output size"
            );
            device.CreateCommittedResource(
                &D3D12_HEAP_PROPERTIES {
                    Type: if upload {
                        D3D12_HEAP_TYPE_UPLOAD
                    } else {
                        D3D12_HEAP_TYPE_READBACK
                    },
                    CreationNodeMask: 1,
                    VisibleNodeMask: 1,
                    ..Default::default()
                },
                D3D12_HEAP_FLAG_NONE,
                &D3D12_RESOURCE_DESC {
                    Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                    Width: bytes,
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
                if upload {
                    D3D12_RESOURCE_STATE_GENERIC_READ
                } else {
                    D3D12_RESOURCE_STATE_COPY_DEST
                },
                None,
                &mut buffer,
            )?;
            let allocator: ID3D12CommandAllocator =
                device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)?;
            let list: ID3D12GraphicsCommandList =
                device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None)?;
            list.Close()?;
            Ok(Self {
                size,
                buffer: buffer.context("Missing output texture")?,
                layout,
                bytes: bytes as usize,
                allocator,
                list,
                fence: device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?,
                value: 0,
            })
        }
    }

    fn copy(&mut self, queue: &ID3D12CommandQueue, texture: &ID3D12Resource) -> Result<()> {
        unsafe {
            self.allocator.Reset()?;
            self.list.Reset(&self.allocator, None)?;
        }
        self.record_copy(&self.list, texture);
        unsafe {
            self.list.Close()?;
            queue.ExecuteCommandLists(&[Some(self.list.cast()?)]);
            self.value += 1;
            queue.Signal(&self.fence, self.value)?;
        }
        Ok(())
    }

    // The caller owns the submission and must retire its fence before mapping.
    fn record_copy(&self, list: &ID3D12GraphicsCommandList, texture: &ID3D12Resource) {
        transition(
            list,
            texture,
            D3D12_RESOURCE_STATE_PRESENT,
            D3D12_RESOURCE_STATE_COPY_SOURCE,
        );
        transfer::copy(
            list,
            D3D12_TEXTURE_COPY_LOCATION {
                pResource: ManuallyDrop::new(Some(self.buffer.clone())),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    PlacedFootprint: self.layout,
                },
            },
            transfer::texture_location(texture),
        );
        transition(
            list,
            texture,
            D3D12_RESOURCE_STATE_COPY_SOURCE,
            D3D12_RESOURCE_STATE_PRESENT,
        );
    }

    fn retire(&self) -> Result<()> {
        // A null event blocks only this worker until the fence completes.
        unsafe {
            let mut completed = self.fence.GetCompletedValue();
            if completed < self.value {
                self.fence
                    .SetEventOnCompletion(self.value, Default::default())?;
                completed = self.fence.GetCompletedValue();
            }
            ensure!(
                completed != u64::MAX && completed >= self.value,
                "Video output device lost"
            );
        }
        Ok(())
    }

    fn read(&mut self) -> Result<Vec<u8>> {
        self.read_with(None, |rgba| Ok(rgba.into_owned()))
    }

    fn read_with<T>(
        &mut self,
        mut scratch: Option<&mut Vec<u8>>,
        consume: impl FnOnce(Cow<'_, [u8]>) -> Result<T>,
    ) -> Result<T> {
        self.retire()?;
        let width = self.size[0] as usize * 4;
        let height = self.size[1] as usize;
        let pitch = self.layout.Footprint.RowPitch as usize;
        ensure!(
            pitch >= width && height > 0 && (height - 1) * pitch + width <= self.bytes,
            "Invalid capture pitch"
        );
        struct ReadMap<'a>(&'a ID3D12Resource);
        impl Drop for ReadMap<'_> {
            fn drop(&mut self) {
                unsafe { self.0.Unmap(0, Some(&D3D12_RANGE::default())) };
            }
        }
        let mut mapped = std::ptr::null_mut();
        // The copy has retired. Borrow tightly packed RGBA only during the
        // synchronous callback. Never expose row padding or retain the mapping.
        unsafe {
            self.buffer.Map(0, None, Some(&mut mapped))?;
            let map = ReadMap(&self.buffer);
            let data = mapped.cast::<u8>();
            if pitch == width {
                return consume(Cow::Borrowed(std::slice::from_raw_parts(
                    data,
                    width * height,
                )));
            }
            // Offline exports reuse one packed buffer for non-aligned widths.
            // Real-time capture transfers ownership to another thread.
            let mut owned = Vec::new();
            let rgba = scratch.as_deref_mut().unwrap_or(&mut owned);
            rgba.clear();
            rgba.reserve(width * height);
            for y in 0..height {
                rgba.extend_from_slice(std::slice::from_raw_parts(data.add(y * pitch), width));
            }
            drop(map);
            match scratch {
                Some(buffer) => consume(Cow::Borrowed(buffer)),
                None => consume(Cow::Owned(owned)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_readback_ends_a_full_stream_even_while_the_session_is_live() {
        for full in [false, true] {
            let (pending, work) = mpsc::sync_channel(1);
            let (writer, frames) = mpsc::sync_channel(1);
            let (recycle, _free) = mpsc::sync_channel(1);
            let live = Arc::new(());
            let stream = OutputStream::from_receiver(frames, live.clone(), Arc::downgrade(&live));
            if full {
                writer
                    .try_send(Ok(OutputFrame {
                        size: [1, 1],
                        rgba: vec![0; 4],
                        timestamp: Instant::now(),
                        interpolated: false,
                        media_seconds: None,
                    }))
                    .unwrap();
            }
            pending
                .try_send(Err(anyhow::anyhow!("readback failed")))
                .unwrap();
            drop(pending);
            readbacks(work, writer, recycle);
            if full {
                assert!(stream.poll(Duration::ZERO).unwrap().is_some());
            }
            assert!(stream.poll(Duration::ZERO).is_err());
        }
    }

    #[test]
    fn cap_skips_real_frames_without_catchup_bursts() {
        let start = Instant::now();
        let mut limit = Limit {
            period: Some(Duration::from_secs_f64(1. / 30.)),
            next: None,
        };
        let count = (0..120)
            .filter(|i| limit.accept(start + Duration::from_secs_f64(*i as f64 / 120.)))
            .count();
        assert_eq!(count, 30);
        assert!(limit.accept(start + Duration::from_secs(5)));
        assert!(!limit.accept(start + Duration::from_millis(5001)));
    }
}
