//! Score only the picture. GPUI receives a full 16:9 BGRA card, even for
//! portrait clips. Everything here runs on the bounded decode workers.
use super::{HEIGHT, STRIDE, WIDTH};

pub(super) const GOOD_FRAME: u32 = 36;

#[derive(Clone, Copy, Default, Debug, Eq, PartialEq)]
pub(super) struct Layout {
    left: usize,
    right: usize,
    top: usize,
}

impl Layout {
    pub(super) fn encode(self) -> [u8; 4] {
        [self.left as u8, self.right as u8, self.top as u8, 0]
    }

    pub(super) fn decode(data: [u8; 4]) -> Option<Self> {
        let [left, right, top, turns] = data.map(usize::from);
        // Older covers with rotation stored pre-transform margins. Rebuild
        // just those entries instead of invalidating the entire cover cache.
        if left >= WIDTH / 2 || right >= WIDTH / 2 || top >= HEIGHT / 2 || turns != 0 {
            return None;
        }
        Some(Self { left, right, top })
    }

    pub(super) fn read(
        mpv: &libmpv2::Mpv,
        rotation: openplayer_backend_mpv::SoftwareRotation,
    ) -> Self {
        use openplayer_backend_mpv::SoftwareRotation::*;
        // The decoder hands us upright pixels. mpv reports margins in its
        // unrotated render surface, so map the sides without resampling.
        const LEFT: &str = "osd-dimensions/ml";
        const RIGHT: &str = "osd-dimensions/mr";
        const TOP: &str = "osd-dimensions/mt";
        const BOTTOM: &str = "osd-dimensions/mb";
        let (left, right, top) = match rotation {
            None => (LEFT, RIGHT, TOP),
            Clockwise => (BOTTOM, TOP, LEFT),
            HalfTurn => (RIGHT, LEFT, BOTTOM),
            CounterClockwise => (TOP, BOTTOM, RIGHT),
        };
        let margin = |key, limit: usize| {
            mpv.get_property::<i64>(key)
                .unwrap_or_default()
                .clamp(0, (limit / 2 - 1) as i64) as usize
        };
        let left = margin(left, WIDTH);
        Self {
            left,
            right: if left > 0 { margin(right, WIDTH) } else { 0 },
            top: if left == 0 { margin(top, HEIGHT) } else { 0 },
        }
    }

    pub(super) fn card(self, pixels: &[u8]) -> Vec<u8> {
        let mut output = pixels
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&p| (u32::from_le_bytes(p) | 0xff00_0000).to_le_bytes())
            .collect::<Vec<_>>()
            .into_flattened();
        tint_edges(&mut output, self.left, self.right);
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
    fn only_covers_with_legacy_rotation_need_rebuilding() {
        let upright = Layout {
            left: 89,
            right: 90,
            top: 0,
        };
        assert_eq!(Layout::decode(upright.encode()), Some(upright));
        for turns in 1..=3 {
            assert!(Layout::decode([0, 0, 0, turns]).is_none());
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
