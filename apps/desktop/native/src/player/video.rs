mod captions;
mod color;
mod frame_generation;
mod metrics;
pub(super) use metrics::finish_render_benchmark;
mod viewport;
pub(super) use viewport::{Viewport, ViewportSurface};

use super::{
    controller::{Controller, StartupFile},
    isolation::playback::Renderer,
};
use anyhow::{Context, Result, anyhow};
use gpui::{Bounds, DevicePixels, Window, WindowCompositionSurface, point, px};
use openplayer_backend_mpv::Mpv;
use openplayer_renderer::{RenderContext, create_device};
use std::{cell::RefCell, rc::Rc, sync::Arc};
use tokio::sync::mpsc::Receiver;
use windows::{
    Win32::Graphics::{
        Direct3D11::{ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D},
        DirectComposition::IDCompositionVisual,
        Dxgi::{
            Common::{
                DXGI_ALPHA_MODE, DXGI_ALPHA_MODE_IGNORE, DXGI_FORMAT_B8G8R8A8_UNORM,
                DXGI_SAMPLE_DESC,
            },
            DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG,
            DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIDevice,
            IDXGIFactory2, IDXGISwapChain1,
        },
    },
    core::{IUnknown, Interface},
};

pub(super) use frame_generation::{
    EnhancementFrame, EnhancementPlayback, EnhancementSession, FrameGenerationActivity,
};
pub(super) use openplayer_video_effects::{
    ComputeAdapter, ComputeGpuId, ComputeGpuPreferences, EnhancementConfig,
    FrameGenerationResolution, NR_FRAME_LIMITS, NeuralRenderingParameters, NeuralRenderingStyle,
    NeuralRuntimeBusy, VerifiedInterpolator, VerifiedNrRuntime, VideoEffect, compute_adapters,
};

pub(super) struct VideoRenderer {
    // None follows the window. An empty viewport keeps audio and the clock
    // running with the workspace preview folded into its transport bar.
    pub(super) viewport: Option<Bounds<gpui::Pixels>>,
    // The render context must be freed before its owner Mpv is dropped.
    render: Renderer,
    color: color::ColorState,
    device: ID3D11Device,
    immediate: ID3D11DeviceContext,
    surface: Option<VideoSurface>,
    subtitles: Option<captions::SubtitleLayer>,
    recording_captions: std::sync::Weak<std::sync::Mutex<Option<Arc<image::RgbaImage>>>>,
    enhancement: Option<EnhancementSession>,
    warming: Option<frame_generation::Warmup>,
    redraw: bool,
    pub(super) retry_requested: bool,
    metrics: Option<Box<metrics::Metrics>>,
    benchmark_stages: bool,
    cadence: Option<openplayer_renderer::Cadence>,
    benchmark_frames: bool,
    pub(super) submitted_video: bool,
    #[cfg(test)]
    pub(super) probe_resizes: usize,
    #[cfg(test)]
    pub(super) probe_sources: Option<SourceProbe>,
}

// Track application submissions across both swap chains. DirectComposition
// statistics reset at each handoff and aren't comparable across devices.
#[cfg(test)]
#[derive(Default)]
pub(super) struct SourceProbe {
    last: Option<std::time::Instant>,
    pub(super) longest: std::time::Duration,
    pub(super) local: usize,
    pub(super) enhanced: usize,
}

#[cfg(test)]
impl SourceProbe {
    fn record_source_present(&mut self, enhanced: bool) {
        let now = std::time::Instant::now();
        if let Some(last) = self.last.replace(now) {
            self.longest = self.longest.max(now - last);
        }
        if enhanced {
            self.enhanced += 1;
        } else {
            self.local += 1;
        }
    }
}

#[derive(Clone)]
enum Content {
    Local(IDXGISwapChain1),
    Enhanced(super::isolation::effects::GpuVisual),
}

struct VideoSurface {
    portal: WindowCompositionSurface,
    above: Option<WindowCompositionSurface>,
    swap_chain: IDXGISwapChain1,
    visible_chain: Rc<RefCell<Content>>,
    // Enhancement uses the same portal but has its own swap-chain dimensions.
    buffer_size: gpui::Size<DevicePixels>,
    bounds: Bounds<DevicePixels>,
}

impl VideoSurface {
    fn new(window: &Window, device: &ID3D11Device, alpha: DXGI_ALPHA_MODE) -> Result<Self> {
        let bounds = device_bounds(window);
        let chain = Self::chain_for(
            device,
            alpha,
            bounds.size.width.0.max(1) as u32,
            bounds.size.height.0.max(1) as u32,
            DXGI_FORMAT_B8G8R8A8_UNORM,
            alpha == DXGI_ALPHA_MODE_IGNORE,
        )?;
        Self::attach(window, chain, bounds)
    }

    fn chain(
        device: &ID3D11Device,
        alpha: DXGI_ALPHA_MODE,
        width: u32,
        height: u32,
    ) -> Result<IDXGISwapChain1> {
        Self::chain_for(
            device,
            alpha,
            width,
            height,
            DXGI_FORMAT_B8G8R8A8_UNORM,
            false,
        )
    }
    fn chain_for(
        device: &ID3D11Device,
        alpha: DXGI_ALPHA_MODE,
        width: u32,
        height: u32,
        format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT,
        primary: bool,
    ) -> Result<IDXGISwapChain1> {
        let mut desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: width,
            Height: height,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            // When the HWND moves, DWM can hold both flip buffers for a
            // second refresh. Keep one free only on the main video layer.
            BufferCount: if primary { 3 } else { 2 },
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: alpha,
            ..Default::default()
        };
        let swap_chain = unsafe {
            let dxgi: IDXGIDevice = device.cast()?;
            let factory: IDXGIFactory2 = dxgi.GetAdapter()?.GetParent()?;
            match factory.CreateSwapChainForComposition(device, &desc, None) {
                Err(_) if primary => {
                    desc.BufferCount = 2;
                    factory.CreateSwapChainForComposition(device, &desc, None)?
                }
                result => result?,
            }
        };
        Ok(swap_chain)
    }

    fn attach(
        window: &Window,
        swap_chain: IDXGISwapChain1,
        bounds: Bounds<DevicePixels>,
    ) -> Result<Self> {
        let composition = window.enable_window_composition()?;
        let portal = composition.create_native_surface()?;
        let visible_chain = Rc::new(RefCell::new(Content::Local(swap_chain.clone())));
        let attach = (|| {
            let attachment = portal.platform_surface()?;
            set_visual_content(attachment.platform_handle()?, &visible_chain.borrow())?;
            let visible_chain = Rc::downgrade(&visible_chain);
            attachment.set_compositor_recreated_callback(Rc::new(move |visual| {
                if let Some(chain) = visible_chain.upgrade() {
                    set_visual_content(visual, &chain.borrow())?;
                }
                Ok(())
            }))?;
            attachment.set_bounds(bounds)
        })();
        if let Err(error) = attach {
            let _ = composition.remove_surface(portal.id());
            return Err(error);
        }
        Ok(Self {
            portal,
            swap_chain,
            visible_chain,
            buffer_size: bounds.size,
            bounds,
            above: None,
        })
    }

    fn resize(
        &mut self,
        immediate: &ID3D11DeviceContext,
        bounds: Bounds<DevicePixels>,
    ) -> Result<bool> {
        let resized = bounds.size != self.buffer_size;
        if resized {
            // Drop any immediate-context references left by the last mpv draw.
            unsafe {
                immediate.ClearState();
                immediate.Flush();
                self.swap_chain.ResizeBuffers(
                    0,
                    bounds.size.width.0 as u32,
                    bounds.size.height.0 as u32,
                    windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_UNKNOWN,
                    DXGI_SWAP_CHAIN_FLAG(0),
                )?;
            }
            self.buffer_size = bounds.size;
        }
        self.position(bounds)?;
        Ok(resized)
    }

    fn position(&mut self, bounds: Bounds<DevicePixels>) -> Result<()> {
        if self.bounds != bounds {
            self.portal.platform_surface()?.set_bounds(bounds)?;
            self.bounds = bounds;
        }
        Ok(())
    }

    fn remove(self, window: &Window) -> Result<()> {
        window
            .enable_window_composition()?
            .remove_surface(self.portal.id())
    }

    fn show(&self, window: &Window, chain: Content) -> Result<()> {
        let composition = window.enable_window_composition()?;
        let attachment = self.portal.platform_surface()?;
        let attach = || -> Result<()> {
            set_visual_content(attachment.platform_handle()?, &chain)?;
            // GPUI skips unchanged bounds. Reapplying layer order commits the new content.
            let overlay = self.above.as_ref().map_or_else(
                || composition.overlay_surface(),
                WindowCompositionSurface::id,
            );
            composition.place_below(self.portal.id(), overlay)
        };
        if let Err(error) = attach() {
            let overlay = self.above.as_ref().map_or_else(
                || composition.overlay_surface(),
                WindowCompositionSurface::id,
            );
            let previous = self.visible_chain.borrow();
            if let Ok(handle) = attachment.platform_handle() {
                let _ = set_visual_content(handle, &previous);
            }
            let _ = composition.place_below(self.portal.id(), overlay);
            return Err(error);
        }
        *self.visible_chain.borrow_mut() = chain;
        Ok(())
    }
}

// Only the pre-presentation D3D11 context crosses a thread boundary. An
// isolated decoder can already be paused on its own device in another process.
pub(super) struct PreparedVideo {
    preloaded: Option<StartupFile>,
    render: Renderer,
    mpv: Arc<Mpv>,
    device: ID3D11Device,
    immediate: ID3D11DeviceContext,
    updates: Receiver<()>,
}

// SAFETY: render_d3d11.h permits serial use on different threads. All fields
// are private and freshly created together. Sending consumes the only owner,
// the mpv callback only wakes a channel, and neither the render context nor
// the immediate context is touched again by the producer. The normal renderer
// (including the GPUI composition surfaces) remains confined to the UI thread.
unsafe impl Send for PreparedVideo {}

pub(super) type Preparation = tokio::sync::oneshot::Receiver<Result<PreparedVideo>>;

#[derive(Debug)]
pub(super) struct WorkerUnavailable;

impl std::fmt::Display for WorkerUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Could not initialize isolated playback")
    }
}

impl PreparedVideo {
    fn create(adapter: Option<u32>, direct: bool, isolated: bool) -> Result<Self> {
        if isolated {
            let ready = Renderer::start(adapter, direct, false).context(WorkerUnavailable)?;
            return Ok(Self {
                preloaded: None,
                device: ready.device,
                immediate: ready.context,
                mpv: ready.mpv,
                render: ready.render,
                updates: ready.updates,
            });
        }
        let (device, immediate) = create_device(adapter)?;
        let mpv = Arc::new(if direct {
            openplayer_backend_mpv::create_d3d11_player()?
        } else {
            openplayer_backend_mpv::create_player()?
        });
        let (render, updates) = RenderContext::new(mpv.clone(), &device)?;
        Ok(Self {
            preloaded: None,
            render: Renderer::Local(render),
            mpv,
            device,
            immediate,
            updates,
        })
    }

    pub(super) fn start(adapter: Option<u32>, isolated: bool) -> Preparation {
        Self::start_with_file(adapter, isolated, None)
    }

    pub(super) fn start_with_file(
        adapter: Option<u32>,
        isolated: bool,
        file: Option<StartupFile>,
    ) -> Preparation {
        let (tx, rx) = tokio::sync::oneshot::channel();
        // No join from the UI thread. DXGI initialization can send window messages.
        if let Err(error) = std::thread::Builder::new()
            .name("prepare-video".into())
            .spawn(move || {
                if !tx.is_closed() {
                    let ready = Self::create(adapter, true, isolated).map(|mut ready| {
                        if let Some(file) = file
                            && !tx.is_closed()
                            && file.preload(&ready.mpv).unwrap_or(false)
                        {
                            ready.preloaded = Some(file);
                        }
                        ready
                    });
                    let _ = tx.send(ready);
                }
            })
        {
            eprintln!("Starting video preparation: {error}");
        }
        rx
    }

    pub(super) fn finish(
        result: Option<Result<Self>>,
        adapter: Option<u32>,
        controller: &mut Controller,
    ) -> Result<(Arc<Mpv>, VideoRenderer, Receiver<()>)> {
        let isolated = controller.needs_local_worker();
        // Drivers which cannot initialize off-thread get one normal UI-thread retry.
        let Self {
            render,
            mpv,
            device,
            immediate,
            updates,
            ..
        } = match result {
            Some(Ok(ready))
                if ready.mpv.isolated() == isolated
                    && ready
                        .preloaded
                        .as_ref()
                        .is_none_or(|file| controller.accept_preload(file, &ready.mpv)) =>
            {
                ready
            }
            failed => {
                if let Some(Err(error)) = failed {
                    eprintln!("Video preparation failed: {error:#}");
                }
                Self::create(adapter, false, isolated).or_else(|err| {
                    if adapter.is_none() {
                        return Err(err);
                    }
                    eprintln!("Selected adapter unavailable. Retrying the default device: {err:#}");
                    Self::create(None, true, isolated)
                })?
            }
        };
        Ok((
            mpv.clone(),
            VideoRenderer {
                viewport: None,
                render,
                color: color::ColorState::new(mpv),
                device,
                immediate,
                surface: None,
                subtitles: None,
                recording_captions: Default::default(),
                enhancement: None,
                warming: None,
                redraw: false,
                retry_requested: false,
                metrics: None,
                benchmark_stages: metrics::benchmark_enabled(),
                cadence: openplayer_renderer::Cadence::from_environment(),
                benchmark_frames: openplayer_renderer::Cadence::benchmark_enabled(),
                submitted_video: false,
                #[cfg(test)]
                probe_resizes: 0,
                #[cfg(test)]
                probe_sources: None,
            },
            updates,
        ))
    }
}

impl VideoRenderer {
    pub(super) fn idle(&self) {
        self.render.idle();
    }

    pub(super) fn attach(&mut self, window: &Window) -> Result<()> {
        self.surface = Some(VideoSurface::new(
            window,
            &self.device,
            DXGI_ALPHA_MODE_IGNORE,
        )?);
        eprintln!("D3D11 video swap chain attached to the GPUI window");
        Ok(())
    }

    pub(super) fn detach(&mut self, window: &Window) {
        if let Err(error) = self.stop_enhancement(window) {
            eprintln!("Stop video enhancement: {error:#}");
        }
        if let Err(error) = self.remove_subtitles(window) {
            eprintln!("Detach subtitle surface: {error:#}");
        }
        if let Some(surface) = self.surface.take()
            && let Err(error) = surface.remove(window)
        {
            eprintln!("Detach D3D11 video surface: {error:#}");
        }
    }

    pub(super) fn monitor(&mut self, show: bool) {
        let show = show || self.benchmark_stages;
        if show != self.metrics.is_some() {
            self.metrics = show.then(|| Box::new(metrics::Metrics::new()));
        }
    }
    #[cfg(test)]
    pub(super) fn set_render_case(&mut self, name: Option<&'static str>) {
        if self.benchmark_stages
            && let Some(metrics) = &mut self.metrics
        {
            metrics.set_case(name);
        }
    }
    pub(super) fn monitor_rows(&self) -> Option<&[metrics::DisplayRow]> {
        self.metrics.as_ref()?.rows()
    }
    #[cfg(test)]
    pub(super) fn report(&self) -> Option<metrics::Report> {
        self.metrics.as_ref().and_then(|m| m.output)
    }

    pub(super) fn plain_video(&self) -> bool {
        self.enhancement.is_none() && self.warming.is_none()
    }
    pub(super) fn preview_hidden(&self) -> bool {
        self.viewport
            .is_some_and(|bounds| bounds.size.width <= px(0.))
    }

    fn output_bounds(&self, window: &Window) -> Bounds<DevicePixels> {
        self.viewport.map_or_else(
            || device_bounds(window),
            |bounds| bounds.to_device_pixels(window.scale_factor()),
        )
    }

    #[cfg(test)]
    pub(super) fn probe_output_bounds(&self) -> Option<Bounds<DevicePixels>> {
        Some(
            self.surface
                .as_ref()?
                .portal
                .platform_surface()
                .ok()?
                .bounds(),
        )
    }

    pub(super) fn drain_hidden(&mut self) -> Result<()> {
        self.redraw = true;
        self.hold_enhancement_frame()
    }
    pub(super) fn draw(&mut self, window: &Window) -> Result<()> {
        if let Err(error) = self.draw_primary(window) {
            if !self.fallback_color()? {
                return Err(error);
            }
            eprintln!("Retrying video on 8-bit output: {error:#}");
            self.draw_primary(window)?;
        }
        Ok(())
    }
    fn draw_primary(&mut self, window: &Window) -> Result<()> {
        let bounds = self.output_bounds(window);
        let surface = self
            .surface
            .as_mut()
            .context("missing D3D11 video surface")?;
        if bounds.size.width.0 <= 0 || bounds.size.height.0 <= 0 {
            return Ok(());
        }
        let mut timer = self.metrics.as_ref().map(|_| metrics::Frame::new());
        let updated = self.render.updated();
        // An empty render context can be invalidated before the first frame
        // or while seeking. Drawing it would replace the picture with black.
        // Only inspect frame flags, never filter dark pixels from the source.
        let info = if updated {
            let info = self.render.next_frame().ok();
            if info.is_some_and(|f| !f.new_frame && !f.redraw && !f.repeat) {
                return self.render.skip_frame();
            }
            info
        } else if !self.submitted_video {
            return Ok(());
        } else {
            None
        };
        if let Some(timer) = &mut timer {
            timer.updated();
        }
        let resized = surface.resize(&self.immediate, bounds)?;
        #[cfg(test)]
        if resized {
            self.probe_resizes += 1;
        }
        if std::mem::take(&mut self.redraw) || resized || updated {
            if let Some(timer) = &mut timer {
                timer.prepared();
            }
            let texture = unsafe { surface.swap_chain.GetBuffer::<ID3D11Texture2D>(0)? };
            let source = info.is_some_and(|frame| frame.new_frame);
            self.render
                .draw_timed(&texture, timer.as_mut().map(|t| &mut t.shared))?;
            if let Some(timer) = &mut timer {
                timer.drawn();
            }
            let presented = unsafe { surface.swap_chain.Present(0, DXGI_PRESENT(0)) };
            presented.ok()?;
            let submission = timer.map(|t| {
                t.finish(metrics::Mode {
                    path: "plain",
                    factor: 1,
                    nr_limit: None,
                    width: bounds.size.width.0 as u32,
                    height: bounds.size.height.0 as u32,
                })
            });
            if presented.0 == 0 {
                // Cover both a color-format transition and the ordinary path
                // bridging an effects resize. Never expose a stale/empty buffer.
                if !matches!(&*surface.visible_chain.borrow(), Content::Local(old) if old == &surface.swap_chain)
                {
                    surface.show(window, Content::Local(surface.swap_chain.clone()))?;
                }
                // A paused decoder can deliver the initial picture as a redraw.
                // It releases the start barrier but is not a new source sample.
                self.submitted_video |= source || info.is_some_and(|frame| frame.redraw);
                if source && self.benchmark_frames {
                    openplayer_renderer::Cadence::record_source_present();
                }
                #[cfg(test)]
                if source && let Some(probe) = &mut self.probe_sources {
                    probe.record_source_present(false);
                }
            }
            // The performance monitor and the optional cadence trace can share
            // one driver query for this submission.
            let stats = submission
                .as_ref()
                .map(|_| metrics::sample(&surface.swap_chain));
            if let (Some(metrics), Some(sample), Some(submission)) =
                (&mut self.metrics, stats, submission)
            {
                metrics.submitted(sample, source, false, 0, false, submission);
            }
            self.render.report_swap();
            if let Some(cadence) = &mut self.cadence {
                cadence.submitted_sample(
                    stats.unwrap_or_else(|| metrics::sample(&surface.swap_chain)),
                );
            }
        }
        Ok(())
    }
}

fn device_bounds(window: &Window) -> Bounds<DevicePixels> {
    Bounds::new(point(px(0.), px(0.)), window.viewport_size())
        .to_device_pixels(window.scale_factor())
}

#[test]
#[ignore = "requires D3D11 and ffmpeg"]
fn isolated_render_resize_seek_and_exit() -> Result<()> {
    verify_isolated_render(None, "auto-safe", None)
}

#[test]
#[ignore = "requires a working Vulkan Video H.264 decoder and D3D11"]
fn isolated_vulkan_video_decode() -> Result<()> {
    verify_isolated_render(
        None,
        openplayer_backend_mpv::DecodePath::windows(true).hwdec(),
        Some("vulkan-copy"),
    )
}

#[test]
#[ignore = "requires D3D11VA H.264 support on each physical device"]
fn isolated_dxgi_adapters() -> Result<()> {
    let devices = super::video_devices::devices();
    anyhow::ensure!(!devices.is_empty(), "No physical adapters");
    for adapter in devices {
        eprintln!("Testing {}", adapter.label);
        verify_isolated_render(Some(adapter.index), "auto-safe", Some("d3d11va"))?;
    }
    Ok(())
}

#[cfg(test)]
fn verify_isolated_render(adapter: Option<u32>, hwdec: &str, expected: Option<&str>) -> Result<()> {
    verify_isolated_fixture(adapter, hwdec, expected, &["-c:v", "libx264"])
}

#[test]
#[ignore = "requires D3D11VA HEVC Main10 on every physical adapter and FFmpeg with libx265"]
fn isolated_dxgi_hevc_main10() -> Result<()> {
    let devices = super::video_devices::devices();
    anyhow::ensure!(!devices.is_empty(), "No physical adapters");
    for adapter in devices {
        for prefer_vulkan in [false, true] {
            let hwdec = openplayer_backend_mpv::DecodePath::windows(prefer_vulkan).hwdec();
            eprintln!("Testing HEVC Main10 on {} with {hwdec}", adapter.label);
            verify_isolated_fixture(
                Some(adapter.index),
                hwdec,
                Some("d3d11va"),
                &[
                    "-c:v",
                    "libx265",
                    "-pix_fmt",
                    "yuv420p10le",
                    "-x265-params",
                    "pools=4:log-level=error",
                ],
            )?;
        }
    }
    Ok(())
}

#[cfg(test)]
fn verify_isolated_fixture(
    adapter: Option<u32>,
    hwdec: &str,
    expected: Option<&str>,
    encoder: &[&str],
) -> Result<()> {
    use std::{
        process::Command,
        time::{Duration, Instant},
    };
    use windows::Win32::Graphics::Direct3D11::*;
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("isolated 测试.mp4");
    let path = path.to_str().unwrap();
    let status = Command::new("ffmpeg")
        .args([
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=640x360:r=30",
            "-f",
            "lavfi",
            "-i",
            "anullsrc=channel_layout=stereo:sample_rate=48000",
            "-c:a",
            "aac",
            "-t",
            "6",
        ])
        .args(encoder)
        .args(["-preset", "ultrafast", path])
        .status()?;
    assert!(status.success());
    let PreparedVideo {
        mpv,
        render,
        device,
        immediate,
        mut updates,
        ..
    } = PreparedVideo::create(adapter, true, true)?;
    assert!(mpv.isolated());
    mpv.set_property("pause", true)?;
    mpv.set_property("hwdec", hwdec)?;
    mpv.command("loadfile", &[path, "replace"])?;
    let client = mpv.create_client(None)?;
    client.observe_property("osd-width", libmpv2::Format::Int64, 1)?;
    let mut loaded = false;
    for width in [640, 320, 960] {
        let mut target = None;
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: width * 9 / 16,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
            ArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            ..Default::default()
        };
        unsafe { device.CreateTexture2D(&desc, None, Some(&mut target))? };
        let texture = target.unwrap();
        let start = Instant::now();
        loop {
            anyhow::ensure!(
                start.elapsed() < Duration::from_secs(8),
                "no picture ({width}): loaded={loaded}, path={:?}, vo={:?}",
                mpv.get_property::<String>("path"),
                mpv.get_property::<String>("current-vo")
            );
            if let Some(result) = openplayer_backend_mpv::poll_events(&mpv).load {
                result?;
                loaded = true;
            }
            if updates.try_recv().is_ok() && render.updated() {
                render.draw(&texture)?;
                render.report_swap();
                if loaded && captions::count_bright(&device, &immediate, &texture)? > 500 {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(mpv.get_property::<String>("path")?, path);
        if let Some(expected) = expected {
            anyhow::ensure!(
                mpv.get_property::<String>("hwdec-current")? == expected,
                "requested {expected}, got {:?}",
                mpv.get_property::<String>("hwdec-current")
            );
        }
        eprintln!(
            "isolated {width} frame, hwdec={:?}",
            mpv.get_property::<String>("hwdec-current")
        );
        mpv.command(
            "seek",
            &[if width == 640 { "2" } else { "4" }, "absolute+exact"],
        )?;
    }
    assert!(client.wait_event(0.).is_some());
    use crate::player::capture::{Recording, Screenshot};
    use openplayer_plugin_sdk::{ImageFormat, RecordingFormat};
    let shot = Screenshot {
        subtitles: true,
        enhanced: None,
        overlay: None,
    }
    .save(&mpv, path, temp.path(), ImageFormat::Png)?;
    assert_eq!(image::image_dimensions(shot)?, (640, 360));
    mpv.command("seek", &["0", "absolute+exact"])?;
    mpv.set_property("pause", false)?;
    let mut recording = None;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(6) {
        if render.updated() {
            render.skip_frame()?
        }
        let time = mpv.get_property::<f64>("time-pos").unwrap_or_default();
        if (0.1..0.9).contains(&time) && recording.is_none() {
            recording = Some(Recording::start(
                &mpv,
                path,
                temp.path(),
                RecordingFormat::Mkv,
            )?);
        }
        if recording.is_some() && time > 1.5 {
            break;
        }
        std::thread::sleep(Duration::from_millis(4));
    }
    let mut recording = recording.context("recording did not start")?;
    let output = mpv.get_property::<String>("current-ao")?;
    eprintln!("isolated audio output {output}");
    assert!(!output.is_empty());
    if std::env::var_os("OPENPLAYER_TEST_REQUIRE_AUDIO").is_some() {
        assert_ne!(output, "null", "expected a working audio endpoint");
    }
    recording.stop(&mpv)?;
    let saved = recording.finish()?;
    assert!(saved.metadata()?.len() > 0);
    drop(client);
    drop(render);
    drop(mpv);
    Ok(())
}

fn set_visual_content(handle: Box<dyn std::any::Any>, content: &Content) -> Result<()> {
    let handle = handle
        .downcast::<IUnknown>()
        .map_err(|_| anyhow!("GPUI did not provide a DirectComposition visual"))?;
    let visual: IDCompositionVisual = handle.cast()?;
    // The portal is private to this video surface. DirectComposition only
    // supports cross-device references at visual (not content) boundaries.
    unsafe {
        visual.RemoveAllVisuals()?;
        match content {
            Content::Local(chain) => visual.SetContent(chain)?,
            Content::Enhanced(v) => {
                visual.SetContent(None)?;
                v.attach(&visual)?;
            }
        }
    }
    Ok(())
}
