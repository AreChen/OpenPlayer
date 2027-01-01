//! A bounded per-window record of successful source-frame handoffs. This never
//! estimates display refresh. Generated frames and repeats have separate counters.
use std::time::{Duration, Instant};

const CAPACITY: usize = 512;
const WINDOW: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug)]
pub struct SubmissionSample {
    pub intervals: usize,
    pub span: Duration,
    pub fps: f64,
    pub p95: Duration,
    pub p99: Duration,
    /// Counters since this window began continuous observation of the current
    /// timeline. They are independent of the sliding frame-interval window.
    pub handoffs: u64,
    pub generated: Option<u64>,
    pub repeats: Option<u64>,
    pub overwritten: Option<u64>,
}

/// UI-thread owned. A closed meter has no heap allocation or clock reads.
#[derive(Default)]
pub struct SubmissionMeter(Option<Box<Recent>>);

struct Recent {
    timeline: u64,
    at: [Instant; CAPACITY],
    next: usize,
    count: usize,
    handoffs: u64,
    generated: u64,
    repeats: u64,
    initial_overwrites: Option<u64>,
    overwrites: Option<u64>,
}

impl SubmissionMeter {
    pub fn enable(&mut self, timeline: Option<u64>) {
        let Some(timeline) = timeline else {
            self.0 = None;
            return;
        };
        let state = self.0.get_or_insert_with(|| {
            Box::new(Recent {
                timeline,
                at: [Instant::now(); CAPACITY],
                next: 0,
                count: 0,
                handoffs: 0,
                generated: 0,
                repeats: 0,
                initial_overwrites: None,
                overwrites: None,
            })
        });
        if state.timeline != timeline {
            state.timeline = timeline;
            state.count = 0;
            state.handoffs = 0;
            state.generated = 0;
            state.repeats = 0;
            state.initial_overwrites = None;
            state.overwrites = None;
        }
    }

    #[inline]
    pub fn submitted(&mut self) {
        if let Some(state) = self.0.as_mut() {
            state.push(Instant::now());
        }
    }

    /// An OS compositor may show the same picture again. Only count explicit
    /// repeat requests from the presentation API, never inferred duplicates.
    pub fn repeated(&mut self) {
        if let Some(state) = self.0.as_mut() {
            state.repeats = state.repeats.saturating_add(1);
        }
    }

    pub fn generated(&mut self, count: u32) {
        if let Some(state) = self.0.as_mut() {
            state.generated = state.generated.saturating_add(u64::from(count));
        }
    }

    /// Read the producer counter together with the delivered frame. No new
    /// synchronization with the decoding thread is needed for diagnostics.
    #[inline]
    pub fn delivered(&mut self, overwritten: u64) {
        if let Some(state) = self.0.as_mut() {
            let initial = *state.initial_overwrites.get_or_insert(overwritten);
            state.overwrites = overwritten.checked_sub(initial);
            state.push(Instant::now());
        }
    }

    /// Called only at the low-frequency snapshot boundary. No actor holds a
    /// render lock while sorting or waiting for a consumer.
    pub fn sample(&self, now: Instant) -> Option<SubmissionSample> {
        let r = self.0.as_deref()?;
        let mut gaps = [Duration::ZERO; CAPACITY - 1];
        let mut span = Duration::ZERO;
        let mut n = 0;
        let mut prev = r.at[(r.next + CAPACITY - 1) % CAPACITY];
        if now.saturating_duration_since(prev) > WINDOW {
            return None;
        }
        for i in 1..r.count {
            let at = r.at[(r.next + CAPACITY - 1 - i) % CAPACITY];
            if now.saturating_duration_since(at) > WINDOW {
                break;
            }
            let gap = prev.saturating_duration_since(at);
            gaps[n] = gap;
            span += gap;
            n += 1;
            prev = at;
        }
        if n < 2 || span.is_zero() {
            return None;
        }
        let gaps = &mut gaps[..n];
        gaps.sort_unstable();
        let quantile = |pct: usize| gaps[(n * pct).div_ceil(100) - 1];
        Some(SubmissionSample {
            intervals: n,
            span,
            fps: n as f64 / span.as_secs_f64(),
            p95: quantile(95),
            p99: quantile(99),
            handoffs: r.handoffs,
            generated: r.initial_overwrites.is_none().then_some(r.generated),
            repeats: r.initial_overwrites.is_none().then_some(r.repeats),
            overwritten: r.overwrites,
        })
    }
}

impl Recent {
    fn push(&mut self, at: Instant) {
        self.handoffs = self.handoffs.saturating_add(1);
        self.at[self.next] = at;
        self.next = (self.next + 1) % CAPACITY;
        self.count = (self.count + 1).min(CAPACITY);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_cross_seek_pause_or_inactive_history() {
        let mut m = SubmissionMeter::default();
        m.submitted();
        assert!(m.0.is_none());
        let t = Instant::now();
        m.enable(Some(1));
        for i in 0..=100 {
            m.0.as_mut()
                .unwrap()
                .push(t + Duration::from_millis(i * 20));
        }
        m.generated(7);
        m.repeated();
        let s = m.sample(t + WINDOW).unwrap();
        assert_eq!(
            (s.handoffs, s.generated, s.repeats, s.overwritten),
            (101, Some(7), Some(1), None)
        );
        assert_eq!(s.fps, 50.);
        assert_eq!(s.p95, Duration::from_millis(20));
        assert!(m.sample(t + WINDOW * 3).is_none());
        m.enable(Some(2));
        assert!(m.sample(t + WINDOW).is_none());
        m.enable(None);
        assert!(m.0.is_none());
    }
    #[test]
    fn mailbox_counters_start_here_and_do_not_assume_no_repeats() {
        let mut m = SubmissionMeter::default();
        for (epoch, origin) in [(1, 10), (2, 400)] {
            m.enable(Some(epoch));
            m.delivered(origin);
            m.delivered(origin + 2);
            m.delivered(origin + 3);
            let t = Instant::now();
            // Deterministic even for clocks whose resolution exceeds one push.
            m.0.as_mut().unwrap().push(t + Duration::from_millis(10));
            let s = m.sample(t + Duration::from_millis(10)).unwrap();
            assert_eq!(
                (s.handoffs, s.generated, s.repeats, s.overwritten),
                (4, None, None, Some(3))
            );
        }
    }
    #[test]
    fn bounded_at_high_fps_and_nearest_rank_percentiles() {
        let mut m = SubmissionMeter::default();
        let t = Instant::now();
        m.enable(Some(3));
        let r = m.0.as_mut().unwrap();
        for i in 0..1024 {
            r.push(t + Duration::from_millis(i));
        }
        for i in 1..=8 {
            r.push(t + Duration::from_millis(1023 + i * 10));
        }
        let sample = m.sample(t + Duration::from_millis(1103)).unwrap();
        assert_eq!(sample.intervals, CAPACITY - 1);
        assert_eq!((sample.p95.as_millis(), sample.p99.as_millis()), (1, 10));
        assert_eq!(sample.span.as_millis(), 583);
    }
}
