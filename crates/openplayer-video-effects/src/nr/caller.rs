use super::RuntimeKind;
use std::{
    ffi::c_void,
    mem::size_of,
    ptr,
    sync::atomic::{AtomicPtr, Ordering},
};

use anyhow::{Result, ensure};
use windows_sys::Win32::{
    Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, HMODULE, SetLastError},
    System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
        GetModuleFileNameW, GetModuleHandleExW, GetModuleHandleW, GetProcAddress,
    },
};

const PAGE_READWRITE: u32 = 0x04;
const CORE_FILENAME: &[u8] = b"nvngx.dll";
static CALLING_MODULE: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());

#[link(name = "kernel32")]
unsafe extern "system" {
    fn VirtualProtect(
        address: *mut c_void,
        length: usize,
        protection: u32,
        previous: *mut u32,
    ) -> i32;
}

pub(super) struct CallerIdentity {
    slot: *mut *mut c_void,
    original: *mut c_void,
}

impl CallerIdentity {
    /// The handle must be the loaded, hash-pinned runtime of this kind and outlive the guard.
    pub(super) unsafe fn install(runtime: HMODULE, kind: RuntimeKind) -> Result<Self> {
        let mut caller = ptr::null_mut();
        ensure!(
            unsafe {
                GetModuleHandleExW(
                    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS
                        | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                    module_name as *const () as *const u16,
                    &mut caller,
                )
            } != 0,
            "Identify the OpenPlayer module for the legacy DLSS NR caller contract"
        );

        let name: Vec<u16> = "kernel32.dll".encode_utf16().chain([0]).collect();
        let kernel = unsafe { GetModuleHandleW(name.as_ptr()) };
        ensure!(
            !kernel.is_null(),
            "Locate the system GetModuleFileNameW export"
        );
        let original = unsafe { GetProcAddress(kernel, c"GetModuleFileNameW".as_ptr().cast()) }
            .ok_or_else(|| anyhow::anyhow!("Missing system GetModuleFileNameW export"))?
            as *mut c_void;
        // Each pinned image has a known slot, which must still contain the original OS import.
        let caller_import = match kind {
            RuntimeKind::Legacy => 0x000a_c080,
            RuntimeKind::Rtx30 => 0x000d_7080,
        };
        let slot = unsafe {
            runtime
                .cast::<u8>()
                .add(caller_import)
                .cast::<*mut c_void>()
        };
        ensure!(
            unsafe { slot.read() } == original,
            "The legacy DLSS NR caller import is incompatible"
        );
        CALLING_MODULE.store(caller, Ordering::Release);
        if !unsafe { swap_import(slot, module_name as *const () as *mut c_void) } {
            CALLING_MODULE.store(ptr::null_mut(), Ordering::Release);
            anyhow::bail!("Set up the legacy DLSS NR caller import");
        }
        Ok(Self { slot, original })
    }
}

impl Drop for CallerIdentity {
    fn drop(&mut self) {
        unsafe { swap_import(self.slot, self.original) };
        CALLING_MODULE.store(ptr::null_mut(), Ordering::Release);
    }
}

unsafe fn swap_import(slot: *mut *mut c_void, value: *mut c_void) -> bool {
    let mut protect = 0;
    let address = slot.cast();
    let length = size_of::<*mut c_void>();
    if unsafe { VirtualProtect(address, length, PAGE_READWRITE, &mut protect) } == 0 {
        return false;
    }
    let previous = unsafe { slot.replace(value) };
    let mut ignored = 0;
    if unsafe { VirtualProtect(address, length, protect, &mut ignored) } == 0 {
        unsafe { slot.write(previous) };
        unsafe { VirtualProtect(address, length, protect, &mut ignored) };
        return false;
    }
    true
}

unsafe extern "system" fn module_name(module: HMODULE, output: *mut u16, capacity: u32) -> u32 {
    if module.is_null() || module != CALLING_MODULE.load(Ordering::Acquire) {
        return unsafe { GetModuleFileNameW(module, output, capacity) };
    }
    let complete = capacity as usize > CORE_FILENAME.len() && !output.is_null();
    if capacity != 0 && !output.is_null() {
        let length = CORE_FILENAME.len().min(capacity as usize - 1);
        for (index, &byte) in CORE_FILENAME[..length].iter().enumerate() {
            unsafe { output.add(index).write(u16::from(byte)) };
        }
        unsafe { output.add(length).write(0) };
    }
    unsafe {
        SetLastError(if complete {
            ERROR_SUCCESS
        } else {
            ERROR_INSUFFICIENT_BUFFER
        })
    };
    if complete {
        CORE_FILENAME.len() as u32
    } else {
        capacity
    }
}
