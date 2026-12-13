//! Optional DirectComposition observations, separate from the application's
//! submissions. DXGI statistics are not available on every display path.
use std::time::{Duration, Instant};
use windows::{
    Win32::Graphics::Dxgi::{DXGI_FRAME_STATISTICS, IDXGISwapChain1},
    core::Interface,
};

#[derive(Default)]
pub struct Cadence(Option<Sample>);

struct Sample {
    chain: usize,
    start: Instant,
    first: Option<DXGI_FRAME_STATISTICS>,
    last: Instant,
    max_gap: Duration,
    intervals: u32,
}

impl Cadence {
    pub fn from_environment() -> Option<Self> {
        std::env::var_os("OPENPLAYER_XEMFG_TRACE")
            .is_some_and(|v| v == "1")
            .then(Self::default)
    }

    pub fn submitted(&mut self, chain: &IDXGISwapChain1) {
        let now = Instant::now();
        let id = chain.as_raw() as usize;
        if self
            .0
            .as_ref()
            .is_none_or(|s| s.chain != id || now.duration_since(s.last) > Duration::from_secs(1))
        {
            self.0 = Some(Sample {
                chain: id,
                start: now,
                first: statistics(chain),
                last: now,
                max_gap: Duration::ZERO,
                intervals: 0,
            });
            return;
        }
        let sample = self.0.as_mut().unwrap();
        sample.max_gap = sample.max_gap.max(now.duration_since(sample.last));
        sample.last = now;
        sample.intervals += 1;
        let elapsed = now.duration_since(sample.start);
        if elapsed < Duration::from_secs(2) {
            return;
        }
        let stats = statistics(chain);
        let delta = sample.first.zip(stats).and_then(|(first, last)| {
            let presents = last.PresentCount.wrapping_sub(first.PresentCount);
            let refreshes = last
                .PresentRefreshCount
                .wrapping_sub(first.PresentRefreshCount);
            (presents < 100_000 && refreshes < 100_000 && refreshes > 0)
                .then_some((presents, refreshes))
        });
        let seconds = elapsed.as_secs_f64();
        let dxgi = delta.map_or_else(
            || "unavailable".to_owned(),
            |(count, refreshes)| {
                format!(
                    "{:.1}/s over {refreshes} refreshes",
                    f64::from(count) / seconds
                )
            },
        );
        eprintln!(
            "Video cadence: {:.1} submissions/s, mean {:.2} ms, longest {:.2?}, DXGI presents {dxgi}",
            f64::from(sample.intervals) / seconds,
            seconds * 1000. / f64::from(sample.intervals),
            sample.max_gap
        );
        *sample = Sample {
            chain: id,
            start: now,
            first: stats,
            last: now,
            max_gap: Duration::ZERO,
            intervals: 0,
        };
    }
}

fn statistics(chain: &IDXGISwapChain1) -> Option<DXGI_FRAME_STATISTICS> {
    let mut stats = DXGI_FRAME_STATISTICS::default();
    unsafe { chain.GetFrameStatistics(&mut stats) }.ok()?;
    Some(stats)
}
