//! DXGI indices are short-lived. Save the PCI address and device identity,
//! resolve again on launch, and keep the CLI override authoritative.
use super::player_view::PlayerView;
use gpui::Context;
use std::sync::LazyLock;
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIDevice, IDXGIFactory2,
};
use windows::core::Interface;
use windows_sys::{Wdk::Graphics::Direct3D::*, Win32::Foundation::LUID};

const VULKAN_DECODE: &str = "vulkan-copy,d3d11va,auto-safe";
const VULKAN_WITHOUT_HEVC: &str = "h264-vulkan-copy,av1-vulkan-copy,d3d11va,auto-safe";

// UHD 770 driver 32.0.101.7088 can hang between concatenated HEVC segments.
// A decoder crash cannot trigger mpv's ordinary initialization fallback.
fn avoid_vulkan_hevc(vendor: u32, device: u32, version: impl FnOnce() -> Option<i64>) -> bool {
    (vendor, device) == (0x8086, 0xa780) && version() == Some((32_i64 << 48) | (101 << 16) | 7088)
}

pub(super) fn vulkan_decode() -> &'static str {
    // libmpv chooses its Vulkan device independently of the DXGI output.
    // Probe once on opt-in, including when the display is on another GPU.
    static POLICY: LazyLock<&str> = LazyLock::new(|| {
        if devices().iter().any(|d| d.avoid_vulkan_hevc) {
            VULKAN_WITHOUT_HEVC
        } else {
            VULKAN_DECODE
        }
    });
    *POLICY
}

#[derive(Clone, Debug)]
pub(super) struct Adapter {
    pub key: String,
    pub label: String,
    pub index: u32,
    avoid_vulkan_hevc: bool,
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
        out.push(Adapter {
            key,
            label,
            index,
            avoid_vulkan_hevc: avoid_vulkan_hevc(desc.VendorId, desc.DeviceId, || {
                // SAFETY: the adapter is live and the interface ID is static.
                unsafe { adapter.CheckInterfaceSupport(&IDXGIDevice::IID) }.ok()
            }),
        });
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
fn hevc_workaround_is_limited_to_the_reproduced_driver() {
    let driver = 0x0020_0000_0065_1bb0;
    assert!(avoid_vulkan_hevc(0x8086, 0xa780, || Some(driver)));
    assert!(!avoid_vulkan_hevc(0x8086, 0xa780, || Some(driver + 1)));
    assert!(!avoid_vulkan_hevc(0x8086, 0x56a0, || unreachable!()));
    assert!(!avoid_vulkan_hevc(0x10de, 0xa780, || unreachable!()));
    assert!(!avoid_vulkan_hevc(0x8086, 0xa780, || None));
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
    eprintln!("Vulkan Video policy: {}", vulkan_decode());
    for d in devices {
        eprintln!("DXGI {} {} {}", d.index, d.key, d.label);
        assert_eq!(resolve(Some(&d.key)), Some(d.index));
        let _ = openplayer_renderer::create_device(Some(d.index)).unwrap();
    }
    assert!(resolve(None).is_none());
    assert!(resolve(Some("unplugged")).is_none());
}
