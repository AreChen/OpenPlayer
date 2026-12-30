use image::{RgbaImage, imageops};
use std::{
    ops::Range,
    sync::{Arc, Weak},
};

fn resize(layer: &RgbaImage, (w, h): (u32, u32)) -> Option<RgbaImage> {
    if layer.dimensions() == (w, h) {
        return None;
    }
    // A cleared subtitle surface stays transparent at every resolution.
    // Represent it as zero ink instead of allocating and filtering a frame.
    if layer.as_raw().as_chunks::<4>().0.iter().all(|p| p[3] == 0) {
        return Some(RgbaImage::new(0, 0));
    }
    Some(imageops::resize(
        layer,
        w,
        h,
        imageops::FilterType::Triangle,
    ))
}

pub(super) fn composite(video: &mut RgbaImage, overlay: Option<&RgbaImage>) {
    let resized = overlay.and_then(|layer| resize(layer, video.dimensions()));
    let pixels = resized
        .as_ref()
        .or(overlay)
        .map_or(&[][..], |layer| layer.as_raw());
    blend(video.as_mut(), 0, pixels, true)
}

// The renderer publishes a fresh, immutable Arc for every subtitle redraw.
// A Weak keeps its identity stable without retaining an old source image.
#[derive(Default)]
pub(super) struct RecordingCaptions {
    source: Weak<RgbaImage>,
    size: (u32, u32),
    span: Range<usize>,
    scaled: Option<Vec<u8>>,
}

impl RecordingCaptions {
    pub(super) fn apply(
        &mut self,
        video: &mut [u8],
        size: (u32, u32),
        overlay: &Arc<RgbaImage>,
        opaque: bool,
    ) {
        if self.source.as_ptr() != Arc::as_ptr(overlay) || self.size != size {
            self.source = Arc::downgrade(overlay);
            self.size = size;
            self.scaled = None;
            let resized = resize(overlay, self.size);
            let pixels = resized
                .as_ref()
                .unwrap_or(overlay)
                .as_raw()
                .as_chunks::<4>()
                .0;
            self.span = match pixels.iter().position(|p| p[3] != 0) {
                Some(first) => {
                    let last = pixels.iter().rposition(|p| p[3] != 0).unwrap();
                    first * 4..(last + 1) * 4
                }
                None => 0..0,
            };
            // Native-sized ink stays borrowed. Cache only the non-empty span
            // of a resampled layer instead of holding a second full surface.
            self.scaled = resized.map(|layer| layer.as_raw()[self.span.clone()].to_vec());
        }
        let ink = self
            .scaled
            .as_deref()
            .unwrap_or_else(|| &overlay.as_raw()[self.span.clone()]);
        blend(video, self.span.start, ink, opaque);
    }
}

#[optimize(speed)]
fn blend(video: &mut [u8], offset: usize, ink: &[u8], opaque: bool) {
    if opaque {
        for pixel in video.as_chunks_mut::<4>().0 {
            pixel[3] = 255;
        }
    }
    // DirectComposition uses premultiplied alpha. Skip transparent pixels.
    for (pixel, fg) in video[offset..]
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(ink.as_chunks::<4>().0)
    {
        if fg[3] != 0 {
            for c in 0..3 {
                let bg = (u16::from(pixel[c]) * (255 - u16::from(fg[3])) + 127) / 255;
                pixel[c] = fg[c].saturating_add(bg as u8);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recording_matches_single_frame_on_new_layers_and_resizes() {
        let mut cache = RecordingCaptions::default();
        let layer = Arc::new(RgbaImage::from_fn(13, 7, |x, y| {
            if y == 4 && x > 3 {
                image::Rgba([70, 48, 0, 128])
            } else {
                image::Rgba([0; 4])
            }
        }));
        let clear = Arc::new(RgbaImage::new(13, 7));
        for (overlay, w, h) in [
            (&layer, 13, 7),
            (&layer, 13, 7),
            (&layer, 23, 14),
            (&layer, 23, 14),
            (&clear, 23, 14),
            (&layer, 23, 14),
            (&layer, 13, 7),
        ] {
            let mut video = RgbaImage::from_pixel(w, h, image::Rgba([64, 33, 12, 8]));
            let mut yuv = video.clone();
            let mut expected = video.clone();
            composite(&mut expected, Some(overlay));
            cache.apply(video.as_mut(), (w, h), overlay, true);
            assert_eq!(video, expected);
            assert_eq!(cache.scaled.is_some(), (w, h) != overlay.dimensions());
            assert_eq!(cache.span.is_empty(), Arc::ptr_eq(overlay, &clear));
            cache.apply(yuv.as_mut(), (w, h), overlay, false);
            for (pixel, reference) in yuv.pixels().zip(expected.pixels()) {
                assert_eq!(pixel.0[..3], reference.0[..3]);
                assert_eq!(pixel.0[3], 8);
            }
        }
    }

    #[test]
    #[ignore = "release-mode subtitle blend comparison"]
    fn benchmark_enhanced_captions() {
        use std::{hint::black_box, time::Instant};
        for (w, h) in [(1920, 1080), (3840, 2160)] {
            let overlay = Arc::new(RgbaImage::from_fn(w, h, |x, y| {
                if (h - h / 6..h - h / 12).contains(&y) && (y * w + x) % 7 == 2 {
                    image::Rgba([120, 71, 23, 140])
                } else {
                    image::Rgba([0; 4])
                }
            }));
            let mut video = RgbaImage::from_pixel(w, h, image::Rgba([64, 33, 12, 8]));
            let mut cache = RecordingCaptions::default();
            let mut times = [vec![], vec![]];
            // ABBA order on the same host with an unchanged subtitle surface.
            for i in 0..168 {
                let opaque = matches!(i % 4, 0 | 3);
                let t = Instant::now();
                cache.apply(black_box(video.as_mut()), (w, h), &overlay, opaque);
                black_box(&video);
                if i >= 8 {
                    times[opaque as usize].push(t.elapsed().as_secs_f64() * 1e3);
                }
            }
            for (opaque, mut values) in times.into_iter().enumerate() {
                values.sort_by(f64::total_cmp);
                let n = values.len();
                eprintln!(
                    "enhanced-captions {w}x{h} opaque={opaque} n={n} median={:.3}ms p95={:.3}ms",
                    values[n / 2],
                    values[n * 95 / 100]
                );
            }
        }
    }
}
