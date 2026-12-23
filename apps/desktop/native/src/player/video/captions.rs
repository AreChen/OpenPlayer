//! DComp places this transparent surface between the video and controls.
//! Only libass redraws and resizes present here, never generated video frames.
use super::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_ALPHA_MODE_PREMULTIPLIED;

pub(super) struct SubtitleLayer {
    render: RenderContext,
    mpv: Arc<Mpv>,
    surface: VideoSurface,
    #[cfg(test)]
    pub(super) ink: Option<usize>,
}

impl VideoRenderer {
    pub(in crate::player) fn subtitle_target(&self) -> Option<&Arc<Mpv>> {
        self.subtitles.as_ref().map(|layer| &layer.mpv)
    }

    /// Render the independent subtitle plane on demand, without GPUI chrome.
    pub(in crate::player) fn caption_image(&self) -> Result<Option<image::RgbaImage>> {
        let Some(layer) = &self.subtitles else {
            return Ok(None);
        };
        let texture = unsafe { layer.surface.swap_chain.GetBuffer::<ID3D11Texture2D>(0)? };
        layer.render.draw(&texture)?;
        Ok(Some(read_captions(
            &self.device,
            &self.immediate,
            &texture,
        )?))
    }

    pub(in crate::player) fn record_captions(
        &mut self,
    ) -> Result<crate::player::capture::Captions> {
        let layer = Arc::new(std::sync::Mutex::new(self.caption_image()?.map(Arc::new)));
        self.recording_captions = Arc::downgrade(&layer);
        Ok(layer)
    }
}

fn read_captions(
    device: &ID3D11Device,
    immediate: &ID3D11DeviceContext,
    texture: &ID3D11Texture2D,
) -> Result<image::RgbaImage> {
    let mut desc = Default::default();
    unsafe { texture.GetDesc(&mut desc) };
    let mut pixels = Vec::with_capacity(desc.Width as usize * desc.Height as usize * 4);
    inspect_pixels(device, immediate, texture, |[b, g, r, a]| {
        pixels.extend([r, g, b, a])
    })?;
    image::RgbaImage::from_raw(desc.Width, desc.Height, pixels).context("Invalid subtitle image")
}

impl VideoRenderer {
    pub(in crate::player) fn attach_subtitles(&mut self, window: &Window) -> Result<Receiver<()>> {
        let video = self.surface.as_mut().context("Missing video surface")?;
        let (render, mpv, updates) = RenderContext::subtitle_layer(&self.device)?;
        let surface = VideoSurface::new(window, &self.device, DXGI_ALPHA_MODE_PREMULTIPLIED)?;
        let order = window
            .enable_window_composition()
            .and_then(|c| c.place_below(video.portal.id(), surface.portal.id()));
        if let Err(error) = order {
            let _ = surface.remove(window);
            return Err(error);
        }
        video.above = Some(surface.portal.clone());
        self.subtitles = Some(SubtitleLayer {
            render,
            mpv,
            surface,
            #[cfg(test)]
            ink: None,
        });
        Ok(updates)
    }

    pub(in crate::player) fn remove_subtitles(&mut self, window: &Window) -> Result<()> {
        if let Some(layer) = self.subtitles.take() {
            if let Some(captions) = self.recording_captions.upgrade()
                && let Ok(mut image) = captions.lock()
            {
                *image = None;
            }
            if let Some(video) = &mut self.surface {
                video.above = None;
            }
            layer.surface.remove(window)?;
        }
        Ok(())
    }

    pub(in crate::player) fn draw_subtitles(&mut self, window: &Window) -> Result<()> {
        let bounds = self.output_bounds(window);
        let Some(layer) = &mut self.subtitles else {
            return Ok(());
        };
        if bounds.size.width.0 <= 0 || bounds.size.height.0 <= 0 {
            return Ok(());
        }
        let resized = layer.surface.resize(&self.immediate, bounds)?;
        if layer.render.updated() || resized {
            let texture = unsafe { layer.surface.swap_chain.GetBuffer::<ID3D11Texture2D>(0)? };
            layer.render.draw(&texture)?;
            if let Some(captions) = self.recording_captions.upgrade() {
                let updated = read_captions(&self.device, &self.immediate, &texture)?;
                if let Ok(mut image) = captions.lock() {
                    *image = Some(Arc::new(updated));
                }
            }
            #[cfg(test)]
            if std::env::var_os("OPENPLAYER_TEST_SUBTITLE_LAYER").is_some() {
                layer.ink = Some(count_bright(&self.device, &self.immediate, &texture)?);
            }
            unsafe {
                layer.surface.swap_chain.Present(0, DXGI_PRESENT(0)).ok()?;
            }
            layer.render.report_swap();
        }
        Ok(())
    }
}

// Test-only brightness probe.
#[cfg(test)]
pub(super) fn count_bright(
    device: &ID3D11Device,
    ctx: &ID3D11DeviceContext,
    source: &ID3D11Texture2D,
) -> Result<usize> {
    let mut bright = 0;
    inspect_pixels(device, ctx, source, |pixel| {
        bright += usize::from(pixel[1] > 170)
    })?;
    Ok(bright)
}

pub(super) fn inspect_pixels(
    device: &ID3D11Device,
    ctx: &ID3D11DeviceContext,
    source: &ID3D11Texture2D,
    mut inspect: impl FnMut([u8; 4]),
) -> Result<()> {
    use windows::Win32::Graphics::Direct3D11::*;
    // SAFETY: both textures use the same device and format. The CPU read is
    // limited to the mapped texture's row pitch and ends before Unmap.
    unsafe {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        source.GetDesc(&mut desc);
        let mut staging = None;
        device.CreateTexture2D(
            &D3D11_TEXTURE2D_DESC {
                Usage: D3D11_USAGE_STAGING,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as _,
                BindFlags: 0,
                MiscFlags: 0,
                ..desc
            },
            None,
            Some(&mut staging),
        )?;
        let staging = staging.unwrap();
        ctx.CopyResource(&staging, source);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
        let stride = mapped.RowPitch as usize;
        let data =
            std::slice::from_raw_parts(mapped.pData.cast::<u8>(), stride * desc.Height as usize);
        for row in data.chunks_exact(stride) {
            for pixel in row[..desc.Width as usize * 4].as_chunks::<4>().0 {
                inspect(*pixel);
            }
        }
        ctx.Unmap(&staging, 0);
        Ok(())
    }
}
