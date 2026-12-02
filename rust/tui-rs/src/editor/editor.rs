//! The port of `Editor` (`packages/tui/src/components/editor.ts`), line for line. Text is UTF-16 code units, as
//! typed text reaches the editor one code unit at a time. Callbacks and provider calls become events; the async
//! autocomplete flow (debounce timer, promise chains) is modelled by `Async`, which the wrapper drives.

use serde_json::{Value, json};

use super::select_list::{SelectList, SelectTheme, Signal, at};
use super::text::{self, Seg, is_ws, trim, trim_start};
use super::utils::{js_max, js_min};
use super::words::{self, KillRing};
use super::{
    Event, Provider, Wrap, decode, handled, kb, keys, mk, mouse_is, mouse_num, out16, repeat, vw,
    with_focus,
};
use crate::utf16::index_of;

const CURSOR_MARKER: &str = "\x1b_pi:c\x07";
const PASTE_START: &[u16] = &[0x1b, 0x5b, 0x32, 0x30, 0x30, 0x7e];
const PASTE_END: &[u16] = &[0x1b, 0x5b, 0x32, 0x30, 0x31, 0x7e];
const NL: u16 = 10;

fn fake_cursor(s: &str) -> String {
    format!("\x1b_pi:fc\x07{s}\x1b_pi:/fc\x07")
}

fn u(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn split_lines(t: &[u16]) -> Vec<Vec<u16>> {
    t.split(|&c| c == NL).map(<[u16]>::to_vec).collect()
}

fn join_lines(lines: &[Vec<u16>]) -> Vec<u16> {
    lines.join(&NL)
}

/// `text.replace(/\r\n/g, "\n").replace(/\r/g, "\n").replace(/\t/g, "    ")`.
fn normalize(t: &[u16]) -> Vec<u16> {
    let mut out = Vec::with_capacity(t.len());
    let mut i = 0;
    while i < t.len() {
        match t[i] {
            0x0d => {
                out.push(NL);
                if t.get(i + 1) == Some(&NL) {
                    i += 1;
                }
            }
            0x09 => out.extend_from_slice(&[0x20; 4]),
            c => out.push(c),
        }
        i += 1;
    }
    out
}

#[derive(Clone, Copy, PartialEq)]
enum Last {
    None,
    Kill,
    Yank,
    TypeWord,
}

#[derive(Clone, Copy, PartialEq)]
enum Ac {
    Regular,
    Force,
}

#[derive(PartialEq)]
enum Confirm {
    None,
    Applied,
    Submit,
}

#[derive(Clone)]
struct State {
    lines: Vec<Vec<u16>>,
    line: usize,
    col: usize,
}

struct Snapshot {
    state: State,
    pastes: Vec<(f64, Vec<u16>)>,
    counter: f64,
}

#[derive(Clone, Copy)]
struct Req {
    force: bool,
    explicit_tab: bool,
}

/// A request whose suggestions are awaited (`runAutocompleteRequest`).
struct InFlight {
    controller: u64,
    request_id: u64,
    text: Vec<u16>,
    line: usize,
    col: usize,
    req: Req,
    answer: Option<(Vec<u16>, Value)>,
    resolved: bool,
    aborted: bool,
}

/// The editor's pending async work: the debounce timer, the newest promise chain still before its token check,
/// and the request in flight. Older chains only return at their token check, so they are not kept.
#[derive(Default)]
pub struct Async {
    pub now: f64,
    next_id: u64,
    timer: Option<(u64, f64, u64, bool, bool)>,
    waiting: Option<(u64, bool, bool)>,
    inflight: Option<InFlight>,
}

#[derive(Clone, Copy)]
struct VisualLine {
    logical: usize,
    start: usize,
    len: usize,
}

struct LayoutLine {
    line: usize,
    start: usize,
    end: usize,
    cursor: Option<usize>,
}

pub struct Editor {
    st: State,
    pub focused: bool,
    padding_x: f64,
    last_width: f64,
    rendered_visible: usize,
    rendered_ac_height: usize,
    scroll: f64,
    pub border: Wrap,
    select_theme: SelectTheme,
    provider: Option<Box<dyn Provider>>,
    triggers: Vec<u16>,
    ac_list: Option<SelectList>,
    ac_state: Option<Ac>,
    ac_prefix: Vec<u16>,
    ac_max_visible: f64,
    ac_abort: Option<u64>,
    start_token: u64,
    request_id: u64,
    pub asy: Async,
    pastes: Vec<(f64, Vec<u16>)>,
    counter: f64,
    paste_buffer: Vec<u16>,
    in_paste: bool,
    history: Vec<Vec<u16>>,
    history_index: isize,
    history_draft: Option<State>,
    kill_ring: KillRing,
    last: Last,
    jump: Option<bool>,
    preferred: Option<i64>,
    snapped: Option<usize>,
    undo_stack: Vec<Snapshot>,
    pub disable_submit: bool,
    pub rows: f64,
    pub events: Vec<Event>,
}

/// `Number.isFinite(n) ? clamp(Math.floor(n)) : fallback`.
fn finite_or(n: f64, fallback: f64, clamp: impl Fn(f64) -> f64) -> f64 {
    if n.is_finite() {
        clamp(n.floor())
    } else {
        fallback
    }
}

fn padding_of(n: f64) -> f64 {
    finite_or(n, 0.0, |p| p.max(0.0))
}

fn max_visible_of(n: f64) -> f64 {
    finite_or(n, 5.0, |m| m.clamp(3.0, 20.0))
}

impl Editor {
    pub fn new(
        rows: f64,
        border: Wrap,
        select_theme: SelectTheme,
        padding_x: f64,
        max_visible: f64,
    ) -> Editor {
        Editor {
            st: State {
                lines: vec![Vec::new()],
                line: 0,
                col: 0,
            },
            focused: false,
            padding_x: padding_of(padding_x),
            last_width: 80.0,
            rendered_visible: 1,
            rendered_ac_height: 0,
            scroll: 0.0,
            border,
            select_theme,
            provider: None,
            triggers: u("@#"),
            ac_list: None,
            ac_state: None,
            ac_prefix: Vec::new(),
            ac_max_visible: max_visible_of(max_visible),
            ac_abort: None,
            start_token: 0,
            request_id: 0,
            asy: Async::default(),
            pastes: Vec::new(),
            counter: 0.0,
            paste_buffer: Vec::new(),
            in_paste: false,
            history: Vec::new(),
            history_index: -1,
            history_draft: None,
            kill_ring: KillRing::default(),
            last: Last::None,
            jump: None,
            preferred: None,
            snapped: None,
            undo_stack: Vec::new(),
            disable_submit: false,
            rows,
            events: Vec::new(),
        }
    }

    // ---- callbacks and helpers ----

    fn change(&mut self) {
        let t = self.text();
        self.events.push(vec![json!("change"), out16(&t)]);
    }

    fn request_render(&mut self) {
        self.events.push(vec![json!("requestRender")]);
    }

    pub fn text(&self) -> Vec<u16> {
        join_lines(&self.st.lines)
    }

    fn cur(&self) -> &[u16] {
        self.st.lines.get(self.st.line).map_or(&[], Vec::as_slice)
    }

    fn before_cursor(&self) -> Vec<u16> {
        let line = self.cur();
        line[..self.st.col.min(line.len())].to_vec()
    }

    fn ids(&self) -> Vec<f64> {
        self.pastes.iter().map(|p| p.0).collect()
    }

    fn graphemes(&self, t: &[u16]) -> Vec<Seg> {
        text::with_markers(t, text::graphemes(t), &self.ids())
    }

    fn words(&self, t: &[u16]) -> Vec<words::Segment> {
        text::word_segments(t, text::with_markers(t, text::word_segs(t), &self.ids()))
    }

    fn paste_set(&mut self, id: f64, content: Vec<u16>) {
        match self.pastes.iter_mut().find(|p| p.0 == id) {
            Some(p) => p.1 = content,
            None => self.pastes.push((id, content)),
        }
    }

    // ---- getters and setters ----

    pub fn padding(&self) -> f64 {
        self.padding_x
    }

    pub fn set_padding_x(&mut self, padding: f64) {
        let p = padding_of(padding);
        if p != self.padding_x {
            self.padding_x = p;
            self.request_render();
        }
    }

    pub fn max_visible(&self) -> f64 {
        self.ac_max_visible
    }

    pub fn set_max_visible(&mut self, n: f64) {
        let m = max_visible_of(n);
        if m != self.ac_max_visible {
            self.ac_max_visible = m;
            self.request_render();
        }
    }

    /// The theme's colours as they are now (the original's theme functions read the current theme on each call).
    pub fn set_select_theme(&mut self, theme: SelectTheme) {
        if let Some(list) = &mut self.ac_list {
            list.theme = theme.clone();
        }
        self.select_theme = theme;
    }

    /// The async work the event loop must run: a request chain waiting for its promise reactions, and the
    /// debounce timer (`id`, `due`).
    pub fn pending_work(&self) -> (bool, Option<(u64, f64)>) {
        (
            self.asy.waiting.is_some() || self.asy.inflight.as_ref().is_some_and(|f| f.resolved),
            self.asy.timer.map(|(id, due, ..)| (id, due)),
        )
    }

    pub fn set_provider(&mut self, provider: Box<dyn Provider>) {
        self.cancel_autocomplete();
        let mut next = u("@#");
        for c in &provider.triggers() {
            if let [ch] = c.as_slice()
                && *ch != 0x2f
                && !text::is_space(*ch)
                && !next.contains(ch)
            {
                next.push(*ch);
            }
        }
        self.triggers = next;
        self.provider = Some(provider);
    }

    pub fn add_to_history(&mut self, t: &[u16]) {
        let trimmed = trim(t).to_vec();
        if trimmed.is_empty() {
            return;
        }
        self.history.retain(|h| *h != trimmed);
        self.history.insert(0, trimmed);
        self.history.truncate(100);
    }

    pub fn lines(&self) -> &[Vec<u16>] {
        &self.st.lines
    }

    pub fn cursor(&self) -> (usize, usize) {
        (self.st.line, self.st.col)
    }

    /// `scrollOffset`: the layout lines hidden above the visible ones (what the top border reports).
    pub fn scroll_offset(&self) -> f64 {
        self.scroll
    }

    pub fn showing_autocomplete(&self) -> bool {
        self.ac_state.is_some()
    }

    pub fn expanded_text(&self) -> Vec<u16> {
        self.expand(&self.text())
    }

    fn expand(&self, t: &[u16]) -> Vec<u16> {
        let mut result = t.to_vec();
        for (id, content) in &self.pastes {
            let id = u(&super::js::number_to_string(*id));
            let mut out = Vec::with_capacity(result.len());
            let mut i = 0;
            while i < result.len() {
                match text::marker_at(&result, i) {
                    Some((end, (a, b), _)) if result[a..b] == id[..] => {
                        out.extend_from_slice(content);
                        i = end;
                    }
                    _ => {
                        out.push(result[i]);
                        i += 1;
                    }
                }
            }
            result = out;
        }
        result
    }

    pub fn set_text(&mut self, t: &[u16]) {
        self.cancel_autocomplete();
        self.last = Last::None;
        self.exit_history();
        let normalized = normalize(t);
        if self.text() != normalized {
            self.push_undo();
        }
        self.pastes.clear();
        self.counter = 0.0;
        self.set_text_internal(&normalized, false);
    }

    pub fn insert_text_at_cursor(&mut self, t: &[u16]) {
        if t.is_empty() {
            return;
        }
        self.cancel_autocomplete();
        self.push_undo();
        self.last = Last::None;
        self.exit_history();
        self.insert_internal(t);
    }

    // ---- history ----

    fn is_empty(&self) -> bool {
        self.st.lines.len() == 1 && self.st.lines[0].is_empty()
    }

    fn on_first_visual_line(&self) -> Result<bool, String> {
        let vls = self.visual_lines(self.last_width)?;
        Ok(self.find_current(&vls) == 0)
    }

    fn on_last_visual_line(&self) -> Result<bool, String> {
        let vls = self.visual_lines(self.last_width)?;
        Ok(self.find_current(&vls) + 1 == vls.len())
    }

    fn navigate_history(&mut self, direction: isize) {
        self.last = Last::None;
        if self.history.is_empty() {
            return;
        }
        let new = self.history_index - direction;
        if new < -1 || new >= self.history.len() as isize {
            return;
        }
        if self.history_index == -1 && new >= 0 {
            self.push_undo();
            self.history_draft = Some(self.st.clone());
        }
        self.history_index = new;
        if new == -1 {
            match self.history_draft.take() {
                Some(draft) => {
                    self.st = draft;
                    self.preferred = None;
                    self.snapped = None;
                    self.scroll = 0.0;
                    self.change();
                }
                None => self.set_text_internal(&[], false),
            }
        } else {
            let t = self.history[new as usize].clone();
            self.set_text_internal(&t, direction == -1);
        }
    }

    fn exit_history(&mut self) {
        self.history_index = -1;
        self.history_draft = None;
    }

    fn set_text_internal(&mut self, t: &[u16], start: bool) {
        self.st.lines = split_lines(t);
        self.st.line = if start { 0 } else { self.st.lines.len() - 1 };
        let col = if start { 0 } else { self.cur().len() };
        self.set_cursor_col(col);
        self.scroll = 0.0;
        self.change();
    }

    // ---- render ----

    fn border_line(&self, arrow: char, hidden: f64, width: f64) -> Result<String, String> {
        let border = if hidden > 0.0 {
            scroll_border(arrow, hidden, width)?
        } else {
            repeat("─", width)?
        };
        Ok(self.border.apply(&border))
    }

    pub fn render(&mut self, width: f64) -> Result<Vec<String>, String> {
        let max_padding = js_max(0.0, ((width - 1.0) / 2.0).floor());
        let padding_x = js_min(self.padding_x, max_padding);
        let content_width = js_max(1.0, width - padding_x * 2.0);
        let truthy_padding = padding_x != 0.0 && !padding_x.is_nan();
        let layout_width = js_max(1.0, content_width - if truthy_padding { 0.0 } else { 1.0 });
        self.last_width = layout_width;
        let layout = self.layout_text(layout_width)?;
        let max_lines = js_max(5.0, (self.rows * 0.3).floor());
        let cursor_index = layout.iter().position(|l| l.cursor.is_some()).unwrap_or(0) as f64;
        if cursor_index < self.scroll {
            self.scroll = cursor_index;
        } else if cursor_index >= self.scroll + max_lines {
            self.scroll = cursor_index - max_lines + 1.0;
        }
        let max_scroll = js_max(0.0, layout.len() as f64 - max_lines);
        self.scroll = js_max(0.0, js_min(self.scroll, max_scroll));
        let (from, to) = slice_range(layout.len(), self.scroll, self.scroll + max_lines);
        let visible = &layout[from..to.max(from)];
        self.rendered_visible = visible.len();
        let pad = repeat(" ", padding_x)?;
        let mut result = vec![self.border_line('↑', self.scroll, width)?];
        for l in visible {
            let t = &self.st.lines.get(l.line).map_or(&[][..], Vec::as_slice)[l.start..l.end];
            let mut line_width = vw(t)?;
            let mut in_padding = false;
            let display = match l.cursor {
                Some(pos) => {
                    let marker = if self.focused { CURSOR_MARKER } else { "" };
                    let (before, after) = t.split_at(pos.min(t.len()));
                    if after.is_empty() {
                        line_width += 1.0;
                        in_padding = line_width > content_width && padding_x > 0.0;
                        format!("{}{marker}{}", decode(before), fake_cursor(" "))
                    } else {
                        let n = self.graphemes(after).first().map_or(0, |g| g.len);
                        format!(
                            "{}{marker}{}{}",
                            decode(before),
                            fake_cursor(&decode(&after[..n])),
                            decode(&after[n..])
                        )
                    }
                }
                None => decode(t),
            };
            let padding = repeat(" ", js_max(0.0, content_width - line_width))?;
            let right = if in_padding {
                pad.get(1..).unwrap_or("")
            } else {
                &pad
            };
            result.push(format!("{pad}{display}{padding}{right}"));
        }
        let below = layout.len() as f64 - (self.scroll + visible.len() as f64);
        result.push(self.border_line('↓', below, width)?);
        self.rendered_ac_height = 0;
        if let (Some(_), Some(list)) = (self.ac_state, &self.ac_list) {
            let lines = list.render(content_width)?;
            self.rendered_ac_height = lines.len();
            for line in lines {
                let padding = repeat(" ", js_max(0.0, content_width - vw(&super::encode(&line))?))?;
                result.push(format!("{pad}{line}{padding}{pad}"));
            }
        }
        Ok(result)
    }

    fn layout_text(&self, width: f64) -> Result<Vec<LayoutLine>, String> {
        if self.is_empty() {
            return Ok(vec![LayoutLine {
                line: 0,
                start: 0,
                end: 0,
                cursor: Some(0),
            }]);
        }
        let mut out = Vec::new();
        for (i, line) in self.st.lines.iter().enumerate() {
            let current = i == self.st.line;
            if vw(line)? <= width {
                out.push(LayoutLine {
                    line: i,
                    start: 0,
                    end: line.len(),
                    cursor: current.then_some(self.st.col),
                });
                continue;
            }
            let chunks = text::word_wrap_line(line, width, &self.graphemes(line))?;
            let last = chunks.len() - 1;
            for (k, &(start, end)) in chunks.iter().enumerate() {
                let pos = self.st.col;
                let cursor = if !current {
                    None
                } else if k == last {
                    (pos >= start).then(|| pos - start)
                } else {
                    (pos >= start && pos < end).then(|| (pos - start).min(end - start))
                };
                out.push(LayoutLine {
                    line: i,
                    start,
                    end,
                    cursor,
                });
            }
        }
        Ok(out)
    }

    // ---- mouse ----

    pub fn handle_mouse(&mut self, event: &Value) -> Result<Option<Value>, String> {
        let y = mouse_num(event, "y");
        let start_row = (self.rendered_visible + 2) as f64;
        let ew = mouse_num(event, "width");
        let padding_x = js_min(self.padding_x, js_max(0.0, ((ew - 1.0) / 2.0).floor()));
        if self.ac_state.is_some()
            && self.ac_list.is_some()
            && y >= start_row
            && y < start_row + self.rendered_ac_height as f64
        {
            let mut e = event.clone();
            if let Value::Object(o) = &mut e {
                o.insert("x".into(), json!(mouse_num(event, "x") - padding_x));
                o.insert("y".into(), json!(y - start_row));
                o.insert("width".into(), json!(js_max(1.0, ew - padding_x * 2.0)));
                o.insert("height".into(), json!(self.rendered_ac_height));
            }
            let mut signals = Vec::new();
            let result = self
                .ac_list
                .as_mut()
                .and_then(|l| l.handle_mouse(&e, &mut signals));
            for s in signals {
                if let Signal::Select(item) = s {
                    self.on_select(&item)?;
                }
            }
            return Ok(with_focus(result));
        }
        if !mouse_is(event, "type", "click") || !mouse_is(event, "button", "left") {
            return Ok(None);
        }
        let focus = || handled(&[("focus", true)]);
        if y <= 0.0 || y > self.rendered_visible as f64 {
            return Ok(focus());
        }
        let vls = self.visual_lines(self.last_width)?;
        let index = self.scroll + y - 1.0;
        let Some(&vl) = at(&vls, index) else {
            return Ok(focus());
        };
        let line = self.st.lines.get(vl.logical).cloned().unwrap_or_default();
        let chunk = &line[vl.start..(vl.start + vl.len).min(line.len())];
        let target = js_max(0.0, mouse_num(event, "x") - padding_x);
        let (mut column, mut target_index, mut last_index) = (0.0, chunk.len(), 0);
        for g in self.graphemes(chunk) {
            let next = column + vw(&chunk[g.index..g.index + g.len])?;
            last_index = g.index;
            if target < next {
                target_index = g.index;
                break;
            }
            column = next;
        }
        let i = index as usize;
        let is_last = i + 1 == vls.len() || vls.get(i + 1).is_none_or(|n| n.logical != vl.logical);
        if !is_last && target_index == chunk.len() && !chunk.is_empty() {
            target_index = last_index;
        }
        self.st.line = vl.logical;
        self.set_cursor_col(vl.start + target_index);
        self.last = Last::None;
        self.exit_history();
        if self.ac_state.is_some() {
            self.update_autocomplete();
        }
        Ok(focus())
    }

    // ---- keys ----

    pub fn handle_input(&mut self, data: &[u16]) -> Result<(), String> {
        if let Some(forward) = self.jump {
            let key = decode(data);
            if kb(&key, "tui.editor.jumpForward")? || kb(&key, "tui.editor.jumpBackward")? {
                self.jump = None;
                return Ok(());
            }
            let printable = keys::decode_printable_key(&key)?.or_else(|| {
                data.first()
                    .is_some_and(|&c| c >= 32)
                    .then(|| data.to_vec())
            });
            self.jump = None;
            if let Some(p) = printable {
                self.jump_to_char(&p, forward);
                return Ok(());
            }
        }
        let mut data = data.to_vec();
        if let Some(i) = index_of(&data, PASTE_START, 0) {
            self.in_paste = true;
            self.paste_buffer.clear();
            data.drain(i..i + PASTE_START.len());
        }
        if self.in_paste {
            self.paste_buffer.extend_from_slice(&data);
            if let Some(end) = index_of(&self.paste_buffer, PASTE_END, 0) {
                let content = self.paste_buffer[..end].to_vec();
                if !content.is_empty() {
                    self.handle_paste(&content);
                }
                self.in_paste = false;
                let remaining = self.paste_buffer[end + PASTE_END.len()..].to_vec();
                self.paste_buffer.clear();
                if !remaining.is_empty() {
                    self.handle_input(&remaining)?;
                }
            }
            return Ok(());
        }
        let key = decode(&data);
        let k = |id: &str| kb(&key, id);
        if k("tui.input.copy")? {
            return Ok(());
        }
        if k("tui.editor.undo")? {
            self.undo();
            return Ok(());
        }
        if self.ac_state.is_some() && self.ac_list.is_some() {
            if k("tui.select.cancel")? {
                self.cancel_autocomplete();
                return Ok(());
            }
            if k("tui.select.up")?
                || k("tui.select.down")?
                || k("tui.select.pageUp")?
                || k("tui.select.pageDown")?
            {
                if let Some(list) = &mut self.ac_list {
                    list.handle_input(&key, &mut Vec::new())?;
                }
                return Ok(());
            }
            if k("tui.input.tab")? {
                if self.apply_selected()? {
                    self.change();
                }
                return Ok(());
            }
            if k("tui.select.confirm")? && self.confirm_autocomplete()? == Confirm::Applied {
                return Ok(());
            }
        }
        if k("tui.input.tab")? && self.ac_state.is_none() {
            self.handle_tab_completion();
            return Ok(());
        }
        if k("tui.editor.deleteToLineEnd")? {
            self.delete_to_end();
        } else if k("tui.editor.deleteToLineStart")? {
            self.delete_to_start();
        } else if k("tui.editor.deleteWordBackward")? {
            self.delete_word_backwards();
        } else if k("tui.editor.deleteWordForward")? {
            self.delete_word_forward();
        } else if k("tui.editor.deleteCharBackward")? || mk(&key, "shift+backspace") {
            self.handle_backspace();
        } else if k("tui.editor.deleteCharForward")? || mk(&key, "shift+delete") {
            self.handle_forward_delete();
        } else if k("tui.editor.yank")? {
            self.yank();
        } else if k("tui.editor.yankPop")? {
            self.yank_pop();
        } else if k("tui.editor.historyPrevious")? {
            self.cancel_autocomplete();
            self.navigate_history(-1);
        } else if k("tui.editor.historyNext")? {
            self.cancel_autocomplete();
            self.navigate_history(1);
        } else if k("tui.editor.cursorLineStart")? {
            self.move_to_line_start();
        } else if k("tui.editor.cursorLineEnd")? {
            self.move_to_line_end();
        } else if k("tui.editor.cursorWordLeft")? {
            self.move_word_backwards();
        } else if k("tui.editor.cursorWordRight")? {
            self.move_word_forwards();
        } else if k("tui.input.newLine")?
            || (data.first() == Some(&NL) && data.len() > 1)
            || data == u("\x1b\r")
            || data == u("\x1b[13;2~")
            || (data.len() > 1 && data.contains(&0x1b) && data.contains(&0x0d))
            || data == [NL]
        {
            if self.should_submit_on_backslash_enter(&key) {
                self.handle_backspace();
                self.submit_value();
            } else {
                self.add_new_line();
            }
        } else if k("tui.input.submit")? {
            if self.disable_submit {
                return Ok(());
            }
            let line = self.cur();
            if self.st.col > 0 && line.get(self.st.col - 1) == Some(&0x5c) {
                self.handle_backspace();
                self.add_new_line();
            } else {
                self.submit_value();
            }
        } else if k("tui.editor.cursorUp")? {
            if self.on_first_visual_line()?
                && (self.is_empty() || self.history_index > -1 || self.st.col == 0)
            {
                self.navigate_history(-1);
            } else if self.on_first_visual_line()? {
                self.move_to_line_start();
            } else {
                self.move_cursor(-1, 0)?;
            }
        } else if k("tui.editor.cursorDown")? {
            if self.history_index > -1 && self.on_last_visual_line()? {
                self.navigate_history(1);
            } else if self.on_last_visual_line()? {
                self.move_to_line_end();
            } else {
                self.move_cursor(1, 0)?;
            }
        } else if k("tui.editor.cursorRight")? {
            self.move_cursor(0, 1)?;
        } else if k("tui.editor.cursorLeft")? {
            self.move_cursor(0, -1)?;
        } else if k("tui.editor.pageUp")? {
            self.page_scroll(-1.0)?;
        } else if k("tui.editor.pageDown")? {
            self.page_scroll(1.0)?;
        } else if k("tui.editor.jumpForward")? {
            self.jump = Some(true);
        } else if k("tui.editor.jumpBackward")? {
            self.jump = Some(false);
        } else if mk(&key, "shift+space") {
            self.insert_character(&[0x20]);
        } else if let Some(p) = keys::decode_printable_key(&key)? {
            self.insert_character(&p);
        } else if data.first().is_some_and(|&c| c >= 32) {
            self.insert_character(&data);
        }
        Ok(())
    }

    fn should_submit_on_backslash_enter(&self, key: &str) -> bool {
        if self.disable_submit || !mk(key, "enter") {
            return false;
        }
        let submit = super::default_keys("tui.input.submit");
        if !submit.contains(&"shift+enter") && !submit.contains(&"shift+return") {
            return false;
        }
        self.st.col > 0 && self.cur().get(self.st.col - 1) == Some(&0x5c)
    }

    // ---- editing ----

    fn insert_internal(&mut self, t: &[u16]) {
        if t.is_empty() {
            return;
        }
        let normalized = normalize(t);
        let inserted = split_lines(&normalized);
        let line = self.cur().to_vec();
        let (before, after) = line.split_at(self.st.col.min(line.len()));
        if let [single] = inserted.as_slice() {
            self.st.lines[self.st.line] = [before, single, after].concat();
            self.set_cursor_col(self.st.col + single.len());
        } else {
            let n = inserted.len();
            let mut lines = self.st.lines[..self.st.line].to_vec();
            lines.push([before, &inserted[0]].concat());
            lines.extend_from_slice(&inserted[1..n - 1]);
            lines.push([&inserted[n - 1][..], after].concat());
            lines.extend_from_slice(&self.st.lines[self.st.line + 1..]);
            self.st.lines = lines;
            self.st.line += n - 1;
            self.set_cursor_col(inserted[n - 1].len());
        }
        self.change();
    }

    fn insert_character(&mut self, ch: &[u16]) {
        self.exit_history();
        if is_ws(ch) || self.last != Last::TypeWord {
            self.push_undo();
        }
        self.last = Last::TypeWord;
        let col = self.st.col;
        let line = &mut self.st.lines[self.st.line];
        line.splice(col..col, ch.iter().copied());
        self.set_cursor_col(col + ch.len());
        self.change();
        if self.ac_state.is_some() {
            self.update_autocomplete();
            return;
        }
        let before = self.before_cursor();
        if ch == [0x2f] && self.at_start_of_message() {
            self.try_trigger();
        } else if let [c] = ch
            && self.triggers.contains(c)
        {
            if text::trigger_test(&before, &self.triggers) {
                self.try_trigger();
            }
        } else if (ch.iter().any(|&c| {
            (c < 0x80 && (c as u8).is_ascii_alphanumeric()) || matches!(c, 0x2e | 0x2d | 0x5f)
        }) || text::has_cjk(ch))
            && (self.slash_context(&before) || text::trigger_test(&before, &self.triggers))
        {
            self.try_trigger();
        }
    }

    fn handle_paste(&mut self, pasted: &[u16]) {
        self.cancel_autocomplete();
        self.exit_history();
        self.last = Last::None;
        self.push_undo();
        let decoded = decode_ctrl_csi_u(pasted);
        let mut filtered: Vec<u16> = normalize(&decoded)
            .into_iter()
            .filter(|&c| c == NL || c >= 32)
            .collect();
        if filtered
            .first()
            .is_some_and(|&c| matches!(c, 0x2f | 0x7e | 0x2e))
        {
            let col = self.st.col;
            let before = if col > 0 {
                self.cur().get(col - 1).copied()
            } else {
                None
            };
            if before.is_some_and(|c| c < 0x80 && ((c as u8).is_ascii_alphanumeric() || c == 0x5f))
            {
                filtered.insert(0, 0x20);
            }
        }
        let line_count = filtered.iter().filter(|&&c| c == NL).count() + 1;
        let total = filtered.len();
        if line_count > 10 || total > 1000 {
            self.counter += 1.0;
            let id = self.counter;
            self.paste_set(id, filtered);
            let id = super::js::number_to_string(id);
            let marker = if line_count > 10 {
                format!("[paste #{id} +{line_count} lines]")
            } else {
                format!("[paste #{id} {total} chars]")
            };
            self.insert_internal(&u(&marker));
            return;
        }
        self.insert_internal(&filtered);
    }

    fn add_new_line(&mut self) {
        self.cancel_autocomplete();
        self.exit_history();
        self.last = Last::None;
        self.push_undo();
        let line = self.cur().to_vec();
        let (before, after) = line.split_at(self.st.col.min(line.len()));
        self.st.lines[self.st.line] = before.to_vec();
        self.st.lines.insert(self.st.line + 1, after.to_vec());
        self.st.line += 1;
        self.set_cursor_col(0);
        self.change();
    }

    fn submit_value(&mut self) {
        self.cancel_autocomplete();
        let result = trim(&self.expand(&self.text())).to_vec();
        self.st = State {
            lines: vec![Vec::new()],
            line: 0,
            col: 0,
        };
        self.pastes.clear();
        self.counter = 0.0;
        self.exit_history();
        self.scroll = 0.0;
        self.undo_stack.clear();
        self.last = Last::None;
        self.events.push(vec![json!("change"), json!("")]);
        self.events.push(vec![json!("submit"), out16(&result)]);
    }

    /// Merges the current line into the previous one (`cursorCol === 0`).
    fn join_previous(&mut self) {
        let line = self.st.lines.remove(self.st.line);
        self.st.line -= 1;
        let previous = self.st.lines[self.st.line].len();
        self.st.lines[self.st.line].extend_from_slice(&line);
        self.set_cursor_col(previous);
    }

    /// Merges the next line into the current one.
    fn join_next(&mut self) {
        let next = self.st.lines.remove(self.st.line + 1);
        self.st.lines[self.st.line].extend_from_slice(&next);
    }

    /// The re-trigger after a deletion (`handleBackspace` / `handleForwardDelete`).
    fn after_delete(&mut self) {
        self.change();
        if self.ac_state.is_some() {
            self.update_autocomplete();
            return;
        }
        let before = self.before_cursor();
        if self.slash_context(&before) || text::trigger_test(&before, &self.triggers) {
            self.try_trigger();
        }
    }

    fn handle_backspace(&mut self) {
        self.exit_history();
        self.last = Last::None;
        if self.st.col > 0 {
            self.push_undo();
            let col = self.st.col;
            let before = self.cur()[..col].to_vec();
            let graphemes = self.graphemes(&before);
            let last = graphemes.last().map_or((0, 1), |g| (g.index, g.len));
            let segment = &before[last.0..last.0 + last.1];
            if let Some((end, (a, b), _)) = text::marker_at(segment, 0)
                && end == segment.len()
            {
                let target = text::number(&segment[a..b]);
                self.pastes.retain(|p| p.0 != target);
                self.counter -= 1.0;
                let mut higher: Vec<f64> =
                    self.ids().into_iter().filter(|&id| id > target).collect();
                higher.sort_by(f64::total_cmp);
                for id in higher {
                    if let Some(content) =
                        self.pastes.iter().find(|p| p.0 == id).map(|p| p.1.clone())
                    {
                        self.paste_set(id - 1.0, content);
                    }
                    self.pastes.retain(|p| p.0 != id);
                }
                for line in &mut self.st.lines {
                    *line = renumber(line, target);
                }
            }
            let line = self.cur().to_vec();
            let cut = col - last.1;
            let (a, b) = (cut.min(line.len()), col.min(line.len()));
            self.st.lines[self.st.line] = [&line[..a], &line[b..]].concat();
            self.set_cursor_col(cut);
        } else if self.st.line > 0 {
            self.push_undo();
            self.join_previous();
        }
        self.after_delete();
    }

    fn set_cursor_col(&mut self, col: usize) {
        self.st.col = col;
        self.preferred = None;
        self.snapped = None;
    }

    fn move_to_visual_line(&mut self, vls: &[VisualLine], current: usize, target: usize) {
        let (Some(&cur), Some(&tgt)) = (vls.get(current), vls.get(target)) else {
            return;
        };
        let current_col = match self.snapped {
            Some(s) => {
                let i = find_visual_line_at(vls, cur.logical, s);
                s as i64 - vls[i].start as i64
            }
            None => self.st.col as i64 - cur.start as i64,
        };
        let max_col = |i: usize, vl: VisualLine| {
            let last = i + 1 == vls.len() || vls[i + 1].logical != vl.logical;
            if last {
                vl.len
            } else {
                vl.len.saturating_sub(1)
            }
        };
        let to = self.vertical_column(
            current_col,
            max_col(current, cur) as i64,
            max_col(target, tgt) as i64,
        );
        self.st.line = tgt.logical;
        let line = self.st.lines[tgt.logical].clone();
        // shortcut: JS would carry a negative column here; editor states never produce one.
        self.st.col = (tgt.start as i64 + to).clamp(0, line.len() as i64) as usize;
        for seg in self.graphemes(&line) {
            if seg.index > self.st.col {
                break;
            }
            if seg.len <= 1 {
                continue;
            }
            if self.st.col < seg.index + seg.len {
                if seg.index < tgt.start && target > current {
                    let seg_end = seg.index + seg.len;
                    let mut next = target + 1;
                    while next < vls.len()
                        && vls[next].logical == tgt.logical
                        && vls[next].start < seg_end
                    {
                        next += 1;
                    }
                    if next < vls.len() {
                        self.move_to_visual_line(vls, current, next);
                        return;
                    }
                }
                self.snapped = Some(self.st.col);
                self.st.col = seg.index;
                return;
            }
        }
        self.snapped = None;
    }

    /// `computeVerticalMoveColumn`: the sticky column decision table.
    fn vertical_column(&mut self, current: i64, source_max: i64, target_max: i64) -> i64 {
        let too_short = target_max < current;
        match self.preferred {
            Some(preferred) if current >= source_max => {
                if too_short || target_max < preferred {
                    target_max
                } else {
                    self.preferred = None;
                    preferred
                }
            }
            _ if too_short => {
                self.preferred = Some(current);
                target_max
            }
            _ => {
                self.preferred = None;
                current
            }
        }
    }

    fn move_to_line_start(&mut self) {
        self.last = Last::None;
        self.set_cursor_col(0);
    }

    fn move_to_line_end(&mut self) {
        self.last = Last::None;
        self.set_cursor_col(self.cur().len());
    }

    fn kill(&mut self, t: &[u16], prepend: bool, accumulate: bool) {
        self.kill_ring.push(t, prepend, accumulate);
        self.last = Last::Kill;
    }

    fn delete_to_start(&mut self) {
        self.exit_history();
        let acc = self.last == Last::Kill;
        if self.st.col > 0 {
            self.push_undo();
            let line = self.cur().to_vec();
            let col = self.st.col.min(line.len());
            self.kill(&line[..col], true, acc);
            self.st.lines[self.st.line] = line[col..].to_vec();
            self.set_cursor_col(0);
        } else if self.st.line > 0 {
            self.push_undo();
            self.kill(&[NL], true, acc);
            self.join_previous();
        }
        self.change();
    }

    fn delete_to_end(&mut self) {
        self.exit_history();
        let acc = self.last == Last::Kill;
        let line = self.cur().to_vec();
        if self.st.col < line.len() {
            self.push_undo();
            self.kill(&line[self.st.col..], false, acc);
            self.st.lines[self.st.line].truncate(self.st.col);
        } else if self.st.line + 1 < self.st.lines.len() {
            self.push_undo();
            self.kill(&[NL], false, acc);
            self.join_next();
        }
        self.change();
    }

    fn delete_word_backwards(&mut self) {
        self.exit_history();
        let was_kill = self.last == Last::Kill;
        if self.st.col == 0 {
            if self.st.line > 0 {
                self.push_undo();
                self.kill(&[NL], true, was_kill);
                self.join_previous();
            }
        } else {
            self.push_undo();
            let old = self.st.col;
            self.move_word_backwards();
            let from = self.st.col;
            let line = self.cur().to_vec();
            self.kill(&line[from..old], true, was_kill);
            self.st.lines[self.st.line] = [&line[..from], &line[old..]].concat();
            self.set_cursor_col(from);
        }
        self.change();
    }

    fn delete_word_forward(&mut self) {
        self.exit_history();
        let was_kill = self.last == Last::Kill;
        let len = self.cur().len();
        if self.st.col >= len {
            if self.st.line + 1 < self.st.lines.len() {
                self.push_undo();
                self.kill(&[NL], false, was_kill);
                self.join_next();
            }
        } else {
            self.push_undo();
            let old = self.st.col;
            self.move_word_forwards();
            let to = self.st.col;
            self.set_cursor_col(old);
            let line = self.cur().to_vec();
            self.kill(&line[old..to], false, was_kill);
            self.st.lines[self.st.line] = [&line[..old], &line[to..]].concat();
        }
        self.change();
    }

    fn handle_forward_delete(&mut self) {
        self.exit_history();
        self.last = Last::None;
        let line = self.cur().to_vec();
        if self.st.col < line.len() {
            self.push_undo();
            let after = &line[self.st.col..];
            let n = self.graphemes(after).first().map_or(1, |g| g.len);
            self.st.lines[self.st.line] = [
                &line[..self.st.col],
                &line[(self.st.col + n).min(line.len())..],
            ]
            .concat();
        } else if self.st.line + 1 < self.st.lines.len() {
            self.push_undo();
            self.join_next();
        }
        self.after_delete();
    }

    fn visual_lines(&self, width: f64) -> Result<Vec<VisualLine>, String> {
        let mut out = Vec::new();
        for (i, line) in self.st.lines.iter().enumerate() {
            if line.is_empty() || vw(line)? <= width {
                out.push(VisualLine {
                    logical: i,
                    start: 0,
                    len: line.len(),
                });
            } else {
                for (start, end) in text::word_wrap_line(line, width, &self.graphemes(line))? {
                    out.push(VisualLine {
                        logical: i,
                        start,
                        len: end - start,
                    });
                }
            }
        }
        Ok(out)
    }

    fn find_current(&self, vls: &[VisualLine]) -> usize {
        find_visual_line_at(vls, self.st.line, self.st.col)
    }

    fn move_cursor(&mut self, delta_line: isize, delta_col: isize) -> Result<(), String> {
        self.last = Last::None;
        let vls = self.visual_lines(self.last_width)?;
        let current = self.find_current(&vls);
        if delta_line != 0 {
            let target = current as isize + delta_line;
            if target >= 0 && (target as usize) < vls.len() {
                self.move_to_visual_line(&vls, current, target as usize);
            }
        }
        let line = self.cur().to_vec();
        if delta_col > 0 {
            if self.st.col < line.len() {
                let n = self
                    .graphemes(&line[self.st.col..])
                    .first()
                    .map_or(1, |g| g.len);
                self.set_cursor_col(self.st.col + n);
            } else if self.st.line + 1 < self.st.lines.len() {
                self.st.line += 1;
                self.set_cursor_col(0);
            } else if let Some(vl) = vls.get(current) {
                self.preferred = Some(self.st.col as i64 - vl.start as i64);
            }
        } else if delta_col < 0 {
            if self.st.col > 0 {
                let n = self
                    .graphemes(&line[..self.st.col])
                    .last()
                    .map_or(1, |g| g.len);
                self.set_cursor_col(self.st.col - n);
            } else if self.st.line > 0 {
                self.st.line -= 1;
                self.set_cursor_col(self.cur().len());
            }
        }
        if self.ac_state.is_some() {
            self.update_autocomplete();
        }
        Ok(())
    }

    fn page_scroll(&mut self, direction: f64) -> Result<(), String> {
        self.last = Last::None;
        let page = js_max(5.0, (self.rows * 0.3).floor());
        let vls = self.visual_lines(self.last_width)?;
        let current = self.find_current(&vls);
        let target = js_max(
            0.0,
            js_min(vls.len() as f64 - 1.0, current as f64 + direction * page),
        );
        if target.is_finite() {
            self.move_to_visual_line(&vls, current, target as usize);
        }
        Ok(())
    }

    fn move_word_backwards(&mut self) {
        self.last = Last::None;
        if self.st.col == 0 {
            if self.st.line > 0 {
                self.st.line -= 1;
                self.set_cursor_col(self.cur().len());
            }
            return;
        }
        let before = self.before_cursor();
        let to = words::find_word_backward(self.st.col, self.words(&before), text::is_marker);
        self.set_cursor_col(to);
    }

    fn move_word_forwards(&mut self) {
        self.last = Last::None;
        let line = self.cur().to_vec();
        if self.st.col >= line.len() {
            if self.st.line + 1 < self.st.lines.len() {
                self.st.line += 1;
                self.set_cursor_col(0);
            }
            return;
        }
        let after = &line[self.st.col..];
        let to = words::find_word_forward(self.st.col, &self.words(after), text::is_marker);
        self.set_cursor_col(to);
    }

    fn yank(&mut self) {
        let Some(t) = self.kill_ring.peek().map(<[u16]>::to_vec) else {
            return;
        };
        self.push_undo();
        self.insert_yanked(&t);
        self.last = Last::Yank;
    }

    fn yank_pop(&mut self) {
        if self.last != Last::Yank || self.kill_ring.length() <= 1 {
            return;
        }
        self.push_undo();
        self.delete_yanked();
        self.kill_ring.rotate();
        let t = self
            .kill_ring
            .peek()
            .map(<[u16]>::to_vec)
            .unwrap_or_default();
        self.insert_yanked(&t);
        self.last = Last::Yank;
    }

    fn insert_yanked(&mut self, t: &[u16]) {
        self.exit_history();
        let parts = split_lines(t);
        let line = self.cur().to_vec();
        let (before, after) = line.split_at(self.st.col.min(line.len()));
        let n = parts.len();
        if n == 1 {
            self.st.lines[self.st.line] = [before, t, after].concat();
            self.set_cursor_col(self.st.col + t.len());
        } else {
            let at = self.st.line;
            self.st.lines[at] = [before, &parts[0]].concat();
            for (i, p) in parts[1..n - 1].iter().enumerate() {
                self.st.lines.insert(at + 1 + i, p.clone());
            }
            self.st
                .lines
                .insert(at + n - 1, [&parts[n - 1][..], after].concat());
            self.st.line = at + n - 1;
            self.set_cursor_col(parts[n - 1].len());
        }
        self.change();
    }

    fn delete_yanked(&mut self) {
        let Some(yanked) = self.kill_ring.peek().map(<[u16]>::to_vec) else {
            return;
        };
        let parts = split_lines(&yanked);
        // shortcut: JS slices from the end if the text shrank after the yank; yank-pop follows the yank directly.
        if parts.len() == 1 {
            let line = self.cur().to_vec();
            let from = self.st.col.saturating_sub(yanked.len());
            self.st.lines[self.st.line] =
                [&line[..from], &line[self.st.col.min(line.len())..]].concat();
            self.set_cursor_col(from);
        } else {
            let start_line = self.st.line + 1 - parts.len();
            let start_col = self.st.lines[start_line]
                .len()
                .saturating_sub(parts[0].len());
            let after = self.cur()[self.st.col..].to_vec();
            let merged = [&self.st.lines[start_line][..start_col], &after[..]].concat();
            self.st
                .lines
                .splice(start_line..start_line + parts.len(), [merged]);
            self.st.line = start_line;
            self.set_cursor_col(start_col);
        }
        self.change();
    }

    fn push_undo(&mut self) {
        self.undo_stack.push(Snapshot {
            state: self.st.clone(),
            pastes: self.pastes.clone(),
            counter: self.counter,
        });
    }

    fn undo(&mut self) {
        self.exit_history();
        let Some(s) = self.undo_stack.pop() else {
            return;
        };
        self.st = s.state;
        self.pastes = s.pastes;
        self.counter = s.counter;
        self.last = Last::None;
        self.preferred = None;
        self.change();
    }

    fn jump_to_char(&mut self, ch: &[u16], forward: bool) {
        self.last = Last::None;
        let n = self.st.lines.len() as isize;
        let mut i = self.st.line as isize;
        while i >= 0 && i < n {
            let line = &self.st.lines[i as usize];
            let current = i as usize == self.st.line;
            let found = if forward {
                let from = if current { self.st.col + 1 } else { 0 };
                index_of(line, ch, from.min(line.len()))
            } else {
                let from = if current {
                    self.st.col as isize - 1
                } else {
                    line.len() as isize
                };
                let from = from.clamp(0, line.len() as isize) as usize;
                (0..=from.min(line.len().saturating_sub(ch.len())))
                    .rev()
                    .find(|&p| line[p..].starts_with(ch))
            };
            if let Some(idx) = found {
                self.st.line = i as usize;
                self.set_cursor_col(idx);
                return;
            }
            i += if forward { 1 } else { -1 };
        }
    }

    // ---- autocomplete ----

    fn at_start_of_message(&self) -> bool {
        if self.st.line != 0 {
            return false;
        }
        let before = self.before_cursor();
        let t = trim(&before);
        t.is_empty() || t == [0x2f]
    }

    fn slash_context(&self, before: &[u16]) -> bool {
        self.st.line == 0 && trim_start(before).first() == Some(&0x2f)
    }

    fn slash_name_context(&self, before: &[u16]) -> bool {
        self.slash_context(before) && !trim_start(before).contains(&0x20)
    }

    fn on_select(&mut self, item: &Value) -> Result<(), String> {
        if self.provider.is_none() {
            return Ok(());
        }
        self.push_undo();
        self.last = Last::None;
        let prefix = self.ac_prefix.clone();
        self.apply_completion(item, &prefix)?;
        self.cancel_autocomplete();
        self.change();
        Ok(())
    }

    fn apply_completion(&mut self, item: &Value, prefix: &[u16]) -> Result<(), String> {
        let Some(p) = &self.provider else {
            return Ok(());
        };
        let (lines, line, col) =
            p.apply(&self.st.lines, self.st.line, self.st.col, item, prefix)?;
        self.st.lines = lines;
        self.st.line = line;
        self.set_cursor_col(col);
        Ok(())
    }

    fn try_trigger(&mut self) {
        self.request(false, false);
    }

    fn handle_tab_completion(&mut self) {
        if self.provider.is_none() {
            return;
        }
        let before = self.before_cursor();
        if self.slash_name_context(&before) {
            self.request(false, true);
        } else {
            self.request(true, true);
        }
    }

    fn request(&mut self, force: bool, explicit_tab: bool) {
        let Some(p) = &self.provider else {
            return;
        };
        if force && !p.should_trigger(&self.st.lines, self.st.line, self.st.col) {
            return;
        }
        self.cancel_request();
        self.start_token += 1;
        let token = self.start_token;
        if !explicit_tab && !force && text::trigger_test(&self.before_cursor(), &self.triggers) {
            self.asy.next_id += 1;
            self.asy.timer = Some((
                self.asy.next_id,
                self.asy.now + 20.0,
                token,
                force,
                explicit_tab,
            ));
            return;
        }
        self.asy.waiting = Some((token, force, explicit_tab));
    }

    /// Fires the debounce timer when it is due by `now`; false when there is none.
    pub fn fire_timer(&mut self) -> bool {
        match self.asy.timer.take() {
            Some((_, due, token, force, explicit_tab)) if due <= self.asy.now => {
                self.asy.waiting = Some((token, force, explicit_tab));
                true
            }
            t => {
                self.asy.timer = t;
                false
            }
        }
    }

    /// Settles a deferred `getSuggestions` promise.
    pub fn resolve(&mut self) {
        if let Some(f) = &mut self.asy.inflight {
            f.resolved = true;
        }
    }

    /// Runs the microtask queue dry: the request in flight once settled, then the newest chain at its token check.
    pub fn drain(&mut self) -> Result<(), String> {
        loop {
            if let Some(f) = &self.asy.inflight {
                if !f.resolved {
                    return Ok(());
                }
                if let Some(f) = self.asy.inflight.take() {
                    self.finish(f)?;
                }
                continue;
            }
            let Some((token, force, explicit_tab)) = self.asy.waiting.take() else {
                return Ok(());
            };
            if token == self.start_token
                && let Some(p) = &self.provider
            {
                self.asy.next_id += 1;
                let controller = self.asy.next_id;
                self.ac_abort = Some(controller);
                self.request_id += 1;
                let (answer, deferred) =
                    p.suggestions(&self.st.lines, self.st.line, self.st.col, force);
                self.asy.inflight = Some(InFlight {
                    controller,
                    request_id: self.request_id,
                    text: self.text(),
                    line: self.st.line,
                    col: self.st.col,
                    req: Req {
                        force,
                        explicit_tab,
                    },
                    answer,
                    resolved: !deferred,
                    aborted: false,
                });
            }
        }
    }

    fn finish(&mut self, f: InFlight) -> Result<(), String> {
        if f.aborted
            || f.request_id != self.request_id
            || self.text() != f.text
            || self.st.line != f.line
            || self.st.col != f.col
        {
            return Ok(());
        }
        self.ac_abort = None;
        let (prefix, items) = match f.answer {
            Some((prefix, Value::Array(items))) if !items.is_empty() => (prefix, items),
            _ => {
                self.cancel_autocomplete();
                self.request_render();
                return Ok(());
            }
        };
        if f.req.force && f.req.explicit_tab && items.len() == 1 {
            self.push_undo();
            self.last = Last::None;
            self.apply_completion(&items[0], &prefix)?;
            self.change();
            self.request_render();
            return Ok(());
        }
        let best = best_match(&items, &prefix)?;
        let layout = prefix.first() == Some(&0x2f);
        let mut list = SelectList::new(items, self.ac_max_visible, self.select_theme.clone());
        if layout {
            (list.min_primary, list.max_primary) = (Some(12.0), Some(32.0));
        }
        if let Some(best) = best {
            list.set_selected_index(best as f64);
        }
        self.ac_prefix = prefix;
        self.ac_list = Some(list);
        self.ac_state = Some(if f.req.force { Ac::Force } else { Ac::Regular });
        self.request_render();
        Ok(())
    }

    fn cancel_request(&mut self) {
        self.start_token += 1;
        self.asy.timer = None;
        if let Some(c) = self.ac_abort.take()
            && let Some(f) = &mut self.asy.inflight
            && f.controller == c
        {
            f.aborted = true;
        }
    }

    fn cancel_autocomplete(&mut self) {
        self.cancel_request();
        self.ac_state = None;
        self.ac_list = None;
        self.ac_prefix.clear();
    }

    fn confirm_autocomplete(&mut self) -> Result<Confirm, String> {
        let before = self.before_cursor();
        let submits = self.ac_prefix.first() == Some(&0x2f) && self.slash_name_context(&before);
        if !self.apply_selected()? {
            return Ok(Confirm::None);
        }
        if submits {
            return Ok(Confirm::Submit);
        }
        self.change();
        Ok(Confirm::Applied)
    }

    /// `confirmAutocomplete() === "applied"`, for the app's follow-up key.
    pub fn confirm_autocomplete_applied(&mut self) -> Result<bool, String> {
        Ok(self.confirm_autocomplete()? == Confirm::Applied)
    }

    fn apply_selected(&mut self) -> Result<bool, String> {
        if self.ac_state.is_none() || self.provider.is_none() {
            return Ok(false);
        }
        let Some(item) = self
            .ac_list
            .as_ref()
            .and_then(|l| at(&l.filtered, l.selected))
            .cloned()
        else {
            return Ok(false);
        };
        self.push_undo();
        self.last = Last::None;
        let prefix = self.ac_prefix.clone();
        self.apply_completion(&item, &prefix)?;
        self.cancel_autocomplete();
        Ok(true)
    }

    fn update_autocomplete(&mut self) {
        if let Some(state) = self.ac_state
            && self.provider.is_some()
        {
            self.request(state == Ac::Force, false);
        }
    }
}

/// `findVisualLineAt`.
fn find_visual_line_at(vls: &[VisualLine], line: usize, col: usize) -> usize {
    for (i, vl) in vls.iter().enumerate() {
        if vl.logical != line || col < vl.start {
            continue;
        }
        let offset = col - vl.start;
        let last = i + 1 == vls.len() || vls[i + 1].logical != vl.logical;
        if offset < vl.len || (last && offset == vl.len) {
            return i;
        }
    }
    vls.len().saturating_sub(1)
}

/// `getBestAutocompleteMatchIndex`: an exact `value`, else the first that starts with `prefix`.
fn best_match(items: &[Value], prefix: &[u16]) -> Result<Option<usize>, String> {
    if prefix.is_empty() {
        return Ok(None);
    }
    let mut first = None;
    for (i, item) in items.iter().enumerate() {
        let value = super::item_value(item)?;
        if value == prefix {
            return Ok(Some(i));
        }
        if first.is_none() && value.starts_with(prefix) {
            first = Some(i);
        }
    }
    Ok(first)
}

/// `createScrollBorder`.
fn scroll_border(arrow: char, hidden: f64, width: f64) -> Result<String, String> {
    let available = js_max(0.0, width);
    let n = super::js::number_to_string(hidden);
    let label = format!(" {arrow} {n} more ");
    let label_width = vw(&u(&label))?;
    if label_width + 2.0 <= available {
        let left = ((available - label_width) / 2.0).floor();
        return Ok(repeat("─", left)? + &label + &repeat("─", available - left - label_width)?);
    }
    let indicator = format!("─── {arrow} {n} more ");
    let remaining = available - vw(&u(&indicator))?;
    if remaining >= 0.0 {
        return Ok(indicator + &repeat("─", remaining)?);
    }
    let ellipsis = &"..."[..(available.trunc() as usize).min(3)];
    let width = available - ellipsis.len() as f64;
    Ok(super::utils::slice_by_column(indicator, 0.0, width, Some(true))? + ellipsis)
}

/// The UTF-16 range `slice(start, end)` takes of a list of `len` items.
fn slice_range(len: usize, start: f64, end: f64) -> (usize, usize) {
    let clamp = |x: f64| {
        let x = if x.is_nan() { 0.0 } else { x.trunc() };
        (if x < 0.0 {
            (len as f64 + x).max(0.0)
        } else {
            x.min(len as f64)
        }) as usize
    };
    (clamp(start), clamp(end))
}

/// `text.replace(/\x1b\[(\d+);5u/g, ...)`: Ctrl+letter CSI-u back to the control byte.
fn decode_ctrl_csi_u(t: &[u16]) -> Vec<u16> {
    let mut out = Vec::with_capacity(t.len());
    let mut i = 0;
    while i < t.len() {
        if t[i] == 0x1b && t.get(i + 1) == Some(&0x5b) {
            let n = t[i + 2..]
                .iter()
                .take_while(|c| (0x30..=0x39).contains(*c))
                .count();
            let end = i + 2 + n;
            if n > 0 && t.get(end..end + 3) == Some(&[0x3b, 0x35, 0x75][..]) {
                let cp = text::number(&t[i + 2..end]);
                match cp {
                    97.0..=122.0 => out.push(cp as u16 - 96),
                    65.0..=90.0 => out.push(cp as u16 - 64),
                    _ => out.extend_from_slice(&t[i..end + 3]),
                }
                i = end + 3;
                continue;
            }
        }
        out.push(t[i]);
        i += 1;
    }
    out
}

/// Renumbers the markers with an id above `target` down by one (`handleBackspace`).
fn renumber(line: &[u16], target: f64) -> Vec<u16> {
    let mut out = Vec::with_capacity(line.len());
    let mut last = 0;
    for (start, (end, (a, b), (c, d))) in text::markers(line) {
        let x = text::number(&line[a..b]);
        if x <= target {
            continue;
        }
        out.extend_from_slice(&line[last..start]);
        out.extend(u(&format!(
            "[paste #{}",
            super::js::number_to_string(x - 1.0)
        )));
        out.extend_from_slice(&line[c..d]);
        out.push(0x5d);
        last = end;
    }
    out.extend_from_slice(&line[last..]);
    out
}
