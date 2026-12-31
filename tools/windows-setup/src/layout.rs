use super::paint::*;
use super::*;
use windows_sys::Win32::Graphics::Gdi::{DT_CENTER, DT_PATH_ELLIPSIS, DT_RIGHT, DT_WORDBREAK};

pub(super) const MINIMIZE: i32 = 201;
pub(super) const CLOSE: i32 = 202;
pub(super) const DIRECTORY: i32 = 203;
pub(super) const FIRST: i32 = 204;
pub(super) const SECOND: i32 = 205;
pub(super) const BACK: i32 = 206;
pub(super) const ACCEPT: i32 = 207;

impl Page {
    pub fn controls(&self) -> Vec<(i32, Area, &str)> {
        let mut buttons = vec![];
        if self.mode == Mode::Setup {
            buttons.push((DIRECTORY, [299, 185, 395, 46], self.text(15)));
        }
        if self.mode == Mode::Setup || (self.mode == Mode::Update && self.text(0) != "hidden") {
            buttons.push((FIRST, [299, 246, 395, 56], self.text(16)));
        } else if self.mode == Mode::Done {
            buttons.push((FIRST, [299, 164, 395, 56], self.text(16)));
            buttons.push((SECOND, [299, 222, 395, 56], self.text(17)));
        }
        if matches!(self.mode, Mode::Setup | Mode::Update | Mode::Uninstall) {
            buttons.push((BACK, [450, 328, 92, 42], self.text(18)));
        }
        buttons.push((ACCEPT, [560, 328, 134, 42], self.text(19)));
        buttons.push((CLOSE, [694, 10, 33, 30], self.text(3)));
        buttons.push((MINIMIZE, [651, 10, 33, 30], self.text(2)));
        buttons
    }

    pub fn draw(&self, c: &mut Canvas) {
        let title = if self.failed.get() { 15 } else { 12 };
        c.label(self.text(title), [299, 67, 395, 39], 28, TEXT, BOLD);
        c.label(self.text(13), [299, 109, 395, 22], 13, MUTED, 0);
        match self.mode {
            Mode::Setup => c.label(self.text(14), [299, 153, 395, 24], 14, TEXT, 0),
            Mode::Update | Mode::Uninstall => {
                // Existing installations keep their location. Show it as
                // context without a change button or disabled input focus.
                c.solid([299, 149, 395, 36], 10, self.palette.panel);
                Self::folder(c, 313, 160);
                c.label(
                    &self.path.borrow(),
                    [339, 149, 342, 36],
                    13,
                    MUTED,
                    DT_PATH_ELLIPSIS,
                );
                if self.mode == Mode::Uninstall {
                    c.label(self.text(16), [299, 193, 395, 56], 15, TEXT, DT_WORDBREAK);
                    c.label(
                        self.text(17),
                        [299, 252, 395, 52],
                        14,
                        self.palette.accent,
                        DT_WORDBREAK,
                    );
                } else {
                    let height = if self.text(0) == "hidden" { 98 } else { 60 };
                    c.label(
                        self.text(1),
                        [299, 186, 395, height],
                        14,
                        TEXT,
                        DT_WORDBREAK,
                    );
                }
            }
            Mode::Removed => {
                c.label(self.text(16), [299, 165, 395, 100], 16, TEXT, DT_WORDBREAK);
            }
            Mode::Progress if self.failed.get() => {
                c.label(self.text(16), [299, 153, 395, 138], 15, TEXT, DT_WORDBREAK);
            }
            Mode::Progress => {
                let percent = self.progress.get();
                c.label(self.text(14), [299, 183, 325, 38], 14, TEXT, 0);
                c.label(
                    &format!("{percent}%"),
                    [625, 183, 69, 38],
                    14,
                    self.palette.accent,
                    DT_RIGHT,
                );
                c.solid([299, 234, 395, 8], 4, 0x333334);
                c.fill(
                    [299, 234, 395 * percent / 100, 8],
                    4,
                    self.palette.primary.0,
                    self.palette.primary.1,
                );
                c.label(
                    &self.path.borrow(),
                    [299, 259, 395, 32],
                    13,
                    MUTED,
                    DT_PATH_ELLIPSIS,
                );
            }
            Mode::Done => {}
        }
    }

    fn folder(c: &mut Canvas, x: i32, y: i32) {
        c.solid([x, y, 8, 5], 2, 0xbfb6a6);
        c.solid([x, y + 2, 16, 12], 2, 0xbfb6a6);
        c.solid([x + 1, y + 3, 14, 10], 1, 0x141414);
        c.solid([x + 1, y + 5, 14, 1], 0, 0xbfb6a6);
    }

    pub fn draw_button(&self, c: &mut Canvas, id: i32, focus: bool, hover: bool, down: bool) {
        let accent = if focus { self.palette.accent } else { 0x54514e };
        match id {
            CLOSE | MINIMIZE => {
                if hover || focus {
                    c.solid(
                        [0, 0, 33, 30],
                        8,
                        if id == CLOSE { 0xb6433a } else { 0x333334 },
                    );
                }
                let glyph = if id == CLOSE { "×" } else { "−" };
                c.label(glyph, [0, -2, 33, 32], 22, TEXT, DT_CENTER);
            }
            DIRECTORY => {
                c.solid(
                    [0, 0, 395, 46],
                    12,
                    if hover {
                        self.palette.accent
                    } else if focus {
                        accent
                    } else {
                        0x363435
                    },
                );
                c.solid([1, 1, 393, 44], 11, if hover { 0x211c18 } else { 0x111112 });
                Self::folder(c, 16, 16);
                c.label(
                    &self.path.borrow(),
                    [43, 1, 256, 44],
                    14,
                    TEXT,
                    DT_PATH_ELLIPSIS,
                );
                c.label(
                    self.text(15),
                    [306, 1, 72, 44],
                    13,
                    self.palette.accent,
                    DT_RIGHT,
                );
            }
            FIRST | SECOND => {
                let active = if id == FIRST {
                    self.first.get()
                } else {
                    self.second.get()
                };
                let enabled = self.mode == Mode::Done || self.text(0) != "disabled";
                if focus || hover && enabled {
                    c.solid(
                        [0, 0, 395, 56],
                        10,
                        if focus {
                            self.palette.accent
                        } else {
                            self.palette.panel
                        },
                    );
                    c.solid([1, 1, 393, 54], 9, self.palette.panel);
                }
                let inset = if focus || hover && enabled { 6 } else { 0 };
                let color = if enabled { TEXT } else { MUTED };
                if matches!(self.mode, Mode::Setup | Mode::Update) {
                    c.label(self.text(16), [inset, 0, 344 - inset, 25], 14, color, 0);
                    c.label(
                        self.text(17),
                        [inset, 23, 344 - inset, 32],
                        12,
                        MUTED,
                        DT_WORDBREAK,
                    );
                } else {
                    c.label(
                        self.text(if id == FIRST { 16 } else { 17 }),
                        [inset, 1, 344 - inset, 54],
                        14,
                        color,
                        DT_WORDBREAK,
                    );
                }
                c.toggle(358 - inset, 18, active, enabled);
            }
            BACK => {
                if hover || focus {
                    c.solid([0, 0, 92, 42], 12, self.palette.hover);
                }
                c.label(
                    self.text(18),
                    [2, 0, 88, 42],
                    14,
                    if focus { self.palette.accent } else { TEXT },
                    DT_CENTER,
                );
            }
            ACCEPT => {
                let (top, bottom) = if down {
                    self.palette.pressed
                } else if hover {
                    self.palette.hot
                } else {
                    self.palette.primary
                };
                c.fill([0, 0, 134, 42], 12, top, bottom);
                if focus {
                    c.solid([3, 3, 128, 36], 10, self.palette.edge);
                    c.fill([4, 4, 126, 34], 9, top, bottom);
                }
                c.label(
                    self.text(19),
                    [7, 0, 120, 42],
                    14,
                    self.palette.ink,
                    DT_CENTER | BOLD,
                );
            }
            _ => {}
        }
    }
}
