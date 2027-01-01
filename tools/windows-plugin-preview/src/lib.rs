//! Separate COM classes for stream-only .opplugin preview and media selection.
#![cfg(windows)]
mod manifest;
mod selection;
#[cfg(test)]
mod tests;
use std::{
    cell::{Cell, RefCell},
    ffi::c_void,
    ptr::null_mut,
    sync::atomic::{AtomicUsize, Ordering},
};
use windows::{
    Win32::{
        Foundation::*,
        Globalization::GetUserDefaultUILanguage,
        Graphics::Gdi::{DEFAULT_GUI_FONT, GetStockObject},
        System::{
            Com::{IClassFactory, IClassFactory_Impl, IStream},
            Ole::{IObjectWithSite, IObjectWithSite_Impl, IOleWindow, IOleWindow_Impl},
        },
        UI::{
            Controls::EM_SETMARGINS,
            Input::KeyboardAndMouse,
            Shell::{
                IPreviewHandler, IPreviewHandler_Impl, IPreviewHandlerFrame,
                PropertiesSystem::{IInitializeWithStream, IInitializeWithStream_Impl},
            },
            WindowsAndMessaging::*,
        },
    },
    core::{BOOL, GUID, HRESULT, HSTRING, IUnknown, Interface, Ref, Result, implement, w},
};

const CLASS_ID: GUID = GUID::from_u128(0x73b82cd1_d9a7_44c1_b45e_d944b5533f22);
static OBJECTS: AtomicUsize = AtomicUsize::new(0);
static LOCKS: AtomicUsize = AtomicUsize::new(0);
struct Lifetime;
impl Lifetime {
    fn new() -> Self {
        OBJECTS.fetch_add(1, Ordering::AcqRel);
        Self
    }
}
impl Drop for Lifetime {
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
    // COM supplies readable CLSID/IID pointers and one writable output.
    unsafe {
        *out = null_mut();
        if class.is_null() || iid.is_null() {
            return E_POINTER;
        }
        if *class != CLASS_ID && *class != selection::PLAY && *class != selection::APPEND {
            return CLASS_E_CLASSNOTAVAILABLE;
        }
        let factory: IClassFactory = Factory {
            class: *class,
            _alive: Lifetime::new(),
        }
        .into();
        factory.query(iid, out)
    }
}

#[implement(IClassFactory, Agile = false)]
struct Factory {
    class: GUID,
    _alive: Lifetime,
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
        unsafe {
            *out = null_mut();
            if iid.is_null() {
                return Err(E_POINTER.into());
            }
            if outer.as_ref().is_some() {
                return Err(CLASS_E_NOAGGREGATION.into());
            }
            if self.class != CLASS_ID {
                return selection::command(self.class == selection::APPEND)
                    .query(iid, out)
                    .ok();
            }
            let viewer: IPreviewHandler = Preview {
                stream: Default::default(),
                site: Default::default(),
                parent: Default::default(),
                child: Default::default(),
                rect: Default::default(),
                _alive: Lifetime::new(),
            }
            .into();
            viewer.query(iid, out).ok()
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

struct Stream(IStream);
impl std::io::Read for Stream {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let mut n = 0;
        // The caller bounds reads to the first 128 KiB of the input.
        unsafe {
            self.0
                .Read(
                    buffer.as_mut_ptr().cast(),
                    buffer.len() as u32,
                    Some(&mut n),
                )
                .ok()?;
        }
        Ok(n as usize)
    }
}

#[implement(
    IPreviewHandler,
    IInitializeWithStream,
    IObjectWithSite,
    IOleWindow,
    Agile = false
)]
struct Preview {
    stream: RefCell<Option<IStream>>,
    site: RefCell<Option<IUnknown>>,
    parent: Cell<HWND>,
    child: Cell<HWND>,
    rect: Cell<RECT>,
    _alive: Lifetime,
}

impl Preview {
    fn clear(&self) {
        let child = self.child.take();
        if !child.is_invalid() {
            unsafe {
                let _ = DestroyWindow(child);
            }
        }
        self.stream.take();
    }
}
impl Drop for Preview {
    fn drop(&mut self) {
        self.clear();
    }
}

impl IInitializeWithStream_Impl for Preview_Impl {
    fn Initialize(&self, stream: Ref<IStream>, _mode: u32) -> Result<()> {
        if self.stream.borrow().is_some() || !self.child.get().is_invalid() {
            return Err(ERROR_ALREADY_INITIALIZED.to_hresult().into());
        }
        self.stream.replace(Some(stream.cloned().ok_or(E_POINTER)?));
        Ok(())
    }
}
impl IObjectWithSite_Impl for Preview_Impl {
    fn SetSite(&self, site: Ref<IUnknown>) -> Result<()> {
        self.site.replace(site.cloned());
        Ok(())
    }
    fn GetSite(&self, iid: *const GUID, out: *mut *mut c_void) -> Result<()> {
        if out.is_null() {
            return Err(E_POINTER.into());
        }
        unsafe {
            *out = null_mut();
            if iid.is_null() {
                return Err(E_POINTER.into());
            }
            let site = self.site.borrow().clone().ok_or(E_FAIL)?;
            site.query(iid, out).ok()
        }
    }
}
impl IOleWindow_Impl for Preview_Impl {
    fn GetWindow(&self) -> Result<HWND> {
        let child = self.child.get();
        if child.is_invalid() {
            Err(E_FAIL.into())
        } else {
            Ok(child)
        }
    }
    fn ContextSensitiveHelp(&self, _enter: BOOL) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}
fn dimensions(r: RECT) -> (i32, i32) {
    (
        r.right.saturating_sub(r.left).max(0),
        r.bottom.saturating_sub(r.top).max(0),
    )
}
impl IPreviewHandler_Impl for Preview_Impl {
    fn SetWindow(&self, parent: HWND, rect: *const RECT) -> Result<()> {
        if parent.is_invalid() || rect.is_null() {
            return Err(E_INVALIDARG.into());
        }
        let child = self.child.get();
        if !child.is_invalid() && parent != self.parent.get() {
            unsafe {
                SetParent(child, Some(parent))?;
            }
        }
        self.parent.set(parent);
        self.SetRect(rect)
    }
    fn SetRect(&self, rect: *const RECT) -> Result<()> {
        let r = *unsafe { rect.as_ref() }.ok_or(E_POINTER)?;
        self.rect.set(r);
        let child = self.child.get();
        if !child.is_invalid() {
            let (width, height) = dimensions(r);
            unsafe {
                SetWindowPos(
                    child,
                    None,
                    r.left,
                    r.top,
                    width,
                    height,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                )?;
            }
        }
        Ok(())
    }
    fn DoPreview(&self) -> Result<()> {
        let parent = self.parent.get();
        if parent.is_invalid() || !self.child.get().is_invalid() {
            return Err(E_UNEXPECTED.into());
        }
        let stream = self.stream.take().ok_or(E_UNEXPECTED)?;
        let language = unsafe { GetUserDefaultUILanguage() };
        let summary = manifest::describe(Stream(stream), language).ok_or(E_FAIL)?;
        let r = self.rect.get();
        let (width, height) = dimensions(r);
        // A system read-only text control provides keyboard navigation, wrapping
        // and scrolling without parsing markup, URLs or embedded resources.
        unsafe {
            let child = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("EDIT"),
                &HSTRING::from(summary),
                WS_CHILD
                    | WS_VISIBLE
                    | WS_VSCROLL
                    | WS_TABSTOP
                    | WINDOW_STYLE((ES_READONLY | ES_MULTILINE | ES_AUTOVSCROLL) as u32),
                r.left,
                r.top,
                width,
                height,
                Some(parent),
                None,
                None,
                None,
            )?;
            self.child.set(child);
            let font = GetStockObject(DEFAULT_GUI_FONT);
            SendMessageW(
                child,
                WM_SETFONT,
                Some(WPARAM(font.0 as usize)),
                Some(LPARAM(1)),
            );
            SendMessageW(
                child,
                EM_SETMARGINS,
                Some(WPARAM(3)),
                Some(LPARAM(12 | (12 << 16))),
            );
        }
        Ok(())
    }
    fn Unload(&self) -> Result<()> {
        self.clear();
        Ok(())
    }
    fn SetFocus(&self) -> Result<()> {
        let child = self.GetWindow()?;
        unsafe {
            let _ = KeyboardAndMouse::SetFocus(Some(child));
            if KeyboardAndMouse::GetFocus() != child {
                return Err(E_FAIL.into());
            }
        }
        Ok(())
    }
    fn QueryFocus(&self) -> Result<HWND> {
        Ok(unsafe { KeyboardAndMouse::GetFocus() })
    }
    fn TranslateAccelerator(&self, msg: *const MSG) -> Result<()> {
        if msg.is_null() {
            return Err(E_POINTER.into());
        }
        let site = self.site.borrow().clone().ok_or(S_FALSE)?;
        let frame: IPreviewHandlerFrame = site.cast()?;
        // Preserve S_FALSE so the host can keep routing unhandled keys.
        let hr = unsafe {
            (Interface::vtable(&frame).TranslateAccelerator)(Interface::as_raw(&frame), msg)
        };
        if hr == S_OK { Ok(()) } else { Err(hr.into()) }
    }
}
