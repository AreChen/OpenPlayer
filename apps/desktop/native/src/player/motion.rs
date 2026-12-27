use std::time::Duration;

use gpui::Window;
use gpui_ce_motion::{Easing, Frame, Motion, MotionState, Target, Transition};

mod language;
pub(super) use language::LanguageReveal;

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

    // Only the ID survives a dismissal, never a guest or a video session.
    pub(super) fn mounted_key(&self) -> Option<&Key> {
        self.key.as_ref()
    }

    pub(super) fn popover(
        &mut self,
        key: Option<&Key>,
        now: Duration,
        reduced: bool,
        window: &mut Window,
    ) -> Frame {
        let frame = self.sample_popover(key, now, reduced);
        // Windows drives both edges with the player's transport timer.
        if cfg!(windows) {
            frame
        } else {
            request_frame(frame, window)
        }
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

    pub(super) fn sample(&mut self, key: Option<&Key>, now: Duration, reduced: bool) -> Frame {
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
        let first = motion.sample_popover(Some(&1), time(0), false);
        assert!(first.is_animating());
        let entering = motion.sample_popover(Some(&1), time(60), false);
        assert!(entering.target().alpha() > first.target().alpha());
        assert!(entering.target().alpha() < 1.);
        motion.sample_popover(Some(&1), time(180), false);
        motion.sample_popover(None, time(181), false);
        let halfway = motion.sample_popover(None, time(210), false);
        assert!(halfway.is_animating());
        assert!(halfway.is_mounted() && !halfway.is_present());
        assert_eq!(motion.mounted_key(), Some(&1));
        assert_eq!(
            halfway.target().alpha(),
            motion
                .sample_popover(Some(&1), time(210), false)
                .target()
                .alpha()
        );
        motion.sample_popover(None, time(350), false);
        assert!(!motion.sample_popover(None, time(500), false).is_mounted());
        assert_eq!(motion.mounted_key(), None);
        let reduced = motion.sample_popover(Some(&2), time(550), true);
        assert_eq!(reduced.target().alpha(), 1.);
        assert!(!reduced.is_animating());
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
