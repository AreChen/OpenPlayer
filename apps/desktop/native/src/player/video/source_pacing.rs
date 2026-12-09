use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct SourcePacing {
    next_due: Option<Instant>,
    last_source: Option<Instant>,
    pressure: bool,
}

impl SourcePacing {
    pub(super) fn due(&self, now: Instant) -> bool {
        // Allow sub-millisecond scheduling jitter without losing a whole input frame.
        self.next_due
            .is_none_or(|due| now + Duration::from_millis(1) >= due)
    }

    pub(super) fn presented(&mut self, now: Instant, limit: Option<Duration>) {
        self.next_due = limit.map(|interval| {
            self.next_due
                .filter(|due| now < *due + interval)
                .unwrap_or(now)
                + interval
        });
        self.last_source = Some(now);
        self.pressure = false;
    }

    pub(super) fn blocked(&mut self) {
        self.pressure = true;
    }

    pub(super) fn missed_deadline(&self, now: Instant, frame_interval: Duration) -> bool {
        self.pressure
            && self.last_source.is_some_and(|last| {
                now.saturating_duration_since(last) > frame_interval.saturating_mul(2)
            })
    }
}
