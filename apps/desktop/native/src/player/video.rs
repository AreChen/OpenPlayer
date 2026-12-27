mod captions;
mod color;
mod frame_generation;
mod metrics;
mod viewport;
pub(super) use viewport::{Viewport, ViewportSurface};

use anyhow::{Context, Result, anyhow};
use gpui::{Bounds, DevicePixels, Window, WindowCompositionSurface, point, px};
use libmpv2::Mpv;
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
    render: RenderContext,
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
    metrics: Option<metrics::Metrics>,
    cadence: Option<openplayer_renderer::Cadence>,
    benchmark_frames: bool,
    pub(super) submitted_video: bool,
    #[cfg(test)]
    pub(super) probe_resizes: usize,
}

struct VideoSurface {
    portal: WindowCompositionSurface,
    above: Option<WindowCompositionSurface>,
    swap_chain: IDXGISwapChain1,
    visible_chain: Rc<RefCell<IDXGISwapChain1>>,
    // Enhancement uses the same portal but has its own swap-chain dimensions.
    buffer_size: gpui::Size<DevicePixels>,
    bounds: Bounds<DevicePixels>,
}

impl VideoSurface {
    fn new(window: &Window, device: &ID3D11Device, alpha: DXGI_ALPHA_MODE) -> Result<Self> {
        let bounds = device_bounds(window);
        let chain = Self::chain(
            device,
            alpha,
            bounds.size.width.0.max(1) as u32,
            bounds.size.height.0.max(1) as u32,
        )?;
        Self::attach(window, chain, bounds)
    }

    fn chain(
        device: &ID3D11Device,
        alpha: DXGI_ALPHA_MODE,
        width: u32,
        height: u32,
    ) -> Result<IDXGISwapChain1> {
        Self::chain_for(device, alpha, width, height, DXGI_FORMAT_B8G8R8A8_UNORM)
    }
    fn chain_for(
        device: &ID3D11Device,
        alpha: DXGI_ALPHA_MODE,
        width: u32,
        height: u32,
        format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT,
    ) -> Result<IDXGISwapChain1> {
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: width,
            Height: height,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: alpha,
            ..Default::default()
        };
        let swap_chain = unsafe {
            let dxgi: IDXGIDevice = device.cast()?;
            let factory: IDXGIFactory2 = dxgi.GetAdapter()?.GetParent()?;
            factory.CreateSwapChainForComposition(device, &desc, None)?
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
        let visible_chain = Rc::new(RefCell::new(swap_chain.clone()));
        let attach = (|| {
            let attachment = portal.platform_surface()?;
            set_visual_content(attachment.platform_handle()?, &swap_chain)?;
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

    fn show(&self, window: &Window, chain: &IDXGISwapChain1) -> Result<()> {
        let composition = window.enable_window_composition()?;
        let attachment = self.portal.platform_surface()?;
        set_visual_content(attachment.platform_handle()?, chain)?;
        // GPUI skips unchanged bounds. Reapplying layer order commits the new content.
        let overlay = self.above.as_ref().map_or_else(
            || composition.overlay_surface(),
            WindowCompositionSurface::id,
        );
        if let Err(error) = composition.place_below(self.portal.id(), overlay) {
            let previous = self.visible_chain.borrow();
            if let Ok(handle) = attachment.platform_handle() {
                let _ = set_visual_content(handle, &previous);
            }
            let _ = composition.place_below(self.portal.id(), overlay);
            return Err(error);
        }
        *self.visible_chain.borrow_mut() = chain.clone();
        Ok(())
    }
}

// Only the pre-playback D3D11 context crosses a thread boundary. The worker
// has no window, swap chain, active decoder or other users of this device.
pub(super) struct PreparedVideo {
    render: RenderContext,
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

impl PreparedVideo {
    fn create(adapter: Option<u32>, direct: bool) -> Result<Self> {
        let mpv = Arc::new(if direct {
            openplayer_backend_mpv::create_d3d11_player()?
        } else {
            openplayer_backend_mpv::create_player()?
        });
        let (device, immediate) = create_device(adapter)?;
        let (render, updates) = RenderContext::new(mpv.clone(), &device)?;
        Ok(Self {
            render,
            mpv,
            device,
            immediate,
            updates,
        })
    }

    pub(super) fn start(adapter: Option<u32>) -> Preparation {
        let (tx, rx) = tokio::sync::oneshot::channel();
        // No join from the UI thread. DXGI initialization can send window messages.
        if let Err(error) = std::thread::Builder::new()
            .name("prepare-video".into())
            .spawn(move || {
                if !tx.is_closed() {
                    let _ = tx.send(Self::create(adapter, true));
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
    ) -> Result<(Arc<Mpv>, VideoRenderer, Receiver<()>)> {
        // Drivers which cannot initialize off-thread get one normal UI-thread retry.
        let Self {
            render,
            mpv,
            device,
            immediate,
            updates,
        } = match result {
            Some(Ok(ready)) => ready,
            failed => {
                if let Some(Err(error)) = failed {
                    eprintln!("Video preparation failed: {error:#}");
                }
                Self::create(adapter, false)?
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
                cadence: openplayer_renderer::Cadence::from_environment(),
                benchmark_frames: openplayer_renderer::Cadence::benchmark_enabled(),
                submitted_video: false,
                #[cfg(test)]
                probe_resizes: 0,
            },
            updates,
        ))
    }
}

impl VideoRenderer {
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
        if show != self.metrics.is_some() {
            self.metrics = show.then(metrics::Metrics::new);
        }
    }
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
            if !self.fallback_color(window)? {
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
        let resized = surface.resize(&self.immediate, bounds)?;
        #[cfg(test)]
        if resized {
            self.probe_resizes += 1;
        }
        let updated = self.render.updated();
        if std::mem::take(&mut self.redraw) || resized || updated {
            let texture = unsafe { surface.swap_chain.GetBuffer::<ID3D11Texture2D>(0)? };
            let info = if !self.submitted_video || self.metrics.is_some() || self.benchmark_frames {
                self.render.next_frame().ok()
            } else {
                None
            };
            let source = info.is_some_and(|frame| frame.new_frame);
            self.render.draw(&texture)?;
            let timer = self.metrics.as_ref().map(|_| std::time::Instant::now());
            let presented = unsafe { surface.swap_chain.Present(0, DXGI_PRESENT(0)) };
            presented.ok()?;
            if presented.0 == 0 {
                // A paused decoder can deliver the initial picture as a redraw.
                // It releases the start barrier but is not a new source sample.
                self.submitted_video |= source || info.is_some_and(|frame| frame.redraw);
                if source && self.benchmark_frames {
                    openplayer_renderer::Cadence::record_source_present();
                }
            }
            if let Some(metrics) = &mut self.metrics {
                metrics.times = Default::default();
                metrics.extent = [bounds.size.width.0 as u32, bounds.size.height.0 as u32];
                metrics.submitted(
                    &surface.swap_chain,
                    source,
                    false,
                    0,
                    false,
                    timer.unwrap().elapsed(),
                );
            }
            self.render.report_swap();
            if let Some(cadence) = &mut self.cadence {
                cadence.submitted(&surface.swap_chain);
            }
        }
        Ok(())
    }
}

fn device_bounds(window: &Window) -> Bounds<DevicePixels> {
    Bounds::new(point(px(0.), px(0.)), window.viewport_size())
        .to_device_pixels(window.scale_factor())
}

fn set_visual_content(handle: Box<dyn std::any::Any>, swap_chain: &IDXGISwapChain1) -> Result<()> {
    let handle = handle
        .downcast::<IUnknown>()
        .map_err(|_| anyhow!("GPUI did not provide a DirectComposition visual"))?;
    let visual: IDCompositionVisual = handle.cast()?;
    unsafe { visual.SetContent(swap_chain)? };
    Ok(())
}
