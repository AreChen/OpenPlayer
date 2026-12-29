//! Service captions share the host's subtitle style. Only the host constructs
//! ASS tags. Untrusted text is always a literal, never an ASS event or command.
use crate::player::subtitle_style::SubtitleStyle;
use libmpv2::{Format, events::Event};
use openplayer_backend_mpv::Mpv;
use openplayer_plugin_sdk::service::Cue;
use std::{
    collections::BTreeMap,
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, Ordering},
    },
};

const LAYER: &str = "2303";

// Polling mpv_wait_event(0) still crosses the decoder's event machinery.
// Observe on a dedicated client and drain only when mpv signals more work.
struct Events {
    client: Mpv,
    pending: Arc<AtomicBool>,
}

impl Events {
    fn new(mut client: Mpv) -> Self {
        let pending = Arc::new(AtomicBool::new(true));
        let signal = pending.clone();
        client.set_wakeup_callback(move || signal.store(true, Ordering::Release));
        Self { client, pending }
    }

    fn drain(&self, mut handle: impl FnMut(libmpv2::Result<Event<'_>>)) {
        if !self.pending.swap(false, Ordering::Acquire) {
            return;
        }
        for _ in 0..32 {
            let Some(event) = self.client.wait_event(0.) else {
                return;
            };
            handle(event);
        }
        // mpv can coalesce wakeups until the client drains the queue.
        self.pending.store(true, Ordering::Release);
    }
}

impl Drop for Events {
    fn drop(&mut self) {
        // Detach the callback before libmpv2 drops its captured state.
        #[cfg(any(windows, target_os = "macos"))]
        if self.client.isolated() {
            // Remote::drop detaches the server callback and releases our event.
            return;
        }
        self.client.set_wakeup_callback(|| {});
    }
}

// Observe only while a custom layout or an enhanced video surface is active.
// A separate client keeps subtitle events out of the controller's playback
// queue. Reading it is nonblocking, including on paints during a paused seek.
#[derive(Default)]
struct Input {
    source: Weak<Mpv>,
    generation: u64,
    events: Option<Events>,
    sid: i64,
    dirty: bool,
}

impl Input {
    fn subscribe(mpv: &Mpv) -> libmpv2::Result<Events> {
        let client = mpv.create_client(None)?;
        for (name, format) in [
            ("sid", Format::Int64),
            ("current-tracks/sub/codec", Format::String),
            ("sub-text", Format::String),
            ("sub-visibility", Format::Flag),
            ("seeking", Format::Flag),
            ("osd-width", Format::Int64),
            ("osd-height", Format::Int64),
        ] {
            client.observe_property(name, format, 1)?;
        }
        Ok(Events::new(client))
    }

    fn refresh(&mut self, mpv: &Arc<Mpv>, generation: u64) -> bool {
        let mut selection = false;
        let mut reset = false;
        if self.generation != generation || self.source.as_ptr() != Arc::as_ptr(mpv) {
            self.source = Arc::downgrade(mpv);
            self.generation = generation;
            self.events = Self::subscribe(mpv).ok();
            selection = true;
            reset = true;
        }
        if let Some(client) = &self.events {
            // Read the latest complete cue once after coalescing changes. Bound
            // the drain if another mpv client is sending messages continuously.
            client.drain(|event| match event {
                Ok(Event::PropertyChange { name: "sid", .. }) | Err(_) => selection = true,
                Ok(
                    Event::PropertyChange {
                        name: "current-tracks/sub/codec",
                        ..
                    }
                    | Event::StartFile
                    | Event::FileLoaded
                    | Event::QueueOverflow,
                ) => {
                    reset = true;
                    selection = true;
                }
                Ok(
                    Event::PropertyChange { .. }
                    | Event::Seek
                    | Event::PlaybackRestart
                    | Event::VideoReconfig,
                ) => self.dirty = true,
                _ => {}
            });
        } else {
            // Older runtimes may not support every observation.
            selection = true;
        }
        if selection {
            self.sid = mpv.get_property::<i64>("sid").unwrap_or(0);
            self.dirty = true;
        }
        reset
    }
}

#[derive(Default)]
pub(super) struct Caption {
    mpv: Weak<Mpv>,
    data: String,
    layout: Option<SubtitleStyle>,
    width: u32,
    live: Option<LiveInput>,
}

// Live captions are polled every 40 ms. A separate observer lets an unchanged
// cue skip both synchronous OSD reads and ASS formatting, even while paused.
// Track captions already have their own dirty flag and never need this client.
struct LiveInput {
    events: Events,
    original: String,
    translation: String,
    margin: f64,
}

impl LiveInput {
    fn new(mpv: &Mpv) -> libmpv2::Result<Self> {
        let events = mpv.create_client(None)?;
        for name in ["osd-width", "osd-height"] {
            events.observe_property(name, Format::Int64, 1)?;
        }
        Ok(Self {
            events: Events::new(events),
            original: String::new(),
            translation: String::new(),
            margin: 0.,
        })
    }

    fn viewport_changed(&self) -> bool {
        let mut changed = false;
        self.events.drain(|event| {
            changed |= matches!(
                event,
                Ok(Event::PropertyChange { .. } | Event::VideoReconfig | Event::QueueOverflow)
                    | Err(_)
            );
        });
        changed
    }
}

pub(super) fn current(cues: &BTreeMap<u64, Cue>, position: f64, delay: f64) -> Option<u64> {
    let time = (position - delay) * 1000.;
    if !time.is_finite() || time < 0. {
        return None;
    }
    let pos = time.floor() as u64;
    cues.range(..=pos)
        .next_back()
        .filter(|(_, c)| pos >= c.start_ms && pos < c.end_ms)
        .map(|(t, _)| *t)
}

fn literal(s: &str) -> String {
    s.replace('\\', "\\\u{2060}")
        .replace('{', "\\{")
        .replace(['\r', '\0'], "")
        .replace('\n', "\\N")
}

fn event(
    style: &SubtitleStyle,
    width: u32,
    margin: f64,
    original: &str,
    translation: &str,
) -> String {
    let color = &style.text_color;
    let bgr = format!("{}{}{}", &color[5..7], &color[3..5], &color[1..3]);
    let font = style.font.replace(['{', '}', '\\'], "");
    let size = style.font_size * style.scale;
    let text = match (original.is_empty(), translation.is_empty()) {
        (false, false) => format!("{}\\N{}", literal(original), literal(translation)),
        (true, _) => literal(translation),
        _ => literal(original),
    };
    let gaps = text.matches(r"\N").count() as f64;
    let block = (size * 1.25 + gaps * (size * 1.25 + style.line_spacing * style.scale).max(1.))
        .min(720. - margin);
    let y = block + (720. - margin - block) * style.position / 100.;
    format!(
        r"{{\an2\pos({},{y:.1})\fn{font}\fs{size:.2}\fsp{:.2}\bord{:.2}\shad{:.2}\c&H{bgr}&\3c&H000000&\4c&H000000&}}{text}",
        width / 2,
        style.letter_spacing * style.scale,
        style.outline * style.scale,
        style.shadow * style.scale
    )
}

mod layout;
use layout::decorate;
impl Caption {
    #[cfg(all(test, windows))]
    pub(super) fn has_color(&self, hex: &str) -> bool {
        self.data.contains(hex)
    }
    #[cfg(all(test, windows))]
    pub(super) fn is_multiline(&self) -> bool {
        self.data.contains(r"\N")
    }
    pub(super) fn visible(&self) -> bool {
        !self.data.is_empty()
    }
    pub(super) fn clear(&mut self) {
        if self.visible()
            && let Some(mpv) = self.mpv.upgrade()
        {
            let _ = mpv.command("osd-overlay", &[LAYER, "none", ""]);
        }
        self.data.clear();
        self.layout = None;
        self.live = None;
    }
    pub(super) fn show_live(
        &mut self,
        mpv: &Arc<Mpv>,
        style: &SubtitleStyle,
        margin: f64,
        original: &str,
        translation: &str,
    ) {
        if original.is_empty() && translation.is_empty() {
            self.clear();
            return;
        }
        if self.mpv.as_ptr() != Arc::as_ptr(mpv) {
            self.clear();
        }
        if self.live.is_none() {
            self.live = LiveInput::new(mpv).ok();
        }
        if let Some(input) = &mut self.live {
            if !input.viewport_changed()
                && self.layout.as_ref() == Some(style)
                && input.margin == margin
                && input.original == original
                && input.translation == translation
            {
                return;
            }
            original.clone_into(&mut input.original);
            translation.clone_into(&mut input.translation);
            input.margin = margin;
        }
        self.show(mpv, style, margin, original, translation);
    }
    pub(super) fn show(
        &mut self,
        mpv: &Arc<Mpv>,
        style: &SubtitleStyle,
        margin: f64,
        original: &str,
        translation: &str,
    ) {
        if !self.mpv.ptr_eq(&Arc::downgrade(mpv)) && self.visible() {
            self.clear();
        }
        if original.is_empty() && translation.is_empty() {
            self.clear();
            return;
        }
        let width = mpv.get_property::<i64>("osd-width").unwrap_or(1280);
        let height = mpv.get_property::<i64>("osd-height").unwrap_or(720);
        let width = if height > 0 && width > 0 {
            (width * 720 / height) as u32
        } else {
            1280
        };
        let text = event(style, width, margin, original, translation);
        if width == self.width
            && text == self.data
            && self.layout.as_ref() == Some(style)
            && self.mpv.ptr_eq(&Arc::downgrade(mpv))
        {
            return;
        }
        let decorated = if style.needs_overlay() {
            let decorated = decorate(mpv, style, width, &text);
            // Do not retain a second, invisible copy of the last caption in mpv.
            let _ = mpv.command("osd-overlay", &[layout::MEASURE_LAYER, "none", ""]);
            decorated
        } else {
            None
        };
        if mpv
            .command(
                "osd-overlay",
                &[
                    LAYER,
                    "ass-events",
                    decorated.as_deref().unwrap_or(&text),
                    &width.to_string(),
                    "720",
                ],
            )
            .is_ok()
        {
            self.mpv = Arc::downgrade(mpv);
            self.width = width;
            self.data = text;
            self.layout = Some(style.clone());
        } else {
            self.clear();
        }
    }
}
// Use the compositor for custom layouts and to isolate text from video effects.
// Always leave authored ASS events in libass, including positioned signs and drawings.
#[derive(Default)]
pub(super) struct Track {
    input: Input,
    caption: Caption,
    hidden: Weak<Mpv>,
    selected: Option<(Weak<Mpv>, i64)>,
    authored_ass: bool,
    supported: bool,
    output: Weak<Mpv>,
    margin: f64,
    #[cfg(test)]
    refreshes: usize,
}
impl Track {
    pub(super) fn clear(&mut self) {
        self.input = Input::default();
        self.release();
    }
    pub(super) fn release(&mut self) {
        self.caption.clear();
        if let Some(mpv) = std::mem::take(&mut self.hidden).upgrade() {
            let _ = mpv.set_property("sub-visibility", true);
        }
        self.selected = None;
        self.authored_ass = false;
        self.supported = false;
        self.output = Weak::new();
    }
    pub(super) fn refresh(&mut self, mpv: &Arc<Mpv>, generation: u64) -> i64 {
        if self.input.refresh(mpv, generation) {
            self.selected = None;
        }
        self.input.sid
    }
    pub(super) fn authored_ass(&mut self, mpv: &Arc<Mpv>, sid: i64) -> bool {
        let session = Arc::downgrade(mpv);
        if self
            .selected
            .as_ref()
            .is_none_or(|(source, id)| !source.ptr_eq(&session) || *id != sid)
        {
            self.release();
            let codec = mpv
                .get_property::<String>("current-tracks/sub/codec")
                .unwrap_or_default();
            if codec.is_empty() {
                return false;
            }
            self.selected = Some((session, sid));
            self.authored_ass = matches!(codec.as_str(), "ass" | "ssa");
            self.supported = matches!(
                codec.as_str(),
                "subrip"
                    | "srt"
                    | "webvtt"
                    | "text"
                    | "mov_text"
                    | "microdvd"
                    | "sami"
                    | "subviewer"
                    | "subviewer1"
                    | "mpl2"
                    | "jacosub"
                    | "realtext"
                    | "vplayer"
                    | "pjs"
                    | "stl"
                    | "ttml"
            );
        }
        self.authored_ass
    }

    pub(super) fn sync(
        &mut self,
        mpv: &Arc<Mpv>,
        output: Option<&Arc<Mpv>>,
        style: &SubtitleStyle,
        margin: f64,
    ) {
        let target = output.unwrap_or(mpv);
        if !std::mem::take(&mut self.input.dirty)
            && self.output.as_ptr() == Arc::as_ptr(target)
            && self.margin == margin
            && self
                .caption
                .layout
                .as_ref()
                .is_none_or(|last| last == style)
        {
            return;
        }
        #[cfg(test)]
        {
            self.refreshes += 1;
        }
        if self.input.sid <= 0 {
            self.release();
        } else {
            self.authored_ass(mpv, self.input.sid);
        }
        self.output = Arc::downgrade(target);
        self.margin = margin;
        if !self.supported {
            return;
        }
        let text = mpv.get_property::<String>("sub-text").unwrap_or_default();
        let blank = text.trim().is_empty() || mpv.get_property::<bool>("seeking").unwrap_or(false);
        if blank {
            self.caption.clear();
        }
        // Suppress native drawing even in cue gaps, before the first enhanced frame.
        if blank && output.is_none() {
            return;
        }
        if mpv.get_property::<bool>("sub-visibility").unwrap_or(false) {
            if mpv.set_property("sub-visibility", false).is_err() {
                self.release();
                return;
            }
            self.hidden = Arc::downgrade(mpv);
        } else if self.hidden.upgrade().is_none() {
            return;
        }
        if blank {
            return;
        }
        self.caption.show(target, style, margin, &text, "");
        if !self.caption.visible() {
            self.release();
        }
    }

    #[cfg(windows)]
    pub(super) fn isolated(&self) -> bool {
        self.hidden.strong_count() > 0
    }

    #[cfg(windows)]
    pub(super) fn invalidate_output(&mut self) {
        // The transparent effect surface can resize independently of the
        // original video. Re-read its OSD extent on the next paint.
        self.input.dirty = true;
    }
}
impl Drop for Track {
    fn drop(&mut self) {
        self.clear();
    }
}

impl Drop for Caption {
    fn drop(&mut self) {
        self.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_input_tracks_style_translation_margin_and_output() -> anyhow::Result<()> {
        let client = || {
            Mpv::with_initializer(|init| {
                init.set_option("config", false)?;
                init.set_option("vo", "null")
            })
            .map(Arc::new)
        };
        let first = client()?;
        let second = client()?;
        let mut caption = Caption::default();
        let mut style = SubtitleStyle::default();
        caption.show_live(&first, &style, 34., "Hello", "");
        assert!(caption.live.is_some());
        assert!(caption.data.ends_with("Hello"));
        caption.show_live(&first, &style, 34., "Hello", "你好");
        assert!(caption.data.ends_with(r"Hello\N你好"));
        style.font_size = 44.;
        caption.show_live(&first, &style, 34., "Hello", "你好");
        assert!(caption.data.contains(r"\fs44.00"));
        caption.show_live(&first, &style, 134., "Hello", "你好");
        assert!(caption.data.contains(",586.0)"));
        caption.show_live(&second, &style, 134., "Hello", "你好");
        assert_eq!(caption.mpv.as_ptr(), Arc::as_ptr(&second));
        caption.show_live(&second, &style, 134., "", "");
        assert!(!caption.visible() && caption.live.is_none());
        Ok(())
    }

    #[test]
    fn paused_track_changes_skip_repeated_reads_and_restore_native_visibility() -> anyhow::Result<()>
    {
        let dir = tempfile::tempdir()?;
        let video = dir.path().join("fixture.y4m");
        let sub = dir.path().join("fixture.srt");
        let mut bytes = b"YUV4MPEG2 W2 H2 F1:1 Ip A1:1 C420jpeg\n".to_vec();
        bytes.extend(b"FRAME\n\x50\x50\x50\x50\x80\x80".repeat(8));
        std::fs::write(&video, bytes)?;
        std::fs::write(
            &sub,
            "1\n00:00:00,000 --> 00:00:01,500\nFirst\n\n2\n00:00:03,000 --> 00:00:07,000\nSecond\n",
        )?;
        let mpv = Arc::new(Mpv::with_initializer(|init| {
            init.set_option("config", false)?;
            init.set_option("vo", "null")?;
            init.set_option("ao", "null")?;
            init.set_option("sub-auto", "no")?;
            init.set_option("pause", true)
        })?);
        let mut track = Track::default();
        track.refresh(&mpv, 1);
        assert!(track.input.events.is_some());
        mpv.command("loadfile", &[video.to_str().unwrap()])?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            track.refresh(&mpv, 1);
            if matches!(mpv.wait_event(0.01), Some(Ok(Event::FileLoaded))) {
                break;
            }
            anyhow::ensure!(
                std::time::Instant::now() < deadline,
                "lost main playback event"
            );
        }
        mpv.command("sub-add", &[sub.to_str().unwrap(), "select"])?;
        let mut style = SubtitleStyle::default();
        let wait = |track: &mut Track, style: &SubtitleStyle, expected: &str| {
            for _ in 0..300 {
                track.refresh(&mpv, 1);
                track.sync(&mpv, None, style, 34.);
                let ready = if expected == "disabled" {
                    // sub-text may clear before the sid change reaches our observer.
                    track.input.sid <= 0 && !track.caption.visible()
                } else if expected.is_empty() {
                    !track.caption.visible()
                } else {
                    track.caption.data.contains(expected)
                };
                if ready {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            panic!("expected {expected:?}, got {:?}", track.caption.data);
        };
        wait(&mut track, &style, "First");
        assert!(!mpv.get_property::<bool>("sub-visibility")?);
        let initial = track.refreshes;
        for _ in 0..120 {
            track.refresh(&mpv, 1);
            track.sync(&mpv, None, &style, 34.);
        }
        assert!(track.refreshes - initial < 10);
        style.text_color = "#123456".into();
        wait(&mut track, &style, "563412");
        mpv.command("seek", &["2", "absolute+exact"])?;
        wait(&mut track, &style, "");
        mpv.command("seek", &["4", "absolute+exact"])?;
        wait(&mut track, &style, "Second");
        mpv.set_property("sid", "no")?;
        wait(&mut track, &style, "disabled");
        assert!(mpv.get_property::<bool>("sub-visibility")?);
        track.clear();
        assert!(track.input.events.is_none());
        Ok(())
    }
    #[test]
    fn never_draw_before_start_or_in_gaps() {
        let cues = [
            (
                1000,
                Cue {
                    start_ms: 1000,
                    end_ms: 2000,
                    ..Default::default()
                },
            ),
            (
                3000,
                Cue {
                    start_ms: 3000,
                    end_ms: 4000,
                    ..Default::default()
                },
            ),
        ]
        .into();
        for t in [0., 0.999, 2., 2.999, 4., 5., f64::NAN] {
            assert!(current(&cues, t, 0.).is_none());
        }
        assert_eq!(current(&cues, 1., 0.), Some(1000));
        assert_eq!(current(&cues, 1., 0.25), None);
        assert_eq!(current(&cues, 2.75, -0.25), Some(3000));
    }
    #[test]
    fn shared_style_and_literal_text() {
        let style = SubtitleStyle {
            font: "Test".into(),
            font_size: 36.,
            scale: 1.5,
            letter_spacing: 2.,
            outline: 2.,
            shadow: 1.,
            text_color: "#123456".into(),
            position: 50.,
            ..Default::default()
        };
        let text = event(&style, 1280, 36., r"{\pos(0,0)}", "字幕");
        assert!(text.contains(r"\fnTest\fs54.00\fsp3.00\bord3.00\shad1.50\c&H563412&"));
        assert_eq!(text.matches(r"\pos(").count(), 1);
        assert!(text.ends_with(r"\N字幕"));
    }
}
