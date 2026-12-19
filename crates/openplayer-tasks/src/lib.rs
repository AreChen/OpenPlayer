//! Shared admission policy for non-interactive work in the player process.
//! No worker or timer lives here. Readers sample at safe batch boundaries.
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
use std::time::Duration;

pub static BACKGROUND: Budget = Budget(AtomicU8::new(0));

pub struct Budget(AtomicU8);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Load {
    Idle,
    Playing,
    Contended,
}

impl Budget {
    // One foreground player per process. A late UI tick holds the lower budget
    // for several healthy samples to avoid oscillation on variable refresh displays.
    pub fn observe(&self, playing: bool, late: bool) {
        let next = match (playing, late) {
            (false, _) => 0,
            (true, true) => 5,
            (true, false) => self.0.load(Relaxed).saturating_sub(1).max(1),
        };
        self.0.store(next, Relaxed);
    }

    pub fn load(&self) -> Load {
        match self.0.load(Relaxed) {
            0 => Load::Idle,
            1 => Load::Playing,
            _ => Load::Contended,
        }
    }
}

impl Load {
    pub fn preview_workers(self, maximum: usize) -> usize {
        match self {
            Self::Idle => maximum,
            Self::Playing => maximum.min(2),
            Self::Contended => maximum.min(1),
        }
    }

    pub fn artwork_workers(self) -> usize {
        match self {
            Self::Idle => 4,
            Self::Playing => 2,
            Self::Contended => 1,
        }
    }

    pub fn scan_delay(self, processed: usize) -> Duration {
        if processed == 0 {
            return Duration::ZERO;
        }
        match self {
            Self::Playing if processed.is_multiple_of(64) => Duration::from_millis(4),
            Self::Contended if processed.is_multiple_of(32) => Duration::from_millis(12),
            _ => Duration::ZERO,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn changes_admission_during_existing_work_and_restores_after_pause() {
        let budget = Budget(AtomicU8::new(0));
        assert_eq!(budget.load().preview_workers(3), 3);
        budget.observe(true, false);
        assert_eq!(budget.load().preview_workers(3), 2);
        assert!(!budget.load().scan_delay(64).is_zero());
        budget.observe(true, true);
        assert_eq!(budget.load().artwork_workers(), 1);
        for _ in 0..3 {
            budget.observe(true, false);
            assert_eq!(budget.load(), Load::Contended);
        }
        budget.observe(true, false);
        assert_eq!(budget.load(), Load::Playing);
        budget.observe(false, true);
        assert_eq!(budget.load().artwork_workers(), 4);
        assert!(budget.load().scan_delay(64).is_zero());
    }
}
