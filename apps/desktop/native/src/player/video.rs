mod frame_generation;
mod metrics;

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
            Common::{DXGI_ALPHA_MODE_IGNORE, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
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
    NeuralRuntimeBusy, VerifiedNrRuntime, VerifiedXeFg, VideoEffect, compute_adapters,
};

pub(super) struct VideoRenderer {
    // The render context must be freed before its owner Mpv is dropped.
    render: RenderContext,
    device: ID3D11Device,
    immediate: ID3D11DeviceContext,
    surface: Option<VideoSurface>,
    enhancement: Option<EnhancementSession>,
    warming: Option<frame_generation::Warmup>,
    redraw: bool,
    pub(super) retry_requested: bool,
    metrics: Option<metrics::Metrics>,
    cadence: Option<openplayer_renderer::Cadence>,
}

struct VideoSurface {
    portal: WindowCompositionSurface,
    swap_chain: IDXGISwapChain1,
    visible_chain: Rc<RefCell<IDXGISwapChain1>>,
    bounds: Bounds<DevicePixels>,
}

impl VideoSurface {
    fn show(&self, window: &Window, chain: &IDXGISwapChain1) -> Result<()> {
        let composition = window.enable_window_composition()?;
        let attachment = self.portal.platform_surface()?;
        set_visual_content(attachment.platform_handle()?, chain)?;
        // GPUI skips unchanged bounds. Reapplying layer order commits the new content.
        let overlay = composition.overlay_surface();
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

impl VideoRenderer {
    pub(super) fn new(mpv: Arc<Mpv>, adapter: Option<u32>) -> Result<(Self, Receiver<()>)> {
        let (device, immediate) = create_device(adapter)?;
        let (render, updates) = RenderContext::new(mpv, &device)?;
        Ok((
            Self {
                render,
                device,
                immediate,
                surface: None,
                enhancement: None,
                warming: None,
                redraw: false,
                retry_requested: false,
                metrics: None,
                cadence: openplayer_renderer::Cadence::from_environment(),
            },
            updates,
        ))
    }

    pub(super) fn attach(&mut self, window: &Window) -> Result<()> {
        let bounds = device_bounds(window);
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: bounds.size.width.0.max(1) as u32,
            Height: bounds.size.height.0.max(1) as u32,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_IGNORE,
            ..Default::default()
        };
        let swap_chain = unsafe {
            let dxgi: IDXGIDevice = self.device.cast()?;
            let factory: IDXGIFactory2 = dxgi.GetAdapter()?.GetParent()?;
            factory.CreateSwapChainForComposition(&self.device, &desc, None)?
        };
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
        self.surface = Some(VideoSurface {
            portal,
            swap_chain,
            visible_chain,
            bounds,
        });
        eprintln!("D3D11 video swap chain attached to the GPUI window");
        Ok(())
    }

    pub(super) fn detach(&mut self, window: &Window) {
        if let Err(error) = self.stop_enhancement(window) {
            eprintln!("Stop video enhancement: {error:#}");
        }
        if let Some(surface) = self.surface.take()
            && let Err(error) = window
                .enable_window_composition()
                .and_then(|composition| composition.remove_surface(surface.portal.id()))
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

    pub(super) fn draw(&mut self, window: &Window) -> Result<()> {
        let surface = self
            .surface
            .as_mut()
            .context("missing D3D11 video surface")?;
        let bounds = device_bounds(window);
        if bounds.size.width.0 <= 0 || bounds.size.height.0 <= 0 {
            return Ok(());
        }
        let resized = bounds != surface.bounds;
        if resized {
            // Drop any immediate-context references left by the last mpv draw.
            unsafe {
                self.immediate.ClearState();
                self.immediate.Flush();
                surface.swap_chain.ResizeBuffers(
                    0,
                    bounds.size.width.0 as u32,
                    bounds.size.height.0 as u32,
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    DXGI_SWAP_CHAIN_FLAG(0),
                )?;
            }
            surface.portal.platform_surface()?.set_bounds(bounds)?;
            surface.bounds = bounds;
        }
        let updated = self.render.updated();
        if std::mem::take(&mut self.redraw) || resized || updated {
            let texture = unsafe { surface.swap_chain.GetBuffer::<ID3D11Texture2D>(0)? };
            let source = if self.metrics.is_some() {
                self.render.next_frame().is_ok_and(|info| info.new_frame)
            } else {
                false
            };
            self.render.draw(&texture)?;
            let timer = self.metrics.as_ref().map(|_| std::time::Instant::now());
            unsafe {
                surface.swap_chain.Present(0, DXGI_PRESENT(0)).ok()?;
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
