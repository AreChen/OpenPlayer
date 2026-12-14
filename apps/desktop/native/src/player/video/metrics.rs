//! A one-second window. The provider reports generated frames, while only
//! DXGI reports the presentation count. Never substitute one for the other.
use openplayer_video_effects::GpuTimes;
use std::time::{Duration, Instant};
use windows::{
    Win32::Graphics::Dxgi::{DXGI_FRAME_STATISTICS, IDXGISwapChain1},
    core::Interface,
};

#[derive(Default, Clone, Copy)]
struct Counts {
    source: u32,
    submissions: u32,
    nr: u32,
    generated: u32,
    skipped: u32,
    limited: u32,
    late: u32,
    blocked: u32,
    backpressure: Duration,
    present: Duration,
}
pub(super) struct Metrics {
    chain: usize,
    start: Instant,
    last: Instant,
    first: Option<u32>,
    blocked_since: Option<Instant>,
    counts: Counts,
    pub(super) times: GpuTimes,
    pub(super) extent: [u32; 2],
    pub(super) output: Option<Report>,
}

#[derive(Clone, Copy)]
pub(in crate::player) struct Report {
    data: Counts,
    seconds: f64,
    dxgi: Option<f64>,
    times: GpuTimes,
    extent: [u32; 2],
}

fn statistic(chain: &IDXGISwapChain1) -> Option<u32> {
    let mut stats = DXGI_FRAME_STATISTICS::default();
    unsafe { chain.GetFrameStatistics(&mut stats) }.ok()?;
    Some(stats.PresentCount)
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
            times: GpuTimes::default(),
            extent: [0; 2],
            output: None,
        }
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
        chain: &IDXGISwapChain1,
        source: bool,
        nr: bool,
        extra: u32,
        late: bool,
        present: Duration,
    ) {
        let id = chain.as_raw() as usize;
        let now = Instant::now();
        if id != self.chain || now.duration_since(self.last) > Duration::from_secs(2) {
            self.chain = id;
            self.first = statistic(chain);
            self.start = now;
            self.last = now;
            self.blocked_since = None;
            self.counts = Counts::default();
            self.output = None;
            return;
        }
        self.last = now;
        if let Some(since) = self.blocked_since.take() {
            self.counts.backpressure +=
                now.saturating_duration_since(since).saturating_sub(present);
        }
        self.counts.source += source as u32;
        self.counts.submissions += 1;
        self.counts.nr += nr as u32;
        self.counts.generated += extra;
        self.counts.late += late as u32;
        self.counts.present += present;
        let seconds = now.duration_since(self.start).as_secs_f64();
        if seconds >= 1. {
            let last = statistic(chain);
            self.output = Some(Report {
                data: std::mem::take(&mut self.counts),
                seconds,
                dxgi: delta(self.first, last, seconds),
                times: self.times,
                extent: self.extent,
            });
            self.first = last;
            self.start = now;
        }
    }
}

impl Report {
    pub(in crate::player) fn lines(&self, zh: bool) -> [String; 5] {
        let d = self.data;
        let rate = |x: u32| x as f64 / self.seconds;
        let number = |n: Option<f64>| n.map_or_else(|| "—".into(), |x| format!("{x:.1}"));
        let [w, h] = self.extent;
        let labels = if zh {
            [
                "输入",
                "生成",
                "提交",
                "限帧",
                "跳过",
                "迟到",
                "队列受阻",
                "次",
                "拷贝",
                "呈现队列",
            ]
        } else {
            [
                "Input",
                "Generated",
                "Submit",
                "Capped",
                "Skipped",
                "Late",
                "Backpressure",
                "polls",
                "Copy",
                "Present queue",
            ]
        };
        let [
            input,
            generated,
            submit,
            cap,
            skip,
            late,
            wait,
            polls,
            copy,
            queue,
        ] = labels;
        [
            format!(
                "{w}×{h}   {input} {:.1}   NR {:.1}   {generated} +{:.1} fps",
                rate(d.source),
                rate(d.nr),
                rate(d.generated)
            ),
            format!(
                "{submit} {:.1}   DXGI {} fps   CPU {:.2} ms",
                rate(d.submissions),
                number(self.dxgi),
                d.present.as_secs_f64() * 1000. / f64::from(d.submissions.max(1))
            ),
            format!(
                "GPU · {copy} {}   NR {}   {queue} {} ms",
                number(self.times.transfer),
                number(self.times.nr),
                number(self.times.presentation)
            ),
            format!(
                "{wait} {} {polls} · {:.1} ms",
                d.blocked,
                d.backpressure.as_secs_f64() * 1000.
            ),
            format!(
                "{cap} {}   {skip} {}   {late} {}   · {:.1} s",
                d.limited, d.skipped, d.late, self.seconds
            ),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_invented_display_cadence() {
        assert_eq!(delta(None, Some(60), 1.), None);
        assert_eq!(delta(Some(5), Some(5), 1.), None);
        assert_eq!(delta(Some(70), Some(2), 1.), None);
        assert_eq!(delta(Some(u32::MAX - 1), Some(2), 1.), Some(4.));
    }
}
