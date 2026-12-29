//! Bounded in-process transport for libmpv's FFmpeg PCM output. A single,
//! private, inbound-only pipe allows the encoder to run ahead by up to 64 KiB
//! of queued audio, then naturally blocks until the next requested window.
use super::{Event, Input, Mpv, open_mpv};
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs::File,
    io::{self, Read},
    os::windows::io::{AsRawHandle, FromRawHandle},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{ERROR_BROKEN_PIPE, ERROR_NO_DATA, ERROR_PIPE_LISTENING, INVALID_HANDLE_VALUE},
    Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_INBOUND},
    System::Pipes::{
        CreateNamedPipeW, GetNamedPipeClientProcessId, PIPE_NOWAIT, PIPE_REJECT_REMOTE_CLIENTS,
    },
};

pub(super) struct Stream {
    reader: File,
    mpv: Option<Mpv>,
    finishing: Option<std::thread::JoinHandle<()>>,
    verified: bool,
    pub(super) cursor: u64,
    pcm: Vec<u8>,
}

impl Drop for Stream {
    fn drop(&mut self) {
        // mpv_terminate_destroy waits for the encoder to flush. Merely
        // disconnecting a full pipe can leave the muxer waiting for output.
        // Continue draining on this extraction worker, never on the UI.
        if self.finish().is_err() {
            return;
        }
        let mut discard = [0; 8192];
        let deadline = Instant::now() + Duration::from_secs(10);
        while self.finishing.as_ref().is_some_and(|t| !t.is_finished()) && Instant::now() < deadline
        {
            if !matches!(self.reader.read(&mut discard), Ok(n) if n != 0) {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }
}

impl Stream {
    fn finish(&mut self) -> Result<()> {
        if let Some(encoder) = self.mpv.take() {
            self.finishing = Some(
                std::thread::Builder::new()
                    .name("subtitle-audio-flush".into())
                    .spawn(move || drop(encoder))?,
            );
        }
        Ok(())
    }

    pub(super) fn open(input: &Input, start: u64, aid: i64) -> Result<Self> {
        let mut token = [0; 16];
        getrandom::fill(&mut token).map_err(|_| anyhow::anyhow!("Audio pipe token unavailable"))?;
        let path = format!(r"\\.\pipe\LOCAL\OpenPlayer-audio-{}", hex::encode(token));
        let name: Vec<u16> = path.encode_utf16().chain([0]).collect();
        // SAFETY: name is NUL terminated. First-instance creation prevents
        // accidentally attaching to an existing endpoint.
        let handle = unsafe {
            CreateNamedPipeW(
                name.as_ptr(),
                PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_REJECT_REMOTE_CLIENTS | PIPE_NOWAIT,
                1,
                0,
                65536,
                0,
                std::ptr::null(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error()).context("Create audio pipe");
        }
        // SAFETY: the new handle is valid and File becomes its sole owner.
        let reader = unsafe { File::from_raw_handle(handle) };
        let mpv = open_mpv(input, start, None, aid, &path)?;
        Ok(Self {
            reader,
            mpv: Some(mpv),
            finishing: None,
            verified: false,
            cursor: start,
            pcm: Vec::new(),
        })
    }

    pub(super) fn read_until(&mut self, end: u64, cancelled: &AtomicBool) -> Result<&[u8]> {
        // Mono 16 kHz s16le. Read no more than one window, preserving any
        // packet that straddles the next boundary in the pipe.
        let size = (end - self.cursor) as usize * 32;
        self.pcm.resize(size, 0);
        let mut filled = 0;
        let deadline = Instant::now() + Duration::from_secs(15);
        while filled < size {
            ensure!(
                !cancelled.load(Ordering::Relaxed) && Instant::now() < deadline,
                "Cancelled audio decoding"
            );
            match self.reader.read(&mut self.pcm[filled..]) {
                // File can translate an empty nonblocking pipe into a zero read.
                Ok(0) => {}
                Ok(count) => {
                    if !self.verified {
                        let mut pid = 0;
                        // SAFETY: the File owns this live pipe handle. There is
                        // no disconnect/reconnect on this pipe instance.
                        ensure!(
                            unsafe {
                                GetNamedPipeClientProcessId(self.reader.as_raw_handle(), &mut pid)
                            } != 0
                                && pid == std::process::id(),
                            "Unexpected audio encoder"
                        );
                        self.verified = true;
                    }
                    filled += count;
                    continue;
                }
                Err(e) => match e.raw_os_error().map(|v| v as u32) {
                    Some(ERROR_NO_DATA | ERROR_PIPE_LISTENING) => {}
                    Some(ERROR_BROKEN_PIPE) => break,
                    _ => return Err(e).context("Read decoded audio"),
                },
            }
            if let Some(mpv) = self.mpv.as_ref() {
                match mpv.wait_event(0.004) {
                    Some(Ok(Event::EndFile(reason)))
                        if reason == libmpv2_sys::mpv_end_file_reason_MPV_END_FILE_REASON_EOF =>
                    {
                        // The encoder flushes its last packet on destruction.
                        // Keep draining while it closes, even for short clips.
                        self.finish()?;
                    }
                    Some(Ok(Event::EndFile(_) | Event::Shutdown)) => {
                        bail!("Audio track unavailable")
                    }
                    Some(Err(e)) => return Err(e.into()),
                    _ => {}
                }
            } else if let Some(thread) = &self.finishing {
                if thread.is_finished() {
                    self.finishing = None;
                    // Retry once to include bytes flushed since the last read.
                } else {
                    std::thread::sleep(Duration::from_millis(1));
                }
            } else {
                break;
            }
        }
        self.cursor = end;
        Ok(&self.pcm[..filled])
    }
}
