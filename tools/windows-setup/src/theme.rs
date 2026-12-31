//! One background for all three operations. The fourth byte records how
//! much tint belongs to the background after compositing the original logo.
use std::borrow::Cow;

const ART: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/setup.bgra"));

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Theme {
    Install,
    Update,
    Remove,
}

pub struct Palette {
    pub accent: u32,
    pub ink: u32,
    pub panel: u32,
    pub hover: u32,
    pub edge: u32,
    pub primary: (u32, u32),
    pub hot: (u32, u32),
    pub pressed: (u32, u32),
    pub light: [u32; 3],
}

impl Theme {
    pub fn for_operation(kind: &str) -> Self {
        match kind {
            "update" | "reinstall" | "downgrade" => Self::Update,
            "uninstall" => Self::Remove,
            _ => Self::Install,
        }
    }

    pub fn palette(self) -> &'static Palette {
        match self {
            Self::Install => &Palette {
                accent: 0xf0bd65,
                ink: 0x28190c,
                panel: 0x242221,
                hover: 0x332e28,
                edge: 0x86541f,
                primary: (0xf8cd85, 0xefb65b),
                hot: (0xffda95, 0xffc36a),
                pressed: (0xe4aa4b, 0xd39340),
                light: [255, 192, 102],
            },
            Self::Update => &Palette {
                accent: 0x84cbff,
                ink: 0x092039,
                panel: 0x1c2632,
                hover: 0x273648,
                edge: 0x245a89,
                primary: (0xa6deff, 0x71bcff),
                hot: (0xc4eaff, 0x8acfff),
                pressed: (0x70b9ec, 0x5a9fe6),
                light: [110, 204, 255],
            },
            Self::Remove => &Palette {
                accent: 0xffab9a,
                ink: 0x331313,
                panel: 0x2c2023,
                hover: 0x3e2a2c,
                edge: 0x8c3936,
                primary: (0xffb9ac, 0xfa897c),
                hot: (0xffc9bf, 0xff9f90),
                pressed: (0xf78f82, 0xe46e67),
                light: [255, 135, 121],
            },
        }
    }

    // BI_RGB ignores the high byte. Tint once per page before any DPI
    // resampling, never on hover, progress updates or animation ticks.
    pub fn background(self) -> Cow<'static, [u8]> {
        if self == Self::Install {
            return Cow::Borrowed(ART);
        }
        let mut bg = ART.to_vec();
        for [b, g, r, tint] in bg.as_chunks_mut::<4>().0 {
            let t = *tint;
            match self {
                Self::Update => {
                    *r = r.saturating_sub(t);
                    *g = g.saturating_add(t / 6);
                    *b = b.saturating_add(t);
                }
                Self::Remove => {
                    *r = r.saturating_add(t / 12);
                    *g = g.saturating_sub(t / 4);
                    *b = b.saturating_add(t / 4);
                }
                Self::Install => unreachable!(),
            }
        }
        Cow::Owned(bg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn operation_colors_preserve_the_gold_mark() {
        let installed = Theme::Install.background();
        assert!(matches!(installed, Cow::Borrowed(_)));
        for (name, theme) in [
            ("setup", Theme::Install),
            ("update", Theme::Update),
            ("reinstall", Theme::Update),
            ("downgrade", Theme::Update),
            ("uninstall", Theme::Remove),
        ] {
            assert_eq!(Theme::for_operation(name), theme);
        }
        for theme in [Theme::Update, Theme::Remove] {
            let themed = theme.background();
            let mut gold = 0;
            let mut changed = 0;
            for (src, dst) in installed
                .as_chunks::<4>()
                .0
                .iter()
                .zip(themed.as_chunks::<4>().0)
            {
                if src[3] == 0 && src[2] > 180 && src[2] > src[0].saturating_add(100) {
                    gold += 1;
                    assert_eq!(src, dst);
                }
                changed += usize::from(src != dst);
            }
            assert!(gold > 1000 && changed > 100_000);
        }
    }
}
