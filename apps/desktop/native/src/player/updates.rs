use crate::updater::{self, DownloadedUpdate, Update};
use anyhow::{Result, ensure};
use std::{
    fs::OpenOptions,
    io::{self, Write},
    path::PathBuf,
    time::Instant,
};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(super) use windows::{check, download, install};
#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub(super) use unix::{check, download, install};

pub(super) enum InstallResult {
    #[cfg(windows)]
    Ready,
    #[cfg(windows)]
    NeedsFull(Update),
    #[cfg(target_os = "macos")]
    Opened,
    #[cfg(unix)]
    Installed(PathBuf),
}

#[derive(Default)]
pub(super) enum UpdateStatus {
    #[default]
    Idle,
    Checking,
    Current,
    Available(Update, Option<String>),
    Downloading(DownloadProgress),
    Ready(String, DownloadedUpdate, Option<String>),
    Installing,
    #[cfg(unix)]
    Installed(PathBuf),
    #[cfg(target_os = "macos")]
    Opened(DownloadedUpdate),
    Failed(String),
}

pub(super) struct DownloadProgress {
    total: u64,
    received: u64,
    samples: std::collections::VecDeque<(Instant, u64)>,
    speed: f64,
}

impl DownloadProgress {
    pub(super) fn new(total: u64) -> Self {
        Self {
            total,
            received: 0,
            samples: Default::default(),
            speed: 0.0,
        }
    }

    pub(super) fn sample(&mut self, bytes: u64, now: Instant) {
        self.received = bytes.min(self.total);
        self.samples.push_back((now, self.received));
        while self.samples.len() > 6 {
            self.samples.pop_front();
        }
        let (start, previous) = self.samples[0];
        self.speed = self.received.saturating_sub(previous) as f64
            / now.duration_since(start).as_secs_f64().max(0.001);
    }

    pub(super) fn received(&self) -> u64 {
        self.received
    }

    pub(super) fn fraction(&self) -> f32 {
        self.received as f32 / self.total.max(1) as f32
    }

    pub(super) fn details(&self) -> String {
        const MIB: f64 = 1_048_576.;
        let speed = if self.speed >= MIB {
            format!("{:.1} MiB/s", self.speed / MIB)
        } else {
            format!("{:.0} KiB/s", self.speed / 1024.)
        };
        format!(
            "{}%  ·  {:.1} / {:.1} MiB  ·  {speed}",
            self.received * 100 / self.total.max(1),
            self.received as f64 / MIB,
            self.total as f64 / MIB
        )
    }
}

impl UpdateStatus {
    pub(super) fn restart_path(&self) -> Option<&std::path::Path> {
        #[cfg(unix)]
        if let Self::Installed(path) = self {
            return Some(path);
        }
        None
    }

    pub(super) fn can_check(&self) -> bool {
        crate::distribution::current().direct()
            && matches!(
                self,
                Self::Idle | Self::Current | Self::Available(..) | Self::Failed(_)
            )
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SmokeAction {
    Verify,
    Install,
    InstallSilent,
    Playback,
}

#[derive(Clone)]
pub(super) struct UpdateSmoke {
    pub(super) action: SmokeAction,
    pub(super) wait_for_playback: bool,
    status: PathBuf,
}

impl UpdateSmoke {
    pub(super) fn new(action: Option<&str>, status: PathBuf) -> Result<Self> {
        ensure!(
            updater::test_updates_enabled()
                && (std::env::var_os("OPENPLAYER_WINDOWS_SMOKE_PROFILE").is_some()
                    || std::env::var_os("OPENPLAYER_SMOKE_PROFILE").is_some()),
            "the update smoke harness requires a fixture build, loopback source and smoke profile"
        );
        let action = match action {
            Some("verify") => SmokeAction::Verify,
            Some("install") => SmokeAction::Install,
            Some("install-silent") => SmokeAction::InstallSilent,
            Some("playback") => SmokeAction::Playback,
            _ => anyhow::bail!("invalid smoke update action"),
        };
        Ok(Self {
            action,
            wait_for_playback: false,
            status,
        })
    }

    pub(super) fn record(&self, event: &str) {
        let result = (|| -> io::Result<()> {
            let mut log = OpenOptions::new()
                .create(true)
                .append(true)
                .open(&self.status)?;
            writeln!(log, "{}", event.replace(['\r', '\n'], " "))
        })();
        if let Err(error) = result {
            eprintln!("OpenPlayer update smoke status: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn download_speed_tracks_recent_bytes_and_drops_to_zero_on_stall() {
        let start = Instant::now();
        let mut progress = DownloadProgress::new(2 << 20);
        for tick in 0..=5 {
            progress.sample(
                (1 << 20) * tick / 5,
                start + std::time::Duration::from_millis(200 * tick),
            );
        }
        assert_eq!(progress.fraction(), 0.5);
        assert_eq!(progress.details(), "50%  ·  1.0 / 2.0 MiB  ·  1.0 MiB/s");
        for tick in 6..=10 {
            progress.sample(
                1 << 20,
                start + std::time::Duration::from_millis(200 * tick),
            );
        }
        assert_eq!(progress.speed, 0.0);
    }
}
