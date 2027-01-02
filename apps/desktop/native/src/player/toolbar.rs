use std::{collections::BTreeSet, sync::Arc};

use gpui::Pixels;

use super::{
    ui_state::{MediaPanel, UiState},
    window_layout::COMPACT_WIDTH,
};

pub(super) struct PluginButton {
    pub key: String,
    pub plugin: String,
    pub label: String,
    pub glyph: gpui::SharedString,
    pub visible: bool,
    pub default_visible: bool,
    pub enabled: bool,
}

/// An order only ranks known items inside their existing group. Visibility and
/// the availability of plugin commands are always decided by the host.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Order(Arc<Vec<String>>);

impl Order {
    pub(super) fn restore(value: Option<&String>) -> Self {
        let mut ids: Vec<String> = value
            .and_then(|v| serde_json::from_str(v).ok())
            .unwrap_or_default();
        let mut seen = BTreeSet::new();
        ids.retain(|id| !id.is_empty() && seen.insert(id.clone()));
        Self(Arc::new(ids))
    }

    pub(super) fn save(&self) -> Option<String> {
        (!self.0.is_empty()).then(|| serde_json::to_string(&*self.0).expect("layout item IDs"))
    }

    pub(super) fn rank(&self, key: &str) -> usize {
        self.0.iter().position(|id| id == key).unwrap_or(usize::MAX)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Reorder just the visible slots. Hidden and temporarily unavailable
    /// entries keep their place, including when a plugin is re-enabled.
    pub(super) fn moved(
        &self,
        defaults: &[&str],
        visible: &[&str],
        from: &str,
        to: &str,
    ) -> Option<Self> {
        let start = visible.iter().position(|id| *id == from)?;
        let end = visible.iter().position(|id| *id == to)?;
        if start == end {
            return None;
        }
        let mut moved = visible.to_vec();
        moved.remove(start);
        moved.insert(end, from);
        let mut ids = (*self.0).clone();
        for &id in defaults {
            if !ids.iter().any(|other| other == id) {
                ids.push(id.to_owned());
            }
        }
        let slots = ids.iter_mut().filter(|id| visible.contains(&id.as_str()));
        for (slot, next) in slots.zip(moved) {
            *slot = next.to_owned();
        }
        // Do not discard slots around a plugin that is temporarily missing.
        let plugin = |id: &str| id.starts_with("plugin:") || id.starts_with("group:");
        let missing_plugin = defaults.iter().any(|id| plugin(id))
            && ids
                .iter()
                .any(|id| plugin(id) && !defaults.contains(&id.as_str()));
        if !missing_plugin
            && ids
                .iter()
                .map(String::as_str)
                .filter(|id| defaults.contains(id))
                .eq(defaults.iter().copied())
        {
            ids.retain(|id| !defaults.contains(&id.as_str()));
        }
        Some(Self(Arc::new(ids)))
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum NativePlaybackControl {
    Open,
    Previous,
    Next,
    Stop,
    Loop,
    Shuffle,
    Volume,
    Speed,
    Decode,
    Tracks,
    Playlist,
    Fullscreen,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(super) enum ControlPosition {
    Timeline,
    BeforePlay,
    AfterPlay,
    Tail,
}

impl NativePlaybackControl {
    pub(super) const ALL: [Self; 12] = [
        Self::Open,
        Self::Previous,
        Self::Next,
        Self::Stop,
        Self::Loop,
        Self::Shuffle,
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
            Self::Shuffle => "toggleShuffle",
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
            Self::Loop
            | Self::Shuffle
            | Self::Volume
            | Self::Speed
            | Self::Decode
            | Self::Tracks => ControlPosition::AfterPlay,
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
            Self::Shuffle => "shortcuts.actions.toggleShuffle",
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
            Self::Shuffle => "shuffle",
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
        width: gpui::Pixels,
    ) -> (&'static str, &'static str, bool) {
        match self {
            Self::Loop => (
                self.label(),
                mode_glyph(ui.shuffle, &ui.loop_mode),
                ui.panel == Some(MediaPanel::Loop),
            ),
            Self::Shuffle => (self.label(), self.glyph(), ui.shuffle),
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
            Self::Playlist => {
                let visible =
                    ui.playlist && !ui.panel.is_some_and(|panel| panel.covers_playlist(width));
                (
                    if visible {
                        "controls.hidePlaylist"
                    } else {
                        "controls.showPlaylist"
                    },
                    self.glyph(),
                    visible,
                )
            }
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

    pub(super) fn default_visible(self) -> bool {
        self != Self::Shuffle
    }
}

pub(super) fn mode_glyph(shuffle: bool, end: &str) -> &'static str {
    match (shuffle, end) {
        (false, "one") => "repeatOne",
        (false, "all") => "repeat",
        (false, "off") => "stopAfter",
        (false, _) => "listPlay",
        (true, "one") => "shuffleOne",
        (true, "all") => "shuffleLoop",
        (true, "off") => "shuffleStop",
        (true, _) => "shuffle",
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
        visibility_overrides: &BTreeSet<NativePlaybackControl>,
        plugin_count: usize,
        order: &Order,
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
        let mut controls = NativePlaybackControl::ALL;
        if !order.0.is_empty() {
            controls.sort_by_key(|c| (c.position(), order.rank(c.action())));
        }
        for control in controls {
            if control.default_visible() == visibility_overrides.contains(&control) {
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

    // Reserve both groups of buttons and the gaps on either side of the label.
    pub(super) fn filename_space(&self, width: Pixels) -> f32 {
        let buttons =
            1 + self.strip.len() + self.inline_plugin_count + usize::from(self.has_overflow);
        let inner = f32::from(width) - if self.compact { 36. } else { 76. };
        inner - buttons as f32 * (36. + self.gap) - 12.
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
        let layout = PlaybackToolbarLayout::new(px(340.), &hidden, 3, &Order::default());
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
    fn filename_yields_to_native_and_plugin_buttons() {
        let layout = |width, plugins| {
            PlaybackToolbarLayout::new(px(width), &BTreeSet::new(), plugins, &Order::default())
        };
        assert!(layout(340., 3).filename_space(px(340.)) < 110.);
        assert!(layout(1280., 3).filename_space(px(1280.)) >= 110.);
        assert!(layout(1280., 40).filename_space(px(1280.)) < 110.);
    }

    #[test]
    fn wide_windows_keep_timeline_controls_and_fit_plugins_when_space_allows() {
        let layout = PlaybackToolbarLayout::new(px(820.), &BTreeSet::new(), 3, &Order::default());
        assert!(!layout.has_overflow);
        assert!(layout.timeline_contains(NativePlaybackControl::Previous));
        assert_eq!(layout.inline_plugin_count, 3);
        assert!(layout.native_overflow.is_empty());
    }

    #[test]
    fn hiding_native_buttons_frees_inline_space_for_plugins() {
        let layout = PlaybackToolbarLayout::new(px(520.), &BTreeSet::new(), 3, &Order::default());
        assert!(layout.has_overflow);
        assert_eq!(layout.inline_plugin_count, 0);
        let hidden = [NativePlaybackControl::Stop, NativePlaybackControl::Loop].into();
        let layout = PlaybackToolbarLayout::new(px(520.), &hidden, 3, &Order::default());
        assert_eq!(layout.inline_plugin_count, 3);
        assert!(!layout.has_overflow);
    }

    #[test]
    fn all_optional_controls_can_be_hidden_without_leaving_an_empty_overflow() {
        let hidden = NativePlaybackControl::ALL
            .into_iter()
            .filter(|c| c.default_visible())
            .collect();
        let layout = PlaybackToolbarLayout::new(px(340.), &hidden, 0, &Order::default());
        assert!(!layout.has_overflow);
        assert!(layout.strip.is_empty());
        assert!(layout.timeline.is_empty());
    }

    #[test]
    fn shuffle_shortcut_is_opt_in_and_reachable_in_overflow() {
        let shortcut = NativePlaybackControl::Shuffle;
        let layout = |width, overrides| {
            PlaybackToolbarLayout::new(px(width), &overrides, 4, &Order::default())
        };
        let default = layout(960., BTreeSet::new());
        assert!(!default.strip.contains(&shortcut));
        assert!(!default.native_overflow.contains(&shortcut));
        assert!(layout(960., [shortcut].into()).strip.contains(&shortcut));
        assert!(
            layout(360., [shortcut].into())
                .native_overflow
                .contains(&shortcut)
        );
        assert_eq!(
            NativePlaybackControl::from_action(shortcut.action()),
            Some(shortcut)
        );
    }

    #[test]
    fn mode_badges_cover_both_axes_in_every_language() {
        let mut icons = BTreeSet::new();
        let assets = super::super::theme::keys();
        for mode in ["through", "all", "one", "off"] {
            for shuffle in [false, true] {
                let glyph = mode_glyph(shuffle, mode);
                assert!(assets.iter().any(|name| name == glyph));
                assert!(icons.insert(glyph));
            }
            for lang in super::super::locale::LANGUAGES {
                for suffix in ["label", "description"] {
                    let key = format!("loop.{mode}.{suffix}");
                    assert!(
                        !super::super::locale::label(lang, &key).is_empty(),
                        "{lang} {key}"
                    );
                }
            }
        }
    }

    #[test]
    fn restored_order_preserves_disabled_contributions_and_only_ranks_host_buttons() {
        let order = Order::restore(Some(
            &r#"["plugin:b","plugin:c","plugin:a","plugin:a",""]"#.to_owned(),
        ));
        let defaults = ["plugin:a", "plugin:b"];
        let reordered = order
            .moved(&defaults, &["plugin:b", "plugin:a"], "plugin:b", "plugin:a")
            .unwrap();
        assert_eq!(
            reordered.save().as_deref(),
            Some(r#"["plugin:a","plugin:c","plugin:b"]"#)
        );
        let full = PlaybackToolbarLayout::new(px(820.), &BTreeSet::new(), 0, &reordered);
        assert!(!full.has_overflow);
        assert_eq!(full.inline_plugin_count, 0);
        assert_eq!(Order::restore(Some(&"broken".to_owned())), Order::default());
    }
}
