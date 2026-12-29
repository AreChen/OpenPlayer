//! mpv never gets a filesystem path or a handle encoded in a media URL.
//! A URL only names a live, broker-authorized read-only capability. Every
//! demuxer reopen (looping, seeking, subtitle reload) starts at offset zero.
use anyhow::{Context, Result, ensure};
use libmpv2_sys as sys;
use openplayer_isolation::Process;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    ffi::{CStr, CString, c_char, c_void},
    fs::File,
    os::windows::io::{AsRawHandle, FromRawHandle},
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

type SharedFile = Arc<Mutex<File>>;
static ACTIVE: LazyLock<Mutex<HashMap<CString, SharedFile>>> = LazyLock::new(Default::default);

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
        let suffix = path
            .extension()
            .and_then(|s| s.to_str())
            .filter(|s| s.len() <= 16 && s.bytes().all(|b| b.is_ascii_alphanumeric()))
            .unwrap_or("bin")
            .to_owned();
        Ok(Self {
            handle: process.open_input(path)?,
            suffix,
        })
    }

    /// Child only. The input was duplicated into this process by the broker
    /// and is consumed exactly once. No requests originate from the media.
    pub fn receive(self) -> Result<Lease> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(1);
        let file = unsafe { File::from_raw_handle(self.handle as _) };
        ensure!(file.metadata()?.is_file(), "invalid media handle");
        let key = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let url = CString::new(format!("oplocal://media/{key}.{}", self.suffix))?;
        ACTIVE
            .lock()
            .ok()
            .context("media registry unavailable")?
            .insert(url.clone(), Arc::new(Mutex::new(file)));
        Ok(Lease(url))
    }
}

struct Cursor {
    file: SharedFile,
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
    let Some(file) = ACTIVE
        .lock()
        .ok()
        .and_then(|files| files.get(name).cloned())
    else {
        return sys::mpv_error_MPV_ERROR_LOADING_FAILED;
    };
    let cursor = Box::new(Cursor { file, position: 0 });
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
    // The buffer is write-only. ReadFile initializes exactly the returned prefix.
    let Ok(file) = cursor.file.lock() else {
        return -1;
    };
    use windows_sys::Win32::Storage::FileSystem::{FILE_BEGIN, ReadFile, SetFilePointerEx};
    let handle = file.as_raw_handle();
    let mut n = 0;
    // No Rust reference is created to libmpv's uninitialized output buffer.
    if unsafe {
        SetFilePointerEx(
            handle,
            cursor.position as i64,
            std::ptr::null_mut(),
            FILE_BEGIN,
        )
    } == 0
        || unsafe {
            ReadFile(
                handle,
                data.cast(),
                len.min(4 << 20) as u32,
                &mut n,
                std::ptr::null_mut(),
            )
        } == 0
    {
        return -1;
    }
    cursor.position += n as u64;
    n as i64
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
    cursor
        .file
        .lock()
        .ok()
        .and_then(|file| file.metadata().ok())
        .map_or(-1, |m| m.len() as i64)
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
