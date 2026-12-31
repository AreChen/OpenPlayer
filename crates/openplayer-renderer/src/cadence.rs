//! Optional DirectComposition observations, separate from the application's
//! submissions. DXGI statistics are not available on every display path.
use std::{
    io::Write,
    path::PathBuf,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};
use windows::{
    Win32::Graphics::Dxgi::{DXGI_FRAME_STATISTICS, IDXGISwapChain1},
    core::Interface,
};

#[derive(Default)]
pub struct Cadence(Option<Sample>);

// One main window per benchmark process. Only sample new source frames,
// excluding redraws, repeats and synthetic frames. Present returning S_OK
// measures application submission, not a physical display refresh.
static SOURCE_TIMINGS: OnceLock<SourceTimings> = OnceLock::new();
const MAX_PRESENTS: usize = 32_769;

struct SourceTimings {
    start: Instant,
    path: PathBuf,
    submitted_ns: Mutex<Vec<u64>>,
    stages: Mutex<Vec<(&'static str, u64)>>,
}

struct Sample {
    chain: usize,
    start: Instant,
    first: Option<DXGI_FRAME_STATISTICS>,
    last: Instant,
    max_gap: Duration,
    intervals: u32,
}

impl Cadence {
    pub fn begin_source_benchmark(start: Instant) {
        if std::env::var_os("OPENPLAYER_WINDOWS_SMOKE_PROFILE").is_none_or(|v| v != "benchmark")
            || std::env::var_os("OPENPLAYER_FRAME_TIMINGS").is_none_or(|v| v != "1")
        {
            return;
        }
        if let Some(root) = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
        {
            let _ = SOURCE_TIMINGS.set(SourceTimings {
                start,
                path: root.join("source-presents-ns.json"),
                submitted_ns: Mutex::new(Vec::with_capacity(MAX_PRESENTS)),
                stages: Mutex::default(),
            });
        }
    }

    /// First occurrence of a startup milestone, relative to main. The UI and
    /// video preparation overlap. Only the isolated benchmark profile records
    /// these constant labels, and only writes them after the window closes.
    pub fn mark_startup(label: &'static str) {
        if let Some(timings) = SOURCE_TIMINGS.get() {
            let mut stages = timings.stages.lock().unwrap_or_else(|e| e.into_inner());
            if !stages.iter().any(|(name, _)| *name == label) {
                stages.push((label, timings.start.elapsed().as_nanos() as u64));
            }
        }
    }

    pub fn benchmark_enabled() -> bool {
        SOURCE_TIMINGS.get().is_some()
    }

    pub fn record_source_present() {
        if let Some(timings) = SOURCE_TIMINGS.get() {
            let elapsed = timings.start.elapsed().as_nanos() as u64;
            let mut samples = timings
                .submitted_ns
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if samples.len() < MAX_PRESENTS {
                samples.push(elapsed);
            }
        }
    }

    /// Called after the GPUI event loop returns. No I/O on the rendering path.
    pub fn finish_source_benchmark() {
        if let Some(timings) = SOURCE_TIMINGS.get() {
            let path = timings.path.with_file_name("startup-stages-ns.tsv");
            let stages = timings.stages.lock().unwrap_or_else(|e| e.into_inner());
            if let Err(error) = std::fs::File::create_new(path).and_then(|mut file| {
                for (label, ns) in stages.iter() {
                    writeln!(file, "{label}\t{ns}")?;
                }
                Ok(())
            }) {
                eprintln!("OpenPlayer startup benchmark: {error}");
            }
            let samples = timings
                .submitted_ns
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if let Err(error) = std::fs::File::create_new(&timings.path)
                .and_then(|mut file| writeln!(file, "{samples:?}"))
            {
                eprintln!("OpenPlayer frame benchmark: {error}");
            }
        }
    }

    pub fn from_environment() -> Option<Self> {
        std::env::var_os("OPENPLAYER_XEMFG_TRACE")
            .is_some_and(|v| v == "1")
            .then(Self::default)
    }

    pub fn submitted(&mut self, chain: &IDXGISwapChain1) {
        self.submitted_sample((chain.as_raw() as usize, statistics(chain)))
    }
    pub fn submitted_sample(&mut self, (id, stats): (usize, Option<DXGI_FRAME_STATISTICS>)) {
        let now = Instant::now();
        if self
            .0
            .as_ref()
            .is_none_or(|s| s.chain != id || now.duration_since(s.last) > Duration::from_secs(1))
        {
            self.0 = Some(Sample {
                chain: id,
                start: now,
                first: stats,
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
