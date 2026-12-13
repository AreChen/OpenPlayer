use std::{
    ffi::{CStr, c_char, c_void},
    io::Write,
    mem::transmute,
    os::windows::ffi::OsStrExt,
    path::Path,
    ptr::null_mut,
    sync::OnceLock,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use openplayer_plugin_sdk::FrameGenerationFactor;
use windows::{
    Win32::Graphics::{
        Direct3D12::{
            D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATES,
            ID3D12CommandList, ID3D12CommandQueue, ID3D12Device, ID3D12Resource,
        },
        Dxgi::{IDXGISwapChain, IDXGISwapChain4},
    },
    core::{GUID, Interface},
};
use windows_sys::Win32::{
    Foundation::{FARPROC, FreeLibrary, HMODULE},
    System::LibraryLoader::{
        GetModuleFileNameW, GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
    },
};

// Windows x64 ABI of Intel XeSS-FG 1.3 and XeLL 1.3. Intel uses pack(8),
// C enums and 8-byte pointers. The XeLL sleep flags are one u32 bit field.
#[repr(C)]
#[derive(Default)]
struct Version {
    major: u16,
    minor: u16,
    patch: u16,
    reserved: u16,
}

#[repr(C)]
#[derive(Default)]
struct InitParams {
    application_swap_chain: *mut c_void,
    flags: u32,
    max_interpolated_frames: u32,
    creation_node_mask: u32,
    visible_node_mask: u32,
    buffer_heap: *mut c_void,
    buffer_heap_offset: u64,
    texture_heap: *mut c_void,
    texture_heap_offset: u64,
    pipeline_library: *mut c_void,
    ui_mode: i32,
}

#[repr(C)]
#[derive(Default)]
struct Properties {
    required_descriptor_count: u32,
    buffer_heap_size: u64,
    texture_heap_size: u64,
    constant_buffer_size: u64,
    max_supported_interpolations: u32,
}

#[repr(C)]
struct ResourceData {
    kind: ResourceKind,
    validity: i32,
    base: [u32; 2],
    extent: [u32; 2],
    resource: *mut c_void,
    state: D3D12_RESOURCE_STATES,
}

#[repr(i32)]
pub(super) enum ResourceKind {
    Depth = 1,
    MotionVector = 2,
}

#[repr(C)]
struct FrameConstants {
    view: [f32; 16],
    projection: [f32; 16],
    jitter_x: f32,
    jitter_y: f32,
    motion_scale_x: f32,
    motion_scale_y: f32,
    reset_history: u32,
    frame_render_ms: f32,
}

#[repr(C)]
#[derive(Default)]
struct RawPresentStatus {
    frames_presented: u32,
    frame_generation_result: i32,
    generation_enabled: u32,
}

#[repr(C)]
struct SleepParams {
    minimum_interval_us: u32,
    flags: u32,
}

const _: () = {
    assert!(size_of::<Version>() == 8);
    assert!(size_of::<InitParams>() == 72);
    assert!(size_of::<Properties>() == 40);
    assert!(size_of::<ResourceData>() == 40);
    assert!(size_of::<FrameConstants>() == 152);
    assert!(size_of::<RawPresentStatus>() == 12);
    assert!(size_of::<SleepParams>() == 8);
};

type Handle = *mut c_void;
type LogFn = unsafe extern "C" fn(*const c_char, i32, *mut c_void);
type GetVersion = unsafe extern "C" fn(*mut Version) -> i32;
type CreateContext = unsafe extern "C" fn(*mut c_void, *mut Handle) -> i32;
type DestroyContext = unsafe extern "C" fn(Handle) -> i32;
type InitSwapChain = unsafe extern "C" fn(Handle, *mut c_void, *const InitParams) -> i32;
type GetSwapChain = unsafe extern "C" fn(Handle, *const GUID, *mut *mut c_void) -> i32;
type SetLog = unsafe extern "C" fn(Handle, i32, Option<LogFn>, *mut c_void) -> i32;
type ConnectLatency = unsafe extern "C" fn(Handle, Handle) -> i32;
type GetProperties = unsafe extern "C" fn(Handle, *mut Properties) -> i32;
type SetEnabled = unsafe extern "C" fn(Handle, u32) -> i32;
type TagResource = unsafe extern "C" fn(Handle, *mut c_void, u32, *const ResourceData) -> i32;
type TagConstants = unsafe extern "C" fn(Handle, u32, *const FrameConstants) -> i32;
type SetPresentId = unsafe extern "C" fn(Handle, u32) -> i32;
type GetPresentStatus = unsafe extern "C" fn(Handle, *mut RawPresentStatus) -> i32;
type SetSleepMode = unsafe extern "C" fn(Handle, *const SleepParams) -> i32;
type Sleep = unsafe extern "C" fn(Handle, u32) -> i32;
type AddMarker = unsafe extern "C" fn(Handle, u32, i32) -> i32;

#[repr(i32)]
pub(super) enum Marker {
    SimulationStart = 0,
    SimulationEnd = 1,
    RenderSubmitStart = 2,
    RenderSubmitEnd = 3,
    PresentStart = 4,
    PresentEnd = 5,
}

struct Library(HMODULE);

impl Library {
    fn load(runtime_dir: &Path, filename: &str) -> Result<Self> {
        ensure!(
            runtime_dir.is_absolute(),
            "XeFG runtime directory must be absolute"
        );
        let path = runtime_dir.join(filename);
        let mut wide = path.as_os_str().encode_wide().collect::<Vec<_>>();
        ensure!(!wide.contains(&0), "invalid XeFG library path");
        wide.push(0);
        let module =
            unsafe { LoadLibraryExW(wide.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
        if module.is_null() {
            return Err(std::io::Error::last_os_error())
                .with_context(|| format!("load {}", path.display()));
        }
        let library = Self(module);
        let mut loaded = vec![0_u16; 32_768];
        let len = unsafe { GetModuleFileNameW(module, loaded.as_mut_ptr(), loaded.len() as u32) };
        ensure!(
            len > 0 && (len as usize) < loaded.len(),
            "get loaded XeFG library path"
        );
        use std::os::windows::ffi::OsStringExt;
        let loaded =
            std::path::PathBuf::from(std::ffi::OsString::from_wide(&loaded[..len as usize]));
        ensure!(
            loaded.canonicalize()? == path.canonicalize()?,
            "unexpected loaded library for {filename}"
        );
        Ok(library)
    }

    fn symbol(&self, name: &CStr) -> Result<FARPROC> {
        let address = unsafe { GetProcAddress(self.0, name.as_ptr().cast()) };
        ensure!(
            address.is_some(),
            "missing XeFG runtime export {}",
            name.to_string_lossy()
        );
        Ok(address)
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        unsafe { FreeLibrary(self.0) };
    }
}

macro_rules! symbol {
    ($lib:ident, $name:literal, $ty:ty) => {
        unsafe { transmute::<FARPROC, $ty>($lib.symbol($name)?) }
    };
}

struct Runtime {
    create_fg: CreateContext,
    destroy_fg: DestroyContext,
    init_swap_chain: InitSwapChain,
    get_swap_chain: GetSwapChain,
    set_log: SetLog,
    connect_latency: ConnectLatency,
    get_properties: GetProperties,
    set_enabled: SetEnabled,
    set_interpolated_frames: SetEnabled,
    tag_resource: TagResource,
    tag_constants: TagConstants,
    set_present_id: SetPresentId,
    get_present_status: GetPresentStatus,
    create_ll: CreateContext,
    destroy_ll: DestroyContext,
    set_sleep_mode: SetSleepMode,
    sleep: Sleep,
    add_marker: AddMarker,
    _fg_library: Library,
    _ll_library: Library,
}

impl Runtime {
    fn load(dir: &Path) -> Result<Self> {
        trace("load XeLL library");
        let ll = Library::load(dir, "libxell.dll")?;
        trace("load CUDA XeMFG library");
        let fg = Library::load(dir, "libxess_fg.dll")?;
        trace("resolve XeMFG and XeLL exports");
        let fg_version = symbol!(fg, c"xefgSwapChainGetVersion", GetVersion);
        let ll_version = symbol!(ll, c"xellGetVersion", GetVersion);
        verify_version(fg_version, "XeFG")?;
        verify_version(ll_version, "XeLL")?;
        Ok(Self {
            create_fg: symbol!(fg, c"xefgSwapChainD3D12CreateContext", CreateContext),
            destroy_fg: symbol!(fg, c"xefgSwapChainDestroy", DestroyContext),
            init_swap_chain: symbol!(fg, c"xefgSwapChainD3D12InitFromSwapChain", InitSwapChain),
            get_swap_chain: symbol!(fg, c"xefgSwapChainD3D12GetSwapChainPtr", GetSwapChain),
            set_log: symbol!(fg, c"xefgSwapChainSetLoggingCallback", SetLog),
            connect_latency: symbol!(fg, c"xefgSwapChainSetLatencyReduction", ConnectLatency),
            get_properties: symbol!(fg, c"xefgSwapChainGetProperties", GetProperties),
            set_enabled: symbol!(fg, c"xefgSwapChainSetEnabled", SetEnabled),
            set_interpolated_frames: symbol!(
                fg,
                c"xefgSwapChainSetNumInterpolatedFrames",
                SetEnabled
            ),
            tag_resource: symbol!(fg, c"xefgSwapChainD3D12TagFrameResource", TagResource),
            tag_constants: symbol!(fg, c"xefgSwapChainTagFrameConstants", TagConstants),
            set_present_id: symbol!(fg, c"xefgSwapChainSetPresentId", SetPresentId),
            get_present_status: symbol!(fg, c"xefgSwapChainGetLastPresentStatus", GetPresentStatus),
            create_ll: symbol!(ll, c"xellD3D12CreateContext", CreateContext),
            destroy_ll: symbol!(ll, c"xellDestroyContext", DestroyContext),
            set_sleep_mode: symbol!(ll, c"xellSetSleepMode", SetSleepMode),
            sleep: symbol!(ll, c"xellSleep", Sleep),
            add_marker: symbol!(ll, c"xellAddMarkerData", AddMarker),
            _fg_library: fg,
            _ll_library: ll,
        })
    }
}

fn verify_version(get_version: GetVersion, name: &str) -> Result<()> {
    let mut version = Version::default();
    success(
        unsafe { get_version(&mut version) },
        "query runtime version",
    )?;
    ensure!(
        version.major == 1 && version.minor == 3 && version.patch < 90,
        "unsupported {name} runtime {}.{}.{}",
        version.major,
        version.minor,
        version.patch
    );
    Ok(())
}

pub(super) struct Engine {
    runtime: Option<Runtime>,
    fg: Handle,
    ll: Handle,
    enabled: bool,
    multiplier: Option<FrameGenerationFactor>,
    maximum_multiplier: Option<FrameGenerationFactor>,
}

// The owning thread is the only caller. Retiring a session moves ownership
// after the last frame call, and XeFG teardown can run on that other thread.
unsafe impl Send for Engine {}

impl Engine {
    pub(super) fn new(runtime_dir: &Path, device: &ID3D12Device) -> Result<Self> {
        let mut engine = Self {
            runtime: Some(Runtime::load(runtime_dir)?),
            fg: null_mut(),
            ll: null_mut(),
            enabled: false,
            multiplier: None,
            maximum_multiplier: None,
        };
        let api = engine.runtime.as_ref().unwrap();
        unsafe {
            trace("create XeLL context");
            success(
                (api.create_ll)(device.as_raw(), &mut engine.ll),
                "create XeLL context",
            )?;
            ensure!(!engine.ll.is_null(), "missing XeLL context");
            trace("create CUDA XeMFG context");
            success(
                (api.create_fg)(device.as_raw(), &mut engine.fg),
                "create XeFG context",
            )?;
            ensure!(!engine.fg.is_null(), "missing XeFG context");
            trace("set XeMFG logger");
            success(
                (api.set_log)(engine.fg, 2, Some(log_message), null_mut()),
                "set XeFG logger",
            )?;
            trace("connect CUDA XeMFG to XeLL");
            success(
                (api.connect_latency)(engine.fg, engine.ll),
                "connect XeFG to XeLL",
            )?;
        }
        Ok(engine)
    }

    pub(super) fn swap_chain(
        &mut self,
        queue: &ID3D12CommandQueue,
        composition_chain: &IDXGISwapChain,
        factor: FrameGenerationFactor,
    ) -> Result<IDXGISwapChain4> {
        let api = self.api();
        let mut props = Properties::default();
        trace("query XeMFG capabilities");
        success(
            unsafe { (api.get_properties)(self.fg, &mut props) },
            "query XeFG capabilities",
        )?;
        let supported = FrameGenerationFactor::max_supported(props.max_supported_interpolations);
        let maximum = supported.context("XeMFG found no supported interpolation multiplier")?;
        ensure!(
            factor <= maximum,
            "XeFG {}× is unsupported on this device (maximum {}×)",
            factor.multiplier(),
            maximum.multiplier()
        );
        let params = InitParams {
            application_swap_chain: composition_chain.as_raw(),
            // Reserve supported modes once, so a multiplier change can reuse the proxy.
            max_interpolated_frames: maximum.multiplier() - 1,
            ..Default::default()
        };
        let sleep = SleepParams {
            minimum_interval_us: 0,
            flags: 1,
        };
        let mut raw = null_mut();
        unsafe {
            trace("wrap DirectComposition swap chain with XeMFG");
            success(
                (api.init_swap_chain)(self.fg, queue.as_raw(), &params),
                "wrap DirectComposition swap chain with XeMFG",
            )?;
            trace("configure XeLL");
            success((api.set_sleep_mode)(self.ll, &sleep), "configure XeLL")?;
            trace("get XeMFG swap chain proxy");
            success(
                (api.get_swap_chain)(self.fg, &IDXGISwapChain4::IID, &mut raw),
                "get XeFG swap chain",
            )?;
            ensure!(!raw.is_null(), "missing XeFG swap chain");
        }
        self.maximum_multiplier = Some(maximum);
        let swap_chain = unsafe { IDXGISwapChain4::from_raw(raw) };
        self.set_multiplier(factor)?;
        Ok(swap_chain)
    }

    pub(super) fn multiplier(&self) -> Option<FrameGenerationFactor> {
        self.multiplier
    }

    pub(super) fn set_multiplier(&mut self, factor: FrameGenerationFactor) -> Result<()> {
        let maximum = self
            .maximum_multiplier
            .context("XeMFG swap chain is not initialized")?;
        ensure!(
            factor <= maximum,
            "XeFG {}× is unsupported on this device (maximum {}×)",
            factor.multiplier(),
            maximum.multiplier()
        );
        if self.multiplier != Some(factor) {
            trace("select XeMFG multiplier");
            success(
                unsafe { (self.api().set_interpolated_frames)(self.fg, factor.multiplier() - 1) },
                "select XeMFG multiplier",
            )?;
            self.multiplier = Some(factor);
        }
        Ok(())
    }

    pub(super) fn set_enabled(&mut self, enabled: bool) -> Result<()> {
        if self.enabled != enabled {
            success(
                unsafe { (self.api().set_enabled)(self.fg, u32::from(enabled)) },
                "set XeFG frame generation",
            )?;
            self.enabled = enabled;
        }
        Ok(())
    }

    pub(super) fn sleep(&self, frame: u32) -> Result<()> {
        success(unsafe { (self.api().sleep)(self.ll, frame) }, "XeLL sleep")
    }

    pub(super) fn marker(&self, frame: u32, marker: Marker) -> Result<()> {
        success(
            unsafe { (self.api().add_marker)(self.ll, frame, marker as i32) },
            "mark XeLL frame",
        )
    }

    pub(super) fn tag_resource(
        &self,
        commands: &ID3D12CommandList,
        frame: u32,
        kind: ResourceKind,
        resource: &ID3D12Resource,
        extent: [u32; 2],
    ) -> Result<()> {
        let data = ResourceData {
            kind,
            // ONLY_NOW lets the CUDA provider copy the tag on this command list.
            validity: 1,
            base: [0, 0],
            extent,
            resource: resource.as_raw(),
            state: D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
        };
        success(
            unsafe { (self.api().tag_resource)(self.fg, commands.as_raw(), frame, &data) },
            "tag XeFG guide texture",
        )
    }

    pub(super) fn tag_frame(&self, frame: u32, frame_ms: f32, reset: bool) -> Result<()> {
        let mut identity = [0.; 16];
        for diagonal in [0, 5, 10, 15] {
            identity[diagonal] = 1.;
        }
        let constants = FrameConstants {
            view: identity,
            projection: identity,
            jitter_x: 0.,
            jitter_y: 0.,
            motion_scale_x: 1.,
            motion_scale_y: 1.,
            reset_history: u32::from(reset),
            frame_render_ms: frame_ms,
        };
        success(
            unsafe { (self.api().tag_constants)(self.fg, frame, &constants) },
            "tag XeFG frame constants",
        )
    }

    pub(super) fn set_present_id(&self, frame: u32) -> Result<()> {
        success(
            unsafe { (self.api().set_present_id)(self.fg, frame) },
            "set XeFG present ID",
        )
    }

    pub(super) fn present_status(&self) -> super::PresentStatus {
        let mut status = RawPresentStatus::default();
        let result = unsafe { (self.api().get_present_status)(self.fg, &mut status) };
        super::PresentStatus {
            frames_presented: status.frames_presented,
            frame_generation_result: if result == 0 {
                status.frame_generation_result
            } else {
                result
            },
            generation_enabled: status.generation_enabled != 0,
        }
    }

    fn api(&self) -> &Runtime {
        self.runtime.as_ref().unwrap()
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let Some(runtime) = self.runtime.take() else {
            return;
        };
        if !self.fg.is_null() {
            let result = unsafe { (runtime.destroy_fg)(self.fg) };
            if result != 0 {
                eprintln!("destroy XeFG context failed ({result})");
                // XeFG can still reference XeLL and execute runtime code.
                std::mem::forget(runtime);
                return;
            }
        }
        if !self.ll.is_null() {
            let result = unsafe { (runtime.destroy_ll)(self.ll) };
            if result != 0 {
                eprintln!("destroy XeLL context failed ({result})");
                std::mem::forget(runtime);
            }
        }
    }
}

fn success(result: i32, action: &str) -> Result<()> {
    match result {
        0 => Ok(()),
        -1 => anyhow::bail!("{action} failed: unsupported GPU ({result})"),
        -2 => anyhow::bail!("{action} failed: unsupported GPU driver ({result})"),
        _ => anyhow::bail!("{action} failed ({result})"),
    }
}

pub(super) fn trace(stage: &str) {
    if tracing_enabled() {
        eprintln!("XeMFG setup: {stage}");
    }
}

pub(super) fn trace_frame<T>(frame: u32, stage: &str, operation: impl FnOnce() -> T) -> T {
    if !tracing_enabled() {
        return operation();
    }
    let start = Instant::now();
    let result = operation();
    let elapsed = start.elapsed();
    if elapsed >= Duration::from_millis(2) {
        eprintln!("Video effects frame {frame}: {stage} took {elapsed:.2?}");
    }
    result
}

pub(super) fn tracing_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::var_os("OPENPLAYER_XEMFG_TRACE").is_some_and(|value| value == "1")
    })
}

unsafe extern "C" fn log_message(message: *const c_char, _: i32, _: *mut c_void) {
    if !message.is_null() {
        let message = unsafe { CStr::from_ptr(message) }.to_string_lossy();
        let _ = writeln!(std::io::stderr().lock(), "XeFG: {message}");
    }
}
