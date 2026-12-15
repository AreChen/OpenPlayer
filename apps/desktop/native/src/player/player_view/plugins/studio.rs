use super::PlayerView;
use super::speech;
use crate::player::widgets::{command, item_id, text_button};
use anyhow::{Context as _, Result, ensure};
use gpui::{Context, Div, FontWeight, div, prelude::*, px};
use openplayer_plugin_runtime::service::Worker;
use openplayer_plugin_sdk::{
    Permission, Runtime,
    service::{Cue, MediaInfo, PROTOCOL, Request},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, TryRecvError},
    },
    time::Duration,
};

mod connection;
#[cfg(windows)]
mod vault;
use crate::player::player_view::quick_open::address::input_field;
use crate::player::theme::icon;
use connection::Editor;
const TINY: &str = "ggml-tiny-q5_1.bin";

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
struct Options {
    speech: bool,
    target: String,
    language: String,
    device: String,
    weights: String,
    // Old profiles could have stored the built-in service. Require a new explicit choice.
    #[serde(rename = "customBase")]
    endpoint: String,
    #[serde(rename = "customModel")]
    model: String,
    #[serde(rename = "savedKey")]
    saved_key: bool,
    bilingual: bool,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            speech: false,
            target: "Simplified Chinese".into(),
            language: "auto".into(),
            device: "cpu".into(),
            weights: TINY.into(),
            endpoint: String::new(),
            model: String::new(),
            saved_key: false,
            bilingual: true,
        }
    }
}

struct Live {
    worker: Option<Worker>,
    pending: Option<Receiver<Result<String>>>,
    cancelled: Arc<AtomicBool>,
    cursor: u64,
    last: u64,
    request: u64,
    track: (i64, i64),
    media: MediaInfo,
    srt: Vec<Cue>,
    next: usize,
    observed: Option<(u64, String)>,
    hidden: Option<std::sync::Weak<libmpv2::Mpv>>,
    delay: f64,
    source: String,
    private: bool,
}
impl Drop for Live {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
        if let Some(mpv) = self.hidden.take().and_then(|m| m.upgrade()) {
            let _ = mpv.set_property("sub-visibility", true);
        }
    }
}
#[derive(Default)]
pub(super) struct Studio {
    pub(super) id: String,
    config: Options,
    secret: Option<String>,
    #[cfg(windows)]
    vault: Option<vault::Vault>,
    temporary: bool,
    confirm_reset: bool,
    editor: Option<Editor>,
    live: Option<Live>,
    cues: BTreeMap<u64, Cue>,
    active: Option<u64>,
    pub(super) notice: String,
    job: Option<gpui::Task<()>>,
    serial: u64,
    pub(super) open: bool,
    models: Vec<String>,
    cpu: bool,
    cuda: bool,
    private: bool,
}
impl Studio {
    pub(super) fn stop(&mut self, clear: bool) {
        self.serial = self.serial.wrapping_add(1);
        self.job = None;
        self.live = None;
        self.active = None;
        if clear || self.private {
            self.cues.clear();
            self.notice.clear();
        }
    }
    pub(super) fn close_panel(&mut self) {
        self.confirm_reset = false;
        self.editor = None;
        self.open = false;
    }
    pub(super) fn revoke(&mut self) {
        self.stop(true);
        self.secret = None;
        self.temporary = false;
        #[cfg(windows)]
        {
            self.vault = None;
        }
        self.close_panel();
        self.id.clear();
    }
}
fn paths(storage: &Path) -> (PathBuf, PathBuf) {
    let bundled = std::env::current_exe()
        .unwrap_or_default()
        .with_file_name("speech");
    (bundled, storage.with_file_name("speech"))
}

fn time_srt(ms: u64) -> String {
    format!(
        "{:02}:{:02}:{:02},{:03}",
        ms / 3600000,
        (ms / 60000) % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}
fn export(cues: &BTreeMap<u64, Cue>, dual: bool) -> Result<PathBuf> {
    ensure!(!cues.is_empty(), "No captions");
    let root = crate::player::capture::capture_directory(None)?;
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_millis();
    let path = root.join(format!("OpenPlayer-{t}.srt"));
    let mut out = tempfile::NamedTempFile::new_in(&root)?;
    write_srt(&mut out, cues, dual)?;
    out.persist_noclobber(&path)?;
    Ok(path)
}

fn write_srt(mut out: impl Write, cues: &BTreeMap<u64, Cue>, dual: bool) -> Result<()> {
    for (i, c) in cues.values().enumerate() {
        writeln!(
            out,
            "{}\n{} --> {}",
            i + 1,
            time_srt(c.start_ms),
            time_srt(c.end_ms)
        )?;
        if c.translation.is_empty() || dual {
            writeln!(out, "{}", c.text)?;
        }
        if !c.translation.is_empty() {
            writeln!(out, "{}", c.translation)?;
        }
        writeln!(out)?;
    }
    Ok(())
}

fn parse_srt(data: &str, delay: f64) -> Vec<Cue> {
    fn time(s: &str, delay: f64) -> Option<u64> {
        let mut i = s
            .trim()
            .split([':', ',', '.'])
            .map(|n| n.parse::<u64>().ok());
        let (h, m, s, ms) = (i.next()??, i.next()??, i.next()??, i.next()??);
        if h >= 100 || m >= 60 || s >= 60 || ms >= 1000 {
            return None;
        }
        Some((((h * 60 + m) * 60 + s) * 1000 + ms).saturating_add_signed((delay * 1000.) as i64))
    }
    let mut cues = data
        .replace("\r\n", "\n")
        .split("\n\n")
        .filter_map(|block| {
            let (_, rest) = block.trim().split_once('\n')?;
            let (range, text) = rest.split_once('\n')?;
            let (a, b) = range.split_once("-->")?;
            let start_ms = time(a, delay)?;
            let end_ms = time(b, delay)?;
            let text = text.trim();
            (end_ms > start_ms
                && end_ms - start_ms <= 120_000
                && !text.is_empty()
                && text.len() <= 4096)
                .then(|| Cue {
                    start_ms,
                    end_ms,
                    text: text.into(),
                    ..Default::default()
                })
        })
        .take(20000)
        .collect::<Vec<_>>();
    cues.sort_by_key(|c| c.start_ms);
    cues
}
fn read_srt(file: &str, delay: f64) -> Option<Vec<Cue>> {
    use std::io::Read;
    let path = Path::new(file);
    if !path.extension()?.to_str()?.eq_ignore_ascii_case("srt") || !path.is_file() {
        return None;
    }
    let mut text = String::new();
    std::fs::File::open(path)
        .ok()?
        .take(4 * 1024 * 1024)
        .read_to_string(&mut text)
        .ok()?;
    Some(parse_srt(&text, delay))
}

fn selected(mpv: &libmpv2::Mpv) -> (i64, i64) {
    (
        mpv.get_property::<i64>("aid").unwrap_or(0),
        mpv.get_property::<i64>("sid").unwrap_or(0),
    )
}
impl PlayerView {
    pub(in crate::player::player_view) fn sync_studio_state(
        &mut self,
        state: &crate::player::ui_state::UiState,
    ) {
        let studio = &mut self.plugins.studio;
        if state.settings.as_deref() != Some("plugins") {
            studio.close_panel();
        }
        if !state.loaded && self.ui.loaded
            || state.incognito != self.ui.incognito
            || state.queue_index != self.ui.queue_index
            || state.media.as_ref().map(|m| &m.name) != self.ui.media.as_ref().map(|m| &m.name)
        {
            studio.stop(true);
            self.plugins.service_job = None;
            if state.incognito != self.ui.incognito {
                self.plugins.model_transfer = None;
                studio.revoke();
            }
        }
    }
    pub(super) fn open_service(&mut self, id: &str, cx: &mut Context<Self>) {
        let stored = self.controller.plugin_preference(&format!("service:{id}"));
        let studio = &mut self.plugins.studio;
        if studio.id != id || (studio.temporary && !self.controller.private_session()) {
            studio.revoke();
            studio.id = id.into();
            studio.config = stored
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default();
            #[cfg(windows)]
            {
                let source = self
                    .plugins
                    .registry
                    .as_ref()
                    .and_then(|r| r.plugin(id))
                    .and_then(|m| m.repository.as_ref())
                    .map(|repo| format!("{}/{}", repo.owner, repo.name))
                    .unwrap_or_default();
                let vault = vault::Vault::new(&self.controller.plugin_directory(), id, &source);
                if studio.config.saved_key {
                    studio.secret = vault.read(&studio.config.endpoint).ok().flatten();
                    if studio.secret.is_none() {
                        studio.notice = self.ui.label("studio.keyMissing").to_string();
                    }
                }
                studio.vault = Some(vault);
            }
        }
        self.refresh_models();
        #[cfg(windows)]
        self.refresh_compute_adapters(cx);
        self.send("openPlugins", Value::Null, cx);
        let s = &mut self.plugins.studio;
        s.open = true;
        if s.live.is_none() && s.config.target != "off" && s.config.endpoint.is_empty() {
            s.editor = Some(Editor::new(&s.config, cx));
        }
        cx.notify();
    }
    pub(super) fn refresh_models(&mut self) {
        let (builtin, custom) = paths(&self.controller.plugin_directory());
        let s = &mut self.plugins.studio;
        s.cpu = custom.join("cpu/whisper-cli.exe").is_file()
            || builtin.join("whisper-cli.exe").is_file();
        s.cuda = custom.join("cuda/whisper-cli.exe").is_file();
        s.models = [builtin, custom]
            .iter()
            .flat_map(|dir| std::fs::read_dir(dir).into_iter().flatten().flatten())
            .filter_map(|e| {
                let name = e.file_name().to_str()?.to_owned();
                (name.starts_with("ggml-") && name.ends_with(".bin") && name.len() < 100)
                    .then_some(name)
            })
            .take(32)
            .collect();
        s.models.sort();
        s.models.dedup();
    }
    pub(in crate::player::player_view) fn studio_command(
        &mut self,
        value: &Value,
        cx: &mut Context<Self>,
    ) {
        let Some(key) = value[0].as_str() else { return };
        let val = value[1].as_str().unwrap_or_default();
        let s = &mut self.plugins.studio;
        let id = s.id.clone();
        if id.is_empty() {
            return;
        }
        s.notice.clear();
        let confirmed = std::mem::take(&mut s.confirm_reset);
        match key {
            "close" => s.close_panel(),
            "edit" if s.live.is_none() => s.editor = Some(Editor::new(&s.config, cx)),
            "cancel" => s.editor = None,
            "apply" | "save" | "reset" | "clear" if s.live.is_none() => {
                if key == "reset" && !confirmed {
                    s.confirm_reset = true;
                } else if let Err(reason) = s.change_connection(key, &mut self.controller, cx) {
                    s.notice = self.ui.label(&format!("studio.{reason}")).to_string();
                }
            }
            "cancelReset" => {}
            "stop" => {
                s.stop(false);
                s.notice = String::new();
            }
            "start" => {
                if let Err(e) = self.start_studio(cx) {
                    self.plugins.studio.notice = e.to_string();
                } else {
                    self.send("closeSettings", Value::Null, cx);
                }
            }
            "export" => {
                if !self.controller.private_session()
                    && !s.private
                    && self
                        .plugins
                        .registry
                        .as_ref()
                        .and_then(|r| r.plugin(&id))
                        .is_some_and(|m| m.permissions.contains(&Permission::Export))
                {
                    match export(&s.cues, s.config.bilingual) {
                        Ok(path) => cx.reveal_path(&path),
                        Err(e) => s.notice = e.to_string(),
                    }
                }
            }
            "download" => self.request_model(val, cx),
            "cancelModel" => self.plugins.model_transfer = None,
            "folder" => {
                let (_, custom) = paths(&self.controller.plugin_directory());
                if std::fs::create_dir_all(custom.join("cuda")).is_ok() {
                    cx.reveal_path(&custom);
                }
            }
            "offline" => {
                cx.open_url("https://github.com/AreChen/openplayer-plugins/releases/tag/v2.3.1")
            }
            "refresh" => self.refresh_models(),
            "dual" => {
                s.config.bilingual = val == "both";
            }
            _ => {
                s.stop(true);
                let cfg = &mut s.config;
                match key {
                    "mode" => {
                        cfg.speech = val == "speech";
                        if !cfg.speech && cfg.target == "off" {
                            cfg.target = "Simplified Chinese".into()
                        } else if cfg.speech && cfg.endpoint.is_empty() {
                            cfg.target = "off".into();
                        }
                    }
                    "target" => cfg.target = val.into(),
                    "source" => cfg.language = val.into(),
                    "device" => cfg.device = val.into(),
                    "weights" => cfg.weights = val.into(),
                    _ => return,
                }
            }
        }
        let s = &mut self.plugins.studio;
        if s.config.target == "off" {
            s.editor = None;
        } else if matches!(key, "mode" | "target")
            && s.config.endpoint.is_empty()
            && s.editor.is_none()
        {
            s.editor = Some(Editor::new(&s.config, cx));
        }
        if matches!(
            key,
            "mode" | "source" | "target" | "weights" | "device" | "dual"
        ) && !s.temporary
            && let Ok(val) = serde_json::to_string(&s.config)
        {
            self.controller
                .save_plugin_preference(&format!("service:{id}"), val)
        }
        cx.notify()
    }
    fn start_studio(&mut self, cx: &mut Context<Self>) -> Result<()> {
        let (mpv, src) = self
            .controller
            .plugin_media()
            .context(self.ui.label("studio.openMedia").to_string())?;
        let source = src.to_owned();
        let private = self.controller.private_session();
        let registry = self.plugins.registry.clone().context("Plugin registry")?;
        let id = self.plugins.studio.id.clone();
        let manifest = registry.plugin(&id).context("Service missing")?;
        ensure!(
            self.is_plugin_enabled(&registry, &id) && manifest.runtime == Some(Runtime::Service),
            "Disabled service"
        );
        let approval = registry.approval_key(&id).unwrap().to_owned();
        let s = &mut self.plugins.studio;
        s.stop(false);
        let cfg = &s.config;
        let perms = &manifest.permissions;
        let track = selected(&mpv);
        ensure!(
            perms.contains(&Permission::SubtitleWrite) && perms.contains(&Permission::PlaybackRead),
            "Requires subtitleWrite and playbackRead"
        );
        if cfg.speech {
            ensure!(
                perms.contains(&Permission::AudioRead)
                    && Path::new(src).is_absolute()
                    && track.0 > 0
                    && self.ui.duration > 0.,
                "{}",
                self.ui.label("studio.localOnly")
            );
            ensure!(
                s.models.contains(&cfg.weights)
                    && (if cfg.device == "cpu" { s.cpu } else { s.cuda }),
                "{}",
                self.ui.label("studio.missingModel")
            );
        } else {
            ensure!(
                perms.contains(&Permission::SubtitleRead) && track.1 > 0,
                "{}",
                self.ui.label("studio.noTrack")
            );
        }
        if cfg.target != "off" {
            ensure!(
                !cfg.saved_key || s.secret.is_some(),
                "{}",
                self.ui.label("studio.keyMissing")
            );
            ensure!(
                perms.contains(&Permission::Network),
                "Requires network permission"
            );
            ensure!(
                s.editor.is_none() && connection::validate(&cfg.endpoint, &cfg.model, "").is_ok(),
                "{}",
                self.ui.label("studio.required")
            );
        }
        let external = if !cfg.speech {
            mpv.get_property::<String>("current-tracks/sub/external-filename")
                .ok()
        } else {
            None
        };
        let delay = self.ui.subtitle_delay;
        let pos = (self.ui.position * 1000.) as u64;
        let media = MediaInfo {
            duration_ms: (self.ui.duration * 1000.) as u64,
            width: mpv.get_property::<i64>("width").unwrap_or(0) as u32,
            height: mpv.get_property::<i64>("height").unwrap_or(0) as u32,
            audio_track: track.0,
            subtitle_track: track.1,
        };
        let open = cx.background_executor().spawn(async move {
            let worker = registry.start_service(&id, &approval)?;
            let cues = external
                .and_then(|f| read_srt(&f, delay))
                .unwrap_or_default();
            Ok::<_, anyhow::Error>((worker, cues))
        });
        s.open = false;
        s.notice.clear();
        s.private = private;
        s.live = Some(Live {
            worker: None,
            pending: None,
            cancelled: Arc::new(AtomicBool::new(false)),
            cursor: pos,
            last: pos,
            request: 0,
            track,
            media,
            srt: vec![],
            next: 0,
            observed: None,
            hidden: None,
            delay,
            source,
            private,
        });
        let token = s.serial;
        s.job = Some(cx.spawn(async move |owner, cx| {
            let init = open.await;
            if !owner
                .update(cx, |v, cx| {
                    let s = &mut v.plugins.studio;
                    if s.serial != token {
                        return false;
                    }
                    match init {
                        Ok((w, cues)) => {
                            if let Some(l) = s.live.as_mut() {
                                l.worker = Some(w);
                                l.next = cues.partition_point(|c| c.end_ms <= pos);
                                l.srt = cues;
                            }
                            true
                        }
                        Err(e) => {
                            s.live = None;
                            s.notice = e.to_string();
                            s.open = true;
                            v.send("openPlugins", Value::Null, cx);
                            false
                        }
                    }
                })
                .unwrap_or(false)
            {
                return;
            }
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
                let again = owner
                    .update(cx, |v, cx| {
                        if token != v.plugins.studio.serial {
                            return false;
                        }
                        match v.tick_studio(cx) {
                            Ok(()) => true,
                            Err(e) => {
                                let s = &mut v.plugins.studio;
                                s.live = None;
                                s.active = None;
                                s.notice = e.to_string();
                                s.open = true;
                                v.send("openPlugins", Value::Null, cx);
                                cx.notify();
                                false
                            }
                        }
                    })
                    .unwrap_or(false);
                if !again {
                    break;
                }
            }
        }));
        Ok(())
    }
    fn tick_studio(&mut self, cx: &mut Context<Self>) -> Result<()> {
        let Some(live) = self.plugins.studio.live.as_ref() else {
            return Ok(());
        };
        let Some((mpv, src)) = self.controller.plugin_media() else {
            self.plugins.studio.stop(true);
            cx.notify();
            return Ok(());
        };
        let pos = (self.ui.position * 1000.) as u64;
        let current = selected(&mpv);
        if self.controller.playback_ended() {
            self.plugins.studio.stop(false);
            cx.notify();
            return Ok(());
        }
        if src != live.source
            || self.controller.private_session() != live.private
            || live.track != current
        {
            self.plugins.studio.stop(true);
            cx.notify();
            return Ok(());
        }
        if live.delay != self.ui.subtitle_delay {
            self.plugins.studio.stop(true);
            return self.start_studio(cx);
        }
        // A pause also changes the presentation clock. Only restart on a real jump.
        if live.last > pos + 500 || pos > live.last + 2000 {
            self.plugins.studio.stop(false);
            return self.start_studio(cx);
        }
        let root = self.controller.plugin_directory();
        let s = &mut self.plugins.studio;
        let cfg = &s.config;
        let l = s.live.as_mut().unwrap();
        l.last = pos;
        let w = l.worker.as_mut().unwrap();
        if let Some(reply) = w.poll()? {
            if let Some(error) = reply.error {
                anyhow::bail!("{}", error.chars().take(180).collect::<String>())
            }
            for cue in reply.cues {
                s.cues.insert(cue.start_ms, cue);
                if s.cues.len() > 20000 {
                    s.cues.pop_first();
                }
            }
            if let Some(message) = reply.message {
                s.notice = message.chars().take(180).collect();
            }
            if self.ui.settings.is_some() {
                cx.notify();
            }
        }
        let active = s
            .cues
            .range(..=pos)
            .next_back()
            .filter(|(_, c)| c.end_ms > pos)
            .map(|(t, _)| *t);
        // Preserve the player's own visibility outside translated intervals, including worker exits.
        if (cfg.speech || !cfg.bilingual) && active.is_some() {
            if l.hidden.is_none()
                && mpv.get_property::<bool>("sub-visibility").unwrap_or(false)
                && mpv.set_property("sub-visibility", false).is_ok()
            {
                l.hidden = Some(Arc::downgrade(&mpv));
            }
        } else if l.hidden.take().is_some() {
            let _ = mpv.set_property("sub-visibility", true);
        }
        if s.active != active {
            s.active = active;
            cx.notify();
        }
        if w.busy() {
            return Ok(());
        }
        let mut pcm = None;
        let mut start = pos;
        let mut cues = vec![];
        if cfg.speech {
            start = l.cursor;
            if start > pos + 10_000 || start + 100 >= l.media.duration_ms {
                return Ok(());
            }
            if l.pending.is_none() {
                let source = l.source.clone();
                let cancel = l.cancelled.clone();
                let end = (start + 10000).min(l.media.duration_ms);
                let (tx, rx) = mpsc::channel();
                l.pending = Some(rx);
                std::thread::spawn(move || {
                    let _ = tx.send(speech::audio(&source, start, end, current.0, &cancel));
                });
                return Ok(());
            }
            match l.pending.as_ref().unwrap().try_recv() {
                Ok(data) => {
                    pcm = Some(data?);
                    l.cursor = start + 10000;
                    l.pending = None;
                }
                Err(TryRecvError::Empty) => return Ok(()),
                Err(TryRecvError::Disconnected) => anyhow::bail!("Audio worker exited"),
            }
        } else if !l.srt.is_empty() {
            while l
                .srt
                .get(l.next)
                .is_some_and(|c| c.end_ms <= pos || s.cues.contains_key(&c.start_ms))
            {
                l.next += 1;
            }
            let Some(c) = l.srt.get(l.next).filter(|c| c.start_ms <= pos + 16000) else {
                return Ok(());
            };
            cues.push(c.clone());
            l.next += 1;
        } else {
            let text = mpv.get_property::<String>("sub-text").unwrap_or_default();
            if text.trim().is_empty() || text.len() > 4096 {
                return Ok(());
            }
            let begin = mpv.get_property::<f64>("sub-start").unwrap_or(-1.);
            let key = ((begin * 1000.) as u64, text.clone());
            if l.observed.as_ref() == Some(&key) {
                return Ok(());
            }
            l.observed = Some(key);
            let start_ms = if begin >= 0. {
                ((begin + self.ui.subtitle_delay) * 1000.) as u64
            } else {
                pos
            };
            let end = mpv.get_property::<f64>("sub-end").unwrap_or(0.);
            let end_ms = (((end + self.ui.subtitle_delay) * 1000.) as u64)
                .max(pos + 300)
                .min(start_ms + 120000);
            if end_ms <= start_ms || s.cues.get(&start_ms).is_some_and(|c| c.text == text) {
                return Ok(());
            }
            cues.push(Cue {
                start_ms,
                end_ms,
                text,
                translation: String::new(),
            });
        }
        let (builtin, custom) = paths(&root);
        let mut options = BTreeMap::from([("target".into(), cfg.target.clone())]);
        if cfg.target != "off" {
            options.insert("endpoint".into(), cfg.endpoint.clone());
            options.insert("model".into(), cfg.model.clone());
        }
        if cfg.speech {
            let runtime = if cfg.device == "cpu" {
                if custom.join("cpu/whisper-cli.exe").is_file() {
                    custom.join("cpu")
                } else {
                    builtin.clone()
                }
            } else {
                custom.join("cuda")
            };
            let weights = if custom.join(&cfg.weights).is_file() {
                custom.join(&cfg.weights)
            } else {
                builtin.join(&cfg.weights)
            };
            options.insert(
                "whisper".into(),
                runtime
                    .join("whisper-cli.exe")
                    .to_string_lossy()
                    .into_owned(),
            );
            options.insert("weights".into(), weights.to_string_lossy().into_owned());
            let device = match cfg.device.as_str() {
                "cpu" => "cpu".into(),
                #[cfg(windows)]
                uuid => self
                    .plugins
                    .compute_adapters
                    .as_ref()
                    .and_then(|v| v.as_ref().ok())
                    .and_then(|list| list.iter().find(|card| hex::encode(card.id.0) == uuid))
                    .context("CUDA device unavailable")?
                    .cuda_ordinal
                    .to_string(),
                #[cfg(not(windows))]
                _ => anyhow::bail!("CUDA unavailable"),
            };
            options.insert("device".into(), device);
            options.insert("language".into(), cfg.language.clone());
        }
        let plugin = self
            .plugins
            .registry
            .as_ref()
            .unwrap()
            .plugin(&s.id)
            .context("Missing service")?;
        l.request += 1;
        w.submit(Request {
            protocol: PROTOCOL,
            id: l.request,
            action: plugin.actions[0].id.clone(),
            position_ms: start,
            media: plugin
                .permissions
                .contains(&Permission::MediaInfo)
                .then(|| l.media.clone()),
            pcm,
            cues,
            options,
            credential: if cfg.target == "off" {
                None
            } else {
                s.secret.clone()
            },
        })?;
        Ok(())
    }

    pub(in crate::player::player_view) fn service_caption(&self, chrome: bool) -> Option<Div> {
        let s = &self.plugins.studio;
        let c = s.cues.get(&s.active?)?;
        let translated = !c.translation.is_empty();
        let show_text = s.config.speech && (s.config.bilingual || !translated);
        let lifted = if !s.config.speech && s.config.bilingual {
            116.
        } else if chrome {
            128.
        } else {
            48.
        };
        Some(
            div()
                .absolute()
                .bottom(px(lifted))
                .left(px(10.))
                .right(px(10.))
                .flex()
                .justify_center()
                .child(
                    div()
                        .max_w_full()
                        .rounded(px(8.))
                        .bg(gpui::rgba(0x07090cca))
                        .px_3()
                        .py_1()
                        .flex()
                        .flex_col()
                        .items_center()
                        .when(show_text, |d| {
                            d.child(
                                div()
                                    .text_size(px(if translated { 16. } else { 21. }))
                                    .text_color(gpui::rgb(0xeeeeef))
                                    .child(c.text.clone()),
                            )
                        })
                        .when(translated, |d| {
                            d.child(
                                div()
                                    .text_size(px(21.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(gpui::rgb(0xffffff))
                                    .child(c.translation.clone()),
                            )
                        }),
                ),
        )
    }

    pub(super) fn studio_page(&self, cx: &Context<Self>) -> Div {
        let ui = &self.ui;
        let p = self.palette;
        let s = &self.plugins.studio;
        let cfg = &s.config;
        let running = s.live.is_some();
        let tr = |key: &str| ui.label(&format!("studio.{key}")).to_string();
        let button = |op: &str, v: &str, label: String, on: bool, allow: bool| {
            command(
                text_button(item_id(&format!("studio-{op}"), v), label, p, on)
                    .px_2()
                    .text_size(px(13.)),
                "studio",
                json!([op, v]),
                allow,
                cx,
            )
        };
        let row = || div().flex().items_center().gap_2().flex_wrap();
        let note = |label: String| {
            div()
                .text_size(px(12.))
                .line_height(px(18.))
                .text_color(p.muted)
                .child(label)
        };
        let section = |label: String| {
            div()
                .flex()
                .flex_col()
                .gap_2()
                .rounded(px(12.))
                .border_1()
                .border_color(p.line)
                .p_3()
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.accent)
                        .child(label),
                )
        };
        let name = self
            .plugins
            .registry
            .as_ref()
            .and_then(|r| r.plugin(&s.id))
            .map(|m| {
                m.name
                    .get(crate::player::locale::resolve_language(&ui.language) == "zh-CN")
                    .to_owned()
            })
            .unwrap_or_default();
        let translating = cfg.target != "off";
        let configured = !cfg.endpoint.is_empty() && !cfg.model.is_empty();
        let editing = s.editor.is_some();
        let status = if running {
            "running"
        } else if translating && !configured {
            "unconfigured"
        } else {
            "ready"
        };
        let mut page = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                row()
                    .child(button("close", "", tr("back"), false, true))
                    .child(icon("sparkles", p.accent, 18.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(name),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .rounded_full()
                            .px_2()
                            .py_1()
                            .bg(if running { p.accent_muted } else { p.strong })
                            .text_color(if running { p.accent } else { p.muted })
                            .child(tr(status)),
                    ),
            )
            .when(!s.notice.is_empty(), |d| {
                d.child(
                    div()
                        .text_color(p.danger)
                        .text_size(px(13.))
                        .child(s.notice.clone()),
                )
            })
            .child(
                section(tr("input")).child(
                    row()
                        .child(button("mode", "track", tr("track"), !cfg.speech, !running))
                        .child(button("mode", "speech", tr("speech"), cfg.speech, !running)),
                ),
            );
        if cfg.speech {
            let gpu = row().child(button(
                "device",
                "cpu",
                "CPU".into(),
                cfg.device == "cpu",
                s.cpu && !running,
            ));
            #[cfg(windows)]
            let mut gpu = gpu;
            #[cfg(windows)]
            if let Some(Ok(cards)) = &self.plugins.compute_adapters {
                for card in cards {
                    let index = card.cuda_ordinal;
                    let id = hex::encode(card.id.0);
                    gpu = gpu.child(button(
                        "device",
                        &id,
                        format!("CUDA {index} · {} · {}", card.name, card.pci),
                        cfg.device == id,
                        s.cuda && !running,
                    ));
                }
            }
            page = page.child(
                section(tr("local"))
                    .when(!s.cpu, |d| {
                        d.child(note(tr("installCpu"))).child(row().child(button(
                            "offline",
                            "",
                            tr("offline"),
                            true,
                            true,
                        )))
                    })
                    .child(note(tr("weights")))
                    .child(
                        row()
                            .children(s.models.iter().map(|m| {
                                button(
                                    "weights",
                                    m,
                                    m.replace("ggml-", "").replace(".bin", ""),
                                    cfg.weights == *m,
                                    !running,
                                )
                            }))
                            .child(button("folder", "", tr("folder"), false, true))
                            .child(button("refresh", "", tr("refresh"), false, !running)),
                    )
                    .child(note(tr("spoken")))
                    .child(
                        row().children(
                            [
                                ("auto", tr("auto")),
                                ("en", "English".into()),
                                ("zh", "中文".into()),
                                ("ja", "日本語".into()),
                                ("ko", "한국어".into()),
                            ]
                            .into_iter()
                            .map(|(v, name)| {
                                button("source", v, name, cfg.language == v, !running)
                            }),
                        ),
                    )
                    .child(
                        row()
                            .when_some(self.plugins.model_transfer.as_ref(), |row, t| {
                                row.child(button(
                                    "cancelModel",
                                    "",
                                    format!("{} · {}", t.progress(), tr("cancel")),
                                    true,
                                    true,
                                ))
                            })
                            .when(
                                self.plugins.model_transfer.is_none()
                                    && !self.controller.private_session(),
                                |row| {
                                    row.children(
                                        super::models::MODELS
                                            .iter()
                                            .filter(|(name, _, _)| {
                                                !s.models.iter().any(|m| m == name)
                                            })
                                            .map(|(name, size, _)| {
                                                button(
                                                    "download",
                                                    name,
                                                    format!(
                                                        "↓ {} · {} MB",
                                                        name.replace("ggml-", "")
                                                            .replace(".bin", ""),
                                                        size / 1000000
                                                    ),
                                                    false,
                                                    true,
                                                )
                                            }),
                                    )
                                },
                            ),
                    )
                    .child(note(tr("device")))
                    .child(gpu)
                    .child(note(tr("models"))),
            );
        }
        let mut translation = section(tr("translation")).child(
            row()
                .when(cfg.speech, |d| {
                    d.child(button(
                        "target",
                        "off",
                        tr("off"),
                        cfg.target == "off",
                        !running,
                    ))
                })
                .children(
                    [
                        ("Simplified Chinese", "简体中文"),
                        ("Traditional Chinese", "繁體中文"),
                        ("English", "English"),
                        ("Japanese", "日本語"),
                        ("Korean", "한국어"),
                    ]
                    .into_iter()
                    .map(|(v, n)| button("target", v, n.into(), cfg.target == v, !running)),
                ),
        );
        if translating {
            translation = translation.child(
                row()
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(p.muted)
                            .child(tr("layout")),
                    )
                    .child(button("dual", "both", tr("dual"), cfg.bilingual, true))
                    .child(button(
                        "dual",
                        "translated",
                        tr("single"),
                        !cfg.bilingual,
                        true,
                    )),
            );
        }
        page = page.child(translation);
        if translating {
            let mut panel = section(tr("service"));
            if s.confirm_reset {
                panel = panel.child(note(tr("resetWarning"))).child(
                    row()
                        .child(button("cancelReset", "", tr("cancelEdit"), false, true))
                        .child(button("reset", "", tr("confirmReset"), true, true)),
                );
            } else if let Some(editor) = &s.editor {
                let field = |name: &str,
                             placeholder: &str,
                             input: &gpui::Entity<
                    crate::player::player_view::quick_open::address::AddressInput,
                >| {
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(div().text_size(px(12.)).text_color(p.muted).child(tr(name)))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .min_w_0()
                                .h(px(36.))
                                .rounded(px(8.))
                                .bg(p.strong)
                                .border_1()
                                .border_color(
                                    if editor.error
                                        == Some(match name {
                                            "endpoint" => "invalidUrl",
                                            "model" => "invalidModel",
                                            _ => "invalidKey",
                                        })
                                    {
                                        p.danger
                                    } else {
                                        p.line
                                    },
                                )
                                .px_1()
                                .child(input_field(input, Some(tr(placeholder).into()), p, cx)),
                        )
                };
                panel = panel
                    .child(note(tr("format")))
                    .child(field("endpoint", "urlHint", &editor.base))
                    .child(field("model", "modelHint", &editor.model))
                    .child(field(
                        "key",
                        if s.secret.is_some() {
                            "keepKey"
                        } else {
                            "keyHint"
                        },
                        &editor.key,
                    ))
                    .when_some(editor.error, |d, error| {
                        d.child(
                            div()
                                .text_size(px(12.))
                                .text_color(p.danger)
                                .child(tr(error)),
                        )
                    })
                    .child(
                        row()
                            .when(self.controller.private_session(), |d| {
                                d.child(button("apply", "", tr("apply"), true, true))
                            })
                            .child(button(
                                "save",
                                "",
                                tr("save"),
                                !self.controller.private_session(),
                                true,
                            ))
                            .child(button("cancel", "", tr("cancelEdit"), false, true))
                            .when(s.config.saved_key && !s.temporary, |d| {
                                d.child(button("clear", "", tr("clear"), false, true))
                            })
                            .when(configured, |d| {
                                d.child(button("reset", "", tr("reset"), false, true))
                            }),
                    );
            } else {
                panel = panel.child(
                    row()
                        .child(div().flex_1().min_w_0().text_size(px(13.)).child(tr(
                            if !configured {
                                "required"
                            } else if s.temporary {
                                "temporary"
                            } else if cfg.saved_key && s.secret.is_none() {
                                "keyMissing"
                            } else if s.secret.is_some() {
                                "keySet"
                            } else {
                                "noKey"
                            },
                        )))
                        .when(!running, |d| {
                            d.child(button(
                                "edit",
                                "",
                                tr(if configured { "edit" } else { "configure" }),
                                !configured,
                                true,
                            ))
                        })
                        .when(!running && configured, |d| {
                            d.child(button("reset", "", tr("reset"), false, true))
                        }),
                );
            }
            page = page.child(panel.child(note(tr("privacy"))));
        }
        let available = !translating || configured && !editing;
        let local_ready = !cfg.speech
            || (s.models.contains(&cfg.weights)
                && if cfg.device == "cpu" { s.cpu } else { s.cuda });
        page.child(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .rounded(px(12.))
                .bg(p.strong)
                .child(
                    row()
                        .child(button(
                            if running { "stop" } else { "start" },
                            "",
                            tr(if running { "stop" } else { "start" }),
                            true,
                            running || available && local_ready && ui.loaded,
                        ))
                        .child(note(format!("{} {}", s.cues.len(), tr("cues"))))
                        .child(div().flex_1())
                        .child(button(
                            "export",
                            "",
                            tr("export"),
                            false,
                            !s.cues.is_empty() && !s.private && !self.controller.private_session(),
                        )),
                )
                .when(!running && !ui.loaded, |d| d.child(note(tr("openMedia"))))
                .when(!local_ready, |d| d.child(note(tr("missingModel"))))
                .when(self.controller.private_session(), |d| {
                    d.child(note(tr("private")))
                }),
        )
    }
}
#[cfg(all(test, windows))]
pub(in crate::player::player_view) async fn probe_studio(
    window: gpui::WindowHandle<PlayerView>,
    cx: &mut gpui::AsyncApp,
) -> Result<()> {
    use openplayer_core::PlaybackCommand as Cmd;
    use std::time::Instant;
    let delay = |cx: &gpui::AsyncApp| cx.background_executor().timer(Duration::from_millis(100));
    let id = "dev.openplayer.ai.subtitles";
    let example = "example.inspector";
    let online = std::env::var("OPENPLAYER_TEST_TRANSLATE").ok();
    window.update(cx, |v, _, cx| {
        if v.ui.playing {
            v.playback(Cmd::TogglePlayback, cx)
        }
        v.playback(Cmd::SeekTo(0.), cx);
        v.send("openPlugins", Value::Null, cx);
        v.plugins.center.stage_loading();
        v.send("center", json!(["tab", "1"]), cx);
    })?;
    delay(cx).await;
    window.update(cx, |v, _, cx| {
        v.plugins.center.stage_inspector();
        v.market_search.query = crate::player::search::Query::new("inspector");
        cx.notify();
    })?;
    delay(cx).await;
    window.update(cx, |v, _, cx| {
        v.market_search.query = Default::default();
        v.settings_search.query = crate::player::search::Query::new("whms");
        cx.notify();
    })?;
    delay(cx).await;
    window.update(cx, |v, _, cx| {
        v.settings_search.query = Default::default();
        cx.notify();
    })?;
    delay(cx).await;
    for install in [true, false] {
        window.update(cx, |v, _, cx| {
            if install {
                v.send("center", json!(["install", "0"]), cx);
            } else {
                for _ in 0..2 {
                    v.send("center", json!(["remove", example]), cx);
                }
            }
        })?;
        let start = Instant::now();
        loop {
            delay(cx).await;
            if window.update(cx, |v, _, _| {
                !v.plugins.busy
                    && v.plugins.registry.as_ref().is_some_and(|r| {
                        r.plugin(example).is_some() == install
                            && (!install || !v.is_plugin_enabled(r, example))
                    })
            })? {
                break;
            }
            ensure!(
                start.elapsed() < Duration::from_secs(5),
                "Center install={install}, failed"
            );
        }
        eprintln!("CADENCE center installed={install}");
    }
    window.update(cx, |v, _, cx| {
        v.send("togglePlugin", json!(id), cx);
        if std::env::var_os("OPENPLAYER_TEST_IDLE").is_some() {
            v.playback(Cmd::Stop, cx);
        }
        v.send("incognito", json!(true), cx);
        v.send("runPluginAction", json!([id, "open"]), cx)
    })?;
    delay(cx).await;
    window.update(cx, |v, _, cx| -> Result<()> {
        ensure!(
            v.plugins.studio.open,
            "Service panel did not open {:?}",
            v.plugins.message
        );
        ensure!(
            v.plugins.studio.editor.is_some(),
            "First use should open the empty form"
        );
        v.send("studio", json!(["apply", ""]), cx);
        ensure!(
            v.plugins.studio.editor.as_ref().and_then(|e| e.error) == Some("invalidUrl"),
            "Invalid URL accepted"
        );
        Ok(())
    })??;
    delay(cx).await;
    window.update(cx, |v, _, cx| {
        v.plugin_settings_scroll.scroll_to_bottom();
        cx.notify();
    })?;
    delay(cx).await;
    let (hwnd, fields) = window.update(cx, |v, w, _| -> Result<_> {
        ensure!(v.controller.private_session(), "Expected private mode");
        let e = v.plugins.studio.editor.as_ref().unwrap();
        Ok((
            crate::player::hwnd(w)?,
            [e.base.clone(), e.model.clone(), e.key.clone()],
        ))
    })??;
    // Exercise the native handler installed during paint, including switching back.
    for (n, value) in [
        (0, "local"),
        (1, "test-model"),
        (2, "test-only"),
        (0, "replaced"),
    ] {
        let field = &fields[n];
        window.update(cx, |_, w, cx| field.update(cx, |i, cx| i.focus(w, cx)))?;
        delay(cx).await;
        if n == 2 {
            use windows_sys::Win32::UI::WindowsAndMessaging::{
                PostMessageW, WA_ACTIVE, WA_INACTIVE, WM_ACTIVATE,
            };
            // Simulate leaving to copy a token and returning, without taking foreground focus.
            for state in [WA_INACTIVE, WA_ACTIVE] {
                let posted =
                    unsafe { PostMessageW(hwnd as *mut _, WM_ACTIVATE, state as usize, 0) };
                ensure!(posted != 0, "WM_ACTIVATE failed");
                delay(cx).await;
            }
        }
        for ch in value.encode_utf16() {
            use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CHAR};
            // This HWND belongs to the isolated probe, and WM_CHAR contains no pointers.
            let posted = unsafe { PostMessageW(hwnd as *mut _, WM_CHAR, ch as usize, 1) };
            ensure!(posted != 0, "WM_CHAR failed");
            cx.background_executor()
                .timer(Duration::from_millis(25))
                .await;
        }
        delay(cx).await;
        window.update(cx, |_, w, cx| -> Result<()> {
            let i = field.read(cx);
            ensure!(i.is_focused(w), "Field {n} lost focus");
            ensure!(
                i.text() == value,
                "Field {n} missed input, length {}",
                i.text().len()
            );
            ensure!(i.layout_is_current(), "Field {n} stopped repainting");
            Ok(())
        })??;
    }
    window.update(cx, |v, w, cx| -> Result<()> {
        use gpui::{ClipboardItem, EntityInputHandler};
        let [base, model, key] = &fields;
        ensure!(
            v.focus.contains_focused(w, cx),
            "Studio editor lost window focus"
        );
        model.update(cx, |i, cx| i.focus(w, cx));
        // A paste or composition callback queued for the old field must be ignored.
        base.update(cx, |i, cx| {
            i.paste(ClipboardItem::new_string("stale".into()), w, cx);
            i.replace_and_mark_text_in_range(None, "stale", None, w, cx);
        });
        ensure!(
            base.read(cx).text() == "replaced",
            "Stale callback edited the URL"
        );
        model.update(cx, |i, cx| {
            i.replace_and_mark_text_in_range(None, "mo", Some(2..2), w, cx);
            i.replace_text_in_range(None, "模型", w, cx);
        });
        ensure!(
            model.read(cx).unmarked_text() == Some("模型"),
            "Composition failed"
        );
        key.update(cx, |i, cx| {
            i.focus(w, cx);
            i.paste(ClipboardItem::new_string("test-paste".into()), w, cx);
        });
        ensure!(key.read(cx).text() == "test-paste", "Key paste failed");
        Ok(())
    })??;
    delay(cx).await;
    window.update(cx, |_, _, cx| -> Result<()> {
        ensure!(
            fields
                .iter()
                .all(|field| field.read(cx).layout_is_current()),
            "Input layout did not refresh"
        );
        eprintln!("CADENCE studio fields=true composition=true paste=true");
        Ok(())
    })??;
    if std::env::var_os("OPENPLAYER_TEST_IDLE").is_some() {
        eprintln!("CADENCE end studio idle");
        return Ok(());
    }
    window.update(cx, |v, _, cx| v.send("studio", json!(["edit", ""]), cx))?;
    delay(cx).await;
    window.update(cx, |v, window, cx| -> Result<()> {
        use gpui::EntityInputHandler;
        let e = v.plugins.studio.editor.as_ref().unwrap();
        for (field, value) in [
            (&e.base, "https://example.invalid/v1/responses"),
            (&e.model, "example"),
            (&e.key, "test-only"),
        ] {
            field.update(cx, |input, cx| {
                input.focus(window, cx);
                input.replace_text_in_range(None, value, window, cx)
            });
        }
        v.send("studio", json!(["apply", ""]), cx);
        ensure!(
            v.plugins.studio.editor.is_none() && v.plugins.studio.secret.is_some(),
            "Service was not configured"
        );
        ensure!(
            !serde_json::to_string(&v.plugins.studio.config)?.contains("test-only"),
            "Secret persisted"
        );
        let pref = format!("service:{id}");
        ensure!(
            v.controller.plugin_preference(&pref).is_none(),
            "Private draft was persisted"
        );
        v.send("studio", json!(["edit", ""]), cx);
        v.send("studio", json!(["save", ""]), cx);
        v.plugins.studio.revoke();
        v.open_service(id, cx);
        let restored = &v.plugins.studio;
        ensure!(
            restored.config.endpoint == "https://example.invalid/v1"
                && restored.config.model == "example"
                && restored.secret.as_deref() == Some("test-only")
                && v.controller
                    .plugin_preference(&pref)
                    .is_some_and(|s| !s.contains("test-only")),
            "Saved connection did not survive reopening"
        );
        Ok(())
    })??;
    delay(cx).await;
    window.update(cx, |v, window, cx| -> Result<()> {
        use gpui::EntityInputHandler;
        v.send("studio", json!(["edit", ""]), cx);
        let e = v.plugins.studio.editor.as_ref().unwrap();
        e.base.update(cx, |input, cx| {
            input.focus(window, cx);
            input.replace_text_in_range(None, "https://other.invalid/v1", window, cx)
        });
        v.send("studio", json!(["apply", ""]), cx);
        ensure!(
            v.plugins.studio.secret.is_none(),
            "Key retained on service change"
        );
        eprintln!("CADENCE studio custom_service=true cleared_key=true");
        v.plugins.studio.revoke();
        v.open_service(id, cx);
        ensure!(
            v.plugins.studio.secret.is_some(),
            "Private edit replaced saved connection"
        );
        v.send("studio", json!(["edit", ""]), cx);
        v.send("studio", json!(["clear", ""]), cx);
        v.plugins.studio.revoke();
        v.open_service(id, cx);
        ensure!(
            v.plugins.studio.secret.is_none() && v.plugins.studio.config.model == "example",
            "Clear key failed"
        );
        v.send("studio", json!(["reset", ""]), cx);
        ensure!(
            !v.plugins.studio.config.endpoint.is_empty(),
            "Reset without confirmation"
        );
        v.send("studio", json!(["reset", ""]), cx);
        v.plugins.studio.revoke();
        v.open_service(id, cx);
        let cleared = &v.plugins.studio;
        ensure!(
            cleared.config.endpoint.is_empty()
                && cleared.config.model.is_empty()
                && cleared
                    .vault
                    .as_ref()
                    .unwrap()
                    .read("https://example.invalid/v1")?
                    .is_none(),
            "Reset failed"
        );
        eprintln!("CADENCE studio saved=true temporary=true forgot_key=true reset=true");
        v.send("studio", json!(["mode", "speech"]), cx);
        v.send("studio", json!(["source", "en"]), cx);
        v.send("studio", json!(["target", "off"]), cx);
        Ok(())
    })??;
    delay(cx).await;
    for speech in [true, false] {
        if !speech && online.is_none() {
            break;
        }
        window.update(cx, |v, _, cx| -> Result<()> {
            if !speech {
                v.open_service(id, cx);
                v.send("studio", json!(["mode", "track"]), cx);
                let s = &mut v.plugins.studio;
                s.editor = None;
                s.config.endpoint = std::env::var("OPENPLAYER_TEST_ENDPOINT")?;
                s.config.model = std::env::var("OPENPLAYER_TEST_MODEL")?;
                s.secret = online.clone();
            }
            v.send("studio", json!(["start", ""]), cx);
            ensure!(
                v.plugins.studio.live.is_some(),
                "Start failed {}",
                v.plugins.studio.notice
            );
            Ok(())
        })??;
        let start = Instant::now();
        loop {
            delay(cx).await;
            if window.update(cx, |v, _, _| -> Result<bool> {
                let s = &v.plugins.studio;
                ensure!(s.live.is_some(), "Service failed {}", s.notice);
                if let Some(c) = s.cues.values().next() {
                    ensure!(
                        if speech {
                            c.text.to_lowercase().contains("moon")
                                || c.text.to_lowercase().contains("mountain")
                        } else {
                            c.translation.contains('月')
                        },
                        "Unexpected cue at {}..{} ({} ms)",
                        c.start_ms,
                        c.end_ms,
                        v.ui.position * 1000.
                    );
                    ensure!(v.service_caption(false).is_some(), "Overlay missing");
                    eprintln!(
                        "CADENCE studio speech={speech} overlay=true elapsed={:?}",
                        start.elapsed()
                    );
                    return Ok(true);
                }
                Ok(false)
            })?? {
                break;
            }
            ensure!(start.elapsed() < Duration::from_secs(45), "No cue");
        }
        if !speech {
            let before = window.update(cx, |v, _, cx| {
                v.send("studio", json!(["dual", "translated"]), cx);
                v.playback(Cmd::TogglePlayback, cx);
                v.plugins.studio.serial
            })?;
            for _ in 0..5 {
                delay(cx).await;
            }
            window.update(cx, |v, _, cx| -> Result<()> {
                ensure!(
                    v.ui.playing && v.ui.position > 0.1,
                    "Playback did not resume"
                );
                ensure!(
                    v.plugins.studio.serial == before
                        && v.plugins
                            .studio
                            .live
                            .as_ref()
                            .is_some_and(|l| l.hidden.is_some()),
                    "Translation-only display or pause continuity failed"
                );
                v.playback(Cmd::TogglePlayback, cx);
                v.send("studio", json!(["dual", "both"]), cx);
                Ok(())
            })??;
            delay(cx).await;
            delay(cx).await;
            window.update(cx, |v, _, _| -> Result<()> {
                ensure!(
                    v.plugins
                        .studio
                        .live
                        .as_ref()
                        .is_some_and(|l| l.hidden.is_none()),
                    "Original subtitles stayed hidden"
                );
                eprintln!("CADENCE studio playback=true bilingual=true");
                Ok(())
            })??;
        }
        window.update(cx, |v, _, cx| {
            v.playback(Cmd::SeekTo(1.), cx);
        })?;
        delay(cx).await;
        window.update(cx, |v, _, cx| -> Result<()> {
            v.send("studio", json!(["stop", ""]), cx);
            ensure!(
                v.plugins.studio.live.is_none() && v.plugins.studio.active.is_none(),
                "Stop failed"
            );
            Ok(())
        })??;
    }
    window.update(cx, |v, _, cx| -> Result<()> {
        v.send("togglePlugin", json!(id), cx);
        ensure!(v.plugins.studio.secret.is_none(), "secret survived disable");
        Ok(())
    })??;
    eprintln!("CADENCE end studio");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn export_dual_and_translation_only() {
        let mut cues = BTreeMap::new();
        cues.insert(
            1,
            Cue {
                start_ms: 1,
                end_ms: 1100,
                text: "Moon".into(),
                translation: "月亮".into(),
            },
        );
        for (dual, caption) in [(true, "Moon\n月亮"), (false, "月亮")] {
            let mut bytes = vec![];
            write_srt(&mut bytes, &cues, dual).unwrap();
            assert_eq!(
                String::from_utf8(bytes).unwrap(),
                format!("1\n00:00:00,001 --> 00:00:01,100\n{caption}\n\n")
            );
        }
    }
    #[test]
    fn times_and_multiline() {
        let cues = parse_srt(
            "1\r\n00:00:01,003 --> 00:00:04,555\r\nHi\r\nthere\r\n\r\n2\r\n00:00:06,100 --> 00:00:07,200\r\nTest",
            0.25,
        );
        assert_eq!(cues.len(), 2);
        assert_eq!(time_srt(cues[0].start_ms), "00:00:01,253");
        assert_eq!(cues[0].text, "Hi\nthere");
    }
}
