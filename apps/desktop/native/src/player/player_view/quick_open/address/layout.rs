use super::{AddressInput, Mode, Palette};
use gpui::{
    App, Bounds, Font, Pixels, Point, Rgba, ScrollEvent, TextAlign, TextRun, UnderlineStyle,
    Window, WrappedLine, fill, point, px, size,
};
use std::{ops::Range, rc::Rc};

const ROW: Pixels = px(20.);

struct Line {
    offset: usize,
    top: Pixels,
    shaped: WrappedLine,
}

#[derive(PartialEq)]
struct LayoutKey {
    revision: u64,
    anchor: usize,
    caret: usize,
    marked: Option<Range<usize>>,
    wheel: Option<Pixels>,
    focused: bool,
    font: Font,
    colors: [Rgba; 3],
}

pub(super) struct TextGeometry {
    key: LayoutKey,
    lines: Vec<Line>,
    origin: Point<Pixels>,
    pub(super) viewport: Bounds<Pixels>,
    caret: Option<usize>,
    height: Pixels,
}

impl TextGeometry {
    pub(super) fn measure(
        input: &AddressInput,
        viewport: Bounds<Pixels>,
        palette: Palette,
        window: &Window,
    ) -> Rc<Self> {
        let key = LayoutKey {
            revision: input.revision,
            anchor: input.anchor,
            caret: input.caret,
            marked: input.marked.clone(),
            wheel: input.wheel_offset,
            focused: input.is_focused(window),
            font: window.text_style().font(),
            colors: [palette.text, palette.accent, palette.accent_muted],
        };
        // Video repaints must not re-shape unchanged text or copy its contents.
        if let Some(layout) = input.geometry.borrow().as_ref()
            && layout.key == key
            && layout.viewport == viewport
        {
            return layout.clone();
        }
        let mode = input.mode;
        let text = mode.display(&input.text);
        let multiline = mode == Mode::Multiline;
        let focused = key.focused;
        let selected = mode.display_range(&input.text, input.selected());
        let marked = mode.display_range(&input.text, input.marked.clone().unwrap_or_default());
        let mut breaks = [
            0,
            selected.start,
            selected.end,
            marked.start,
            marked.end,
            text.len(),
        ];
        breaks.sort_unstable();
        let runs: Vec<_> = breaks
            .windows(2)
            .filter(|pair| pair[0] != pair[1])
            .map(|pair| TextRun {
                len: pair[1] - pair[0],
                font: key.font.clone(),
                color: palette.text.into(),
                background_color: (focused && selected.contains(&pair[0]))
                    .then(|| palette.accent_muted.into()),
                underline: (focused && marked.contains(&pair[0])).then(|| UnderlineStyle {
                    thickness: px(1.),
                    color: Some(palette.accent.into()),
                    wavy: false,
                }),
                ..Default::default()
            })
            .collect();

        // GPUI shapes each hard line and supplies its wrap boundaries. Share the
        // same shaped rows for painting, hit testing and native IME positioning.
        let width = (viewport.size.width - px(2.)).max(px(1.));
        let shaped = window
            .text_system()
            .shape_text(
                text.into(),
                px(14.),
                &runs,
                multiline.then_some(width),
                None,
            )
            .unwrap_or_default();
        let mut offset = 0;
        let mut height = px(0.);
        let mut lines = Vec::with_capacity(shaped.len());
        for line in shaped {
            let top = height;
            let start = offset;
            height += line.size(ROW).height;
            offset += line.len() + 1;
            lines.push(Line {
                offset: start,
                top,
                shaped: line,
            });
        }

        let caret = mode.display_index(&input.text, input.caret);
        let mut layout = Self {
            key,
            lines,
            viewport,
            height,
            origin: viewport.origin,
            caret: focused.then_some(caret),
        };
        let cursor = layout.position(caret) - viewport.origin;
        let previous = input.geometry.borrow();
        let scroll = previous
            .as_ref()
            .map_or_else(Point::default, |g| g.viewport.origin - g.origin);
        if !focused {
            layout.origin.y += if multiline {
                -input
                    .wheel_offset
                    .unwrap_or_default()
                    .clamp(px(0.), layout.max_scroll())
            } else {
                (viewport.size.height - ROW) / 2.
            };
        } else if multiline {
            let bottom = (viewport.size.height - ROW).max(px(0.));
            let y = input
                .wheel_offset
                .unwrap_or_else(|| scroll.y.min(cursor.y).max(cursor.y - bottom));
            layout.origin.y -= y.clamp(px(0.), layout.max_scroll());
        } else {
            layout.origin.x -= scroll.x.min(cursor.x).max(cursor.x - width).max(px(0.));
            layout.origin.y += (viewport.size.height - ROW) / 2.;
        }
        drop(previous);
        let geometry = Rc::new(layout);
        input.geometry.replace(Some(geometry.clone()));
        geometry
    }

    #[cfg(all(test, windows))]
    pub(super) fn matches(&self, text: &str) -> bool {
        self.lines
            .iter()
            .map(|l| l.shaped.text.as_ref())
            .eq(text.split('\n'))
    }

    fn max_scroll(&self) -> Pixels {
        (self.height - self.viewport.size.height).max(px(0.))
    }

    pub(super) fn scroll(&self, event: &ScrollEvent) -> Option<Pixels> {
        let current = self.viewport.origin.y - self.origin.y;
        let next = (current - event.delta.pixel_delta(ROW).y).clamp(px(0.), self.max_scroll());
        (next != current).then_some(next)
    }

    fn position(&self, index: usize) -> Point<Pixels> {
        let i = self
            .lines
            .partition_point(|l| l.offset <= index)
            .saturating_sub(1);
        let Some(line) = self.lines.get(i) else {
            return self.origin;
        };
        let x = (index - line.offset).min(line.shaped.len());
        self.origin
            + point(px(0.), line.top)
            + line.shaped.position_for_index(x, ROW).unwrap_or_default()
    }

    pub(super) fn index_at(&self, position: Point<Pixels>) -> usize {
        let relative = position - self.origin;
        let i = self
            .lines
            .partition_point(|l| l.top <= relative.y)
            .saturating_sub(1);
        let Some(line) = self.lines.get(i) else {
            return 0;
        };
        let y = (relative.y - line.top).clamp(px(0.), line.shaped.size(ROW).height - px(1.));
        let index = line
            .shaped
            .closest_index_for_position(point(relative.x, y), ROW)
            .unwrap_or_else(|i| i);
        line.offset + index
    }

    pub(super) fn next_row(&self, index: usize, up: bool) -> usize {
        let mut at = self.position(index);
        at.y += if up { -ROW } else { ROW };
        self.index_at(at)
    }

    pub(super) fn range_bounds(&self, range: Range<usize>) -> Bounds<Pixels> {
        let start = self.position(range.start);
        let end = self.position(range.end);
        let left = self.viewport.origin.x;
        let right = left + self.viewport.size.width;
        let x = start.x.clamp(left, right);
        let y = start.y.clamp(
            self.viewport.origin.y,
            self.viewport.origin.y + (self.viewport.size.height - ROW).max(px(0.)),
        );
        let to = if end.y == start.y {
            end.x.clamp(left, right)
        } else {
            right
        };
        Bounds::new(point(x.min(to), y), size((to - x).abs(), ROW))
    }

    pub(super) fn paint(&self, palette: Palette, window: &mut Window, cx: &mut App) {
        let top = self.viewport.origin.y - self.origin.y;
        let bottom = top + self.viewport.size.height;
        let start = self
            .lines
            .partition_point(|l| l.top + l.shaped.size(ROW).height <= top);
        for line in self.lines[start..].iter().take_while(|l| l.top < bottom) {
            let at = self.origin + point(px(0.), line.top);
            let _ = line
                .shaped
                .paint_background(at, ROW, TextAlign::Left, None, window, cx);
            let _ = line
                .shaped
                .paint(at, ROW, TextAlign::Left, None, window, cx);
        }
        if let Some(index) = self.caret {
            let at = self.position(index);
            window.paint_quad(fill(Bounds::new(at, size(px(1.5), ROW)), palette.accent));
        }
    }
}
