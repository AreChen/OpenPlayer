//! Shared keyboard seek policy. Dropping the value cancels a gesture.
//! Callers supply the monotonic clock and keep only successful transitions.
use openplayer_media::SeekMode as Mode;
use std::time::{Duration, Instant};

// A held key normally repeats several times within this window. The timeout
// also bounds how long an unconfirmed seek can influence the next gesture.
const BURST: Duration = Duration::from_millis(200);
const MIN_PREVIEW_GAP: Duration = Duration::from_millis(32);

#[derive(Clone, Copy)]
pub struct KeySeek {
    target: f64,
    pressed: Instant,
    dispatched: Instant,
    deadline: Option<Instant>,
    completed: bool,
}

impl KeySeek {
    pub fn awaiting_position(&self, now: Instant) -> bool {
        !self.completed && now.saturating_duration_since(self.dispatched) < Duration::from_secs(2)
    }

    pub fn defer_clock(&self, now: Instant, restarted: bool) -> bool {
        // A synchronous clock query can sit in front of a render request
        // while mpv itself is waiting for that render. Drain events as usual,
        // but don't read a preview's transient time back into the timeline.
        self.deadline.is_some()
            || (!self.completed
                && !restarted
                && now.saturating_duration_since(self.dispatched) < BURST)
    }

    pub fn observe_restart(&mut self, position: f64) {
        // A restart from a superseded seek can still be in the event queue.
        if self.deadline.is_none() && (position - self.target).abs() < 0.2 {
            self.completed = true;
        }
    }

    pub fn next(
        previous: Option<Self>,
        position: f64,
        delta: f64,
        duration: f64,
        now: Instant,
    ) -> (Self, Mode) {
        let previous = previous
            .filter(|s| s.deadline.is_some() || now.saturating_duration_since(s.pressed) < BURST);
        let target = previous.map_or(position, |s| s.target) + delta;
        let mut next = Self {
            target: bounded_position(target, duration),
            pressed: now,
            dispatched: now,
            deadline: None,
            completed: false,
        };
        let Some(last) = previous else {
            return (next, Mode::Exact);
        };
        // If the last exact seek caught up with the user's cadence, keep
        // seeking precisely. Never snap the beginning or end to a keyframe.
        if last.completed || !(target > 0. && target < duration) {
            return (next, Mode::ContinueExact);
        }
        let gap = now.saturating_duration_since(last.pressed);
        // Allow one more repeat plus a little scheduling jitter. Count time
        // spent dispatching the preview against this budget, not on top of it.
        let grace =
            (gap + Duration::from_millis(8)).clamp(MIN_PREVIEW_GAP, Duration::from_millis(90));
        next.deadline = Some(now + grace);
        if last.deadline.is_some()
            && now.saturating_duration_since(last.dispatched) < MIN_PREVIEW_GAP
        {
            next.dispatched = last.dispatched;
            (next, Mode::Coalesce)
        } else {
            (next, Mode::Preview)
        }
    }

    pub fn target(self) -> f64 {
        self.target
    }
    pub fn deadline(self) -> Option<Instant> {
        self.deadline
    }

    /// Pausing can stop the regular sampler. Give a fast exact seek time
    /// to report completion before the next auto-repeat.
    pub fn first_sample(self, playing: bool, now: Instant) -> Option<Duration> {
        (!playing && self.deadline.is_none() && self.awaiting_position(now))
            .then_some(MIN_PREVIEW_GAP)
    }

    /// Early release or timer. Only a pending preview needs an exact seek.
    pub fn settle(mut self, now: Instant) -> Option<Self> {
        self.deadline.take()?;
        self.dispatched = now;
        Some(self)
    }
}

pub fn bounded_position(seconds: f64, duration: f64) -> f64 {
    if !seconds.is_finite() {
        seconds
    } else if duration > 0. {
        seconds.clamp(0., duration)
    } else {
        seconds.max(0.)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feedback_and_cadence_control_preview_and_settle() {
        let t = Instant::now();
        let (mut first, mode) = KeySeek::next(None, 1., 5., 80., t);
        assert_eq!(mode, Mode::Exact);
        let repeat =
            |last, ms| KeySeek::next(Some(last), 0., 5., 80., t + Duration::from_millis(ms));
        first.observe_restart(1.);
        assert!(first.awaiting_position(t + Duration::from_millis(550)));
        assert!(!first.awaiting_position(t + Duration::from_secs(2)));
        assert!(first.defer_clock(t, false));
        assert!(!first.defer_clock(t, true));
        assert!(!first.defer_clock(t + BURST, false));
        let (slow, mode) = repeat(first, 75);
        assert_eq!(mode, Mode::Preview);
        assert!(slow.defer_clock(t + Duration::from_millis(90), true));
        assert!(slow.deadline > repeat(first, 40).0.deadline);
        let (rapid, mode) = repeat(slow, 85);
        assert_eq!(mode, Mode::Coalesce);
        assert_eq!(rapid.target, 16.);
        assert_eq!(repeat(rapid, 110).1, Mode::Preview);
        first.observe_restart(6.);
        assert!(!first.awaiting_position(t));
        assert!(!first.defer_clock(t, false));
        assert_eq!(repeat(first, 75).1, Mode::ContinueExact);
        assert_eq!(repeat(first, 300).1, Mode::Exact);
        assert_eq!(repeat(first, 300).0.target, 5.);
    }

    #[test]
    fn reverse_release_and_late_restart_settle_once() {
        let t = Instant::now();
        let at = |ms| t + Duration::from_millis(ms);
        let (first, _) = KeySeek::next(None, 12., 5., 60., t);
        assert_eq!(first.first_sample(false, t), Some(MIN_PREVIEW_GAP));
        assert_eq!(first.first_sample(true, t), None);
        let (mut second, mode) = KeySeek::next(Some(first), 12., 5., 60., at(35));
        assert_eq!(mode, Mode::Preview);
        second.observe_restart(first.target());
        assert!(second.first_sample(false, at(36)).is_none());
        let (last, mode) = KeySeek::next(Some(second), 0., -2., 60., at(45));
        assert_eq!(mode, Mode::Coalesce);
        assert_eq!(last.target(), 20.);
        let mut settled = last.settle(at(50)).unwrap();
        assert!(settled.settle(at(80)).is_none());
        settled.observe_restart(22.);
        assert!(settled.awaiting_position(at(100)));
        settled.observe_restart(20.);
        assert!(!settled.awaiting_position(at(101)));
    }

    #[test]
    fn boundaries_and_new_timelines_do_not_inherit_preview_targets() {
        let t = Instant::now();
        let (start, _) = KeySeek::next(None, 1., -5., 60., t);
        assert_eq!(start.target(), 0.);
        let (next, mode) = KeySeek::next(Some(start), 1., 5., 60., t + MIN_PREVIEW_GAP);
        assert_eq!((next.target(), mode), (5., Mode::Preview));
        let (end, mode) = KeySeek::next(Some(next), 1., 60., 60., t + BURST);
        assert_eq!((end.target(), mode), (60., Mode::ContinueExact));
        assert!(end.deadline().is_none());
        assert_eq!(
            KeySeek::next(Some(end), 2., -5., 60., t + BURST).0.target(),
            55.
        );
        assert_eq!(KeySeek::next(None, 2., 5., 0., t + BURST).0.target(), 7.);
        assert!(bounded_position(f64::NAN, 60.).is_nan());
        assert_eq!(bounded_position(10., f64::NAN), 10.);
    }
}
