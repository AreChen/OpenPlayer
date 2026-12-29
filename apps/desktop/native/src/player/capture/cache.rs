//! A lease changes the existing demuxer limits. It never starts another
//! connection, prefetch thread or disk ring. Only an explicit save writes data.
use super::{CacheSettings, file_path, playable, reserve_file};
use anyhow::{Context, Result, ensure};
use openplayer_backend_mpv::Mpv;
use openplayer_plugin_sdk::StreamRange;
use serde::Deserialize;
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
    },
};

const LIMITS: [(&str, &str); 5] = [
    ("cache-on-disk", "no"),
    ("demuxer-seekable-cache", "yes"),
    ("demuxer-max-back-bytes", "16MiB"),
    ("demuxer-max-bytes", "12MiB"),
    ("cache-secs", "30"),
];

#[derive(Default)]
pub(in crate::player) struct Pool(Weak<Buffer>);
pub(in crate::player) struct Lease(Arc<Buffer>);
struct Buffer {
    mpv: Arc<Mpv>,
    previous: Mutex<Option<CacheSettings>>,
    saving: AtomicBool,
}

impl Buffer {
    fn restore(&self) {
        if let Some(saved) = self
            .previous
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            saved.restore(&self.mpv);
        }
    }
}
impl Drop for Buffer {
    fn drop(&mut self) {
        self.restore();
    }
}

impl Pool {
    pub(in crate::player) fn reset(&mut self) {
        if let Some(b) = std::mem::take(&mut self.0).upgrade() {
            b.restore();
        }
    }
    pub(in crate::player) fn acquire(&mut self, mpv: Arc<Mpv>) -> Result<Lease> {
        ensure!(
            !mpv.get_property::<bool>("seekable")?,
            "Use video export for seekable input"
        );
        if let Some(b) = self.0.upgrade()
            && Arc::ptr_eq(&mpv, &b.mpv)
        {
            return Ok(Lease(b));
        }
        self.reset();
        let settings = CacheSettings::apply(&mpv, &LIMITS)?;
        let b = Arc::new(Buffer {
            mpv,
            previous: Mutex::new(Some(settings)),
            saving: AtomicBool::new(false),
        });
        self.0 = Arc::downgrade(&b);
        Ok(Lease(b))
    }
}
impl Drop for Pool {
    fn drop(&mut self) {
        self.reset();
    }
}

#[derive(Deserialize)]
struct Status {
    #[serde(rename = "seekable-ranges")]
    ranges: Vec<Range>,
}
#[derive(Deserialize)]
struct Range {
    start: f64,
    end: f64,
}

fn intervals(data: &str, position: f64) -> Result<Vec<StreamRange>> {
    let state: Status = serde_json::from_str(data)?;
    ensure!(position.is_finite(), "No playback clock");
    // Round inwards. Buffered future packets aren't watched history.
    Ok(state
        .ranges
        .into_iter()
        .filter_map(|r| {
            if !r.start.is_finite() || !r.end.is_finite() {
                return None;
            }
            let start_ms = (r.start.max(0.) * 1000.).ceil() as u64;
            let end_ms = (r.end.min(position) * 1000.).floor() as u64;
            (end_ms.saturating_sub(start_ms) >= 100).then_some(StreamRange { start_ms, end_ms })
        })
        .collect())
}

impl Lease {
    pub(in crate::player) fn ranges(&self) -> Result<Vec<StreamRange>> {
        let b = &self.0;
        ensure!(
            b.previous
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_some(),
            "Stream changed"
        );
        intervals(
            &b.mpv.get_property::<String>("demuxer-cache-state")?,
            b.mpv.get_property::<f64>("time-pos")?,
        )
    }

    pub(in crate::player) fn save(
        self,
        directory: &Path,
        start: u64,
        end: u64,
        cancel: &AtomicBool,
    ) -> Result<PathBuf> {
        let b = &self.0;
        ensure!(
            !b.saving.swap(true, Ordering::AcqRel),
            "Another save is in progress"
        );
        struct Reset<'a>(&'a AtomicBool);
        impl Drop for Reset<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Release);
            }
        }
        let _reset = Reset(&b.saving);
        let out = reserve_file(directory, "OpenPlayer-stream-", "mkv")?;
        #[cfg(windows)]
        out.allow_playback(&self.0.mpv)?;
        ensure!(
            !cancel.load(Ordering::Acquire) && self.ranges()?.iter().any(|r| r.covers(start, end)),
            "Range expired or unavailable"
        );
        ensure!(
            b.mpv.get_property::<String>("stream-record")?.is_empty(),
            "Recording active"
        );
        // Serialize with source replacement. Only a bounded, fully buffered
        // interval can reach dump-cache. Never pass an open-ended time.
        {
            let active = b.previous.lock().unwrap_or_else(|e| e.into_inner());
            ensure!(
                active.is_some() && !cancel.load(Ordering::Acquire),
                "Stream changed"
            );
            b.mpv.command(
                "dump-cache",
                &[
                    &format!("{}.{:03}", start / 1000, start % 1000),
                    &format!("{}.{:03}", end / 1000, end % 1000),
                    file_path(&out)?,
                ],
            )?;
        }
        let info = playable(&out).context("Cannot save this range")?;
        ensure!(
            info.video.is_some()
                && !cancel.load(Ordering::Acquire)
                && b.previous
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .is_some(),
            "Stream changed or cancelled"
        );
        out.keep()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn live_ranges_exclude_future_and_holes() {
        let r = intervals(
            r#"{"seekable-ranges":[{"start":0.1234,"end":1.1239},{"start":2.0,"end":9.0}]}"#,
            4.,
        )
        .unwrap();
        assert_eq!(
            r,
            [
                StreamRange {
                    start_ms: 124,
                    end_ms: 1123
                },
                StreamRange {
                    start_ms: 2000,
                    end_ms: 4000
                }
            ]
        );
        assert!(!r.iter().any(|s| s.covers(500, 2500)));
        assert!(!r[1].covers(2000, 4001));
        assert!(r[1].covers(2000, 4000));
        assert!(!r[1].covers(3000, 2000));
        assert!(
            !StreamRange {
                start_ms: 0,
                end_ms: 90000
            }
            .covers(0, 30001)
        );
    }

    #[test]
    #[ignore = "real non-seekable HTTP MPEG TS fixture in OPENPLAYER_LIVE_TS"]
    fn real_video_export_live_cache() -> Result<()> {
        use std::{
            io::{Read, Write},
            net::TcpListener,
            thread,
            time::{Duration, Instant},
        };
        let video = std::fs::read(std::env::var_os("OPENPLAYER_LIVE_TS").context("fixture")?)?;
        let listen = TcpListener::bind("127.0.0.1:0")?;
        let url = format!("http://{}/stream.ts", listen.local_addr()?);
        let serve = thread::spawn(move || -> std::io::Result<()> {
            let (mut s, _) = listen.accept()?;
            s.set_write_timeout(Some(Duration::from_secs(2)))?;
            s.read_exact(&mut [0; 4])?;
            s.write_all(b"HTTP/1.0 200 OK\r\nContent-Type: video/MP2T\r\n\r\n")?;
            for packet in video.chunks(18800) {
                if s.write_all(packet).is_err() {
                    break;
                }
                thread::sleep(Duration::from_millis(36));
            }
            Ok(())
        });
        let mpv = Arc::new(Mpv::with_initializer(|init| {
            for (key, value) in [
                ("vo", "null"),
                ("ao", "null"),
                ("cache", "yes"),
                ("cache-pause", "no"),
                ("keep-open", "yes"),
                ("demuxer-max-back-bytes", "1MiB"),
            ] {
                init.set_option(key, value)?;
            }
            Ok(())
        })?);
        mpv.command("loadfile", &[&url])?;
        let deadline = Instant::now() + Duration::from_secs(15);
        while mpv.get_property::<f64>("time-pos").unwrap_or_default() < 0.2 {
            ensure!(Instant::now() < deadline, "Stream did not start");
            mpv.wait_event(0.01);
        }
        let prior = LIMITS.map(|(key, _)| mpv.get_property::<String>(key).unwrap());
        let mut pool = Pool::default();
        let a = pool.acquire(mpv.clone())?;
        let b = pool.acquire(mpv.clone())?;
        drop(a);
        ensure!(mpv.get_property::<String>("demuxer-max-back-bytes")? == "16777216");
        while !b.ranges()?.iter().any(|r| r.covers(1250, 4100)) {
            ensure!(Instant::now() < deadline, "No seekable range");
            mpv.wait_event(0.01);
        }
        let dir = tempfile::tempdir()?;
        let cancel = AtomicBool::new(false);
        ensure!(
            pool.acquire(mpv.clone())?
                .save(dir.path(), 1000, 20000, &cancel)
                .is_err()
        );
        ensure!(dir.path().read_dir()?.count() == 0);
        let path = b.save(dir.path(), 1250, 4100, &cancel)?;
        ensure!(path.is_file());
        for ((key, _), value) in LIMITS.into_iter().zip(prior) {
            assert_eq!(mpv.get_property::<String>(key)?, value);
        }
        let c = pool.acquire(mpv.clone())?;
        pool.reset();
        ensure!(c.ranges().is_err());
        drop(c);
        drop(mpv);
        serve.join().unwrap()?;
        Ok(())
    }
}
