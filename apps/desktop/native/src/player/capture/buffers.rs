//! Host-only storage for the isolated enhanced recording pipe. There is one
//! reader. Neither the GPU submission thread nor the UI waits on this lock.
use super::Captions;
use anyhow::{Context, Result};
use openplayer_video_effects::OutputFrame;
use std::{
    sync::{Arc, Mutex, Weak},
    time::Duration,
};

const BUDGET: usize = 128 * 1024 * 1024;
const KEEP: usize = 2;

#[derive(Clone, Default)]
pub(in crate::player) struct FramePool(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    size: [u32; 2],
    // Includes the pipe, pending samples and the writer until write_all returns.
    in_use: usize,
    overlay_hint: usize,
    idle: Vec<Vec<u8>>,
    closed: bool,
}

impl FramePool {
    pub(in crate::player) fn acquire(&self, size: [u32; 2]) -> Option<Vec<u8>> {
        let len = size[0] as usize * size[1] as usize * 4;
        debug_assert!(len <= BUDGET);
        let mut state = self.0.lock().unwrap();
        if state.size != size {
            state.idle.clear();
            state.size = size;
        }
        // Leave space for the next subtitle layer. Without this a fast reader
        // could repeatedly claim the space before the recorder attaches it.
        if state.closed || (state.in_use != 0 && state.in_use + len + state.overlay_hint > BUDGET) {
            return None;
        }
        let spare = state.idle.pop();
        state.in_use += len;
        drop(state);
        Some(spare.unwrap_or_else(|| vec![0; len]))
    }

    pub(in crate::player) fn detach(&self, bytes: usize) {
        self.0.lock().unwrap().in_use -= bytes;
    }

    pub(in crate::player) fn attach(
        &self,
        frame: OutputFrame,
        overlay: Option<Arc<image::RgbaImage>>,
    ) -> Option<Sample> {
        let bytes = overlay.as_ref().map_or(0, |s| s.as_raw().capacity());
        let mut state = self.0.lock().unwrap();
        state.overlay_hint = bytes;
        let mut sample = Sample {
            frame,
            overlay: None,
            pool: Arc::downgrade(&self.0),
        };
        let total = state.in_use + bytes;
        // Preserve single-frame progress at very high resolutions even when
        // the external subtitle layer alone takes us over the queue limit.
        if total > BUDGET && state.in_use != sample.frame.rgba.capacity() {
            drop(state);
            return None;
        }
        while !state.idle.is_empty()
            && total + state.idle.iter().map(Vec::capacity).sum::<usize>() > BUDGET
        {
            state.idle.pop();
        }
        state.in_use = total;
        sample.overlay = overlay;
        Some(sample)
    }
}

pub(in crate::player) struct Sample {
    pub(super) frame: OutputFrame,
    pub(super) overlay: Option<Arc<image::RgbaImage>>,
    pool: Weak<Mutex<State>>,
}

impl Drop for Sample {
    fn drop(&mut self) {
        let Some(pool) = self.pool.upgrade() else {
            return;
        };
        let mut state = pool.lock().unwrap();
        let charge =
            self.frame.rgba.capacity() + self.overlay.as_ref().map_or(0, |s| s.as_raw().capacity());
        state.in_use -= charge;
        if !state.closed
            && state.size == self.frame.size
            && state.idle.len() < KEEP
            && charge <= BUDGET
        {
            state.idle.push(std::mem::take(&mut self.frame.rgba));
        }
    }
}

pub(in crate::player) struct OutputStream {
    pub inner: openplayer_video_effects::OutputStream,
    pub pool: Option<FramePool>,
}

impl Drop for OutputStream {
    fn drop(&mut self) {
        // The pipe reader can outlive the stream while a remote write is
        // finishing. Do not retain idle frames or refill the cache on shutdown.
        if let Some(pool) = &self.pool {
            let mut state = pool.0.lock().unwrap();
            state.closed = true;
            state.idle.clear();
        }
    }
}

impl OutputStream {
    pub(super) fn poll(&self, captions: Option<&Captions>) -> Result<Option<Sample>> {
        let pool = self.pool.as_ref().context("Expected a recording stream")?;
        let Some(frame) = self.inner.poll(Duration::from_millis(50))? else {
            return Ok(None);
        };
        let overlay = captions.and_then(|layer| layer.lock().ok()?.clone());
        Ok(pool.attach(frame, overlay))
    }

    // Screenshots and test probes take ownership of their pixels permanently.
    pub(in crate::player) fn recv_timeout(&self, timeout: Duration) -> Result<OutputFrame> {
        let frame = self.inner.recv_timeout(timeout)?;
        if let Some(pool) = &self.pool {
            pool.detach(frame.rgba.capacity());
        }
        Ok(frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc, time::Instant};

    fn checkout(pool: &FramePool, size: [u32; 2]) -> OutputFrame {
        OutputFrame {
            size,
            rgba: pool.acquire(size).unwrap(),
            timestamp: Instant::now(),
            interpolated: false,
            media_seconds: Some(0.),
        }
    }

    #[test]
    fn frames_are_reclaimed_on_queue_rejection_and_only_reused_at_the_same_size() {
        let pool = FramePool::default();
        let size = [32, 16];
        let frame = checkout(&pool, size);
        let ptr = frame.rgba.as_ptr();
        let a = pool.attach(frame, None).unwrap();
        let b = pool.attach(checkout(&pool, size), None).unwrap();
        let c = pool.attach(checkout(&pool, size), None).unwrap();
        assert_ne!(b.frame.rgba.as_ptr(), ptr);
        let (tx, _rx) = mpsc::sync_channel(0);
        assert!(tx.try_send(a).is_err());
        let recycled = checkout(&pool, size);
        assert_eq!(recycled.rgba.as_ptr(), ptr);
        drop(pool.attach(recycled, None));
        drop(b);
        drop(c);
        assert_eq!(pool.0.lock().unwrap().idle.len(), KEEP);
        let old = pool.attach(checkout(&pool, size), None).unwrap();
        let new = pool.attach(checkout(&pool, [16, 32]), None).unwrap();
        drop(old);
        assert!(pool.0.lock().unwrap().idle.is_empty());
        drop(new);
        assert_eq!(pool.0.lock().unwrap().in_use, 0);
    }

    #[test]
    fn recording_budget_counts_held_frames_and_subtitle_capacity_until_write_finishes() {
        let pool = FramePool::default();
        let image = image::RgbaImage::from_raw(1, 1, {
            let mut pixels = Vec::with_capacity(1024);
            pixels.resize(4, 255);
            pixels
        })
        .unwrap();
        let held = pool
            .attach(checkout(&pool, [1, 1]), Some(Arc::new(image)))
            .unwrap();
        assert_eq!(pool.0.lock().unwrap().in_use, 1028);
        assert!(pool.acquire([8192, 4096]).is_none());
        drop(held);
        assert_eq!(pool.0.lock().unwrap().in_use, 0);
        let next = pool.attach(checkout(&pool, [2, 1]), None).unwrap();
        assert_eq!(pool.0.lock().unwrap().overlay_hint, 0);
        let live = Arc::downgrade(&pool.0);
        drop(pool);
        assert!(
            live.upgrade().is_none(),
            "pending samples must not retain idle buffers"
        );
        drop(next);
    }

    #[test]
    fn full_queue_recovers_when_a_large_overlay_arrives() {
        let pool = FramePool::default();
        // Simulate a slow encoder with only two 1x1 frame slots left.
        pool.0.lock().unwrap().in_use = BUDGET - 8;
        let frame = checkout(&pool, [1, 1]);
        let second = checkout(&pool, [1, 1]);
        let layer = Arc::new(image::RgbaImage::new(1, 1));
        assert!(pool.attach(frame, Some(layer.clone())).is_none());
        assert!(pool.acquire([1, 1]).is_none());
        let held = pool.attach(second, Some(layer)).unwrap();
        let state = pool.0.lock().unwrap();
        assert_eq!(state.in_use, BUDGET);
        assert!(state.idle.is_empty());
        drop(state);
        drop(held);
        assert_eq!(pool.0.lock().unwrap().in_use, BUDGET - 8);
    }

    #[test]
    fn stream_failure_releases_idle_buffers_before_the_last_write_returns() -> Result<()> {
        let pool = FramePool::default();
        let (tx, rx) = mpsc::sync_channel(1);
        let live = Arc::new(());
        let stream = OutputStream {
            inner: openplayer_video_effects::OutputStream::from_receiver(
                rx,
                live.clone(),
                Arc::downgrade(&live),
            ),
            pool: Some(pool.clone()),
        };
        tx.send(Ok(checkout(&pool, [8, 8]))).unwrap();
        let writing = stream.poll(None)?.unwrap();
        drop(pool.attach(checkout(&pool, [8, 8]), None));
        assert_eq!(pool.0.lock().unwrap().idle.len(), 1);
        tx.send(Err(anyhow::anyhow!("readback failed"))).unwrap();
        assert!(stream.poll(None).is_err());
        drop(stream);
        assert!(pool.0.lock().unwrap().idle.is_empty());
        assert!(pool.acquire([8, 8]).is_none());
        drop(writing);
        let state = pool.0.lock().unwrap();
        assert_eq!(state.in_use, 0);
        assert!(state.idle.is_empty());
        Ok(())
    }
}
