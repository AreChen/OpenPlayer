//! D3D11 drivers can keep a large pool of write-combined upload buffers
//! after decoding up to a seek target, or keep render targets at old sizes.
//! Release idle capacity once after the burst, never on a periodic timer.
use openplayer_backend_mpv::isolated::Change;
use std::time::{Duration, Instant};

const SETTLE: Duration = Duration::from_millis(900);
const COOLDOWN: Duration = Duration::from_secs(3);

#[derive(Default)]
pub(super) struct Reclamation {
    phase: Phase,
    earliest: Option<Instant>,
}

#[derive(Default)]
enum Phase {
    #[default]
    Inactive,
    AwaitingDraw,
    Settling(Instant),
}

impl Reclamation {
    /// Use actual decoder events, including automatic seeks. A long seek can
    /// take longer than SETTLE, so allow a fresh interval after the restart.
    pub(super) fn observe(&mut self, changes: &[Change]) {
        if changes.iter().any(|event| match event {
            Change::Seek | Change::Loaded | Change::Video => true,
            Change::Restart => !matches!(self.phase, Phase::Inactive),
            _ => false,
        }) {
            self.changed();
        }
    }

    pub(super) fn changed(&mut self) {
        self.phase = Phase::AwaitingDraw;
    }

    #[inline]
    pub(super) fn due(&mut self, idle: bool) -> bool {
        if matches!(self.phase, Phase::Inactive) {
            return false;
        }
        // Idle is sent once after the UI has already coalesced all input.
        // The last paused frame may otherwise stay on screen indefinitely.
        if idle {
            self.phase = Phase::Inactive;
            return true;
        }
        self.after_draw(Instant::now())
    }

    fn after_draw(&mut self, now: Instant) -> bool {
        match self.phase {
            // A long seek can exhaust the delay before the first new frame.
            // Start the settling interval on successful output instead.
            Phase::AwaitingDraw => {
                let settled = now + SETTLE;
                self.phase = Phase::Settling(self.earliest.map_or(settled, |t| t.max(settled)));
            }
            Phase::Settling(deadline) if now >= deadline => {
                self.phase = Phase::Inactive;
                self.earliest = Some(now + COOLDOWN);
                return true;
            }
            _ => {}
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_relevant_events_arm_cleanup_and_paused_seeks_can_finish() {
        let mut state = Reclamation::default();
        state.observe(&[Change::Audio, Change::Restart]);
        assert!(!state.due(true));
        state.observe(&[Change::Seek, Change::Restart]);
        assert!(!state.due(false));
        assert!(state.due(true));
        assert!(!state.due(true));
        assert!(!state.after_draw(Instant::now() + COOLDOWN));
    }

    #[test]
    fn slow_seek_does_not_trim_on_the_first_output_frame() {
        let mut state = Reclamation::default();
        state.observe(&[Change::Seek]);
        let first_frame = Instant::now() + Duration::from_secs(5);
        assert!(!state.after_draw(first_frame));
        assert!(!state.after_draw(first_frame + SETTLE / 2));
        assert!(state.after_draw(first_frame + SETTLE));
        state.observe(&[Change::Seek]);
        assert!(state.due(true));
        assert!(!state.due(false));
    }

    #[test]
    fn coalesces_resize_and_seek_bursts_without_polling_during_steady_playback() {
        let mut state = Reclamation::default();
        let start = Instant::now();
        assert!(!state.due(false));
        for i in 0..60 {
            let now = start + Duration::from_millis(i * 50);
            state.changed();
            assert!(!state.after_draw(now));
        }
        let settled = start + Duration::from_millis(2950) + SETTLE;
        assert!(!state.after_draw(settled - Duration::from_millis(1)));
        assert!(state.after_draw(settled));
        assert!(!state.after_draw(settled + 10 * COOLDOWN));
    }

    #[test]
    fn rate_limit_defers_but_does_not_forget_a_second_seek() {
        let mut state = Reclamation::default();
        let start = Instant::now();
        state.changed();
        assert!(!state.after_draw(start));
        let first = start + SETTLE;
        assert!(state.after_draw(first));
        state.changed();
        assert!(!state.after_draw(first + Duration::from_secs(1)));
        assert!(!state.after_draw(first + Duration::from_secs(1) + SETTLE));
        assert!(state.after_draw(first + COOLDOWN));
        assert!(!state.after_draw(first + COOLDOWN));
    }
}
