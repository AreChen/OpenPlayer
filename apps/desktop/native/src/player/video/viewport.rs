//! One D3D11 immediate context per decoding thread. Only the swap chain crosses
//! to GPUI. DirectComposition keeps presenting even when the controls are idle.
use super::*;

pub(in crate::player) struct Viewport {
    render: Renderer,
    #[cfg(test)]
    device: ID3D11Device,
    immediate: ID3D11DeviceContext,
    chain: IDXGISwapChain1,
    size: (u32, u32),
    #[cfg(test)]
    pub(in crate::player) bright: bool,
}

impl Viewport {
    pub(in crate::player) fn new(
        network: bool,
        adapter: Option<u32>,
    ) -> Result<(Arc<Mpv>, Self, Receiver<()>)> {
        let (device, immediate, mpv, render, updates) = if network {
            let (device, immediate) = create_device(adapter)?;
            let mpv = Arc::new(openplayer_backend_mpv::create_viewport(true)?);
            let (render, updates) = RenderContext::new(mpv.clone(), &device)?;
            (device, immediate, mpv, Renderer::Local(render), updates)
        } else {
            let ready = Renderer::start(adapter, true, true, Backend::D3d11)?;
            (
                ready.device,
                ready.context,
                ready.mpv,
                ready.render,
                ready.updates,
            )
        };
        let chain = VideoSurface::chain(&device, DXGI_ALPHA_MODE_IGNORE, 1, 1)?;
        Ok((
            mpv,
            Self {
                render,
                #[cfg(test)]
                device,
                immediate,
                chain,
                size: (1, 1),
                #[cfg(test)]
                bright: false,
            },
            updates,
        ))
    }

    pub(in crate::player) fn chain(&self) -> IDXGISwapChain1 {
        self.chain.clone()
    }

    pub(in crate::player) fn draw(&mut self, size: (u32, u32)) -> Result<bool> {
        let updated = self.render.updated();
        if size.0 == 0 || size.1 == 0 {
            if updated {
                self.render.skip_frame()?;
            }
            self.size = (0, 0);
            return Ok(false);
        }
        if size != self.size {
            // Resize only on the worker that owns all back-buffer references.
            unsafe {
                self.immediate.ClearState();
                self.immediate.Flush();
                self.chain.ResizeBuffers(
                    0,
                    size.0,
                    size.1,
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    DXGI_SWAP_CHAIN_FLAG(0),
                )?;
            }
            self.size = size;
        } else if !updated {
            return Ok(false);
        }
        let target = unsafe { self.chain.GetBuffer::<ID3D11Texture2D>(0)? };
        self.render.draw(&target)?;
        #[cfg(test)]
        if !self.bright {
            self.bright = captions::count_bright(&self.device, &self.immediate, &target)? > 0;
        }
        unsafe {
            self.chain.Present(0, DXGI_PRESENT(0)).ok()?;
        }
        self.render.report_swap();
        Ok(true)
    }
}

pub(in crate::player) struct ViewportSurface(VideoSurface);

impl ViewportSurface {
    pub(in crate::player) fn mount(
        window: &Window,
        slots: &mut std::collections::BTreeMap<u32, Self>,
        id: u32,
        chain: IDXGISwapChain1,
        bounds: Bounds<DevicePixels>,
    ) -> Result<()> {
        if let Some(slot) = slots.get_mut(&id) {
            if slot.0.swap_chain == chain {
                return slot.0.position(bounds);
            }
            // Reconnect: detach the old device before publishing a new one.
            slots.remove(&id).unwrap().remove(window);
        }
        slots.insert(id, Self(VideoSurface::attach(window, chain, bounds)?));
        Ok(())
    }

    pub(in crate::player) fn remove(self, window: &Window) {
        if let Err(e) = self.0.remove(window) {
            eprintln!("Detach viewport: {e:#}");
        }
    }
}

impl VideoRenderer {
    pub(in crate::player) fn show_primary(&self, visible: bool) -> Result<()> {
        let visible = visible && !self.preview_hidden();
        if let Some(surface) = &self.surface {
            surface.portal.platform_surface()?.set_visible(visible)?;
            if let Some(above) = &surface.above {
                above.platform_surface()?.set_visible(visible)?;
            }
        }
        Ok(())
    }
}
