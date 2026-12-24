use std::time::Duration;

use gpui::{SharedString, Window};
use gpui_ce_motion::{Easing, Frame, Motion, MotionState, MotionValue, Target, Transition};

// Just the displayed settings copy changes. Keep the actual labels intact for
// search, accessibility, input values, commands and plugin requests.
#[derive(Default)]
pub(super) struct LanguageReveal(Option<MotionValue>);

impl LanguageReveal {
    pub(super) fn start(&mut self, now: Duration) {
        let mut progress = MotionValue::new(0.);
        progress.animate(
            1.,
            Transition::Tween(Duration::from_millis(320), Easing::EaseOut),
            now,
        );
        self.0 = Some(progress);
    }

    pub(super) fn advance(&mut self, now: Duration, reduced: bool) -> bool {
        let Some(state) = &mut self.0 else {
            return false;
        };
        if reduced || !state.sample(now, false).is_animating() {
            self.0 = None;
            return false;
        }
        true
    }

    pub(super) fn display(&self, label: SharedString) -> SharedString {
        let Some(state) = &self.0 else { return label };
        let progress = state.get().clamp(0., 1.);
        let prefix = (label.chars().count() as f64 * progress) as usize;
        let phase = (10. * progress) as usize;
        const SYMBOLS: [char; 6] = ['#', '+', '×', '/', '·', '≡'];
        label
            .chars()
            .enumerate()
            .map(|(index, ch)| {
                if index < prefix || ch.is_whitespace() {
                    ch
                } else {
                    SYMBOLS[(index + phase) % SYMBOLS.len()]
                }
            })
            .collect::<String>()
            .into()
    }
}

const MENU_TRANSITION: Transition = Transition::Tween(Duration::from_millis(150), Easing::EaseOut);

pub(super) struct Entrance<Key> {
    key: Option<Key>,
    state: MotionState,
}

impl<Key> Default for Entrance<Key> {
    fn default() -> Self {
        Self {
            key: None,
            state: MotionState::default(),
        }
    }
}

impl<Key: Clone + PartialEq> Entrance<Key> {
    pub(super) fn frame(
        &mut self,
        key: Option<&Key>,
        now: Duration,
        reduced: bool,
        window: &mut Window,
    ) -> Frame {
        let frame = self.sample(key, now, reduced);
        request_frame(frame, window)
    }

    // Keep only the motion state through closing. The caller may retain
    // geometry for the background, never a live view, input, or guest.
    pub(super) fn popover(
        &mut self,
        key: Option<&Key>,
        now: Duration,
        reduced: bool,
        window: &mut Window,
    ) -> Frame {
        let frame = self.sample_popover(key, now, reduced);
        request_frame(frame, window)
    }

    fn sample_popover(&mut self, key: Option<&Key>, now: Duration, reduced: bool) -> Frame {
        if let Some(key) = key
            && self.key.as_ref() != Some(key)
        {
            self.key = Some(key.clone());
            self.state = MotionState::default();
        }
        let hidden = Target::default().y(4.).opacity(0.);
        let motion = Motion::new(Target::default().y(0.).opacity(1.))
            .initial(hidden)
            .exit(hidden)
            .present(key.is_some())
            .transition(if key.is_some() {
                MENU_TRANSITION
            } else {
                Transition::Tween(Duration::from_millis(100), Easing::EaseOut)
            });
        let frame = self.state.sample(motion, now, reduced);
        if !frame.is_mounted() {
            self.key = None;
        }
        frame
    }

    fn sample(&mut self, key: Option<&Key>, now: Duration, reduced: bool) -> Frame {
        if key != self.key.as_ref() {
            self.key = key.cloned();
            self.state = MotionState::default();
        }
        let motion = Motion::new(Target::default().y(0.).opacity(1.))
            .initial(Target::default().y(6.).opacity(0.))
            .present(key.is_some())
            .transition(MENU_TRANSITION);
        self.state.sample(motion, now, reduced)
    }
}

pub(super) fn sample_disclosure(
    state: &mut MotionState,
    open: bool,
    now: Duration,
    reduced: bool,
) -> Frame {
    let closed = Target::default().opacity(0.);
    let motion = Motion::new(Target::default().opacity(1.))
        .initial(closed)
        .exit(closed)
        .present(open)
        .transition(Transition::Tween(
            Duration::from_millis(if open { 112 } else { 88 }),
            Easing::EaseOut,
        ));
    state.sample(motion, now, reduced)
}

pub(super) fn request_frame(frame: Frame, window: &mut Window) -> Frame {
    if frame.is_animating() && window.visibility().is_visible() {
        window.request_animation_frame();
    }
    frame
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_reveal_is_shared_retargetable_and_respects_reduced_motion() {
        let mut reveal = LanguageReveal::default();
        let display = |r: &LanguageReveal| r.display("字幕 語言".into());
        assert_eq!(display(&reveal), "字幕 語言");
        reveal.start(time(20));
        assert!(reveal.advance(time(20), false));
        assert_eq!(display(&reveal), "#+ /·");
        assert!(reveal.advance(time(180), false));
        assert!(display(&reveal).starts_with("字幕 "));
        reveal.start(time(190));
        assert_eq!(display(&reveal), "#+ /·");
        assert!(!reveal.advance(time(511), false));
        assert_eq!(display(&reveal), "字幕 語言");
        reveal.start(time(520));
        assert!(!reveal.advance(time(521), true));
        assert_eq!(display(&reveal), "字幕 語言");
        assert!(!reveal.advance(time(530), false));
    }

    fn time(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    #[test]
    fn a_different_page_restarts_the_entrance_and_reduced_motion_snaps() {
        let mut motion = Entrance::default();
        assert_eq!(
            motion
                .sample(Some(&"plugins"), time(0), false)
                .target()
                .y_px(),
            6.
        );
        assert_eq!(
            motion
                .sample(Some(&"plugins"), time(200), false)
                .target()
                .alpha(),
            1.
        );
        assert_eq!(
            motion
                .sample(Some(&"toolbar"), time(200), false)
                .target()
                .alpha(),
            0.
        );
        let reduced = motion.sample(Some(&"about"), time(220), true);
        assert_eq!(reduced.target().y_px(), 0.);
        assert_eq!(reduced.target().alpha(), 1.);
        assert!(!reduced.is_animating());
    }

    #[test]
    fn quick_popover_reverses_without_restarting_and_stops_requesting_frames() {
        let mut motion = Entrance::default();
        motion.sample_popover(Some(&1), time(0), false);
        motion.sample_popover(Some(&1), time(180), false);
        motion.sample_popover(None, time(181), false);
        let halfway = motion.sample_popover(None, time(210), false);
        assert!(halfway.is_animating());
        assert_eq!(
            halfway.target().alpha(),
            motion
                .sample_popover(Some(&1), time(210), false)
                .target()
                .alpha()
        );
        motion.sample_popover(None, time(350), false);
        assert!(!motion.sample_popover(None, time(500), false).is_mounted());
        assert_eq!(motion.key, None);
        assert!(
            !motion
                .sample_popover(Some(&2), time(550), true)
                .is_animating()
        );
    }

    #[test]
    fn collapsing_a_row_retains_its_current_progress_until_exit_finishes() {
        let mut state = MotionState::default();
        sample_disclosure(&mut state, true, time(0), false);
        let opened = sample_disclosure(&mut state, true, time(32), false);
        assert!(opened.target().alpha() > 0.35);
        let closing = sample_disclosure(&mut state, false, time(32), false);
        assert_eq!(closing.target().alpha(), opened.target().alpha());
        assert!(closing.is_mounted());
        assert!(!sample_disclosure(&mut state, false, time(350), false).is_mounted());
        assert!(!sample_disclosure(&mut state, true, time(360), true).is_animating());
    }
}
