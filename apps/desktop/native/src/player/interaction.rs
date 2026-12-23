use gpui::{MouseButton, NavigationDirection};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Gesture {
    #[default]
    Single,
    Double,
    Middle,
    Right,
    Back,
    Forward,
    Wheel,
}

impl Gesture {
    pub const ALL: [Self; 7] = [
        Self::Single,
        Self::Double,
        Self::Middle,
        Self::Right,
        Self::Back,
        Self::Forward,
        Self::Wheel,
    ];

    pub fn button(button: MouseButton, count: usize) -> Self {
        match button {
            MouseButton::Left if count >= 2 => Self::Double,
            MouseButton::Left => Self::Single,
            MouseButton::Middle => Self::Middle,
            MouseButton::Right => Self::Right,
            MouseButton::Navigate(NavigationDirection::Back) => Self::Back,
            MouseButton::Navigate(NavigationDirection::Forward) => Self::Forward,
        }
    }

    pub fn actions(self) -> &'static [MouseAction] {
        use MouseAction::*;
        if self == Self::Wheel {
            &[Volume, Seek, Off]
        } else {
            &[PlayPause, Fullscreen, Rewind, Advance, Menu, Off]
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum MouseAction {
    Off,
    PlayPause,
    Fullscreen,
    Rewind,
    Advance,
    Menu,
    Volume,
    Seek,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct MouseBindings([MouseAction; Gesture::ALL.len()]);

impl Default for MouseBindings {
    fn default() -> Self {
        use MouseAction::*;
        Self([Off, PlayPause, Fullscreen, Menu, Off, Off, Volume])
    }
}

impl MouseBindings {
    pub fn get(self, gesture: Gesture) -> MouseAction {
        self.0[gesture as usize]
    }

    pub fn set(&mut self, gesture: Gesture, action: MouseAction) -> bool {
        if !gesture.actions().contains(&action) {
            return false;
        }
        self.0[gesture as usize] = action;
        true
    }

    pub fn load(stored: Option<&String>) -> Self {
        stored
            .and_then(|s| serde_json::from_str::<Self>(s).ok())
            .filter(|m| {
                Gesture::ALL
                    .into_iter()
                    .all(|g| g.actions().contains(&m.get(g)))
            })
            .unwrap_or_default()
    }
}

pub(super) const HIDE_DELAYS: [u64; 5] = [1, 2, 3, 5, 0];

pub(super) fn hide_delay(seconds: Option<u64>) -> Option<u64> {
    seconds.filter(|value| HIDE_DELAYS.contains(value))
}
