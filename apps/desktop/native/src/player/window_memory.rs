//! Restores the main window's size, and optionally its position, at launch.

use gpui::{App, Bounds, WindowBounds, point, px, size};
use serde::{Deserialize, Serialize};

use super::window_layout::minimum_size;

const DEFAULT_SIZE: (f32, f32) = (1280., 720.);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum WindowLaunch {
    #[default]
    Default,
    Size,
    Position,
}

impl WindowLaunch {
    pub(super) const ALL: [Self; 3] = [Self::Default, Self::Size, Self::Position];

    pub(super) fn id(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Size => "size",
            Self::Position => "position",
        }
    }

    pub(super) fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.id() == value)
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Default => "settings.appearance.windowDefault",
            Self::Size => "settings.appearance.windowSize",
            Self::Position => "settings.appearance.windowPosition",
        }
    }
}

/// Restore bounds of the main window in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct SavedWindow {
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) width: f32,
    pub(super) height: f32,
    #[serde(default)]
    pub(super) maximized: bool,
}

impl SavedWindow {
    /// Fullscreen keeps the windowed bounds underneath, so the next launch opens windowed.
    pub(super) fn capture(bounds: WindowBounds) -> Option<Self> {
        let (rect, maximized) = match bounds {
            WindowBounds::Windowed(rect) => (rect, false),
            WindowBounds::Maximized(rect) => (rect, true),
            WindowBounds::Fullscreen(rect) => (rect, false),
        };
        Self {
            x: rect.origin.x.as_f32(),
            y: rect.origin.y.as_f32(),
            width: rect.size.width.as_f32(),
            height: rect.size.height.as_f32(),
            maximized,
        }
        .valid()
    }

    pub(super) fn parse(value: &str) -> Option<Self> {
        serde_json::from_str::<Self>(value).ok()?.valid()
    }

    pub(super) fn to_json(self) -> String {
        serde_json::to_string(&self).unwrap_or_default()
    }

    fn valid(self) -> Option<Self> {
        let finite = [self.x, self.y, self.width, self.height]
            .iter()
            .all(|value| value.is_finite());
        // A minimized window can report an empty or tiny rectangle.
        (finite && self.width >= 100. && self.height >= 100.).then_some(self)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Rect {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

impl Rect {
    fn overlap(&self, other: &Rect) -> f32 {
        let w = (self.x + self.width).min(other.x + other.width) - self.x.max(other.x);
        let h = (self.y + self.height).min(other.y + other.height) - self.y.max(other.y);
        w.max(0.) * h.max(0.)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Placement {
    /// None centers the window on the primary display.
    origin: Option<(f32, f32)>,
    width: f32,
    height: f32,
    maximized: bool,
}

fn place(
    mode: WindowLaunch,
    saved: Option<SavedWindow>,
    displays: &[Rect],
    primary: Option<Rect>,
    min: (f32, f32),
) -> Option<Placement> {
    let saved = saved.filter(|_| mode != WindowLaunch::Default)?;
    let wanted = Rect {
        x: saved.x,
        y: saved.y,
        width: saved.width,
        height: saved.height,
    };
    // Keep the position only while a connected display still shows part of the window.
    let target = (mode == WindowLaunch::Position)
        .then(|| {
            displays
                .iter()
                .map(|display| (display, display.overlap(&wanted)))
                .filter(|(_, area)| *area > 0.)
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(display, _)| *display)
        })
        .flatten();
    let fit = |wanted: f32, room: Option<f32>, min: f32| {
        room.map_or(wanted, |room| wanted.min(room)).max(min)
    };
    let room = target.or(primary);
    let width = fit(saved.width, room.map(|r| r.width), min.0);
    let height = fit(saved.height, room.map(|r| r.height), min.1);
    let origin = target.map(|display| {
        let clamp = |value: f32, start: f32, span: f32, extent: f32| {
            value.min(start + span - extent).max(start)
        };
        (
            clamp(saved.x, display.x, display.width, width),
            clamp(saved.y, display.y, display.height, height),
        )
    });
    Some(Placement {
        origin,
        width,
        height,
        maximized: saved.maximized,
    })
}

/// Bounds for the main window and whether they came from a remembered window.
pub(super) fn launch_bounds(
    mode: WindowLaunch,
    saved: Option<SavedWindow>,
    cx: &App,
) -> (WindowBounds, bool) {
    let rect = |bounds: Bounds<gpui::Pixels>| Rect {
        x: bounds.origin.x.as_f32(),
        y: bounds.origin.y.as_f32(),
        width: bounds.size.width.as_f32(),
        height: bounds.size.height.as_f32(),
    };
    let displays: Vec<Rect> = cx
        .displays()
        .iter()
        .map(|display| rect(display.visible_bounds()))
        .collect();
    let primary = cx
        .primary_display()
        .map(|display| rect(display.visible_bounds()));
    let min = minimum_size();
    let min = (min.width.as_f32(), min.height.as_f32());
    let Some(placement) = place(mode, saved, &displays, primary, min) else {
        let bounds = Bounds::centered(None, size(px(DEFAULT_SIZE.0), px(DEFAULT_SIZE.1)), cx);
        return (WindowBounds::Windowed(bounds), false);
    };
    let extent = size(px(placement.width), px(placement.height));
    let bounds = match placement.origin {
        Some((x, y)) => Bounds {
            origin: point(px(x), px(y)),
            size: extent,
        },
        None => Bounds::centered(None, extent, cx),
    };
    let bounds = if placement.maximized {
        WindowBounds::Maximized(bounds)
    } else {
        WindowBounds::Windowed(bounds)
    };
    (bounds, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: (f32, f32) = (340., 360.);
    const LEFT: Rect = Rect {
        x: 0.,
        y: 0.,
        width: 1920.,
        height: 1040.,
    };
    const RIGHT: Rect = Rect {
        x: 1920.,
        y: 0.,
        width: 1280.,
        height: 680.,
    };

    fn saved(x: f32, y: f32, width: f32, height: f32) -> Option<SavedWindow> {
        Some(SavedWindow {
            x,
            y,
            width,
            height,
            maximized: false,
        })
    }

    #[test]
    fn default_mode_or_nothing_saved_keeps_the_built_in_size() {
        let window = saved(100., 100., 800., 600.);
        assert_eq!(
            place(WindowLaunch::Default, window, &[LEFT], Some(LEFT), MIN),
            None
        );
        assert_eq!(
            place(WindowLaunch::Size, None, &[LEFT], Some(LEFT), MIN),
            None
        );
    }

    #[test]
    fn size_mode_centers_and_fits_the_primary_display() {
        let placement = place(
            WindowLaunch::Size,
            saved(2000., 50., 2500., 900.),
            &[LEFT, RIGHT],
            Some(LEFT),
            MIN,
        )
        .unwrap();
        assert_eq!(placement.origin, None);
        assert_eq!((placement.width, placement.height), (1920., 900.));
    }

    #[test]
    fn position_mode_stays_on_the_display_that_shows_most_of_the_window() {
        let placement = place(
            WindowLaunch::Position,
            saved(2900., 400., 900., 500.),
            &[LEFT, RIGHT],
            Some(LEFT),
            MIN,
        )
        .unwrap();
        // Pulled back inside the right display: 1920 + 1280 - 900, 680 - 500.
        assert_eq!(placement.origin, Some((2300., 180.)));
        assert_eq!((placement.width, placement.height), (900., 500.));
    }

    #[test]
    fn position_on_a_disconnected_display_falls_back_to_the_center() {
        let placement = place(
            WindowLaunch::Position,
            saved(4000., 200., 1000., 700.),
            &[LEFT],
            Some(LEFT),
            MIN,
        )
        .unwrap();
        assert_eq!(placement.origin, None);
        assert_eq!((placement.width, placement.height), (1000., 700.));
    }

    #[test]
    fn tiny_or_invalid_saved_windows_are_rejected_and_maximized_is_kept() {
        assert_eq!(
            SavedWindow::parse("{\"x\":0,\"y\":0,\"width\":20,\"height\":20}"),
            None
        );
        assert_eq!(SavedWindow::parse("not json"), None);
        let window = SavedWindow::parse(
            "{\"x\":10,\"y\":20,\"width\":800,\"height\":500,\"maximized\":true}",
        )
        .unwrap();
        assert_eq!(SavedWindow::parse(&window.to_json()), Some(window));
        let placement = place(
            WindowLaunch::Position,
            Some(window),
            &[LEFT],
            Some(LEFT),
            MIN,
        )
        .unwrap();
        assert!(placement.maximized);
        assert_eq!(placement.origin, Some((10., 20.)));
    }

    #[test]
    fn launch_modes_round_trip_their_ids() {
        for mode in WindowLaunch::ALL {
            assert_eq!(WindowLaunch::parse(mode.id()), Some(mode));
        }
        assert_eq!(WindowLaunch::parse("other"), None);
    }
}
