use std::{ffi::c_char, mem::transmute, ptr};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use windows::Win32::{
    Foundation::LUID,
    Graphics::{
        Direct3D11::ID3D11Device,
        Dxgi::{CreateDXGIFactory1, IDXGIAdapter1, IDXGIDevice, IDXGIFactory4},
    },
};
use windows::core::Interface;
use windows_sys::Win32::{
    Foundation::{FARPROC, FreeLibrary, HMODULE},
    System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
};

use super::frame_generation::VideoEffect;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(transparent)]
pub struct ComputeGpuId(pub [u8; 16]);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct ComputeGpuPreferences {
    pub frame_generation: Option<ComputeGpuId>,
    pub neural_rendering: Option<ComputeGpuId>,
}

impl ComputeGpuPreferences {
    pub fn selected(self, effect: VideoEffect) -> Option<ComputeGpuId> {
        match effect {
            VideoEffect::FrameGeneration => self.frame_generation,
            VideoEffect::NeuralRendering => self.neural_rendering,
        }
    }

    pub fn set(&mut self, effect: VideoEffect, id: Option<ComputeGpuId>) {
        match effect {
            VideoEffect::FrameGeneration => self.frame_generation = id,
            VideoEffect::NeuralRendering => self.neural_rendering = id,
        }
    }
}

pub struct ComputeAdapter {
    pub id: ComputeGpuId,
    pub name: String,
    pub pci: String,
    pub cuda_ordinal: i32,
    pub(crate) luid: LUID,
}

#[derive(Debug)]
pub(super) struct ComputeGpuUnavailable(pub(super) VideoEffect);

impl std::fmt::Display for ComputeGpuUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Select an available NVIDIA compute GPU")
    }
}

impl std::error::Error for ComputeGpuUnavailable {}

struct CudaDriver(HMODULE);

impl CudaDriver {
    fn open() -> Result<Self> {
        let name: Vec<u16> = "nvcuda.dll\0".encode_utf16().collect();
        let library =
            unsafe { LoadLibraryExW(name.as_ptr(), ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
        ensure!(!library.is_null(), "NVIDIA CUDA driver is unavailable");
        Ok(Self(library))
    }

    fn symbol(&self, name: &std::ffi::CStr) -> Result<FARPROC> {
        let symbol = unsafe { GetProcAddress(self.0, name.as_ptr().cast()) };
        ensure!(
            symbol.is_some(),
            "CUDA driver is missing {}",
            name.to_string_lossy()
        );
        Ok(symbol)
    }
}

impl Drop for CudaDriver {
    fn drop(&mut self) {
        unsafe { FreeLibrary(self.0) };
    }
}

macro_rules! cuda_symbol {
    ($driver:ident, $name:literal, $ty:ty) => {
        unsafe { transmute::<FARPROC, $ty>($driver.symbol($name)?) }
    };
}

fn check_cuda(code: i32, operation: &str) -> Result<()> {
    ensure!(code == 0, "{operation} returned CUDA error {code}");
    Ok(())
}

pub fn compute_adapters() -> Result<Vec<ComputeAdapter>> {
    let driver = CudaDriver::open()?;
    let init = cuda_symbol!(driver, c"cuInit", unsafe extern "system" fn(u32) -> i32);
    let count = cuda_symbol!(
        driver,
        c"cuDeviceGetCount",
        unsafe extern "system" fn(*mut i32) -> i32
    );
    let get = cuda_symbol!(
        driver,
        c"cuDeviceGet",
        unsafe extern "system" fn(*mut i32, i32) -> i32
    );
    let uuid = cuda_symbol!(
        driver,
        c"cuDeviceGetUuid",
        unsafe extern "system" fn(*mut [u8; 16], i32) -> i32
    );
    let luid = cuda_symbol!(
        driver,
        c"cuDeviceGetLuid",
        unsafe extern "system" fn(*mut u8, *mut u32, i32) -> i32
    );
    let pci = cuda_symbol!(
        driver,
        c"cuDeviceGetPCIBusId",
        unsafe extern "system" fn(*mut c_char, i32, i32) -> i32
    );
    check_cuda(unsafe { init(0) }, "Initialize CUDA discovery")?;
    let mut total = 0;
    check_cuda(unsafe { count(&mut total) }, "Count CUDA devices")?;
    let factory: IDXGIFactory4 = unsafe { CreateDXGIFactory1() }?;
    let mut result = Vec::new();
    for ordinal in 0..total {
        let (mut device, mut id, mut bytes, mut node) = (0, [0; 16], [0; 8], 0);
        if unsafe {
            get(&mut device, ordinal) != 0
                || uuid(&mut id, device) != 0
                || luid(bytes.as_mut_ptr(), &mut node, device) != 0
        } || node != 1
        {
            continue;
        }
        let luid = LUID {
            LowPart: u32::from_le_bytes(bytes[..4].try_into()?),
            HighPart: i32::from_le_bytes(bytes[4..].try_into()?),
        };
        let Ok(adapter) = (unsafe { factory.EnumAdapterByLuid::<IDXGIAdapter1>(luid) }) else {
            continue;
        };
        let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
            continue;
        };
        if desc.VendorId != 0x10de {
            continue;
        }
        let mut address = [0u8; 32];
        let pci = if unsafe { pci(address.as_mut_ptr().cast(), address.len() as i32, device) } == 0
        {
            String::from_utf8_lossy(address.split(|byte| *byte == 0).next().unwrap_or_default())
                .into_owned()
        } else {
            String::new()
        };
        let name = String::from_utf16_lossy(
            desc.Description
                .split(|word| *word == 0)
                .next()
                .unwrap_or_default(),
        );
        insert_physical(
            &mut result,
            ComputeAdapter {
                id: ComputeGpuId(id),
                cuda_ordinal: ordinal,
                name,
                pci,
                luid,
            },
        );
    }
    result.sort_by(|a, b| a.pci.cmp(&b.pci).then(a.id.0.cmp(&b.id.0)));
    Ok(result)
}

fn insert_physical(adapters: &mut Vec<ComputeAdapter>, adapter: ComputeAdapter) {
    if !adapters
        .iter()
        .any(|existing| existing.id == adapter.id || existing.luid == adapter.luid)
    {
        adapters.push(adapter);
    }
}

pub(super) fn texture_adapter(
    device: &ID3D11Device,
    provider: &crate::native::Provider,
) -> Result<[Option<LUID>; 2]> {
    let dxgi: IDXGIDevice = device.cast()?;
    let source = unsafe { dxgi.GetAdapter()?.GetDesc()?.AdapterLuid };
    let key = (u64::from(source.HighPart as u32) << 32) | u64::from(source.LowPart);
    let selected = provider.adapter(key)?;
    let target = LUID {
        LowPart: selected as u32,
        HighPart: (selected >> 32) as i32,
    };
    Ok([(target != source).then_some(target), None])
}

pub(super) fn resolve_effect_adapters(
    device: &ID3D11Device,
    preferences: ComputeGpuPreferences,
    frame_generation: bool,
    neural_rendering: bool,
) -> Result<[Option<LUID>; 2]> {
    let dxgi: IDXGIDevice = device.cast()?;
    let source = unsafe { dxgi.GetAdapter()?.GetDesc()?.AdapterLuid };
    let active = if frame_generation {
        VideoEffect::FrameGeneration
    } else {
        VideoEffect::NeuralRendering
    };
    let adapters = compute_adapters().with_context(|| ComputeGpuUnavailable(active))?;
    choose_effect_adapters(
        &adapters,
        source,
        preferences,
        frame_generation,
        neural_rendering,
    )
}

fn choose_effect_adapters(
    adapters: &[ComputeAdapter],
    source: LUID,
    preferences: ComputeGpuPreferences,
    frame_generation: bool,
    neural_rendering: bool,
) -> Result<[Option<LUID>; 2]> {
    let resolve = |effect| {
        preferences
            .selected(effect)
            .map(|id| {
                adapters
                    .iter()
                    .find(|gpu| gpu.id == id)
                    .map(|gpu| gpu.luid)
                    .with_context(|| ComputeGpuUnavailable(effect))
            })
            .transpose()
    };
    let nr = if neural_rendering {
        resolve(VideoEffect::NeuralRendering)?
    } else {
        None
    };
    let fg = if frame_generation {
        resolve(VideoEffect::FrameGeneration)?
    } else {
        None
    };
    let presentation_effect = if frame_generation {
        VideoEffect::FrameGeneration
    } else {
        VideoEffect::NeuralRendering
    };
    let source_is_cuda = adapters.iter().any(|gpu| gpu.luid == source);
    let presentation = fg
        .or(nr)
        .or(source_is_cuda.then_some(source))
        .or_else(|| adapters.first().map(|gpu| gpu.luid))
        .with_context(|| ComputeGpuUnavailable(presentation_effect))?;
    // An automatic stage follows the selected stage to avoid a cross-adapter copy.
    let nr = frame_generation.then_some(nr).flatten();
    Ok([(presentation != source).then_some(presentation), nr])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adapter(id: u8, luid: u32) -> ComputeAdapter {
        ComputeAdapter {
            id: ComputeGpuId([id; 16]),
            cuda_ordinal: id as i32,
            name: "RTX 3080 Ti".into(),
            pci: format!("{id:02}:00.0"),
            luid: LUID {
                LowPart: luid,
                HighPart: 0,
            },
        }
    }

    #[test]
    fn keeps_identical_model_names_but_deduplicates_physical_identity() {
        let mut adapters = Vec::new();
        for gpu in [
            adapter(1, 10),
            adapter(2, 20),
            adapter(1, 30),
            adapter(3, 20),
        ] {
            insert_physical(&mut adapters, gpu);
        }
        assert_eq!(adapters.len(), 2);
        assert_eq!(adapters[0].id, ComputeGpuId([1; 16]));
        assert_eq!(adapters[1].id, ComputeGpuId([2; 16]));
    }

    #[test]
    fn resolves_each_saved_gpu_on_the_current_boot() -> Result<()> {
        let adapters = [adapter(2, 54), adapter(1, 43)];
        let [a, b] = [adapters[1].luid, adapters[0].luid];
        let preferences = ComputeGpuPreferences {
            frame_generation: Some(adapters[0].id),
            neural_rendering: Some(adapters[1].id),
        };
        assert_eq!(
            choose_effect_adapters(&adapters, a, preferences, true, true)?,
            [Some(b), Some(a)]
        );
        assert_eq!(
            choose_effect_adapters(&adapters, a, preferences, false, true)?,
            [None, None]
        );
        let automatic = ComputeGpuPreferences {
            frame_generation: None,
            ..preferences
        };
        assert_eq!(
            choose_effect_adapters(&adapters, b, automatic, true, true)?,
            [Some(a), Some(a)]
        );
        let unavailable =
            choose_effect_adapters(&adapters[..1], a, preferences, true, true).unwrap_err();
        assert_eq!(
            unavailable
                .downcast_ref::<ComputeGpuUnavailable>()
                .unwrap()
                .0,
            VideoEffect::NeuralRendering
        );
        Ok(())
    }
}
