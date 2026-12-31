//! Select the physical device in the worker,
//! before creating the render context or opening any media. The UI still
//! checks both UUIDs separately before granting a single DMA-BUF.
use super::{Arc, DeviceId, Mpv, Receiver, Result, Vulkan};
use anyhow::anyhow;
use ash::vk;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(super) enum Vendor {
    Amd,
    Intel,
    Nvidia,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Selection {
    // Only the legacy, explicitly named diagnostic modes apply a vendor filter.
    vendor: Option<Vendor>,
    uuid: Option<[u8; 16]>,
}

impl Selection {
    pub(super) fn new(vendor: Option<Vendor>, uuid: Option<&str>) -> Option<Self> {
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

    pub(super) fn open(
        self,
        mpv: Arc<Mpv>,
        display: Option<DeviceId>,
    ) -> Result<(Vulkan, Receiver<()>)> {
        let mut devices = self.probe()?;
        prioritize(&mut devices, display);
        try_candidates(devices, |uuid| {
            mpv.set_property("vulkan-device", uuid)?;
            let (renderer, updates) = Vulkan::new(mpv.clone())?;
            Ok((renderer.device_id(), (renderer, updates)))
        })
    }

    fn probe(self) -> Result<Vec<DeviceId>> {
        let app = vk::ApplicationInfo::default().api_version(vk::API_VERSION_1_2);
        let info = vk::InstanceCreateInfo::default().application_info(&app);
        // SAFETY: use the same system or bundled loader as the playback worker.
        // The entry outlives the temporary instance. No displays, logical
        // devices or driver objects outlive the enumeration.
        unsafe {
            let entry = ash::Entry::load()?;
            let instance = entry.create_instance(&info, None)?;
            let result = instance.enumerate_physical_devices().map(|devices| {
                devices
                    .into_iter()
                    .filter_map(|physical| {
                        let mut ids = vk::PhysicalDeviceIDProperties::default();
                        let mut props =
                            vk::PhysicalDeviceProperties2::default().push_next(&mut ids);
                        instance.get_physical_device_properties2(physical, &mut props);
                        let properties = props.properties;
                        let id = self.match_device(
                            properties.vendor_id,
                            properties.device_type,
                            ids.device_uuid,
                            ids.driver_uuid,
                        )?;
                        let format = instance.get_physical_device_format_properties(
                            physical,
                            vk::Format::B8G8R8A8_UNORM,
                        );
                        let queues = instance.get_physical_device_queue_family_properties(physical);
                        supports_target(
                            properties.api_version,
                            format.optimal_tiling_features,
                            &queues,
                        )
                        .then_some(id)
                    })
                    .collect()
            });
            instance.destroy_instance(None);
            Ok(result?)
        }
    }

    fn match_device(
        self,
        vendor: u32,
        kind: vk::PhysicalDeviceType,
        device_uuid: [u8; 16],
        driver_uuid: [u8; 16],
    ) -> Option<DeviceId> {
        let expected_vendor = self.vendor.map(|vendor| match vendor {
            Vendor::Amd => 0x1002,
            Vendor::Intel => 0x8086,
            Vendor::Nvidia => 0x10de,
        });
        if expected_vendor.is_some_and(|id| vendor != id)
            || kind == vk::PhysicalDeviceType::CPU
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

// Match libplacebo's Vulkan 1.2 minimum and the BGRA offscreen target. No
// present queue, video extension or external-memory support is required.
fn supports_target(
    version: u32,
    format: vk::FormatFeatureFlags,
    queues: &[vk::QueueFamilyProperties],
) -> bool {
    use vk::{FormatFeatureFlags as F, QueueFlags as Q};
    version >= vk::API_VERSION_1_2
        && format.contains(F::COLOR_ATTACHMENT | F::TRANSFER_SRC | F::BLIT_DST)
        && queues
            .iter()
            .any(|q| q.queue_count > 0 && q.queue_flags.contains(Q::GRAPHICS | Q::COMPUTE))
}

fn prioritize(devices: &mut [DeviceId], display: Option<DeviceId>) {
    // Keep loader order (including PRIME/offload preferences) for the rest.
    if let Some(i) = devices.iter().position(|id| Some(*id) == display) {
        devices[..=i].rotate_right(1);
    }
}

// Probe a real render before opening media. Import is negotiated separately.
fn try_candidates<T>(
    devices: Vec<DeviceId>,
    mut open: impl FnMut(&str) -> Result<(DeviceId, T)>,
) -> Result<T> {
    let mut failure = None;
    for expected in devices {
        // mpv accepts a UUID as vulkan-device. Model names and enumeration
        // indices are ambiguous, and the same device can have multiple ICDs.
        let mut uuid = hex::encode(&expected[..16]);
        for at in [20, 16, 12, 8] {
            uuid.insert(at, '-');
        }
        failure = Some(match open(&uuid) {
            Ok((actual, renderer)) if actual == expected => return Ok(renderer),
            Ok(_) => anyhow!("unexpected Vulkan adapter or driver"),
            Err(err) => err,
        });
    }
    Err(failure.unwrap_or_else(|| anyhow!("no matching hardware Vulkan device")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use vk::PhysicalDeviceType as Kind;

    #[test]
    fn explicit_adapters_require_physical_gpus_of_the_selected_brand() {
        for (brand, vendor) in [
            (Vendor::Amd, 0x1002),
            (Vendor::Intel, 0x8086),
            (Vendor::Nvidia, 0x10de),
        ] {
            let selection = Selection::new(Some(brand), None).unwrap();
            let matches = |id, kind| selection.match_device(id, kind, [1; 16], [2; 16]).is_some();
            for kind in [Kind::INTEGRATED_GPU, Kind::DISCRETE_GPU] {
                assert!(matches(vendor, kind));
                for other in [0x1002, 0x8086, 0x10de, 0]
                    .into_iter()
                    .filter(|v| *v != vendor)
                {
                    assert!(!matches(other, kind));
                }
            }
            assert!(!matches(vendor, Kind::CPU));
            assert!(
                selection
                    .match_device(vendor, Kind::DISCRETE_GPU, [0; 16], [2; 16])
                    .is_none()
            );
        }
    }

    #[test]
    fn explicit_uuid_never_selects_another_card_of_the_same_brand() {
        let nvidia = Selection::new(
            Some(Vendor::Nvidia),
            Some("ABABABAB-abab-abab-abab-abababababab"),
        )
        .unwrap();
        let candidate =
            |device, driver| nvidia.match_device(0x10de, Kind::DISCRETE_GPU, device, driver);
        assert!(candidate([1; 16], [2; 16]).is_none());
        assert!(candidate([0xab; 16], [0; 16]).is_none());
        let id = candidate([0xab; 16], [2; 16]).unwrap();
        assert_eq!(&id[..16], &[0xab; 16]);
        assert_eq!(&id[16..], &[2; 16]);
        assert_eq!(
            Selection::new(Some(Vendor::Nvidia), Some(&"ab".repeat(16))),
            Some(nvidia)
        );
        assert!(Selection::new(Some(Vendor::Nvidia), Some(&"0".repeat(32))).is_none());
        assert!(Selection::new(Some(Vendor::Intel), Some("help")).is_none());
    }

    #[test]
    fn automatic_is_vendor_independent_and_prefers_the_actual_display() {
        use vk::PhysicalDeviceType as Kind;
        let automatic = Selection::new(None, None).unwrap();
        for vendor in [0x1002, 0x8086, 0x10de, 0x13b5, 0xffff] {
            for kind in [
                Kind::INTEGRATED_GPU,
                Kind::DISCRETE_GPU,
                Kind::VIRTUAL_GPU,
                Kind::OTHER,
            ] {
                assert!(
                    automatic
                        .match_device(vendor, kind, [1; 16], [2; 16])
                        .is_some()
                );
            }
            assert!(
                automatic
                    .match_device(vendor, Kind::CPU, [1; 16], [2; 16])
                    .is_none()
            );
        }
        let mut devices = [[1; 32], [2; 32], [3; 32]];
        prioritize(&mut devices, Some([3; 32]));
        prioritize(&mut devices, Some([4; 32]));
        assert_eq!(devices, [[3; 32], [1; 32], [2; 32]]);
        let pinned = Selection::new(None, Some(&"01".repeat(16))).unwrap();
        assert!(
            pinned
                .match_device(0x1234, Kind::INTEGRATED_GPU, [2; 16], [3; 16])
                .is_none()
        );
    }

    #[test]
    fn offscreen_rendering_requires_a_working_queue_and_bgra_not_video_decode() {
        use vk::{FormatFeatureFlags as F, QueueFamilyProperties as Family, QueueFlags as Q};
        let format = F::COLOR_ATTACHMENT | F::TRANSFER_SRC | F::BLIT_DST;
        let group = Family::default()
            .queue_flags(Q::GRAPHICS | Q::COMPUTE)
            .queue_count(1);
        let version = vk::API_VERSION_1_2;
        assert!(supports_target(version, format, &[group]));
        assert!(!supports_target(vk::API_VERSION_1_1, format, &[group]));
        assert!(!supports_target(version, F::COLOR_ATTACHMENT, &[group]));
        assert!(!supports_target(version, format, &[group.queue_count(0)]));
        assert!(!supports_target(
            version,
            format,
            &[group.queue_flags(Q::COMPUTE)]
        ));
    }

    #[test]
    fn retries_failed_initialization_and_rejects_adapter_or_driver_mismatches() {
        let mut calls = 0;
        let opened = try_candidates(vec![[1; 32], [2; 32], [3; 32], [4; 32]], |uuid| {
            calls += 1;
            match calls {
                1 => Err(anyhow!("missing import support")),
                2 => {
                    let mut wrong_driver = [2; 32];
                    wrong_driver[16] = 0;
                    Ok((wrong_driver, 2))
                }
                3 => {
                    assert_eq!(uuid, "03030303-0303-0303-0303-030303030303");
                    Ok(([3; 32], 3))
                }
                _ => unreachable!(),
            }
        });
        assert_eq!(opened.unwrap(), 3);
        assert_eq!(calls, 3);
        assert!(try_candidates::<()>(vec![], |_| unreachable!()).is_err());
        let mut wrong_device = [1; 32];
        wrong_device[0] = 9;
        assert!(try_candidates(vec![[1; 32]], |_| Ok((wrong_device, ()))).is_err());
        assert!(try_candidates::<()>(vec![[1; 32]], |_| Err(anyhow!("unavailable"))).is_err());
    }
}
