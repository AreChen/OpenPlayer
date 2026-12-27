//! DComp places this transparent surface between the video and controls.
//! Only libass redraws and resizes present here, never generated video frames.
use super::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_ALPHA_MODE_PREMULTIPLIED;

pub(super) struct SubtitleLayer {
    render: RenderContext,
    mpv: Arc<Mpv>,
    surface: VideoSurface,
    // Only recording needs repeated readback. Never retain a swap-chain buffer.
    recording_staging: Option<ID3D11Texture2D>,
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
            &mut None,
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
    staging: &mut Option<ID3D11Texture2D>,
) -> Result<image::RgbaImage> {
    let mut desc = Default::default();
    unsafe { texture.GetDesc(&mut desc) };
    let mut pixels = Vec::with_capacity(desc.Width as usize * desc.Height as usize);
    read_rows(device, immediate, texture, staging, |row| {
        pixels.extend(row.iter().map(|&[b, g, r, a]| [r, g, b, a]));
    })?;
    image::RgbaImage::from_raw(desc.Width, desc.Height, pixels.into_flattened())
        .context("Invalid subtitle image")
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
            recording_staging: None,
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
        if layer.recording_staging.is_some() && self.recording_captions.strong_count() == 0 {
            layer.recording_staging = None;
        }
        if bounds.size.width.0 <= 0 || bounds.size.height.0 <= 0 {
            return Ok(());
        }
        let resized = layer.surface.resize(&self.immediate, bounds)?;
        if layer.render.updated() || resized {
            let texture = unsafe { layer.surface.swap_chain.GetBuffer::<ID3D11Texture2D>(0)? };
            layer.render.draw(&texture)?;
            if let Some(captions) = self.recording_captions.upgrade() {
                let updated = read_captions(
                    &self.device,
                    &self.immediate,
                    &texture,
                    &mut layer.recording_staging,
                )?;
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

#[cfg(test)]
pub(super) fn inspect_pixels(
    device: &ID3D11Device,
    ctx: &ID3D11DeviceContext,
    source: &ID3D11Texture2D,
    mut inspect: impl FnMut([u8; 4]),
) -> Result<()> {
    read_rows(device, ctx, source, &mut None, |row| {
        row.iter().copied().for_each(&mut inspect);
    })
}

fn read_rows(
    device: &ID3D11Device,
    ctx: &ID3D11DeviceContext,
    source: &ID3D11Texture2D,
    staging: &mut Option<ID3D11Texture2D>,
    mut read: impl FnMut(&[[u8; 4]]),
) -> Result<()> {
    use windows::Win32::Graphics::Direct3D11::*;
    struct Mapped<'a>(&'a ID3D11DeviceContext, &'a ID3D11Texture2D);
    impl Drop for Mapped<'_> {
        fn drop(&mut self) {
            // SAFETY: installed only after a successful Map on this subresource.
            unsafe { self.0.Unmap(self.1, 0) };
        }
    }

    // SAFETY: only read the active pixels of each mapped row, never its padding.
    // The layer and its staging texture live on the same device.
    unsafe {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        source.GetDesc(&mut desc);
        if let Some(previous) = staging.as_ref() {
            let mut cached = D3D11_TEXTURE2D_DESC::default();
            previous.GetDesc(&mut cached);
            if (cached.Width, cached.Height, cached.Format)
                != (desc.Width, desc.Height, desc.Format)
            {
                *staging = None;
            }
        }
        if staging.is_none() {
            device.CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Usage: D3D11_USAGE_STAGING,
                    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as _,
                    BindFlags: 0,
                    MiscFlags: 0,
                    ..desc
                },
                None,
                Some(staging),
            )?;
        }
        let staging = staging.as_ref().context("Missing readback texture")?;
        ctx.CopyResource(staging, source);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        ctx.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
        let _mapping = Mapped(ctx, staging);
        anyhow::ensure!(mapped.RowPitch / 4 >= desc.Width, "Invalid readback pitch");
        for y in 0..desc.Height as usize {
            let row = mapped.pData.byte_add(y * mapped.RowPitch as usize);
            read(std::slice::from_raw_parts(row.cast(), desc.Width as usize));
        }
        Ok(())
    }
}

#[test]
#[ignore = "requires a Windows D3D11 adapter"]
fn subtitle_readback_reuses_staging_and_tracks_resizes() -> Result<()> {
    use windows::Win32::Graphics::Direct3D11::*;
    let (device, ctx) = create_device(None)?;
    let mut staging = None;
    for (width, height) in [(64, 8), (65, 7), (64, 8)] {
        for seed in [1, 73] {
            let bgra: Vec<u8> = (0..width * height * 4).map(|i| (i + seed) as u8).collect();
            let data = D3D11_SUBRESOURCE_DATA {
                pSysMem: bgra.as_ptr().cast(),
                SysMemPitch: width * 4,
                ..Default::default()
            };
            let mut source = None;
            // SAFETY: bgra contains exactly height rows of the specified pitch.
            unsafe {
                device.CreateTexture2D(
                    &D3D11_TEXTURE2D_DESC {
                        Width: width,
                        Height: height,
                        MipLevels: 1,
                        ArraySize: 1,
                        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        SampleDesc: DXGI_SAMPLE_DESC {
                            Count: 1,
                            Quality: 0,
                        },
                        Usage: D3D11_USAGE_DEFAULT,
                        BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                        ..Default::default()
                    },
                    Some(&data),
                    Some(&mut source),
                )?;
            }
            let previous = staging.clone();
            let image = read_captions(&device, &ctx, &source.unwrap(), &mut staging)?;
            assert_eq!(image.dimensions(), (width, height));
            assert_eq!(previous == staging, seed == 73);
            for (rgba, &[b, g, r, a]) in image.pixels().zip(bgra.as_chunks::<4>().0) {
                assert_eq!(rgba.0, [r, g, b, a]);
            }
        }
    }
    Ok(())
}
