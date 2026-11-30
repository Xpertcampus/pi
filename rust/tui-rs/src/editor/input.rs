//! `Input` (`components/input.ts`): copied from rust/list-input-rs/src/port.rs, with `Field` the component the app
//! focuses (callbacks in place of the wire's signals).
//!
//! shortcut: no mouse (`handleMouse`); the app's pickers do not use it yet.

use std::cell::RefCell;
use std::rc::Rc;

use unicode_segmentation::UnicodeSegmentation;

use super::text;
use super::words::{KillRing, find_word_backward, find_word_forward, is_ws};
use super::{Wrap, decode, encode, kb, len16, pad, truncate, vws as vw};
use crate::utf16::index_of;
use crate::utils::{self, js_max};
use crate::{js, keys};

/// Each grapheme's length in code units.
fn graphemes(units: &[u16]) -> Vec<usize> {
    decode(units).graphemes(true).map(len16).collect()
}

const CURSOR_MARKER: &str = "\x1b_pi:c\x07";
const FAKE_CURSOR_START: &str = "\x1b_pi:fc\x07";
const FAKE_CURSOR_END: &str = "\x1b_pi:/fc\x07";
const PASTE_START: &[u16] = &[0x1b, 0x5b, 0x32, 0x30, 0x30, 0x7e];
const PASTE_END: &[u16] = &[0x1b, 0x5b, 0x32, 0x30, 0x31, 0x7e];

#[derive(PartialEq, Clone, Copy)]
enum Last {
    None,
    Kill,
    Yank,
    TypeWord,
}

/// What `Input` called back: `onSubmit(value)` or `onEscape()`.
pub(super) enum InputSignal {
    Submit(Vec<u16>),
    Escape,
}

pub(super) struct Input {
    value: Vec<u16>,
    cursor: usize,
    prompt: String,
    placeholder: String,
    placeholder_style: Wrap,
    rendered_start: f64,
    focused: bool,
    paste: Vec<u16>,
    in_paste: bool,
    kill_ring: KillRing,
    last: Last,
    undo: Vec<(Vec<u16>, usize)>,
}

impl Input {
    /// `new Input()`: the app sets no prompt, placeholder or style.
    fn new() -> Input {
        Input {
            value: Vec::new(),
            cursor: 0,
            prompt: "> ".into(),
            placeholder: String::new(),
            placeholder_style: Wrap::default(),
            rendered_start: 0.0,
            focused: false,
            paste: Vec::new(),
            in_paste: false,
            kill_ring: KillRing::default(),
            last: Last::None,
            undo: Vec::new(),
        }
    }

    fn handle_input(&mut self, data: &[u16], signals: &mut Vec<InputSignal>) -> Result<(), String> {
        let mut data = data.to_vec();
        if let Some(i) = index_of(&data, PASTE_START, 0) {
            self.in_paste = true;
            self.paste.clear();
            data.drain(i..i + PASTE_START.len());
        }
        if self.in_paste {
            self.paste.extend_from_slice(&data);
            if let Some(end) = index_of(&self.paste, PASTE_END, 0) {
                let content = self.paste[..end].to_vec();
                self.handle_paste(&content);
                self.in_paste = false;
                let remaining = self.paste[end + PASTE_END.len()..].to_vec();
                self.paste.clear();
                if !remaining.is_empty() {
                    self.handle_input(&remaining, signals)?;
                }
            }
            return Ok(());
        }
        let key = decode(&data);
        if kb(&key, "tui.select.cancel")? {
            signals.push(InputSignal::Escape);
        } else if kb(&key, "tui.editor.undo")? {
            if let Some((value, cursor)) = self.undo.pop() {
                (self.value, self.cursor, self.last) = (value, cursor, Last::None);
            }
        } else if kb(&key, "tui.input.submit")? || key == "\n" {
            signals.push(InputSignal::Submit(self.value.clone()));
        } else if kb(&key, "tui.editor.deleteCharBackward")? {
            self.last = Last::None;
            if self.cursor > 0 {
                self.push_undo();
                let n = graphemes(&self.value[..self.cursor])
                    .last()
                    .copied()
                    .unwrap_or(1);
                self.value.drain(self.cursor - n..self.cursor);
                self.cursor -= n;
            }
        } else if kb(&key, "tui.editor.deleteCharForward")? {
            self.last = Last::None;
            if self.cursor < self.value.len() {
                self.push_undo();
                let n = graphemes(&self.value[self.cursor..])
                    .first()
                    .copied()
                    .unwrap_or(1);
                self.value.drain(self.cursor..self.cursor + n);
            }
        } else if kb(&key, "tui.editor.deleteWordBackward")? {
            self.delete_word(true)?;
        } else if kb(&key, "tui.editor.deleteWordForward")? {
            self.delete_word(false)?;
        } else if kb(&key, "tui.editor.deleteToLineStart")? {
            if self.cursor > 0 {
                self.push_undo();
                let deleted: Vec<u16> = self.value.drain(..self.cursor).collect();
                self.kill_ring.push(&deleted, true, self.last == Last::Kill);
                self.last = Last::Kill;
                self.cursor = 0;
            }
        } else if kb(&key, "tui.editor.deleteToLineEnd")? {
            if self.cursor < self.value.len() {
                self.push_undo();
                let deleted: Vec<u16> = self.value.drain(self.cursor..).collect();
                self.kill_ring
                    .push(&deleted, false, self.last == Last::Kill);
                self.last = Last::Kill;
            }
        } else if kb(&key, "tui.editor.yank")? {
            if let Some(text) = self
                .kill_ring
                .peek()
                .filter(|t| !t.is_empty())
                .map(<[u16]>::to_vec)
            {
                self.push_undo();
                self.insert(&text);
                self.last = Last::Yank;
            }
        } else if kb(&key, "tui.editor.yankPop")? {
            if self.last == Last::Yank && self.kill_ring.length() > 1 {
                self.push_undo();
                let previous = self.kill_ring.peek().map_or(0, <[u16]>::len);
                // shortcut: JS slices from the end when a setValue shrank the text after the yank; clamped here.
                let from = self.cursor.saturating_sub(previous);
                self.value.drain(from..self.cursor);
                self.cursor = from;
                self.kill_ring.rotate();
                let text = self
                    .kill_ring
                    .peek()
                    .map(<[u16]>::to_vec)
                    .unwrap_or_default();
                self.insert(&text);
                self.last = Last::Yank;
            }
        } else if kb(&key, "tui.editor.cursorLeft")? {
            self.last = Last::None;
            if self.cursor > 0 {
                self.cursor -= graphemes(&self.value[..self.cursor])
                    .last()
                    .copied()
                    .unwrap_or(1);
            }
        } else if kb(&key, "tui.editor.cursorRight")? {
            self.last = Last::None;
            if self.cursor < self.value.len() {
                self.cursor += graphemes(&self.value[self.cursor..])
                    .first()
                    .copied()
                    .unwrap_or(1);
            }
        } else if kb(&key, "tui.editor.cursorLineStart")? {
            (self.last, self.cursor) = (Last::None, 0);
        } else if kb(&key, "tui.editor.cursorLineEnd")? {
            (self.last, self.cursor) = (Last::None, self.value.len());
        } else if kb(&key, "tui.editor.cursorWordLeft")? {
            self.move_word(true)?;
        } else if kb(&key, "tui.editor.cursorWordRight")? {
            self.move_word(false)?;
        } else if let Some(printable) = js::string_units(&keys::decode_kitty_printable(key)?) {
            self.insert_character(&printable);
        } else if !data
            .iter()
            .any(|&u| u < 32 || u == 0x7f || (0x80..=0x9f).contains(&u))
        {
            self.insert_character(&data);
        }
        Ok(())
    }

    fn insert(&mut self, text: &[u16]) {
        self.value
            .splice(self.cursor..self.cursor, text.iter().copied());
        self.cursor += text.len();
    }

    fn insert_character(&mut self, ch: &[u16]) {
        // Undo coalescing: consecutive word chars coalesce into one undo unit.
        if is_ws(ch) || self.last != Last::TypeWord {
            self.push_undo();
        }
        self.last = Last::TypeWord;
        self.insert(ch);
    }

    fn delete_word(&mut self, backward: bool) -> Result<(), String> {
        if (backward && self.cursor == 0) || (!backward && self.cursor >= self.value.len()) {
            return Ok(());
        }
        let was_kill = self.last == Last::Kill;
        self.push_undo();
        let old = self.cursor;
        self.move_word(backward)?;
        let (from, to) = if backward {
            (self.cursor, old)
        } else {
            (old, self.cursor)
        };
        let deleted: Vec<u16> = self.value.drain(from..to).collect();
        self.kill_ring.push(&deleted, backward, was_kill);
        self.last = Last::Kill;
        self.cursor = from;
        Ok(())
    }

    fn move_word(&mut self, backward: bool) -> Result<(), String> {
        if (backward && self.cursor == 0) || (!backward && self.cursor >= self.value.len()) {
            return Ok(());
        }
        self.last = Last::None;
        let at = self.cursor;
        let to = if backward {
            find_word_backward(
                at,
                text::word_segments(&self.value[..at], text::word_segs(&self.value[..at])),
                |_| false,
            )
        } else {
            find_word_forward(
                at,
                &text::word_segments(&self.value[at..], text::word_segs(&self.value[at..])),
                |_| false,
            )
        };
        self.cursor = to.min(self.value.len());
        Ok(())
    }

    fn push_undo(&mut self) {
        self.undo.push((self.value.clone(), self.cursor));
    }

    fn handle_paste(&mut self, pasted: &[u16]) {
        self.last = Last::None;
        self.push_undo();
        let mut clean = Vec::with_capacity(pasted.len());
        for &u in pasted {
            match u {
                0x0d | 0x0a => {}
                0x09 => clean.extend_from_slice(&[0x20; 4]),
                _ => clean.push(u),
            }
        }
        self.insert(&clean);
    }

    fn render(&mut self, width: f64) -> Result<String, String> {
        let available = width - vw(&self.prompt)?;
        if available <= 0.0 {
            return truncate(&self.prompt, width, "");
        }
        let marker = if self.focused { CURSOR_MARKER } else { "" };
        if self.value.is_empty() && !self.placeholder.is_empty() {
            let placeholder = truncate(&self.placeholder, available, "")?;
            let first = placeholder.graphemes(true).next();
            let at_cursor = first.unwrap_or(" ");
            let after = first.map_or("", |g| &placeholder[g.len()..]);
            let style = &self.placeholder_style;
            let text = format!(
                "{marker}{FAKE_CURSOR_START}{}{FAKE_CURSOR_END}{}",
                style.apply(at_cursor),
                style.apply(after)
            );
            let padding = pad(0.0, available - vw(&text)?)?;
            return Ok(format!("{}{text}{padding}", self.prompt));
        }
        let value = decode(&self.value);
        let total = vw(&value)?;
        self.rendered_start = 0.0;
        let (visible, cursor) = if total < available {
            (self.value.clone(), self.cursor)
        } else {
            // Reserve one column for the cursor when it is at the end.
            let scroll = if self.cursor == self.value.len() {
                available - 1.0
            } else {
                available
            };
            let cursor_col = vw(&decode(&self.value[..self.cursor]))?;
            if scroll > 0.0 {
                let half = (scroll / 2.0).floor();
                let start = if cursor_col < half {
                    0.0
                } else if cursor_col > total - half {
                    js_max(0.0, total - scroll)
                } else {
                    js_max(0.0, cursor_col - half)
                };
                self.rendered_start = start;
                let visible = utils::slice_by_column(value.clone(), start, scroll, Some(true))?;
                let before = utils::slice_by_column(
                    value,
                    start,
                    js_max(0.0, cursor_col - start),
                    Some(true),
                )?;
                (encode(&visible), len16(&before))
            } else {
                (Vec::new(), 0)
            }
        };
        let tail = &visible[cursor.min(visible.len())..];
        let at_len = graphemes(tail).first().copied();
        let at_cursor = at_len.map_or_else(|| " ".to_string(), |n| decode(&tail[..n]));
        let after = decode(&visible[(cursor + at_len.unwrap_or(1)).min(visible.len())..]);
        let before = decode(&visible[..cursor.min(visible.len())]);
        let text =
            format!("{before}{marker}{FAKE_CURSOR_START}{at_cursor}{FAKE_CURSOR_END}{after}");
        let padding = pad(0.0, available - vw(&text)?)?;
        Ok(format!("{}{text}{padding}", self.prompt))
    }
}

type Callback<T> = RefCell<Option<Rc<dyn Fn(T)>>>;

/// `new Input()` with its `onSubmit` and `onEscape`, as a component.
pub struct Field {
    inner: RefCell<Input>,
    pub on_submit: Callback<String>,
    pub on_escape: Callback<()>,
}

impl Field {
    pub fn new() -> Rc<Field> {
        Rc::new(Field {
            inner: RefCell::new(Input::new()),
            on_submit: RefCell::new(None),
            on_escape: RefCell::new(None),
        })
    }

    pub fn get_value(&self) -> String {
        decode(&self.inner.borrow().value)
    }

    /// `setValue(value)`: the cursor stays where it was, within the new value.
    pub fn set_value(&self, value: &str) {
        let mut input = self.inner.borrow_mut();
        input.value = value.encode_utf16().collect();
        input.cursor = input.cursor.min(input.value.len());
    }
}

impl crate::tui::Component for Field {
    fn render(&self, width: f64) -> Vec<String> {
        // INFALLIBLE: the prompt and value are strings, so widths and truncation cannot fail.
        vec![self.inner.borrow_mut().render(width).unwrap_or_default()]
    }

    fn accepts_input(&self) -> bool {
        true
    }

    fn handle_input(&self, data: &[u16]) {
        let mut signals = Vec::new();
        let _ = self.inner.borrow_mut().handle_input(data, &mut signals);
        for signal in signals {
            match signal {
                InputSignal::Submit(value) => {
                    let callback = self.on_submit.borrow().clone();
                    if let Some(f) = callback {
                        f(decode(&value));
                    }
                }
                InputSignal::Escape => {
                    let callback = self.on_escape.borrow().clone();
                    if let Some(f) = callback {
                        f(());
                    }
                }
            }
        }
    }

    fn set_focused(&self, focused: bool) {
        self.inner.borrow_mut().focused = focused;
    }
}
