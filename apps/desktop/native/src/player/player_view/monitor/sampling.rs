//! One background subscription per window. No reader performs a synchronous
//! property query. A late worker reply is tied to both media and timeline.
use super::*;
use openplayer_backend_mpv::DecodeMetrics;
use openplayer_plugin_sdk::PlaybackDiagnostics;

const READER_LEASE: Duration = Duration::from_millis(2600);
const HISTORY: usize = 12;

#[derive(Default)]
pub(in crate::player::player_view) struct Observations {
    sampler: Option<Task<()>>,
    #[cfg(all(test, windows))]
    pub(in crate::player::player_view) reads: usize,
    #[cfg(all(test, windows))]
    pub(in crate::player::player_view) draws: usize,
    reader_until: Option<Instant>,
    revision: u64,
    pub(super) scroll: gpui::ScrollHandle,
    pub(super) history: std::collections::VecDeque<f64>,
}

impl Observations {
    fn external(&self, now: Instant) -> bool {
        self.reader_until.is_some_and(|expiry| now < expiry)
    }
    pub(super) fn invalidate(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.history.clear();
        self.scroll.set_offset(Default::default());
        self.reader_until = None;
    }
}

struct Reading {
    mpv: DecodeMetrics,
    #[cfg(unix)]
    ram: [Option<u64>; 2],
}

impl Reading {
    fn read(mpv: &Mpv, _include_memory: bool) -> Option<Self> {
        let stats = openplayer_backend_mpv::decode_metrics(mpv)?;
        #[cfg(unix)]
        let ram = if _include_memory {
            [
                resident(std::process::id()),
                mpv.worker().and_then(|w| worker_resident(w.process.id())),
            ]
        } else {
            [None; 2]
        };
        Some(Self {
            mpv: stats,
            #[cfg(unix)]
            ram,
        })
    }
}

#[cfg(all(unix, not(target_os = "linux")))]
fn worker_resident(pid: u32) -> Option<u64> {
    resident(pid)
}

// bwrap can stay alive as a launcher and a reaper. Its RSS says nothing
// about the codec. Follow just this child's single lineage, never search
// other processes. Flatpak's portal may hide the actual worker entirely.
#[cfg(target_os = "linux")]
fn worker_resident(mut pid: u32) -> Option<u64> {
    for _ in 0..4 {
        let name = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
        match name.trim_end() {
            "bwrap" => {
                let children =
                    std::fs::read_to_string(format!("/proc/{pid}/task/{pid}/children")).ok()?;
                pid = only_child(&children)?;
            }
            "flatpak-spawn" | "xdg-dbus-proxy" => return None,
            _ => {
                let args = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
                return args
                    .split(|&b| b == 0)
                    .nth(1)
                    .filter(|arg| *arg == openplayer_isolation::WORKER_ARG.as_bytes())
                    .and_then(|_| resident(pid));
            }
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn only_child(children: &str) -> Option<u32> {
    let mut ids = children.split_ascii_whitespace();
    let pid = ids.next()?.parse().ok()?;
    (pid != 0 && ids.next().is_none()).then_some(pid)
}

#[cfg(target_os = "linux")]
fn resident(pid: u32) -> Option<u64> {
    let raw = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    raw.lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))?
        .split_whitespace()
        .next()?
        .parse::<u64>()
        .ok()?
        .checked_mul(1024)
}

#[cfg(target_os = "macos")]
fn resident(pid: u32) -> Option<u64> {
    let mut info = std::mem::MaybeUninit::<libc::proc_taskinfo>::uninit();
    let size = std::mem::size_of::<libc::proc_taskinfo>() as i32;
    // SAFETY: the flavor, exact buffer size and initialized byte count agree.
    let filled = unsafe {
        libc::proc_pidinfo(
            i32::try_from(pid).ok()?,
            libc::PROC_PIDTASKINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    (filled == size).then(|| unsafe { info.assume_init() }.pti_resident_size)
}

#[cfg(all(unix, not(any(target_os = "macos", target_os = "linux"))))]
fn resident(_: u32) -> Option<u64> {
    None
}

fn submission(value: openplayer_renderer::submissions::SubmissionSample) -> SubmissionDiagnostics {
    SubmissionDiagnostics {
        intervals: value.intervals as u32,
        span_ms: value.span.as_secs_f64() * 1000.,
        fps: value.fps,
        p95_ms: value.p95.as_secs_f64() * 1000.,
        p99_ms: value.p99.as_secs_f64() * 1000.,
        handoffs: value.handoffs,
        generated: value.generated,
        repeats: value.repeats,
        overwritten: value.overwritten,
    }
}

impl PlayerView {
    fn observing(&self, now: Instant) -> bool {
        self.ui.loaded && (self.observations.external(now) || self.monitor_visible())
    }

    pub(in crate::player::player_view) fn observe_submissions(&mut self) {
        #[cfg(all(test, windows))]
        {
            self.observations.draws += 1;
        }
        let active = self.ui.loaded
            && !self.ui.audio_only
            && self.ui.advancing
            && !self.ui.loading
            && (self.monitor_visible()
                || self
                    .observations
                    .reader_until
                    .is_some_and(|expiry| Instant::now() < expiry));
        if let Some(renderer) = &mut self.renderer {
            renderer
                .submissions
                .enable(active.then_some(self.ui.timeline_generation));
        }
    }

    pub(in crate::player::player_view) fn request_diagnostics(&mut self, cx: &mut Context<Self>) {
        if self.ui.loaded {
            self.observations.reader_until = Some(Instant::now() + READER_LEASE);
            self.sync_sampling(cx);
        }
    }

    pub(super) fn sampling(&self) -> bool {
        let s = self
            .decode_stats
            .as_ref()
            .filter(|s| s.generation == self.controller.media_generation());
        self.ui.loaded
            && (s.is_none()
                || self.ui.loading
                || (self.ui.playing && !self.ui.advancing)
                || s.is_some_and(|s| {
                    s.at.elapsed() > INTERVAL * 2 || s.timeline != self.ui.timeline_generation
                })
                || (!self.ui.audio_only
                    && self.ui.advancing
                    && s.is_some_and(|s| s.submissions.is_none())))
    }

    pub(in crate::player::player_view) fn diagnostics(&self) -> PlaybackDiagnostics {
        let s = self
            .decode_stats
            .as_ref()
            .filter(|s| s.generation == self.controller.media_generation());
        PlaybackDiagnostics {
            media_generation: self.controller.media_generation(),
            sampling: self.sampling(),
            age_ms: s.map(|s| s.at.elapsed().as_millis() as u64),
            source_fps: self.ui.fps.filter(|v| v.is_finite() && *v > 0.),
            decoder: s.and_then(|s| s.decoder.clone()),
            renderer: s.and_then(|s| s.renderer.map(str::to_owned)),
            video_bitrate_bps: s.and_then(|s| s.video_bps),
            audio_bitrate_bps: s.and_then(|s| s.audio_bps),
            dropped_frames: s.and_then(|s| s.dropped),
            decoder_dropped_frames: s.and_then(|s| s.decoder_dropped),
            submissions: s.and_then(|s| s.submissions.clone()),
        }
    }

    pub(in crate::player::player_view) fn sync_sampling(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        if !self.observing(now)
            && self.observations.sampler.is_none()
            && self.decode_stats.is_none()
            && self.observations.reader_until.is_none()
        {
            return;
        }
        if !self.observing(now) {
            self.observations.sampler = None;
            self.decode_stats = None;
            self.observations.history.clear();
            self.observations.reader_until = None;
            if let Some(renderer) = &mut self.renderer {
                renderer.submissions.enable(None);
            }
            return;
        }
        if self.observations.sampler.is_some() {
            return;
        }
        self.observe_submissions();
        self.observations.sampler = Some(cx.spawn(async move |this, cx| {
            loop {
                let Ok(job) = this.update(cx, |v, _| {
                    if !v.observing(Instant::now()) {
                        v.observations.sampler = None;
                        v.observations.reader_until = None;
                        v.observations.history.clear();
                        v.decode_stats = None;
                        if let Some(r) = &mut v.renderer {
                            r.submissions.enable(None);
                        }
                        return None;
                    }
                    // Preserve the previous sample while previewing or reconfiguring.
                    let mpv = (!v.ui.loading
                        && v.controller.key_seek_deadline().is_none()
                        && (!v.ui.playing || v.ui.advancing))
                        .then(|| v.controller.plugin_media().map(|p| p.0))
                        .flatten();
                    #[cfg(all(test, windows))]
                    {
                        v.observations.reads += usize::from(mpv.is_some());
                    }
                    Some((
                        v.observations.revision,
                        v.controller.media_generation(),
                        v.ui.timeline_generation,
                        mpv,
                        v.video_monitor_visible(),
                    ))
                }) else {
                    break;
                };
                let Some((revision, media, timeline, mpv, include_memory)) = job else {
                    break;
                };
                if let Some(mpv) = mpv {
                    let sample = cx
                        .background_executor()
                        .spawn(async move { Reading::read(&mpv, include_memory) })
                        .await;
                    if let Some(sample) = sample
                        && this
                            .update(cx, |v, cx| {
                                if v.observations.revision != revision
                                    || media != v.controller.media_generation()
                                    || timeline != v.ui.timeline_generation
                                    || !v.observing(Instant::now())
                                {
                                    return;
                                }
                                v.publish_metrics(media, timeline, sample);
                                if v.monitor_visible() {
                                    cx.notify();
                                }
                            })
                            .is_err()
                    {
                        break;
                    }
                }
                cx.background_executor().timer(INTERVAL).await;
            }
        }));
    }

    fn publish_metrics(&mut self, generation: u64, timeline: u64, reading: Reading) {
        let at = Instant::now();
        let s = reading.mpv;
        let renderer = self.renderer.as_ref().filter(|_| !self.ui.audio_only);
        let submissions = renderer
            .filter(|_| self.ui.advancing)
            .and_then(|r| r.submissions.sample(at))
            .map(submission);
        if let Some(s) = &submissions {
            if self.observations.history.len() == HISTORY {
                self.observations.history.pop_front();
            }
            self.observations.history.push_back(s.fps);
        }
        self.decode_stats = Some(DecodeStats {
            at,
            generation,
            timeline,
            renderer: renderer.map(|r| r.render_path()),
            submissions,
            decoder: s
                .decoder
                .filter(|v| {
                    !v.is_empty()
                        && v.len() <= 64
                        && v.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
                })
                .map(|v| {
                    if v == "no" {
                        "CPU".into()
                    } else {
                        v.to_ascii_uppercase()
                    }
                }),
            resolution: s.resolution.map(|(w, h)| format!("{w}×{h}")),
            video_bps: s.video_bps,
            audio_bps: s.audio_bps,
            dropped: s.dropped,
            decoder_dropped: s.decoder_dropped,
            #[cfg(unix)]
            ram: reading.ram,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn external_reads_expire_without_holding_a_window_open() {
        let t = Instant::now();
        let mut s = Observations {
            reader_until: Some(t + READER_LEASE),
            ..Default::default()
        };
        assert!(s.external(t));
        assert!(!s.external(t + READER_LEASE));
        s.history.push_back(50.);
        s.invalidate();
        assert!(s.history.is_empty());
        assert!(!s.external(t));
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn only_follow_unambiguous_launchers() {
        assert_eq!(only_child(" 12 \n"), Some(12));
        for v in ["", "0", "2 3", "unknown", "-1"] {
            assert_eq!(only_child(v), None);
        }
        assert!(worker_resident(std::process::id()).is_none());
    }
    #[cfg(unix)]
    #[test]
    fn monitor_reads_only_existing_process_counters() {
        assert!(resident(std::process::id()).is_some_and(|v| v > 0));
        assert!(resident(u32::MAX).is_none());
    }
}
