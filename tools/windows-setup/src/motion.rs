//! The logo, buttons and copy never need repainting for a particle frame.
//! Keep just the pixels touched by the last pass, including overlapping glows.
use super::{Scale, ribbons::ribbon};
use std::{f32::consts::TAU, sync::OnceLock, time::Instant};

pub const WIDTH: i32 = 292;

pub fn phase() -> f32 {
    // Page transitions must not reset the animation.
    static START: OnceLock<Instant> = OnceLock::new();
    (START.get_or_init(Instant::now).elapsed().as_secs_f64() % 12.) as f32 / 12.
}

#[derive(Default)]
pub struct Particles(Vec<(usize, u32)>);

impl Particles {
    pub fn restore(&mut self, pixels: &mut [u32]) {
        for (index, color) in self.0.drain(..).rev() {
            pixels[index] = color;
        }
    }

    pub fn draw(&mut self, pixels: &mut [u32], scale: Scale, time: f32, rgb: [u32; 3]) {
        self.restore(pixels);
        let stride = scale.px(740) as usize;
        let width = scale.px(WIDTH);
        let height = scale.px(416);
        let dpi = scale.0 as f32 / 96.;
        let mut light = |x: f32, y: f32, radius: f32, power: f32| {
            // Fade well before the folded mark and all four rounded edges.
            let clearance = (84. - x).max((y - 204.).abs() + (x - 98.) * 0.52 - 91.);
            let energy = power * ((clearance - radius) / 12.).clamp(0., 1.);
            if energy < 0.005 {
                return;
            }
            let (x, y, r) = (x * dpi, y * dpi, (radius * dpi).max(1.));
            let inv = 1. / (r * r);
            for j in (y - r).max(0.) as i32..((y + r).ceil() as i32).min(height) {
                let dy = (j as f32 + 0.5 - y).powi(2);
                for i in (x - r).max(0.) as i32..((x + r).ceil() as i32).min(width) {
                    let dist = (i as f32 + 0.5 - x).powi(2) + dy;
                    let t = (1. - dist * inv).max(0.);
                    let intensity = (255. * energy * t * t) as u32;
                    if intensity == 0 {
                        continue;
                    }
                    let index = j as usize * stride + i as usize;
                    let old = pixels[index];
                    if old >> 24 != 255 {
                        continue;
                    }
                    self.0.push((index, old));
                    let add = |shift: u32, amount: u32| {
                        (((old >> shift) & 255) + amount).min(255) << shift
                    };
                    pixels[index] = 0xff000000
                        | add(16, intensity * rgb[0] / 255)
                        | add(8, intensity * rgb[1] / 255)
                        | add(0, intensity * rgb[2] / 255);
                }
            }
        };

        // Stable seeds keep the fine dust in place as its brightness
        // breathes. No random source, frame history or animation asset needed.
        let mut seed = 0xc31ab17_u32;
        let mut unit = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as f32 / 16777216.
        };
        for i in 0..104 {
            let x = 12. + 262. * unit();
            let y = 22. + 370. * unit();
            let radius = 0.9 + unit() * 0.95;
            let angle = TAU * (unit() + time * (i % 3 + 2) as f32);
            let brightness = 0.32 + 0.23 * angle.sin();
            light(x, y, radius, brightness);
            if i % 4 == 0 {
                light(x, y, radius * 2.8, brightness * 0.15);
            }
        }

        for k in 0..10 {
            let rising = k % 2 == 0;
            let [x, y, a, b, c, d, e, f] = ribbon(rising, (k * 7 % 11) as f32 / 11.);
            let direction = if k % 3 == 1 { -1. } else { 1. };
            let cycles = if k % 4 == 0 { 2. } else { 1. };
            let u = (k as f32 * 0.38197 + time * direction * cycles + 0.115).rem_euclid(1.);
            let brightness = (u.min(1. - u) * 8.).min(1.);
            let point = |t: f32| {
                let v = 1. - t;
                let cubic = |a, b, c, d| {
                    v * v * v * a + 3. * v * v * t * b + 3. * v * t * t * c + t * t * t * d
                };
                (cubic(x, a, c, e), cubic(y, b, d, f))
            };
            let t = 0.055 + u * 0.73;
            let (x, y) = point(t);
            let edge = ((408. - y) / 25.).clamp(0., 1.);
            let power = brightness * edge;
            light(x, y, 12., power * 0.12);
            light(x, y, 5., power * 0.33);
            light(x, y, 2.2, power * 1.55);
            for j in 1..=14 {
                let (x, y) = point(t - direction * j as f32 * 0.0023);
                light(x, y, 1.5, power * 0.4 * (1. - j as f32 / 15.));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lights_are_local_reversible_and_independent_of_previous_frames() {
        for dpi in [72, 96, 120, 144, 192] {
            let scale = Scale(dpi);
            let w = scale.px(740) as usize;
            let h = scale.px(416) as usize;
            let mut pixels = vec![0xff251810_u32; w * h];
            let mut dust = Particles::default();
            let rgb = crate::theme::Theme::Install.palette().light;
            dust.draw(&mut pixels, scale, 0., rgb);
            let first = pixels.clone();
            for frame in 1..=48 {
                dust.draw(&mut pixels, scale, frame as f32 / 48., rgb);
                assert!(!dust.0.is_empty());
                assert!(dust.0.len() < pixels.len() / 20);
                for &(i, _) in &dust.0 {
                    let x = i % w;
                    let y = i / w;
                    assert!(x < scale.px(WIDTH) as usize);
                    assert!(
                        !(scale.px(94) as usize..scale.px(180) as usize).contains(&x)
                            || !(scale.px(175) as usize..scale.px(230) as usize).contains(&y)
                    );
                }
                if frame == 12 {
                    assert_ne!(pixels, first);
                }
            }
            dust.draw(&mut pixels, scale, 0., rgb);
            assert!(pixels == first);
            dust.restore(&mut pixels);
            assert!(pixels.iter().all(|p| *p == 0xff251810));
        }
    }
}
