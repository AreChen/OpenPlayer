mod layout;

use layout::TextGeometry;
use std::{borrow::Cow, cell::RefCell, ops::Range, rc::Rc};

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, Div, ElementInputHandler, Entity,
    EntityInputHandler, FocusHandle, KeyDownEvent, MouseButton, Pixels, Point, SharedString,
    UTF16Selection, Window, canvas, div, prelude::*, px,
};

use crate::player::theme::Palette;

pub(in crate::player::player_view) const TEXT_INPUT: &str = "OpenPlayerTextInput";

const MAX_CHARS: usize = 32_767;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Single,
    Multiline,
    Password,
}

struct Issue {
    key: &'static str,
    message: SharedString,
}

struct Snapshot {
    text: String,
    anchor: usize,
    caret: usize,
}

pub(in crate::player::player_view) struct AddressInput {
    text: String,
    anchor: usize,
    caret: usize,
    marked: Option<Range<usize>>,
    focus: FocusHandle,
    geometry: RefCell<Option<Rc<TextGeometry>>>,
    wheel_offset: Option<Pixels>,
    dragging: bool,
    mode: Mode,
    revision: u64,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    issue: Option<Issue>,
}

impl AddressInput {
    pub(in crate::player::player_view) fn inline(
        text: String,
        cx: &mut Context<super::PlayerView>,
    ) -> Entity<Self> {
        Self::create(text, Mode::Single, cx)
    }

    pub(in crate::player::player_view) fn multiline(
        text: String,
        cx: &mut Context<super::PlayerView>,
    ) -> Entity<Self> {
        Self::create(text, Mode::Multiline, cx)
    }

    pub(in crate::player::player_view) fn password(
        cx: &mut Context<super::PlayerView>,
    ) -> Entity<Self> {
        Self::create(String::new(), Mode::Password, cx)
    }

    fn create(text: String, mode: Mode, cx: &mut Context<super::PlayerView>) -> Entity<Self> {
        let input = cx.new(|cx| Self {
            caret: text.len(),
            text,
            anchor: 0,
            marked: None,
            focus: cx.focus_handle().tab_stop(true),
            geometry: RefCell::new(None),
            dragging: false,
            mode,
            wheel_offset: None,
            revision: 0,
            undo: Vec::new(),
            redo: Vec::new(),
            issue: None,
        });
        // The player renders input_field inline. Wake its owner on selection,
        // IME and text changes, even when playback isn't driving repaints.
        cx.observe(&input, |view, input, cx| {
            if input.read(cx).issue.is_some() {
                input.update(cx, |field, _| {
                    if let Some(issue) = &mut field.issue {
                        issue.message = view.ui.label(issue.key);
                    }
                });
            }
            cx.notify();
        })
        .detach();
        input
    }

    pub(in crate::player::player_view) fn revision(&self) -> u64 {
        self.revision
    }

    pub(in crate::player::player_view) fn focus(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select(0..self.text.len(), window, cx);
    }

    pub(in crate::player::player_view) fn select(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus.focus(window, cx);
        self.move_selection(range.start, range.end, window, cx);
    }

    pub(in crate::player::player_view) fn clear_search(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus.focus(window, cx);
        self.replace(0..self.text.len(), "", window, cx);
    }

    pub(in crate::player::player_view) fn text(&self) -> &str {
        &self.text
    }

    #[cfg(all(test, windows))]
    pub(in crate::player::player_view) fn probe_center(&self) -> Option<Point<Pixels>> {
        Some(self.geometry.borrow().as_ref()?.viewport.center())
    }

    #[cfg(all(test, windows))]
    pub(in crate::player::player_view) fn layout_is_current(&self) -> bool {
        self.geometry
            .borrow()
            .as_ref()
            .is_some_and(|g| g.matches(&self.mode.display(&self.text)))
    }

    pub(in crate::player::player_view) fn unmarked_text(&self) -> Option<&str> {
        (self.marked.is_none() && self.issue.is_none()).then_some(&self.text)
    }

    pub(in crate::player::player_view) fn is_focused(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }

    fn selected(&self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }

    fn move_selection(
        &mut self,
        anchor: usize,
        caret: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.anchor = anchor;
        self.caret = caret;
        self.wheel_offset = None;
        self.issue = None;
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    fn replacement(&self, range: Option<Range<usize>>) -> Range<usize> {
        range
            .map(|range| byte_range(&self.text, range))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selected())
    }

    fn replace(
        &mut self,
        range: Range<usize>,
        text: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let text = match self.mode.insertion(text, &self.text, range.clone()) {
            Ok(text) => text,
            Err(key) => {
                self.issue = Some(Issue {
                    key,
                    message: SharedString::default(),
                });
                cx.notify();
                return;
            }
        };
        // Record one entry for the entire IME composition. Never retain
        // password copies in undo/redo history.
        if self.mode != Mode::Password && self.marked.is_none() && self.text[range.clone()] != *text
        {
            self.redo.clear();
            let limit = (128 * 1024 / self.text.len().max(1)).clamp(1, 32);
            if self.undo.len() >= limit {
                self.undo.drain(..=self.undo.len() - limit);
            }
            self.undo.push(Snapshot {
                text: self.text.clone(),
                anchor: self.anchor,
                caret: self.caret,
            });
        }
        let caret = range.start + text.len();
        self.text.replace_range(range, &text);
        self.revision = self.revision.wrapping_add(1);
        self.issue = None;
        self.wheel_offset = None;
        self.marked = None;
        self.anchor = caret;
        self.caret = caret;
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn restore(&mut self, redo: bool, window: &Window, cx: &mut Context<Self>) {
        let (from, to) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        let Some(previous) = from.pop() else { return };
        to.push(Snapshot {
            text: std::mem::replace(&mut self.text, previous.text),
            anchor: self.anchor,
            caret: self.caret,
        });
        self.revision = self.revision.wrapping_add(1);
        self.move_selection(previous.anchor, previous.caret, window, cx);
        window.notify_text_input_changed(&self.focus);
    }

    fn index_at(&self, position: Point<Pixels>) -> Option<usize> {
        let geometry = self.geometry.borrow();
        let geometry = geometry.as_ref()?;
        Some(
            self.mode
                .text_index(&self.text, geometry.index_at(position)),
        )
    }

    fn vertical(&self, up: bool) -> usize {
        let geometry = self.geometry.borrow();
        let Some(geometry) = geometry.as_ref() else {
            return self.caret;
        };
        self.mode
            .text_index(&self.text, geometry.next_row(self.caret, up))
    }

    fn neighboring_index(&self, left: bool, word: bool) -> usize {
        if left {
            let mut chars = self.text[..self.caret].char_indices().rev();
            let Some((index, _)) = chars.next() else {
                return 0;
            };
            if word {
                chars
                    .find(|&(_, character)| is_path_separator(character))
                    .map_or(0, |(index, character)| index + character.len_utf8())
            } else {
                index
            }
        } else {
            let mut chars = self.text[self.caret..].char_indices();
            if word {
                chars
                    .find(|&(_, character)| is_path_separator(character))
                    .map_or(self.text.len(), |(index, character)| {
                        self.caret + index + character.len_utf8()
                    })
            } else {
                chars
                    .nth(1)
                    .map_or(self.text.len(), |(index, _)| self.caret + index)
            }
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_focused(window) {
            return;
        }
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        if self.marked.is_some() {
            if matches!(key, "enter" | "escape" | "backspace" | "tab") {
                cx.stop_propagation();
            }
            return;
        }
        let shortcut = if cfg!(target_os = "macos") {
            modifiers.platform
        } else {
            modifiers.control
        };
        if modifiers.alt || (!cfg!(target_os = "macos") && modifiers.platform) {
            return;
        }
        let selected = self.selected();
        match (key, shortcut) {
            ("a", true) => self.move_selection(0, self.text.len(), window, cx),
            ("z" | "y", true) => self.restore(key == "y" || modifiers.shift, window, cx),
            ("c" | "x", true) if self.mode == Mode::Password => {}
            ("c" | "x", true) if !selected.is_empty() => {
                cx.write_to_clipboard(ClipboardItem::new_string(
                    self.text[selected.clone()].into(),
                ));
                if key == "x" {
                    self.replace(selected, "", window, cx);
                }
            }
            ("c" | "x", true) => {}
            ("v", true) => {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.replace(selected, &text, window, cx);
                }
            }
            ("enter", false) if self.mode == Mode::Multiline => {
                self.replace(selected, "\n", window, cx)
            }
            ("up" | "down", false) if self.mode == Mode::Multiline => {
                let caret = self.vertical(key == "up");
                self.move_selection(
                    if modifiers.shift { self.anchor } else { caret },
                    caret,
                    window,
                    cx,
                );
            }
            ("home" | "end" | "left" | "right", word) => {
                let caret = match key {
                    "home" if !word => self.text[..self.caret].rfind('\n').map_or(0, |i| i + 1),
                    "end" if !word => self.text[self.caret..]
                        .find('\n')
                        .map_or(self.text.len(), |i| i + self.caret),
                    "home" => 0,
                    "end" => self.text.len(),
                    "left" if !modifiers.shift && !word && !selected.is_empty() => selected.start,
                    "right" if !modifiers.shift && !word && !selected.is_empty() => selected.end,
                    _ => self.neighboring_index(key == "left", word),
                };
                let anchor = if modifiers.shift { self.anchor } else { caret };
                self.move_selection(anchor, caret, window, cx);
            }
            ("backspace" | "delete", word) => {
                let range = if !selected.is_empty() {
                    selected
                } else if key == "backspace" {
                    self.neighboring_index(true, word)..self.caret
                } else {
                    self.caret..self.neighboring_index(false, word)
                };
                self.replace(range, "", window, cx);
            }
            _ => return,
        }
        cx.stop_propagation();
    }
}

impl EntityInputHandler for AddressInput {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = byte_range(&self.text, range);
        *adjusted_range = Some(utf16_range(&self.text, range.clone()));
        if self.mode == Mode::Password {
            // Native clients address UTF-16 code units, even for surrogate pairs.
            Some("*".repeat(self.text[range].encode_utf16().count()))
        } else {
            Some(self.text[range].to_owned())
        }
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: utf16_range(&self.text, self.selected()),
            reversed: self.caret < self.anchor,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        Some(utf16_range(&self.text, self.marked.clone()?))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Native text events can outlive the last painted input handler.
        if self.is_focused(window) {
            self.replace(self.replacement(range), text, window, cx);
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        new_selection: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_focused(window) {
            return;
        }
        let range = self.replacement(range);
        let start = range.start;
        self.replace(range, text, window, cx);
        if self.issue.is_none() && start < self.caret {
            let marked = start..self.caret;
            if let Some(selection) = new_selection {
                let selection = byte_range(&self.text[marked.clone()], selection);
                self.anchor = start + selection.start;
                self.caret = start + selection.end;
            }
            self.marked = Some(marked);
        }
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let geometry = self.geometry.borrow();
        Some(
            geometry.as_ref()?.range_bounds(
                self.mode
                    .display_range(&self.text, byte_range(&self.text, range)),
            ),
        )
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.text[..self.index_at(point)?].encode_utf16().count())
    }

    fn set_selected_text_range(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = byte_range(&self.text, range);
        self.move_selection(range.start, range.end, window, cx);
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.text.encode_utf16().count())
    }
}

impl Mode {
    // Keep offsets in UTF-8 bytes internally, convert only at the shaping and
    // IME boundaries. A password paints one ASCII mask per Unicode scalar.
    fn display(self, text: &str) -> String {
        if self == Self::Password {
            "*".repeat(text.chars().count())
        } else {
            text.to_owned()
        }
    }

    fn display_index(self, text: &str, index: usize) -> usize {
        if self == Self::Password {
            text[..index].chars().count()
        } else {
            index
        }
    }

    fn display_range(self, text: &str, range: Range<usize>) -> Range<usize> {
        self.display_index(text, range.start)..self.display_index(text, range.end)
    }

    fn text_index(self, text: &str, index: usize) -> usize {
        if self == Self::Password {
            text.char_indices()
                .nth(index)
                .map_or(text.len(), |(i, _)| i)
        } else {
            text.floor_char_boundary(index.min(text.len()))
        }
    }

    fn insertion<'a>(
        self,
        input: &'a str,
        text: &str,
        range: Range<usize>,
    ) -> Result<Cow<'a, str>, &'static str> {
        let multiline = self == Self::Multiline;
        let input = if multiline {
            input
        } else {
            input.trim_end_matches(['\r', '\n'])
        };
        if input.len() > MAX_CHARS * 4 {
            return Err("textInput.tooLong");
        }
        let value = if multiline && input.contains('\r') {
            Cow::Owned(input.replace("\r\n", "\n").replace('\r', "\n"))
        } else {
            Cow::Borrowed(input)
        };
        if value
            .chars()
            .any(|c| c.is_control() && !(multiline && matches!(c, '\n' | '\t')))
        {
            return Err("textInput.singleLine");
        }
        if text[..range.start].chars().count()
            + value.chars().count()
            + text[range.end..].chars().count()
            > MAX_CHARS
        {
            return Err("textInput.tooLong");
        }
        Ok(value)
    }
}

pub(super) fn address_field(input: &Entity<AddressInput>, palette: Palette, cx: &App) -> Div {
    input_field(input, None, palette, cx)
}

pub(in crate::player::player_view) fn input_field(
    input: &Entity<AddressInput>,
    placeholder: Option<SharedString>,
    palette: Palette,
    cx: &App,
) -> Div {
    let state = input.read(cx);
    let placeholder = placeholder.filter(|_| state.text.is_empty());
    let multiline = state.mode == Mode::Multiline;
    let issue = state.issue.as_ref().map(|issue| issue.message.clone());
    let focus = state.focus.clone();
    let measured = input.clone();
    let painted = input.clone();
    let key_input = input.clone();
    let pointer_input = input.clone();
    let motion_input = input.clone();
    let release_input = input.clone();
    let wheel_input = input.clone();
    let outside_input = input.clone();
    let text_element = canvas(
        move |bounds, window, cx| {
            let input = measured.read(cx);
            TextGeometry::measure(input, bounds, palette, window)
        },
        move |bounds, geometry, window, cx| {
            if focus.is_focused(window) {
                window.handle_input(&focus, ElementInputHandler::new(bounds, painted), cx);
            }
            geometry.paint(palette, window, cx);
        },
    )
    .size_full();

    div()
        .relative()
        .flex_1()
        .min_w_0()
        .h_full()
        .px_2()
        .when(multiline, |el| {
            el.py_1().on_scroll(move |event, _, cx| {
                wheel_input.update(cx, |input, cx| {
                    let geometry = input.geometry.borrow();
                    if let Some(next) = geometry.as_ref().and_then(|g| g.scroll(event)) {
                        input.wheel_offset = Some(next);
                        cx.stop_propagation();
                        cx.notify();
                    }
                });
            })
        })
        .overflow_hidden()
        .cursor(CursorStyle::IBeam)
        .key_context(TEXT_INPUT)
        .track_focus(&input.read(cx).focus)
        .on_key_down(move |event, window, cx| {
            key_input.update(cx, |input, cx| input.key_down(event, window, cx));
        })
        .on_mouse_down(MouseButton::Left, move |event, window, cx| {
            pointer_input.update(cx, |input, cx| {
                input.focus.focus(window, cx);
                let Some(caret) = input.index_at(event.position) else {
                    return;
                };
                input.dragging = true;
                if event.click_count > 1 {
                    input.move_selection(0, input.text.len(), window, cx);
                } else {
                    let anchor = if event.modifiers.shift {
                        input.anchor
                    } else {
                        caret
                    };
                    input.move_selection(anchor, caret, window, cx);
                }
            });
            cx.stop_propagation();
        })
        .on_mouse_move(move |event, window, cx| {
            if event.dragging() {
                motion_input.update(cx, |input, cx| {
                    if input.dragging
                        && let Some(caret) = input.index_at(event.position)
                    {
                        input.move_selection(input.anchor, caret, window, cx);
                    }
                });
            }
        })
        .on_mouse_up(MouseButton::Left, move |_, _, cx| {
            release_input.update(cx, |input, _| input.dragging = false);
        })
        .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
            outside_input.update(cx, |input, _| input.dragging = false);
        })
        .when_some(placeholder, |el, placeholder| {
            el.child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(10.))
                    .right(px(8.))
                    .flex()
                    .when(!multiline, |el| el.items_center())
                    .when(multiline, |el| el.pt_1())
                    .text_size(px(13.))
                    .text_color(palette.faint)
                    .child(div().truncate().child(placeholder)),
            )
        })
        .child(text_element)
        .when_some(issue, |el, issue| {
            el.child(
                div()
                    .absolute()
                    .right(px(2.))
                    .top(px(2.))
                    .max_w_full()
                    .py_1()
                    .px_2()
                    .rounded_md()
                    .bg(palette.surface)
                    .text_size(px(12.))
                    .text_color(palette.danger)
                    .child(div().truncate().child(issue)),
            )
        })
}

fn is_path_separator(character: char) -> bool {
    character.is_whitespace() || matches!(character, '\\' | '/' | '?' | '&' | '=')
}

fn utf16_range(text: &str, range: Range<usize>) -> Range<usize> {
    text[..range.start].encode_utf16().count()..text[..range.end].encode_utf16().count()
}

fn byte_range(text: &str, range: Range<usize>) -> Range<usize> {
    let byte_offset = |offset| {
        let mut units = 0;
        for (index, character) in text.char_indices() {
            units += character.len_utf16();
            if units > offset {
                return index;
            }
        }
        text.len()
    };
    let start = byte_offset(range.start);
    start..byte_offset(range.end).max(start)
}

// Exercise accelerator handling and TranslateMessage. WM_CHAR alone bypasses both.
#[cfg(all(windows, test))]
pub(in crate::player::player_view) async fn type_query(
    window: gpui::WindowHandle<super::PlayerView>,
    cx: &mut gpui::AsyncApp,
    field: Entity<AddressInput>,
    query: &str,
) -> anyhow::Result<()> {
    let hwnd = window.update(cx, |_, w, cx| {
        field.update(cx, |i, cx| i.focus(w, cx));
        crate::player::hwnd(w)
    })??;
    type_keys(hwnd, cx, query).await?;
    let typed = window.update(cx, |_, _, cx| field.read(cx).text().to_owned())?;
    anyhow::ensure!(typed.eq_ignore_ascii_case(query), "Keystrokes lost");
    Ok(())
}

#[cfg(all(windows, test))]
pub(in crate::player::player_view) async fn type_keys(
    hwnd: isize,
    cx: &mut gpui::AsyncApp,
    query: &str,
) -> anyhow::Result<()> {
    use std::time::Duration;
    use windows_sys::Win32::UI::{
        Input::KeyboardAndMouse::{MAPVK_VK_TO_VSC, MapVirtualKeyW},
        WindowsAndMessaging::{PostMessageW, WM_KEYDOWN, WM_KEYUP},
    };
    cx.background_executor()
        .timer(Duration::from_millis(110))
        .await;
    for ch in query.bytes() {
        let vk = ch.to_ascii_uppercase();
        // SAFETY: the target is the probe's own window. No pointer payloads.
        unsafe {
            let scan = MapVirtualKeyW(vk.into(), MAPVK_VK_TO_VSC);
            let data = (1 | (scan << 16)) as isize;
            anyhow::ensure!(PostMessageW(hwnd as *mut _, WM_KEYDOWN, vk.into(), data) != 0);
            anyhow::ensure!(
                PostMessageW(hwnd as *mut _, WM_KEYUP, vk.into(), data | 0xc0000000) != 0
            );
        }
        cx.background_executor()
            .timer(Duration::from_millis(25))
            .await;
    }
    cx.background_executor()
        .timer(Duration::from_millis(110))
        .await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masked_unicode_offsets_round_trip_in_display_and_native_units() {
        let text = "密A🔑é码";
        assert_eq!(Mode::Password.display(text), "*****");
        for (n, (index, ch)) in text.char_indices().enumerate() {
            let range = index..index + ch.len_utf8();
            assert_eq!(Mode::Password.display_range(text, range.clone()), n..n + 1);
            assert_eq!(Mode::Password.text_index(text, n), index);
            assert_eq!(byte_range(text, utf16_range(text, range.clone())), range);
        }
        assert_eq!(Mode::Password.text_index(text, 5), text.len());
        assert_eq!(byte_range(text, 2..3), "密A".len().."密A".len());
        assert_eq!(Mode::Password.insertion(text, "", 0..0).unwrap(), text);
    }

    #[test]
    fn paragraphs_keep_breaks_and_single_line_rejects_partial_paste() {
        let pasted = "第一段\r\n\r\n第二段\r第三段\n";
        assert_eq!(
            Mode::Multiline.insertion(pasted, "", 0..0).unwrap(),
            "第一段\n\n第二段\n第三段\n"
        );
        for mode in [Mode::Single, Mode::Password] {
            assert_eq!(
                mode.insertion(pasted, "old", 0..3).unwrap_err(),
                "textInput.singleLine"
            );
            assert_eq!(mode.insertion("one\r\n", "", 0..0).unwrap(), "one");
        }
    }

    #[test]
    fn overflow_rejects_the_whole_edit_and_counts_replaced_scalars() {
        let text = "中".repeat(MAX_CHARS);
        assert_eq!(
            Mode::Multiline.insertion("字", &text, 0..0).unwrap_err(),
            "textInput.tooLong"
        );
        assert_eq!(Mode::Multiline.insertion("字", &text, 0..3).unwrap(), "字");
    }
}
