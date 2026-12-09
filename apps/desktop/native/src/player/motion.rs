use std::time::Duration;

use gpui::Window;
use gpui_ce_motion::{Easing, Frame, Motion, MotionState, Target, Transition};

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

pub(super) fn disclosure_frame(
    state: &mut MotionState,
    open: bool,
    now: Duration,
    reduced: bool,
    window: &mut Window,
) -> Frame {
    request_frame(sample_disclosure(state, open, now, reduced), window)
}

fn sample_disclosure(state: &mut MotionState, open: bool, now: Duration, reduced: bool) -> Frame {
    let closed = Target::default().opacity(0.);
    let motion = Motion::new(Target::default().opacity(1.))
        .initial(closed)
        .exit(closed)
        .present(open)
        .transition(Transition::Tween(
            Duration::from_millis(180),
            Easing::EaseInOut,
        ));
    state.sample(motion, now, reduced)
}

fn request_frame(frame: Frame, window: &mut Window) -> Frame {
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
    fn collapsing_a_row_retains_its_current_progress_until_exit_finishes() {
        let mut state = MotionState::default();
        sample_disclosure(&mut state, true, time(0), false);
        let opened = sample_disclosure(&mut state, true, time(90), false);
        let closing = sample_disclosure(&mut state, false, time(90), false);
        assert_eq!(closing.target().alpha(), opened.target().alpha());
        assert!(closing.is_mounted());
        assert!(!sample_disclosure(&mut state, false, time(350), false).is_mounted());
        assert!(!sample_disclosure(&mut state, true, time(360), true).is_animating());
    }
}
