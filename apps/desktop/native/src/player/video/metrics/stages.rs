//! Per-submission elapsed wall time, plus independently retired GPU timestamps.
//! No timer queries are issued by this module. Keep one bounded sample window
//! per visible monitor, and do benchmark I/O only after GPUI exits.
use super::Report;
use openplayer_video_effects::GpuTimes;
use serde::Serialize;
use std::{
    io::{BufWriter, Write},
    path::PathBuf,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

const MAX_SAMPLES: usize = 512;
const MAX_WINDOWS: usize = 1024;

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
pub(in crate::player::video) struct Mode {
    pub path: &'static str,
    pub factor: u32,
    pub nr_limit: Option<u32>,
    pub width: u32,
    pub height: u32,
}

pub(in crate::player::video) struct Frame {
    start: Instant,
    mark: Instant,
    pub shared: Option<Duration>,
    update: Duration,
    prepare: Duration,
    draw: Option<Duration>,
    ready: Instant,
}

impl Frame {
    pub fn new() -> Self {
        let start = Instant::now();
        Self {
            start,
            mark: start,
            ready: start,
            shared: None,
            update: Duration::ZERO,
            prepare: Duration::ZERO,
            draw: None,
        }
    }
    fn elapsed(&mut self) -> Duration {
        let now = Instant::now();
        now.duration_since(std::mem::replace(&mut self.mark, now))
    }
    pub fn updated(&mut self) {
        self.update = self.elapsed();
    }
    pub fn prepared(&mut self) {
        self.prepare = self.elapsed();
        self.ready = self.mark;
    }
    pub fn drawing(&mut self) {
        self.mark = Instant::now();
    }
    pub fn drawn(&mut self) {
        self.draw = Some(self.elapsed());
    }
    pub fn presenting(&mut self) {
        self.mark = Instant::now();
    }
    pub fn finish(self, mode: Mode) -> Submission {
        let now = Instant::now();
        Submission {
            mode,
            ready: self.ready,
            present: now.duration_since(self.mark),
            total: now.duration_since(self.start),
            frame: self,
            gpu: GpuTimes::default(),
        }
    }
}

pub(in crate::player::video) struct Submission {
    pub mode: Mode,
    pub ready: Instant,
    pub present: Duration,
    pub gpu: GpuTimes,
    pub frame: Frame,
    total: Duration,
}

#[derive(Default, Clone, Copy, Serialize)]
pub(super) struct Quantiles {
    pub n: usize,
    pub p50: f64,
    pub p95: f64,
    pub p99: f64,
}
type Summary = Option<Quantiles>;

#[derive(Default, Clone, Copy, Serialize)]
pub(super) struct Wall<T> {
    pub update: T,
    pub prepare: T,
    pub draw: T,
    pub shared: T,
    pub present: T,
    pub total: T,
    pub wait: T,
}

#[derive(Default, Clone, Copy, Serialize)]
pub(super) struct Gpu {
    pub transfer: Summary,
    pub nr: Summary,
    pub presentation: Summary,
}

pub(super) struct Samples(Vec<(Wall<Option<f64>>, GpuTimes)>);

impl Samples {
    pub fn new() -> Self {
        Self(Vec::with_capacity(MAX_SAMPLES))
    }
    pub fn clear(&mut self) {
        self.0.clear();
    }
    pub fn record(&mut self, sample: Submission, wait: Option<Duration>) {
        if self.0.len() == MAX_SAMPLES {
            return;
        }
        let ms = |d: Duration| d.as_secs_f64() * 1000.;
        let frame = sample.frame;
        self.0.push((
            Wall {
                update: Some(ms(frame.update)),
                prepare: Some(ms(frame.prepare)),
                draw: frame.draw.map(ms),
                shared: frame.shared.map(ms),
                present: Some(ms(sample.present)),
                total: Some(ms(sample.total)),
                wait: wait.map(ms),
            },
            sample.gpu,
        ));
    }
    pub fn summarize(&self) -> (Wall<Summary>, Gpu) {
        let wall = |get: fn(&Wall<Option<f64>>) -> Option<f64>| {
            quantiles(self.0.iter().filter_map(|s| get(&s.0)))
        };
        let gpu =
            |get: fn(&GpuTimes) -> Option<f64>| quantiles(self.0.iter().filter_map(|s| get(&s.1)));
        (
            Wall {
                update: wall(|w| w.update),
                prepare: wall(|w| w.prepare),
                draw: wall(|w| w.draw),
                shared: wall(|w| w.shared),
                present: wall(|w| w.present),
                total: wall(|w| w.total),
                wait: wall(|w| w.wait),
            },
            Gpu {
                transfer: gpu(|g| g.transfer),
                nr: gpu(|g| g.nr),
                presentation: gpu(|g| g.presentation),
            },
        )
    }
}

fn quantiles(values: impl Iterator<Item = f64>) -> Summary {
    let mut scratch = [0.; MAX_SAMPLES];
    let mut n = 0;
    for value in values
        .filter(|v| v.is_finite() && *v >= 0.)
        .take(MAX_SAMPLES)
    {
        scratch[n] = value;
        n += 1;
    }
    if n == 0 {
        return None;
    }
    scratch[..n].sort_unstable_by(f64::total_cmp);
    let rank = |p: usize| scratch[(p * n).div_ceil(100) - 1];
    Some(Quantiles {
        n,
        p50: rank(50),
        p95: rank(95),
        p99: rank(99),
    })
}

struct Benchmark {
    path: PathBuf,
    reports: Mutex<Vec<Report>>,
}
static BENCHMARK: OnceLock<Option<Benchmark>> = OnceLock::new();

pub(in crate::player::video) fn benchmark_enabled() -> bool {
    BENCHMARK
        .get_or_init(|| {
            if std::env::var_os("OPENPLAYER_RENDER_TIMINGS").is_none_or(|v| v != "1")
                || std::env::var_os("OPENPLAYER_WINDOWS_SMOKE_PROFILE")
                    .is_none_or(|v| v != "benchmark" && v != "cadence")
            {
                return None;
            }
            let root = PathBuf::from(std::env::var_os("APPDATA")?);
            root.is_absolute().then(|| Benchmark {
                path: root.join("render-stages.jsonl"),
                reports: Mutex::default(),
            })
        })
        .is_some()
}

pub(super) fn record(report: Report) {
    if let Some(Some(bench)) = BENCHMARK.get() {
        let mut reports = bench.reports.lock().unwrap_or_else(|e| e.into_inner());
        if reports.len() < MAX_WINDOWS {
            reports.push(report);
        }
    }
}

pub(in crate::player) fn finish_render_benchmark() {
    let Some(Some(bench)) = BENCHMARK.get() else {
        return;
    };
    let reports = bench.reports.lock().unwrap_or_else(|e| e.into_inner());
    let result = std::fs::File::create_new(&bench.path).and_then(|file| {
        let mut writer = BufWriter::new(file);
        for report in reports.iter() {
            serde_json::to_writer(&mut writer, report)?;
            writeln!(writer)?;
        }
        writer.flush()
    });
    if let Err(error) = result {
        eprintln!("OpenPlayer render benchmark: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_rank_percentiles_exclude_missing_or_invalid_timestamps() {
        let mut samples = Samples::new();
        for n in (1..=100).rev() {
            samples.0.push((
                Wall::default(),
                GpuTimes {
                    nr: Some(n as f64),
                    transfer: Some(f64::NAN),
                    ..Default::default()
                },
            ));
        }
        samples.0.push((Wall::default(), GpuTimes::default()));
        let (wall, gpu) = samples.summarize();
        let nr = gpu.nr.unwrap();
        assert_eq!((nr.n, nr.p50, nr.p95, nr.p99), (100, 50., 95., 99.));
        assert!(gpu.transfer.is_none() && gpu.presentation.is_none());
        assert!(wall.shared.is_none() && wall.wait.is_none());
        samples.clear();
        assert!(samples.summarize().1.nr.is_none());
    }
}
