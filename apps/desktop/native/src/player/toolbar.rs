use std::collections::BTreeSet;

use gpui::Pixels;

use super::{
    ui_state::{MediaPanel, UiState},
    window_layout::COMPACT_WIDTH,
};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum NativePlaybackControl {
    Open,
    Previous,
    Next,
    Stop,
    Loop,
    Volume,
    Speed,
    Decode,
    Tracks,
    Playlist,
    Fullscreen,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum ControlPosition {
    Timeline,
    BeforePlay,
    AfterPlay,
    Tail,
}

impl NativePlaybackControl {
    pub(super) const ALL: [Self; 11] = [
        Self::Open,
        Self::Previous,
        Self::Next,
        Self::Stop,
        Self::Loop,
        Self::Volume,
        Self::Speed,
        Self::Decode,
        Self::Tracks,
        Self::Playlist,
        Self::Fullscreen,
    ];

    pub(super) fn from_action(action: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|control| control.action() == action)
    }

    pub(super) fn action(self) -> &'static str {
        match self {
            Self::Open => "openMedia",
            Self::Previous => "previous",
            Self::Next => "next",
            Self::Stop => "stopPlayback",
            Self::Loop => "toggleLoop",
            Self::Volume => "toggleMute",
            Self::Speed => "toggleSpeed",
            Self::Decode => "toggleDecode",
            Self::Tracks => "toggleTracks",
            Self::Playlist => "togglePlaylist",
            Self::Fullscreen => "toggleFullscreen",
        }
    }

    pub(super) fn position(self) -> ControlPosition {
        match self {
            Self::Previous | Self::Next => ControlPosition::Timeline,
            Self::Open | Self::Stop => ControlPosition::BeforePlay,
            Self::Loop | Self::Volume | Self::Speed | Self::Decode | Self::Tracks => {
                ControlPosition::AfterPlay
            }
            Self::Playlist | Self::Fullscreen => ControlPosition::Tail,
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Open => "controls.openMedia",
            Self::Previous => "controls.previousVideo",
            Self::Next => "controls.nextVideo",
            Self::Stop => "controls.stop",
            Self::Loop => "controls.openLoopMode",
            Self::Volume => "controls.volume",
            Self::Speed => "controls.openPlaybackSpeed",
            Self::Decode => "settings.toolbar.decode",
            Self::Tracks => "controls.openTracks",
            Self::Playlist => "contextMenu.playlist",
            Self::Fullscreen => "contextMenu.fullscreen",
        }
    }

    pub(super) fn glyph(self) -> &'static str {
        match self {
            Self::Open => "openMedia",
            Self::Previous => "previous",
            Self::Next => "next",
            Self::Stop => "stop",
            Self::Loop => "repeat",
            Self::Volume => "volumeHigh",
            Self::Speed => "speed",
            Self::Decode => "decodeHardware",
            Self::Tracks => "subtitles",
            Self::Playlist => "list",
            Self::Fullscreen => "fullscreen",
        }
    }

    pub(super) fn presentation(
        self,
        ui: &UiState,
        fullscreen: bool,
    ) -> (&'static str, &'static str, bool) {
        match self {
            Self::Loop => (
                self.label(),
                self.glyph(),
                ui.panel == Some(MediaPanel::Loop),
            ),
            Self::Volume if ui.muted => ("controls.unmute", "volumeMuted", false),
            Self::Volume => ("controls.mute", self.glyph(), false),
            Self::Speed => (
                self.label(),
                self.glyph(),
                ui.panel == Some(MediaPanel::Speed),
            ),
            Self::Decode if ui.software_decode => {
                ("hardware.switchToHardware", "decodeHardware", false)
            }
            Self::Decode => ("hardware.switchToSoftware", "decodeSoftware", false),
            Self::Tracks => (
                self.label(),
                self.glyph(),
                ui.panel == Some(MediaPanel::Tracks),
            ),
            Self::Playlist => (
                if ui.playlist {
                    "controls.hidePlaylist"
                } else {
                    "controls.showPlaylist"
                },
                self.glyph(),
                ui.playlist,
            ),
            Self::Fullscreen if fullscreen => ("controls.exitFullscreen", "exitFullscreen", true),
            _ => (self.label(), self.glyph(), false),
        }
    }

    pub(super) fn enabled(self, ui: &UiState, picker_open: bool) -> bool {
        match self {
            Self::Open => !picker_open,
            Self::Previous => ui.queued_previous,
            Self::Next => ui.queued_next,
            Self::Stop => ui.loaded,
            _ => true,
        }
    }

    fn inline_on_compact(self) -> bool {
        matches!(self, Self::Open | Self::Volume | Self::Fullscreen)
    }
}

pub(super) struct PlaybackToolbarLayout {
    pub compact: bool,
    pub gap: f32,
    timeline: Vec<NativePlaybackControl>,
    strip: Vec<NativePlaybackControl>,
    pub native_overflow: Vec<NativePlaybackControl>,
    pub inline_plugin_count: usize,
    pub has_overflow: bool,
}

impl PlaybackToolbarLayout {
    pub(super) fn new(
        width: Pixels,
        hidden: &BTreeSet<NativePlaybackControl>,
        plugin_count: usize,
    ) -> Self {
        let compact = width < COMPACT_WIDTH;
        let width = f32::from(width);
        let gap = if width < 660. { 4. } else { 8. };
        let content_width = width - if compact { 36. } else { 76. };
        // Keep the mandatory play/pause button and reserve space for overflow when required.
        let optional_slots = (((content_width + gap) / (36. + gap)) as usize).saturating_sub(1);
        let mut timeline = Vec::new();
        let mut candidates = Vec::new();
        let mut native_overflow = Vec::new();
        for control in NativePlaybackControl::ALL {
            if hidden.contains(&control) {
                continue;
            }
            if compact && !control.inline_on_compact() {
                native_overflow.push(control);
            } else if control.position() == ControlPosition::Timeline {
                timeline.push(control);
            } else {
                candidates.push(control);
            }
        }
        let has_overflow =
            !native_overflow.is_empty() || candidates.len() + plugin_count > optional_slots;
        let direct_slots = optional_slots.saturating_sub(usize::from(has_overflow));
        let inline_native_count = candidates.len().min(direct_slots);
        native_overflow.extend(candidates.drain(inline_native_count..));
        Self {
            compact,
            gap,
            timeline,
            strip: candidates,
            native_overflow,
            inline_plugin_count: (direct_slots - inline_native_count).min(plugin_count),
            has_overflow,
        }
    }

    pub(super) fn timeline_contains(&self, control: NativePlaybackControl) -> bool {
        self.timeline.contains(&control)
    }

    pub(super) fn controls_at(
        &self,
        position: ControlPosition,
    ) -> impl Iterator<Item = NativePlaybackControl> + '_ {
        self.strip
            .iter()
            .copied()
            .filter(move |control| control.position() == position)
    }
}

#[cfg(test)]
mod tests {
    use gpui::px;

    use super::*;

    #[test]
    fn compact_layout_overflows_secondary_controls_and_respects_hidden_preferences() {
        let hidden = [
            NativePlaybackControl::Tracks,
            NativePlaybackControl::Previous,
        ]
        .into();
        let layout = PlaybackToolbarLayout::new(px(340.), &hidden, 3);
        assert!(layout.has_overflow);
        assert!(
            layout
                .native_overflow
                .contains(&NativePlaybackControl::Next)
        );
        assert!(
            !layout
                .native_overflow
                .contains(&NativePlaybackControl::Previous)
        );
        assert!(
            !layout
                .native_overflow
                .contains(&NativePlaybackControl::Tracks)
        );
        assert_eq!(layout.inline_plugin_count, 2);
        assert_eq!(
            layout
                .controls_at(ControlPosition::AfterPlay)
                .collect::<Vec<_>>(),
            [NativePlaybackControl::Volume]
        );
    }

    #[test]
    fn wide_windows_keep_timeline_controls_and_fit_plugins_when_space_allows() {
        let layout = PlaybackToolbarLayout::new(px(820.), &BTreeSet::new(), 3);
        assert!(!layout.has_overflow);
        assert!(layout.timeline_contains(NativePlaybackControl::Previous));
        assert_eq!(layout.inline_plugin_count, 3);
        assert!(layout.native_overflow.is_empty());
    }

    #[test]
    fn hiding_native_buttons_frees_inline_space_for_plugins() {
        let layout = PlaybackToolbarLayout::new(px(520.), &BTreeSet::new(), 3);
        assert!(layout.has_overflow);
        assert_eq!(layout.inline_plugin_count, 0);
        let hidden = [NativePlaybackControl::Stop, NativePlaybackControl::Loop].into();
        let layout = PlaybackToolbarLayout::new(px(520.), &hidden, 3);
        assert_eq!(layout.inline_plugin_count, 3);
        assert!(!layout.has_overflow);
    }

    #[test]
    fn all_optional_controls_can_be_hidden_without_leaving_an_empty_overflow() {
        let hidden = NativePlaybackControl::ALL.into();
        let layout = PlaybackToolbarLayout::new(px(340.), &hidden, 0);
        assert!(!layout.has_overflow);
        assert!(layout.strip.is_empty());
        assert!(layout.timeline.is_empty());
    }
}
