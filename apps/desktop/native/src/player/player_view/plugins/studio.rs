use super::PlayerView;
use super::models::{Asset, model_label};
use super::speech;
use crate::player::player_view::quick_open::address::AddressInput;
use crate::player::widgets::{command, item_id, text_button};
use anyhow::{Context as _, Result, ensure};
use gpui::Entity;
use gpui::{Context, Div, FontWeight, div, prelude::*, px};
use openplayer_plugin_runtime::service::Worker;
use openplayer_plugin_sdk::{
    Permission, Runtime,
    service::{Cue, MediaInfo, PROTOCOL, Request, STREAM_CUES},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, VecDeque},
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

mod caption;
mod connection;
#[cfg(windows)]
mod vault;
use crate::player::player_view::quick_open::address::input_field;
use crate::player::theme::icon;
use connection::Editor;
pub(super) const TINY: &str = "ggml-tiny-q5_1.bin";

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub(super) struct Options {
    pub(super) speech: bool,
    #[serde(rename = "sourceChosen")]
    pub(super) source_chosen: bool,
    pub(super) target: String,
    pub(super) language: String,
    device: String,
    weights: String,
    // Old profiles could have stored the built-in service. Require a new explicit choice.
    #[serde(rename = "customBase")]
    endpoint: String,
    #[serde(rename = "customModel")]
    model: String,
    #[serde(rename = "savedKey")]
    saved_key: bool,
    pub(super) bilingual: bool,
    #[serde(alias = "spacePunctuation")]
    pub(super) alternate: bool,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            speech: false,
            source_chosen: false,
            target: "Simplified Chinese".into(),
            language: "auto".into(),
            device: "cpu".into(),
            weights: TINY.into(),
            endpoint: String::new(),
            model: String::new(),
            saved_key: false,
            bilingual: true,
            alternate: false,
        }
    }
}

pub(super) fn speech_service(m: &openplayer_plugin_sdk::PluginManifest) -> bool {
    m.runtime == Some(Runtime::Service)
        && m.permissions.contains(&Permission::AudioRead)
        && m.permissions.contains(&Permission::SubtitleWrite)
}

pub(super) fn options_for(
    manifest: Option<&openplayer_plugin_sdk::PluginManifest>,
    stored: Option<&str>,
) -> Options {
    let mut defaults = Options::default();
    let mut alternate = false;
    if let Some(m) = manifest {
        for setting in &m.settings {
            use openplayer_plugin_sdk::Binding;
            match setting.binding {
                Binding::Presentation => {
                    alternate = true;
                    defaults.alternate = setting.default == "true";
                }
                Binding::Suggestions => match setting.id.as_str() {
                    "source" => defaults.language.clone_from(&setting.default),
                    "target" => defaults.target.clone_from(&setting.default),
                    "mode" => defaults.speech = setting.default == "speech",
                    "dual" => defaults.bilingual = setting.default == "both",
                    _ => {}
                },
                _ => {}
            }
        }
    }
    let mut config: Options = stored
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or(defaults);
    config.alternate &= alternate;
    config
}

impl Studio {
    pub(super) fn running(&self) -> bool {
        self.live.is_some()
    }
}

struct Live {
    caption: caption::Caption,
    processed: BTreeMap<u64, u64>,
    generation: u64,
    translator: Option<Worker>,
    translations: VecDeque<Cue>,
    translating: Option<u64>,
    worker: Option<Worker>,
    decoder: Option<speech::Decoder>,
    cursor: u64,
    last: u64,
    request: u64,
    track: (i64, i64),
    authored_ass: bool,
    media: MediaInfo,
    srt: Vec<Cue>,
    next: usize,
    observed: Option<(u64, String)>,
    hidden: Option<std::sync::Weak<openplayer_backend_mpv::Mpv>>,
    delay: f64,
    source: String,
    audio_relay: Option<super::views::library::AudioRelay>,
    private: bool,
}
impl Drop for Live {
    fn drop(&mut self) {
        self.decoder = None;
        if let Some(mpv) = self.hidden.take().and_then(|m| m.upgrade()) {
            let _ = mpv.set_property("sub-visibility", true);
        }
    }
}
const TARGETS: [(&str, &str); 5] = [
    ("Simplified Chinese", "简体中文"),
    ("Traditional Chinese", "繁體中文"),
    ("English", "English"),
    ("Japanese", "日本語"),
    ("Korean", "한국어"),
];
const LANGUAGES: &str = "en zh de es ru ko fr ja pt tr pl ca nl ar sv it id hi fi vi he uk el ms cs ro da hu ta no th ur hr bg lt la mi ml cy sk te fa lv bn sr az sl kn et mk br eu is hy ne mn bs kk sq sw gl mr pa si km sn yo so af oc ka be tg sd gu am yi lo uz fo ht ps tk nn mt sa lb my bo tl mg as tt haw ln ha ba jw su yue";
fn valid_language(code: &str) -> bool {
    LANGUAGES.split_whitespace().any(|lang| lang == code)
}
fn valid_target(name: &str) -> bool {
    !name.is_empty()
        && !name.eq_ignore_ascii_case("off")
        && name.chars().count() <= 64
        && name.chars().any(char::is_alphabetic)
        && name.chars().all(|c| {
            c.is_alphanumeric()
                || unicode_normalization::char::is_combining_mark(c)
                || " -_()（）'’·".contains(c)
        })
}
struct LanguageInput {
    source: bool,
    field: Entity<AddressInput>,
    invalid: bool,
}
#[derive(Default)]
pub(super) struct Studio {
    pub(super) id: String,
    pub(super) config: Options,
    secret: Option<String>,
    #[cfg(windows)]
    vault: Option<vault::Vault>,
    temporary: bool,
    confirm_reset: bool,
    editor: Option<Editor>,
    language_input: Option<LanguageInput>,
    detected: Option<String>,
    show_models: bool,
    live: Option<Live>,
    styled_track: caption::Track,
    cues: BTreeMap<u64, Cue>,
    active: Option<u64>,
    history_page: Option<usize>,
    pub(super) notice: String,
    job: Option<gpui::Task<()>>,
    serial: u64,
    pub(super) open: bool,
    models: Vec<String>,
    pub(super) download_failed: bool,
    cpu: bool,
    needs_msvc: bool,
    cuda: bool,
    private: bool,
}

pub(super) struct TranscriptInput {
    external: Option<String>,
    delay: f64,
    cues: Vec<Cue>,
    missing: String,
}
impl TranscriptInput {
    pub(super) fn lines(self) -> Result<Vec<openplayer_plugin_sdk::TranscriptLine>> {
        let cues = self
            .external
            .as_deref()
            .and_then(|path| read_srt(path, self.delay))
            .filter(|v| !v.is_empty())
            .unwrap_or(self.cues);
        let mut bytes = 0;
        let mut lines = Vec::new();
        for c in cues {
            let text = c.text.split_whitespace().collect::<Vec<_>>().join(" ");
            if text.is_empty() {
                continue;
            }
            bytes += text.len() + 84;
            if bytes > 420_000 {
                break;
            }
            lines.push(openplayer_plugin_sdk::TranscriptLine {
                start_ms: c.start_ms,
                end_ms: c.end_ms,
                text,
            });
        }
        ensure!(!lines.is_empty(), "{}", self.missing);
        Ok(lines)
    }
}
impl Studio {
    pub(super) fn transcript_input(
        &self,
        controller: &crate::player::controller::Controller,
        delay: f64,
        missing: String,
    ) -> Result<TranscriptInput> {
        self.transcript_source(controller, delay, missing, true)
    }

    fn transcript_source(
        &self,
        controller: &crate::player::controller::Controller,
        delay: f64,
        missing: String,
        include_cues: bool,
    ) -> Result<TranscriptInput> {
        let (mpv, _) = controller.plugin_local_video().context(missing.clone())?;
        let external = mpv
            .get_property::<String>("current-tracks/sub/external-filename")
            .ok()
            .filter(|s| Path::new(s).is_absolute());
        Ok(TranscriptInput {
            external,
            delay,
            cues: if include_cues {
                self.cues.values().take(20_000).cloned().collect()
            } else {
                Vec::new()
            },
            missing,
        })
    }

    pub(super) fn tool_transcript(
        &self,
        id: &str,
        controller: &crate::player::controller::Controller,
        delay: f64,
    ) -> Result<TranscriptInput> {
        // A service can read the user's selected subtitle file without
        // replacing another active service or receiving its generated cues.
        self.transcript_source(
            controller,
            delay,
            "No transcript".into(),
            self.id == id && !self.private,
        )
    }

    pub(super) fn subtitle_export(
        &self,
        id: &str,
    ) -> Result<impl FnOnce() -> Result<StagedCaptions> + Send + use<>> {
        ensure!(
            self.id == id && !self.private,
            "No active transcript for this service"
        );
        let cues = self.cues.clone();
        let (dual, clean) = (self.config.bilingual, self.config.alternate);
        Ok(move || stage_export(&cues, dual, clean, false))
    }

    fn runtime(&self) -> Asset {
        if cfg!(unix) || self.config.device == "cpu" {
            Asset::Cpu
        } else {
            Asset::Cuda
        }
    }
    fn runtime_ready(&self) -> bool {
        if self.runtime() == Asset::Cpu {
            self.cpu
        } else {
            self.cuda
        }
    }
    fn missing_dependency(&self) -> Option<&'static str> {
        if !self.runtime_ready() {
            return Some(if self.needs_msvc {
                "needVc"
            } else if self.runtime() == Asset::Cpu {
                "missingCpu"
            } else {
                "missingCuda"
            });
        }
        (!self.models.contains(&self.config.weights)).then_some("missingWeights")
    }
    fn local_ready(&self) -> bool {
        self.missing_dependency().is_none()
    }
    pub(super) fn stop(&mut self, clear: bool) {
        self.serial = self.serial.wrapping_add(1);
        self.job = None;
        self.live = None;
        self.detected = None;
        self.active = None;
        if clear || self.private {
            self.cues.clear();
            self.history_page = None;
            self.notice.clear();
        }
    }
    pub(super) fn close_panel(&mut self) {
        self.confirm_reset = false;
        self.editor = None;
        self.language_input = None;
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
#[cfg(any(windows, test))]
fn runtime_dir(custom: &Path, backend: &str) -> PathBuf {
    let managed = custom.join(format!("{backend}-b5907"));
    if managed.join("whisper-cli.exe").is_file() {
        managed
    } else {
        custom.join(backend)
    }
}
fn usable_weights(path: &Path, name: &str) -> bool {
    let Ok(info) = path.metadata() else {
        return false;
    };
    info.is_file()
        && info.len() >= 1024 * 1024
        && super::models::MODELS
            .iter()
            .find(|(file, _, _)| *file == name)
            .is_none_or(|(_, size, _)| *size == info.len())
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
fn display(c: &Cue, alternate: bool) -> (&str, &str) {
    if alternate && let Some(p) = &c.presentation {
        return (&p.text, &p.translation);
    }
    (&c.text, &c.translation)
}

pub(super) struct StagedCaptions {
    out: tempfile::NamedTempFile,
    path: PathBuf,
}

impl StagedCaptions {
    pub(super) fn publish(self) -> Result<PathBuf> {
        self.out.persist_noclobber(&self.path)?;
        Ok(self.path)
    }
}

fn export(cues: &BTreeMap<u64, Cue>, dual: bool, clean: bool, vtt: bool) -> Result<PathBuf> {
    stage_export(cues, dual, clean, vtt)?.publish()
}

fn stage_export(
    cues: &BTreeMap<u64, Cue>,
    dual: bool,
    clean: bool,
    vtt: bool,
) -> Result<StagedCaptions> {
    ensure!(!cues.is_empty(), "No captions");
    let root = crate::player::capture::capture_directory(None)?;
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_millis();
    let ext = if vtt { "vtt" } else { "srt" };
    let path = root.join(format!("OpenPlayer-{t}.{ext}"));
    let mut out = tempfile::NamedTempFile::new_in(&root)?;
    write_captions(&mut out, cues, dual, clean, vtt)?;
    Ok(StagedCaptions { out, path })
}

fn write_captions(
    mut out: impl Write,
    cues: &BTreeMap<u64, Cue>,
    dual: bool,
    clean: bool,
    vtt: bool,
) -> Result<()> {
    if vtt {
        writeln!(out, "WEBVTT\n")?;
    }
    let time = |ms| {
        if vtt {
            time_srt(ms).replace(',', ".")
        } else {
            time_srt(ms)
        }
    };
    let escape = |text: &str| {
        if vtt {
            text.replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
        } else {
            text.to_owned()
        }
    };
    let mut index = 0;
    for c in cues.values() {
        let (text, translation) = display(c, clean);
        if text.is_empty() && translation.is_empty() {
            continue;
        }
        index += 1;
        writeln!(
            out,
            "{}\n{} --> {}",
            index,
            time(c.start_ms),
            time(c.end_ms)
        )?;
        if !text.is_empty() && (translation.is_empty() || dual) {
            writeln!(out, "{}", escape(text))?;
        }
        if !translation.is_empty() {
            writeln!(out, "{}", escape(translation))?;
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
        let (a, b, c) = (i.next()??, i.next()??, i.next()??);
        let (h, m, s, ms) = match i.next() {
            Some(value) => (a, b, c, value?),
            None if s.contains('.') => (0, a, b, c),
            _ => return None,
        };
        if i.next().is_some() {
            return None;
        }
        if h >= 100 || m >= 60 || s >= 60 || ms >= 1000 {
            return None;
        }
        Some((((h * 60 + m) * 60 + s) * 1000 + ms).saturating_add_signed((delay * 1000.) as i64))
    }
    let mut cues = data
        .replace("\r\n", "\n")
        .split("\n\n")
        .filter_map(|block| {
            let (first, rest) = block.trim().split_once('\n')?;
            let rest = if first.contains("-->") {
                block.trim()
            } else {
                rest
            };
            let (range, text) = rest.split_once('\n')?;
            let (a, b) = range.split_once("-->")?;
            let start_ms = time(a, delay)?;
            let end_ms = time(b.split_whitespace().next()?, delay)?;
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
    if !matches!(
        path.extension()?.to_str()?.to_ascii_lowercase().as_str(),
        "srt" | "vtt"
    ) || !path.is_file()
    {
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

fn selected(mpv: &openplayer_backend_mpv::Mpv) -> (i64, i64) {
    (
        mpv.get_property::<i64>("aid").unwrap_or(0),
        mpv.get_property::<i64>("sid").unwrap_or(0),
    )
}
impl PlayerView {
    pub(in crate::player::player_view) fn subtitle_output(
        &self,
    ) -> Option<Arc<openplayer_backend_mpv::Mpv>> {
        #[cfg(windows)]
        if let Some(renderer) = &self.renderer {
            return renderer.subtitle_target().cloned();
        }
        None
    }

    #[cfg(windows)]
    pub(in crate::player::player_view) fn prepare_effect_subtitles(
        &mut self,
        window: &gpui::Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let Some((mpv, _)) = self.controller.plugin_media() else {
            return Ok(());
        };
        let sid = self
            .plugins
            .studio
            .styled_track
            .refresh(&mpv, self.controller.media_generation());
        let live = self.plugins.studio.live.is_some();
        if !live && (sid <= 0 || self.plugins.studio.styled_track.authored_ass(&mpv, sid)) {
            return self.restore_effect_subtitles(window);
        }
        let attaching = self.subtitle_output().is_none();
        if attaching {
            let mut updates = self
                .renderer
                .as_mut()
                .context("No video renderer")?
                .attach_subtitles(window)?;
            cx.spawn(async move |view, cx| {
                while updates.recv().await.is_some() {
                    if view
                        .update(cx, |v, cx| {
                            v.plugins.studio.styled_track.invalidate_output();
                            cx.notify();
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
            if let Some(l) = &mut self.plugins.studio.live {
                l.caption.clear();
            }
        }
        if let Some(l) = &mut self.plugins.studio.live {
            if sid > 0
                && !l.authored_ass
                && l.hidden.is_none()
                && mpv.get_property::<bool>("sub-visibility")?
            {
                mpv.set_property("sub-visibility", false)?;
                l.hidden = Some(Arc::downgrade(&mpv));
            }
        } else {
            // A new track or a visibility change may arrive between source frames.
            // Keep native text off the effect surface even on these extra paints.
            let studio = &mut self.plugins.studio;
            studio.styled_track.sync(
                &mpv,
                self.renderer.as_ref().and_then(|r| r.subtitle_target()),
                self.controller.subtitle_style(),
                if self.chrome_visible { 134. } else { 34. },
            );
            ensure!(
                studio.styled_track.isolated() || !mpv.get_property::<bool>("sub-visibility")?,
                "The selected subtitle track cannot be separated from the video"
            );
        }
        self.renderer.as_mut().unwrap().draw_subtitles(window)
    }

    #[cfg(windows)]
    pub(in crate::player::player_view) fn restore_effect_subtitles(
        &mut self,
        window: &gpui::Window,
    ) -> Result<()> {
        if self.subtitle_output().is_some() {
            self.renderer.as_mut().unwrap().remove_subtitles(window)?;
            if let Some(l) = &mut self.plugins.studio.live {
                l.caption.clear();
            }
            self.sync_text_track();
        }
        Ok(())
    }

    pub(in crate::player::player_view) fn sync_text_track(&mut self) {
        let output = self.subtitle_output();
        let s = &mut self.plugins.studio;
        let style = self.controller.subtitle_style();
        if s.live.is_none()
            && (style.needs_overlay() || output.is_some())
            && !self.ui.audio_only
            && let Some((mpv, _)) = self.controller.plugin_media()
        {
            s.styled_track
                .refresh(&mpv, self.controller.media_generation());
            s.styled_track.sync(
                &mpv,
                output.as_ref(),
                style,
                if self.chrome_visible { 134. } else { 34. },
            );
        } else {
            #[cfg(windows)]
            if self.renderer.as_ref().is_some_and(|r| !r.plain_video()) && self.ui.loaded {
                s.styled_track.release();
                return;
            }
            s.styled_track.clear();
        }
    }

    pub(in crate::player::player_view) fn sync_studio_state(
        &mut self,
        state: &crate::player::ui_state::UiState,
    ) {
        let studio = &mut self.plugins.studio;
        if (!state.loaded && self.ui.loaded
            || state.queue_id() != self.ui.queue_id()
            || state.media.as_ref().map(|m| &m.name) != self.ui.media.as_ref().map(|m| &m.name))
            && self
                .plugins
                .view
                .as_ref()
                .is_some_and(|view| view.reads_captions)
        {
            self.plugins.view = None;
        }
        if state.settings.as_deref() != Some("plugins") {
            studio.close_panel();
        }
        if !state.loaded && self.ui.loaded
            || state.incognito != self.ui.incognito
            || state.queue_id() != self.ui.queue_id()
            || state.media.as_ref().map(|m| &m.name) != self.ui.media.as_ref().map(|m| &m.name)
        {
            studio.stop(true);
            self.preferences.invalidate();
            studio.styled_track.clear();
            self.plugins.service_job = None;
            if state.incognito != self.ui.incognito {
                self.plugins.model_transfer = None;
                studio.revoke();
            }
        }
    }
    pub(super) fn open_service(&mut self, id: &str, cx: &mut Context<Self>) {
        self.prepare_studio(id, false, cx);
        self.send("openPlugins", Value::Null, cx);
        let s = &mut self.plugins.studio;
        s.open = true;
        if s.live.is_none() && s.config.target != "off" && s.config.endpoint.is_empty() {
            s.editor = Some(Editor::new(&s.config, cx));
        }
        cx.notify();
    }
    pub(super) fn prepare_studio(&mut self, id: &str, quick: bool, cx: &mut Context<Self>) {
        self.preferences.invalidate();
        let studio = &mut self.plugins.studio;
        if studio.id != id {
            let stored = self.controller.plugin_preference(&format!("service:{id}"));
            self.plugins.model_transfer = None;
            studio.revoke();
            studio.id = id.into();
            let manifest = self.plugins.registry.as_ref().and_then(|r| r.plugin(id));
            studio.config = options_for(manifest, stored.as_deref());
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
        let s = &mut self.plugins.studio;
        if (quick || s.local_ready())
            && !s.config.source_chosen
            && s.live.is_none()
            && !s.config.speech
            && self
                .controller
                .plugin_media()
                .is_some_and(|(m, _)| selected(&m).1 <= 0)
        {
            s.config.speech = true;
            if s.config.endpoint.is_empty() {
                s.config.target = "off".into();
            }
        }
        cx.notify();
    }
    pub(super) fn select_downloaded_model(&mut self, name: &str, cx: &mut Context<Self>) {
        let s = &self.plugins.studio;
        if s.live.is_none() && s.config.speech && s.models.iter().any(|m| m == name) {
            self.studio_command(&json!(["weights", name]), cx);
        }
    }
    pub(super) fn refresh_models(&mut self) {
        let (builtin, custom) = paths(&self.controller.plugin_directory());
        let s = &mut self.plugins.studio;
        s.download_failed = false;
        #[cfg(windows)]
        {
            s.needs_msvc = super::models::needs_msvc(&custom);
            s.cpu = runtime_dir(&custom, "cpu")
                .join("whisper-cli.exe")
                .is_file()
                || builtin.join("whisper-cli.exe").is_file();
            s.cuda = runtime_dir(&custom, "cuda")
                .join("whisper-cli.exe")
                .is_file();
        }
        #[cfg(unix)]
        {
            // The approved service contains Whisper. Only the model is a separate download.
            s.cpu = true;
            s.cuda = false;
            if !(cfg!(target_os = "macos") && s.config.device == "metal") {
                s.config.device = "cpu".into();
            }
        }
        s.models = [builtin, custom]
            .iter()
            .flat_map(|dir| std::fs::read_dir(dir).into_iter().flatten().flatten())
            .filter_map(|e| {
                let name = e.file_name().to_str()?.to_owned();
                (name.starts_with("ggml-")
                    && name.ends_with(".bin")
                    && name.len() < 100
                    && usable_weights(&e.path(), &name))
                .then_some(name)
            })
            .take(32)
            .collect();
        s.models.sort();
        s.models.dedup();
        if s.live.is_none()
            && !s.models.contains(&s.config.weights)
            && let Some(first) = s.models.first()
        {
            s.config.weights = first.clone();
        }
    }
    pub(in crate::player::player_view) fn studio_command(
        &mut self,
        value: &Value,
        cx: &mut Context<Self>,
    ) {
        let Some(key) = value[0].as_str() else { return };
        self.preferences.invalidate();
        let mut val = value[1].as_str().unwrap_or_default();
        let s = &mut self.plugins.studio;
        let id = s.id.clone();
        if id.is_empty() {
            return;
        }
        let custom;
        let key = if key == "applyLanguage" {
            let Some(input) = s.language_input.as_mut() else {
                return;
            };
            let text = input.field.read(cx).text().trim();
            custom = if input.source {
                text.to_ascii_lowercase()
            } else {
                text.to_owned()
            };
            if !(if input.source {
                valid_language(&custom)
            } else {
                valid_target(&custom)
            }) {
                input.invalid = true;
                cx.notify();
                return;
            }
            val = &custom;
            if input.source { "source" } else { "target" }
        } else {
            key
        };
        if matches!(key, "source" | "target" | "mode" | "cancelLanguage") {
            s.language_input = None;
        }
        if s.live.is_some()
            && match key {
                "mode" => s.config.speech == (val == "speech"),
                "target" => s.config.target == val,
                "source" => s.config.language == val,
                "weights" => s.config.weights == val,
                "device" => s.config.device == val,
                _ => false,
            }
        {
            return;
        }
        s.notice.clear();
        let restart =
            s.live.is_some() && matches!(key, "mode" | "source" | "target" | "weights" | "device");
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
            "start" | "quickStart" => {
                if let Err(e) = self.start_studio(cx) {
                    self.plugins.studio.notice = e.to_string();
                } else if key == "start" {
                    self.send("closeSettings", Value::Null, cx);
                }
            }
            "history" => {
                s.history_page = if s.history_page.is_some() {
                    None
                } else {
                    Some(0)
                };
            }
            "historyPage" => s.history_page = val.parse().ok(),
            "jumpCue" => {
                if let Ok(ms) = val.parse::<u64>()
                    && s.cues.contains_key(&ms)
                    && self.ui.loaded
                {
                    self.playback(
                        openplayer_core::PlaybackCommand::SeekTo(ms as f64 / 1000.),
                        cx,
                    );
                    self.send("closeSettings", Value::Null, cx);
                }
                return;
            }
            "export" | "exportVtt" => {
                if !self.controller.private_session()
                    && !s.private
                    && self
                        .plugins
                        .registry
                        .as_ref()
                        .and_then(|r| r.plugin(&id))
                        .is_some_and(|m| m.permissions.contains(&Permission::Export))
                {
                    match export(
                        &s.cues,
                        s.config.bilingual,
                        s.config.alternate,
                        key == "exportVtt",
                    ) {
                        Ok(path) => cx.reveal_path(&path),
                        Err(e) => s.notice = e.to_string(),
                    }
                }
            }
            "customLanguage" if s.live.is_none() => {
                let source = val == "source";
                let initial = if source && s.config.language != "auto" {
                    s.config.language.clone()
                } else if !source
                    && s.config.target != "off"
                    && !TARGETS.iter().any(|t| t.0 == s.config.target)
                {
                    s.config.target.clone()
                } else {
                    String::new()
                };
                let field = AddressInput::inline(initial, cx);
                s.language_input = Some(LanguageInput {
                    source,
                    field,
                    invalid: false,
                });
            }
            "cancelLanguage" => {}
            "showModels" => s.show_models = !s.show_models,
            #[cfg(windows)]
            "runtime"
                if s.live.is_none() && s.config.speech && !s.runtime_ready() && !s.needs_msvc =>
            {
                let kind = s.runtime();
                self.request_runtime(kind, cx);
            }
            #[cfg(windows)]
            "msvc" if s.needs_msvc => cx.open_url("https://aka.ms/vc14/vc_redist.x64.exe"),
            "download" if s.live.is_none() && s.config.speech => self.request_model(val, cx),
            "cancelModel" => self.plugins.model_transfer = None,
            "folder" => {
                let (_, custom) = paths(&self.controller.plugin_directory());
                if std::fs::create_dir_all(&custom).is_ok() {
                    cx.reveal_path(&custom);
                }
            }
            "refresh" => self.refresh_models(),
            "presentation" => s.config.alternate = val == "true",
            "dual" => {
                s.config.bilingual = val == "both";
            }
            _ => {
                s.stop(true);
                let cfg = &mut s.config;
                match key {
                    "mode" => {
                        cfg.source_chosen = true;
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
            "mode" | "source" | "target" | "weights" | "device" | "dual" | "presentation"
        ) {
            let pref = format!("service:{id}");
            let mut saved = s.config.clone();
            if s.temporary {
                // "Use once" is scoped to the connection, not language or model choices.
                let old: Options = self
                    .controller
                    .plugin_preference(&pref)
                    .and_then(|s| serde_json::from_str(&s).ok())
                    .unwrap_or_default();
                saved.endpoint = old.endpoint;
                saved.model = old.model;
                saved.saved_key = old.saved_key;
            }
            if let Ok(val) = serde_json::to_string(&saved) {
                self.controller.save_plugin_preference(&pref, val);
            }
        }
        if restart && let Err(e) = self.start_studio(cx) {
            self.plugins.studio.notice = e.to_string();
        }
        cx.notify()
    }
    pub(super) fn control_subtitles(
        &mut self,
        id: &str,
        action: openplayer_plugin_sdk::HostOperation,
        input: &Value,
        cx: &mut Context<Self>,
    ) -> Result<Value> {
        use openplayer_plugin_sdk::HostOperation as Op;
        self.prepare_studio(id, true, cx);
        let studio = &mut self.plugins.studio;
        match action {
            Op::Recognize | Op::Translate => {
                let speech = action == Op::Recognize;
                let target = if speech {
                    "off"
                } else {
                    input["language"]
                        .as_str()
                        .filter(|l| {
                            !l.is_empty() && l.len() <= 64 && !l.chars().any(char::is_control)
                        })
                        .context("Missing language")?
                };
                let previous = studio.config.clone();
                studio.config.speech = speech;
                studio.config.target = target.into();
                if let Err(e) = self.start_studio(cx) {
                    self.plugins.studio.config = previous;
                    return Err(e);
                }
                Ok(json!({"status":"accepted"}))
            }
            _ => anyhow::bail!("Unsupported subtitle operation"),
        }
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
        let audio_relay = self
            .plugins
            .catalog_playback
            .as_ref()
            .and_then(|p| p.audio_relay(self.controller.media_generation(), src));
        ensure!(
            perms.contains(&Permission::SubtitleWrite) && perms.contains(&Permission::PlaybackRead),
            "Requires subtitleWrite and playbackRead"
        );
        if cfg.speech {
            ensure!(
                perms.contains(&Permission::AudioRead)
                    && (Path::new(src).is_absolute()
                        || (audio_relay.is_some()
                            && mpv.get_property::<bool>("seekable").unwrap_or(false)))
                    && track.0 > 0
                    && self.ui.duration > 0.,
                "{}",
                self.ui.label("studio.speechSource")
            );
            if let Some(reason) = s.missing_dependency() {
                anyhow::bail!("{}", self.ui.label(&format!("studio.{reason}")));
            }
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
        // Keep speech inference independent from potentially slow Responses requests.
        let separate =
            cfg.speech && cfg.target != "off" && perms.contains(&Permission::SubtitleRead);
        let open = cx.background_executor().spawn(async move {
            let worker = registry.start_service(&id, &approval)?;
            let translator = separate.then(|| registry.start_service(&id, &approval));
            let cues = external
                .and_then(|f| read_srt(&f, delay))
                .unwrap_or_default();
            Ok::<_, anyhow::Error>((worker, translator, cues))
        });
        s.open = false;
        s.notice.clear();
        s.private = private;
        s.styled_track.clear();
        s.live = Some(Live {
            caption: Default::default(),
            processed: Default::default(),
            generation: self.ui.timeline_generation,
            translator: None,
            translations: VecDeque::new(),
            translating: None,
            worker: None,
            decoder: None,
            cursor: pos,
            last: pos,
            request: 0,
            track,
            authored_ass: !cfg.speech
                && matches!(
                    mpv.get_property::<String>("current-tracks/sub/codec")
                        .as_deref(),
                    Ok("ass" | "ssa")
                ),
            media,
            srt: vec![],
            next: 0,
            observed: None,
            hidden: None,
            delay,
            source,
            audio_relay,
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
                        Ok((w, translator, cues)) => {
                            let translator = translator.and_then(|r| match r {
                                Ok(worker) => Some(worker),
                                Err(_) => {
                                    s.notice = v.ui.label("studio.translationFailed").to_string();
                                    None
                                }
                            });
                            if let Some(l) = s.live.as_mut() {
                                l.worker = Some(w);
                                l.translator = translator;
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
                    .timer(Duration::from_millis(40))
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
        if src != live.source
            || self.controller.private_session() != live.private
            || (live.audio_relay.is_some()
                && !self
                    .plugins
                    .catalog_playback
                    .as_ref()
                    .is_some_and(|p| p.owns_stream(self.controller.media_generation(), src)))
        {
            self.plugins.studio.stop(true);
            cx.notify();
            return Ok(());
        }
        let eof = self.controller.playback_ended();
        if eof
            && (self.ui.loop_mode == "off"
                || (self.ui.loop_mode == "through" && !self.ui.queued_next))
        {
            self.plugins.studio.stop(false);
            cx.notify();
            return Ok(());
        }
        let speech = self.plugins.studio.config.speech;
        // Use the live clock (the UI snapshot can be 160 ms old). Read the
        // active track in the same worker request, and never poll across EOF.
        let sample = if eof {
            None
        } else {
            openplayer_backend_mpv::caption_sample(&mpv, speech)
        };
        let Some(sample) = sample else {
            let s = &mut self.plugins.studio;
            s.live.as_mut().unwrap().caption.clear();
            if s.active.take().is_some() {
                cx.notify();
            }
            return Ok(());
        };
        let position = sample.position.unwrap_or(self.ui.position);
        let pos = (position * 1000.) as u64;
        let current = sample.track;
        if (speech && live.track.0 != current)
            || (!speech && (live.track.1 != current || live.delay != self.ui.subtitle_delay))
        {
            self.plugins.studio.stop(true);
            return self.start_studio(cx);
        }
        let root = self.controller.plugin_directory();
        let output = self.subtitle_output();
        let s = &mut self.plugins.studio;
        let cfg = &s.config;
        let l = s.live.as_mut().unwrap();
        if l.last > pos.saturating_add(500)
            || pos > l.last.saturating_add(2000)
            || l.generation != self.ui.timeline_generation
        {
            // Seeking (including repeat-one) stays in the same privacy and media
            // session. Keep the model hot and reuse completed intervals.
            l.decoder = None;
            l.generation = self.ui.timeline_generation;
            l.cursor = if pos < 500 { 0 } else { pos };
            l.next = l.srt.partition_point(|c| c.end_ms <= pos);
            l.observed = None;
            // Rebuild the queue from cached originals after a seek. A previous
            // pass may have skipped a translation whose display time expired.
            l.translations.clear();
            if l.translator.is_some() {
                l.translations.extend(
                    s.cues
                        .range(pos.saturating_sub(120_000)..=pos + 16000)
                        .map(|(_, c)| c)
                        .filter(|c| {
                            c.end_ms > pos
                                && c.translation.is_empty()
                                && Some(c.start_ms) != l.translating
                        })
                        .take(128)
                        .cloned(),
                );
            }
        }
        l.last = pos;
        let w = l.worker.as_mut().unwrap();
        if let Some(reply) = w.poll()? {
            if let Some(error) = reply.error {
                anyhow::bail!("{}", error.chars().take(180).collect::<String>())
            }
            for cue in reply.cues {
                // Segment callbacks and the final reply can contain the same cue.
                // Do not re-translate or erase an in-flight translation.
                if cfg.speech
                    && cue.translation.is_empty()
                    && s.cues
                        .get(&cue.start_ms)
                        .is_some_and(|old| old.text == cue.text && old.end_ms == cue.end_ms)
                    && (l.translating == Some(cue.start_ms)
                        || l.translations.iter().any(|c| c.start_ms == cue.start_ms)
                        || !s.cues[&cue.start_ms].translation.is_empty())
                {
                    continue;
                }
                if l.translator.is_some() && cue.end_ms > pos && !cue.text.trim().is_empty() {
                    if l.translations.len() >= 128 {
                        l.translations.pop_front();
                    }
                    l.translations.push_back(cue.clone());
                }
                s.cues.insert(cue.start_ms, cue);
                if s.cues.len() > 20000 {
                    s.cues.pop_first();
                }
            }
            if let Some(message) = reply.message {
                if let Some(lang) = message
                    .strip_prefix("language:")
                    .filter(|v| v.len() <= 100 && v.split(',').all(valid_language))
                {
                    s.detected = Some(lang.replace(',', " / "));
                } else {
                    s.notice = message.chars().take(180).collect();
                }
            }
            cx.notify();
        }
        if let Some(translator) = &mut l.translator {
            let update = (|| -> Result<bool> {
                let mut changed = false;
                if let Some(reply) = translator.poll()? {
                    ensure!(reply.error.is_none(), "Translation failed");
                    for translated in reply.cues {
                        ensure!(
                            l.translating == Some(translated.start_ms),
                            "Mismatched translation"
                        );
                        if let Some(c) = s.cues.get_mut(&translated.start_ms)
                            && c.text == translated.text
                        {
                            c.translation = translated.translation;
                            c.presentation = translated.presentation;
                            changed = true;
                        }
                    }
                }
                while l.translations.front().is_some_and(|c| c.end_ms <= pos) {
                    l.translations.pop_front();
                }
                if !translator.busy()
                    && let Some(cue) = l.translations.pop_front()
                {
                    l.request += 1;
                    l.translating = Some(cue.start_ms);
                    let provider = self
                        .plugins
                        .registry
                        .as_ref()
                        .and_then(|r| r.plugin(&s.id))
                        .context("Missing service")?;
                    translator.submit(Request {
                        protocol: PROTOCOL,
                        id: l.request,
                        action: provider.actions[0].id.clone(),
                        position_ms: cue.start_ms,
                        media: None,
                        pcm: None,
                        cues: vec![cue],
                        options: super::forms::preferences(&self.controller, provider)
                            .into_iter()
                            .chain([
                                (STREAM_CUES.into(), "1".into()),
                                (
                                    openplayer_plugin_sdk::service::PRESENTATION.into(),
                                    "1".into(),
                                ),
                                ("target".into(), cfg.target.clone()),
                                ("model".into(), cfg.model.clone()),
                                ("endpoint".into(), cfg.endpoint.clone()),
                            ])
                            .collect(),
                        credential: s.secret.clone(),
                    })?;
                }
                Ok(changed)
            })();
            match update {
                Ok(true) => cx.notify(),
                Err(_) => {
                    if let Some(start) = l.translating.take()
                        && let Some(c) = s.cues.get_mut(&start)
                    {
                        c.translation.clear();
                        if let Some(v) = &mut c.presentation {
                            v.translation.clear();
                        }
                    }
                    l.translator = None;
                    l.translations.clear();
                    s.notice = self.ui.label("studio.translationFailed").to_string();
                    cx.notify();
                }
                Ok(false) => {}
            }
        }
        let delay = if cfg.speech {
            self.ui.subtitle_delay
        } else {
            0.
        };
        let active = caption::current(&s.cues, position, delay);
        // An authored original keeps its native layout alongside a translation.
        let combine = !l.authored_ass || cfg.alternate;
        if cfg.speech || ((combine || !cfg.bilingual) && (output.is_some() || active.is_some())) {
            if l.hidden.is_none()
                && mpv.get_property::<bool>("sub-visibility").unwrap_or(false)
                && mpv.set_property("sub-visibility", false).is_ok()
            {
                l.hidden = Some(Arc::downgrade(&mpv));
            }
        } else if l.hidden.take().is_some() {
            let _ = mpv.set_property("sub-visibility", true);
        }
        if let Some(cue) = active
            .and_then(|key| s.cues.get(&key))
            .filter(|_| !self.ui.audio_only)
        {
            let (text, translation) = display(cue, cfg.alternate);
            let original =
                if (combine && cfg.bilingual) || (!cfg.bilingual && translation.is_empty()) {
                    text
                } else {
                    ""
                };
            let margin = if self.chrome_visible {
                134.
            } else if !combine && cfg.bilingual {
                102.
            } else {
                34.
            };
            l.caption.show_live(
                output.as_ref().unwrap_or(&mpv),
                self.controller.subtitle_style(),
                margin,
                original,
                translation,
            );
        } else if let Some(output) = &output
            && (combine || !cfg.bilingual)
            && !cfg.speech
            && !self.ui.audio_only
        {
            // A text-track translation can still be in flight. Keep the original visible.
            let text = mpv.get_property::<String>("sub-text").unwrap_or_default();
            l.caption.show_live(
                output,
                self.controller.subtitle_style(),
                if self.chrome_visible { 134. } else { 34. },
                &text,
                "",
            );
        } else {
            l.caption.clear();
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
            // Auto detection is per segment. Re-detect more often for mixed-language audio.
            let span = if cfg.language == "auto" { 6000 } else { 10000 };
            while let Some((_, &end)) = l.processed.range(..=l.cursor).next_back()
                && end > l.cursor
            {
                l.cursor = end;
            }
            start = l.cursor;
            if start > pos + 10_000 || start + 100 >= l.media.duration_ms {
                return Ok(());
            }
            let decoder = if let Some(decoder) = &mut l.decoder {
                decoder
            } else {
                let source = match &l.audio_relay {
                    Some(relay) => speech::Input::Relay(relay.clone()),
                    None => speech::Input::File(l.source.clone()),
                };
                l.decoder.insert(speech::Decoder::new(source, current)?)
            };
            let end = (start + span).min(l.media.duration_ms);
            let Some(data) = decoder.poll(start, end)? else {
                return Ok(());
            };
            l.cursor = end;
            if l.processed.len() >= 20000 {
                l.processed.pop_first();
            }
            l.processed.insert(start, end);
            if data.len() < 6400 {
                return Ok(());
            }
            pcm = Some(data);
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
            let end_ms = if end > begin && end > 0. {
                ((end + self.ui.subtitle_delay) * 1000.) as u64
            } else {
                pos + 2000
            };
            let end_ms = end_ms.min(start_ms + 120000);
            if end_ms <= pos
                || end_ms <= start_ms
                || s.cues.get(&start_ms).is_some_and(|c| c.text == text)
            {
                return Ok(());
            }
            cues.push(Cue {
                start_ms,
                end_ms,
                text,
                translation: String::new(),
                ..Default::default()
            });
        }
        let (builtin, custom) = paths(&root);
        let plugin = self
            .plugins
            .registry
            .as_ref()
            .unwrap()
            .plugin(&s.id)
            .context("Missing service")?;
        let translate = cfg.target != "off"
            && !(cfg.speech && plugin.permissions.contains(&Permission::SubtitleRead));
        let mut options = BTreeMap::from([(
            "target".into(),
            if translate {
                cfg.target.clone()
            } else {
                "off".into()
            },
        )]);
        options.insert(STREAM_CUES.into(), "1".into());
        options.insert(
            openplayer_plugin_sdk::service::PRESENTATION.into(),
            "1".into(),
        );
        options.extend(super::forms::preferences(&self.controller, plugin));
        if translate {
            options.insert("endpoint".into(), cfg.endpoint.clone());
            options.insert("model".into(), cfg.model.clone());
        }
        if cfg.speech {
            #[cfg(windows)]
            let runtime = if cfg.device == "cpu" {
                let cpu = runtime_dir(&custom, "cpu");
                if cpu.join("whisper-cli.exe").is_file() {
                    cpu
                } else {
                    builtin.clone()
                }
            } else {
                runtime_dir(&custom, "cuda")
            };
            let weights = if usable_weights(&custom.join(&cfg.weights), &cfg.weights) {
                custom.join(&cfg.weights)
            } else {
                builtin.join(&cfg.weights)
            };
            #[cfg(unix)]
            options.insert("whisper".into(), "builtin".into());
            #[cfg(windows)]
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
                #[cfg(target_os = "macos")]
                "metal" => "metal".into(),
                #[cfg(not(windows))]
                _ => anyhow::bail!("Unsupported speech device"),
            };
            options.insert("device".into(), device);
            options.insert("language".into(), cfg.language.clone());
        }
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
            credential: if !translate { None } else { s.secret.clone() },
        })?;
        Ok(())
    }

    pub(in crate::player::player_view) fn service_caption(&self, chrome: bool) -> Option<Div> {
        let s = &self.plugins.studio;
        if s.live.as_ref()?.caption.visible() {
            return None;
        }
        let c = s.cues.get(&s.active?)?;
        let (text, translation) = display(c, s.config.alternate);
        let translated = !translation.is_empty();
        let show_text =
            (s.config.speech || s.live.as_ref()?.hidden.is_some() || self.ui.audio_only)
                && (s.config.bilingual || !translated)
                && !text.is_empty();
        if !show_text && !translated {
            return None;
        }
        // Audio-only playback and backends without an ASS overlay.
        let style = self.controller.subtitle_style();
        let size = (style.font_size * style.scale * 0.65) as f32;
        let color = gpui::rgb(
            u32::from_str_radix(style.text_color.trim_start_matches('#'), 16).unwrap_or(0xffffff),
        );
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
                        .gap(px((style.line_spacing.max(0.) * style.scale * 0.65) as f32))
                        .when(style.background, |d| {
                            let bg =
                                u32::from_str_radix(&style.background_color[1..], 16).unwrap_or(0);
                            d.rounded(px((style.background_radius * style.scale * 0.65) as f32))
                                .bg(gpui::rgba(
                                    (bg << 8) | ((style.background_opacity * 2.55).round() as u32),
                                ))
                                .p(px((style.background_padding * style.scale * 0.65) as f32))
                        })
                        .flex()
                        .flex_col()
                        .items_center()
                        .when(show_text, |d| {
                            d.child(
                                div()
                                    .font_family(style.font.clone())
                                    .text_size(px(size))
                                    .text_color(color)
                                    .child(text.to_owned()),
                            )
                        })
                        .when(translated, |d| {
                            d.child(
                                div()
                                    .font_family(style.font.clone())
                                    .text_size(px(size))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .when(show_text && style.line_spacing < 0., |d| {
                                        d.mt(px(((style.line_spacing * style.scale * 0.65) as f32)
                                            .max(1. - size)))
                                    })
                                    .text_color(color)
                                    .child(translation.to_owned()),
                            )
                        }),
                ),
        )
    }

    fn suggestions(&self, key: &str) -> Vec<(&str, &str)> {
        use openplayer_plugin_sdk::{Binding, SettingWidget};
        let s = &self.plugins.studio;
        if let Some(f) = self
            .plugins
            .registry
            .as_ref()
            .and_then(|r| r.plugin(&s.id))
            .and_then(|m| {
                m.settings
                    .iter()
                    .find(|f| f.binding == Binding::Suggestions && f.id == key)
            })
            && let SettingWidget::Choices { items } = &f.widget
        {
            let language = crate::player::locale::resolve_language(&self.ui.language);
            return items
                .iter()
                .map(|i| (i.value.as_str(), i.label.for_locale(language)))
                .collect();
        }
        // API 2 packages without a field declaration.
        let label = |key| crate::player::locale::label(&self.ui.language, key);
        if key == "mode" {
            vec![
                ("track", label("studio.track")),
                ("speech", label("studio.local")),
            ]
        } else if key == "dual" {
            vec![
                ("both", label("studio.dual")),
                ("translated", label("studio.single")),
            ]
        } else if key == "target" {
            TARGETS.to_vec()
        } else {
            vec![
                ("auto", label("studio.auto")),
                ("en", "English"),
                ("zh", "中文"),
                ("ja", "日本語"),
                ("ko", "한국어"),
            ]
        }
    }
    fn studio_menu(
        &self,
        key: &'static str,
        quick: bool,
        disabled: bool,
        cx: &Context<Self>,
    ) -> Div {
        use super::super::controls::{Choice, ChoiceMenu, Skin};
        let s = &self.plugins.studio;
        let cfg = &s.config;
        let p = self.palette;
        let lang = crate::player::locale::resolve_language(&self.ui.language);
        let info = self
            .plugins
            .registry
            .as_ref()
            .and_then(|r| r.plugin(&s.id))
            .and_then(|m| m.settings_ui.as_ref())
            .and_then(|ui| ui.field(key));
        let (title, value) = match key {
            "mode" => ("input", if cfg.speech { "speech" } else { "track" }),
            "source" => ("spoken", cfg.language.as_str()),
            "weights" => ("weights", cfg.weights.as_str()),
            _ => ("translation", cfg.target.as_str()),
        };
        let label = self.ui.label(&format!("studio.{title}"));
        let mut options = Vec::new();
        let mut values = Vec::new();
        if key == "weights" {
            for name in &s.models {
                values.push(name.clone());
                options.push(Choice::new(model_label(name)));
            }
        } else {
            if key == "target" && cfg.speech {
                values.push("off".to_owned());
                options.push(Choice::new(self.ui.label("studio.off")));
            }
            for (code, name) in self.suggestions(key) {
                if values.iter().any(|v| v == code) {
                    continue;
                }
                let mut choice = Choice::new(name.to_owned());
                if key == "mode" {
                    let speech = code == "speech";
                    choice = choice
                        .icon(if speech { "waveform" } else { "subtitles" })
                        .description(self.ui.label(if speech {
                            "preferences.speechHelp"
                        } else {
                            "preferences.trackHelp"
                        }));
                }
                values.push(code.to_owned());
                options.push(choice.annotated(info, code, lang));
            }
        }
        if !value.is_empty() && !values.iter().any(|v| v == value) {
            values.push(value.to_owned());
            options.push(Choice::new(value.to_owned()));
        }
        let selected = values.iter().position(|v| v == value).unwrap_or_default();
        let menu = ChoiceMenu::new(
            item_id(
                if quick {
                    "quick-studio"
                } else {
                    "studio-field"
                },
                key,
            ),
            label.clone(),
            options,
            selected,
            (&self.ui, p),
            cx,
            move |v, index, _, cx| {
                if let Some(code) = values.get(index) {
                    v.studio_command(&json!([key, code]), cx);
                }
            },
        )
        .skin(Skin::from_field(info))
        .width(if quick { 154. } else { 188. })
        .disabled(disabled || self.plugins.busy);
        let title = div()
            .id(item_id("studio-label", key))
            .min_w_0()
            .flex_1()
            .text_size(px(13.))
            .child(label)
            .when_some(
                info.and_then(|i| i.help.as_ref())
                    .map(|h| h.for_locale(lang).to_owned().into())
                    .or_else(|| super::super::controls::subtitle_hint(&self.ui, key)),
                |d, h| crate::player::widgets::tooltip(d, h, p),
            );
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2()
            .min_w_0()
            .child(title)
            .child(menu)
    }

    fn studio_toggle(
        &self,
        op: &'static str,
        field: &str,
        label: &str,
        checked: bool,
        cx: &Context<Self>,
    ) -> Div {
        use super::super::controls::{Skin, Toggle};
        let p = self.palette;
        let info = self
            .plugins
            .registry
            .as_ref()
            .and_then(|r| r.plugin(&self.plugins.studio.id))
            .and_then(|m| m.settings_ui.as_ref())
            .and_then(|ui| ui.field(field));
        let lang = crate::player::locale::resolve_language(&self.ui.language);
        let title = div()
            .id(item_id("studio-help", field))
            .flex_1()
            .min_w_0()
            .text_size(px(13.))
            .child(label.to_owned())
            .when_some(
                info.and_then(|i| i.help.as_ref())
                    .map(|h| h.for_locale(lang).to_owned().into())
                    .or_else(|| super::super::controls::subtitle_hint(&self.ui, field)),
                |d, h| crate::player::widgets::tooltip(d, h, p),
            );
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .min_h(px(35.))
            .child(title)
            .child(
                Toggle::new(
                    item_id("studio-toggle", field),
                    label.to_owned(),
                    checked,
                    p,
                    cx,
                    move |v, on, _, cx| {
                        let value = match (op, on) {
                            ("dual", true) => "both",
                            ("dual", false) => "translated",
                            (_, true) => "true",
                            (_, false) => "false",
                        };
                        v.studio_command(&json!([op, value]), cx);
                    },
                )
                .skin(Skin::from_field(info))
                .disabled(self.plugins.busy),
            )
    }
    pub(super) fn studio_quick(&self, cx: &Context<Self>) -> Div {
        let s = &self.plugins.studio;
        let cfg = &s.config;
        let p = self.palette;
        let live = s.live.is_some();
        let tr = |k: &str| self.ui.label(&format!("studio.{k}")).to_string();
        let row = || div().flex().flex_wrap().items_center().gap_1();
        let label = |text: String| div().text_color(p.muted).text_size(px(12.)).child(text);
        let b = |key: &str, v: &str, text: String, on: bool| {
            command(
                text_button(item_id(&format!("quick-studio-{key}"), v), text, p, on)
                    .px_2()
                    .h(px(28.))
                    .text_size(px(12.)),
                "studio",
                json!([key, v]),
                !self.plugins.busy,
                cx,
            )
        };
        let status = if live {
            format!(
                "{} · {} {}",
                s.detected.as_deref().unwrap_or(&tr("running")),
                s.cues.len(),
                tr("cues")
            )
        } else if cfg.speech
            && let Some(reason) = s.missing_dependency()
        {
            tr(reason)
        } else if cfg.target != "off" && cfg.endpoint.is_empty() {
            tr("required")
        } else {
            tr("ready")
        };
        let mut panel = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                row()
                    .child(b(
                        if live { "stop" } else { "quickStart" },
                        "",
                        tr(if live { "stop" } else { "start" }),
                        true,
                    ))
                    .child(label(status)),
            )
            .when(!s.notice.is_empty(), |d| {
                d.child(
                    div()
                        .text_size(px(12.))
                        .text_color(p.danger)
                        .child(s.notice.clone()),
                )
            })
            .child(self.studio_menu("mode", true, false, cx));
        if cfg.speech {
            let runtime = if s.runtime() == Asset::Cpu {
                "CPU"
            } else {
                "CUDA"
            };
            let model_ready = s.models.contains(&cfg.weights);
            let status = crate::player::widgets::status_line;
            panel = panel
                .child(status(
                    p,
                    tr("engine"),
                    format!(
                        "{runtime} · {}",
                        tr(if s.runtime_ready() {
                            "ready"
                        } else {
                            "unconfigured"
                        })
                    ),
                    !s.runtime_ready(),
                ))
                .child(crate::player::widgets::status_line(
                    p,
                    tr("weights"),
                    if model_ready {
                        model_label(&cfg.weights)
                    } else {
                        tr("missingWeights")
                    },
                    !model_ready,
                ));
            #[cfg(windows)]
            if !live {
                if let Some(t) = self.plugins.model_transfer.as_ref() {
                    panel = panel.child(crate::player::widgets::download_progress(&t.progress, p));
                    if t.progress.fraction() < 1. {
                        panel = panel.child(b("cancelModel", "", tr("cancel"), false));
                    }
                } else if !s.runtime_ready() {
                    panel = panel.child(
                        row()
                            .child(if s.needs_msvc {
                                b("msvc", "", tr("getVc"), true)
                            } else {
                                b(
                                    "runtime",
                                    "",
                                    tr(if s.runtime() == Asset::Cpu {
                                        "installCpu"
                                    } else {
                                        "installCuda"
                                    }),
                                    true,
                                )
                            })
                            .when(s.runtime() != Asset::Cpu && s.cpu, |r| {
                                r.child(b("device", "cpu", tr("useCpu"), false))
                            }),
                    );
                }
            }
            panel = panel.child(self.studio_menu("source", true, false, cx));
            if !s.models.is_empty() {
                panel = panel.child(self.studio_menu("weights", true, false, cx));
            }
        }
        panel.child(self.studio_menu("target", true, false, cx))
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
        let language_field = |input: &LanguageInput| {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    row()
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(140.))
                                .h(px(36.))
                                .flex()
                                .items_center()
                                .bg(p.strong)
                                .rounded(px(8.))
                                .border_1()
                                .border_color(if input.invalid { p.danger } else { p.line })
                                .px_1()
                                .child(input_field(
                                    &input.field,
                                    Some(
                                        tr(if input.source {
                                            "languageHint"
                                        } else {
                                            "targetHint"
                                        })
                                        .into(),
                                    ),
                                    p,
                                    cx,
                                )),
                        )
                        .child(button("applyLanguage", "", tr("useLanguage"), true, true))
                        .child(button("cancelLanguage", "", tr("cancelEdit"), false, true)),
                )
                .when(input.invalid, |d| {
                    d.child(note(tr(if input.source {
                        "languageHint"
                    } else {
                        "targetHint"
                    })))
                })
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
                    .for_locale(crate::player::locale::resolve_language(&ui.language))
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
            .child(self.studio_menu("mode", false, running, cx));
        if cfg.speech {
            let idle = !running && self.plugins.model_transfer.is_none();
            let gpu = row().child(button(
                "device",
                "cpu",
                "CPU".into(),
                cfg.device == "cpu",
                idle,
            ));
            #[cfg(target_os = "macos")]
            let gpu = gpu.child(button(
                "device",
                "metal",
                "Metal".into(),
                cfg.device == "metal",
                idle,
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
                        idle,
                    ));
                }
            }
            page = page.child(
                section(tr("local"))
                    .child(note(tr("device")))
                    .child(gpu)
                    .when(s.download_failed, |d| {
                        d.child(
                            div()
                                .text_size(px(13.))
                                .text_color(p.danger)
                                .child(tr("downloadFailed")),
                        )
                    })
                    .when_some(self.plugins.model_transfer.as_ref(), |d, t| {
                        let installing = t.progress.fraction() >= 1.;
                        let label = if installing {
                            tr("installing")
                        } else if t.kind == Asset::Cuda {
                            tr("cudaProgress")
                        } else if t.kind == Asset::Cpu {
                            tr("cpuProgress")
                        } else {
                            format!("{} · {}", tr("weights"), model_label(t.name))
                        };
                        d.child(
                            row()
                                .child(div().flex_1().text_size(px(13.)).child(label))
                                .when(!installing, |row| {
                                    row.child(button("cancelModel", "", tr("cancel"), false, true))
                                }),
                        )
                        .child(crate::player::widgets::download_progress(&t.progress, p))
                    })
                    .when(idle, |d| {
                        if s.local_ready() {
                            d.child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(p.accent)
                                    .child(tr("speechReady")),
                            )
                        } else if s.runtime_ready() {
                            d.child(note(tr("chooseModel")))
                        } else if s.needs_msvc {
                            d.child(note(tr("needVc"))).child(row().child(button(
                                "msvc",
                                "",
                                tr("getVc"),
                                true,
                                true,
                            )))
                        } else {
                            d.child(note(tr("runtimeHint"))).child(row().child(button(
                                "runtime",
                                "",
                                tr(if s.runtime() == Asset::Cpu {
                                    "installCpu"
                                } else {
                                    "installCuda"
                                }),
                                true,
                                cfg!(windows),
                            )))
                        }
                    })
                    .when(!s.models.is_empty(), |d| {
                        d.child(self.studio_menu("weights", false, !idle, cx))
                    })
                    .child(
                        row()
                            .child(button("folder", "", tr("folder"), false, true))
                            .child(button("refresh", "", tr("refresh"), false, !running)),
                    )
                    .when(idle, |d| {
                        let available: Vec<_> = super::models::MODELS
                            .iter()
                            .filter(|(name, _, _)| !s.models.iter().any(|m| m == name))
                            .collect();
                        d.when(!available.is_empty(), |d| {
                            d.when(!s.models.is_empty(), |d| {
                                d.child(row().child(button(
                                    "showModels",
                                    "",
                                    tr(if s.show_models {
                                        "hideModels"
                                    } else {
                                        "moreModels"
                                    }),
                                    s.show_models,
                                    true,
                                )))
                            })
                            .when(
                                s.models.is_empty() || s.show_models,
                                |d| {
                                    d.child(note(tr("modelGuide"))).child(row().children(
                                        available.into_iter().map(|(name, size, _)| {
                                            let mb = *size as f64 / 1048576.;
                                            let unit = if mb >= 1024. {
                                                format!("{:.2} GiB", mb / 1024.)
                                            } else {
                                                format!("{mb:.0} MiB")
                                            };
                                            button(
                                                "download",
                                                name,
                                                format!("↓ {} · {unit}", model_label(name)),
                                                false,
                                                true,
                                            )
                                        }),
                                    ))
                                },
                            )
                        })
                    })
                    .child(self.studio_menu("source", false, running, cx))
                    .child(row().child(button(
                        "customLanguage",
                        "source",
                        tr("otherLanguage"),
                        false,
                        !running,
                    )))
                    .when_some(
                        s.language_input.as_ref().filter(|e| e.source),
                        |d, input| d.child(language_field(input)),
                    )
                    .when_some(
                        s.detected.as_ref().filter(|_| cfg.language == "auto"),
                        |d, lang| {
                            d.child(note(format!(
                                "{} · {}",
                                tr("detected"),
                                lang.to_uppercase()
                            )))
                        },
                    ),
            );
        }
        let mut translation = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .bg(p.card)
            .border_1()
            .border_color(p.line)
            .rounded(px(14.))
            .child(self.studio_menu("target", false, running, cx))
            .child(row().child(button(
                "customLanguage",
                "target",
                tr("customTarget"),
                false,
                !running,
            )))
            .when_some(
                s.language_input.as_ref().filter(|e| !e.source),
                |d, input| d.child(language_field(input)),
            );
        if translating {
            translation = translation.child(self.studio_toggle(
                "dual",
                "dual",
                &self.ui.label("preferences.dual"),
                cfg.bilingual,
                cx,
            ));
        }
        if let Some(field) = self
            .plugins
            .registry
            .as_ref()
            .and_then(|r| r.plugin(&s.id))
            .and_then(|m| {
                m.settings
                    .iter()
                    .find(|f| f.binding == openplayer_plugin_sdk::Binding::Presentation)
            })
        {
            let label = field
                .label
                .for_locale(crate::player::locale::resolve_language(&ui.language));
            translation = translation.child(self.studio_toggle(
                "presentation",
                &field.id,
                label,
                cfg.alternate,
                cx,
            ));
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
                            .child(button("save", "", tr("save"), true, true))
                            .child(button("apply", "", tr("apply"), false, true))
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
        let available = s.language_input.is_none() && (!translating || configured && !editing);
        let local_ready = !cfg.speech || s.local_ready();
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
                        ))
                        .child(button(
                            "exportVtt",
                            "",
                            ui.label("plugins.exportVtt").into(),
                            false,
                            !s.cues.is_empty() && !s.private && !self.controller.private_session(),
                        ))
                        .child(button(
                            "history",
                            "",
                            ui.label("plugins.captionHistory").into(),
                            s.history_page.is_some(),
                            !s.cues.is_empty(),
                        )),
                )
                .when_some(s.history_page, |mut page, index| {
                    let pages = s.cues.len().div_ceil(12).max(1);
                    let index = index.min(pages - 1);
                    if pages > 1 {
                        page = page.child(
                            row()
                                .child(button(
                                    "historyPage",
                                    &index.saturating_sub(1).to_string(),
                                    "‹".into(),
                                    false,
                                    index > 0,
                                ))
                                .child(note(format!("{} / {pages}", index + 1)))
                                .child(button(
                                    "historyPage",
                                    &(index + 1).to_string(),
                                    "›".into(),
                                    false,
                                    index + 1 < pages,
                                )),
                        );
                    }
                    for c in s.cues.values().rev().skip(index * 12).take(12) {
                        let (text, translation) = display(c, cfg.alternate);
                        page = page.child(
                            row()
                                .child(button(
                                    "jumpCue",
                                    &c.start_ms.to_string(),
                                    time_srt(c.start_ms)[..8].into(),
                                    false,
                                    ui.loaded,
                                ))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(note(format!("{text} {translation}"))),
                                ),
                        );
                    }
                    page
                })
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
        cx.notify();
    })?;
    delay(cx).await;
    super::super::search_box::probe_search_boxes(window, cx).await?;
    delay(cx).await;
    let typography = "dev.openplayer.subtitle.typography";
    let with_style = std::env::var_os("OPENPLAYER_TEST_TYPOGRAPHY").is_some();
    for (id, var) in [
        (id, "OPENPLAYER_TEST_LOCAL_PACKAGE"),
        (typography, "OPENPLAYER_TEST_TYPOGRAPHY"),
    ] {
        let Some(package) = std::env::var_os(var) else {
            continue;
        };
        window.update(cx, |v, _, cx| {
            v.preview_plugin_files(vec![package.into()], cx)
        })?;
        for action in ["preview", "import"] {
            let t = Instant::now();
            while window.update(cx, |v, _, _| v.plugins.busy || v.checking_packages())? {
                delay(cx).await;
                ensure!(t.elapsed() < Duration::from_secs(10), "Package timeout");
            }
            window.update(cx, |v, _, cx| -> Result<()> {
                let reg = v.plugins.registry.as_ref().context("Registry")?;
                ensure!(
                    v.is_plugin_enabled(reg, id) == (action == "import"),
                    "Unexpected local plugin state after {action}"
                );
                if action == "preview" {
                    ensure!(reg.plugin(id).is_none(), "Preview installed a plugin");
                    v.install_reviewed_packages(cx);
                } else {
                    ensure!(
                        reg.plugin(id).is_some(),
                        "Package failed {:?}",
                        v.plugins.message
                    );
                    v.close_package_review(cx);
                }
                Ok(())
            })??;
        }
        eprintln!("CADENCE studio local_package={id} enabled_on_install=true");
    }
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
                            && (!install || v.is_plugin_enabled(r, example))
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
        if std::env::var_os("OPENPLAYER_TEST_LOCAL_PACKAGE").is_none() {
            v.send("togglePlugin", json!(id), cx);
        }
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
        v.send("studio", json!(["source", "ja"]), cx);
        let pref = format!("service:{id}");
        let saved: Options = serde_json::from_str(&v.controller.plugin_preference(&pref).unwrap())?;
        ensure!(
            saved.language == "ja" && saved.saved_key && !saved.endpoint.contains("other.invalid"),
            "Temporary connection overwrote saved preferences"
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
        Ok(())
    })??;
    delay(cx).await;
    for (key, value) in [("target", "Português (Brasil)"), ("source", "fr")] {
        window.update(cx, |v, _, cx| {
            v.send("studio", json!(["customLanguage", key]), cx)
        })?;
        delay(cx).await;
        window.update(cx, |v, w, cx| -> Result<()> {
            use gpui::EntityInputHandler;
            let input = &v.plugins.studio.language_input.as_ref().unwrap().field;
            input.update(cx, |i, cx| {
                i.focus(w, cx);
                i.replace_text_in_range(None, value, w, cx);
            });
            v.send("studio", json!(["applyLanguage", ""]), cx);
            let cfg = &v.plugins.studio.config;
            ensure!(
                if key == "target" {
                    cfg.target == value
                } else {
                    cfg.language == value
                },
                "Custom language not applied"
            );
            Ok(())
        })??;
    }
    let gpu = std::env::var("OPENPLAYER_TEST_SPEECH_GPU").ok();
    let install = std::env::var_os("OPENPLAYER_TEST_INSTALL_SPEECH").is_some();
    window.update(cx, |v, _, cx| -> Result<()> {
        v.plugins.studio.revoke();
        v.open_service(id, cx);
        let restored = &v.plugins.studio.config;
        ensure!(
            restored.source_chosen
                && restored.target == "Português (Brasil)"
                && restored.language == "fr",
            "User preferences were lost"
        );
        eprintln!("CADENCE studio custom_languages=true restored=true");
        v.send("studio", json!(["target", "off"]), cx);
        v.send("studio", json!(["source", "auto"]), cx);
        if let Some(gpu) = &gpu {
            let index = gpu.parse::<u32>()?;
            let cards = v
                .plugins
                .compute_adapters
                .as_ref()
                .and_then(|r| r.as_ref().ok())
                .context("No CUDA adapters")?;
            let card = cards
                .iter()
                .find(|c| c.cuda_ordinal as u32 == index)
                .context("CUDA adapter not found")?;
            let uuid = hex::encode(card.id.0);
            v.send("studio", json!(["device", uuid]), cx);
            if !install {
                let model = "ggml-large-v3-turbo-q5_0.bin";
                ensure!(
                    v.plugins.studio.cuda && v.plugins.studio.models.iter().any(|m| m == model),
                    "CUDA runtime or Turbo model missing"
                );
                v.send("studio", json!(["weights", model]), cx);
            }
        }
        Ok(())
    })??;
    if install {
        window.update(cx, |v, _, cx| -> Result<()> {
            let s = &v.plugins.studio;
            ensure!(
                !s.cpu && !s.cuda && s.models.is_empty() && v.plugins.model_transfer.is_none(),
                "Expected no downloads on selection"
            );
            v.send("studio", json!(["runtime", ""]), cx);
            ensure!(v.plugins.model_transfer.is_some(), "Download did not start");
            v.send("studio", json!(["cancelModel", ""]), cx);
            ensure!(v.plugins.model_transfer.is_none(), "Unable to cancel");
            Ok(())
        })??;
        for (action, name) in [("runtime", ""), ("download", TINY)] {
            window.update(cx, |v, _, cx| -> Result<()> {
                v.send("studio", json!([action, name]), cx);
                ensure!(
                    v.plugins.model_transfer.is_some(),
                    "Missing transfer for {action}"
                );
                Ok(())
            })??;
            let start = Instant::now();
            let mut logged = false;
            loop {
                delay(cx).await;
                if window.update(cx, |v, _, _| -> Result<bool> {
                    if let Some(t) = &v.plugins.model_transfer {
                        if !logged && t.progress.fraction() > 0. && t.progress.fraction() < 1. {
                            eprintln!("CADENCE studio {}", t.progress.details());
                            logged = true;
                        }
                        return Ok(false);
                    }
                    let s = &v.plugins.studio;
                    ensure!(
                        !s.download_failed
                            && s.cpu == gpu.is_none()
                            && s.cuda == gpu.is_some()
                            && s.runtime_ready(),
                        "Wrong runtime after {action}"
                    );
                    if action == "runtime" {
                        ensure!(
                            s.models.is_empty() && !s.local_ready(),
                            "Unexpected bundled model"
                        );
                    } else {
                        ensure!(
                            s.models == [TINY] && s.config.weights == TINY && s.local_ready(),
                            "Selected model missing"
                        );
                    }
                    eprintln!(
                        "CADENCE studio installed={action} cpu={} cuda={} models={}",
                        s.cpu,
                        s.cuda,
                        s.models.len()
                    );
                    Ok(true)
                })?? {
                    break;
                }
                ensure!(
                    start.elapsed() < Duration::from_secs(900),
                    "Download timeout"
                );
            }
        }
    }
    let mock = std::net::TcpListener::bind("127.0.0.1:0")?;
    let endpoint = format!("http://{}", mock.local_addr()?);
    std::thread::spawn(move || -> Result<()> {
        use std::io::{BufRead, BufReader, Read};
        let (mut stream, _) = mock.accept()?;
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        let mut reader = BufReader::new(&mut stream);
        let mut len = 0;
        for line in reader.by_ref().lines() {
            let line = line?;
            if line.is_empty() {
                break;
            }
            if let Some(n) = line.to_lowercase().strip_prefix("content-length: ") {
                len = n.parse()?;
            }
        }
        ensure!(len > 0 && len < 16384, "Invalid text body");
        let mut data = vec![0; len];
        reader.read_exact(&mut data)?;
        let data = String::from_utf8(data)?.to_lowercase();
        ensure!(
            data.contains("moon") || data.contains("mountain"),
            "Expected speech text"
        );
        ensure!(
            data.contains("\"stream\":true"),
            "Missing streaming request"
        );
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nConnection: close\r\n\r\n"
        )?;
        for fragment in ["月", "亮"] {
            std::thread::sleep(Duration::from_millis(450));
            write!(
                stream,
                "data: {}\r\n\r\n",
                json!({"type":"response.output_text.delta","delta":fragment})
            )?;
            stream.flush()?;
        }
        write!(stream, "data: [DONE]\r\n\r\n")?;
        Ok(())
    });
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
            if speech {
                v.send("closeSettings", Value::Null, cx);
                v.open_playback_control_popup(Some(id), false, cx);
                ensure!(v.has_playback_control_popup(), "Quick controls missing");
                let s = &mut v.plugins.studio;
                s.editor = None;
                s.config.endpoint = endpoint.clone();
                s.config.model = "test".into();
                s.config.saved_key = false;
                s.secret = None;
                v.send("studio", json!(["target", "Simplified Chinese"]), cx);
                v.send("studio", json!(["quickStart", ""]), cx);
            } else {
                v.send("studio", json!(["start", ""]), cx);
            }
            ensure!(
                v.plugins.studio.live.is_some(),
                "Start failed {}",
                v.plugins.studio.notice
            );
            Ok(())
        })??;
        let start = Instant::now();
        let mut original = false;
        let mut partial = false;
        let mut moved = false;
        loop {
            delay(cx).await;
            if window.update(cx, |v, _, cx| -> Result<bool> {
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
                    if speech && c.start_ms > 0 && !moved && s.active.is_none() {
                        ensure!(
                            !s.live.as_ref().unwrap().caption.visible(),
                            "Caption displayed before its cue"
                        );
                        moved = true;
                        v.playback(Cmd::SeekTo((c.start_ms + 120) as f64 / 1000.), cx);
                        return Ok(false);
                    }
                    if moved && s.active.is_none() && start.elapsed() < Duration::from_secs(2) {
                        return Ok(false);
                    }
                    if speech && (c.translation.is_empty() || c.translation == "月") {
                        if c.translation.is_empty() {
                            original = true;
                        } else if !partial {
                            partial = true;
                            eprintln!(
                                "CADENCE studio partial_translation=true elapsed={:?}",
                                start.elapsed()
                            );
                        }
                        ensure!(s.notice.is_empty(), "{}", s.notice);
                        ensure!(
                            s.live.as_ref().is_some_and(|l| l.caption.visible()),
                            "Speech blocked on translation"
                        );
                        ensure!(
                            start.elapsed() < Duration::from_secs(45),
                            "Translation timed out"
                        );
                        return Ok(false);
                    }
                    if speech {
                        ensure!(
                            original && partial && c.translation == "月亮",
                            "Expected original, partial and final translation"
                        );
                        eprintln!("CADENCE studio quick=true loopback_translation=true");
                    }
                    if speech && let Some(gpu) = &gpu {
                        ensure!(
                            s.detected.as_deref() == Some("en"),
                            "Missing Whisper detection"
                        );
                        eprintln!(
                            "CADENCE studio cuda={gpu} model={} language=en",
                            s.config.weights
                        );
                    }
                    ensure!(
                        s.live.as_ref().is_some_and(|l| l.caption.visible()),
                        "Overlay missing"
                    );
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
        if speech && std::env::var_os("OPENPLAYER_TEST_SUBTITLE_LAYER").is_some() {
            // Switch an already visible live translation to the enhanced path while paused.
            window.update(cx, |v, _, cx| {
                for provider in ["dev.openplayer.dlssnr", "dev.openplayer.xefg"] {
                    v.toggle_plugin(provider, cx);
                }
            })?;
            for (provider, action) in [
                ("dev.openplayer.xefg", "open-frame-generation"),
                ("dev.openplayer.dlssnr", "open-neural-rendering"),
            ] {
                window.update(cx, |v, _, cx| {
                    v.send("runPluginAction", json!([provider, action]), cx)
                })?;
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
            }
            window.update(cx, |v, _, cx| {
                v.send("closeSettings", Value::Null, cx);
                v.send("setNeuralRendering", json!(true), cx);
                v.send(
                    "setFrameGeneration",
                    json!(openplayer_plugin_sdk::FrameGenerationFactor::X2),
                    cx,
                );
            })?;
            let timer = Instant::now();
            loop {
                delay(cx).await;
                if window.update(cx, |v, _, _| -> Result<bool> {
                    let Some(renderer) = &v.renderer else {
                        return Ok(false);
                    };
                    if !matches!(renderer.bench_effect_counts(), Some((true, true, _, _)))
                        || v.subtitle_output().is_none()
                    {
                        return Ok(false);
                    }
                    let (source, ink) = renderer.subtitle_pixels()?;
                    ensure!(source == 0, "Live captions in video input: {source}");
                    Ok(ink > 0)
                })?? {
                    break;
                }
                ensure!(
                    timer.elapsed() < Duration::from_secs(15),
                    "Live subtitle layer missing"
                );
            }
            eprintln!("CADENCE studio live_overlay=true clean_source=true nr=true fg=true");
            window.update(cx, |v, _, cx| {
                v.send("setFrameGeneration", Value::Null, cx);
                v.send("setNeuralRendering", json!(false), cx);
            })?;
            delay(cx).await;
        }
        if speech {
            let (serial, first) = window.update(cx, |v, _, _| -> Result<_> {
                let first = *v
                    .plugins
                    .studio
                    .cues
                    .keys()
                    .next()
                    .context("Missing first cue")?;
                v.controller.set_subtitle_style(
                    openplayer_plugin_sdk::SubtitleStyleSetting::TextColor {
                        value: "#F18327".into(),
                    },
                )?;
                use openplayer_plugin_sdk::SubtitleStyleSetting as Setting;
                for change in [
                    Setting::Background { value: true },
                    Setting::LineSpacing { value: 4.5 },
                    Setting::LetterSpacing { value: 0.1 },
                ] {
                    v.controller.set_subtitle_style(change)?;
                }
                Ok((v.plugins.studio.serial, first))
            })??;
            delay(cx).await;
            delay(cx).await;
            window.update(cx, |v, _, cx| -> Result<()> {
                ensure!(
                    v.plugins
                        .studio
                        .live
                        .as_ref()
                        .is_some_and(|l| l.caption.has_color("2783F1")),
                    "Style not applied to live caption"
                );
                v.controller.reset_subtitle_style()?;
                v.send("loop", json!("one"), cx);
                v.playback(Cmd::SeekTo(v.ui.duration - 0.7), cx);
                if !v.ui.playing {
                    v.playback(Cmd::TogglePlayback, cx);
                }
                Ok(())
            })??;
            let timer = Instant::now();
            let mut at_end = false;
            loop {
                delay(cx).await;
                if window.update(cx, |v, _, cx| -> Result<bool> {
                    let studio = &v.plugins.studio;
                    ensure!(
                        studio.serial == serial && studio.live.is_some(),
                        "Loop lost service"
                    );
                    if v.ui.position > v.ui.duration - 1.5 {
                        at_end = true;
                    }
                    if at_end && v.ui.position < 3. && studio.active == Some(first) {
                        ensure!(
                            studio.cues[&first].translation == "月亮",
                            "Lost cached translation"
                        );
                        v.playback(Cmd::TogglePlayback, cx);
                        v.send("loop", json!("off"), cx);
                        return Ok(true);
                    }
                    Ok(false)
                })?? {
                    break;
                }
                ensure!(timer.elapsed() < Duration::from_secs(9), "Loop timed out");
            }
            eprintln!("CADENCE studio shared_style=true loop=true cached=true");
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
                        .is_some_and(|l| l.hidden.is_some() && l.caption.is_multiline()),
                    "Bilingual track did not use one caption block"
                );
                eprintln!("CADENCE studio playback=true bilingual=true");
                Ok(())
            })??;
        }
        window.update(cx, |v, _, cx| {
            v.send("studio", json!(["presentation", "true"]), cx);
            v.playback(Cmd::SeekTo(1.), cx);
        })?;
        delay(cx).await;
        window.update(cx, |v, _, cx| -> Result<()> {
            ensure!(
                v.plugins.studio.config.alternate && v.plugins.studio.live.is_some(),
                "Presentation toggle interrupted playback"
            );
            if with_style {
                ensure!(
                    v.plugins
                        .studio
                        .cues
                        .values()
                        .any(|c| c.presentation.is_some()),
                    "Plugin did not send alternate text"
                );
                eprintln!("CADENCE studio presentation=true");
            }
            v.send("studio", json!(["presentation", "false"]), cx);
            v.send("studio", json!(["stop", ""]), cx);
            ensure!(
                v.plugins.studio.live.is_none() && v.plugins.studio.active.is_none(),
                "Stop failed"
            );
            Ok(())
        })??;
    }
    window.update(cx, |v, w, cx| -> Result<()> {
        if with_style {
            v.show_track_plugin(typography, super::ActionOrigin::Tracks, cx);
            for (key, value) in [
                ("background", "true"),
                ("letterSpacing", "0.3"),
                ("lineSpacing", "-2.3"),
                ("backgroundColor", "#BAD123"),
                ("backgroundRadius", "11.3"),
            ] {
                v.commit_form(typography, key, value, w, cx);
            }
            let style = v.controller.subtitle_style();
            ensure!(
                style.background
                    && style.letter_spacing == 0.3
                    && style.line_spacing == -2.3
                    && style.background_color == "#BAD123"
                    && style.background_radius == 11.3,
                "settings not applied"
            );
            v.toggle_system_fonts(typography, "font", w, cx);
            eprintln!("CADENCE typography manifest=true decimal=true color=true");
        } else {
            v.controller.set_subtitle_style(
                openplayer_plugin_sdk::SubtitleStyleSetting::Background { value: true },
            )?;
        }
        ensure!(
            !cx.text_system().all_font_names().is_empty(),
            "Empty font list"
        );
        v.sync_text_track();
        Ok(())
    })??;
    delay(cx).await;
    delay(cx).await;
    if with_style {
        super::forms::probe_picker(window, cx).await?;
    }
    window.update(cx, |v, _, cx| -> Result<()> {
        let (mpv, _) = v.controller.plugin_media().context("No fixture")?;
        let text = mpv.get_property::<String>("sub-text").unwrap_or_default();
        if !text.is_empty() {
            ensure!(
                !mpv.get_property::<bool>("sub-visibility")?,
                "Native text not replaced"
            );
            eprintln!("CADENCE studio native_background=true");
        }
        v.close_track_plugin(cx);
        v.controller.reset_subtitle_style()?;
        v.sync_text_track();
        ensure!(
            mpv.get_property::<bool>("sub-visibility")?,
            "Native text not restored"
        );
        eprintln!("CADENCE studio fonts=true restored=true");
        Ok(())
    })??;
    window.update(cx, |v, _, cx| -> Result<()> {
        v.send("togglePlugin", json!(id), cx);
        ensure!(v.plugins.studio.secret.is_none(), "secret survived disable");
        Ok(())
    })??;
    if install {
        let root = window.update(cx, |v, _, cx| {
            let root = v.controller.plugin_directory().with_file_name("speech");
            v.send("center", json!(["remove", id]), cx);
            v.send("center", json!(["purge", id]), cx);
            root
        })?;
        let now = Instant::now();
        while window.update(cx, |v, _, _| v.plugins.busy)? {
            delay(cx).await;
            ensure!(now.elapsed() < Duration::from_secs(45), "Cleanup timed out");
        }
        ensure!(
            window.update(cx, |v, _, _| v
                .plugins
                .registry
                .as_ref()
                .is_some_and(|r| r.plugin(id).is_none()))?,
            "Uninstall failed"
        );
        ensure!(
            std::fs::read_dir(root)?.next().is_none(),
            "Speech assets left behind"
        );
        eprintln!("CADENCE studio purge=true");
    }
    super::super::quick_open::probe_search(window, cx).await?;
    eprintln!("CADENCE end studio");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[cfg(windows)]
    fn model_and_device_require_independent_downloads() {
        let mut s = Studio::default();
        assert!(!s.local_ready());
        assert_eq!(s.missing_dependency(), Some("missingCpu"));
        s.models.push(TINY.into());
        assert!(!s.local_ready());
        s.cpu = true;
        assert!(s.local_ready());
        s.config.device = "first-gpu".into();
        assert!(!s.local_ready());
        assert_eq!(s.missing_dependency(), Some("missingCuda"));
        s.cuda = true;
        s.cpu = false;
        assert!(s.local_ready());
        s.config.device = "second-gpu".into();
        assert!(s.local_ready());
        s.config.weights = "ggml-large-v3.bin".into();
        assert!(!s.local_ready());
        assert!(s.runtime_ready());
        assert_eq!(s.missing_dependency(), Some("missingWeights"));
    }

    #[cfg(unix)]
    #[test]
    fn embedded_recognizer_needs_only_model_weights() {
        let mut studio = Studio {
            cpu: true,
            ..Default::default()
        };
        assert_eq!(studio.missing_dependency(), Some("missingWeights"));
        studio.models.push(TINY.into());
        assert!(studio.local_ready());
        studio.config.device = "metal".into();
        assert!(studio.local_ready());
    }

    #[test]
    fn partial_speech_models_do_not_shadow_installed_weights() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join(TINY);
        let file = std::fs::File::create(&path)?;
        file.set_len(126_976)?;
        assert!(!usable_weights(&path, TINY));
        file.set_len(super::super::models::MODELS[0].1 - 1)?;
        assert!(!usable_weights(&path, TINY));
        file.set_len(super::super::models::MODELS[0].1)?;
        assert!(usable_weights(&path, TINY));
        Ok(())
    }

    #[test]
    fn runtime_lookup_preserves_existing_manual_installs() -> Result<()> {
        let root = tempfile::tempdir()?;
        for device in ["cpu", "cuda"] {
            let manual = root.path().join(device);
            let managed = root.path().join(format!("{device}-b5907"));
            std::fs::create_dir(&manual)?;
            std::fs::create_dir(&managed)?;
            std::fs::write(manual.join("whisper-cli.exe"), b"manual")?;
            assert_eq!(runtime_dir(root.path(), device), manual);
            std::fs::write(managed.join("whisper-cli.exe"), b"managed")?;
            assert_eq!(runtime_dir(root.path(), device), managed);
            assert_eq!(std::fs::read(manual.join("whisper-cli.exe"))?, b"manual");
        }
        Ok(())
    }

    #[test]
    fn language_codes_and_translation_targets() {
        assert_eq!(LANGUAGES.split_whitespace().count(), 100);
        for code in ["fr", "yue", "haw", "es"] {
            assert!(valid_language(code));
        }
        for name in [
            "Português (Brasil)",
            "法语",
            "zh-Hant",
            "Українська",
            "हिन्दी",
        ] {
            assert!(valid_target(name));
        }
        for name in ["", "off", "ES\nFrench", "---"] {
            assert!(!valid_target(name));
        }
        assert!(!valid_language("bogus"));
    }
    #[test]
    fn old_preferences_survive_upgrade() {
        let opts:Options=serde_json::from_str(r#"{"spacePunctuation":true,"customModel":"test","savedKey":true,"language":"ko","bilingual":false}"#).unwrap();
        assert!(opts.alternate && opts.saved_key && !opts.bilingual);
        assert_eq!(opts.model, "test");
        assert_eq!(opts.language, "ko");
        assert_eq!(serde_json::to_value(opts).unwrap()["alternate"], true);
    }

    #[test]
    fn alternate_export_keeps_original_cues() {
        let cues = BTreeMap::from([(
            10,
            Cue {
                start_ms: 10,
                end_ms: 100,
                text: "Raw!".into(),
                translation: "源。".into(),
                presentation: Some(openplayer_plugin_sdk::service::Presentation {
                    text: "Edited".into(),
                    translation: "译".into(),
                }),
            },
        )]);
        let mut buf = vec![];
        write_captions(&mut buf, &cues, true, true, false).unwrap();
        assert!(String::from_utf8(buf).unwrap().ends_with("Edited\n译\n\n"));
        assert_eq!(display(&cues[&10], false), ("Raw!", "源。"));
    }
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
                ..Default::default()
            },
        );
        for (dual, caption) in [(true, "Moon\n月亮"), (false, "月亮")] {
            let mut bytes = vec![];
            write_captions(&mut bytes, &cues, dual, false, false).unwrap();
            assert_eq!(
                String::from_utf8(bytes).unwrap(),
                format!("1\n00:00:00,001 --> 00:00:01,100\n{caption}\n\n")
            );
        }
    }
    #[test]
    fn tool_export_requires_the_current_service_and_a_non_private_transcript() {
        let mut studio = Studio {
            id: "example.study".into(),
            ..Default::default()
        };
        assert!(studio.subtitle_export("example.study").is_ok());
        assert!(studio.subtitle_export("example.other").is_err());
        studio.private = true;
        assert!(studio.subtitle_export("example.study").is_err());
    }

    #[test]
    fn webvtt_headers_optional_ids_and_cue_settings() {
        let cues = parse_srt(
            "WEBVTT\n\n00:00:01.500 --> 00:00:02.000 line:90%\nA & B\n",
            0.,
        );
        assert_eq!(cues.len(), 1);
        let mut out = Vec::new();
        write_captions(
            &mut out,
            &BTreeMap::from([(1500, cues[0].clone())]),
            false,
            false,
            true,
        )
        .unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "WEBVTT\n\n1\n00:00:01.500 --> 00:00:02.000\nA &amp; B\n\n"
        );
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
