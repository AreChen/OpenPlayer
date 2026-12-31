//! The installer repaints on input or a progress change. All coordinates are
//! 96 DPI units. Each draw uses a memory bitmap so background and labels arrive
//! together even under Remote Desktop.
use super::*;
use windows_sys::Win32::Graphics::Gdi::*;

pub const TEXT: u32 = 0xfaf9f6;
pub const MUTED: u32 = 0xbbb6b0;

pub struct Canvas {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    data: *mut u32,
    width: i32,
    height: i32,
    scale: Scale,
    font: *const u16,
    particles: motion::Particles,
    palette: &'static theme::Palette,
}

impl Canvas {
    pub fn new(page: &Page, area: RECT) -> Option<Self> {
        let scale = page.scale;
        let font = match page.text(5) {
            "2052" => w!("Microsoft YaHei UI"),
            "1028" => w!("Microsoft JhengHei UI"),
            "1041" => w!("Yu Gothic UI"),
            "1042" => w!("Malgun Gothic"),
            _ => w!("Segoe UI"),
        };
        let width = area.right - area.left;
        let height = area.bottom - area.top;
        if width < 1 || height < 1 {
            return None;
        }
        let info = |width, height: i32| BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = null_mut();
        // SAFETY: top-down 32-bit DIB, no row padding, always deselected on drop.
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return None;
            }
            let bmp = CreateDIBSection(
                dc,
                &info(width, height),
                DIB_RGB_COLORS,
                &mut pixels,
                null_mut(),
                0,
            );
            if bmp.is_null() {
                DeleteDC(dc);
                return None;
            }
            let old = SelectObject(dc, bmp);
            SetStretchBltMode(dc, HALFTONE);
            SetBrushOrgEx(dc, 0, 0, null_mut());
            StretchDIBits(
                dc,
                -area.left,
                -area.top,
                scale.px(740),
                scale.px(416),
                0,
                0,
                1480,
                832,
                page.art.as_ptr().cast(),
                &info(1480, 832),
                DIB_RGB_COLORS,
                SRCCOPY,
            );
            SetBkMode(dc, TRANSPARENT as i32);
            Some(Self {
                dc,
                bmp,
                old,
                data: pixels.cast(),
                width,
                height,
                scale,
                font,
                particles: motion::Particles::default(),
                palette: page.palette,
            })
        }
    }

    pub fn present(&self, dest: HDC) {
        unsafe {
            BitBlt(dest, 0, 0, self.width, self.height, self.dc, 0, 0, SRCCOPY);
        }
    }

    fn pixels(&mut self) -> &mut [u32] {
        // SAFETY: the DIB is top down with one u32 per pixel. Complete all
        // pending GDI writes on this thread before accessing the backing store.
        unsafe {
            GdiFlush();
            std::slice::from_raw_parts_mut(self.data, self.width as usize * self.height as usize)
        }
    }

    pub fn round_window(&mut self) {
        let (width, height) = (self.width as usize, self.height as usize);
        let radius = self.scale.px(CORNER_RADIUS) as usize;
        round_pixels(self.pixels(), width, height, radius);
    }

    // Native GDI buttons do not preserve the alpha byte. All their rectangles
    // are inside the fully opaque part of the card. Refresh only that subimage.
    pub fn update_button(&mut self, at: RECT, button: &mut Canvas) {
        let (w, h) = (button.width, button.height);
        if at.left < 0 || at.top < 0 || at.left + w > self.width || at.top + h > self.height {
            return;
        }
        let stride = self.width as usize;
        let pixels = self.pixels();
        for (row, src) in button.pixels().chunks_exact(w as usize).enumerate() {
            let start = (at.top as usize + row) * stride + at.left as usize;
            for (dst, pixel) in pixels[start..start + src.len()].iter_mut().zip(src) {
                *dst = *pixel | 0xff000000;
            }
        }
    }

    pub fn composite(&self, window: HWND) -> bool {
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let size = SIZE {
            cx: self.width,
            cy: self.height,
        };
        // Leave the current screen position alone, including while dragging.
        unsafe {
            UpdateLayeredWindow(
                window,
                null_mut(),
                null(),
                &size,
                self.dc,
                &POINT::default(),
                0,
                &blend,
                ULW_ALPHA,
            ) != 0
        }
    }

    pub fn particles(&mut self, time: Option<f32>) {
        let scale = self.scale;
        let mut particles = std::mem::take(&mut self.particles);
        if let Some(time) = time {
            let light = self.palette.light;
            particles.draw(self.pixels(), scale, time, light);
        } else {
            particles.restore(self.pixels());
        }
        self.particles = particles;
    }

    pub fn present_particles(&self, window: HWND) -> bool {
        let dirty = self.scale.rect([0, 0, motion::WIDTH, 416]);
        let size = SIZE {
            cx: self.width,
            cy: self.height,
        };
        let source = POINT::default();
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let update = UPDATELAYEREDWINDOWINFO {
            cbSize: size_of::<UPDATELAYEREDWINDOWINFO>() as u32,
            psize: &size,
            hdcSrc: self.dc,
            pptSrc: &source,
            pblend: &blend,
            dwFlags: ULW_ALPHA | ULW_EX_NORESIZE,
            prcDirty: &dirty,
            ..Default::default()
        };
        // SAFETY: all descriptors and the retained DIB outlive this synchronous call.
        unsafe { UpdateLayeredWindowIndirect(window, &update) != 0 }
    }

    // Draw a rounded box with a one-device-pixel antialiased edge. No separate
    // themed bitmap per button, language or scale factor.
    pub fn fill(&mut self, rect: Area, radius: i32, top: u32, bottom: u32) {
        let area = self.scale.rect(rect);
        let r = self
            .scale
            .px(radius)
            .min((area.right - area.left) / 2)
            .min((area.bottom - area.top) / 2);
        if r < 0 {
            return;
        }
        let (width, height) = (self.width, self.height);
        let pixels = self.pixels();
        let blend = |a: u32, b: u32, t: u32| {
            let mix = |mask: u32| (((a & mask) * (256 - t) + (b & mask) * t) >> 8) & mask;
            mix(0xff00ff) | mix(0x00ff00)
        };
        for y in area.top.max(0)..area.bottom.min(height) {
            let color = blend(
                top,
                bottom,
                ((y - area.top) * 256 / (area.bottom - area.top)) as u32,
            );
            let v = (r - (y - area.top).min(area.bottom - 1 - y)).max(0) as f32 - 0.5;
            for x in area.left.max(0)..area.right.min(width) {
                let h = (r - (x - area.left).min(area.right - 1 - x)).max(0) as f32 - 0.5;
                let pixel = &mut pixels[(y * width + x) as usize];
                *pixel = if h > 0. && v > 0. {
                    let alpha = (r as f32 + 0.5 - (h * h + v * v).sqrt()).clamp(0., 1.);
                    blend(*pixel, color, (alpha * 256.) as u32)
                } else {
                    color
                };
            }
        }
    }

    pub fn solid(&mut self, rect: Area, radius: i32, color: u32) {
        self.fill(rect, radius, color, color);
    }

    pub fn label(&self, text: &str, rect: Area, size: i32, color: u32, flags: u32) {
        let mut area = self.scale.rect(rect);
        let text = wide(text);
        let bold = flags & BOLD != 0;
        let flags = flags & !BOLD;
        let single = flags & DT_WORDBREAK == 0;
        let mut chosen = size;
        loop {
            // SAFETY: the buffer includes space for ellipsis processing,
            // DT_MODIFYSTRING is never used. No font is kept selected.
            unsafe {
                let font = CreateFontW(
                    -self.scale.px(chosen),
                    0,
                    0,
                    0,
                    if bold { 600 } else { 400 },
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET.into(),
                    0,
                    0,
                    CLEARTYPE_QUALITY.into(),
                    0,
                    self.font,
                );
                let old = SelectObject(self.dc, font);
                let mut measured = area;
                DrawTextW(
                    self.dc,
                    text.as_ptr(),
                    -1,
                    &mut measured,
                    DT_NOPREFIX | DT_CALCRECT | if single { DT_SINGLELINE } else { DT_WORDBREAK },
                );
                let fits = measured.right <= area.right && measured.bottom <= area.bottom;
                let draw =
                    fits || flags & DT_PATH_ELLIPSIS != 0 || chosen <= size * 4 / 5 || chosen <= 11;
                if draw {
                    if !single && measured.bottom < area.bottom {
                        area.top += (area.bottom - measured.bottom) / 2;
                    }
                    SetTextColor(self.dc, color.swap_bytes() >> 8);
                    let mode = if single {
                        DT_VCENTER | DT_SINGLELINE
                    } else {
                        0
                    };
                    DrawTextW(
                        self.dc,
                        text.as_ptr(),
                        -1,
                        &mut area,
                        DT_NOPREFIX | mode | flags,
                    );
                }
                SelectObject(self.dc, old);
                if !font.is_null() {
                    DeleteObject(font);
                }
                if draw {
                    break;
                }
                chosen -= 1;
            }
        }
    }

    pub fn toggle(&mut self, x: i32, y: i32, active: bool, enabled: bool) {
        let (bar, knob) = match (enabled, active) {
            (false, _) => (0x343433, 0x787471),
            (_, true) => (self.palette.accent, self.palette.ink),
            (_, false) => (0x414141, 0xc3c1be),
        };
        self.solid([x, y, 35, 20], 10, bar);
        self.solid([x + if active { 18 } else { 3 }, y + 3, 14, 14], 7, knob);
    }
}
pub const BOLD: u32 = 1 << 31;

// A window region has only one bit of coverage. Compute fractional coverage
// once per corner pixel and mirror it without mirroring the background art.
fn round_pixels(pixels: &mut [u32], width: usize, height: usize, radius: usize) {
    let r = radius.min(width / 2).min(height / 2);
    for p in pixels.iter_mut() {
        *p |= 0xff000000;
    }
    for y in 0..r {
        for x in 0..r {
            let (dx, dy) = (r - x, r - y);
            if dx * dx + dy * dy <= r * r {
                break;
            }
            // Only the one-pixel contour needs subpixel integration. At
            // eight vertical midpoints, integrate the exact horizontal span.
            let a = if (dx - 1).pow(2) + (dy - 1).pow(2) >= r * r {
                0
            } else {
                let mut area = 0.;
                for i in 0..8 {
                    let v = dy as f32 - (i as f32 + 0.5) / 8.;
                    area += (((r * r) as f32 - v * v).sqrt() - (dx - 1) as f32).clamp(0., 1.);
                }
                (area * (255. / 8.)).round() as u32
            };
            for row in [y, height - 1 - y] {
                for col in [x, width - 1 - x] {
                    let p = &mut pixels[row * width + col];
                    let channel = |shift: u32| (((*p >> shift) & 255) * a + 127) / 255;
                    *p = (a << 24) | (channel(16) << 16) | (channel(8) << 8) | channel(0);
                }
            }
        }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bmp);
            DeleteDC(self.dc);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corners_are_symmetric_premultiplied_and_scale_with_the_window() {
        for dpi in [72, 96, 120, 144, 192] {
            let scale = Scale(dpi);
            let r = scale.px(CORNER_RADIUS) as usize;
            let (w, h) = (2 * r + 9, 2 * r + 3);
            let mut p = vec![0x00ff8000; w * h];
            round_pixels(&mut p, w, h, r);
            assert_eq!(p[0], 0);
            assert_eq!(p[r], 0xffff8000);
            assert_eq!(p[r * w], 0xffff8000);
            let mut mixed = 0;
            for y in 0..r {
                for x in 0..r {
                    let v = p[y * w + x];
                    assert_eq!(v, p[y * w + w - 1 - x]);
                    assert_eq!(v, p[(h - 1 - y) * w + x]);
                    assert_eq!(v, p[(h - y) * w - 1 - x]);
                    let a = v >> 24;
                    assert_eq!((v >> 16) & 255, a);
                    assert_eq!((v >> 8) & 255, (128 * a + 127) / 255);
                    mixed += usize::from((1..255).contains(&a));
                }
            }
            assert!(mixed >= r);
        }
    }
}
