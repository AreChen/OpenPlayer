//! Playback decisions shared by the desktop controller and headless tests.

pub mod key_seek;
mod queue;
use openplayer_media::ClockSample;
pub use queue::PlaybackQueue;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug)]
pub struct PlaybackClock {
    pub position: Option<f64>,
    pub duration: f64,
    pub playing: bool,
    pub advancing: bool,
}

/// User intent after translating a UI interaction, before calling a backend.
#[derive(Debug, PartialEq)]
pub enum PlaybackCommand {
    Open(Vec<String>),
    Append(Vec<String>),
    Select(usize),
    TogglePlayback,
    SetPaused(bool),
    FrameBackward,
    FrameForward,
    Previous,
    Next,
    Stop,
    Restart,
    SeekTo(f64),
    SeekBy(f64),
}

#[derive(Clone, Copy, Debug)]
pub enum Repeat {
    /// Stop at the end of the current item (the historical "off" setting).
    Off,
    /// Continue to the last item in the current round without wrapping.
    Through,
    One,
    All,
}

/// What the controller should do on the first EOF sample for a playback pass.
#[derive(Debug, PartialEq)]
pub enum EndAction {
    Hold,
    Restart,
    Advance(usize),
}

/// State scoped to one media load. Replace it on stop or when changing files.
#[derive(Default)]
pub struct PlaybackSession {
    private: bool,
    ended: bool,
    pending_seek: Option<(f64, Instant)>,
}

impl PlaybackSession {
    /// Start a fresh session using the privacy preference at load time.
    pub fn new(private: bool) -> Self {
        Self {
            private,
            ..Self::default()
        }
    }

    /// Turning off Incognito only applies to future loads.
    pub fn make_private(&mut self) {
        self.private = true;
    }

    pub fn is_private(&self) -> bool {
        self.private
    }

    pub fn ended(&self) -> bool {
        self.ended
    }

    /// Do not repeat a loop action while the backend is still reporting EOF.
    pub fn observe_end(
        &mut self,
        eof: bool,
        mode: Repeat,
        next: Option<usize>,
    ) -> Option<EndAction> {
        let first = eof && !self.ended;
        self.ended = eof;
        first.then(|| match mode {
            Repeat::One => EndAction::Restart,
            Repeat::All => next.map_or(EndAction::Restart, EndAction::Advance),
            Repeat::Through => next.map_or(EndAction::Hold, EndAction::Advance),
            Repeat::Off => EndAction::Hold,
        })
    }

    pub fn seek_requested(&mut self, seconds: f64, now: Instant) {
        self.pending_seek = Some((seconds, now));
    }

    pub fn cancel_seek(&mut self) {
        self.pending_seek = None;
    }

    pub fn seeking(&self) -> bool {
        self.pending_seek.is_some()
    }

    /// The timeline can advance only when the backend is actively playing.
    pub fn clock(&mut self, sample: ClockSample, now: Instant) -> PlaybackClock {
        let playing = !sample.paused && !sample.eof;
        PlaybackClock {
            position: self
                .sample_position(sample.position, now, sample.eof)
                .map(|s| s.max(0.)),
            duration: sample
                .duration
                .filter(|s| s.is_finite())
                .unwrap_or_default()
                .max(0.),
            playing,
            advancing: playing && !sample.buffering && !sample.seeking,
        }
    }

    /// Keep a requested position visible while older backend samples arrive.
    fn sample_position(&mut self, sample: Option<f64>, now: Instant, eof: bool) -> Option<f64> {
        const SETTLE: Duration = Duration::from_millis(450);
        let sample = sample.filter(|time| time.is_finite());
        if let Some((target, requested)) = self.pending_seek {
            let settled = sample.is_some_and(|value| (value - target).abs() < 0.2);
            if !settled && !eof && now.saturating_duration_since(requested) < SETTLE {
                return Some(target);
            }
            self.cancel_seek();
        }
        sample
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_handles_unavailable_stream_timing_and_stalls() {
        let mut session = PlaybackSession::default();
        let now = Instant::now();
        let mut sample = ClockSample {
            duration: Some(f64::INFINITY),
            position: Some(f64::NAN),
            buffering: true,
            ..Default::default()
        };
        let stalled = session.clock(sample, now);
        assert!(stalled.playing && !stalled.advancing);
        assert_eq!(stalled.duration, 0.);
        assert_eq!(stalled.position, None);
        sample.buffering = false;
        sample.position = Some(-1.);
        let ready = session.clock(sample, now);
        assert!(ready.advancing);
        assert_eq!(ready.position, Some(0.));
        sample.seeking = true;
        assert!(!session.clock(sample, now).advancing);
        sample.paused = true;
        assert!(!session.clock(sample, now).playing);
        sample.paused = false;
        sample.eof = true;
        assert!(!session.clock(sample, now).playing);
    }

    #[test]
    fn repeated_eof_advances_only_once_per_pass() {
        let mut session = PlaybackSession::default();
        assert_eq!(
            session.observe_end(true, Repeat::All, Some(0)),
            Some(EndAction::Advance(0))
        );
        assert_eq!(session.observe_end(true, Repeat::All, Some(0)), None);
        assert_eq!(session.observe_end(false, Repeat::All, None), None);
        assert_eq!(
            session.observe_end(true, Repeat::All, None),
            Some(EndAction::Restart)
        );
        session.observe_end(false, Repeat::One, None);
        assert_eq!(
            session.observe_end(true, Repeat::One, Some(1)),
            Some(EndAction::Restart)
        );
        session.observe_end(false, Repeat::Off, None);
        assert_eq!(
            session.observe_end(true, Repeat::Off, Some(1)),
            Some(EndAction::Hold)
        );
        session.observe_end(false, Repeat::Through, None);
        assert_eq!(
            session.observe_end(true, Repeat::Through, Some(1)),
            Some(EndAction::Advance(1))
        );
        session.observe_end(false, Repeat::Through, None);
        assert_eq!(
            session.observe_end(true, Repeat::Through, None),
            Some(EndAction::Hold)
        );
    }

    #[test]
    fn latest_seek_wins_until_settled_or_timed_out() {
        let mut session = PlaybackSession::default();
        let now = Instant::now();
        session.seek_requested(20., now);
        session.seek_requested(70., now);
        assert_eq!(session.sample_position(Some(20.), now, false), Some(70.));
        assert_eq!(session.sample_position(Some(69.9), now, false), Some(69.9));
        assert!(!session.seeking());
        session.seek_requested(90., now);
        assert_eq!(
            session.sample_position(Some(75.), now + Duration::from_millis(450), false),
            Some(75.)
        );
        assert!(!session.seeking());
        session.seek_requested(110., now);
        assert_eq!(session.sample_position(Some(100.), now, true), Some(100.));
        assert!(!session.seeking());
    }
}
