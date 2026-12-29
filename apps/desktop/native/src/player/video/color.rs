//! Primary video only. UI, subtitle overlays, wall tiles and effect surfaces stay SDR.
use super::*;
use anyhow::ensure;
use std::time::{Duration, Instant};
use windows::Win32::Graphics::Dxgi::{
    Common::{
        DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709 as SDR,
        DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020 as PQ, DXGI_FORMAT_R10G10B10A2_UNORM,
    },
    CreateDXGIFactory1, DXGI_SWAP_CHAIN_COLOR_SPACE_SUPPORT_FLAG_PRESENT, IDXGIFactory1,
    IDXGIOutput6, IDXGISwapChain3,
};
use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromWindow};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Source {
    depth: Option<u8>,
    transfer: String,
    primaries: String,
    format: String,
}

fn depth_from_format(format: &str) -> Option<u8> {
    for (bits, tokens) in [
        (16, &["p16", "p016", "rgb48", "rgba64", "f16"][..]),
        (14, &["p14"][..]),
        (12, &["p12", "p012", "y212"][..]),
        (10, &["p10", "p010", "rgb10", "rgb30", "y210"][..]),
        (9, &["p9"][..]),
    ] {
        if tokens.iter().any(|p| format.contains(p)) {
            return Some(bits);
        }
    }
    matches!(
        format,
        "yuv420p" | "yuv422p" | "yuv444p" | "nv12" | "bgra" | "rgba" | "rgb24" | "yuvj420p"
    )
    .then_some(8)
}

impl Source {
    fn read(mpv: &Mpv) -> Option<Self> {
        let get = |key: &str| {
            mpv.get_property::<String>(key)
                .ok()
                .filter(|s| !s.is_empty() && s != "unknown")
        };
        let format =
            get("video-params/hw-pixelformat").or_else(|| get("video-params/pixelformat"))?;
        let depth = depth_from_format(&format).or_else(|| {
            mpv.get_property::<i64>("video-params/plane-depth")
                .ok()
                .filter(|n| (8..=32).contains(n))
                .map(|n| n as u8)
        });
        Some(Self {
            depth,
            format,
            transfer: get("video-params/gamma").unwrap_or_default(),
            primaries: get("video-params/primaries").unwrap_or_default(),
        })
    }
    fn hdr(&self) -> bool {
        matches!(
            self.transfer.as_str(),
            "pq" | "hlg" | "st2084" | "smpte2084" | "arib-std-b67"
        )
    }
    fn target(&self, peak: Option<u32>) -> Output {
        if self.hdr()
            && let Some(peak) = peak
        {
            Output::Hdr10(peak)
        } else if self.hdr() || self.depth.is_some_and(|v| v > 8) {
            Output::Sdr10
        } else {
            Output::Sdr8
        }
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
enum Output {
    #[default]
    Sdr8,
    Sdr10,
    Hdr10(u32),
}

impl Output {
    fn configure(self, mpv: &Mpv) -> Result<()> {
        let (trc, prim, peak) = match self {
            Self::Hdr10(peak) => ("pq", "bt.2020", peak.to_string()),
            _ => ("auto", "auto", "auto".to_owned()),
        };
        mpv.set_property("target-trc", trc)?;
        mpv.set_property("target-prim", prim)?;
        mpv.set_property("target-peak", peak.as_str())?;
        mpv.set_property(
            "dither-depth",
            if self == Self::Sdr8 { "auto" } else { "10" },
        )?;
        Ok(())
    }
}

pub(super) struct ColorState {
    mpv: Arc<Mpv>,
    checked: Option<Instant>,
    sdr_only: bool,
    source: Option<Source>,
    active: Output,
    requested: Option<Output>,
    factory: Option<IDXGIFactory1>,
    monitor: Option<isize>,
}

impl ColorState {
    pub(super) fn new(mpv: Arc<Mpv>) -> Self {
        Self {
            mpv,
            checked: None,
            sdr_only: false,
            source: None,
            active: Output::Sdr8,
            requested: None,
            factory: None,
            monitor: None,
        }
    }

    // Find the output containing this window, even when decoding on a different GPU.
    fn display_peak(&mut self, window: &Window) -> Option<u32> {
        let hwnd = super::super::hwnd(window).ok()?;
        unsafe {
            let monitor = MonitorFromWindow(hwnd as *mut _, MONITOR_DEFAULTTONEAREST);
            self.monitor = Some(monitor as isize);
            if monitor.is_null() {
                return None;
            }
            if self
                .factory
                .as_ref()
                .is_none_or(|f| !f.IsCurrent().as_bool())
            {
                self.factory = CreateDXGIFactory1::<IDXGIFactory1>().ok();
                self.requested = None;
            }
            let factory = self.factory.as_ref()?;
            for index in 0.. {
                let adapter = factory.EnumAdapters1(index).ok()?;
                for n in 0.. {
                    let Ok(output) = adapter.EnumOutputs(n) else {
                        break;
                    };
                    let Ok(desc) = output.cast::<IDXGIOutput6>().and_then(|o| o.GetDesc1()) else {
                        continue;
                    };
                    if desc.Monitor.0 == monitor && desc.AttachedToDesktop.as_bool() {
                        if desc.ColorSpace != PQ {
                            return None;
                        }
                        let peak = desc.MaxLuminance;
                        return Some(if (100.0..=10000.0).contains(&peak) {
                            peak.round() as u32
                        } else {
                            1000
                        });
                    }
                }
            }
        }
        None
    }
}

impl VideoRenderer {
    #[cfg(test)]
    pub(in crate::player) fn probe_gradient(&self) -> Result<(usize, u64)> {
        let surface = self.surface.as_ref().context("surface")?;
        let texture = unsafe { surface.swap_chain.GetBuffer::<ID3D11Texture2D>(0)? };
        ensure!(
            unsafe { surface.swap_chain.GetDesc1()? }.Format == DXGI_FORMAT_R10G10B10A2_UNORM,
            "expected 10-bit output"
        );
        self.render.draw(&texture)?;
        let mut levels = [false; 1024];
        let mut sum = 0;
        captions::inspect_pixels(&self.device, &self.immediate, &texture, |pixel| {
            let green = (u32::from_le_bytes(pixel) >> 10) & 1023;
            levels[green as usize] = true;
            sum += u64::from(green);
        })?;
        Ok((levels.iter().filter(|&&x| x).count(), sum))
    }

    pub(in crate::player) fn display_changed(&mut self, window: &Window) {
        if let Some(last) = self.color.monitor
            && let Ok(hwnd) = super::super::hwnd(window)
        {
            let monitor = unsafe { MonitorFromWindow(hwnd as *mut _, MONITOR_DEFAULTTONEAREST) };
            if monitor as isize != last
                || self
                    .color
                    .factory
                    .as_ref()
                    .is_some_and(|factory| !unsafe { factory.IsCurrent() }.as_bool())
            {
                self.color.checked = None;
                self.color.requested = None;
            }
        }
    }

    pub(in crate::player) fn invalidate_color(&mut self) {
        self.color.checked = None;
        self.color.requested = None;
        self.color.source = None;
    }

    pub(in crate::player) fn source_label(&self) -> Option<String> {
        let s = self.color.source.as_ref()?;
        let depth = s.depth.map(|b| format!("  {b}-bit")).unwrap_or_default();
        Some(format!(
            "{}{depth}   {}  {}",
            s.format,
            s.primaries.to_uppercase(),
            s.transfer.to_uppercase()
        ))
    }

    pub(in crate::player) fn output_label(&self) -> Option<&'static str> {
        self.color.source.as_ref()?;
        Some(if self.enhancement.is_some() {
            "SDR · 8-bit"
        } else {
            match self.color.active {
                Output::Hdr10(_) => "HDR10 · BT.2020 · PQ",
                Output::Sdr10 => "SDR · 10-bit",
                Output::Sdr8 => "SDR · 8-bit",
            }
        })
    }

    pub(in crate::player) fn sync_color(&mut self, window: &Window, sdr_only: bool) -> bool {
        let color = &mut self.color;
        if color.sdr_only == sdr_only
            && color
                .checked
                .is_some_and(|t| t.elapsed() < Duration::from_secs(1))
        {
            return false;
        }
        color.sdr_only = sdr_only;
        // The controller refreshes tracks on MPV_EVENT_VIDEO_RECONFIG.
        // Reading video-params on a periodic timer can block the render thread
        // during a loop while mpv is waiting for the very same frame to flip.
        let changed = color.source.is_none();
        if changed {
            color.source = Source::read(&color.mpv);
        }
        color.checked = Some(Instant::now());
        let hdr = color.source.as_ref().is_some_and(Source::hdr);
        let peak = if !sdr_only && hdr {
            color.display_peak(window)
        } else {
            None
        };
        let Some(source) = color.source.as_ref() else {
            return false;
        };
        let requested = source.target(peak);
        if !hdr {
            color.monitor = None;
            color.factory = None;
        }
        if color.requested == Some(requested) {
            return changed;
        }
        color.requested = Some(requested);
        let mut target = requested;
        loop {
            if self.color.active == target {
                return changed;
            }
            match self.switch_output(target) {
                Ok(()) => return changed,
                Err(e) => eprintln!("Video output {target:?}: {e:#}"),
            }
            target = match target {
                Output::Hdr10(_) => Output::Sdr10,
                Output::Sdr10 => Output::Sdr8,
                Output::Sdr8 => {
                    self.color.requested = None;
                    return changed;
                }
            };
        }
    }

    pub(super) fn fallback_color(&mut self) -> Result<bool> {
        if self.color.active == Output::Sdr8 {
            return Ok(false);
        }
        self.switch_output(Output::Sdr8)?;
        Ok(true)
    }

    fn switch_output(&mut self, target: Output) -> Result<()> {
        let surface = self.surface.as_mut().context("Missing primary surface")?;
        let size = surface.buffer_size;
        let chain = VideoSurface::chain_for(
            &self.device,
            DXGI_ALPHA_MODE_IGNORE,
            size.width.0.max(1) as u32,
            size.height.0.max(1) as u32,
            if target == Output::Sdr8 {
                DXGI_FORMAT_B8G8R8A8_UNORM
            } else {
                DXGI_FORMAT_R10G10B10A2_UNORM
            },
            true,
        )?;
        if target != Output::Sdr8 {
            let dxgi = chain.cast::<IDXGISwapChain3>()?;
            let space = if matches!(target, Output::Hdr10(_)) {
                PQ
            } else {
                SDR
            };
            unsafe {
                ensure!(
                    dxgi.CheckColorSpaceSupport(space)?
                        & DXGI_SWAP_CHAIN_COLOR_SPACE_SUPPORT_FLAG_PRESENT.0 as u32
                        != 0,
                    "unsupported display color space"
                );
                dxgi.SetColorSpace1(space)?;
            }
        }
        // draw_primary binds the replacement after its first successful present.
        if let Err(e) = target.configure(&self.color.mpv) {
            self.color.active.configure(&self.color.mpv)?;
            return Err(e);
        }
        surface.swap_chain = chain;
        self.color.active = target;
        self.redraw = true;
        eprintln!("OpenPlayer video output {target:?}");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn output_requires_both_hdr_desktop_and_hdr_source() -> Result<()> {
        let mut s = Source {
            depth: depth_from_format("p010"),
            ..Default::default()
        };
        assert_eq!(s.target(Some(600)), Output::Sdr10);
        for trc in ["pq", "hlg"] {
            s.transfer = trc.into();
            assert_eq!(s.target(None), Output::Sdr10);
            assert_eq!(s.target(Some(600)), Output::Hdr10(600));
        }
        assert_eq!(depth_from_format("yuv420p10le"), Some(10));
        assert_eq!(Source::default().target(Some(600)), Output::Sdr8);
        let mpv = openplayer_backend_mpv::create_player()?;
        Output::Hdr10(600).configure(&mpv)?;
        assert_eq!(mpv.get_property::<String>("target-trc")?, "pq");
        Output::Sdr10.configure(&mpv)?;
        assert_eq!(mpv.get_property::<String>("target-prim")?, "auto");
        Output::Sdr8.configure(&mpv)?;
        Ok(())
    }
}
