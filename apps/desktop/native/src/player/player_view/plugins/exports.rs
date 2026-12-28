use super::views::library::{Playing, Relay};
use crate::player::{
    capture::{Excerpt, export},
    controller::Controller,
};
use anyhow::{Context, Result, ensure};
use openplayer_plugin_sdk::{ExportFormat, RecordingFormat, VideoExport};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    },
};

#[derive(Clone)]
pub(super) enum Media {
    File(PathBuf),
    Library(Arc<Relay>),
    Http(String),
}

pub(super) struct Job {
    pub(super) media: Media,
    options: VideoExport,
    range: Excerpt,
    directory: PathBuf,
}

impl Job {
    pub(super) fn current(
        controller: &Controller,
        library: Option<&Playing>,
        source: &str,
        duration_ms: u64,
        options: VideoExport,
        progress: Arc<AtomicU8>,
    ) -> Result<Self> {
        let (mpv, active) = controller.plugin_media().context("Open a video first")?;
        ensure!(active == source, "The current video changed");
        let (start_ms, end_ms) = options.bounds(duration_ms).map_err(anyhow::Error::msg)?;
        let media = if controller.local_video_source() == Some(source) {
            Media::File(PathBuf::from(source))
        } else {
            ensure!(
                mpv.get_property::<bool>("seekable").unwrap_or(false),
                "A live stream needs a cached range"
            );
            if let Some(relay) =
                library.and_then(|l| l.export_relay(controller.media_generation(), source))
            {
                Media::Library(relay)
            } else {
                openplayer_plugin_runtime::network::http_url(source)?;
                Media::Http(source.to_owned())
            }
        };
        Ok(Self {
            media,
            options,
            range: Excerpt {
                start_ms,
                end_ms,
                progress,
            },
            directory: controller.capture_options().output_directory()?,
        })
    }

    pub(super) fn selected(
        controller: &Controller,
        media: Media,
        duration: u64,
        options: VideoExport,
    ) -> Result<Self> {
        let (start_ms, end_ms) = options.bounds(duration).map_err(anyhow::Error::msg)?;
        Ok(Self {
            media,
            options,
            range: Excerpt {
                start_ms,
                end_ms,
                progress: Arc::default(),
            },
            directory: controller.capture_options().output_directory()?,
        })
    }

    pub(super) fn run(&self, control: &export::Control) -> Result<PathBuf> {
        let relay;
        let source = match &self.media {
            Media::File(path) => {
                if !export::available()
                    && matches!(self.options.format, ExportFormat::Mp4 | ExportFormat::Mkv)
                    && self.options
                        == (VideoExport {
                            format: self.options.format,
                            start_ms: self.options.start_ms,
                            end_ms: self.options.end_ms,
                            ..Default::default()
                        })
                {
                    let format = if self.options.format == ExportFormat::Mp4 {
                        RecordingFormat::Mp4
                    } else {
                        RecordingFormat::Mkv
                    };
                    return self
                        .range
                        .export(path, &self.directory, format, &control.cancelled);
                }
                export::Input::Local(path)
            }
            Media::Library(session) => export::Input::Relay(session.url()),
            Media::Http(url) => {
                relay = Relay::start(openplayer_sources::Stream {
                    url: url.clone(),
                    headers: vec![],
                })?;
                export::Input::Relay(relay.url())
            }
        };
        export::export(source, &self.directory, &self.options, &self.range, control)
    }
}

use super::PlayerView;
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

const LIMIT: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum State {
    Waiting,
    Held,
    Running,
    Paused,
    Cancelling,
    Cancelled,
    Failed,
    Saved,
}

impl State {
    fn active(self) -> bool {
        matches!(self, Self::Running | Self::Paused | Self::Cancelling)
    }
    fn terminal(self) -> bool {
        matches!(self, Self::Saved | Self::Cancelled | Self::Failed)
    }
}

#[derive(Deserialize, Clone, Copy, Debug)]
#[serde(rename_all = "camelCase")]
pub(super) enum Action {
    Pause,
    Resume,
    Cancel,
    Retry,
    First,
    Remove,
}

#[derive(Serialize, Deserialize)]
struct Pending {
    id: u64,
    plugin: String,
    approval: String,
    file: PathBuf,
    #[cfg(windows)]
    #[serde(default)]
    effects: Option<export::offline::Plan>,
    options: VideoExport,
    end_ms: u64,
}

pub(super) struct Entry {
    pub id: u64,
    plugin: String,
    approval: String,
    private: bool,
    job: Option<Arc<Job>>,
    pub name: String,
    pub state: State,
    pub output: Option<PathBuf>,
    pub failure: Option<String>,
    clock: Option<Instant>,
    elapsed: Duration,
    control: Arc<export::Control>,
}

impl Entry {
    fn new(id: u64, plugin: &str, approval: &str, job: Job, private: bool) -> Self {
        let name = match &job.media {
            Media::File(file) => file
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            Media::Http(_) | Media::Library(_) => String::new(),
        };
        Self {
            id,
            plugin: plugin.into(),
            approval: approval.into(),
            private,
            name: format!(
                "#{id}  {}  {name}",
                job.options.format.extension().to_uppercase()
            ),
            job: Some(Arc::new(job)),
            state: State::Waiting,
            output: None,
            failure: None,
            clock: None,
            elapsed: Duration::ZERO,
            control: Arc::default(),
        }
    }

    fn pending(&self) -> Option<Pending> {
        if self.private || self.state.terminal() || self.state == State::Cancelling {
            return None;
        }
        let job = self.job.as_ref()?;
        let Media::File(file) = &job.media else {
            return None;
        };
        Some(Pending {
            id: self.id,
            plugin: self.plugin.clone(),
            approval: self.approval.clone(),
            file: file.clone(),
            #[cfg(windows)]
            effects: self.control.effects.clone(),
            options: job.options.clone(),
            end_ms: job.range.end_ms,
        })
    }

    pub(super) fn progress(&self) -> u8 {
        if self.state == State::Saved {
            return 100;
        }
        self.job
            .as_ref()
            .map_or(0, |j| j.range.progress.load(Ordering::Acquire).min(99))
    }

    pub(super) fn estimate(&self) -> Option<(f64, u64)> {
        let range = &self.job.as_ref()?.range;
        let elapsed = (self.elapsed + self.clock?.elapsed()).as_secs_f64();
        let fraction = self.progress() as f64 / 100.;
        if elapsed < 1. || fraction == 0. {
            return None;
        }
        let speed = (range.end_ms - range.start_ms) as f64 * fraction / 1000. / elapsed;
        Some((speed, (elapsed * (1. - fraction) / fraction).ceil() as u64))
    }

    fn cancel(&mut self) {
        self.control.cancelled.store(true, Ordering::Release);
        self.state = if self.state.active() {
            State::Cancelling
        } else {
            State::Cancelled
        };
        self.job = None;
    }
}

#[derive(Default)]
pub(super) struct Queue {
    entries: Vec<Entry>,
    next: u64,
    pub reveal: bool,
    confirming: bool,
    exiting: bool,
}

impl Drop for Queue {
    fn drop(&mut self) {
        for e in &self.entries {
            e.control.cancelled.store(true, Ordering::Release);
        }
    }
}

impl Queue {
    pub(super) fn remaining(&self) -> usize {
        LIMIT - self.entries.iter().filter(|e| !e.state.terminal()).count()
    }
    pub(super) fn list<'a>(
        &'a self,
        plugin: &'a str,
        private: bool,
    ) -> impl Iterator<Item = &'a Entry> {
        self.entries
            .iter()
            .filter(move |e| e.plugin == plugin && e.private == private)
    }

    fn save(&self) -> Option<String> {
        let list = self
            .entries
            .iter()
            .filter_map(Entry::pending)
            .collect::<Vec<_>>();
        if list.is_empty() {
            None
        } else {
            serde_json::to_string(&list).ok()
        }
    }
    fn restore(&mut self, data: &str, directory: PathBuf) {
        let Ok(list) = serde_json::from_str::<Vec<Pending>>(data) else {
            return;
        };
        for p in list.into_iter().take(LIMIT) {
            if !p.file.is_absolute()
                || p.id == 0
                || p.id > i64::MAX as u64
                || self.entries.iter().any(|e| e.id == p.id)
            {
                continue;
            }
            let Ok((start_ms, end_ms)) = p.options.bounds(p.end_ms) else {
                continue;
            };
            self.next = self.next.max(p.id);
            let job = Job {
                media: Media::File(p.file),
                options: p.options,
                range: Excerpt {
                    start_ms,
                    end_ms,
                    progress: Arc::default(),
                },
                directory: directory.clone(),
            };
            let mut e = Entry::new(p.id, &p.plugin, &p.approval, job, false);
            #[cfg(windows)]
            {
                Arc::get_mut(&mut e.control).unwrap().effects = p.effects;
            }
            // A restored path must never trigger an unattended read on startup.
            e.state = State::Held;
            self.entries.push(e);
        }
    }
    fn start(&mut self) -> Option<(u64, Arc<Job>, Arc<export::Control>)> {
        if self.entries.iter().any(|e| e.state.active()) {
            return None;
        }
        let e = self
            .entries
            .iter_mut()
            .find(|e| e.state == State::Waiting)?;
        e.state = State::Running;
        e.clock = Some(Instant::now());
        Some((e.id, e.job.clone()?, e.control.clone()))
    }

    fn apply(&mut self, plugin: &str, private: bool, id: u64, action: Action) -> Result<()> {
        let i = self
            .entries
            .iter()
            .position(|e| e.id == id && e.plugin == plugin && e.private == private)
            .context("Unknown export")?;
        let e = &mut self.entries[i];
        match (action, e.state) {
            (Action::Pause, State::Waiting) => e.state = State::Held,
            (Action::Pause, State::Running) => {
                ensure!(export::available(), "Pause requires FFmpeg");
                e.control.paused.store(true, Ordering::Release);
                e.elapsed += e.clock.take().map_or(Duration::ZERO, |s| s.elapsed());
                e.state = State::Paused;
            }
            (Action::Resume, State::Held) => e.state = State::Waiting,
            (Action::Resume, State::Paused) => {
                e.control.paused.store(false, Ordering::Release);
                e.state = State::Running;
                e.clock = Some(Instant::now());
            }
            (Action::Retry, State::Failed) => {
                let job = e.job.as_ref().context("Select the media again")?;
                job.range.progress.store(0, Ordering::Release);
                e.control = Arc::new(export::Control {
                    #[cfg(windows)]
                    effects: e.control.effects.clone(),
                    ..Default::default()
                });
                e.failure = None;
                e.elapsed = Duration::ZERO;
                e.state = State::Waiting;
            }
            (Action::Cancel, s) if !s.terminal() => e.cancel(),
            (Action::Remove, s) if s.terminal() => {
                self.entries.remove(i);
            }
            (Action::First, State::Waiting | State::Held) => {
                let e = self.entries.remove(i);
                let before = self
                    .entries
                    .iter()
                    .position(|other| matches!(other.state, State::Waiting | State::Held))
                    .unwrap_or(self.entries.len());
                self.entries.insert(before, e);
            }
            _ => anyhow::bail!("Export action unavailable"),
        }
        Ok(())
    }
}

impl PlayerView {
    pub(in crate::player::player_view) fn exports_block_close(&self) -> bool {
        let q = &self.plugins.exports;
        q.exiting || q.confirming || q.entries.iter().any(|entry| !entry.state.terminal())
    }

    pub(in crate::player::player_view) fn may_close_after_exports(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        use gpui::{PromptButton, PromptLevel};
        if !self.exports_block_close() {
            #[cfg(target_os = "linux")]
            self.flush_x11_layout(window, cx);
            return true;
        }
        let q = &mut self.plugins.exports;
        if q.exiting || q.confirming {
            return false;
        }
        q.confirming = true;
        let answer = window.prompt(
            PromptLevel::Warning,
            &self.ui.label("plugins.exportClosing"),
            Some(&self.ui.label("plugins.exportRecovery")),
            &[
                PromptButton::Cancel(self.ui.label("plugins.exportStay")),
                PromptButton::Other(self.ui.label("plugins.exportQuit")),
            ],
            cx,
        );
        let player = self.playback_window();
        cx.spawn(async move |_, cx| {
            let leave = matches!(answer.await, Ok(1));
            if player
                .update(cx, |v, _, _| {
                    let q = &mut v.plugins.exports;
                    q.confirming = false;
                    if leave {
                        q.exiting = true;
                        for entry in &q.entries {
                            entry.control.cancelled.store(true, Ordering::Release);
                        }
                    }
                })
                .is_err()
                || !leave
            {
                return;
            }
            // Wait for the encoder to reap its child and remove the temporary
            // output. Preserve the pending list for manual recovery on launch.
            loop {
                if player
                    .update(cx, |v, window, _| {
                        if v.plugins.exports.entries.iter().any(|e| e.state.active()) {
                            return false;
                        }
                        window.remove_window();
                        true
                    })
                    .unwrap_or(true)
                {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(60))
                    .await;
            }
        })
        .detach();
        false
    }

    pub(super) fn sync_export_queue(&mut self, first: bool) {
        if first
            && let Some(data) = self.controller.take_export_queue()
            && let Ok(directory) = self.controller.capture_options().output_directory()
        {
            self.plugins.exports.restore(&data, directory);
        }
        let registry = self.plugins.registry.as_ref();
        let queue = &mut self.plugins.exports;
        let before = queue.entries.len();
        queue.entries.retain_mut(|e| {
            let valid = registry.is_some_and(|r| {
                r.approval_key(&e.plugin) == Some(e.approval.as_str())
                    && self
                        .controller
                        .plugin_enabled(&e.approval, r.is_bundled(&e.plugin))
            });
            #[cfg(windows)]
            let valid = valid
                && e.control.effects.as_ref().is_none_or(|plan| {
                    plan.providers().all(|provider| {
                        registry.is_some_and(|r| {
                            r.approval_key(&provider.id) == Some(provider.approval.as_str())
                                && self.controller.plugin_enabled(&provider.approval, false)
                        })
                    })
                });
            if !valid {
                e.cancel();
            }
            valid || e.state.active()
        });
        if before != queue.entries.len()
            || queue.entries.iter().any(|e| e.state == State::Cancelling)
        {
            self.controller.save_export_queue(queue.save());
        }
    }

    #[cfg(windows)]
    pub(in crate::player::player_view) fn export_effects(
        &self,
        options: &VideoExport,
    ) -> Result<Option<export::offline::Plan>> {
        use export::offline::{Plan, ProviderId};
        use openplayer_video_effects::VideoEffect;
        if !options.enhanced {
            return Ok(None);
        }
        let cfg = self
            .enhancement_config()
            .context(self.ui.label("plugins.exportEnableEffect").to_string())?;
        let provider = |effect| -> Result<ProviderId> {
            let panel = self
                .plugins
                .video_effect_panel(effect)
                .context("Missing active video provider")?;
            let registry = self
                .plugins
                .registry
                .as_ref()
                .context("Missing plugin registry")?;
            ensure!(
                registry.approval_key(&panel.plugin) == Some(panel.approval.as_str())
                    && self.is_plugin_enabled(registry, &panel.plugin),
                "Video provider disabled"
            );
            Ok(ProviderId {
                id: panel.plugin.clone(),
                approval: panel.approval.clone(),
            })
        };
        ensure!(
            cfg.supports_output(openplayer_plugin_sdk::native::output::OFFLINE),
            "{}",
            self.ui.label("plugins.captureProxy")
        );
        let generator = match cfg.frame_generation() {
            Some((_, n)) => Some((provider(VideoEffect::FrameGeneration)?, n)),
            None => None,
        };
        let filter = if cfg.neural_rendering.is_some() {
            Some(provider(VideoEffect::NeuralRendering)?)
        } else {
            None
        };
        let settings = cfg.interpolation_settings;
        Ok(Some(Plan {
            filter,
            generator,
            params: self.controller.neural_rendering_parameters(),
            gpus: cfg.gpus,
            settings: settings
                .values
                .get(..settings.count as usize)
                .context("Invalid provider settings")?
                .to_vec(),
            device: options.nvenc_device,
        }))
    }

    pub(super) fn enqueue_export(
        &mut self,
        plugin: &str,
        approval: &str,
        job: Job,
        cx: &mut gpui::Context<Self>,
    ) -> Result<u64> {
        ensure!(
            self.plugins
                .registry
                .as_ref()
                .is_some_and(|r| r.approval_key(plugin) == Some(approval)
                    && self.is_plugin_enabled(r, plugin)),
            "Export permission changed"
        );
        #[cfg(windows)]
        let effects = self.export_effects(&job.options)?;
        #[cfg(not(windows))]
        ensure!(
            !job.options.enhanced,
            "Offline enhancement requires Windows"
        );
        let q = &mut self.plugins.exports;
        ensure!(!q.exiting, "Player closing");
        if q.entries.len() >= LIMIT
            && let Some(i) = q.entries.iter().position(|e| e.state.terminal())
        {
            q.entries.remove(i);
        }
        ensure!(q.entries.len() < LIMIT, "Export queue full");
        q.next += 1;
        let id = q.next;
        q.entries.push(Entry::new(
            id,
            plugin,
            approval,
            job,
            self.controller.private_session(),
        ));
        #[cfg(windows)]
        {
            Arc::get_mut(&mut q.entries.last_mut().unwrap().control)
                .unwrap()
                .effects = effects;
        }
        self.pump_exports(cx);
        Ok(id)
    }

    pub(super) fn export_action(
        &mut self,
        plugin: &str,
        id: u64,
        action: Action,
        cx: &mut gpui::Context<Self>,
    ) -> Result<()> {
        self.plugins
            .exports
            .apply(plugin, self.controller.private_session(), id, action)?;
        self.pump_exports(cx);
        Ok(())
    }

    fn pump_exports(&mut self, cx: &mut gpui::Context<Self>) {
        self.controller
            .save_export_queue(self.plugins.exports.save());
        cx.notify();
        if self.plugins.exports.exiting {
            return;
        }
        let Some((id, job, control)) = self.plugins.exports.start() else {
            return;
        };
        let worker = cx
            .background_executor()
            .spawn(async move { job.run(&control) });
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(300))
                    .await;
                if this
                    .update(cx, |v, cx| {
                        let Some(e) = v
                            .plugins
                            .exports
                            .entries
                            .iter_mut()
                            .find(|e| e.id == id && e.state.active())
                        else {
                            return false;
                        };
                        if e.state == State::Paused && !e.control.paused.load(Ordering::Acquire) {
                            e.state = State::Running;
                            e.clock = Some(Instant::now());
                        }
                        if v.plugins
                            .view
                            .as_ref()
                            .is_some_and(|view| view.plugin == e.plugin)
                        {
                            cx.notify();
                        }
                        true
                    })
                    .ok()
                    != Some(true)
                {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let result = worker.await;
            let _ = this.update(cx, |v, cx| {
                let q = &mut v.plugins.exports;
                let Some(e) = q.entries.iter_mut().find(|e| e.id == id) else {
                    return;
                };
                e.clock = None;
                if q.exiting && result.is_err() && e.state != State::Cancelling {
                    e.state = State::Held;
                    return;
                }
                match result {
                    Ok(path) => {
                        if q.reveal
                            && e.state != State::Cancelling
                            && e.private == v.controller.private_session()
                        {
                            cx.reveal_path(&path);
                        }
                        e.output = Some(path);
                        e.job = None;
                        e.state = State::Saved;
                    }
                    Err(_) if e.state == State::Cancelling => e.state = State::Cancelled,
                    Err(err) => {
                        e.state = State::Failed;
                        e.failure = Some(err.to_string());
                    }
                }
                v.sync_export_queue(false);
                v.pump_exports(cx);
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn local(id: u64, private: bool) -> Entry {
        let root = std::env::temp_dir();
        let job = Job {
            media: Media::File(root.join(format!("video-{id}.mp4"))),
            directory: root,
            options: Default::default(),
            range: Excerpt {
                start_ms: 0,
                end_ms: 5000,
                progress: Arc::default(),
            },
        };
        Entry::new(id, "owner", "grant", job, private)
    }

    #[test]
    fn export_queue_serial_ownership_and_cancel() {
        let mut q = Queue::default();
        q.entries
            .extend([local(1, false), local(2, false), local(3, false)]);
        assert!(q.apply("other", false, 1, Action::Cancel).is_err());
        assert!(q.apply("owner", true, 1, Action::Cancel).is_err());
        q.apply("owner", false, 1, Action::Pause).unwrap();
        q.apply("owner", false, 3, Action::First).unwrap();
        let (id, _, control) = q.start().unwrap();
        assert_eq!(id, 3);
        assert!(q.start().is_none());
        q.apply("owner", false, 3, Action::Cancel).unwrap();
        assert!(control.cancelled.load(Ordering::Acquire));
        assert!(q.start().is_none(), "wait for child exit");
        q.entries[0].state = State::Cancelled;
        assert_eq!(q.start().unwrap().0, 2);
    }

    #[test]
    fn export_queue_only_restores_pending_public_files_on_request() {
        let mut q = Queue::default();
        let mut remote = local(4, false);
        Arc::get_mut(remote.job.as_mut().unwrap()).unwrap().media =
            Media::Http("https://host/secret".into());
        q.entries
            .extend([local(1, false), local(2, true), local(3, false), remote]);
        q.apply("owner", false, 3, Action::Cancel).unwrap();
        q.start().unwrap();
        let json = q.save().unwrap();
        for needle in ["video-2", "video-3", "secret"] {
            assert!(!json.contains(needle));
        }
        let mut restored = Queue::default();
        restored.restore(&json, std::env::temp_dir());
        assert_eq!(restored.entries.len(), 1);
        assert!(restored.start().is_none());
        restored.apply("owner", false, 1, Action::Resume).unwrap();
        let (_, _, control) = restored.start().unwrap();
        drop(restored);
        assert!(control.cancelled.load(Ordering::Acquire));
    }
}
