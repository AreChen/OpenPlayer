//! Explicit AppImage tests only. Select the physical device in the worker,
//! before creating the render context or opening any media. The UI still
//! checks both UUIDs separately before granting a single DMA-BUF.
use super::{Arc, DeviceId, Mpv, Receiver, Result, Vulkan, VulkanDecoder};
use anyhow::{Context, ensure};
use ash::vk;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(super) enum Vendor {
    Intel,
    Nvidia,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Selection {
    vendor: Vendor,
    uuid: Option<[u8; 16]>,
}

impl Selection {
    pub(super) fn new(vendor: Vendor, uuid: Option<&str>) -> Option<Self> {
        let uuid = match uuid {
            None => None,
            Some(value) => {
                let mut bytes = [0; 16];
                if value.len() == 36
                    && [8, 13, 18, 23]
                        .into_iter()
                        .all(|i| value.as_bytes()[i] == b'-')
                {
                    hex::decode_to_slice(value.replace('-', ""), &mut bytes).ok()?;
                } else {
                    hex::decode_to_slice(value, &mut bytes).ok()?;
                }
                if bytes == [0; 16] {
                    return None;
                }
                Some(bytes)
            }
        };
        Some(Self { vendor, uuid })
    }

    pub(super) fn decoder(self) -> VulkanDecoder {
        match self.vendor {
            Vendor::Intel => VulkanDecoder::VaApi,
            Vendor::Nvidia => VulkanDecoder::Nvdec,
        }
    }

    pub(super) fn open(self, mpv: Arc<Mpv>) -> Result<(Vulkan, Receiver<()>)> {
        let expected = self.probe()?;
        let mut uuid = hex::encode(&expected[..16]);
        for at in [20, 16, 12, 8] {
            uuid.insert(at, '-');
        }
        // mpv accepts a UUID as vulkan-device. Names and enumeration indices
        // are ambiguous on machines with two boards of the same model.
        mpv.set_property("vulkan-device", uuid.as_str())?;
        let (renderer, updates) = Vulkan::new(mpv, false)?;
        ensure!(
            renderer.device_id() == expected,
            "unexpected Vulkan adapter or driver"
        );
        Ok((renderer, updates))
    }

    fn probe(self) -> Result<DeviceId> {
        let app = vk::ApplicationInfo::default().api_version(vk::API_VERSION_1_2);
        let info = vk::InstanceCreateInfo::default().application_info(&app);
        // SAFETY: use the same system or bundled loader as the playback worker.
        // The entry outlives the temporary instance. No displays, logical
        // devices or driver objects outlive the enumeration.
        unsafe {
            let entry = ash::Entry::load()?;
            let instance = entry.create_instance(&info, None)?;
            let result = instance.enumerate_physical_devices().map(|devices| {
                devices.into_iter().find_map(|physical| {
                    let mut ids = vk::PhysicalDeviceIDProperties::default();
                    let mut driver = vk::PhysicalDeviceDriverProperties::default();
                    let mut props = vk::PhysicalDeviceProperties2::default()
                        .push_next(&mut ids)
                        .push_next(&mut driver);
                    instance.get_physical_device_properties2(physical, &mut props);
                    self.match_device(
                        props.properties.vendor_id,
                        driver.driver_id,
                        ids.device_uuid,
                        ids.driver_uuid,
                    )
                })
            });
            instance.destroy_instance(None);
            result?.context("no matching hardware Vulkan device")
        }
    }

    fn match_device(
        self,
        vendor: u32,
        driver: vk::DriverId,
        device_uuid: [u8; 16],
        driver_uuid: [u8; 16],
    ) -> Option<DeviceId> {
        let supported = match self.vendor {
            Vendor::Intel => (0x8086, vk::DriverId::INTEL_OPEN_SOURCE_MESA),
            Vendor::Nvidia => (0x10de, vk::DriverId::NVIDIA_PROPRIETARY),
        };
        if (vendor, driver) != supported
            || device_uuid == [0; 16]
            || driver_uuid == [0; 16]
            || self.uuid.is_some_and(|requested| requested != device_uuid)
        {
            return None;
        }
        let mut id = [0; 32];
        id[..16].copy_from_slice(&device_uuid);
        id[16..].copy_from_slice(&driver_uuid);
        Some(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_adapters_reject_other_drivers_and_similarly_named_devices() {
        let intel = Selection::new(Vendor::Intel, None).unwrap();
        let nvidia =
            Selection::new(Vendor::Nvidia, Some("ABABABAB-abab-abab-abab-abababababab")).unwrap();
        let anv = vk::DriverId::INTEL_OPEN_SOURCE_MESA;
        let nv = vk::DriverId::NVIDIA_PROPRIETARY;
        assert!(intel.match_device(0x8086, anv, [1; 16], [2; 16]).is_some());
        assert!(intel.match_device(0x10de, nv, [1; 16], [2; 16]).is_none());
        assert!(
            nvidia
                .match_device(0x10de, anv, [0xab; 16], [2; 16])
                .is_none()
        );
        assert!(nvidia.match_device(0x10de, nv, [1; 16], [2; 16]).is_none());
        assert!(
            nvidia
                .match_device(0x10de, nv, [0xab; 16], [0; 16])
                .is_none()
        );
        let id = nvidia
            .match_device(0x10de, nv, [0xab; 16], [2; 16])
            .unwrap();
        assert_eq!(&id[..16], &[0xab; 16]);
        assert_eq!(&id[16..], &[2; 16]);
        assert!(Selection::new(Vendor::Nvidia, Some(&"0".repeat(32))).is_none());
        assert!(Selection::new(Vendor::Intel, Some("help")).is_none());
    }
}
