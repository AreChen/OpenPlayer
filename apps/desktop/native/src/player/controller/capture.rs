use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
};

use anyhow::{Context as _, Result, ensure};
use openplayer_plugin_sdk::{ImageFormat, RecordingEncoding, RecordingFormat};
use serde::{Deserialize, Serialize};

use super::{Controller, preferences, ui::shell_open};
use crate::player::capture::{Recording, SavedRecording, capture_directory};

#[derive(Clone, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub(in crate::player) struct CaptureOptions {
    pub image_format: ImageFormat,
    pub output: openplayer_plugin_sdk::CaptureSettings,
    pub recording_format: RecordingFormat,
    pub encoding: RecordingEncoding,
    pub directory: Option<PathBuf>,
    pub reveal: bool,
}

impl CaptureOptions {
    pub(in crate::player) fn output_directory(&self) -> Result<PathBuf> {
        capture_directory(self.directory.as_deref())
    }
}

#[cfg(windows)]
use crate::player::capture::{CaptureFeed, EnhancedRecording};

enum Writer {
    Original(Box<Recording>),
    #[cfg(windows)]
    Enhanced(EnhancedRecording),
}

struct ActiveRecording {
    started: std::time::Instant,
    plugin: String,
    recording: Writer,
}

#[derive(Default)]
pub(super) struct Capture {
    options: CaptureOptions,
    active: Option<ActiveRecording>,
    output: Option<Result<JoinHandle<Result<SavedRecording>>>>,
    cancel_encoding: Arc<AtomicBool>,
}

impl Capture {
    pub(super) fn finalizing(&self) -> bool {
        self.output.is_some()
    }

    pub(super) fn cancel_encoding(&self) {
        self.cancel_encoding.store(true, Ordering::Relaxed);
    }

    pub(super) fn join(&mut self) -> Option<Result<SavedRecording>> {
        self.output.take().map(|result| {
            result?
                .join()
                .map_err(|_| anyhow::anyhow!("The recording writer stopped unexpectedly"))?
        })
    }
}

impl Controller {
    pub(in crate::player) fn capture_options(&self) -> &CaptureOptions {
        &self.capture.options
    }

    pub(super) fn restore_capture_options(&mut self, saved: Option<&String>) {
        self.capture.options = saved
            .and_then(|value| serde_json::from_str::<CaptureOptions>(value).ok())
            .unwrap_or_default();
        if self
            .capture
            .options
            .directory
            .as_ref()
            .is_some_and(|path| !path.is_absolute())
        {
            self.capture.options.directory = None;
        }
    }

    pub(in crate::player) fn set_capture_options(&mut self, options: CaptureOptions) -> Result<()> {
        ensure!(
            options
                .directory
                .as_ref()
                .is_none_or(|path| path.is_absolute()),
            "Expected an absolute capture directory"
        );
        if self.capture.options != options {
            self.preferences.set(
                preferences::CAPTURE_OPTIONS,
                Some(serde_json::to_string(&options)?),
            );
            self.capture.options = options;
            self.schedule_settings();
        }
        Ok(())
    }

    pub(in crate::player) fn open_capture_directory(&self) -> Result<()> {
        let path = self.capture.options.output_directory()?;
        std::fs::create_dir_all(&path)?;
        shell_open(path.to_str().context("Invalid capture directory")?)
    }

    pub(in crate::player) fn recording(&self) -> bool {
        self.capture.active.is_some()
    }

    // Elapsed wall time is intentionally independent from media position,
    // which can change with seeks or network discontinuities.
    pub(in crate::player) fn recording_status(&self) -> Option<(&'static str, String)> {
        self.capture.active.as_ref().map(|active| {
            let elapsed = active.started.elapsed().as_secs();
            let source = match &active.recording {
                Writer::Original(_) => "plugins.captureOriginal",
                #[cfg(windows)]
                Writer::Enhanced(_) => "plugins.captureEnhanced",
            };
            (
                source,
                format!(
                    "{:02}:{:02}:{:02}",
                    elapsed / 3600,
                    elapsed / 60 % 60,
                    elapsed % 60
                ),
            )
        })
    }

    pub(in crate::player) fn recording_plugin(&self) -> Option<&str> {
        self.capture
            .active
            .as_ref()
            .map(|active| active.plugin.as_str())
    }

    pub(in crate::player) fn recording_finalizing(&self) -> bool {
        self.capture.finalizing()
    }

    pub(in crate::player) fn start_capture_recording(
        &mut self,
        plugin: &str,
        format: RecordingFormat,
        encoding: RecordingEncoding,
        directory: &Path,
        #[cfg(windows)] feed: Option<CaptureFeed>,
    ) -> Result<()> {
        ensure!(
            !self.recording() && !self.recording_finalizing(),
            "A recording is already in progress"
        );
        let mpv = self.mpv.as_ref().context("No media to record")?;
        let source = mpv.get_property::<String>("path")?;
        let original = || {
            Recording::start_with_encoding(mpv, &source, directory, format, encoding)
                .map(Box::new)
                .map(Writer::Original)
        };
        #[cfg(windows)]
        let recording = match feed {
            Some(feed) => Writer::Enhanced(EnhancedRecording::start(
                mpv,
                feed.stream,
                feed.captions,
                directory,
                format,
                encoding,
            )?),
            None => original()?,
        };
        #[cfg(not(windows))]
        let recording = original()?;
        self.capture.cancel_encoding.store(false, Ordering::Relaxed);
        self.capture.active = Some(ActiveRecording {
            started: std::time::Instant::now(),
            plugin: plugin.to_owned(),
            recording,
        });
        Ok(())
    }

    pub(in crate::player) fn stop_capture_recording(&mut self) {
        let Some(ActiveRecording { mut recording, .. }) = self.capture.active.take() else {
            return;
        };
        let cancel = self.capture.cancel_encoding.clone();
        let result = self
            .mpv
            .as_ref()
            .context("The playback session ended")
            .and_then(|mpv| {
                match &mut recording {
                    Writer::Original(r) => r.stop(mpv)?,
                    #[cfg(windows)]
                    Writer::Enhanced(r) => r.stop(mpv)?,
                }
                Ok(thread::Builder::new()
                    .name("openplayer-recording".into())
                    .spawn(move || match recording {
                        Writer::Original(r) => r.finish_with_details(&cancel),
                        #[cfg(windows)]
                        Writer::Enhanced(r) => r.finish(&cancel),
                    })?)
            });
        self.capture.output = Some(result);
    }

    pub(in crate::player) fn poll_capture_recording(&mut self) -> Option<Result<SavedRecording>> {
        #[cfg(windows)]
        if let Some(ActiveRecording {
            recording: Writer::Enhanced(r),
            ..
        }) = &self.capture.active
            && r.ended()
        {
            self.stop_capture_recording();
        }
        let output = self.capture.output.as_ref()?;
        if output.as_ref().is_ok_and(|worker| !worker.is_finished()) {
            return None;
        }
        self.capture.join()
    }
}
