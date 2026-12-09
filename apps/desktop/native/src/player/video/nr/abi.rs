use std::{
    ffi::{CStr, OsString, c_char, c_void},
    fmt,
    fs::{File, OpenOptions},
    io::{self, Read},
    mem,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::OpenOptionsExt,
    },
    path::{Path, PathBuf},
    ptr::{self, NonNull},
    sync::atomic::{AtomicBool, Ordering},
};

use anyhow::{Context, Result, bail, ensure};
use sha2::{Digest, Sha256};
use windows::{
    Win32::Graphics::Direct3D12::{ID3D12Device, ID3D12GraphicsCommandList, ID3D12Resource},
    core::Interface,
};
use windows_sys::Win32::{
    Foundation::{FreeLibrary, HMODULE},
    Storage::FileSystem::FILE_SHARE_READ,
    System::{
        LibraryLoader::{
            GetModuleFileNameW, GetModuleHandleW, GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
            LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
        },
        SystemInformation::GetSystemDirectoryW,
    },
};

use super::NrPreset;

const RUNTIME_NAME: &str = "nvngx_dlssnr.dll";
const LEGACY_RUNTIME_HASH: &str =
    "e67dee209320cdafe0e93e45675d7aa34323a53acc57a72b2e40a181581c989a";
const RTX30_RUNTIME_HASH: &str = "749daadb43f11b2fc0bf39d92a67809978f27b9e96150b631d50fc8d1ec9e3ca";
const API_VERSION: u32 = 0x15;
const NEURAL_RENDERING: u32 = 18;
static NGX_SESSION: AtomicBool = AtomicBool::new(false);

struct Session;

#[derive(Debug)]
pub(in crate::player) struct NeuralRuntimeBusy;

impl fmt::Display for NeuralRuntimeBusy {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("A DLSS NR session already owns NGX")
    }
}

impl std::error::Error for NeuralRuntimeBusy {}

impl Session {
    fn acquire() -> Result<Self> {
        NGX_SESSION
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| Self)
            .map_err(|_| NeuralRuntimeBusy.into())
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        NGX_SESSION.store(false, Ordering::Release);
    }
}

#[derive(Clone, Copy)]
enum RuntimeKind {
    Legacy,
    Rtx30,
}

pub(in crate::player) struct VerifiedNrRuntime {
    file: PathBuf,
    _lease: File,
    kind: RuntimeKind,
}

impl VerifiedNrRuntime {
    pub(in crate::player) fn open(directory: &Path) -> Result<Self> {
        let directory = directory
            .canonicalize()
            .context("Open the DLSS NR runtime folder")?;
        let path = directory.join(RUNTIME_NAME);
        ensure!(
            path.canonicalize().as_deref().ok() == Some(path.as_path()),
            "{RUNTIME_NAME} is missing or is a link"
        );
        let mut file = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(&path)
            .with_context(|| format!("Open {RUNTIME_NAME}"))?;
        let mut digest = Sha256::new();
        let mut buffer = [0; 16 * 1024];
        loop {
            let len = file
                .read(&mut buffer)
                .with_context(|| format!("Read {RUNTIME_NAME}"))?;
            if len == 0 {
                break;
            }
            digest.update(&buffer[..len]);
        }
        let hash = hex::encode(digest.finalize());
        let kind = match hash.as_str() {
            LEGACY_RUNTIME_HASH => RuntimeKind::Legacy,
            RTX30_RUNTIME_HASH => RuntimeKind::Rtx30,
            _ => bail!("{RUNTIME_NAME} does not match a compatible legacy runtime"),
        };
        Ok(Self {
            file: path,
            _lease: file,
            kind,
        })
    }

    pub(super) fn preset(&self, preset: NrPreset) -> NrPreset {
        match self.kind {
            RuntimeKind::Legacy => preset,
            RuntimeKind::Rtx30 => NrPreset::Small,
        }
    }
}

struct Library(HMODULE);

impl Library {
    fn load(path: &Path) -> Result<Self> {
        ensure!(path.is_absolute(), "NGX library path must be absolute");
        let name = wide(path);
        let handle = unsafe {
            LoadLibraryExW(
                name.as_ptr(),
                ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        };
        if handle.is_null() {
            return Err(io::Error::last_os_error())
                .with_context(|| format!("Load {}", path.display()));
        }
        Ok(Self(handle))
    }

    fn export<T: Copy>(&self, name: &'static CStr) -> Result<T> {
        let address = unsafe { GetProcAddress(self.0, name.as_ptr().cast()) }
            .with_context(|| format!("Missing NGX export {}", name.to_string_lossy()))?;
        // The call site selects the function pointer type for the named Win64 export.
        assert_eq!(mem::size_of::<T>(), mem::size_of_val(&address));
        Ok(unsafe { mem::transmute_copy(&address) })
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        unsafe { FreeLibrary(self.0) };
    }
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

fn driver_core_path() -> Result<PathBuf> {
    let mut buffer = vec![0u16; 32768];
    let length = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
    ensure!(
        length != 0 && length < buffer.len(),
        "Read Windows system directory"
    );
    let driver_store = PathBuf::from(OsString::from_wide(&buffer[..length]))
        .join("DriverStore")
        .canonicalize()?;
    // D3D12 has already created the video device, so the loaded graphics driver identifies the active OEM package.
    for filename in ["nvldumdx.dll", "nvwgf2umx.dll", "nvd3dumx.dll"] {
        let filename: Vec<u16> = filename.encode_utf16().chain([0]).collect();
        let driver = unsafe { GetModuleHandleW(filename.as_ptr()) };
        if driver.is_null() {
            continue;
        }
        let length = unsafe { GetModuleFileNameW(driver, buffer.as_mut_ptr(), buffer.len() as u32) }
            as usize;
        if length == 0 || length >= buffer.len() {
            continue;
        }
        let image = PathBuf::from(OsString::from_wide(&buffer[..length]));
        let Ok(candidate) = image.with_file_name("_nvngx.dll").canonicalize() else {
            continue;
        };
        if candidate.starts_with(&driver_store) {
            return Ok(candidate);
        }
    }
    bail!("Could not find NGX in the active NVIDIA graphics driver's package")
}

type InitCore = unsafe extern "C" fn(
    *const c_char,
    u32,
    *const c_char,
    *const u16,
    *mut c_void,
    // The driver export puts the SDK version before the optional feature information.
    u32,
    *const c_void,
) -> u32;
type InitFeature = unsafe extern "C" fn(u64, *const u16, *mut c_void, u32, *const c_void) -> u32;
type Allocate = unsafe extern "C" fn(*mut *mut ParameterObject) -> u32;
type Destroy = unsafe extern "C" fn(*mut ParameterObject) -> u32;
type Create = unsafe extern "C" fn(*mut c_void, u32, *mut ParameterObject, *mut *mut c_void) -> u32;
type Evaluate =
    unsafe extern "C" fn(*mut c_void, *const c_void, *mut ParameterObject, *const c_void) -> u32;
type Release = unsafe extern "C" fn(*mut c_void) -> u32;
type Shutdown = unsafe extern "C" fn(device: *mut c_void, remaining_contexts: *mut u32) -> u32;

#[repr(C)]
struct ParameterObject {
    vtable: *const ParameterVtable,
}

#[repr(C)]
struct ParameterVtable {
    // MSVC lays out the overloaded setters in reverse declaration order on x64.
    _set_pointer: unsafe extern "C" fn(*mut ParameterObject, *const c_char, *mut c_void),
    set_d3d12_resource: unsafe extern "C" fn(*mut ParameterObject, *const c_char, *mut c_void),
    _set_d3d11_resource: unsafe extern "C" fn(*mut ParameterObject, *const c_char, *mut c_void),
    set_i32: unsafe extern "C" fn(*mut ParameterObject, *const c_char, i32),
    set_u32: unsafe extern "C" fn(*mut ParameterObject, *const c_char, u32),
    _set_f64: unsafe extern "C" fn(*mut ParameterObject, *const c_char, f64),
    set_f32: unsafe extern "C" fn(*mut ParameterObject, *const c_char, f32),
    set_u64: unsafe extern "C" fn(*mut ParameterObject, *const c_char, u64),
}

pub(super) struct Parameters(NonNull<ParameterObject>);

impl Parameters {
    fn vtable(&self) -> &ParameterVtable {
        // NVIDIA returns an NGX Parameter implementation with the Win64 SDK's virtual-method order.
        unsafe { &*self.0.as_ref().vtable }
    }

    pub(super) fn u64(&mut self, key: &'static CStr, value: u64) {
        unsafe { (self.vtable().set_u64)(self.0.as_ptr(), key.as_ptr(), value) };
    }

    pub(super) fn f32(&mut self, key: &'static CStr, value: f32) {
        unsafe { (self.vtable().set_f32)(self.0.as_ptr(), key.as_ptr(), value) };
    }

    pub(super) fn u32(&mut self, key: &'static CStr, value: u32) {
        unsafe { (self.vtable().set_u32)(self.0.as_ptr(), key.as_ptr(), value) };
    }

    pub(super) fn i32(&mut self, key: &'static CStr, value: i32) {
        unsafe { (self.vtable().set_i32)(self.0.as_ptr(), key.as_ptr(), value) };
    }

    pub(super) fn resource(&mut self, key: &'static CStr, value: &ID3D12Resource) {
        unsafe {
            (self.vtable().set_d3d12_resource)(self.0.as_ptr(), key.as_ptr(), value.as_raw())
        };
    }
}

pub(super) unsafe extern "C" fn scaling_ratio(parameters: *mut c_void) -> i32 {
    let Some(parameters) = NonNull::new(parameters.cast()) else {
        return 0;
    };
    Parameters(parameters).f32(c"DLSSNR.ScalingRatio", 1.0);
    1
}

fn check(operation: &str, result: u32) -> Result<()> {
    ensure!(
        (result & 0xfff0_0000) != 0xbad0_0000,
        "{operation}: NGX status 0x{result:08x}"
    );
    Ok(())
}

#[derive(Clone, Copy)]
struct FeatureFunctions {
    create: Create,
    evaluate: Evaluate,
    release: Release,
}

impl FeatureFunctions {
    fn load(library: &Library) -> Result<Self> {
        Ok(Self {
            create: library.export(c"NVSDK_NGX_D3D12_CreateFeature")?,
            evaluate: library.export(c"NVSDK_NGX_D3D12_EvaluateFeature")?,
            release: library.export(c"NVSDK_NGX_D3D12_ReleaseFeature")?,
        })
    }
}

pub(super) struct Ngx {
    device: ID3D12Device,
    allocate: Allocate,
    destroy: Destroy,
    core_shutdown: Shutdown,
    feature: FeatureFunctions,
    _caller: caller::CallerIdentity,
    _runtime: Library,
    _core: Library,
    _session: Session,
}

impl Ngx {
    pub(super) fn open(runtime: &VerifiedNrRuntime, device: &ID3D12Device) -> Result<Self> {
        let session = Session::acquire()?;
        let core = Library::load(&driver_core_path()?)?;
        let local = Library::load(&runtime.file)?;
        let core_init: InitCore = core.export(c"NVSDK_NGX_D3D12_Init_ProjectID")?;
        let feature_init: InitFeature = local.export(c"NVSDK_NGX_D3D12_Init_Ext")?;
        let allocate = core.export(c"NVSDK_NGX_D3D12_AllocateParameters")?;
        let destroy = core.export(c"NVSDK_NGX_D3D12_DestroyParameters")?;
        let core_shutdown: Shutdown = core.export(c"NVSDK_NGX_D3D12_Shutdown1")?;
        let feature = FeatureFunctions::load(&local)?;
        let directory = wide(
            runtime
                .file
                .parent()
                .context("Missing NGX runtime directory")?,
        );
        check("Initialize driver NGX", unsafe {
            core_init(
                c"7c134ab9-9677-4af5-a2b2-bca943350861".as_ptr(),
                0,
                c"OpenPlayer".as_ptr(),
                directory.as_ptr(),
                device.as_raw(),
                API_VERSION,
                ptr::null(),
            )
        })?;
        // VerifiedNrRuntime checks and leases the exact file that this private ABI expects.
        let caller = match unsafe { caller::CallerIdentity::install(local.0, runtime.kind) } {
            Ok(caller) => caller,
            Err(error) => {
                let mut remaining = 0;
                let _ = unsafe { core_shutdown(device.as_raw(), &mut remaining) };
                return Err(error);
            }
        };
        let ngx = Self {
            device: device.clone(),
            allocate,
            destroy,
            core_shutdown,
            feature,
            _caller: caller,
            _runtime: local,
            _core: core,
            _session: session,
        };
        check("Initialize local DLSS NR runtime", unsafe {
            feature_init(
                0x0876_232c,
                directory.as_ptr(),
                device.as_raw(),
                API_VERSION,
                ptr::null(),
            )
        })?;
        Ok(ngx)
    }

    pub(super) fn allocate(&self) -> Result<Parameters> {
        let mut raw = ptr::null_mut();
        check("Allocate NGX parameters", unsafe {
            (self.allocate)(&mut raw)
        })?;
        NonNull::new(raw)
            .map(Parameters)
            .context("NGX returned no parameter map")
    }

    pub(super) fn create(
        &self,
        list: &ID3D12GraphicsCommandList,
        params: &mut Parameters,
    ) -> Result<NonNull<c_void>> {
        let mut handle = ptr::null_mut();
        check("Create local DLSS NR feature", unsafe {
            (self.feature.create)(
                list.as_raw(),
                NEURAL_RENDERING,
                params.0.as_ptr(),
                &mut handle,
            )
        })?;
        NonNull::new(handle).context("NGX returned no neural rendering feature")
    }

    pub(super) fn evaluate(
        &self,
        list: &ID3D12GraphicsCommandList,
        handle: NonNull<c_void>,
        params: &mut Parameters,
    ) -> Result<()> {
        check("Evaluate local DLSS NR feature", unsafe {
            (self.feature.evaluate)(
                list.as_raw(),
                handle.as_ptr(),
                params.0.as_ptr(),
                ptr::null(),
            )
        })
    }

    pub(super) fn release(&self, handle: NonNull<c_void>) {
        let _ = unsafe { (self.feature.release)(handle.as_ptr()) };
    }

    pub(super) fn destroy(&self, params: Parameters) {
        let _ = unsafe { (self.destroy)(params.0.as_ptr()) };
    }
}

impl Drop for Ngx {
    fn drop(&mut self) {
        let mut remaining = 0;
        let _ = unsafe { (self.core_shutdown)(self.device.as_raw(), &mut remaining) };
    }
}
#[path = "caller.rs"]
mod caller;
