//! Score only the picture. GPUI receives a full 16:9 BGRA card, even for
//! portrait clips. Everything here runs on the bounded decode workers.
use super::{HEIGHT, STRIDE, WIDTH};

pub(super) const GOOD_FRAME: u32 = 36;

#[derive(Clone, Copy, Default, Debug, Eq, PartialEq)]
pub(super) struct Layout {
    left: usize,
    right: usize,
    top: usize,
    rotate: i64,
}

impl Layout {
    pub(super) fn encode(self) -> [u8; 4] {
        [
            self.left as u8,
            self.right as u8,
            self.top as u8,
            (self.rotate / 90) as u8,
        ]
    }

    pub(super) fn decode(data: [u8; 4]) -> Option<Self> {
        let [left, right, top, turns] = data.map(usize::from);
        if left >= WIDTH / 2 || right >= WIDTH / 2 || top >= HEIGHT / 2 || turns > 3 {
            return None;
        }
        Some(Self {
            left,
            right,
            top,
            rotate: turns as i64 * 90,
        })
    }

    pub(super) fn read(mpv: &libmpv2::Mpv) -> Self {
        let value = |key: &str| mpv.get_property::<i64>(key).unwrap_or_default();
        let margin = |key| value(key).clamp(0, (WIDTH / 2 - 1) as i64) as usize;
        let left = margin("osd-dimensions/ml");
        Self {
            left,
            right: if left > 0 {
                margin("osd-dimensions/mr")
            } else {
                0
            },
            top: if left == 0 {
                value("osd-dimensions/mt").clamp(0, (HEIGHT / 2 - 1) as i64) as usize
            } else {
                0
            },
            // Only rotate when the video filter chain left a transform for
            // the output. The software render API returns unrotated pixels.
            rotate: value("video-out-params/rotate").rem_euclid(360),
        }
    }

    pub(super) fn card(self, pixels: &[u8]) -> Vec<u8> {
        let mut output;
        let (mut left, mut right) = (self.left, self.right);
        // Fix BGR0's undefined alpha as the pixels move into the GPUI card.
        let opaque = |&p: &[u8; 4]| (u32::from_le_bytes(p) | 0xff00_0000).to_le_bytes();
        let src = pixels.as_chunks::<4>().0;
        if matches!(self.rotate, 90 | 270) {
            // Rotate only the active rectangle and fit it once into the card.
            let w = WIDTH - left - right;
            let h = HEIGHT - self.top * 2;
            let dw = (HEIGHT * h / w).clamp(1, WIDTH);
            let dh = (WIDTH * w / h).clamp(1, HEIGHT);
            left = (WIDTH - dw) / 2;
            right = WIDTH - left - dw;
            let mut dst = vec![[0, 0, 0, 255]; HEIGHT * WIDTH];
            // All output rows sample the same sequence of source rows.
            let mut offsets = [0; WIDTH];
            for (x, offset) in offsets[..dw].iter_mut().enumerate() {
                let v = (2 * x + 1) * h / (2 * dw);
                let sy = if self.rotate == 90 { h - 1 - v } else { v };
                *offset = (sy + self.top) * WIDTH + self.left;
            }
            for y in 0..dh {
                let u = (2 * y + 1) * w / (2 * dh);
                let sx = if self.rotate == 90 { u } else { w - 1 - u };
                let start = (y + (HEIGHT - dh) / 2) * WIDTH + left;
                for (pixel, offset) in dst[start..start + dw].iter_mut().zip(&offsets) {
                    *pixel = opaque(&src[offset + sx]);
                }
            }
            output = dst.into_flattened();
        } else if self.rotate == 180 {
            output = src
                .iter()
                .rev()
                .map(opaque)
                .collect::<Vec<_>>()
                .into_flattened();
            std::mem::swap(&mut left, &mut right);
        } else {
            output = src.iter().map(opaque).collect::<Vec<_>>().into_flattened();
        }
        tint_edges(&mut output, left, right);
        output
    }
}

// Sample a small fixed grid, ignoring borders and isolated title/logo pixels.
// Percentiles keep a few highlights from turning a fade into a good cover.
pub(super) fn detail(pixels: &[u8], layout: Layout) -> u32 {
    let mut levels = [0u16; 64];
    for m in 0..20 {
        let y = layout.top + (2 * m + 1) * (HEIGHT - 2 * layout.top) / 40;
        for n in 0..24 {
            let x = layout.left + (2 * n + 1) * (WIDTH - layout.left - layout.right) / 48;
            let pos = y * STRIDE + x * 4;
            let [b, g, r] = [pixels[pos], pixels[pos + 1], pixels[pos + 2]].map(usize::from);
            levels[(b + 5 * g + 2 * r) >> 5] += 1;
        }
    }
    let percentile = |rank: u16| {
        let mut total = 0;
        for (i, &count) in levels.iter().enumerate() {
            total += count;
            if total >= rank {
                return i as u32 * 4;
            }
        }
        252
    };
    let high = percentile(451);
    (high - percentile(29)) + high.min(24) / 3
}

fn tint_edges(pixels: &mut [u8], left_margin: usize, right_margin: usize) {
    // Only soften large pillarboxes. Leave normal landscape frames intact.
    if left_margin.min(right_margin) < (WIDTH - HEIGHT) / 2 {
        return;
    }
    let rows = pixels.as_chunks_mut::<STRIDE>().0;
    // Nine rows of averaged colour down each edge produce a soft vertical
    // gradient without blurring a second, enlarged copy of the whole frame.
    const STEP: usize = HEIGHT / 8;
    let mut tint = [[[0u32; 3]; 2]; 9];
    for (i, pair) in tint.iter_mut().enumerate() {
        let y = i * STEP;
        let band = &rows[y.saturating_sub(STEP)..(y + STEP).min(HEIGHT)];
        for (edge, color) in pair.iter_mut().enumerate() {
            for row in band.iter().step_by(2) {
                for n in 0..8 {
                    let side = [left_margin, right_margin][edge];
                    let offset = side + n * (WIDTH / 2 - side) / 8;
                    let x = if edge == 0 {
                        offset
                    } else {
                        WIDTH - 1 - offset
                    };
                    for c in 0..3 {
                        color[c] += u32::from(row[x * 4 + c]);
                    }
                }
            }
            for channel in color {
                *channel = 6 + *channel / (band.len() as u32 * 12);
            }
        }
    }
    for (y, row) in rows.iter_mut().enumerate() {
        let i = y / STEP;
        let f = (y % STEP) as u32;
        let (left, rest) = row.split_at_mut(left_margin * 4);
        let right = &mut rest[(WIDTH - left_margin - right_margin) * 4..];
        for (edge, strip) in [left, right].into_iter().enumerate() {
            let mut pixel = [255; 4];
            for (c, channel) in pixel[..3].iter_mut().enumerate() {
                *channel = ((tint[i][edge][c] * (STEP as u32 - f) + tint[i + 1][edge][c] * f)
                    / STEP as u32) as u8;
            }
            strip[..4].copy_from_slice(&pixel);
            let mut filled = 4;
            while filled < strip.len() {
                strip.copy_within(..filled.min(strip.len() - filled), filled);
                filled *= 2;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fades_and_flat_cards_do_not_win_on_brightness_or_black_bars() {
        for gray in [0, 18, 140, 255] {
            let mut pixels = vec![0; HEIGHT * STRIDE];
            for row in pixels.as_chunks_mut::<STRIDE>().0 {
                row[88 * 4..168 * 4].fill(gray);
            }
            let layout = Layout {
                left: 88,
                right: 88,
                ..Default::default()
            };
            assert!(detail(&pixels, layout) < GOOD_FRAME);
            for row in pixels.as_chunks_mut::<STRIDE>().0 {
                row[88 * 4..128 * 4].fill(255);
                row[128 * 4..168 * 4].fill(0);
            }
            assert!(detail(&pixels, layout) >= GOOD_FRAME);
        }
    }

    #[test]
    fn rotation_metadata_fits_without_cropping_and_survives_round_trip() {
        let mut pixels = vec![0; HEIGHT * STRIDE];
        for row in pixels.as_chunks_mut::<STRIDE>().0 {
            row[..STRIDE / 2].fill(200);
            row[STRIDE / 2..].fill(64);
        }
        for rotate in [90, 180, 270] {
            let layout = Layout {
                rotate,
                ..Default::default()
            };
            assert_eq!(Layout::decode(layout.encode()), Some(layout));
            let upright = layout.card(&pixels);
            assert!(upright.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
            assert_eq!(upright[WIDTH * 2], if rotate == 270 { 64 } else { 200 });
            assert_eq!(
                upright[(HEIGHT - 1) * STRIDE + WIDTH * 2],
                if rotate == 90 { 64 } else { 200 }
            );
        }
        assert!(Layout::decode([255, 0, 0, 0]).is_none());
    }

    #[test]
    fn portrait_backdrop_is_dimmed_without_modifying_content() {
        let pixels = Layout {
            left: 88,
            right: 88,
            ..Layout::default()
        }
        .card(&[90, 60, 30, 0].repeat(WIDTH * HEIGHT));
        for row in pixels.as_chunks::<STRIDE>().0 {
            assert_eq!(&row[..4], &[36, 26, 16, 255]);
            assert_eq!(&row[STRIDE - 4..], &row[..4]);
            for px in row[88 * 4..168 * 4].as_chunks::<4>().0 {
                assert_eq!(px, &[90, 60, 30, 255]);
            }
        }
    }
}
