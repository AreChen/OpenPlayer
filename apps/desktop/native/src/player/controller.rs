#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
mod access;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
mod restart;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub(super) use restart::ResumePlayback;
mod capture;
mod key_seek;
use key_seek::KeySeek;
mod media;
mod preferences;
#[cfg(test)]
mod tests;
mod ui;
pub(super) use ui::LayoutSnapshot;
pub(super) use ui::transfer::Portable;
pub(super) use ui::valid_accent;

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use openplayer_backend_mpv as backend;
use openplayer_backend_mpv::Mpv;
use openplayer_core::{EndAction, PlaybackCommand, PlaybackQueue, PlaybackSession, Repeat};
use openplayer_media::Media;
use openplayer_plugin_sdk::SubtitleStyleSetting;
use serde_json::Value;

use crate::{
    media_paths::collect_media_files_from_paths,
    playback_store::{
        HistoryWriter, MediaPlaybackSettingsUpdate, NetworkStreamHistoryEntry,
        NetworkStreamHistoryUpdate, PlaybackHistoryEntry, PlaybackHistoryUpdate, PlaybackSettings,
        PlaybackSettingsUpdate, PlaybackStore, network_stream,
    },
};

use self::preferences::{Preferences, storage_directory};

pub(super) fn plugin_open_profile() -> PathBuf {
    storage_directory().join("plugin-open")
}

/// Keep the profile occupied from startup through shutdown. The bridge
/// serializes default launches and may explicitly request a second player.
pub(super) fn desktop_presence(requested: Option<&Path>) -> Option<std::fs::File> {
    let profile = storage_directory();
    if requested.is_some_and(|path| path != profile)
        || !openplayer_control::launch_enabled(&profile)
    {
        return None;
    }
    let lease = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(profile.join("ai-desktop.lock"))
        .ok()?;
    lease.try_lock_shared().ok()?;
    Some(lease)
}

#[cfg(windows)]
pub(super) fn offline_permissions() -> Result<(PathBuf, BTreeMap<String, bool>)> {
    let root = storage_directory();
    let key = preferences::PLUGIN_ENABLEMENT;
    let path = root.join("openplayer-settings.redb");
    // redb permits a single process at a time. Other writes are short lived.
    for attempt in 0..=20 {
        match openplayer_storage::settings(&path, [key]) {
            Ok(values) => {
                if let Some(value) = values.get(key) {
                    return Ok((root, serde_json::from_str(value)?));
                }
            }
            Err(e) if attempt == 20 => return Err(e),
            Err(_) => {}
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    anyhow::bail!("No enabled video providers")
}
#[cfg(windows)]
use super::video::{
    ComputeGpuId, ComputeGpuPreferences, FrameGenerationResolution, NeuralRenderingParameters,
    VideoEffect,
};
use super::{
    browser_options::BrowserOptions,
    subtitle_style::SubtitleStyle,
    ui_state::{HistoryEntry, NamedItem, UiState},
};

const SETTINGS_DELAY: Duration = Duration::from_millis(350);
const HISTORY_INTERVAL: Duration = Duration::from_secs(5);

fn named_item(media: &Media) -> NamedItem {
    // Resolve once per load. A network title may contain a URL or credentials.
    let filename = if media.network {
        None
    } else {
        Path::new(&media.source)
            .file_name()
            .and_then(|name| name.to_str())
            .map(|s| s.replace(['\r', '\n', '\t'], " ").into())
    };
    NamedItem {
        name: media.name.clone(),
        filename,
    }
}

#[cfg(windows)]
#[derive(Clone, PartialEq)]
struct StartupSettings {
    speed: f64,
    muted: bool,
    volume: f64,
    fill: bool,
    picture: super::picture::Picture,
    subtitles: SubtitleStyle,
}

#[cfg(windows)]
impl StartupSettings {
    fn apply(&self, mpv: &Mpv) -> Result<()> {
        mpv.set_property("speed", self.speed)?;
        if let Err(err) = self.picture.apply_changes(mpv, Default::default()) {
            eprintln!("Restore video adjustments: {err}");
        }
        mpv.set_property("mute", self.muted)?;
        if self.subtitles != SubtitleStyle::default() {
            self.subtitles.apply(mpv)?;
        }
        mpv.set_property("panscan", if self.fill { 1.0 } else { 0.0 })?;
        mpv.set_property("volume", self.volume)?;
        Ok(())
    }
}

#[cfg(windows)]
pub(super) struct StartupFile {
    settings: StartupSettings,
    media: Media,
    hwdec: &'static str,
    generation: u64,
    resume: f64,
}

#[cfg(windows)]
impl StartupFile {
    pub(super) fn preload(&self, mpv: &Mpv) -> Result<bool> {
        let path = Path::new(&self.media.source);
        if !mpv.isolated() || !crate::media_paths::local_disk_path(path) || !path.is_file() {
            return Ok(false);
        }
        // Configure before loadfile. Synchronous changes during decoder setup
        // can block the same pipe that carries the first render request.
        mpv.set_property("pause", true)?;
        mpv.set_property("hwdec", self.hwdec)?;
        self.settings.apply(mpv)?;
        backend::loadfile(mpv, &self.media, self.resume)?;
        openplayer_renderer::Cadence::mark_startup("preload_sent");
        Ok(true)
    }
}

#[cfg(windows)]
#[derive(Default)]
struct Replacement {
    events: backend::PlaybackEvents,
    deadline: Option<Instant>,
}

#[cfg(windows)]
impl Replacement {
    fn waiting(&self, now: Instant) -> bool {
        // EndFile and an old redraw may still refer to the outgoing file.
        // StartFile resets any earlier restart in the accumulated batch.
        self.deadline.is_some_and(|limit| now < limit)
            && match &self.events.load {
                None => true,
                Some(Ok(())) => !self.events.restarted,
                Some(Err(_)) => false,
            }
    }
}

pub(super) struct NamedQueue {
    pub(super) title: String,
    pub(super) baseline: Arc<[u64]>,
}

pub(super) struct Controller {
    mpv: Option<Arc<Mpv>>,
    #[cfg(windows)]
    preloaded: Option<std::sync::Weak<Mpv>>,
    #[cfg(windows)]
    replacement: Option<Replacement>,
    #[cfg(unix)]
    rotation: backend::SoftwareRotation,
    pending_resume: Option<f64>,
    first_frame_deadline: Option<Instant>,
    key_seek: Option<KeySeek>,
    resume_paused: bool,
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    file_loops: Option<i64>,
    ui: UiState,
    queue: PlaybackQueue,
    pub(super) named_queue: Option<NamedQueue>,
    private_queue: bool,
    media_generation: u64,
    finished_episode: bool,
    current: Option<Media>,
    session: PlaybackSession,
    history: Arc<Vec<PlaybackHistoryEntry>>,
    history_writer: HistoryWriter,
    stream_history: Arc<Vec<NetworkStreamHistoryEntry>>,
    store_path: PathBuf,
    preferences: Preferences,
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    pub(super) media_access: access::MediaAccess,
    stream_cache: super::capture::cache::Pool,
    pending_exports: Option<String>,
    plugin_data: BTreeMap<String, String>,
    plugin_enablement: BTreeMap<String, bool>,
    plugin_playback_controls: BTreeMap<String, bool>,
    // Visibility overrides relative to each control's default. The legacy
    // key hides standard controls and opts in to optional ones like shuffle.
    hidden_native_playback_controls:
        std::collections::BTreeSet<super::toolbar::NativePlaybackControl>,
    capture: capture::Capture,
    #[cfg(windows)]
    pub(super) picture: super::picture::Picture,
    subtitle_style: SubtitleStyle,
    #[cfg(windows)]
    frame_generation_resolution: FrameGenerationResolution,
    #[cfg(windows)]
    neural_rendering: NeuralRenderingParameters,
    #[cfg(windows)]
    compute_gpus: ComputeGpuPreferences,
    favorite_directories: Vec<PathBuf>,
    favorite_media: media::Favorites,
    media_browser_options: BrowserOptions,
    last_media_directory: Option<PathBuf>,
    playback: PlaybackSettings,
    pending_settings: PlaybackSettingsUpdate,
    settings_due: Option<Instant>,
    last_history: Instant,
    cleared_at: Option<f64>,
    queue_stopped: bool,
    sidecar_tracks: Vec<i64>,
    sidecars: media::Sidecars,
    subtitle_selected: bool,
}

impl Controller {
    pub(super) fn new(startup_media: Vec<PathBuf>) -> Self {
        Self::with_storage(storage_directory(), startup_media)
    }

    fn with_storage(directory: PathBuf, startup_media: Vec<PathBuf>) -> Self {
        let store_path = directory.join("playback-history.redb");
        let preferences = Preferences::new(directory.join("openplayer-settings.redb"));
        let mut controller = Self {
            mpv: None,
            #[cfg(windows)]
            preloaded: None,
            #[cfg(windows)]
            replacement: None,
            #[cfg(unix)]
            rotation: Default::default(),
            pending_resume: None,
            first_frame_deadline: None,
            key_seek: None,
            resume_paused: false,
            #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
            file_loops: None,
            ui: UiState::default(),
            queue: PlaybackQueue::default(),
            private_queue: false,
            named_queue: None,
            media_generation: 0,
            finished_episode: false,
            current: None,
            session: PlaybackSession::default(),
            history: Arc::default(),
            history_writer: HistoryWriter::new(store_path.clone()),
            stream_history: Arc::default(),
            store_path,
            preferences,
            #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
            media_access: Default::default(),
            stream_cache: Default::default(),
            pending_exports: None,
            plugin_data: BTreeMap::new(),
            plugin_enablement: BTreeMap::new(),
            plugin_playback_controls: BTreeMap::new(),
            hidden_native_playback_controls: Default::default(),
            capture: capture::Capture::default(),
            #[cfg(windows)]
            picture: Default::default(),
            subtitle_style: SubtitleStyle::default(),
            #[cfg(windows)]
            frame_generation_resolution: FrameGenerationResolution::default(),
            #[cfg(windows)]
            neural_rendering: NeuralRenderingParameters::default(),
            #[cfg(windows)]
            compute_gpus: ComputeGpuPreferences::default(),
            favorite_directories: Vec::new(),
            favorite_media: media::Favorites::default(),
            media_browser_options: BrowserOptions::default(),
            last_media_directory: None,
            playback: PlaybackSettings::default(),
            pending_settings: PlaybackSettingsUpdate::default(),
            settings_due: None,
            last_history: Instant::now(),
            cleared_at: None,
            queue_stopped: false,
            sidecar_tracks: Vec::new(),
            sidecars: Default::default(),
            subtitle_selected: false,
        };
        if let Err(error) = controller.restore_settings() {
            controller.report_error(error);
        }
        let paths = startup_media
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect();
        controller.playback(PlaybackCommand::Open(paths));
        controller
    }

    pub(super) fn awaiting_playback_core(&self) -> bool {
        self.pending_resume.is_some()
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    pub(super) fn needs_local_worker(&self) -> bool {
        self.current.as_ref().is_some_and(|media| !media.network)
    }

    #[cfg(windows)]
    fn startup_settings(&self) -> StartupSettings {
        StartupSettings {
            speed: self.playback.playback_speed,
            muted: self.ui.muted,
            volume: self.playback.volume,
            fill: self.playback.video_fill,
            picture: self.picture,
            subtitles: self.subtitle_style.clone(),
        }
    }

    #[cfg(windows)]
    pub(super) fn startup_file(&self, paths: &[PathBuf]) -> Option<StartupFile> {
        let [path] = paths else { return None };
        crate::media_paths::disk_letter(path)?;
        if self.awaiting_playback_core() || !crate::media_paths::is_supported_media_path(path) {
            return None;
        }
        let source = media::mpv_path(path.to_str()?.trim().to_owned());
        let resume = if self.ui.incognito {
            0.
        } else {
            HistoryWriter::cached_resume_position(&self.history, &source).or_else(|| {
                // When the visible history is full, keep startup in parallel
                // with the UI. accept_preload checks the final position again.
                PlaybackStore::probe_resume(&self.store_path, &source)
            })?
        };
        Some(StartupFile {
            settings: self.startup_settings(),
            media: Media::local(source),
            hwdec: self.hardware_decode(),
            generation: self.media_generation.wrapping_add(1),
            resume,
        })
    }

    #[cfg(windows)]
    pub(super) fn accept_preload(&mut self, file: &StartupFile, mpv: &Arc<Mpv>) -> bool {
        if file.generation != self.media_generation
            || file.settings != self.startup_settings()
            || file.hwdec != self.hardware_decode()
            || self.pending_resume != Some(file.resume)
            || self.current.as_ref() != Some(&file.media)
            || !mpv.isolated()
        {
            return false;
        }
        self.preloaded = Some(Arc::downgrade(mpv));
        true
    }

    /// Hold the clock during the first shader draw on a fresh local video.
    #[cfg(windows)]
    pub(super) fn prepare_first_frame(&mut self, mpv: &Mpv) -> Result<()> {
        if self.current.as_ref().is_some_and(|item| !item.network) {
            // The validated preload already paused this exact core before
            // loadfile. A second synchronous IPC can queue behind decoder init
            // and stop the UI from attaching its presentation surface.
            if !self
                .preloaded
                .as_ref()
                .is_some_and(|ready| std::ptr::eq(ready.as_ptr(), mpv))
            {
                mpv.set_property("pause", true)?;
            }
            self.first_frame_deadline =
                (!self.resume_paused).then(|| Instant::now() + Duration::from_millis(550));
        }
        Ok(())
    }

    #[cfg(windows)]
    pub(super) fn starting_file(&self) -> Option<&Path> {
        self.first_frame_deadline?;
        Some(Path::new(&self.current.as_ref()?.source))
    }

    #[cfg(windows)]
    pub(super) fn replacing_playing_file(&self) -> Option<&Path> {
        self.replacement.as_ref()?;
        Some(Path::new(&self.current.as_ref()?.source))
    }

    #[cfg(windows)]
    pub(super) fn defer_replacement_queries(&mut self) {
        if let Some(pending) = self.replacement.as_mut() {
            pending
                .deadline
                .get_or_insert_with(|| Instant::now() + Duration::from_millis(300));
        }
    }

    fn release_first_frame(&mut self) -> Result<()> {
        if self.first_frame_deadline.is_some() {
            if let Some(mpv) = &self.mpv {
                mpv.set_property("pause", false)?;
            }
            self.first_frame_deadline = None;
        }
        Ok(())
    }

    #[cfg(windows)]
    pub(super) fn release_startup_clock(&mut self) {
        if let Err(error) = self.release_first_frame() {
            self.report_error(error);
        }
    }

    pub(super) fn attach_playback_core(&mut self, mpv: Arc<Mpv>) -> Result<()> {
        let media = self.current.as_ref().context("no pending media to play")?;
        let resume = self.pending_resume.context("no pending playback request")?;
        // The user may replace a URL with a local item while GPU setup is in flight.
        // Check the selected context again at the last hand-off before loadfile.
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        anyhow::ensure!(
            mpv.isolated() != media.network,
            "wrong media process for this source"
        );
        #[cfg(windows)]
        let preloaded = self
            .preloaded
            .take()
            .is_some_and(|ready| ready.ptr_eq(&Arc::downgrade(&mpv)));
        #[cfg(windows)]
        if !preloaded {
            mpv.set_property("hwdec", self.hardware_decode())?;
            self.startup_settings().apply(&mpv)?;
            backend::loadfile(&mpv, media, resume)?;
        }
        #[cfg(unix)]
        {
            mpv.set_property("speed", self.playback.playback_speed)?;
            mpv.set_property("hwdec", self.hardware_decode())?;
            // Linux cores already default to fast conversion. Only the precision
            // override needs an extra worker round trip before the first frame.
            #[cfg(target_os = "linux")]
            if self.ui.high_precision_color
                && let Err(error) = mpv.set_property("sws-fast", false)
            {
                eprintln!("Could not enable high-precision color conversion: {error}");
            }
            mpv.set_property("mute", self.ui.muted)?;
            if self.subtitle_style != SubtitleStyle::default() {
                self.subtitle_style.apply(&mpv)?;
            }
            self.apply_video_layout(&mpv)?;
            // A paused session handed over after changing media permissions
            // must stay silent even before the first FileLoaded event.
            if self.resume_paused {
                mpv.set_property("pause", true)?;
            }
            self.load_file(&mpv, media, resume)?;
            self.rotation = Default::default();
        }
        self.mpv = Some(mpv);
        self.pending_resume = None;
        Ok(())
    }

    pub(super) fn playback_core_failed(&mut self, error: anyhow::Error) {
        self.clear_media();
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        if error.is::<super::video::WorkerUnavailable>() {
            eprintln!("OpenPlayer: {error:#}");
            #[cfg(any(windows, target_os = "macos"))]
            let key = "media.workerUnavailable";
            #[cfg(target_os = "linux")]
            let key = match openplayer_isolation::access_mode() {
                openplayer_isolation::AccessMode::Sandbox => "media.linuxWorkerUnavailable",
                openplayer_isolation::AccessMode::FullAccess => "media.openFailed",
            };
            self.ui.error = Some(super::locale::label(&self.ui.language, key).into());
            return;
        }
        self.report_error(error);
    }

    pub(super) fn should_release_playback_core(&self) -> bool {
        self.mpv.is_some() && (self.current.is_none() || self.pending_resume.is_some())
    }

    pub(super) fn detach_playback_core(&mut self) {
        debug_assert!(self.should_release_playback_core());
        self.mpv = None;
    }

    pub(super) fn poll(&mut self) {
        if let Err(error) = self.refresh(Instant::now()) {
            self.report_error(error);
        }
    }

    pub(super) fn snapshot(&self) -> Arc<UiState> {
        Arc::new(self.ui.clone())
    }

    pub(super) fn playback(&mut self, command: PlaybackCommand) {
        if let Err(error) = self.execute(command) {
            self.report_error(error);
        }
    }

    pub(super) fn take_finished_episode(&mut self) -> bool {
        std::mem::take(&mut self.finished_episode)
    }

    /// A single visible item's path for local UI inspection. Never forward a
    /// network address or the media library's authenticated relay to a probe.
    pub(super) fn playlist_path(&self, history: bool, index: usize) -> Option<&Path> {
        if history {
            return self.history.get(index).map(|entry| Path::new(&entry.path));
        }
        self.queue
            .entries()
            .get(index)
            .filter(|media| !media.network)
            .map(|media| Path::new(&media.source))
    }

    pub(super) fn queue_paths(&self) -> Vec<String> {
        if self.control_blocked() {
            return vec![];
        }
        self.queue
            .entries()
            .iter()
            .filter(|m| !m.network)
            .filter_map(|m| Path::new(&m.source).canonicalize().ok())
            .map(|p| p.to_string_lossy().into_owned())
            .collect()
    }

    pub(super) fn control_blocked(&self) -> bool {
        self.private_session() || self.private_queue
    }

    /// Internal sort input. Never expose sources (including signed stream
    /// URLs) to a control client or a plugin.
    pub(super) fn queue_entries(&self) -> &[Media] {
        self.queue.entries()
    }

    pub(super) fn queue_revision(&self) -> u64 {
        self.ui.queue_revision
    }

    pub(super) fn queue_ids(&self) -> &[u64] {
        self.queue.ids()
    }

    pub(super) fn queue_history(&self) -> Arc<Vec<PlaybackHistoryEntry>> {
        if self.control_blocked() {
            Arc::default()
        } else {
            self.history.clone()
        }
    }

    pub(super) fn queue_history_path(&self) -> Option<PathBuf> {
        (!self.control_blocked() && self.history.len() >= crate::playback_store::HISTORY_LIST_LIMIT)
            .then(|| self.store_path.clone())
    }

    pub(super) fn apply_permutation(&mut self, indices: &[usize]) -> Result<()> {
        anyhow::ensure!(
            self.queue.apply_permutation(indices),
            "Invalid playlist order"
        );
        self.refresh_queue_items();
        Ok(())
    }

    pub(super) fn media_generation(&self) -> u64 {
        self.media_generation
    }

    pub(super) fn control_profile(&self) -> PathBuf {
        self.store_path
            .parent()
            .expect("playback store directory")
            .to_owned()
    }

    pub(super) fn control_setting(&mut self, key: &str, value: Value) -> Result<()> {
        self.action(key, value)
    }

    pub(super) fn execute(&mut self, command: PlaybackCommand) -> Result<()> {
        if matches!(
            command,
            PlaybackCommand::TogglePlayback
                | PlaybackCommand::SetPaused(_)
                | PlaybackCommand::FrameForward
                | PlaybackCommand::FrameBackward
        ) {
            self.finish_key_seek()?;
        }
        match command {
            PlaybackCommand::Open(paths) => self.open_paths(paths, false)?,
            PlaybackCommand::Append(paths) => self.open_paths(paths, true)?,
            PlaybackCommand::SeekTo(seconds) => self.seek(seconds)?,
            PlaybackCommand::SeekBy(delta) => self.seek(self.ui.position + delta)?,
            PlaybackCommand::SetPaused(paused) => {
                anyhow::ensure!(self.ui.loaded, "No loaded media");
                self.first_frame_deadline = None;
                if self.session.ended() {
                    if !paused {
                        self.restart()?;
                    }
                } else {
                    let mpv = self.mpv.as_ref().context("No active playback")?;
                    if mpv.get_property::<bool>("pause")? != paused {
                        mpv.set_property("pause", paused)?;
                        self.reanchor_timeline();
                    }
                }
            }
            PlaybackCommand::TogglePlayback => {
                if self.ui.loaded
                    && !self.session.ended()
                    && let Some(mpv) = &self.mpv
                {
                    // A user pause must survive a later submission or timeout.
                    let paused = self.first_frame_deadline.take().is_none()
                        && mpv.get_property::<bool>("pause").unwrap_or(true);
                    mpv.set_property("pause", !paused)?;
                    self.reanchor_timeline();
                } else if self.session.ended() {
                    self.restart()?;
                } else if !self.ui.loading {
                    self.open_index(self.queue.selected().unwrap_or(0), true)?;
                }
            }
            PlaybackCommand::FrameBackward | PlaybackCommand::FrameForward => {
                if self.ui.loaded
                    && !self.ui.audio_only
                    && let Some(mpv) = self.mpv.clone()
                {
                    self.first_frame_deadline = None;
                    if command == PlaybackCommand::FrameBackward {
                        self.stop_capture_recording();
                    }
                    mpv.set_property("pause", true)?;
                    let step = if command == PlaybackCommand::FrameForward {
                        "frame-step"
                    } else {
                        "frame-back-step"
                    };
                    mpv.command(step, &[])?;
                    self.session.cancel_seek();
                    self.reanchor_timeline();
                }
            }
            PlaybackCommand::Stop => {
                self.stream_cache.reset();
                self.stop_capture_recording();
                self.persist_history();
                if let Some(mpv) = &self.mpv {
                    mpv.command("stop", &[])?;
                }
                let keep_queue =
                    self.cleared_at.is_none() && (self.ui.loaded || self.queue_stopped);
                self.clear_media();
                self.queue_stopped = keep_queue;
            }
            PlaybackCommand::Restart => self.restart()?,
            PlaybackCommand::Previous | PlaybackCommand::Next => {
                let forward = command == PlaybackCommand::Next;
                let index = if forward {
                    self.queue.next(self.repeat())
                } else {
                    self.queue.previous(self.repeat())
                };
                if let Some(index) = index {
                    self.open_step(index, forward, true)?;
                }
            }
            PlaybackCommand::Select(index) => {
                self.open_index(index, true)?;
                if let Some(directory) = self
                    .queue
                    .entries()
                    .get(index)
                    .filter(|media| !media.network)
                    .and_then(|media| local_media_directory(&media.source))
                {
                    self.remember_playback_directory(&directory);
                }
            }
        }
        Ok(())
    }

    pub(super) fn dispatch(&mut self, kind: &str, value: Value) {
        if let Err(error) = self.action(kind, value) {
            if kind == "submitStream" {
                self.stream_error(format!("{error:#}"));
            } else {
                self.report_error(error);
            }
        }
    }

    pub(super) fn needs_poll(&self) -> bool {
        self.ui.loading
            || self.first_frame_deadline.is_some()
            || self.ui.playing
            || self.sidecars.pending()
            || self.session.seeking()
            || self.settings_due.is_some()
            || self.capture.finalizing()
    }

    pub(super) fn has_queue(&self) -> bool {
        !self.queue.entries().is_empty()
    }

    pub(super) fn playback_ended(&self) -> bool {
        self.session.ended()
    }

    pub(super) fn private_session(&self) -> bool {
        self.ui.incognito || self.session.is_private()
    }

    pub(super) fn plugin_preference(&self, key: &str) -> Option<String> {
        self.plugin_data.get(key).cloned()
    }

    // Explicit connection changes are independent of playback preferences.
    // Merge only these fields into the last saved settings.
    pub(super) fn save_service_connection(
        &mut self,
        id: &str,
        base: &str,
        model: &str,
        has_key: bool,
    ) -> Result<()> {
        let key = format!("service:{id}");
        anyhow::ensure!(
            self.plugin_data.len() < 128 || self.plugin_data.contains_key(&key),
            "Preference limit"
        );
        let mut saved: serde_json::Map<String, serde_json::Value> = self
            .plugin_data
            .get(&key)
            .and_then(|data| serde_json::from_str(data).ok())
            .unwrap_or_default();
        saved.remove("endpoint");
        saved.remove("model");
        saved.insert("customBase".into(), base.into());
        saved.insert("customModel".into(), model.into());
        saved.insert("savedKey".into(), has_key.into());
        let data = serde_json::to_string(&saved)?;
        anyhow::ensure!(data.len() <= 16384, "Preference size");
        let mut next = self.plugin_data.clone();
        next.insert(key, data);
        self.preferences.set(
            preferences::PLUGIN_DATA,
            Some(serde_json::to_string(&next)?),
        );
        if let Err(err) = self.preferences.flush() {
            self.preferences.set(
                preferences::PLUGIN_DATA,
                Some(serde_json::to_string(&self.plugin_data)?),
            );
            return Err(err);
        }
        self.plugin_data = next;
        Ok(())
    }

    pub(super) fn save_plugin_preference(&mut self, key: &str, data: String) {
        // Preference writes come from explicit settings changes, not playback history.
        if data.len() > 16384
            || (self.plugin_data.len() >= 128 && !self.plugin_data.contains_key(key))
        {
            return;
        }
        self.plugin_data.insert(key.into(), data);
        self.preferences.set(
            preferences::PLUGIN_DATA,
            Some(serde_json::to_string(&self.plugin_data).expect("string preferences")),
        );
        self.schedule_settings();
    }

    pub(super) fn plugin_history(&self) -> Arc<Vec<PlaybackHistoryEntry>> {
        self.history.clone()
    }

    pub(super) fn acquire_stream_cache(&mut self) -> Result<super::capture::cache::Lease> {
        let (mpv, _) = self
            .plugin_media()
            .ok_or_else(|| anyhow::anyhow!("No active stream"))?;
        anyhow::ensure!(!self.recording(), "Stop recording first");
        self.stream_cache.acquire(mpv)
    }

    pub(super) fn take_export_queue(&mut self) -> Option<String> {
        self.pending_exports.take()
    }

    pub(super) fn save_export_queue(&mut self, value: Option<String>) {
        self.preferences.set(preferences::EXPORT_QUEUE, value);
        self.schedule_settings();
    }

    pub(super) fn settings_revision(&self) -> u64 {
        self.preferences.revision()
    }

    pub(super) fn plugin_directory(&self) -> PathBuf {
        self.store_path.with_file_name("plugins")
    }

    pub(super) fn plugin_enabled(&self, id: &str, bundled: bool) -> bool {
        self.plugin_enablement.get(id).copied().unwrap_or(bundled)
    }

    pub(super) fn set_plugin_enabled(&mut self, id: &str, enabled: bool) {
        self.plugin_enablement.insert(id.to_owned(), enabled);
        self.preferences.set(
            preferences::PLUGIN_ENABLEMENT,
            Some(serde_json::to_string(&self.plugin_enablement).expect("boolean preferences")),
        );
        self.schedule_settings();
    }

    pub(super) fn plugin_playback_control_visible(&self, id: &str, default: bool) -> bool {
        self.plugin_playback_controls
            .get(id)
            .copied()
            .unwrap_or(default)
    }

    pub(super) fn set_plugin_playback_control_visible(&mut self, id: &str, visible: bool) {
        self.plugin_playback_controls.insert(id.to_owned(), visible);
        self.preferences.set(
            preferences::PLUGIN_PLAYBACK_CONTROLS,
            Some(
                serde_json::to_string(&self.plugin_playback_controls).expect("boolean preferences"),
            ),
        );
        self.schedule_settings();
    }

    pub(super) fn subtitle_style(&self) -> &SubtitleStyle {
        &self.subtitle_style
    }

    pub(super) fn set_subtitle_style(&mut self, setting: SubtitleStyleSetting) -> Result<()> {
        let mut style = self.subtitle_style.clone();
        style.set(setting.clone())?;
        if style != self.subtitle_style
            && let Some(mpv) = &self.mpv
        {
            style.apply_change(mpv, &setting)?;
        }
        self.persist_subtitle_style(style)
    }

    pub(super) fn reset_subtitle_style(&mut self) -> Result<()> {
        self.restore_subtitle_style(SubtitleStyle::default())
    }

    pub(super) fn reset_subtitle_field(&mut self, id: &str) -> Result<()> {
        let mut style = self.subtitle_style.clone();
        if !style.reset_field(id) {
            return Ok(());
        }
        self.restore_subtitle_style(style)
    }

    fn restore_subtitle_style(&mut self, style: SubtitleStyle) -> Result<()> {
        if style != self.subtitle_style
            && let Some(mpv) = &self.mpv
        {
            style.apply(mpv)?;
        }
        self.persist_subtitle_style(style)
    }

    fn persist_subtitle_style(&mut self, style: SubtitleStyle) -> Result<()> {
        if style != self.subtitle_style {
            self.preferences.set(
                preferences::SUBTITLE_STYLE,
                Some(serde_json::to_string(&style)?),
            );
            self.subtitle_style = style;
            self.schedule_settings();
        }
        Ok(())
    }

    #[cfg(windows)]
    pub(super) fn frame_generation_resolution(&self) -> FrameGenerationResolution {
        self.frame_generation_resolution
    }

    #[cfg(windows)]
    pub(super) fn set_frame_generation_resolution(
        &mut self,
        resolution: FrameGenerationResolution,
    ) {
        if self.frame_generation_resolution == resolution {
            return;
        }
        self.frame_generation_resolution = resolution;
        self.preferences.set(
            preferences::FRAME_GENERATION_RESOLUTION,
            Some(
                serde_json::to_string(&resolution).expect("frame generation resolution preference"),
            ),
        );
        self.schedule_settings();
    }

    #[cfg(windows)]
    pub(super) fn neural_rendering_parameters(&self) -> NeuralRenderingParameters {
        self.neural_rendering
    }

    #[cfg(windows)]
    pub(super) fn compute_gpus(&self) -> ComputeGpuPreferences {
        self.compute_gpus
    }

    #[cfg(windows)]
    pub(super) fn set_compute_gpu(&mut self, effect: VideoEffect, id: Option<ComputeGpuId>) {
        if self.compute_gpus.selected(effect) == id {
            return;
        }
        self.compute_gpus.set(effect, id);
        self.preferences.set(
            preferences::COMPUTE_GPUS,
            Some(serde_json::to_string(&self.compute_gpus).expect("GPU UUID preferences")),
        );
        self.schedule_settings();
    }

    #[cfg(windows)]
    pub(super) fn set_neural_rendering_parameters(
        &mut self,
        parameters: NeuralRenderingParameters,
    ) {
        let parameters = parameters.bounded();
        if self.neural_rendering == parameters {
            return;
        }
        self.neural_rendering = parameters;
        self.preferences.set(
            preferences::NEURAL_RENDERING,
            Some(serde_json::to_string(&parameters).expect("numeric neural rendering preferences")),
        );
        self.schedule_settings();
    }

    pub(super) fn plugin_media(&self) -> Option<(Arc<Mpv>, &str)> {
        self.ui.loaded.then_some(())?;
        Some((self.mpv.clone()?, &self.current.as_ref()?.source))
    }

    pub(super) fn plugin_local_video(&self) -> Option<(Arc<Mpv>, &str)> {
        Some((self.mpv.clone()?, self.local_video_source()?))
    }

    pub(super) fn local_video_source(&self) -> Option<&str> {
        let media = self.current.as_ref()?;
        (self.ui.loaded && !media.network && !self.ui.audio_only).then_some(&media.source)
    }

    pub(super) fn media_browser_options(&self) -> BrowserOptions {
        self.media_browser_options
    }

    pub(super) fn browser_cache_directory(&self) -> Option<PathBuf> {
        if self.ui.incognito || self.session.is_private() {
            return None;
        }
        self.browser_cache_location()
    }
    pub(super) fn browser_cache_location(&self) -> Option<PathBuf> {
        let profile = self.store_path.parent()?.parent()?.file_name()?;
        #[cfg(windows)]
        if let Some(data) = crate::distribution::package_data() {
            return Some(
                data.parent()?
                    .join("LocalCache")
                    .join(profile)
                    .join("browser-v1"),
            );
        }
        Some(dirs::cache_dir()?.join(profile).join("browser-v1"))
    }

    pub(super) fn set_media_browser_options(&mut self, options: BrowserOptions) {
        if self.media_browser_options == options {
            return;
        }
        self.media_browser_options = options;
        match serde_json::to_string(&options) {
            Ok(value) => {
                self.preferences
                    .set(preferences::MEDIA_BROWSER_OPTIONS, Some(value));
                self.schedule_settings();
            }
            Err(error) => eprintln!("OpenPlayer media browser options: {error:#}"),
        }
    }

    pub(super) fn media_browser_directory(&self) -> Option<PathBuf> {
        if let Some(directory) = &self.last_media_directory {
            return Some(directory.clone());
        }
        if self.ui.incognito {
            return None;
        }
        Path::new(&self.history.first()?.path)
            .parent()
            .map(Path::to_path_buf)
    }

    fn remember_playback_directory(&mut self, directory: &Path) {
        // Only explicit browser navigation can change this preference in private mode.
        if !self.private_session() {
            self.remember_media_directory(directory);
        }
    }

    pub(super) fn remember_media_directory(&mut self, directory: &Path) {
        if !directory.is_absolute() || self.last_media_directory.as_deref() == Some(directory) {
            return;
        }
        if let Some(directory_text) = directory.to_str() {
            self.last_media_directory = Some(directory.to_path_buf());
            self.preferences.set(
                preferences::LAST_MEDIA_DIRECTORY,
                Some(directory_text.to_owned()),
            );
            self.schedule_settings();
        }
    }

    pub(super) fn favorite_directories(&self) -> &[PathBuf] {
        &self.favorite_directories
    }

    pub(super) fn favorite_media(&self) -> &[PathBuf] {
        self.favorite_media.paths()
    }

    pub(super) fn is_media_favorite(&self, path: &Path) -> bool {
        self.favorite_media.contains(path)
    }

    pub(super) fn toggle_favorite_directory(&mut self, directory: PathBuf) {
        if !directory.is_absolute() || directory.to_str().is_none() {
            return;
        }
        let favorites = &mut self.favorite_directories;
        if let Some(index) = favorites
            .iter()
            .position(|favorite| media::same_local_path(favorite, &directory))
        {
            favorites.remove(index);
        } else {
            favorites.push(directory);
        }
        let serialized = serde_json::to_string(favorites);
        self.persist_browser_favorites(preferences::FAVORITE_DIRECTORIES, serialized);
    }

    #[cfg(test)]
    pub(super) fn toggle_favorite_media(&mut self, path: PathBuf) {
        let favorite = !self.is_media_favorite(&path);
        self.set_media_favorites(vec![path], favorite);
    }

    pub(super) fn set_media_favorites(&mut self, paths: Vec<PathBuf>, favorite: bool) {
        if self.favorite_media.set_many(paths, favorite) {
            self.persist_browser_favorites(
                preferences::FAVORITE_MEDIA,
                serde_json::to_string(self.favorite_media.paths()),
            );
        }
    }

    pub(super) fn relocate_media_favorites(&mut self, changes: &[(PathBuf, PathBuf)]) -> bool {
        if !self.favorite_media.relocate(changes) {
            return false;
        }
        self.persist_browser_favorites(
            preferences::FAVORITE_MEDIA,
            serde_json::to_string(self.favorite_media.paths()),
        );
        true
    }

    fn persist_browser_favorites(
        &mut self,
        key: &'static str,
        serialized: serde_json::Result<String>,
    ) {
        match serialized {
            Ok(value) => {
                self.preferences.set(key, Some(value));
                self.schedule_settings();
            }
            Err(error) => eprintln!("OpenPlayer media favorites: {error:#}"),
        }
    }

    pub(super) fn active_media_info(
        &self,
    ) -> Option<(String, Option<PathBuf>, super::media_info::MediaInfo)> {
        let current = self.current.as_ref().filter(|_| self.ui.loaded)?;
        let mpv = self.mpv.as_ref()?;
        let location = (!current.network).then(|| PathBuf::from(&current.source));
        Some((
            current.name.clone(),
            location,
            super::media_info::snapshot(mpv),
        ))
    }

    fn restore_settings(&mut self) -> Result<()> {
        self.restore_preferences();
        #[cfg(windows)]
        openplayer_renderer::Cadence::mark_startup("preferences");
        self.version();
        self.load_local_labels();
        #[cfg(windows)]
        openplayer_renderer::Cadence::mark_startup("history_begin");
        if self.store_path.is_file() {
            let store = PlaybackStore::open_read(&self.store_path).map_err(anyhow::Error::msg)?;
            self.playback = store.settings().map_err(anyhow::Error::msg)?;
            self.set_history(store.list().map_err(anyhow::Error::msg)?);
            self.stream_history =
                Arc::new(store.network_stream_history().map_err(anyhow::Error::msg)?);
        }
        #[cfg(windows)]
        openplayer_renderer::Cadence::mark_startup("history_end");
        self.ui.volume = self.playback.volume / 100.;
        self.ui.speed = self.playback.playback_speed;
        self.ui.speed_label = format!("{}x", self.ui.speed);
        self.ui.loop_mode.clone_from(&self.playback.loop_mode);
        self.ui.shuffle = self.playback.shuffle;
        self.queue.set_shuffle(self.playback.shuffle);
        self.ui.video_fill = self.playback.video_fill;
        self.ui.time_display_frames = self.playback.time_display_mode == "frames";
        self.ui.software_decode = self.playback.hwdec_mode == "software";
        Ok(())
    }

    #[cfg(windows)]
    pub(super) fn adjust_picture(&mut self, next: super::picture::Picture) -> Result<()> {
        if next == self.picture {
            return Ok(());
        }
        if let Some(mpv) = &self.mpv {
            next.apply_changes(mpv, self.picture)?;
        }
        self.picture = next;
        self.preferences
            .set(preferences::PICTURE, Some(serde_json::to_string(&next)?));
        self.schedule_settings();
        Ok(())
    }

    #[cfg(windows)]
    pub(super) fn preferred_adapter(&self) -> Option<u32> {
        super::video_devices::resolve(self.ui.playback_gpu.as_deref())
    }

    #[cfg(windows)]
    pub(super) fn preferred_renderer(&self) -> openplayer_renderer::win32::Backend {
        use openplayer_renderer::win32::Backend;
        match std::env::var("OPENPLAYER_WINDOWS_RENDERER").as_deref() {
            Ok("vulkan") => Backend::Vulkan,
            Ok("d3d11") => Backend::D3d11,
            _ if self.ui.vulkan_renderer && super::video_devices::has_vulkan_renderer() => {
                Backend::Vulkan
            }
            _ => Backend::D3d11,
        }
    }

    fn hardware_decode(&self) -> &'static str {
        if self.playback.hwdec_mode == "software" {
            "no"
        } else {
            self.preferred_decoder()
        }
    }

    fn preferred_decoder(&self) -> &'static str {
        #[cfg(windows)]
        {
            backend::DecodePath::windows(self.ui.vulkan_video).hwdec()
        }
        #[cfg(not(windows))]
        {
            backend::AUTO_HWDEC
        }
    }

    fn apply_video_layout(&self, mpv: &Mpv) -> Result<()> {
        mpv.set_property("panscan", if self.playback.video_fill { 1.0 } else { 0.0 })?;
        Ok(())
    }

    fn refresh(&mut self, now: Instant) -> Result<()> {
        if let Some(mpv) = self.mpv.clone()
            && self.pending_resume.is_none()
        {
            #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
            if !mpv.alive() {
                self.clear_media();
                anyhow::bail!(
                    "{}",
                    super::locale::label(&self.ui.language, "media.workerStopped")
                );
            }
            // Release before sampling so the next poll sees a running clock.
            if self
                .first_frame_deadline
                .is_some_and(|limit| self.ui.audio_only || now >= limit)
            {
                self.release_first_frame()?;
            }
            self.refresh_playback(&mpv, now)?;
        }
        if self.settings_due.is_some_and(|due| now >= due) {
            // Opening a file often changes only the last folder. Creating or
            // committing redb here otherwise stalls the first few video frames.
            self.preferences.persist_directory();
            self.flush_settings();
        }
        Ok(())
    }

    fn refresh_playback(&mut self, mpv: &Mpv, now: Instant) -> Result<()> {
        #[cfg(windows)]
        let events = if let Some(mut pending) = self.replacement.take() {
            pending.events.poll(mpv);
            if pending.waiting(now) {
                self.replacement = Some(pending);
                return Ok(());
            }
            pending.events
        } else {
            backend::poll_events(mpv)
        };
        #[cfg(not(windows))]
        let events = backend::poll_events(mpv);
        // The VO may be waiting for our next draw while the core seeks.
        // Don't synchronously read properties across that wait. The next
        // playback-restart event is the point to inspect the loop counter.
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        if events.seeked
            && !events.restarted
            && self.file_loops.is_some_and(|n| n > 0)
            && events.load.is_none()
            && !events.file_ended
            && !events.tracks_changed
        {
            return Ok(());
        }
        if events.file_ended {
            self.stop_capture_recording();
        }
        let mut tracks_changed = events.tracks_changed;
        let opened = match events.load {
            Some(Ok(())) => true,
            Some(Err(error)) if self.ui.loading => {
                let path = mpv.get_property::<String>("path").ok();
                if path.is_none_or(|path| {
                    self.current
                        .as_ref()
                        .is_some_and(|target| target.source == path)
                }) {
                    self.clear_media();
                    self.report_error(anyhow::Error::new(error));
                }
                false
            }
            _ => false,
        };
        if let Some(target) = self.current.as_ref() {
            if opened
                && (target.network
                    || mpv.get_property::<String>("path").is_ok_and(|path| {
                        media::same_local_path(Path::new(&path), Path::new(&target.source))
                    }))
            {
                // keep-open can pause the previous file after loadfile was queued.
                // Resume only when the requested replacement has actually loaded.
                if self.ui.loading && self.first_frame_deadline.is_none() {
                    mpv.set_property("pause", self.resume_paused)?;
                }
                self.resume_paused = false;
                self.ui.loading = false;
                self.ui.loaded = true;
                #[cfg(windows)]
                openplayer_renderer::Cadence::mark_startup("loaded_observed");
                tracks_changed = true;
            }
            if self.ui.loaded {
                if let Some(found) = self.sidecars.take(self.media_generation) {
                    let manual = self
                        .subtitle_selected
                        .then(|| mpv.get_property::<i64>("sid").ok());
                    self.sidecar_tracks = media::load_sidecar_subtitles(mpv, &found.paths);
                    if let Some(selected) = manual {
                        if mpv.get_property::<i64>("sid").ok() != selected {
                            let _ = Self::apply_track(mpv, "sid", selected);
                        }
                    } else {
                        let saved = (!self.session.is_private())
                            .then_some(found.saved)
                            .flatten();
                        self.select_initial_subtitle(mpv, saved);
                    }
                    tracks_changed = true;
                }
                if tracks_changed {
                    #[cfg(unix)]
                    self.rotation.sync(mpv)?;
                    self.refresh_tracks(mpv);
                    if self.ui.audio_only {
                        self.release_first_frame()?;
                    }
                }
                #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
                if self.update_file_loop(mpv, events.restarted)? {
                    self.finish_episode();
                    self.session.cancel_seek();
                    self.reanchor_timeline();
                }
                if !events.file_ended
                    && !tracks_changed
                    && self
                        .key_seek
                        .is_some_and(|s| s.defer_clock(now, events.restarted))
                {
                    return Ok(());
                }
                let sample = backend::clock(mpv, events.eof);
                // A paused, long-GOP seek can take longer than the normal
                // optimistic clock window. Keep polling until the real
                // position is available, bounded for missing restart events.
                if sample.paused
                    && sample.seeking
                    && !sample.eof
                    && self.key_seek.is_some_and(|s| s.awaiting_position(now))
                {
                    return Ok(());
                }
                // Observe the backend before PlaybackSession substitutes the
                // requested position for a stale sample.
                if events.restarted
                    && !sample.seeking
                    && !sample.buffering
                    && !sample.eof
                    && let Some(position) = sample.position
                    && let Some(seek) = &mut self.key_seek
                {
                    seek.observe_restart(position);
                }
                let clock = self.session.clock(sample, now);
                self.ui.duration = clock.duration;
                self.ui.position = clock.position.unwrap_or(self.ui.position);
                self.ui.playing = clock.playing;
                self.ui.advancing = clock.advancing;
                self.ui.sampled_at = Some(now);
                if self.ui.audio_only {
                    self.ui.video_aspect_ratio = None;
                } else if tracks_changed || self.ui.video_aspect_ratio.is_none() {
                    self.ui.video_aspect_ratio = backend::video_aspect_ratio(mpv);
                }
                if !self.session.is_private()
                    && now.duration_since(self.last_history) >= HISTORY_INTERVAL
                {
                    self.persist_history();
                }
                let repeat = self.repeat();
                let next = if sample.eof {
                    self.queue.next(repeat)
                } else {
                    None
                };
                if let Some(action) = self.session.observe_end(sample.eof, repeat, next) {
                    self.finish_episode();
                    match action {
                        EndAction::Restart => self.restart()?,
                        EndAction::Advance(index) => self.open_step(index, true, false)?,
                        EndAction::Hold => {}
                    }
                }
            }
        }
        Ok(())
    }

    fn finish_episode(&mut self) {
        self.finished_episode = !self.control_blocked();
        self.stop_capture_recording();
        self.persist_history();
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    fn update_file_loop(&mut self, mpv: &Mpv, restarted: bool) -> Result<bool> {
        // mpv loops at EOF without waiting for the next UI poll. A finite count
        // (the largest mpv accepts) lets us distinguish this from a manual seek.
        const LOOPS: i64 = 10_000;
        const OPTION: &str = "file-local-options/loop-file";
        const REMAINING: &str = "remaining-file-loops";
        let mut wrapped = false;
        if restarted
            && let Some(previous) = self.file_loops
            && previous > 0
            && let Ok(left) = mpv.get_property::<i64>(REMAINING)
            && (0..previous).contains(&left)
        {
            wrapped = true;
            self.file_loops = (left > 0).then_some(left);
        }
        let repeat = match self.repeat() {
            Repeat::One => true,
            Repeat::All => self.queue.entries().len() == 1,
            Repeat::Through | Repeat::Off => false,
        };
        let enable =
            repeat && self.needs_local_worker() && !self.ui.audio_only && !self.recording();
        if enable && self.file_loops.is_none() {
            // Zero remembers unsupported sources so we don't retry on every poll.
            // The existing EOF action remains the fallback in that case.
            self.file_loops = Some(
                if mpv.get_property::<bool>("seekable").unwrap_or(false)
                    // Older distro libmpv builds may not expose the loop counter.
                    // Keep EOF handling in the controller when wraps can't be observed.
                    && (cfg!(windows) || mpv.get_property::<i64>(REMAINING).is_ok())
                    && mpv.set_property(OPTION, LOOPS).is_ok()
                {
                    LOOPS
                } else {
                    0
                },
            );
        } else if !enable && self.file_loops.is_some() {
            if self.file_loops != Some(0) {
                mpv.set_property(OPTION, 0_i64)?;
            }
            self.file_loops = None;
        }
        Ok(wrapped)
    }

    fn refresh_tracks(&mut self, mpv: &Mpv) {
        let mut tracks = backend::tracks(mpv);
        if !self.sidecar_tracks.is_empty() {
            tracks.sort_by_key(|track| {
                if track.kind == "sub" {
                    self.sidecar_tracks
                        .iter()
                        .position(|&id| id == i64::from(track.id))
                } else {
                    None
                }
            });
        }
        self.ui.tracks = tracks.into();
        let audio = self
            .ui
            .tracks
            .iter()
            .find(|track| track.kind == "audio" && track.selected);
        if audio.is_some()
            && mpv
                .get_property::<String>("current-ao")
                .is_ok_and(|output| output == "null")
        {
            eprintln!("OpenPlayer audio output: null (no usable audio output)");
        }
        self.ui.audio_codec = audio.and_then(|track| track.codec.clone());
        self.ui.audio_only = audio.is_some()
            && !self
                .ui
                .tracks
                .iter()
                .any(|track| track.kind == "video" && track.selected);
        self.ui.fps = backend::frame_rate(mpv);
        self.ui.subtitle_delay = mpv.get_property::<f64>("sub-delay").unwrap_or(0.);
    }

    fn load(&mut self, media: Media, resume: bool) -> Result<()> {
        // Read before enqueueing the outgoing file, avoiding a writer join on
        // every uncached switch. Reopening the same file uses its new position.
        let saved = (resume && !media.network && !self.ui.incognito).then(|| {
            self.history_writer
                .resume_position(&self.history, &media.source)
        });
        self.persist_history();
        let resume = match saved {
            Some(previous) => HistoryWriter::cached_resume_position(&self.history, &media.source)
                .map_or(previous, Ok)
                .map_err(anyhow::Error::msg)?,
            None => 0.,
        };
        #[cfg(windows)]
        openplayer_renderer::Cadence::mark_startup("resume_ready");
        self.load_at(media, resume)
    }

    fn load_at(&mut self, media: Media, resume: f64) -> Result<()> {
        self.stream_cache.reset();
        self.stop_capture_recording();
        let compatible = self.mpv.as_ref().filter(|_mpv| {
            #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
            return _mpv.isolated() != media.network && _mpv.alive();
            #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
            true
        });
        let prepare = compatible.is_none();
        if let Some(mpv) = compatible {
            self.load_file(mpv, &media, resume)?;
        }
        // A fresh core has its own startup clock. On a paused or ended core,
        // the next file can produce only a redraw until FileLoaded unpauses it.
        #[cfg(windows)]
        let replacing = !prepare
            && !media.network
            && ((self.ui.loaded && self.ui.advancing && !self.session.ended())
                || self.replacement.is_some());
        self.clear_media();
        #[cfg(windows)]
        if replacing {
            self.replacement = Some(Replacement::default());
        }
        if prepare {
            self.pending_resume = Some(resume);
        }
        self.ui.media = Some(named_item(&media));
        self.ui.loading = true;
        if !media.network {
            self.sidecars.request(
                self.media_generation,
                media.source.clone(),
                (!self.ui.incognito).then(|| self.store_path.clone()),
            );
        }
        self.current = Some(media);
        self.session = PlaybackSession::new(self.ui.incognito);
        self.last_history = Instant::now();
        self.ui.error = None;
        Ok(())
    }

    fn load_file(&self, mpv: &Mpv, media: &Media, resume: f64) -> Result<()> {
        mpv.set_property("volume", self.playback.volume)?;
        backend::loadfile(mpv, media, resume)?;
        Ok(())
    }

    fn clear_media(&mut self) {
        self.queue_stopped = false;
        #[cfg(windows)]
        {
            self.replacement = None;
        }
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        {
            self.file_loops = None;
        }
        self.stream_cache.reset();
        self.media_generation = self.media_generation.wrapping_add(1);
        self.stop_capture_recording();
        self.current = None;
        self.session = PlaybackSession::default();
        self.pending_resume = None;
        self.resume_paused = false;
        self.first_frame_deadline = None;
        self.ui.media = None;
        self.ui.loaded = false;
        self.ui.loading = false;
        self.ui.playing = false;
        self.ui.advancing = false;
        self.ui.position = 0.;
        self.ui.duration = 0.;
        self.ui.audio_only = false;
        self.ui.audio_codec = None;
        self.ui.video_aspect_ratio = None;
        self.ui.subtitle_delay = 0.;
        self.ui.tracks = Arc::default();
        self.sidecar_tracks.clear();
        self.sidecars.cancel();
        self.subtitle_selected = false;
        self.cleared_at = None;
        self.ui.fps = None;
        self.ui.sampled_at = None;
        self.reanchor_timeline();
    }

    fn reanchor_timeline(&mut self) {
        self.key_seek = None;
        self.ui.timeline_generation = self.ui.timeline_generation.wrapping_add(1);
    }

    fn open_paths(&mut self, input: Vec<String>, append: bool) -> Result<()> {
        if input.is_empty() {
            return Ok(());
        }
        let paths = collect_media_files_from_paths(&input).map_err(anyhow::Error::msg)?;
        self.open_ordered(paths, append)
    }

    pub(super) fn enqueue_ordered(&mut self, paths: Vec<String>) {
        #[cfg(windows)]
        let paths = paths.into_iter().map(media::mpv_path).collect();
        self.append_queue_files(paths);
    }

    fn append_queue_files(&mut self, paths: Vec<String>) -> bool {
        if !self.queue.append_local(paths) {
            return false;
        }
        self.private_queue |= self.ui.incognito;
        self.refresh_queue_items();
        true
    }

    pub(super) fn open_ordered(&mut self, paths: Vec<String>, append: bool) -> Result<()> {
        #[cfg(windows)]
        let paths = paths.into_iter().map(media::mpv_path).collect::<Vec<_>>();
        let Some(first) = paths.first() else {
            return Ok(());
        };
        let directory = local_media_directory(first);
        if !append {
            self.replace_queue(paths.into_iter().map(Media::local).collect(), true)?;
            // Opening a saved single-item queue in the sidebar must not
            // close it and discard its pinned state.
            self.ui.playlist |= self.queue.entries().len() > 1;
        } else {
            if self.append_queue_files(paths) {
                self.ui.playlist = self.queue.entries().len() > 1;
            }
            if self.current.is_none() {
                self.open_index(0, true)?;
            }
        }
        if let Some(directory) = directory {
            self.remember_playback_directory(&directory);
        }
        Ok(())
    }

    fn replace_queue(&mut self, entries: Vec<Media>, resume: bool) -> Result<()> {
        let Some(first) = entries.first() else {
            return Ok(());
        };
        // Keep the old queue and selection intact if the load is rejected.
        self.load(first.clone(), resume)?;
        self.private_queue = self.ui.incognito;
        self.queue = PlaybackQueue::new(entries);
        self.named_queue = None;
        self.queue.select(0);
        self.refresh_queue_items();
        Ok(())
    }

    fn open_index(&mut self, index: usize, resume: bool) -> Result<()> {
        if let Some(media) = self.queue.entries().get(index).cloned() {
            self.load(media, resume)?;
            self.queue.select(index);
            self.refresh_queue();
        }
        Ok(())
    }

    fn open_step(&mut self, index: usize, forward: bool, resume: bool) -> Result<()> {
        let media = self.queue.entries()[index].clone();
        self.load(media, resume)?;
        if forward {
            self.queue.advance(self.repeat());
        } else {
            self.queue.back(self.repeat());
        }
        debug_assert_eq!(self.queue.selected(), Some(index));
        self.refresh_queue();
        Ok(())
    }

    fn repeat(&self) -> Repeat {
        match self.playback.loop_mode.as_str() {
            "one" => Repeat::One,
            "all" => Repeat::All,
            "through" => Repeat::Through,
            _ => Repeat::Off,
        }
    }

    fn refresh_queue_items(&mut self) {
        if self.queue.entries().is_empty() || self.private_queue {
            self.named_queue = None;
        }
        self.queue.set_shuffle(self.playback.shuffle);
        self.ui.queue = self.queue.entries().iter().map(named_item).collect();
        // Reuse the baseline on undo, so the per-frame footer can check
        // one pointer instead of walking the entire playlist.
        self.ui.queue_ids = self
            .named_queue
            .as_ref()
            .filter(|named| named.baseline.as_ref() == self.queue.ids())
            .map(|named| named.baseline.clone())
            .unwrap_or_else(|| self.queue.ids().into());
        self.refresh_queue();
    }

    fn refresh_queue(&mut self) {
        // Queue edits do not increment media_generation or reset the player.
        // Only these transitions need new snapshot data, never frame polls.
        self.ui.queue_revision = self.ui.queue_revision.wrapping_add(1);
        let upcoming = self.queue.upcoming(self.repeat());
        if self.ui.upcoming.as_ref() != upcoming {
            self.ui.upcoming = upcoming.into();
        }
        self.ui.queue_index = self.queue.selected();
        self.ui.queued_previous = self.queue.previous(self.repeat()).is_some();
        self.ui.queued_next = self.queue.next(self.repeat()).is_some();
    }

    pub(super) fn open_catalog_item(
        &mut self,
        source: String,
        name: String,
        network: bool,
        position: f64,
    ) -> Result<()> {
        let media = if network {
            Media::stream(source, name)
        } else {
            #[cfg(windows)]
            let source = media::mpv_path(source);
            Media::local(source)
        };
        self.persist_history();
        self.load_at(media.clone(), position)?;
        self.private_queue = self.ui.incognito;
        self.queue = PlaybackQueue::new(vec![media]);
        self.named_queue = None;
        self.queue.select(0);
        self.refresh_queue_items();
        self.ui.playlist = false;
        self.ui.stream = None;
        Ok(())
    }

    fn open_stream(&mut self, address: &str) -> Result<()> {
        let (source, name) = network_stream(address).map_err(anyhow::Error::msg)?;
        self.replace_queue(vec![Media::stream(source.clone(), name.clone())], false)?;
        self.ui.stream = None;
        if !self.ui.incognito {
            self.stream_history = Arc::new(
                self.store()?
                    .remember_network_stream(NetworkStreamHistoryUpdate {
                        url: source,
                        name: Some(name),
                        updated_at: None,
                    })
                    .map_err(anyhow::Error::msg)?,
            );
        }
        Ok(())
    }

    pub(super) fn subtitles_pending(&self) -> bool {
        self.sidecars.pending()
    }

    pub(super) fn subtitle_selected(&self) -> bool {
        self.subtitle_selected
    }

    fn select_initial_subtitle(&self, mpv: &Mpv, saved: Option<Option<i64>>) {
        let saved = saved.filter(|id| id.is_none_or(|id| media::has_subtitle_track(mpv, id)));
        if let Some(track) = saved.or_else(|| self.sidecar_tracks.first().copied().map(Some)) {
            let _ = Self::apply_track(mpv, "sid", track);
        }
    }

    fn apply_track(mpv: &Mpv, property: &str, id: Option<i64>) -> Result<()> {
        let selected = id.map_or_else(|| "no".to_owned(), |id| id.to_string());
        mpv.set_property(property, selected)?;
        Ok(())
    }

    fn select_track(&mut self, kind: &str, id: Option<i64>) -> Result<()> {
        let Some(mpv) = self.mpv.clone() else {
            return Ok(());
        };
        let property = match kind {
            "audio" => "aid",
            "video" => "vid",
            "subtitle" => "sid",
            _ => return Ok(()),
        };
        if matches!(property, "aid" | "vid") {
            self.stop_capture_recording();
        }
        Self::apply_track(&mpv, property, id)?;
        if property == "vid" {
            self.reanchor_timeline();
        }
        self.subtitle_selected |= property == "sid";
        if property == "sid"
            && !self.session.is_private()
            && let Some(media) = self.current.as_ref().filter(|media| !media.network)
        {
            let source = media.source.clone();
            self.store()?
                .update_media_settings(
                    &source,
                    MediaPlaybackSettingsUpdate {
                        subtitle_track_id: Some(id),
                    },
                )
                .map_err(anyhow::Error::msg)?;
        }
        self.refresh_tracks(&mpv);
        Ok(())
    }

    fn seek(&mut self, seconds: f64) -> Result<()> {
        self.seek_to(seconds, key_seek::Mode::Exact).map(drop)
    }

    fn seek_to(&mut self, seconds: f64, mode: key_seek::Mode) -> Result<bool> {
        let Some(mpv) = self.mpv.clone() else {
            return Ok(false);
        };
        if !self.ui.loaded || !seconds.is_finite() || !backend::can_seek(&mpv, mode) {
            return Ok(false);
        }
        let position = openplayer_core::key_seek::bounded_position(seconds, self.ui.duration);
        self.stop_capture_recording();
        backend::dispatch_seek(&mpv, position, mode)?;
        let now = Instant::now();
        self.session.seek_requested(position, now);
        self.ui.position = position;
        self.ui.sampled_at = Some(now);
        self.ui.advancing = false;
        self.reanchor_timeline();
        Ok(true)
    }

    fn restart(&mut self) -> Result<()> {
        if self.ui.loaded
            && let Some(mpv) = self.mpv.clone()
        {
            self.seek(0.)?;
            mpv.set_property("pause", false)?;
        } else if !self.ui.loading {
            self.open_index(self.queue.selected().unwrap_or(0), false)?;
        }
        Ok(())
    }

    pub(super) fn report_error(&mut self, error: anyhow::Error) {
        use libmpv2::{Error::Raw, mpv_error};

        eprintln!("OpenPlayer: {error:#}");
        self.ui.error = Some(match error.downcast_ref::<libmpv2::Error>() {
            Some(Raw(
                mpv_error::UnknownFormat | mpv_error::Unsupported | mpv_error::NothingToPlay,
            )) => super::locale::label(&self.ui.language, "media.unplayable").into(),
            Some(Raw(mpv_error::LoadingFailed)) => {
                super::locale::label(&self.ui.language, "media.openFailed").into()
            }
            _ => format!("{error:#}"),
        });
    }

    fn store(&mut self) -> Result<PlaybackStore> {
        self.history_writer.flush();
        PlaybackStore::open(self.store_path.clone()).map_err(anyhow::Error::msg)
    }

    fn persist_history(&mut self) {
        self.last_history = Instant::now();
        // A pause followed by clear and close is not a new viewing session.
        if self.cleared_at == Some(self.ui.position) {
            return;
        }
        self.cleared_at = None;
        let Some(media) = self
            .current
            .as_ref()
            .filter(|media| !media.network && !self.session.is_private() && self.ui.loaded)
        else {
            return;
        };
        let result = self.history_writer.remember(
            Arc::make_mut(&mut self.history),
            PlaybackHistoryUpdate {
                path: media.source.clone(),
                name: Some(media.name.clone()),
                position: self.ui.position,
                duration: self.ui.duration,
                updated_at: None,
            },
        );
        match result {
            Ok(()) => self.refresh_history(),
            Err(error) => eprintln!("OpenPlayer history: {error:#}"),
        }
    }

    fn set_history(&mut self, entries: Vec<PlaybackHistoryEntry>) {
        self.history = Arc::new(entries);
        self.refresh_history();
    }

    fn refresh_history(&mut self) {
        self.ui.history = self
            .history
            .iter()
            .map(|entry| HistoryEntry {
                name: entry.name.clone(),
                position: entry.position,
                duration: entry.duration,
            })
            .collect();
    }

    fn schedule_settings(&mut self) {
        self.settings_due = Some(Instant::now() + SETTINGS_DELAY);
    }

    fn flush_settings(&mut self) {
        if !self.preferences.pending.is_empty()
            && let Err(error) = self.preferences.flush()
        {
            eprintln!("OpenPlayer preferences: {error:#}");
        }
        let update = std::mem::take(&mut self.pending_settings);
        if (update.volume.is_some()
            || update.loop_mode.is_some()
            || update.shuffle.is_some()
            || update.hwdec_mode.is_some()
            || update.playback_speed.is_some()
            || update.video_fill.is_some()
            || update.time_display_mode.is_some())
            && let Err(error) = self.store().and_then(|mut store| {
                store
                    .update_settings(update.clone())
                    .map_err(anyhow::Error::msg)
            })
        {
            self.pending_settings = update;
            eprintln!("OpenPlayer playback settings: {error:#}");
        }
        self.settings_due = None;
    }
}

fn local_media_directory(path: &str) -> Option<PathBuf> {
    std::path::absolute(path)
        .ok()?
        .parent()
        .map(Path::to_path_buf)
}

impl Drop for Controller {
    fn drop(&mut self) {
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        self.remember_last_queue();
        self.sidecars.cancel();
        self.capture.cancel_encoding();
        self.stop_capture_recording();
        if let Some(Err(error)) = self.capture.join() {
            eprintln!("OpenPlayer recording: {error:#}");
        }
        self.persist_history();
        self.history_writer.flush();
        self.preferences.finish_directory();
        self.flush_settings();
    }
}
