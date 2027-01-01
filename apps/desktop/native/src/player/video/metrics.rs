//! A one-second window. The provider reports generated frames, while only
//! DXGI reports the presentation count. Never substitute one for the other.
mod stages;
use serde::Serialize;
pub(in crate::player) use stages::finish_render_benchmark;
pub(super) use stages::{Frame, Mode, benchmark_enabled};
use std::time::{Duration, Instant};
use windows::Win32::Graphics::Dxgi::{DXGI_FRAME_STATISTICS, IDXGISwapChain1};

#[derive(Default, Clone, Copy, Serialize)]
struct Counts {
    source: u32,
    submissions: u32,
    nr: u32,
    generated: u32,
    skipped: u32,
    limited: u32,
    late: u32,
    blocked: u32,
    retry: u32,
    repeated: u32,
    #[serde(skip)]
    backpressure: Duration,
    #[serde(skip)]
    present: Duration,
}
pub(super) struct Metrics {
    chain: usize,
    start: Instant,
    last: Instant,
    first: Option<u32>,
    blocked_since: Option<Instant>,
    counts: Counts,
    samples: stages::Samples,
    mode: Option<Mode>,
    case: Option<&'static str>,
    pub(super) output: Option<Report>,
    rows: std::cell::OnceCell<[DisplayRow; 12]>,
}

#[derive(Clone, Copy, Serialize)]
pub(in crate::player) struct Report {
    #[serde(flatten)]
    data: Counts,
    #[serde(flatten)]
    mode: Mode,
    case: Option<&'static str>,
    seconds: f64,
    dxgi: Option<f64>,
    wall_ms: stages::Wall<Option<stages::Quantiles>>,
    gpu_ms: stages::Gpu,
}

pub(super) fn sample(chain: &IDXGISwapChain1) -> Option<DXGI_FRAME_STATISTICS> {
    let mut stats = DXGI_FRAME_STATISTICS::default();
    unsafe { chain.GetFrameStatistics(&mut stats) }
        .ok()
        .map(|_| stats)
}
fn delta(first: Option<u32>, last: Option<u32>, seconds: f64) -> Option<f64> {
    let n = last?.wrapping_sub(first?);
    let fps = n as f64 / seconds;
    (n > 0 && fps <= 2000.).then_some(fps)
}
impl Metrics {
    pub(super) fn new() -> Self {
        let start = Instant::now();
        Self {
            chain: 0,
            start,
            last: start,
            first: None,
            blocked_since: None,
            counts: Counts::default(),
            samples: stages::Samples::new(),
            mode: None,
            case: None,
            output: None,
            rows: Default::default(),
        }
    }
    pub(super) fn rows(&self) -> Option<&[DisplayRow]> {
        // GPUI may redraw several times between samples. Format once, only
        // when the overlay is visible, and share the resulting text on redraw.
        let output = self.output.as_ref()?;
        Some(self.rows.get_or_init(|| {
            output
                .rows()
                .map(|row| row.map(|(key, text)| (key, text.into())))
        }))
    }
    #[cfg(test)]
    pub(super) fn set_case(&mut self, name: Option<&'static str>) {
        self.case = name;
        self.mode = None;
    }
    pub(super) fn retry(&mut self) {
        self.counts.retry += 1;
    }
    pub(super) fn repeated(&mut self) {
        self.counts.repeated += 1;
    }
    pub(super) fn blocked(&mut self, now: Instant) {
        self.counts.blocked += 1;
        self.blocked_since.get_or_insert(now);
    }
    pub(super) fn skipped(&mut self, limited: bool) {
        if limited {
            self.counts.limited += 1;
        } else {
            self.counts.skipped += 1;
        }
    }
    pub(super) fn submitted(
        &mut self,
        (id, stats): (usize, impl FnOnce() -> Option<DXGI_FRAME_STATISTICS>),
        source: bool,
        nr: bool,
        extra: u32,
        late: bool,
        sample: stages::Submission,
    ) {
        let statistic = || stats().map(|s| s.PresentCount);
        let now = Instant::now();
        let mode = sample.mode;
        if id != self.chain
            || self.mode != Some(mode)
            || now.duration_since(self.last) > Duration::from_secs(2)
        {
            self.chain = id;
            self.mode = Some(mode);
            self.first = statistic();
            self.start = now;
            self.last = now;
            self.blocked_since = None;
            self.counts = Counts::default();
            self.samples.clear();
            self.output = None;
            self.rows.take();
            return;
        }
        self.last = now;
        // Time between the first busy response and a successful Prepare.
        // This includes yielding to GPUI, not just time spent on the CPU.
        let wait = self
            .blocked_since
            .take()
            .map(|since| sample.ready.saturating_duration_since(since));
        self.counts.backpressure += wait.unwrap_or_default();
        self.counts.source += source as u32;
        self.counts.submissions += 1;
        self.counts.nr += nr as u32;
        self.counts.generated += extra;
        self.counts.late += late as u32;
        self.counts.present += sample.present;
        self.samples.record(sample, wait);
        let seconds = now.duration_since(self.start).as_secs_f64();
        if seconds >= 1. {
            let last = statistic();
            let (wall_ms, gpu_ms) = self.samples.summarize();
            self.samples.clear();
            let report = Report {
                data: std::mem::take(&mut self.counts),
                mode,
                case: self.case,
                seconds,
                dxgi: delta(self.first, last, seconds),
                wall_ms,
                gpu_ms,
            };
            stages::record(report);
            self.output = Some(report);
            self.rows.take();
            self.first = last;
            self.start = now;
        }
    }
}

type Row = [(&'static str, String); 2];
pub(in crate::player) type DisplayRow = [(&'static str, gpui::SharedString); 2];

impl Report {
    pub(in crate::player) fn rows(&self) -> [Row; 12] {
        let d = self.data;
        let rate = |x: u32| format!("{:.1} fps", f64::from(x) / self.seconds);
        let ms = |value: Option<f64>| value.map_or_else(|| "—".into(), |t| format!("{t:.2} ms"));
        let (w, h) = (self.mode.width, self.mode.height);
        let median = |v: Option<stages::Quantiles>| ms(v.map(|q| q.p50));
        let p95 = |v: Option<stages::Quantiles>| ms(v.map(|q| q.p95));
        let p99 = |v: Option<stages::Quantiles>| ms(v.map(|q| q.p99));
        let cpu_ms = d.present.as_secs_f64() * 1000. / f64::from(d.submissions.max(1));
        [
            [
                ("monitor.input", rate(d.source)),
                ("monitor.target", format!("{w}×{h}")),
            ],
            [
                ("monitor.submitted", rate(d.submissions)),
                (
                    "monitor.dxgi",
                    self.dxgi
                        .map_or_else(|| "—".into(), |v| format!("{v:.1} fps")),
                ),
            ],
            [
                ("monitor.nr", rate(d.nr)),
                ("monitor.generated", format!("+{}", rate(d.generated))),
            ],
            [
                ("monitor.cpu", ms(Some(cpu_ms))),
                ("monitor.gpu", median(self.gpu_ms.presentation)),
            ],
            [
                ("monitor.copy", median(self.gpu_ms.transfer)),
                ("monitor.nrTime", median(self.gpu_ms.nr)),
            ],
            [
                ("monitor.wall95", p95(self.wall_ms.total)),
                ("monitor.wall99", p99(self.wall_ms.total)),
            ],
            [
                ("monitor.update95", p95(self.wall_ms.update)),
                ("monitor.prepare95", p95(self.wall_ms.prepare)),
            ],
            [
                ("monitor.draw95", p95(self.wall_ms.draw)),
                ("monitor.shared95", p95(self.wall_ms.shared)),
            ],
            [
                ("monitor.present95", p95(self.wall_ms.present)),
                ("monitor.nr95", p95(self.gpu_ms.nr)),
            ],
            [
                ("monitor.retry", d.retry.to_string()),
                ("monitor.wait95", p95(self.wall_ms.wait)),
            ],
            [
                (
                    "monitor.blocked",
                    format!(
                        "{} · {:.1} ms",
                        d.blocked,
                        d.backpressure.as_secs_f64() * 1000.
                    ),
                ),
                ("monitor.window", format!("{:.1} s", self.seconds)),
            ],
            [
                ("monitor.capped", d.limited.to_string()),
                ("monitor.skippedLate", format!("{} / {}", d.skipped, d.late)),
            ],
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_switch_discards_outstanding_wait_and_old_samples() {
        let mut metrics = Metrics::new();
        let mode = Mode {
            path: "enhanced",
            factor: 2,
            nr_limit: Some(15),
            width: 1280,
            height: 720,
        };
        let submit = |metrics: &mut Metrics, mode| {
            let mut frame = Frame::new();
            frame.updated();
            frame.prepared();
            frame.drawn();
            let mut sample = frame.finish(mode);
            sample.gpu.nr = Some(5.);
            metrics.submitted((42, || None), true, true, 1, false, sample);
        };
        submit(&mut metrics, mode);
        submit(&mut metrics, mode);
        metrics.blocked(Instant::now());
        metrics.skipped(false);
        let mode = Mode { factor: 4, ..mode };
        submit(&mut metrics, mode);
        metrics.start -= Duration::from_secs(1);
        metrics.retry();
        submit(&mut metrics, mode);
        let report = serde_json::to_value(metrics.output.unwrap()).unwrap();
        assert_eq!(report["factor"], 4);
        assert_eq!(report["retry"], 1);
        assert_eq!(report["skipped"], 0);
        assert_eq!(report["blocked"], 0);
        assert_eq!(report["submissions"], 1);
        assert_eq!(report["wall_ms"]["draw"]["n"], 1);
        assert!(report["wall_ms"]["wait"].is_null());
        assert_eq!(report["gpu_ms"]["nr"]["n"], 1);
        assert_eq!(report["gpu_ms"]["nr"]["p95"], 5.);
        assert!(report["gpu_ms"]["transfer"].is_null());
    }

    #[test]
    fn presentation_counts_are_requested_only_at_window_boundaries() {
        let mut metrics = Metrics::new();
        let reads = std::cell::Cell::new(0);
        let submit = |metrics: &mut Metrics, chain| {
            let frame = Frame::new().finish(Mode {
                path: "plain",
                factor: 1,
                nr_limit: None,
                width: 1280,
                height: 720,
            });
            let count = || {
                reads.set(reads.get() + 1);
                Some(DXGI_FRAME_STATISTICS {
                    PresentCount: reads.get() * 60,
                    ..Default::default()
                })
            };
            metrics.submitted((chain, count), true, false, 0, false, frame);
        };
        for _ in 0..60 {
            submit(&mut metrics, 7);
        }
        assert_eq!(reads.get(), 1);
        metrics.start -= Duration::from_secs(1);
        submit(&mut metrics, 7);
        assert_eq!(reads.get(), 2);
        let report = metrics.output.unwrap();
        assert_eq!(report.data.submissions, 60);
        assert_eq!(report.dxgi, Some(60. / report.seconds));
        submit(&mut metrics, 8);
        assert_eq!(reads.get(), 3);
        assert!(metrics.output.is_none());
    }

    #[test]
    fn no_invented_display_cadence() {
        assert_eq!(delta(None, Some(60), 1.), None);
        assert_eq!(delta(Some(5), Some(5), 1.), None);
        assert_eq!(delta(Some(70), Some(2), 1.), None);
        assert_eq!(delta(Some(u32::MAX - 1), Some(2), 1.), Some(4.));
    }
}
