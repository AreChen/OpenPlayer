//! mpv never gets a filesystem path or a handle encoded in a media URL.
//! A URL only names a live, broker-authorized read-only capability. Every
//! demuxer reopen (looping, seeking, subtitle reload) starts at offset zero.
use anyhow::{Context, Result, ensure};
use libmpv2_sys as sys;
use openplayer_isolation::Process;
use serde::{Deserialize, Serialize};
#[cfg(unix)]
use std::os::fd::AsRawFd;
#[cfg(windows)]
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::{
    collections::HashMap,
    ffi::{CStr, CString, c_char, c_void},
    fs::File,
    path::Path,
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

#[derive(Serialize, Deserialize)]
pub struct Input {
    handle: usize,
    suffix: String,
}

enum Source {
    Local(File),
    #[cfg(windows)]
    Shell(openplayer_isolation::thumbnail::Stream),
}

static ACTIVE: LazyLock<Mutex<HashMap<CString, Arc<Source>>>> = LazyLock::new(Default::default);

pub struct Lease(pub CString);

impl Drop for Lease {
    fn drop(&mut self) {
        if let Ok(mut files) = ACTIVE.lock() {
            files.remove(&self.0);
        }
    }
}

impl Input {
    pub fn open(process: &Process, path: &Path) -> Result<Self> {
        Ok(Self::new(process.open_input(path)?, path))
    }

    #[cfg(target_os = "linux")]
    pub(super) fn playback(process: &Process, path: &Path) -> Result<(Self, File)> {
        let (ticket, file) = process.grant_input(path)?;
        Ok((Self::new(ticket, path), file))
    }

    fn new(handle: usize, path: &Path) -> Self {
        let suffix = path
            .extension()
            .and_then(|s| s.to_str())
            .filter(|s| s.len() <= 16 && s.bytes().all(|b| b.is_ascii_alphanumeric()))
            .unwrap_or("bin")
            .to_owned();
        Self { handle, suffix }
    }

    /// Child only. The input was duplicated into this process by the broker
    /// and is consumed exactly once. No requests originate from the media.
    pub fn receive(self) -> Result<Lease> {
        #[cfg(windows)]
        let file = unsafe { File::from_raw_handle(self.handle as _) };
        #[cfg(unix)]
        let file = openplayer_isolation::receive_file(self.handle)?;
        ensure!(file.metadata()?.is_file(), "invalid media handle");
        Lease::register(Source::Local(file), &self.suffix)
    }
}

impl Lease {
    #[cfg(windows)]
    pub fn for_thumbnail(stream: openplayer_isolation::thumbnail::Stream) -> Result<Self> {
        Self::register(Source::Shell(stream), "bin")
    }

    fn register(source: Source, suffix: &str) -> Result<Self> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(1);
        let shared = Arc::new(source);
        let key = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let url = CString::new(format!("oplocal://media/{key}.{suffix}"))?;
        ACTIVE
            .lock()
            .ok()
            .context("media registry unavailable")?
            .insert(url.clone(), shared);
        Ok(Lease(url))
    }
}

struct Cursor {
    shared: Arc<Source>,
    position: u64,
}

// SAFETY: libmpv supplies a NUL-terminated URI and an initialized callback
// struct. We supply one cookie per open, with no cancel callback (the only
// callback that can run concurrently). The close callback owns the last use.
unsafe extern "C" fn open(
    _: *mut c_void,
    uri: *mut c_char,
    out: *mut sys::mpv_stream_cb_info,
) -> i32 {
    let name = unsafe { CStr::from_ptr(uri) };
    let Some(shared) = ACTIVE
        .lock()
        .ok()
        .and_then(|files| files.get(name).cloned())
    else {
        return sys::mpv_error_MPV_ERROR_LOADING_FAILED;
    };
    let cursor = Box::new(Cursor {
        shared,
        position: 0,
    });
    unsafe {
        *out = sys::mpv_stream_cb_info {
            cookie: Box::into_raw(cursor).cast(),
            read_fn: Some(read),
            seek_fn: Some(seek),
            size_fn: Some(size),
            close_fn: Some(close),
            cancel_fn: None,
        };
    }
    0
}

unsafe extern "C" fn read(cookie: *mut c_void, data: *mut c_char, len: u64) -> i64 {
    if len == 0 {
        return 0;
    }
    let cursor = unsafe { &mut *cookie.cast::<Cursor>() };
    // libmpv's output buffer may be uninitialized. Pass the pointer directly
    // to the OS and never form a Rust slice over it.
    let n = unsafe { read_at(cursor, data, len.min(4 << 20) as usize) };
    if n > 0 {
        cursor.position += n as u64;
    }
    n
}

#[cfg(unix)]
unsafe fn read_at(cursor: &Cursor, data: *mut c_char, len: usize) -> i64 {
    let Ok(offset) = libc::off_t::try_from(cursor.position) else {
        return -1;
    };
    let Source::Local(file) = &*cursor.shared;
    loop {
        let n = unsafe { libc::pread(file.as_raw_fd(), data.cast(), len, offset) };
        if n >= 0 || std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
            return n as i64;
        }
    }
}

#[cfg(windows)]
unsafe fn read_at(cursor: &Cursor, data: *mut c_char, len: usize) -> i64 {
    use windows_sys::Win32::{
        Foundation::ERROR_HANDLE_EOF,
        Storage::FileSystem::ReadFile,
        System::IO::{OVERLAPPED, OVERLAPPED_0, OVERLAPPED_0_0},
    };
    let file = match &*cursor.shared {
        Source::Local(file) => file,
        Source::Shell(stream) => {
            let Ok(block) = stream.read(cursor.position, len) else {
                return -1;
            };
            // SAFETY: the read result is bounded by len. The decoder owns
            // that many writable bytes, disjoint from this temporary block.
            unsafe { std::ptr::copy_nonoverlapping(block.as_ptr(), data.cast(), block.len()) };
            return block.len() as i64;
        }
    };
    let mut at = OVERLAPPED {
        Anonymous: OVERLAPPED_0 {
            Anonymous: OVERLAPPED_0_0 {
                Offset: cursor.position as u32,
                OffsetHigh: (cursor.position >> 32) as u32,
            },
        },
        ..Default::default()
    };
    let mut n = 0;
    // SAFETY: Process::open_input duplicates a synchronous File::open disk
    // handle. ReadFile consumes this explicit offset before returning. No
    // cursor relies on the shared file pointer, even across concurrent opens.
    if unsafe {
        ReadFile(
            file.as_raw_handle(),
            data.cast(),
            len as u32,
            &mut n,
            &mut at,
        )
    } != 0
    {
        i64::from(n)
    } else if std::io::Error::last_os_error().raw_os_error() == Some(ERROR_HANDLE_EOF as i32) {
        0
    } else {
        -1
    }
}

unsafe extern "C" fn seek(cookie: *mut c_void, at: i64) -> i64 {
    if at < 0 {
        return -1;
    }
    unsafe { (*cookie.cast::<Cursor>()).position = at as u64 };
    at
}

unsafe extern "C" fn size(cookie: *mut c_void) -> i64 {
    let cursor = unsafe { &*cookie.cast::<Cursor>() };
    match &*cursor.shared {
        Source::Local(file) => file.metadata().map_or(-1, |m| m.len() as i64),
        #[cfg(windows)]
        Source::Shell(stream) => stream.bytes as i64,
    }
}

unsafe extern "C" fn close(cookie: *mut c_void) {
    unsafe { drop(Box::from_raw(cookie.cast::<Cursor>())) }
}

pub fn register(mpv: &super::Mpv) -> Result<()> {
    let mpv = crate::local(mpv);
    let result = unsafe {
        sys::mpv_stream_cb_add_ro(
            mpv.ctx.as_ptr(),
            c"oplocal".as_ptr(),
            std::ptr::null_mut(),
            Some(open),
        )
    };
    ensure!(result >= 0, "failed to register the media stream");
    Ok(())
}

#[cfg(all(test, any(windows, target_os = "linux")))]
#[test]
fn reopened_inputs_read_independently() {
    use std::io::{Seek, SeekFrom};

    let mut file = File::open(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml")).unwrap();
    #[cfg(target_os = "linux")]
    let mut broker = file.try_clone().unwrap();
    file.seek(SeekFrom::Start(3)).unwrap();
    let shared = Arc::new(Source::Local(file));
    let mut first = Cursor {
        shared: shared.clone(),
        position: 0,
    };
    let mut reopened = Cursor {
        shared,
        position: 0,
    };
    let read_four = |cursor: &mut Cursor| {
        let mut bytes = [0_u8; 4];
        // SAFETY: a live cursor and four writable bytes for this synchronous call.
        let len = unsafe {
            read(
                std::ptr::from_mut(cursor).cast(),
                bytes.as_mut_ptr().cast(),
                4,
            )
        };
        assert_eq!(len, 4);
        bytes
    };
    let start = read_four(&mut first);
    assert_eq!(read_four(&mut reopened), start);
    assert_eq!(
        &read_four(&mut first),
        &include_bytes!("../../Cargo.toml")[4..8]
    );
    #[cfg(target_os = "linux")]
    assert_eq!(broker.stream_position().unwrap(), 3);
    let mut byte = 0u8;
    for offset in [include_bytes!("../../Cargo.toml").len() as u64, 1 << 32] {
        reopened.position = offset;
        // SAFETY: the output is valid for one byte even on a short read.
        assert_eq!(
            unsafe { read_at(&reopened, std::ptr::from_mut(&mut byte).cast(), 1) },
            0
        );
    }
    assert_eq!(
        &read_four(&mut first),
        &include_bytes!("../../Cargo.toml")[8..12]
    );
}
