//! Decoder preferences for a negotiated render path. libmpv matches the
//! actual stream and tries the next compatible method on decoder failure.

#[cfg(windows)]
pub const AUTO_HWDEC: &str = DecodePath::D3d11.hwdec();
#[cfg(unix)]
pub const AUTO_HWDEC: &str = DecodePath::Copy.hwdec();

#[derive(Clone, Copy, Debug)]
pub enum VulkanDecoder {
    VaApi,
    Nvdec,
    Native,
}

#[derive(Clone, Copy, Debug)]
pub enum DecodePath {
    Copy,
    D3d11,
    D3d11WithVulkan,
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
            Self::VideoToolbox => "videotoolbox,auto-copy",
            Self::Vulkan(VulkanDecoder::VaApi) => "vaapi,vulkan,auto-copy",
            Self::Vulkan(VulkanDecoder::Nvdec) => "nvdec,vulkan,auto-copy",
            Self::Vulkan(VulkanDecoder::Native) => "vulkan,vaapi,auto-copy",
        }
    }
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
