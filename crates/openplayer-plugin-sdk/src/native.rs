//! OpenPlayer's Win64 native video effect ABI. No Rust layout crosses a DLL boundary.
//! All COM inputs are borrowed for the call. An output transfers one COM reference.
//! Providers are trusted native code. The host serializes calls per session and may
//! transfer ownership to a retirement thread after the final render call.
use std::{ffi::c_void, ptr};

pub const MAX_SETTINGS: usize = 16;

#[derive(Default, Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[repr(C)]
pub struct Settings {
    pub count: u32,
    pub values: [u32; MAX_SETTINGS],
}
pub const ABI: u32 = 0x0002_0001;
pub const FILTER: u32 = 1;
pub const INTERPOLATOR: u32 = 2;
/// DESCRIBE.result for a provider that supplies a sequence of textures.
/// Zero preserves the original swap-chain contract.
pub const TEXTURE_SEQUENCE: i32 = 1;
/// Optional DESCRIBE.enabled mask. The high bit distinguishes an explicit
/// playback-only declaration from an older provider that left this field zero.
pub mod output {
    pub const DECLARED: u32 = 1 << 31;
    pub const SCREENSHOT: u32 = 1;
    pub const RECORDING: u32 = 2;
    pub const OFFLINE: u32 = 4;
    pub const ALL: u32 = SCREENSHOT | RECORDING | OFFLINE;

    pub fn available(stage: u32, delivery: i32, mask: u32) -> u32 {
        if stage != super::FILTER
            && !(stage == super::INTERPOLATOR && delivery == super::TEXTURE_SEQUENCE)
        {
            return 0;
        }
        if mask & DECLARED == 0 {
            ALL
        } else {
            mask & ALL
        }
    }
}

pub const RGBA8: u32 = 28;
pub const OK: i32 = 0;
pub const ERROR: i32 = -1;
pub const BUSY: i32 = -2;
pub const UNSUPPORTED: i32 = -3;
pub const ENTRY: &std::ffi::CStr = c"openplayer_video_v2";
pub type Entry = unsafe extern "C" fn(*mut Call) -> i32;

pub mod op {
    pub const DESCRIBE: u32 = 0;
    pub const CREATE: u32 = 1;
    pub const DESTROY: u32 = 2;
    pub const RESIZE: u32 = 3;
    pub const PROCESS: u32 = 4;
    pub const WRAP_SWAP_CHAIN: u32 = 5;
    pub const MULTIPLIER: u32 = 6;
    pub const ENABLE: u32 = 7;
    pub const PACE: u32 = 8;
    pub const MARKER: u32 = 9;
    pub const TAG_RESOURCE: u32 = 10;
    pub const TAG_FRAME: u32 = 11;
    pub const PRESENT_ID: u32 = 12;
    pub const STATUS: u32 = 13;
    pub const CONFIGURE: u32 = 14;
    /// Consume a borrowed RGBA8 D3D12 input on the CREATE queue. Return
    /// 1 (seed) or the requested factor in value, including the final original.
    pub const INTERPOLATE: u32 = 15;
    /// Copy zero-based value into borrowed input (current back buffer).
    /// Leave it in PRESENT state. The host handles pacing and Present.
    pub const COPY_FRAME: u32 = 16;
    /// Optional texture-provider adapter selection. parameters holds the
    /// D3D11 adapter LUID in little endian on input and the preferred LUID on output.
    pub const ADAPTER: u32 = 17;
}

#[repr(C)]
pub struct Call {
    pub size: u32,
    pub abi: u32,
    pub op: u32,
    pub stage: u32,
    pub session: *mut c_void,
    pub device: *mut c_void,
    pub queue: *mut c_void,
    pub list: *mut c_void,
    pub input: *mut c_void,
    pub output: *mut c_void,
    pub directory: *const u16,
    pub directory_len: u32,
    pub format: u32,
    pub width: u32,
    pub height: u32,
    pub frame: u32,
    pub frame_ms: f32,
    pub reset: u32,
    pub value: u32,
    pub result: i32,
    pub enabled: u32,
    /// Strength, detail, tone, skin detail, mask, style, frame limit, reserved.
    pub parameters: [u8; 8],
    pub settings: Settings,
    pub message: [u8; 384],
}

impl Call {
    pub fn new(op: u32) -> Self {
        Self {
            size: size_of::<Self>() as u32,
            abi: ABI,
            op,
            stage: 0,
            session: ptr::null_mut(),
            device: ptr::null_mut(),
            queue: ptr::null_mut(),
            list: ptr::null_mut(),
            input: ptr::null_mut(),
            output: ptr::null_mut(),
            directory: ptr::null(),
            directory_len: 0,
            format: RGBA8,
            width: 0,
            height: 0,
            frame: 0,
            frame_ms: 0.,
            reset: 0,
            value: 0,
            result: 0,
            enabled: 0,
            parameters: [0; 8],
            settings: Settings::default(),
            message: [0; 384],
        }
    }
    pub fn error(&mut self, text: &str) {
        let len = text.len().min(self.message.len() - 1);
        self.message[..len].copy_from_slice(&text.as_bytes()[..len]);
        self.message[len] = 0;
    }
    pub fn diagnostic(&self) -> String {
        let n = self
            .message
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(self.message.len());
        String::from_utf8_lossy(&self.message[..n]).into_owned()
    }
}

/// Implementations own their state until DESTROY. No pointer into the call may
/// be retained. Use an explicit AddRef to retain a borrowed COM interface.
///
/// # Safety
/// Implementations must respect the COM ownership contract and queue lifetime.
pub unsafe trait Provider: Sized + Send {
    const STAGE: u32;
    const DELIVERY: i32 = 0;
    /// Bit n advertises n×. Zero selects the API 2 defaults.
    const FACTORS: u32 = 0;
    /// Supported uses of the provider's output textures. Set to zero for playback only.
    const OUTPUTS: u32 = if Self::STAGE == FILTER || Self::DELIVERY == TEXTURE_SEQUENCE {
        output::ALL
    } else {
        0
    };
    fn adapter(source: u64) -> Result<u64, Self::Error> {
        Ok(source)
    }
    type Error: std::fmt::Display;
    /// # Safety
    /// Supplied pointers must match the CREATE contract for the stage.
    unsafe fn create(call: &Call) -> Result<Self, Self::Error>;
    /// # Safety
    /// Resources and command lists are valid only for the duration of this call.
    unsafe fn process(&mut self, call: &mut Call) -> Result<(), Self::Error>;
    fn status(_error: &Self::Error) -> i32 {
        ERROR
    }
}

/// # Safety
/// The caller provides a readable size prefix and a unique writable call for
/// compatible versions. Session handles must come from this exact provider.
pub unsafe fn dispatch<P: Provider>(raw: *mut Call) -> i32 {
    if raw.is_null() || unsafe { ptr::read(raw.cast::<u32>()) } < size_of::<Call>() as u32 {
        return UNSUPPORTED;
    }
    let c = unsafe { &mut *raw };
    if c.abi != ABI || c.format != RGBA8 {
        return UNSUPPORTED;
    }
    let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if c.op == op::DESCRIBE {
            c.stage = P::STAGE;
            c.result = P::DELIVERY;
            c.value = P::FACTORS;
            c.enabled = output::DECLARED | P::OUTPUTS;
            return OK;
        }
        if c.stage != P::STAGE {
            return UNSUPPORTED;
        }
        let result = match c.op {
            op::ADAPTER if P::DELIVERY == TEXTURE_SEQUENCE && c.session.is_null() => {
                P::adapter(u64::from_le_bytes(c.parameters))
                    .map(|id| c.parameters = id.to_le_bytes())
            }
            op::CREATE if c.session.is_null() => unsafe { P::create(c) }.map(|p| {
                c.session = Box::into_raw(Box::new(p)).cast();
            }),
            op::CREATE => return ERROR,
            _ if c.session.is_null() => return ERROR,
            op::DESTROY => {
                drop(unsafe { Box::from_raw(c.session.cast::<P>()) });
                c.session = ptr::null_mut();
                Ok(())
            }
            _ => unsafe { (*c.session.cast::<P>()).process(c) },
        };
        match result {
            Ok(()) => OK,
            Err(e) => {
                c.error(&format!("{e:#}"));
                P::status(&e)
            }
        }
    }));
    run.unwrap_or_else(|_| {
        c.error("Native provider panicked");
        ERROR
    })
}

#[macro_export]
macro_rules! export_video_provider {
    ($provider:ty) => {
        /// # Safety
        /// Must be called according to the OpenPlayer native video ABI.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn openplayer_video_v2(call: *mut $crate::native::Call) -> i32 {
            unsafe { $crate::native::dispatch::<$provider>(call) }
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Texture;
    unsafe impl Provider for Texture {
        const STAGE: u32 = INTERPOLATOR;
        const DELIVERY: i32 = TEXTURE_SEQUENCE;
        const FACTORS: u32 = (1 << 2) | (1 << 3) | (1 << 4);
        type Error = &'static str;
        unsafe fn create(_: &Call) -> Result<Self, Self::Error> {
            Ok(Self)
        }
        unsafe fn process(&mut self, _: &mut Call) -> Result<(), Self::Error> {
            Err("unexpected call")
        }
    }
    #[test]
    fn texture_discovery_and_adapter_selection_do_not_create_sessions() {
        let mut c = Call::new(op::DESCRIBE);
        assert_eq!(unsafe { dispatch::<Texture>(&mut c) }, OK);
        assert_eq!(
            (c.stage, c.result, c.value),
            (INTERPOLATOR, TEXTURE_SEQUENCE, 28)
        );
        assert_eq!(c.enabled, output::DECLARED | output::ALL);
        c.op = op::ADAPTER;
        let luid = 0xabcd01234567u64;
        c.parameters = luid.to_le_bytes();
        assert_eq!(unsafe { dispatch::<Texture>(&mut c) }, OK);
        assert_eq!(u64::from_le_bytes(c.parameters), luid);
        assert!(c.session.is_null());
        c.op = op::INTERPOLATE;
        assert_eq!(unsafe { dispatch::<Texture>(&mut c) }, ERROR);
    }
    #[test]
    fn export_permissions_cannot_grant_a_proxy_readable_frames() {
        use output::*;
        assert_eq!(available(INTERPOLATOR, 0, DECLARED | ALL), 0);
        assert_eq!(available(INTERPOLATOR, TEXTURE_SEQUENCE, 0), ALL);
        assert_eq!(available(FILTER, 0, DECLARED), 0);
        assert_eq!(
            available(FILTER, 0, DECLARED | SCREENSHOT | 0x100),
            SCREENSHOT
        );
        assert_eq!(available(FILTER, 0, 0), ALL);
    }
    struct Pass;
    unsafe impl Provider for Pass {
        const STAGE: u32 = FILTER;
        type Error = &'static str;
        unsafe fn create(_: &Call) -> Result<Self, Self::Error> {
            Ok(Self)
        }
        unsafe fn process(&mut self, c: &mut Call) -> Result<(), Self::Error> {
            if c.reset != 0 {
                panic!("bad provider")
            }
            Err("unsupported command")
        }
    }
    #[test]
    fn version_lifecycle_and_panic_boundary() {
        let mut c = Call::new(op::DESCRIBE);
        let invoke = |c: &mut Call| unsafe { dispatch::<Pass>(c) };
        c.size = 4;
        assert_eq!(invoke(&mut c), UNSUPPORTED);
        c.size = size_of::<Call>() as u32;
        c.format = 24;
        assert_eq!(invoke(&mut c), UNSUPPORTED);
        c.format = RGBA8;
        assert_eq!(invoke(&mut c), OK);
        assert_eq!(c.stage, FILTER);
        c.op = op::CREATE;
        assert_eq!(invoke(&mut c), OK);
        c.op = op::PROCESS;
        assert_eq!(invoke(&mut c), ERROR);
        assert_eq!(c.diagnostic(), "unsupported command");
        c.reset = 1;
        assert_eq!(invoke(&mut c), ERROR);
        c.op = op::DESTROY;
        assert_eq!(invoke(&mut c), OK);
        assert!(c.session.is_null());
        assert_eq!(invoke(&mut c), ERROR);
    }
}
