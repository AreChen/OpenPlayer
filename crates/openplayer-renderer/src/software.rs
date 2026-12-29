use super::*;
use anyhow::ensure;

pub struct SoftwareRenderer {
    render: RenderContext,
    pixels: Vec<AlignedRowBlock>,
    dimensions: (u32, u32),
}

#[repr(C, align(64))]
#[derive(Clone)]
struct AlignedRowBlock([u8; 64]);

impl SoftwareRenderer {
    pub fn new(mpv: Arc<Mpv>) -> Result<(Self, Receiver<()>)> {
        let mut params = [
            sys::mpv_render_param {
                type_: sys::mpv_render_param_type_MPV_RENDER_PARAM_API_TYPE,
                data: c"sw".as_ptr().cast_mut().cast(),
            },
            param_end(),
        ];
        let (render, updates) = RenderContext::create(mpv, &mut params)?;
        Ok((
            Self {
                render,
                pixels: Vec::new(),
                dimensions: (0, 0),
            },
            updates,
        ))
    }

    pub fn draw(&mut self, width: u32, height: u32) -> Result<Option<Vec<u8>>> {
        self.draw_with(width, height, packed_bgra)
    }

    /// Pack directly into the worker's reusable output surface, without
    /// allocating a temporary frame or copying it into a second buffer.
    #[cfg(target_os = "linux")]
    pub fn draw_into(&mut self, width: u32, height: u32, output: &mut [u8]) -> Result<bool> {
        let len = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
            .context("invalid video surface")?;
        ensure!(len <= output.len(), "video surface too small");
        let frame = self.draw_with(width, height, |source, stride, row| {
            for (src, dst) in source
                .chunks_exact(stride)
                .zip(output[..len].chunks_exact_mut(row))
            {
                for (pixel, target) in src[..row]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(dst.as_chunks_mut::<4>().0)
                {
                    *target = (u32::from_le_bytes(*pixel) | 0xff00_0000).to_le_bytes();
                }
            }
        })?;
        Ok(frame.is_some())
    }

    fn draw_with<T>(
        &mut self,
        width: u32,
        height: u32,
        pack: impl FnOnce(&[u8], usize, usize) -> T,
    ) -> Result<Option<T>> {
        let updated = self.render.updated();
        if width == 0 || height == 0 {
            if updated {
                self.render.skip_frame()?;
            }
            self.dimensions = (0, 0);
            return Ok(None);
        }
        if self.dimensions == (width, height) && !updated {
            return Ok(None);
        }

        let row = width as usize * 4;
        let mut stride = row.next_multiple_of(64);
        let bytes = stride
            .checked_mul(height as usize)
            .context("video viewport is too large")?;
        ensure!(bytes <= 512 * 1024 * 1024, "video surface exceeds 512 MiB");
        self.pixels.resize(bytes / 64, AlignedRowBlock([0; 64]));
        let mut size = [width as i32, height as i32];
        let mut wait = 0_i32;
        let mut params = [
            render_param(
                sys::mpv_render_param_type_MPV_RENDER_PARAM_SW_SIZE,
                &mut size,
            ),
            sys::mpv_render_param {
                type_: sys::mpv_render_param_type_MPV_RENDER_PARAM_SW_FORMAT,
                data: c"bgr0".as_ptr().cast_mut().cast(),
            },
            render_param(
                sys::mpv_render_param_type_MPV_RENDER_PARAM_SW_STRIDE,
                &mut stride,
            ),
            sys::mpv_render_param {
                type_: sys::mpv_render_param_type_MPV_RENDER_PARAM_SW_POINTER,
                data: self.pixels.as_mut_ptr().cast(),
            },
            render_param(
                sys::mpv_render_param_type_MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME,
                &mut wait,
            ),
            param_end(),
        ];
        // libmpv writes synchronously into aligned rows. GPUI expects packed BGRA.
        mpv_result(unsafe {
            sys::mpv_render_context_render(self.render.raw.as_ptr(), params.as_mut_ptr())
        })?;
        let source =
            unsafe { std::slice::from_raw_parts(self.pixels.as_ptr().cast::<u8>(), bytes) };
        let bgra = pack(source, stride, row);
        self.dimensions = (width, height);
        Ok(Some(bgra))
    }

    pub fn report_swap(&self) {
        self.render.report_swap();
    }
}

// Strip row padding and replace BGR0's unspecified alpha in one pass. The
// byte conversion works on unaligned input and independent of host byte order.
fn packed_bgra(source: &[u8], stride: usize, row: usize) -> Vec<u8> {
    let mut bgra = Vec::with_capacity(source.len() / stride * (row / 4));
    for line in source.chunks_exact(stride) {
        let pixels = line[..row].as_chunks::<4>().0;
        bgra.extend(
            pixels
                .iter()
                .map(|&p| (u32::from_le_bytes(p) | 0xff00_0000).to_le_bytes()),
        );
    }
    bgra.into_flattened()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn software_frame_ignores_padding_and_keeps_bgr_channels() {
        let bytes = (0..32).collect::<Vec<u8>>();
        assert_eq!(
            packed_bgra(&bytes, 16, 8),
            [0, 1, 2, 255, 4, 5, 6, 255, 16, 17, 18, 255, 20, 21, 22, 255]
        );
        assert_eq!(packed_bgra(&bytes, 4, 4).len(), bytes.len());
    }
}
