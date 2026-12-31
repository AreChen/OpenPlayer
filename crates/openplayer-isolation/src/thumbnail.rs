//! A short-lived interface between the Windows Shell stream and a preview worker.
//! Only byte ranges inside the original stream can be requested. Neither side
//! needs a media path, a temporary file or a registered playback session.
use super::*;
use std::sync::mpsc;

const BLOCK: usize = 256 * 1024;
const BUDGET: usize = 32 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_millis(2500);
pub const MAX_SIZE: u64 = 512 * 1024 * 1024 * 1024;

#[derive(Serialize)]
enum Request {
    ShellThumbnail { bytes: u64, edge: usize },
}

#[derive(Serialize, Deserialize)]
enum Reply {
    Read { offset: u64, len: usize },
    Ready { width: usize, height: usize },
}

pub struct Frame {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<[u8; 4]>,
}

fn range(bytes: u64, offset: u64, len: usize, remaining: &mut usize) -> Result<()> {
    ensure!(
        (1..=BLOCK).contains(&len) && len <= *remaining,
        "invalid thumbnail request"
    );
    ensure!(
        offset < bytes && len as u64 <= bytes - offset,
        "range outside stream"
    );
    *remaining -= len;
    Ok(())
}

pub fn validate(bytes: u64, edge: usize) -> Result<()> {
    ensure!(
        (128..=MAX_SIZE).contains(&bytes) && (1..=1024).contains(&edge),
        "invalid thumbnail size"
    );
    Ok(())
}

fn pixel_count(width: usize, height: usize, edge: usize) -> Result<usize> {
    ensure!(
        (1..=edge).contains(&width) && (1..=edge).contains(&height),
        "invalid thumbnail frame"
    );
    Ok(width * height)
}

/// The caller supplies the directory of the signed-in user's installed player,
/// obtained relative to the COM module, never from the input stream. All stream
/// calls stay on the invoking apartment. No thread may outlive the Shell DLL.
pub fn capture(
    root: &Path,
    bytes: u64,
    edge: usize,
    mut read: impl FnMut(u64, &mut [u8]) -> bool,
) -> Result<Frame> {
    validate(bytes, edge)?;
    configure_access(AccessMode::Sandbox)?;
    let worker = Worker::launch(Role::Preview, false, Some(root))?;
    std::thread::scope(|scope| {
        let (done, watchdog) = mpsc::channel::<()>();
        let process = &worker.process;
        std::thread::Builder::new()
            .name("thumbnail-timeout".into())
            .spawn_scoped(scope, move || {
                let _ = watchdog.recv_timeout(TIMEOUT);
                process.terminate();
            })?;
        worker.handshake(Role::Preview)?;
        let result = worker.with_pipe(TIMEOUT, |io| {
            io.send(&Request::ShellThumbnail { bytes, edge })?;
            let mut block = vec![0; BLOCK];
            let mut remaining = BUDGET;
            for _ in 0..1024 {
                match io.recv()? {
                    Reply::Read { offset, len } => {
                        range(bytes, offset, len, &mut remaining)?;
                        ensure!(read(offset, &mut block[..len]), "short stream read");
                        io.output.write_all(&block[..len])?;
                    }
                    Reply::Ready { width, height } => {
                        let mut pixels = vec![[0; 4]; pixel_count(width, height, edge)?];
                        io.input.read_exact(pixels.as_flattened_mut())?;
                        return Ok(Frame {
                            width,
                            height,
                            pixels,
                        });
                    }
                }
            }
            anyhow::bail!("too many thumbnail requests")
        });
        drop(done);
        result
    })
}

/// Worker side. Serialize requests if a demuxer opens the same stream twice.
pub struct Stream {
    pub bytes: u64,
    channel: Mutex<Pipe>,
}
impl Stream {
    pub fn new(io: &Pipe, bytes: u64) -> Result<Self> {
        validate(bytes, 1)?;
        Ok(Self {
            bytes,
            channel: Mutex::new(Pipe {
                input: io.input.try_clone()?,
                output: io.output.try_clone()?,
            }),
        })
    }

    pub fn read(&self, offset: u64, max: usize) -> Result<Vec<u8>> {
        let len = self
            .bytes
            .saturating_sub(offset)
            .min(BLOCK as u64)
            .min(max as u64) as usize;
        if len == 0 {
            return Ok(Vec::new());
        }
        let mut io = self
            .channel
            .lock()
            .map_err(|_| anyhow::anyhow!("lost thumbnail channel"))?;
        io.send(&Reply::Read { offset, len })?;
        let mut block = vec![0; len];
        io.input.read_exact(&mut block)?;
        Ok(block)
    }
}

pub fn finish(io: &mut Pipe, edge: usize, frame: &Frame) -> Result<()> {
    let (width, height) = (frame.width, frame.height);
    ensure!(
        pixel_count(width, height, edge)? == frame.pixels.len(),
        "invalid returned image"
    );
    io.send(&Reply::Ready { width, height })?;
    io.output.write_all(frame.pixels.as_flattened())?;
    Ok(())
}

#[test]
fn checks_all_ranges_and_output_before_allocating() {
    let mut left = BLOCK;
    for (pos, n) in [(u64::MAX, 4), (32, 0), (31, 2), (0, BLOCK + 1)] {
        assert!(range(32, pos, n, &mut left).is_err());
    }
    assert_eq!(left, BLOCK);
    assert!(range(BLOCK as u64, 0, BLOCK, &mut left).is_ok());
    assert!(range(32, 0, 1, &mut left).is_err());
    assert!(validate(128, 1025).is_err());
    assert!(validate(MAX_SIZE + 1, 100).is_err());
    assert!(pixel_count(usize::MAX, 192, 256).is_err());
    assert!(pixel_count(0, 128, 128).is_err());
    assert_eq!(pixel_count(256, 144, 256).unwrap(), 36_864);
}
