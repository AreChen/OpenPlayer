//! Read-only in-process COM server for the Windows thumbnail surrogate.
#![cfg(windows)]

mod decode;
#[cfg(test)]
mod tests;

use std::{
    cell::OnceCell,
    ffi::c_void,
    ptr::null_mut,
    sync::atomic::{AtomicUsize, Ordering},
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::HBITMAP,
        System::Com::{IClassFactory, IClassFactory_Impl, IStream},
        UI::Shell::{
            IThumbnailProvider, IThumbnailProvider_Impl,
            PropertiesSystem::{IInitializeWithStream, IInitializeWithStream_Impl},
            WTS_ALPHATYPE, WTSAT_RGB, WTSAT_UNKNOWN,
        },
    },
    core::{BOOL, GUID, HRESULT, IUnknown, Interface, Ref, Result, implement},
};

const CLASS_ID: GUID = GUID::from_u128(0x6abd24ef_a294_4b3b_8a54_6a291bd183f2);
static OBJECTS: AtomicUsize = AtomicUsize::new(0);
static LOCKS: AtomicUsize = AtomicUsize::new(0);

struct ServerRef;
impl ServerRef {
    fn new() -> Self {
        OBJECTS.fetch_add(1, Ordering::AcqRel);
        Self
    }
}
impl Drop for ServerRef {
    fn drop(&mut self) {
        OBJECTS.fetch_sub(1, Ordering::AcqRel);
    }
}

#[unsafe(no_mangle)]
extern "system" fn DllCanUnloadNow() -> HRESULT {
    if OBJECTS.load(Ordering::Acquire) == 0 && LOCKS.load(Ordering::Acquire) == 0 {
        S_OK
    } else {
        S_FALSE
    }
}

#[unsafe(no_mangle)]
unsafe extern "system" fn DllGetClassObject(
    class: *const GUID,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    // SAFETY: COM supplies space for a single interface pointer and valid input GUIDs.
    unsafe {
        *out = null_mut();
        if class.is_null() || iid.is_null() {
            return E_POINTER;
        }
        if *class != CLASS_ID {
            return CLASS_E_CLASSNOTAVAILABLE;
        }
        let factory: IClassFactory = Factory {
            _server: ServerRef::new(),
        }
        .into();
        factory.query(iid, out)
    }
}

#[implement(IClassFactory, Agile = false)]
struct Factory {
    _server: ServerRef,
}

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(
        &self,
        outer: Ref<IUnknown>,
        iid: *const GUID,
        out: *mut *mut c_void,
    ) -> Result<()> {
        if out.is_null() {
            return Err(E_POINTER.into());
        }
        // SAFETY: COM guarantees writable storage and a readable IID.
        unsafe {
            *out = null_mut();
            if iid.is_null() {
                return Err(E_POINTER.into());
            }
            if outer.as_ref().is_some() {
                return Err(CLASS_E_NOAGGREGATION.into());
            }
            let provider: IThumbnailProvider = Thumbnail {
                stream: OnceCell::new(),
                _server: ServerRef::new(),
            }
            .into();
            provider.query(iid, out).ok()
        }
    }

    fn LockServer(&self, lock: BOOL) -> Result<()> {
        if lock.as_bool() {
            LOCKS.fetch_add(1, Ordering::AcqRel);
        } else {
            LOCKS
                .try_update(Ordering::AcqRel, Ordering::Acquire, |n| n.checked_sub(1))
                .map_err(|_| E_UNEXPECTED)?;
        }
        Ok(())
    }
}

// Apartment-threaded. No global stream, path, image cache or persistent worker.
#[implement(IInitializeWithStream, IThumbnailProvider, Agile = false)]
struct Thumbnail {
    stream: OnceCell<IStream>,
    _server: ServerRef,
}

impl IInitializeWithStream_Impl for Thumbnail_Impl {
    fn Initialize(&self, stream: Ref<IStream>, _mode: u32) -> Result<()> {
        self.stream
            .set(stream.cloned().ok_or(E_POINTER)?)
            .map_err(|_| ERROR_ALREADY_INITIALIZED.to_hresult().into())
    }
}

impl IThumbnailProvider_Impl for Thumbnail_Impl {
    fn GetThumbnail(&self, cx: u32, bitmap: *mut HBITMAP, alpha: *mut WTS_ALPHATYPE) -> Result<()> {
        if bitmap.is_null() || alpha.is_null() {
            return Err(E_POINTER.into());
        }
        // SAFETY: COM supplies both outputs. The successful caller owns the DIB.
        unsafe {
            *bitmap = HBITMAP::default();
            *alpha = WTSAT_UNKNOWN;
            if cx == 0 {
                return Err(E_INVALIDARG.into());
            }
            let stream = self.stream.get().ok_or(E_UNEXPECTED)?;
            *bitmap = decode::thumbnail(stream, cx.min(1024))?;
            *alpha = WTSAT_RGB;
        }
        Ok(())
    }
}
