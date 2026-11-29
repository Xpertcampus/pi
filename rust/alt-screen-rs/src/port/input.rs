//! `Input` (`components/input.ts`), which the search box is built on. Shared with list-input-rs: copied from
//! rust/list-input-rs/src/port.rs (gated), trimmed to what the search box calls; keybindings are the defaults.
//!
//! Typed text reaches `Input` one UTF-16 code unit at a time, so its value is code units. Where a string goes to the
//! `utils.ts` ports (`String`), a lone surrogate becomes a stand-in code point with the same properties, and
//! `encode` turns it back.

use unicode_segmentation::UnicodeSegmentation;

use super::utils::{js_max, slice, spaces, truncate_to_width, width_of};
use super::{Style, editor, keys, styled};
use crate::js;
use crate::utf16::index_of;

/// U+E01F0..U+E09EF stand for the lone surrogates U+D800..U+DFFF.
const STAND_IN: u32 = 0xE01F0;

fn is_stand_in(c: char) -> bool {
    (STAND_IN..STAND_IN + 0x800).contains(&(c as u32))
}

fn decode(units: &[u16]) -> String {
    char::decode_utf16(units.iter().copied())
        .map(|r| {
            r.unwrap_or_else(|e| {
                char::from_u32(STAND_IN + u32::from(e.unpaired_surrogate() - 0xD800))
                    .unwrap_or('\u{FFFD}')
            })
        })
        .collect()
}

fn encode(s: &str) -> Vec<u16> {
    let mut out = Vec::with_capacity(s.len());
    for c in s.chars() {
        if is_stand_in(c) {
            out.push((c as u32 - STAND_IN) as u16 + 0xD800);
        } else {
            out.extend_from_slice(c.encode_utf16(&mut [0; 2]));
        }
    }
    out
}

/// JS `s.length`.
fn len16(s: &str) -> usize {
    s.chars()
        .map(|c| if is_stand_in(c) { 1 } else { c.len_utf16() })
        .sum()
}

fn vw(s: &str) -> Result<f64, String> {
    Ok(width_of(s))
}

fn truncate(s: &str, max: f64, ellipsis: &str) -> Result<String, String> {
    truncate_to_width(s.into(), max, Some(ellipsis.into()), None)
}

/// `" ".repeat(Math.max(min, n))`.
fn pad(min: f64, n: f64) -> Result<String, String> {
    spaces(js_max(min, n))
}

/// The UTF-16 lengths of the graphemes of `units` (`Intl.Segmenter`, grapheme granularity).
fn graphemes(units: &[u16]) -> Vec<usize> {
    decode(units).graphemes(true).map(len16).collect()
}

// ---- keybindings (`keybindings.ts`, the defaults) -------------------------------------------------------------------

fn default_keys(id: &str) -> &'static [&'static str] {
    match id {
        "tui.editor.cursorLeft" => &["left", "ctrl+b"],
        "tui.editor.cursorRight" => &["right", "ctrl+f"],
        "tui.editor.cursorWordLeft" => &["alt+left", "ctrl+left", "alt+b"],
        "tui.editor.cursorWordRight" => &["alt+right", "ctrl+right", "alt+f"],
        "tui.editor.cursorLineStart" => &["home", "ctrl+a"],
        "tui.editor.cursorLineEnd" => &["end", "ctrl+e"],
        "tui.editor.deleteCharBackward" => &["backspace"],
        "tui.editor.deleteCharForward" => &["delete", "ctrl+d"],
        "tui.editor.deleteWordBackward" => &["ctrl+w", "alt+backspace"],
        "tui.editor.deleteWordForward" => &["alt+d", "alt+delete"],
        "tui.editor.deleteToLineStart" => &["ctrl+u"],
        "tui.editor.deleteToLineEnd" => &["ctrl+k"],
        "tui.editor.yank" => &["ctrl+y"],
        "tui.editor.yankPop" => &["alt+y"],
        "tui.editor.undo" => &["ctrl+-"],
        "tui.input.submit" | "tui.select.confirm" => &["enter"],
        "tui.select.up" => &["up"],
        "tui.select.down" => &["down"],
        "tui.select.pageUp" => &["pageUp"],
        "tui.select.pageDown" => &["pageDown"],
        "tui.select.cancel" => &["escape", "ctrl+c"],
        _ => &[],
    }
}

/// `getKeybindings().matches(data, id)`.
fn kb(data: &str, id: &str) -> Result<bool, String> {
    Ok(default_keys(id).iter().any(|key| {
        keys::parse_key_id(key)
            .is_some_and(|(key, modifier)| keys::matches_key_str(data, &key, modifier))
    }))
}

// ---- Input (`components/input.ts`) ---------------------------------------------------------------------------------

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

pub(crate) struct Input {
    value: Vec<u16>,
    cursor: usize,
    prompt: String,
    placeholder: String,
    placeholder_style: Style,
    focused: bool,
    paste: Vec<u16>,
    in_paste: bool,
    kill_ring: editor::KillRing,
    last: Last,
    undo: Vec<(Vec<u16>, usize)>,
}

impl Input {
    /// `new Input(options)`, with no default for the prompt (the search box passes one).
    pub(crate) fn new(prompt: &str, placeholder: &str, placeholder_style: Style) -> Input {
        Input {
            value: Vec::new(),
            cursor: 0,
            prompt: prompt.into(),
            placeholder: placeholder.into(),
            placeholder_style,
            focused: false,
            paste: Vec::new(),
            in_paste: false,
            kill_ring: editor::KillRing::default(),
            last: Last::None,
            undo: Vec::new(),
        }
    }

    /// `getValue()`.
    pub(crate) fn value(&self) -> String {
        decode(&self.value)
    }

    pub(crate) fn set_focused(&mut self, focused: bool) {
        self.focused = focused;
    }

    /// `handleInput`; the search box sets no `onSubmit` or `onEscape`, so enter and escape change nothing.
    pub(crate) fn handle_input(&mut self, data: &[u16]) -> Result<(), String> {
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
                    self.handle_input(&remaining)?;
                }
            }
            return Ok(());
        }
        let key = decode(&data);
        if kb(&key, "tui.select.cancel")? {
            // `onEscape` is unset.
        } else if kb(&key, "tui.editor.undo")? {
            if let Some((value, cursor)) = self.undo.pop() {
                (self.value, self.cursor, self.last) = (value, cursor, Last::None);
            }
        } else if kb(&key, "tui.input.submit")? || key == "\n" {
            // `onSubmit` is unset.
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
        if editor::is_ws(ch) || self.last != Last::TypeWord {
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
        let at = self.cursor as f64;
        let to = if backward {
            editor::find_word_backward(&self.value, at, None)?
        } else {
            editor::find_word_forward(&self.value, at, None)?
        };
        self.cursor = (to.max(0.0) as usize).min(self.value.len());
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

    pub(crate) fn render(&mut self, width: f64) -> Result<String, String> {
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
                styled(style, at_cursor),
                styled(style, after)
            );
            let padding = pad(0.0, available - vw(&text)?)?;
            return Ok(format!("{}{text}{padding}", self.prompt));
        }
        let value = decode(&self.value);
        let total = vw(&value)?;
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
                let visible = slice(&value, start, scroll, true).0;
                let before = slice(&value, start, js_max(0.0, cursor_col - start), true).0;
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
