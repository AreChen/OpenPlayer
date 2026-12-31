//! DXGI indices are short-lived. Save the PCI address and device identity,
//! resolve again on launch, and keep the CLI override authoritative.
use super::player_view::PlayerView;
use gpui::Context;
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory2,
};
use windows_sys::{Wdk::Graphics::Direct3D::*, Win32::Foundation::LUID};

/// Check the already linked runtime without loading any additional DLL or
/// initializing a driver on the UI thread. The worker checks interoperability.
pub(super) fn has_vulkan_renderer() -> bool {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    static AVAILABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *AVAILABLE.get_or_init(|| {
        // SAFETY: libmpv is linked for the lifetime of this program. Only
        // check the export for presence. We never call the returned pointer.
        unsafe {
            let dll = GetModuleHandleW(windows_sys::w!("libmpv-2.dll"));
            !dll.is_null()
                && GetProcAddress(dll, c"openplayer_vulkan_win32_v1".as_ptr().cast()).is_some()
        }
    })
}

#[derive(Clone, Debug)]
pub(super) struct Adapter {
    pub key: String,
    pub label: String,
    pub index: u32,
}

fn address(luid: LUID) -> Option<String> {
    let mut open = D3DKMT_OPENADAPTERFROMLUID {
        AdapterLuid: luid,
        hAdapter: 0,
    };
    // SAFETY: valid output pointer, no handle is retained beyond this query.
    if unsafe { D3DKMTOpenAdapterFromLuid(&mut open) } < 0 {
        return None;
    }
    let mut address = D3DKMT_ADAPTERADDRESS::default();
    let mut query = D3DKMT_QUERYADAPTERINFO {
        hAdapter: open.hAdapter,
        Type: KMTQAITYPE_ADAPTERADDRESS,
        pPrivateDriverData: std::ptr::from_mut(&mut address).cast(),
        PrivateDriverDataSize: std::mem::size_of_val(&address) as u32,
    };
    // SAFETY: Query uses the exact C output layout for ADAPTERADDRESS.
    let status = unsafe {
        let status = D3DKMTQueryAdapterInfo(&mut query);
        D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER {
            hAdapter: open.hAdapter,
        });
        status
    };
    if status < 0 {
        return None;
    }
    pci_address(address)
}

fn pci_address(address: D3DKMT_ADAPTERADDRESS) -> Option<String> {
    // A display-only DXGI entry can mirror a real card's vendor, device
    // and name, with a successful query but an all-ones PCI address.
    (address.BusNumber <= 255 && address.DeviceNumber <= 31 && address.FunctionNumber <= 7).then(
        || {
            format!(
                "{:02x}:{:02x}.{}",
                address.BusNumber, address.DeviceNumber, address.FunctionNumber
            )
        },
    )
}

pub(super) fn devices() -> Vec<Adapter> {
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory2>() }) else {
        return vec![];
    };
    let mut out = Vec::<Adapter>::new();
    for index in 0..64 {
        let Ok(adapter) = (unsafe { factory.EnumAdapters1(index) }) else {
            break;
        };
        let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
            continue;
        };
        if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
            continue;
        }
        let Some(bus) = address(LUID {
            LowPart: desc.AdapterLuid.LowPart,
            HighPart: desc.AdapterLuid.HighPart,
        }) else {
            continue;
        };
        let key = format!("{:04x}:{:04x}@{bus}", desc.VendorId, desc.DeviceId);
        if out.iter().any(|d| d.key == key) {
            continue;
        }
        let name = String::from_utf16_lossy(&desc.Description);
        let label = format!("{} · {bus}", name.trim_end_matches('\0'));
        out.push(Adapter { key, label, index });
    }
    out
}

pub(super) fn resolve(key: Option<&str>) -> Option<u32> {
    let key = key?;
    devices()
        .into_iter()
        .find(|d| d.key == key)
        .map(|d| d.index)
}

impl PlayerView {
    pub(super) fn discover_video_devices(&mut self, cx: &mut Context<Self>) {
        let scan = cx.background_executor().spawn(async { devices() });
        cx.spawn(async move |view, cx| {
            let adapters = scan.await;
            let _ = view.update(cx, |v, cx| {
                v.video_devices = adapters;
                v.preferences.invalidate();
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
#[test]
fn reject_sentinel_address_on_a_mirrored_display() {
    let pci = |bus, device, function| {
        pci_address(D3DKMT_ADAPTERADDRESS {
            BusNumber: bus,
            DeviceNumber: device,
            FunctionNumber: function,
        })
    };
    assert_eq!(pci(1, 0, 0).as_deref(), Some("01:00.0"));
    assert_eq!(pci(7, 0, 0).as_deref(), Some("07:00.0"));
    assert_eq!(pci(0, 2, 0).as_deref(), Some("00:02.0"));
    assert_eq!(pci(u32::MAX, 65535, 65535), None);
    assert_eq!(pci(0, 32, 0), None);
    assert_eq!(pci(0, 1, 8), None);
}

#[cfg(test)]
#[test]
#[ignore = "requires a Windows graphics adapter"]
fn physical_video_adapter_roundtrip() {
    let devices = devices();
    assert!(!devices.is_empty());
    for d in devices {
        eprintln!("DXGI {} {} {}", d.index, d.key, d.label);
        assert_eq!(resolve(Some(&d.key)), Some(d.index));
        let _ = openplayer_renderer::create_device(Some(d.index)).unwrap();
    }
    assert!(resolve(None).is_none());
    assert!(resolve(Some("unplugged")).is_none());
}
