//! Only an explicit enhanced screenshot/recording opens a readback pipe.
//! Never block presentation, allocate from an unbounded length or use a
//! worker-supplied offset. Dropping the reader cancels even a paused stream.
use super::*;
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

fn read_frame(input: &mut impl Read, start: Instant) -> Result<OutputFrame> {
    let mut header = [0u8; 25];
    input.read_exact(&mut header)?;
    let w = u32::from_le_bytes(header[..4].try_into()?);
    let h = u32::from_le_bytes(header[4..8].try_into()?);
    let micros = u64::from_le_bytes(header[8..16].try_into()?);
    let pts = f64::from_le_bytes(header[16..24].try_into()?);
    ensure!(
        (1..=16384).contains(&w) && (1..=16384).contains(&h) && w * h <= 8192 * 4320,
        "invalid capture extent"
    );
    ensure!(
        micros <= start.elapsed().as_micros() as u64 + 1_000_000
            && (pts.is_nan() || (0.0..=1.0e10).contains(&pts))
            && header[24] <= 1,
        "invalid capture metadata"
    );
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    input.read_exact(&mut rgba)?;
    Ok(OutputFrame {
        size: [w, h],
        rgba,
        timestamp: start + Duration::from_micros(micros),
        interpolated: header[24] == 1,
        media_seconds: pts.is_finite().then_some(pts),
    })
}

impl Surface {
    pub(in crate::player) fn capture_output(
        &mut self,
        once: bool,
        max_fps: Option<u32>,
    ) -> Result<OutputStream> {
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
        let running = Arc::downgrade(&live);
        self.taps.push(running.clone());
        thread::Builder::new()
            .name("enhanced-readback".into())
            .spawn(move || {
                while running.strong_count() > 0 {
                    let frame = read_frame(&mut input, start);
                    let last = frame.is_err() || once;
                    if tx.send(frame).is_err() || last {
                        break;
                    }
                }
            })?;
        Ok(OutputStream::from_receiver(
            rx,
            Arc::new(Stop { event, _live: live }),
            Arc::downgrade(&self.session),
        ))
    }
}
