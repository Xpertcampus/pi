//! The Rust port of pi-tui's multi-line `Editor` (`components/editor.ts`, ADR-015), recorded through
//! `rust/editor-wrap/wrap.ts`. `editor-component.ts` is an interface only; `Editor` implements it. Keybindings are
//! the defaults. The wrapper's fake clock, microtask flushes and scripted autocomplete provider are ported here too.
//!
//! Typed text reaches the editor one UTF-16 code unit at a time, so text is code units. Where a string goes to the
//! `utils.ts` ports (`String`), a lone surrogate becomes a stand-in code point with the same properties
//! (unassigned, Default_Ignorable, Grapheme_Cluster_Break=Control: zero width and its own grapheme, as in V8), and
//! `encode` turns it back.

#![forbid(unsafe_code)]

mod editor;
mod keys;
mod select_list;
mod text;
mod utils;
mod words;

use serde_json::{Map, Value, json};

use crate::js;
use editor::Editor;
use select_list::SelectTheme;
use utils::{js_max, spaces};

pub type Event = Vec<Value>;

// ---- strings (shared with list-input-rs) ----------------------------------------------------------------------------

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

/// A string result: plain when well-formed, else its UTF-16 code units.
fn out16(units: &[u16]) -> Value {
    String::from_utf16(units).map_or_else(|_| json!(units), Value::String)
}

fn out(s: &str) -> Value {
    out16(&encode(s))
}

/// A string argument (plain or `$utf16`-marked).
fn text(v: Option<&Value>) -> Option<String> {
    v.and_then(js::string_units).map(|u| decode(&u))
}

fn units(v: Option<&Value>, what: &str) -> Result<Vec<u16>, String> {
    v.and_then(js::string_units)
        .ok_or_else(|| format!("TypeError: {what} is not a string"))
}

/// A field that is present and not `undefined`.
fn field<'a>(o: &'a Value, k: &str) -> Option<&'a Value> {
    o.get(k).filter(|v| !js::is_undefined(v))
}

/// `o?.k ?? fallback` on a number field.
fn num_or(o: Option<&Value>, k: &str, fallback: f64) -> f64 {
    o.and_then(|o| field(o, k))
        .filter(|v| !v.is_null())
        .map_or(fallback, |v| js::as_number(v).unwrap_or(f64::NAN))
}

fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => !s.is_empty(),
        Some(v) => !js::is_undefined(v) && js::as_number(v).is_none_or(|n| n != 0.0 && !n.is_nan()),
    }
}

fn vw(s: &[u16]) -> Result<f64, String> {
    utils::visible_width(decode(s))
}

fn vws(s: &str) -> Result<f64, String> {
    utils::visible_width(s.into())
}

fn truncate(s: &str, max: f64, ellipsis: &str) -> Result<String, String> {
    utils::truncate_to_width(s.into(), max, Some(ellipsis.into()), None)
}

/// `" ".repeat(Math.max(min, n))`.
fn pad(min: f64, n: f64) -> Result<String, String> {
    spaces(js_max(min, n))
}

/// `s.repeat(n)`, with its RangeErrors.
fn repeat(s: &str, n: f64) -> Result<String, String> {
    Ok(spaces(n)?.replace(' ', s))
}

/// `{ handled: true, ... }`.
fn handled(extra: &[(&str, bool)]) -> Option<Value> {
    let mut o = Map::new();
    o.insert("handled".into(), Value::Bool(true));
    for (k, v) in extra {
        o.insert((*k).into(), Value::Bool(*v));
    }
    Some(Value::Object(o))
}

/// `result ? { ...result, focus: true } : undefined`.
fn with_focus(result: Option<Value>) -> Option<Value> {
    result.map(|mut r| {
        if let Value::Object(o) = &mut r {
            o.insert("focus".into(), Value::Bool(true));
        }
        r
    })
}

fn mouse_is(event: &Value, key: &str, want: &str) -> bool {
    event.get(key).and_then(Value::as_str) == Some(want)
}

fn mouse_num(event: &Value, key: &str) -> f64 {
    event.get(key).and_then(js::as_number).unwrap_or(f64::NAN)
}

/// A theme function as data: `[before, after]` around the text.
#[derive(Default, Clone)]
struct Wrap(Option<(String, String)>);

impl Wrap {
    fn read(theme: Option<&Value>, key: &str) -> Wrap {
        Wrap::of(theme.and_then(|t| field(t, key)))
    }

    fn of(w: Option<&Value>) -> Wrap {
        let w = w.filter(|w| truthy(Some(w)));
        let part = |i| {
            w.and_then(|w| text(w.get(i)))
                .unwrap_or_else(|| "undefined".into())
        };
        Wrap(w.map(|_| (part(0), part(1))))
    }

    fn apply(&self, s: &str) -> String {
        match &self.0 {
            Some((a, b)) => format!("{a}{s}{b}"),
            None => s.to_string(),
        }
    }
}

// ---- keybindings (`keybindings.ts`, the defaults) -------------------------------------------------------------------

fn default_keys(id: &str) -> &'static [&'static str] {
    match id {
        "tui.editor.cursorUp" | "tui.select.up" => &["up"],
        "tui.editor.cursorDown" | "tui.select.down" => &["down"],
        "tui.editor.cursorLeft" => &["left", "ctrl+b"],
        "tui.editor.cursorRight" => &["right", "ctrl+f"],
        "tui.editor.cursorWordLeft" => &["alt+left", "ctrl+left", "alt+b"],
        "tui.editor.cursorWordRight" => &["alt+right", "ctrl+right", "alt+f"],
        "tui.editor.cursorLineStart" => &["home", "ctrl+a"],
        "tui.editor.cursorLineEnd" => &["end", "ctrl+e"],
        "tui.editor.jumpForward" => &["ctrl+]"],
        "tui.editor.jumpBackward" => &["ctrl+alt+]"],
        "tui.editor.pageUp" => &["pageUp", "ctrl+pageUp"],
        "tui.editor.pageDown" => &["pageDown", "ctrl+pageDown"],
        "tui.editor.deleteCharBackward" => &["backspace"],
        "tui.editor.deleteCharForward" => &["delete", "ctrl+d"],
        "tui.editor.deleteWordBackward" => &["ctrl+w", "alt+backspace"],
        "tui.editor.deleteWordForward" => &["alt+d", "alt+delete"],
        "tui.editor.deleteToLineStart" => &["ctrl+u"],
        "tui.editor.deleteToLineEnd" => &["ctrl+k"],
        "tui.editor.yank" => &["ctrl+y"],
        "tui.editor.yankPop" => &["alt+y"],
        "tui.editor.undo" => &["ctrl+-"],
        "tui.input.newLine" => &["shift+enter", "ctrl+j"],
        "tui.input.submit" | "tui.select.confirm" => &["enter"],
        "tui.input.tab" => &["tab"],
        "tui.input.copy" => &["ctrl+c"],
        "tui.select.pageUp" => &["pageUp"],
        "tui.select.pageDown" => &["pageDown"],
        "tui.select.cancel" => &["escape", "ctrl+c"],
        _ => &[],
    }
}

/// `matchesKey(data, key)`.
fn mk(data: &str, key: &str) -> bool {
    keys::parse_key_id(key)
        .is_some_and(|(key, modifier)| keys::matches_key_str(data, &key, modifier))
}

/// `getKeybindings().matches(data, id)`.
fn kb(data: &str, id: &str) -> Result<bool, String> {
    Ok(default_keys(id).iter().any(|key| mk(data, key)))
}

// ---- the scripted provider (`provider` in wrap.ts) ------------------------------------------------------------------

/// A scripted `AutocompleteProvider`.
pub struct Provider {
    triggers: Vec<Vec<u16>>,
    suggest: Vec<Value>,
    no_file: Option<Vec<Vec<u16>>>,
}

fn lines_out(lines: &[Vec<u16>]) -> Value {
    Value::Array(lines.iter().map(|l| out16(l)).collect())
}

/// `item.value`.
fn item_value(item: &Value) -> Result<Vec<u16>, String> {
    units(field(item, "value"), "item.value")
}

impl Provider {
    fn read(p: &Value) -> Provider {
        let list = |k| {
            field(p, k)
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(js::string_units).collect::<Vec<_>>())
        };
        Provider {
            triggers: list("triggerCharacters").unwrap_or_default(),
            suggest: field(p, "suggest")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
            no_file: list("noFileCompletion"),
        }
    }

    /// The text before and after the cursor, lines joined with "\n".
    fn around(lines: &[Vec<u16>], line: usize, col: usize) -> (Vec<u16>, Vec<u16>) {
        let cur = lines.get(line).map_or(&[][..], Vec::as_slice);
        let col = col.min(cur.len());
        let mut before = lines[..line.min(lines.len())].to_vec();
        before.push(cur[..col].to_vec());
        let mut after = vec![cur[col..].to_vec()];
        after.extend_from_slice(lines.get(line + 1..).unwrap_or_default());
        (before.join(&10), after.join(&10))
    }

    /// `getSuggestions`: the answer (`prefix`, `items`) and whether it is deferred.
    fn suggestions(
        &self,
        lines: &[Vec<u16>],
        line: usize,
        col: usize,
        force: bool,
        events: &mut Vec<Event>,
    ) -> (Option<(Vec<u16>, Value)>, bool) {
        events.push(vec![
            json!("getSuggestions"),
            lines_out(lines),
            json!(line),
            json!(col),
            json!(force),
        ]);
        let (before, after) = Provider::around(lines, line, col);
        let matches = |s: &Value, k: &str, want: &[u16]| {
            field(s, k).is_none_or(|v| js::string_units(v).is_some_and(|v| v == want))
        };
        let hit = self.suggest.iter().find(|s| {
            matches(s, "before", &before)
                && matches(s, "after", &after)
                && field(s, "force").is_none_or(|f| f.as_bool() == Some(force))
        });
        let answer = hit
            .and_then(|s| field(s, "result"))
            .filter(|r| truthy(Some(r)));
        let answer = answer.map(|r| {
            let prefix = field(r, "prefix")
                .and_then(js::string_units)
                .unwrap_or_default();
            (prefix, field(r, "items").cloned().unwrap_or(Value::Null))
        });
        (answer, hit.is_some_and(|s| truthy(field(s, "defer"))))
    }

    /// `applyCompletion`: `prefix` before the cursor becomes `item.value`.
    fn apply(
        &self,
        lines: &[Vec<u16>],
        line: usize,
        col: usize,
        item: &Value,
        prefix: &[u16],
        events: &mut Vec<Event>,
    ) -> Result<(Vec<Vec<u16>>, usize, usize), String> {
        let value = item_value(item)?;
        let cur = lines.get(line).cloned().unwrap_or_default();
        // `line.slice(0, cursorCol - prefix.length)`: a negative end counts from the end.
        let end = col as i64 - prefix.len() as i64;
        let from = if end < 0 {
            (cur.len() as i64 + end).max(0) as usize
        } else {
            (end as usize).min(cur.len())
        };
        let mut new_lines = lines.to_vec();
        new_lines[line] = [&cur[..from], &value, &cur[col.min(cur.len())..]].concat();
        // shortcut: a negative column (prefix longer than the column plus the value) is clamped to 0; no input has one.
        let new_col = (end + value.len() as i64).max(0) as usize;
        events.push(vec![
            json!("applyCompletion"),
            lines_out(lines),
            json!(line),
            json!(col),
            item.clone(),
            out16(prefix),
            json!(new_col),
        ]);
        Ok((new_lines, line, new_col))
    }

    /// `shouldTriggerFileCompletion`, or true when the provider has none.
    fn should_trigger(
        &self,
        lines: &[Vec<u16>],
        line: usize,
        col: usize,
        events: &mut Vec<Event>,
    ) -> bool {
        let Some(no_file) = &self.no_file else {
            return true;
        };
        let ok = !no_file.contains(&Provider::around(lines, line, col).0);
        events.push(vec![json!("shouldTriggerFileCompletion"), json!(ok)]);
        ok
    }
}

// ---- the wrapper ----------------------------------------------------------------------------------------------------

/// `flush`: drain the microtasks, then fire each due timer and drain again.
fn flush(ed: &mut Editor) -> Result<(), String> {
    loop {
        ed.drain()?;
        if !ed.fire_timer() {
            return Ok(());
        }
    }
}

fn get(ed: &Editor, name: &str) -> Value {
    match name {
        "text" => out16(&ed.text()),
        "expandedText" => out16(&ed.expanded_text()),
        "lines" => lines_out(ed.lines()),
        "cursor" => {
            let (line, col) = ed.cursor();
            json!({ "line": line, "col": col })
        }
        "showingAutocomplete" | "capturesViewportInput" => json!(ed.showing_autocomplete()),
        "paddingX" => js::number(ed.padding()),
        "autocompleteMaxVisible" => js::number(ed.max_visible()),
        _ => Value::Null,
    }
}

fn run(spec: Option<&Value>, ops: &[Value]) -> Result<Vec<Event>, String> {
    let s = spec.filter(|s| !s.is_null());
    let mut ed = Editor::new(
        num_or(s, "rows", 24.0),
        Wrap::read(s, "border"),
        SelectTheme::read(s.and_then(|s| field(s, "selectList"))),
        num_or(s, "paddingX", 0.0),
        num_or(s, "autocompleteMaxVisible", 5.0),
    );
    if let Some(p) = s
        .and_then(|s| field(s, "provider"))
        .filter(|p| truthy(Some(p)))
    {
        ed.set_provider(Provider::read(p));
    }
    for op in ops {
        let f = |k| field(op, k);
        let n = |v: &Value| js::as_number(v).unwrap_or(f64::NAN);
        if let Some(w) = f("render") {
            let lines = ed.render(n(w))?;
            ed.events.push(vec![
                json!("render"),
                Value::Array(lines.iter().map(|l| out(l)).collect()),
            ]);
        } else if let Some(v) = f("input") {
            ed.handle_input(&units(Some(v), "input")?)?;
        } else if let Some(m) = f("mouse") {
            let mut event = json!({ "screenX": 0, "screenY": 0, "width": 0, "height": 0,
                "shift": false, "alt": false, "ctrl": false });
            if let (Value::Object(e), Value::Object(m)) = (&mut event, m) {
                e.extend(m.clone());
            }
            let result = ed.handle_mouse(&event)?;
            ed.events
                .push(vec![json!("mouse"), result.unwrap_or(Value::Null)]);
        } else if let Some(k) = f("kitty") {
            keys::set_kitty_protocol_active(truthy(Some(k)))?;
        } else if truthy(f("flush")) {
            flush(&mut ed)?;
        } else if let Some(ms) = f("tick") {
            ed.asy.now += n(ms);
            flush(&mut ed)?;
        } else if truthy(f("resolve")) {
            ed.resolve();
            flush(&mut ed)?;
        } else if let Some(t) = f("setText") {
            ed.set_text(&units(Some(t), "text")?);
        } else if let Some(t) = f("insertText") {
            ed.insert_text_at_cursor(&units(Some(t), "text")?);
        } else if let Some(t) = f("addToHistory") {
            ed.add_to_history(&units(Some(t), "text")?);
        } else if let Some(v) = f("focused") {
            ed.focused = truthy(Some(v));
        } else if let Some(v) = f("disableSubmit") {
            ed.disable_submit = truthy(Some(v));
        } else if let Some(v) = f("rows") {
            ed.rows = n(v);
        } else if let Some(v) = f("setPaddingX") {
            ed.set_padding_x(n(v));
        } else if let Some(v) = f("setAutocompleteMaxVisible") {
            ed.set_max_visible(n(v));
        } else if let Some(p) = f("setProvider") {
            ed.set_provider(Provider::read(p));
        } else if let Some(w) = f("border") {
            ed.border = Wrap::of(Some(w));
        } else if let Some(name) = f("get") {
            let value = name.as_str().map_or(Value::Null, |k| get(&ed, k));
            ed.events.push(vec![name.clone(), value]);
        }
    }
    Ok(ed.events)
}

/// Port of `editor` (`rust/editor-wrap/wrap.ts:176`).
pub async fn editor(
    spec: Option<serde_json::Value>,
    ops: Vec<serde_json::Value>,
) -> Result<Vec<Vec<serde_json::Value>>, String> {
    let result = run(spec.as_ref(), &ops);
    keys::set_kitty_protocol_active(false)?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ops(v: Value) -> Vec<Value> {
        v.as_array().cloned().unwrap_or_default()
    }

    #[test]
    fn lone_surrogates_round_trip() {
        let units = vec![0x61, 0xD83D, 0x62, 0xDE00];
        assert_eq!(encode(&decode(&units)), units);
        assert_eq!(len16(&decode(&units)), 4);
        assert_eq!(out16(&units), json!([0x61, 0xD83D, 0x62, 0xDE00]));
    }

    fn events(spec: Option<Value>, list: Value) -> Result<Vec<Value>, String> {
        let events = run(spec.as_ref(), &ops(list))?;
        Ok(events.into_iter().map(Value::Array).collect())
    }

    #[test]
    fn typing_wraps_and_submits() -> Result<(), String> {
        let events = events(
            None,
            json!([{ "input": "a" }, { "input": "b" }, { "render": 4 }, { "input": "\r" }]),
        )?;
        assert_eq!(events[0], json!(["change", "a"]));
        assert_eq!(
            events[2],
            json!([
                "render",
                ["────", "ab\u{1b}_pi:fc\u{7} \u{1b}_pi:/fc\u{7} ", "────"]
            ])
        );
        assert_eq!(events.last(), Some(&json!(["submit", "ab"])));
        Ok(())
    }

    #[test]
    fn autocomplete_waits_for_flush_and_debounce() -> Result<(), String> {
        let spec = json!({ "provider": { "suggest": [
            { "before": "@s", "result": { "prefix": "@s", "items": [{ "value": "@src/", "label": "src/" }] } }
        ] } });
        let events = events(
            Some(spec),
            json!([{ "input": "@" }, { "input": "s" }, { "flush": true }, { "get": "showingAutocomplete" },
                { "tick": 20 }, { "get": "showingAutocomplete" }, { "input": "\t" }, { "get": "text" }]),
        )?;
        assert!(events.contains(&json!(["showingAutocomplete", false])));
        assert!(events.contains(&json!(["showingAutocomplete", true])));
        assert_eq!(events.last(), Some(&json!(["text", "@src/"])));
        Ok(())
    }

    #[test]
    fn large_paste_becomes_a_marker_and_undo_restores() -> Result<(), String> {
        let paste = format!("\x1b[200~{}\x1b[201~", "x\n".repeat(11));
        let events = events(
            None,
            json!([{ "input": paste }, { "get": "text" }, { "input": "\x7f" }, { "get": "text" },
                { "input": "\x1f" }, { "get": "expandedText" }]),
        )?;
        assert!(events.contains(&json!(["text", "[paste #1 +12 lines]"])));
        assert!(events.contains(&json!(["text", ""])));
        assert_eq!(
            events.last(),
            Some(&json!(["expandedText", "x\n".repeat(11)]))
        );
        Ok(())
    }
}
