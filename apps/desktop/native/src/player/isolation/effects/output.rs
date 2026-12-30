//! Only an explicit enhanced screenshot/recording opens a readback pipe.
//! Never block presentation, allocate from an unbounded length or use a
//! worker-supplied offset. Dropping the reader cancels even a paused stream.
use super::*;
use crate::player::capture::{FramePool, OutputStream as CaptureStream};
use openplayer_video_effects::OutputFrame;
use std::{
    fs::File,
    io::{self, Read, Write},
    sync::mpsc,
    thread,
    time::Instant,
};
use windows_sys::Win32::{
    Foundation::WAIT_TIMEOUT,
    System::Threading::{CreateEventW, SetEvent, WaitForSingleObject},
};

struct Stop {
    event: OwnedHandle,
    _live: Arc<()>,
}
impl Drop for Stop {
    fn drop(&mut self) {
        unsafe { SetEvent(self.event.as_raw_handle()) };
    }
}

pub(super) fn forward(
    stream: OutputStream,
    mut out: File,
    event: OwnedHandle,
    once: bool,
) -> Result<()> {
    thread::Builder::new()
        .name("enhanced-output".into())
        .spawn(move || -> Result<()> {
            let start = Instant::now();
            while unsafe { WaitForSingleObject(event.as_raw_handle(), 0) } == WAIT_TIMEOUT {
                let Some(frame) = stream.poll(Duration::from_millis(50))? else {
                    continue;
                };
                for n in frame.size {
                    out.write_all(&n.to_le_bytes())?;
                }
                out.write_all(
                    &(frame.timestamp.saturating_duration_since(start).as_micros() as u64)
                        .to_le_bytes(),
                )?;
                out.write_all(&frame.media_seconds.unwrap_or(f64::NAN).to_le_bytes())?;
                out.write_all(&[frame.interpolated as u8])?;
                out.write_all(&frame.rgba)?;
                if once {
                    break;
                }
            }
            Ok(())
        })?;
    Ok(())
}

fn read_frame(
    input: &mut impl Read,
    start: Instant,
    pool: Option<&FramePool>,
) -> Result<Option<OutputFrame>> {
    let mut header = [0u8; 25];
    input.read_exact(&mut header)?;
    let w = u32::from_le_bytes(header[..4].try_into()?);
    let h = u32::from_le_bytes(header[4..8].try_into()?);
    let micros = u64::from_le_bytes(header[8..16].try_into()?);
    let pts = f64::from_le_bytes(header[16..24].try_into()?);
    // Match the 128 MiB recording slot and Matroska writer limits. Preserve
    // the one-shot screenshot bounds.
    let max_pixels = if pool.is_some() {
        32 * 1024 * 1024
    } else {
        8192 * 4320
    };
    ensure!(
        (1..=16384).contains(&w) && (1..=16384).contains(&h) && w * h <= max_pixels,
        "invalid capture extent"
    );
    ensure!(
        micros <= start.elapsed().as_micros() as u64 + 1_000_000
            && (pts.is_nan() || (0.0..=1.0e10).contains(&pts))
            && header[24] <= 1,
        "invalid capture metadata"
    );
    let len = (w * h * 4) as usize;
    let mut rgba = if let Some(pool) = pool {
        let Some(buffer) = pool.acquire([w, h]) else {
            // A slow encoder has filled the budget. Discard the payload, not
            // the next header, without allocating another full frame.
            let drained = io::copy(&mut input.take(len as u64), &mut io::sink())?;
            ensure!(drained == len as u64, "incomplete capture frame");
            return Ok(None);
        };
        buffer
    } else {
        vec![0u8; len]
    };
    if let Err(error) = input.read_exact(&mut rgba) {
        if let Some(pool) = pool {
            pool.detach(rgba.capacity());
        }
        return Err(error.into());
    }
    Ok(Some(OutputFrame {
        size: [w, h],
        rgba,
        timestamp: start + Duration::from_micros(micros),
        interpolated: header[24] == 1,
        media_seconds: pts.is_finite().then_some(pts),
    }))
}

impl Surface {
    pub(in crate::player) fn capture_output(
        &mut self,
        once: bool,
        max_fps: Option<u32>,
    ) -> Result<CaptureStream> {
        let (mut input, write) = io::pipe()?;
        let raw = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
        ensure!(!raw.is_null(), "cannot create output cancellation event");
        let event = unsafe { OwnedHandle::from_raw_handle(raw) };
        let stop = self.worker.process.duplicate(event.as_handle())?;
        let pipe = self.worker.process.duplicate(write.as_handle())?;
        drop(write);
        let start = Instant::now();
        self.ready(Command::Capture {
            once,
            max_fps,
            pipe,
            stop,
        })?;
        let live = Arc::new(());
        let (tx, rx) = mpsc::sync_channel(1);
        let pool = (!once).then(FramePool::default);
        let reader = pool.clone();
        let running = Arc::downgrade(&live);
        self.taps.push(running.clone());
        // Also cancel the remote tap if spawning the reader fails while paused.
        let owner = Arc::new(Stop { event, _live: live });
        thread::Builder::new()
            .name("enhanced-readback".into())
            .spawn(move || {
                while running.strong_count() > 0 {
                    let frame = match read_frame(&mut input, start, reader.as_ref()) {
                        Ok(None) => continue,
                        Ok(Some(frame)) => Ok(frame),
                        Err(error) => Err(error),
                    };
                    let last = frame.is_err() || once;
                    if tx.send(frame).is_err() || last {
                        break;
                    }
                }
            })?;
        Ok(CaptureStream {
            inner: OutputStream::from_receiver(rx, owner, Arc::downgrade(&self.session)),
            pool,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(w: u32, h: u32) -> [u8; 25] {
        let mut bytes = [0; 25];
        bytes[..4].copy_from_slice(&w.to_le_bytes());
        bytes[4..8].copy_from_slice(&h.to_le_bytes());
        bytes[16..24].copy_from_slice(&0.5f64.to_le_bytes());
        bytes
    }

    #[test]
    fn enhanced_readback_rejects_invalid_frames_before_reusing_pixels() -> Result<()> {
        let pool = FramePool::default();
        let start = Instant::now();
        for (at, byte) in [(0, 0), (15, 1), (24, 2)] {
            let mut bad = header(1, 1);
            bad[at] = byte;
            let mut input = bad.as_slice().chain(io::repeat(0).take(4));
            assert!(read_frame(&mut input, start, Some(&pool)).is_err());
            assert_eq!(input.into_inner().1.limit(), 4);
        }
        let too_large = header(8192, 4097);
        let mut source = too_large.as_slice().chain(io::repeat(0).take(4));
        assert!(read_frame(&mut source, start, Some(&pool)).is_err());
        assert_eq!(source.into_inner().1.limit(), 4);
        assert!(read_frame(&mut header(2, 1).as_slice(), start, Some(&pool)).is_err());
        let valid = header(1, 1);
        for pixels in [[1, 2, 3, 4], [0, 0, 0, 0]] {
            let mut source = valid.as_slice().chain(pixels.as_slice());
            let shot = read_frame(&mut source, start, None)?.unwrap();
            assert_eq!(shot.rgba, pixels);
            let mut source = valid.as_slice().chain(pixels.as_slice());
            let frame = read_frame(&mut source, start, Some(&pool))?.unwrap();
            assert_eq!(frame.rgba, pixels);
            assert_eq!(frame.media_seconds, Some(0.5));
            assert!(pool.attach(frame, None).is_some());
        }
        Ok(())
    }

    #[test]
    fn saturated_reader_skips_exactly_one_payload_and_validates_truncation() -> Result<()> {
        let start = Instant::now();
        let pool = FramePool::default();
        let held = pool.acquire([1, 1]).unwrap();
        let full = header(8192, 4096);
        let next = header(1, 1);
        let mut source = full
            .as_slice()
            .chain(io::repeat(0).take(128 * 1024 * 1024))
            .chain(next.as_slice())
            .chain([1, 2, 3, 4].as_slice());
        assert!(read_frame(&mut source, start, Some(&pool))?.is_none());
        assert!(read_frame(&mut full.as_slice(), start, Some(&pool)).is_err());
        pool.detach(held.capacity());
        let frame = read_frame(&mut source, start, Some(&pool))?.unwrap();
        assert_eq!(frame.rgba, [1, 2, 3, 4]);
        Ok(())
    }

    #[test]
    fn dropping_paused_capture_signals_the_worker() -> Result<()> {
        let raw = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
        ensure!(!raw.is_null());
        let event = unsafe { OwnedHandle::from_raw_handle(raw) };
        let watch = event.try_clone()?;
        let live = Arc::new(());
        let token = Arc::downgrade(&live);
        let (_tx, rx) = mpsc::sync_channel(1);
        let stream = CaptureStream {
            inner: OutputStream::from_receiver(
                rx,
                Arc::new(Stop { event, _live: live }),
                token.clone(),
            ),
            pool: Some(FramePool::default()),
        };
        assert_eq!(
            unsafe { WaitForSingleObject(watch.as_raw_handle(), 0) },
            WAIT_TIMEOUT
        );
        drop(stream);
        assert!(token.upgrade().is_none());
        assert_eq!(unsafe { WaitForSingleObject(watch.as_raw_handle(), 0) }, 0);
        Ok(())
    }

    #[test]
    #[ignore = "release-mode anonymous pipe throughput comparison"]
    fn benchmark_enhanced_readback() -> Result<()> {
        for (w, h) in [(1920, 1080), (3840, 2160)] {
            let (mut reader, mut writer) = io::pipe()?;
            let pool = FramePool::default();
            let start = Instant::now();
            let rounds = if w == 1920 { 160 } else { 80 };
            let worker = thread::spawn(move || -> io::Result<()> {
                let mut pixels = vec![17; (w * h * 4) as usize];
                for i in 0..rounds {
                    pixels[0] = i as u8;
                    writer.write_all(&header(w, h))?;
                    writer.write_all(&pixels)?;
                }
                Ok(())
            });
            let mut times = [vec![], vec![]];
            for i in 0..rounds {
                let recycle = matches!(i % 4, 1 | 2);
                let t = Instant::now();
                let frame = read_frame(&mut reader, start, recycle.then_some(&pool))?.unwrap();
                assert_eq!(frame.rgba[0], i as u8);
                assert_eq!(frame.rgba.last(), Some(&17));
                if recycle {
                    drop(pool.attach(frame, None).unwrap());
                } else {
                    drop(frame);
                }
                if i >= 8 {
                    times[recycle as usize].push(t.elapsed().as_secs_f64() * 1e3);
                }
            }
            worker.join().unwrap()?;
            for (reuse, mut values) in times.into_iter().enumerate() {
                values.sort_by(f64::total_cmp);
                let n = values.len();
                eprintln!(
                    "enhanced-readback {w}x{h} reuse={reuse} n={n} median={:.3}ms p95={:.3}ms",
                    values[n / 2],
                    values[n * 95 / 100]
                );
            }
        }
        Ok(())
    }
}
