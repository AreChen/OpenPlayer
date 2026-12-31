//! Decoder preferences for a negotiated render path. libmpv matches the
//! actual stream and tries the next compatible method on decoder failure.

#[cfg(windows)]
pub const AUTO_HWDEC: &str = DecodePath::D3d11.hwdec();
#[cfg(unix)]
pub const AUTO_HWDEC: &str = DecodePath::Copy.hwdec();

#[derive(Clone, Copy, Debug)]
pub enum VulkanDecoder {
    Automatic,
    VaApi,
    Nvdec,
    Native,
}

#[derive(Clone, Copy, Debug)]
pub enum DecodePath {
    Copy,
    D3d11,
    D3d11WithVulkan,
    WindowsVulkan { prefer_video: bool },
    VideoToolbox,
    Vulkan(VulkanDecoder),
}

impl DecodePath {
    pub const fn windows(prefer_vulkan: bool) -> Self {
        if prefer_vulkan {
            Self::D3d11WithVulkan
        } else {
            Self::D3d11
        }
    }

    pub const fn hwdec(self) -> &'static str {
        match self {
            Self::Copy => "auto-copy",
            Self::D3d11 => "auto-safe",
            // Use the presentation device's direct HEVC decoder first. A
            // successful Vulkan profile query alone cannot guarantee Main 10
            // output or reliable transitions between HEVC sequences. Keep
            // Vulkan eligible if direct decoding cannot handle this stream.
            Self::D3d11WithVulkan => "hevc-d3d11va,vulkan-copy,d3d11va,auto-safe",
            // The Vulkan renderer can map a matching CUDA device directly.
            // D3D11VA instead hands it a copied frame from the selected LUID.
            // Drivers can advertise a profile but fail during frame submission
            // or a seek. Use the same mapped/platform decoder order on every
            // card. Vulkan Video is a separate, opt-in fallback for streams
            // the platform decoders cannot handle.
            Self::WindowsVulkan {
                prefer_video: false,
            } => "hevc-d3d11va-copy,nvdec,d3d11va-copy,auto-copy",
            Self::WindowsVulkan { prefer_video: true } => {
                "hevc-d3d11va-copy,nvdec,d3d11va-copy,vulkan,auto-copy"
            }
            Self::VideoToolbox => "videotoolbox,auto-copy",
            // mpv validates the mapper and stream profile on the negotiated
            // render device. A PCI vendor ID cannot tell us which ones work.
            Self::Vulkan(VulkanDecoder::Automatic) => "vaapi,nvdec,vulkan,auto-copy",
            Self::Vulkan(VulkanDecoder::VaApi) => "vaapi,vulkan,auto-copy",
            Self::Vulkan(VulkanDecoder::Nvdec) => "nvdec,vulkan,auto-copy",
            Self::Vulkan(VulkanDecoder::Native) => "vulkan,vaapi,nvdec,auto-copy",
        }
    }
}

#[test]
fn windows_vulkan_uses_codec_priorities_on_every_adapter() {
    let preferred = DecodePath::WindowsVulkan { prefer_video: true }.hwdec();
    let standard = DecodePath::WindowsVulkan {
        prefer_video: false,
    }
    .hwdec();
    assert_eq!(
        preferred
            .split(',')
            .take_while(|v| *v != "vulkan")
            .collect::<Vec<_>>(),
        ["hevc-d3d11va-copy", "nvdec", "d3d11va-copy"]
    );
    assert_eq!(preferred.replace(",vulkan,", ","), standard);
    assert!(!standard.split(',').any(|v| v == "vulkan"));
    assert_eq!(standard, "hevc-d3d11va-copy,nvdec,d3d11va-copy,auto-copy");
}

#[test]
fn windows_vulkan_keeps_hevc_direct_and_preserves_alternatives() {
    assert_eq!(DecodePath::windows(false).hwdec(), "auto-safe");
    let order = DecodePath::windows(true).hwdec();
    let mut candidates = order.split(',');
    assert_eq!(candidates.next(), Some("hevc-d3d11va"));
    assert_eq!(
        candidates.collect::<Vec<_>>(),
        ["vulkan-copy", "d3d11va", "auto-safe"]
    );
}
