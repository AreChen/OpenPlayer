use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct SourcePacing {
    next_due: Option<Instant>,
    last_source: Option<Instant>,
    pressure: bool,
    deferred: Option<Instant>,
}

impl SourcePacing {
    pub(super) fn due(&self, now: Instant) -> bool {
        // Allow sub-millisecond scheduling jitter without losing a whole input frame.
        self.next_due
            .is_none_or(|due| now + Duration::from_millis(1) >= due)
    }

    pub(super) fn presented(&mut self, now: Instant, limit: Option<Duration>) {
        // A retry on the next compositor tick must not shift the NR sampling grid.
        let admitted = self.deferred.take().unwrap_or(now);
        self.next_due = limit.map(|interval| {
            self.next_due
                .filter(|due| admitted < *due + interval)
                .unwrap_or(admitted)
                + interval
        });
        self.last_source = Some(now);
        self.pressure = false;
    }

    pub(super) fn blocked(&mut self) {
        self.pressure = true;
    }

    pub(super) fn retrying(&self) -> bool {
        self.deferred.is_some()
    }

    /// Keep at most one pending mpv update, for a single compositor retry.
    pub(super) fn defer_once(&mut self, now: Instant, eligible: bool) -> bool {
        if self.deferred.take().is_some() || !eligible {
            return false;
        }
        self.deferred = Some(now);
        true
    }

    pub(super) fn missed_deadline(&self, now: Instant, frame_interval: Duration) -> bool {
        self.pressure
            && self.last_source.is_some_and(|last| {
                now.saturating_duration_since(last) > frame_interval.saturating_mul(2)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_retry_preserves_the_original_nr_deadline_and_never_builds_a_queue() {
        let mut pacing = SourcePacing::default();
        let start = Instant::now();
        let next_tick = start + Duration::from_millis(16);
        let interval = Duration::from_secs_f64(1. / 15.);
        assert!(pacing.defer_once(start, true));
        assert!(pacing.retrying());
        pacing.presented(next_tick, Some(interval));
        assert!(!pacing.retrying());
        assert!(!pacing.due(start + interval / 2));
        assert!(pacing.due(start + interval));
        assert!(pacing.defer_once(start + interval, true));
        assert!(!pacing.defer_once(next_tick + interval, true));
        assert!(!pacing.retrying());
        assert!(!pacing.defer_once(next_tick + interval, false));
    }
}
