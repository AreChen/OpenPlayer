use std::time::Duration;

use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement,
    LayoutId, Pixels, SharedString, StyledText, Window, point, px,
};

// Use wall time for the scramble, independently of how often the window paints.
// The last character finishes fading in just as the animation stops.
const SWEEP_MS: f32 = 360.;
const BLEND_MS: f32 = 80.;
const SYMBOL_MS: f32 = 32.;
const SYMBOLS: &str = "0123456789ABCDEF";
const NARROW: &str = "|:!.";

#[derive(Default)]
pub(in crate::player) struct LanguageReveal(Option<(Duration, f32)>);

impl LanguageReveal {
    pub(in crate::player) fn start(&mut self, now: Duration) {
        self.0 = Some((now, 0.));
    }

    pub(in crate::player) fn advance(&mut self, now: Duration, reduced: bool) -> bool {
        let Some((start, elapsed)) = &mut self.0 else {
            return false;
        };
        *elapsed = now.saturating_sub(*start).as_secs_f32() * 1000.;
        if reduced || *elapsed >= SWEEP_MS + BLEND_MS {
            self.0 = None;
            return false;
        }
        true
    }

    pub(in crate::player) fn display(&self, label: SharedString, accent: gpui::Rgba) -> AnyElement {
        let Some((_, elapsed)) = self.0 else {
            return label.into_any_element();
        };
        Scramble {
            text: StyledText::new(label.clone()),
            label,
            accent: accent.into(),
            elapsed,
        }
        .into_any_element()
    }
}

// Keep the translated text in GPUI's layout and shaping cache for the whole
// transition. Only its paint changes, so buttons, line breaks and scroll bounds
// stay fixed, including when a full-width glyph resolves from a narrow symbol.
struct Scramble {
    text: StyledText,
    label: SharedString,
    accent: gpui::Hsla,
    elapsed: f32,
}

fn blend(elapsed: f32, index: usize, count: usize) -> f32 {
    let start = SWEEP_MS * (index + 1) as f32 / count as f32;
    ((elapsed - start) / BLEND_MS).clamp(0., 1.)
}

fn symbol(elapsed: f32, index: usize) -> usize {
    // Stagger neighbouring cells so the whole label never flashes in unison.
    let tick = ((elapsed + (index * 13) as f32 % SYMBOL_MS) / SYMBOL_MS) as usize;
    (tick * (5 + 2 * (index % 5)) + index * 7) % SYMBOLS.len()
}

impl Element for Scramble {
    type RequestLayoutState = gpui::TextStyle;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, gpui::TextStyle) {
        // Inherited text refinements are available during layout, but GPUI
        // can skip them during paint when no parent style is changing.
        let style = window.text_style();
        let (layout, ()) = self.text.request_layout(id, inspector, window, cx);
        (layout, style)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut gpui::TextStyle,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.text
            .prepaint(id, inspector, bounds, &mut (), window, cx);
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        style: &mut gpui::TextStyle,
        _: &mut (),
        window: &mut Window,
        _: &mut App,
    ) {
        if !bounds.intersects(&window.content_mask().bounds) {
            return;
        }
        let layout = self.text.layout();
        let lines = layout.line_layouts();
        let count: usize = lines
            .iter()
            .flat_map(|line| &line.unwrapped_layout.runs)
            .map(|run| run.glyphs.len())
            .sum();
        // Give labels of the same length distinct sequences, including short CJK names.
        let seed = self
            .label
            .bytes()
            .fold(0u8, |n, b| n.wrapping_mul(31).wrapping_add(b));
        let height = layout.line_height();
        let mut row = bounds.origin;
        let mut index = 0;
        let mut start = 0;
        for line in &lines {
            let shape = &line.unwrapped_layout;
            let size = shape.font_size;
            let baseline = (height + shape.ascent - shape.descent) / 2.;
            let alphabet = |text: &'static str| {
                window.text_system().shape_line(
                    text.into(),
                    size,
                    &[style.to_run(text.len())],
                    None,
                )
            };
            let normal = alphabet(SYMBOLS);
            let narrow = alphabet(NARROW);
            let mut wraps = line.wrap_boundaries.iter().peekable();
            let mut left = px(0.);
            for (run_ix, run) in shape.runs.iter().enumerate() {
                for (glyph_ix, glyph) in run.glyphs.iter().enumerate() {
                    if wraps
                        .next_if(|w| w.run_ix == run_ix && w.glyph_ix == glyph_ix)
                        .is_some()
                    {
                        row.y += height;
                        left = glyph.position.x;
                    }
                    let origin = row + point(glyph.position.x - left, baseline + glyph.position.y);
                    let mix = blend(self.elapsed, index, count);
                    let mut slot = symbol(self.elapsed, index + usize::from(seed));
                    index += 1;
                    if self
                        .label
                        .get(start + glyph.index..)
                        .is_some_and(|s| s.starts_with(char::is_whitespace))
                    {
                        continue;
                    }
                    let width = run
                        .glyphs
                        .get(glyph_ix + 1)
                        .or_else(|| shape.runs.get(run_ix + 1)?.glyphs.first())
                        .map_or(shape.width, |next| next.position.x)
                        - glyph.position.x;
                    let symbols = if width < size * 0.54 {
                        slot %= NARROW.len();
                        &narrow
                    } else {
                        &normal
                    };
                    if mix < 1.
                        && let Some(run) = symbols.runs.first()
                        && let Some(mask) = run.glyphs.get(slot)
                    {
                        let advance = run
                            .glyphs
                            .get(slot + 1)
                            .map_or(symbols.width, |next| next.position.x)
                            - mask.position.x;
                        let offset = point((width - advance) / 2., px(0.));
                        let _ = window.paint_glyph(
                            origin + offset,
                            run.font_id,
                            mask.id,
                            size,
                            self.accent.opacity(0.8 * (1. - mix)),
                        );
                    }
                    if mix > 0. {
                        let _ = window.paint_glyph(
                            origin,
                            run.font_id,
                            glyph.id,
                            size,
                            style.color.opacity(mix),
                        );
                    }
                }
            }
            row.y += height;
            start += line.len() + 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scramble_keeps_moving_until_the_last_character_blends_in() {
        for count in [1, 2, 8, 65] {
            let last = count - 1;
            for t in (0..360).step_by(32) {
                assert_ne!(symbol(t as f32, last), symbol(t as f32 + 32., last));
            }
            assert_eq!(blend(360., last, count), 0.);
            assert_eq!(blend(400., last, count), 0.5);
            assert_eq!(blend(440., last, count), 1.);
        }
        assert_eq!(blend(260., 0, 2), 1.);
        assert_eq!(blend(260., 1, 2), 0.);
    }

    #[test]
    fn language_reveal_retargets_and_respects_reduced_motion() {
        let mut reveal = LanguageReveal::default();
        let ms = Duration::from_millis;
        reveal.start(ms(20));
        assert!(reveal.advance(ms(180), false));
        reveal.start(ms(190));
        assert!(reveal.advance(ms(629), false));
        assert!(!reveal.advance(ms(630), false));
        reveal.start(ms(700));
        assert!(!reveal.advance(ms(701), true));
        assert!(!reveal.advance(ms(702), false));
    }
}
