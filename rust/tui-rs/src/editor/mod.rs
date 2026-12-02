// shared with editor-rs: copied from rust/editor-rs/src/port.rs (the helpers of its wrapper glue), with the editor,
// select list, text and word modules beside it.
//! pi-tui's multi-line `Editor` (`components/editor.ts`, ADR-015). `editor-component.ts` is an interface only;
//! `Editor` implements it. Keybindings are the defaults. The autocomplete provider is a [`Provider`]; the app
//! gives it `autocomplete::CombinedAutocompleteProvider` (editor-rs's scripted one is gone with its wrapper).
//!
//! Typed text reaches the editor one UTF-16 code unit at a time, so text is code units. Where a string goes to the
//! `utils.ts` ports (`String`), a lone surrogate becomes a stand-in code point with the same properties
//! (unassigned, Default_Ignorable, Grapheme_Cluster_Break=Control: zero width and its own grapheme, as in V8), and
//! `encode` turns it back.

#[expect(
    clippy::module_inception,
    reason = "editor-rs's layout: the component's own module beside its glue"
)]
pub mod editor;
mod input;
mod select_list;
mod text;
mod words;

use serde_json::{Map, Value, json};

use crate::{js, keys, utils};
pub use editor::Editor;
pub use input::Field;
pub use select_list::{List, SelectTheme};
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
pub struct Wrap(pub Option<(String, String)>);

impl Wrap {
    fn apply(&self, s: &str) -> String {
        match &self.0 {
            Some((a, b)) => format!("{a}{s}{b}"),
            None => s.to_string(),
        }
    }
}

// ---- keybindings (`keybindings.ts`, the defaults) -------------------------------------------------------------------

pub fn default_keys(id: &str) -> &'static [&'static str] {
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

// ---- the autocomplete provider ----------------------------------------------------------------------------------------

/// What the editor calls on its `AutocompleteProvider`.
pub trait Provider {
    /// `triggerCharacters`.
    fn triggers(&self) -> Vec<Vec<u16>>;
    /// `getSuggestions`: the answer (`prefix`, `items`) and whether it settles later (`Editor::resolve`).
    fn suggestions(
        &self,
        lines: &[Vec<u16>],
        line: usize,
        col: usize,
        force: bool,
    ) -> (Option<(Vec<u16>, Value)>, bool);
    /// `applyCompletion`: the new lines and cursor.
    fn apply(
        &self,
        lines: &[Vec<u16>],
        line: usize,
        col: usize,
        item: &Value,
        prefix: &[u16],
    ) -> Result<(Vec<Vec<u16>>, usize, usize), String>;
    /// `shouldTriggerFileCompletion`, or true when the provider has none.
    fn should_trigger(&self, lines: &[Vec<u16>], line: usize, col: usize) -> bool;
}

/// `item.value`.
fn item_value(item: &Value) -> Result<Vec<u16>, String> {
    units(field(item, "value"), "item.value")
}

fn decoded(lines: &[Vec<u16>]) -> Vec<String> {
    lines.iter().map(|l| decode(l)).collect()
}

/// `AbortSignal` of a request the provider answers before anything can abort it.
struct NotAborted;

impl crate::autocomplete::Signal for NotAborted {
    fn aborted(&self) -> bool {
        false
    }
}

impl Provider for crate::autocomplete::CombinedAutocompleteProvider<'static> {
    fn triggers(&self) -> Vec<Vec<u16>> {
        Vec::new()
    }

    // shortcut: the provider runs synchronously, so an `@` search blocks the loop while fd runs and the editor's
    // abort cannot stop it; fine while fd answers in milliseconds, make it a deferred request on a thread otherwise.
    fn suggestions(
        &self,
        lines: &[Vec<u16>],
        line: usize,
        col: usize,
        force: bool,
    ) -> (Option<(Vec<u16>, Value)>, bool) {
        // An argument callback that throws rejects the promise; no ported command has one that throws.
        let answer = self
            .get_suggestions(&decoded(lines), line as i64, col as i64, &NotAborted, force)
            .ok()
            .filter(|r| !r.is_null())
            .map(|r| {
                let prefix = r["prefix"].as_str().map(encode).unwrap_or_default();
                (prefix, r["items"].clone())
            });
        (answer, false)
    }

    fn apply(
        &self,
        lines: &[Vec<u16>],
        line: usize,
        col: usize,
        item: &Value,
        prefix: &[u16],
    ) -> Result<(Vec<Vec<u16>>, usize, usize), String> {
        let value = decode(&item_value(item)?);
        let label = text(field(item, "label")).unwrap_or_default();
        let applied = self.apply_completion(
            &decoded(lines),
            line as i64,
            col as i64,
            &value,
            &label,
            &decode(prefix),
        );
        let lines = applied
            .lines
            .into_iter()
            .map(|l| encode(&l.unwrap_or_default()))
            .collect();
        Ok((lines, line, applied.cursor_col.max(0) as usize))
    }

    fn should_trigger(&self, lines: &[Vec<u16>], line: usize, col: usize) -> bool {
        self.should_trigger_file_completion(&decoded(lines), line as i64, col as i64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::autocomplete::{CombinedAutocompleteProvider, SlashCommand};

    fn command(name: &str, description: &str) -> SlashCommand<'static> {
        SlashCommand {
            name: Some(name.into()),
            value: None,
            description: Some(description.into()),
            argument_hint: None,
            get_argument_completions: None,
        }
    }

    fn editor() -> Editor {
        let mut e = Editor::new(30.0, Wrap(None), SelectTheme::default(), 0.0, 5.0);
        e.set_provider(Box::new(CombinedAutocompleteProvider {
            commands: vec![
                command("settings", "Open settings menu"),
                command("model", "Select model"),
                command("compact", "Compact"),
            ],
            base_path: "/nonexistent".into(),
            fd_path: None,
            home: "/nonexistent".into(),
        }));
        e
    }

    fn typed(e: &mut Editor, text: &str) {
        for u in text.encode_utf16() {
            e.handle_input(&[u]).unwrap();
            // The request chain runs as promise reactions, after the input.
            if e.pending_work().0 {
                e.drain().unwrap();
            }
        }
    }

    #[test]
    fn slash_lists_the_commands_and_filters_them() {
        let mut e = editor();
        e.handle_input(&[u16::from(b'/')]).unwrap();
        // Nothing shows before the request chain ran.
        assert!(!e.showing_autocomplete());
        assert_eq!(e.pending_work(), (true, None));
        e.drain().unwrap();
        assert!(e.showing_autocomplete());
        let lines = e.render(40.0).unwrap().join("\n");
        assert!(lines.contains("→ settings") && lines.contains("compact"));
        typed(&mut e, "m");
        let lines = e.render(40.0).unwrap().join("\n");
        // Fuzzy: "model" and "compact" both have an m; "settings" does not.
        assert!(
            lines.contains("→ model") && lines.contains("compact") && !lines.contains("settings")
        );
        e.handle_input(&[0x1b]).unwrap();
        assert!(!e.showing_autocomplete());
        assert_eq!(String::from_utf16_lossy(&e.text()), "/m");
    }

    #[test]
    fn at_paths_without_fd_show_nothing_and_tab_completes_a_command() {
        let mut e = editor();
        typed(&mut e, "@no");
        // `@` is a trigger character: the request waits for the 20 ms debounce timer.
        let (waiting, timer) = e.pending_work();
        assert!(!waiting && timer.is_some());
        e.asy.now = timer.map_or(0.0, |(_, due)| due);
        assert!(e.fire_timer());
        e.drain().unwrap();
        assert!(
            !e.showing_autocomplete(),
            "no fd: no fuzzy file suggestions"
        );
        let mut e = editor();
        typed(&mut e, "/sett");
        e.handle_input(&[u16::from(b'\t')]).unwrap();
        assert_eq!(String::from_utf16_lossy(&e.text()), "/settings ");
    }
}
