//! One scheduling policy for all desktop renderers and decoders.
use super::{Controller, Duration, Instant, Result};

// A held key normally repeats several times within this window. The timeout
// also bounds how long an unconfirmed seek can influence the next gesture.
const BURST: Duration = Duration::from_millis(200);
const MIN_PREVIEW_GAP: Duration = Duration::from_millis(32);

#[derive(PartialEq, Eq, Debug, Clone, Copy)]
pub(super) enum Mode {
    Exact,
    // A continuation already passed the seekability check on this timeline.
    ContinueExact,
    Preview,
    Coalesce,
}

#[derive(Clone, Copy)]
pub(super) struct KeySeek {
    target: f64,
    pressed: Instant,
    dispatched: Instant,
    deadline: Option<Instant>,
    completed: bool,
}

impl KeySeek {
    pub(super) fn awaiting_position(&self, now: Instant) -> bool {
        !self.completed && now.saturating_duration_since(self.dispatched) < Duration::from_secs(2)
    }

    pub(super) fn defer_clock(&self, now: Instant, restarted: bool) -> bool {
        // A synchronous clock query can sit in front of a render request
        // while mpv itself is waiting for that render. Drain events as usual,
        // but don't read a preview's transient time back into the timeline.
        self.deadline.is_some()
            || (!self.completed
                && !restarted
                && now.saturating_duration_since(self.dispatched) < BURST)
    }

    pub(super) fn observe_restart(&mut self, position: f64) {
        // A restart from a superseded seek can still be in the event queue.
        if self.deadline.is_none() && (position - self.target).abs() < 0.2 {
            self.completed = true;
        }
    }

    fn next(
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
            target,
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
}

impl Controller {
    pub(in crate::player) fn first_key_sample(&self) -> Option<Duration> {
        // When paused, the normal sampler may have stopped. Give a fast
        // exact seek a chance to confirm before the next auto-repeat.
        self.key_seek
            .filter(|s| {
                !self.ui.playing && s.deadline.is_none() && s.awaiting_position(Instant::now())
            })
            .map(|_| MIN_PREVIEW_GAP)
    }

    pub(in crate::player) fn key_seek(&mut self, delta: f64, now: Instant) -> Result<bool> {
        if self.ui.audio_only || self.current.as_ref().is_none_or(|m| m.network) {
            self.seek(self.ui.position + delta)?;
            return Ok(false);
        }
        let (mut next, mode) = KeySeek::next(
            self.key_seek,
            self.ui.position,
            delta,
            self.ui.duration,
            now,
        );
        if self.seek_to(next.target, mode)? {
            next.target = self.ui.position;
            self.key_seek = Some(next);
        }
        Ok(self.key_seek_deadline().is_some())
    }

    pub(in crate::player) fn key_seek_deadline(&self) -> Option<Instant> {
        self.key_seek.and_then(|s| s.deadline)
    }

    pub(in crate::player) fn finish_key_seek(&mut self) -> Result<()> {
        if let Some(mut seek) = self.key_seek.take().filter(|s| s.deadline.is_some())
            && self.seek_to(seek.target, Mode::ContinueExact)?
        {
            seek.deadline = None;
            seek.dispatched = Instant::now();
            self.key_seek = Some(seek);
        }
        Ok(())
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
}
