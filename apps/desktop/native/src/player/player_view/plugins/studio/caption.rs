//! Service captions share the host's subtitle style. Only the host constructs
//! ASS tags. Untrusted text is always a literal, never an ASS event or command.
use crate::player::subtitle_style::SubtitleStyle;
use libmpv2::Mpv;
use openplayer_plugin_sdk::service::Cue;
use std::{
    collections::BTreeMap,
    sync::{Arc, Weak},
};

const LAYER: &str = "2303";
#[derive(Default)]
pub(super) struct Caption {
    mpv: Weak<Mpv>,
    data: String,
    layout: Option<SubtitleStyle>,
    width: u32,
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
// Outside enhancement mode, preserve authored ASS unless explicitly overridden.
#[derive(Default)]
pub(super) struct Track {
    caption: Caption,
    hidden: Weak<Mpv>,
    selected: Option<(Weak<Mpv>, i64, bool)>,
    supported: bool,
}
impl Track {
    pub(super) fn clear(&mut self) {
        self.caption.clear();
        if let Some(mpv) = std::mem::take(&mut self.hidden).upgrade() {
            let _ = mpv.set_property("sub-visibility", true);
        }
        self.selected = None;
        self.supported = false;
    }
    pub(super) fn sync(
        &mut self,
        mpv: &Arc<Mpv>,
        output: Option<&Arc<Mpv>>,
        style: &SubtitleStyle,
        margin: f64,
    ) {
        let sid = mpv.get_property::<i64>("sid").unwrap_or(0);
        if sid <= 0 {
            self.clear();
            return;
        }
        let session = Arc::downgrade(mpv);
        let replace_ass = output.is_some() || style.ass_override;
        if self
            .selected
            .as_ref()
            .is_none_or(|(source, id, override_ass)| {
                !source.ptr_eq(&session) || *id != sid || *override_ass != replace_ass
            })
        {
            self.clear();
            let codec = mpv
                .get_property::<String>("current-tracks/sub/codec")
                .unwrap_or_default();
            if codec.is_empty() {
                return;
            }
            self.selected = Some((session, sid, replace_ass));
            self.supported = (replace_ass && matches!(codec.as_str(), "ass" | "ssa"))
                || matches!(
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
        if self.hidden.upgrade().is_none() {
            if !mpv.get_property::<bool>("sub-visibility").unwrap_or(false)
                || mpv.set_property("sub-visibility", false).is_err()
            {
                return;
            }
            self.hidden = Arc::downgrade(mpv);
        }
        if blank {
            return;
        }
        self.caption
            .show(output.unwrap_or(mpv), style, margin, &text, "");
        if !self.caption.visible() {
            self.clear();
        }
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
