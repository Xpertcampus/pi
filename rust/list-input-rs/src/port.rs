//! The Rust port of pi-tui's `SelectList`, `SettingsList` and `Input` (`components/select-list.ts`,
//! `settings-list.ts`, `input.ts`, ADR-015), recorded through `rust/list-input-wrap/wrap.ts`. Keybindings are the
//! defaults. Numbers keep JS semantics: the recorded widths and indexes can be fractional, NaN or infinite.
//!
//! Typed text reaches `Input` one UTF-16 code unit at a time, so its value is code units. Where a string goes to the
//! `utils.ts` ports (`String`), a lone surrogate becomes a stand-in code point with the same properties
//! (unassigned, Default_Ignorable, Grapheme_Cluster_Break=Control: zero width and its own grapheme, as in V8), and
//! `encode` turns it back.

#![forbid(unsafe_code)]

mod editor;
mod fuzzy;
mod keys;
mod utils;

use serde_json::{Map, Value, json};
use unicode_segmentation::UnicodeSegmentation;

use crate::js;
use crate::utf16::index_of;
use utils::{js_max, js_min, spaces};

// ---- strings and numbers --------------------------------------------------------------------------------------------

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
fn out(s: &str) -> Value {
    let units = encode(s);
    String::from_utf16(&units).map_or_else(|_| json!(units), Value::String)
}

/// A string argument (plain or `$utf16`-marked).
fn text(v: Option<&Value>) -> Option<String> {
    v.and_then(js::string_units).map(|u| decode(&u))
}

/// A field that is present and not `undefined`.
fn field<'a>(o: &'a Value, k: &str) -> Option<&'a Value> {
    o.get(k).filter(|v| !js::is_undefined(v))
}

/// `a ?? b` on a number field.
fn num(v: Option<&Value>) -> Option<f64> {
    v.filter(|v| !v.is_null())
        .map(|v| js::as_number(v).unwrap_or(f64::NAN))
}

fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => !s.is_empty(),
        Some(v) => !js::is_undefined(v) && js::as_number(v).is_none_or(|n| n != 0.0 && !n.is_nan()),
    }
}

fn vw(s: &str) -> Result<f64, String> {
    utils::visible_width(s.into())
}

fn truncate(s: &str, max: f64, ellipsis: &str) -> Result<String, String> {
    utils::truncate_to_width(s.into(), max, Some(ellipsis.into()), None)
}

/// `" ".repeat(Math.max(min, n))`.
fn pad(min: f64, n: f64) -> Result<String, String> {
    spaces(js_max(min, n))
}

/// The UTF-16 lengths of the graphemes of `units` (`Intl.Segmenter`, grapheme granularity).
fn graphemes(units: &[u16]) -> Vec<usize> {
    decode(units).graphemes(true).map(len16).collect()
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

/// `getSelectPageIndex(kb, data, selectedIndex, itemCount, pageSize)`.
fn select_page_index(
    data: &str,
    selected: f64,
    count: f64,
    page: f64,
) -> Result<Option<f64>, String> {
    let direction = if kb(data, "tui.select.pageUp")? {
        -1.0
    } else if kb(data, "tui.select.pageDown")? {
        1.0
    } else {
        return Ok(None);
    };
    Ok(Some(js_max(
        0.0,
        js_min(count - 1.0, selected + direction * page),
    )))
}

/// `getVisibleRange`: the window of `max_visible` rows around `selected`.
fn visible_range(selected: f64, len: f64, max_visible: f64) -> (f64, f64) {
    let start = js_max(
        0.0,
        js_min(selected - (max_visible / 2.0).floor(), len - max_visible),
    );
    (start, js_min(start + max_visible, len))
}

/// `list[i]` for a JS number `i`.
fn at<T>(list: &[T], i: f64) -> Option<&T> {
    (i >= 0.0 && i.fract() == 0.0)
        .then(|| list.get(i as usize))
        .flatten()
}

/// A theme function as data: `[before, after]` around the text.
#[derive(Default, Clone)]
struct Wrap(Option<(String, String)>);

impl Wrap {
    fn read(theme: Option<&Value>, key: &str) -> Wrap {
        let w = theme
            .and_then(|t| field(t, key))
            .filter(|w| truthy(Some(w)));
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

/// A mouse event field.
fn mouse_is(event: &Value, key: &str, want: &str) -> bool {
    event.get(key).and_then(Value::as_str) == Some(want)
}

fn mouse_num(event: &Value, key: &str) -> f64 {
    event.get(key).and_then(js::as_number).unwrap_or(f64::NAN)
}

// ---- SelectList (`components/select-list.ts`) -----------------------------------------------------------------------

#[derive(Default, Clone)]
struct SelectTheme {
    selected_text: Wrap,
    description: Wrap,
    scroll_info: Wrap,
    no_match: Wrap,
}

impl SelectTheme {
    fn read(t: Option<&Value>) -> SelectTheme {
        SelectTheme {
            selected_text: Wrap::read(t, "selectedText"),
            description: Wrap::read(t, "description"),
            scroll_info: Wrap::read(t, "scrollInfo"),
            no_match: Wrap::read(t, "noMatch"),
        }
    }
}

/// What a `SelectList` callback was called with: `onSelect`, `onCancel`, `onSelectionChange`.
enum Signal {
    Select(Value),
    Cancel,
    Change(Value),
}

struct SelectList {
    items: Vec<Value>,
    filtered: Vec<Value>,
    selected: f64,
    pressed: Option<f64>,
    max_visible: f64,
    theme: SelectTheme,
    min_primary: Option<f64>,
    max_primary: Option<f64>,
    template: Option<String>,
}

fn str_field(item: &Value, key: &str) -> Result<String, String> {
    text(field(item, key)).ok_or_else(|| format!("TypeError: {key} is not a string"))
}

/// `text.replace(/[\r\n]+/g, " ").trim()`.
fn single_line(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c == '\r' || c == '\n' {
            if !out.ends_with('\u{0}') {
                out.push('\u{0}');
            }
        } else {
            out.push(c);
        }
    }
    out.replace('\u{0}', " ")
        .trim_matches(utils::is_js_space)
        .to_string()
}

impl SelectList {
    fn new(items: Vec<Value>, max_visible: f64, theme: SelectTheme) -> SelectList {
        SelectList {
            filtered: items.clone(),
            items,
            selected: 0.0,
            pressed: None,
            max_visible,
            theme,
            min_primary: None,
            max_primary: None,
            template: None,
        }
    }

    fn len(&self) -> f64 {
        self.filtered.len() as f64
    }

    fn set_filter(&mut self, filter: &str) -> Result<(), String> {
        let filter = filter.to_lowercase();
        let mut kept = Vec::new();
        for item in &self.items {
            if str_field(item, "value")?
                .to_lowercase()
                .starts_with(&filter)
            {
                kept.push(item.clone());
            }
        }
        self.filtered = kept;
        self.selected = 0.0;
        Ok(())
    }

    fn set_selected_index(&mut self, index: f64) {
        self.selected = js_max(0.0, js_min(index, self.len() - 1.0));
    }

    fn range(&self) -> (f64, f64) {
        visible_range(self.selected, self.len(), self.max_visible)
    }

    fn render(&self, width: f64) -> Result<Vec<String>, String> {
        if self.filtered.is_empty() {
            return Ok(vec![self.theme.no_match.apply("  No matching commands")]);
        }
        let primary_width = self.primary_column_width()?;
        let (start, end) = self.range();
        let mut lines = Vec::new();
        let mut i = start;
        while i < end {
            if let Some(item) = at(&self.filtered, i) {
                let description = match field(item, "description") {
                    Some(d) if truthy(Some(d)) => {
                        Some(single_line(&str_field(item, "description")?))
                    }
                    _ => None,
                };
                lines.push(self.render_item(
                    item,
                    i == self.selected,
                    width,
                    description,
                    primary_width,
                )?);
            }
            i += 1.0;
        }
        if start > 0.0 || end < self.len() {
            let scroll = format!(
                "  ({}/{})",
                js::number_to_string(self.selected + 1.0),
                self.filtered.len()
            );
            lines.push(
                self.theme
                    .scroll_info
                    .apply(&truncate(&scroll, width - 2.0, "")?),
            );
        }
        Ok(lines)
    }

    fn handle_mouse(&mut self, event: &Value, signals: &mut Vec<Signal>) -> Option<Value> {
        if self.filtered.is_empty() {
            return None;
        }
        let wheel = event.get("wheelDelta");
        if mouse_is(event, "type", "wheel") && truthy(wheel) {
            let delta = if wheel.and_then(js::as_number).is_some_and(|d| d < 0.0) {
                -1.0
            } else {
                1.0
            };
            let previous = self.selected;
            self.selected = js_max(0.0, js_min(self.len() - 1.0, self.selected + delta));
            #[expect(clippy::float_cmp, reason = "JS `!==` on numbers")]
            let changed = self.selected != previous;
            if changed {
                self.notify(signals);
            }
            return handled(&[("render", changed)]);
        }
        let press = mouse_is(event, "type", "press");
        if !mouse_is(event, "button", "left") || !(press || mouse_is(event, "type", "click")) {
            return None;
        }
        let (start, end) = self.range();
        let index = start + mouse_num(event, "y");
        if index < start || index >= end {
            return None;
        }
        if press {
            self.pressed = Some(index);
            #[expect(clippy::float_cmp, reason = "JS `!==` on numbers")]
            if self.selected != index {
                self.selected = index;
                self.notify(signals);
            }
            return handled(&[("focus", true)]);
        }
        let clicked = self.pressed.take().unwrap_or(index);
        #[expect(clippy::float_cmp, reason = "JS `!==` on numbers")]
        let changed = self.selected != clicked;
        self.selected = clicked;
        if changed {
            self.notify(signals);
        }
        if let Some(item) = at(&self.filtered, self.selected) {
            signals.push(Signal::Select(item.clone()));
        }
        handled(&[])
    }

    fn handle_input(&mut self, data: &str, signals: &mut Vec<Signal>) -> Result<(), String> {
        let page = select_page_index(data, self.selected, self.len(), self.max_visible)?;
        if kb(data, "tui.select.up")? {
            self.selected = if self.selected == 0.0 {
                self.len() - 1.0
            } else {
                self.selected - 1.0
            };
            self.notify(signals);
        } else if kb(data, "tui.select.down")? {
            #[expect(clippy::float_cmp, reason = "JS `===` on numbers")]
            let last = self.selected == self.len() - 1.0;
            self.selected = if last { 0.0 } else { self.selected + 1.0 };
            self.notify(signals);
        } else if let Some(page) = page {
            #[expect(clippy::float_cmp, reason = "JS `===` on numbers")]
            if self.filtered.is_empty() || page == self.selected {
                return Ok(());
            }
            self.selected = page;
            self.notify(signals);
        } else if kb(data, "tui.select.confirm")? {
            if let Some(item) = at(&self.filtered, self.selected) {
                signals.push(Signal::Select(item.clone()));
            }
        } else if kb(data, "tui.select.cancel")? {
            signals.push(Signal::Cancel);
        }
        Ok(())
    }

    fn render_item(
        &self,
        item: &Value,
        selected: bool,
        width: f64,
        description: Option<String>,
        primary_width: f64,
    ) -> Result<String, String> {
        let prefix = if selected { "→ " } else { "  " };
        let prefix_width = 2.0;
        if let Some(description) = description.filter(|d| !d.is_empty() && width > 40.0) {
            let column = js_max(1.0, js_min(primary_width, width - prefix_width - 4.0));
            let max_primary = js_max(1.0, column - 2.0);
            let value = self.truncate_primary(item, selected, max_primary, column)?;
            let value_width = vw(&value)?;
            let spacing = pad(1.0, column - value_width)?;
            let remaining = width - (prefix_width + value_width + spacing.len() as f64) - 2.0;
            if remaining > 10.0 {
                let description = truncate(&description, remaining, "")?;
                if selected {
                    return Ok(self
                        .theme
                        .selected_text
                        .apply(&format!("{prefix}{value}{spacing}{description}")));
                }
                return Ok(prefix.to_string()
                    + &value
                    + &self.theme.description.apply(&(spacing + &description)));
            }
        }
        let max_width = width - prefix_width - 2.0;
        let value = self.truncate_primary(item, selected, max_width, max_width)?;
        if selected {
            return Ok(self.theme.selected_text.apply(&format!("{prefix}{value}")));
        }
        Ok(prefix.to_string() + &value)
    }

    fn primary_column_width(&self) -> Result<f64, String> {
        let raw_min = self.min_primary.or(self.max_primary).unwrap_or(32.0);
        let raw_max = self.max_primary.or(self.min_primary).unwrap_or(32.0);
        let min = js_max(1.0, js_min(raw_min, raw_max));
        let max = js_max(1.0, js_max(raw_min, raw_max));
        let mut widest = 0.0;
        for item in &self.filtered {
            widest = js_max(widest, vw(&display_value(item)?)? + 2.0);
        }
        Ok(js_max(min, js_min(widest, max)))
    }

    fn truncate_primary(
        &self,
        item: &Value,
        selected: bool,
        max_width: f64,
        column: f64,
    ) -> Result<String, String> {
        let display = display_value(item)?;
        let value = match &self.template {
            // shortcut: plain replacement; `$&`-style patterns in the template's replacements are not expanded.
            Some(t) => {
                let units = encode(&display);
                let ellipsis = if units.len() as f64 <= max_width {
                    display.clone()
                } else {
                    let keep = js_max(0.0, max_width - 1.0).trunc() as usize;
                    decode(&units[..keep.min(units.len())]) + "…"
                };
                t.replace("{text}", &display)
                    .replace("{maxWidth}", &js::number_to_string(max_width))
                    .replace("{columnWidth}", &js::number_to_string(column))
                    .replace("{selected}", if selected { "1" } else { "0" })
                    .replace("{value}", &str_field(item, "value")?)
                    .replace("{ellipsis}", &ellipsis)
            }
            None => truncate(&display, max_width, "")?,
        };
        truncate(&value, max_width, "")
    }

    fn notify(&self, signals: &mut Vec<Signal>) {
        if let Some(item) = at(&self.filtered, self.selected) {
            signals.push(Signal::Change(item.clone()));
        }
    }
}

/// `item.label || item.value`.
fn display_value(item: &Value) -> Result<String, String> {
    match field(item, "label") {
        Some(l) if truthy(Some(l)) => str_field(item, "label"),
        _ => str_field(item, "value"),
    }
}

/// The ops every component takes: render, a key, a mouse event, the Kitty flag. `None` for the others.
enum Common<'a> {
    Render(f64),
    Input(Vec<u16>),
    Mouse(&'a Value),
    Kitty(bool),
}

fn common(op: &Value) -> Result<Option<Common<'_>>, String> {
    if op.is_null() || js::is_undefined(op) {
        return Err("TypeError: Cannot read properties of null (reading 'render')".into());
    }
    Ok(if let Some(w) = field(op, "render") {
        Some(Common::Render(js::as_number(w).unwrap_or(f64::NAN)))
    } else if let Some(s) = field(op, "input") {
        Some(Common::Input(
            js::string_units(s).ok_or("TypeError: input is not a string")?,
        ))
    } else if let Some(m) = field(op, "mouse") {
        Some(Common::Mouse(m))
    } else {
        field(op, "kitty").map(|k| Common::Kitty(truthy(Some(k))))
    })
}

fn ops_of(ops: &Value) -> Result<&[Value], String> {
    match ops {
        Value::Array(ops) => Ok(ops),
        // `for (const op of "...")` iterates characters, which carry no op fields.
        Value::String(_) => Ok(&[]),
        _ => Err("TypeError: ops is not iterable".into()),
    }
}

fn render_event(lines: &[String]) -> Vec<Value> {
    vec![
        json!("render"),
        Value::Array(lines.iter().map(|l| out(l)).collect()),
    ]
}

fn mouse_event(result: Option<Value>) -> Vec<Value> {
    vec![json!("mouse"), result.unwrap_or(Value::Null)]
}

/// Runs `body`, then turns the Kitty protocol flag off again (`setKittyProtocolActive(false)`).
fn with_kitty_reset<T>(body: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    let result = body();
    keys::set_kitty_protocol_active(false)?;
    result
}

/// Port of `selectList` (`rust/list-input-wrap/wrap.ts:103`).
pub fn select_list(
    items: serde_json::Value,
    max_visible: f64,
    theme: Option<serde_json::Value>,
    layout: Option<serde_json::Value>,
    ops: serde_json::Value,
) -> Result<Vec<Vec<serde_json::Value>>, String> {
    with_kitty_reset(|| {
        let mut events = Vec::new();
        let layout = layout.as_ref().filter(|l| !l.is_null());
        // shortcut: items that are not an array act as an empty list whose render and setFilter throw (as
        // `filteredItems.reduce`/`items.filter` do); other ops on them are not recorded.
        let (items, junk) = match items {
            Value::Array(items) => (items, false),
            _ => (Vec::new(), true),
        };
        let not_a_list =
            || Err("TypeError: this.filteredItems.reduce is not a function".to_string());
        let mut list = SelectList::new(items, max_visible, SelectTheme::read(theme.as_ref()));
        list.min_primary = num(layout.and_then(|l| field(l, "minPrimaryColumnWidth")));
        list.max_primary = num(layout.and_then(|l| field(l, "maxPrimaryColumnWidth")));
        list.template = text(layout.and_then(|l| field(l, "truncatePrimary")));
        for op in ops_of(&ops)? {
            let mut signals = Vec::new();
            match common(op)? {
                Some(Common::Render(_)) if junk => return not_a_list(),
                Some(Common::Render(w)) => events.push(render_event(&list.render(w)?)),
                Some(Common::Input(data)) => list.handle_input(&decode(&data), &mut signals)?,
                Some(Common::Mouse(m)) => {
                    let result = list.handle_mouse(m, &mut signals);
                    signals_to_events(signals, &mut events);
                    events.push(mouse_event(result));
                    continue;
                }
                Some(Common::Kitty(on)) => keys::set_kitty_protocol_active(on)?,
                None => {
                    if let Some(filter) = text(field(op, "setFilter")) {
                        if junk {
                            return not_a_list();
                        }
                        list.set_filter(&filter)?;
                    } else if let Some(index) = field(op, "setSelectedIndex") {
                        list.set_selected_index(js::as_number(index).unwrap_or(f64::NAN));
                    } else if truthy(field(op, "getSelectedItem")) {
                        let item = at(&list.filtered, list.selected)
                            .cloned()
                            .unwrap_or(Value::Null);
                        events.push(vec![json!("selectedItem"), item]);
                    }
                }
            }
            signals_to_events(signals, &mut events);
        }
        Ok(events)
    })
}

fn signals_to_events(signals: Vec<Signal>, events: &mut Vec<Vec<Value>>) {
    for s in signals {
        events.push(match s {
            Signal::Select(item) => vec![json!("select"), item],
            Signal::Cancel => vec![json!("cancel")],
            Signal::Change(item) => vec![json!("selectionChange"), item],
        });
    }
}

// ---- SettingsList (`components/settings-list.ts`) -------------------------------------------------------------------

struct Setting {
    id: String,
    /// `None` when the item has no label (only a recorded junk item: a string spread into an object).
    label: Option<String>,
    description: Option<String>,
    current: String,
    values: Option<Vec<String>>,
    submenu: Option<Value>,
}

impl Setting {
    fn label(&self) -> Result<&str, String> {
        self.label.as_deref().ok_or_else(|| {
            "TypeError: Cannot read properties of undefined (reading 'length')".into()
        })
    }
}

struct SettingsTheme {
    label: Wrap,
    label_selected: Wrap,
    value: Wrap,
    value_selected: Wrap,
    description: Wrap,
    cursor: String,
    hint: Wrap,
    submenu: SelectTheme,
}

struct SettingsList {
    items: Vec<Setting>,
    /// Indexes into `items`.
    filtered: Vec<usize>,
    theme: SettingsTheme,
    selected: f64,
    pressed: Option<f64>,
    max_visible: f64,
    search: Option<Input>,
    /// The open submenu, the item that opened it, and its data.
    submenu: Option<(SelectList, usize, Value)>,
    submenu_index: Option<f64>,
    navigate_after: Option<String>,
    events: Vec<Vec<Value>>,
}

const HINT_KEYS: &str = "enter/space to change · escape/ctrl+c to cancel";

impl SettingsList {
    fn display(&self) -> Vec<usize> {
        if self.search.is_some() {
            self.filtered.clone()
        } else {
            (0..self.items.len()).collect()
        }
    }

    fn update_value(&mut self, id: &str, value: String) {
        if let Some(item) = self.items.iter_mut().find(|i| i.id == id) {
            item.current = value;
        }
    }

    fn select_item(&mut self, id: &str) {
        if let Some(index) = self.display().iter().position(|&i| self.items[i].id == id) {
            self.selected = index as f64;
        }
    }

    fn render(&mut self, width: f64) -> Result<Vec<String>, String> {
        if let Some((list, ..)) = &self.submenu {
            return list.render(width);
        }
        let mut lines = Vec::new();
        if let Some(search) = &mut self.search {
            lines.push(search.render(width)?);
            lines.push(String::new());
        }
        if self.items.is_empty() {
            lines.push(self.theme.hint.apply("  No settings available"));
            if self.search.is_some() {
                self.add_hint(&mut lines, width)?;
            }
            return Ok(lines);
        }
        let display = self.display();
        if display.is_empty() {
            lines.push(truncate(
                &self.theme.hint.apply("  No matching settings"),
                width,
                "...",
            )?);
            self.add_hint(&mut lines, width)?;
            return Ok(lines);
        }
        let (start, end) = visible_range(self.selected, display.len() as f64, self.max_visible);
        let mut max_label = f64::NEG_INFINITY;
        for item in &self.items {
            max_label = js_max(max_label, vw(item.label()?)?);
        }
        let max_label = js_min(36.0, max_label);
        let mut i = start;
        while i < end {
            if let Some(&index) = at(&display, i) {
                let item = &self.items[index];
                #[expect(clippy::float_cmp, reason = "JS `===` on numbers")]
                let selected = i == self.selected;
                let prefix = if selected {
                    self.theme.cursor.as_str()
                } else {
                    "  "
                };
                let prefix_width = vw(prefix)?;
                let label = item.label()?.to_string() + &pad(0.0, max_label - vw(item.label()?)?)?;
                let label = if selected {
                    &self.theme.label_selected
                } else {
                    &self.theme.label
                }
                .apply(&label);
                let value_max = width - (prefix_width + max_label + 2.0) - 2.0;
                let value = truncate(&item.current, value_max, "")?;
                let value = if selected {
                    &self.theme.value_selected
                } else {
                    &self.theme.value
                }
                .apply(&value);
                lines.push(truncate(
                    &format!("{prefix}{label}  {value}"),
                    width,
                    "...",
                )?);
            }
            i += 1.0;
        }
        if start > 0.0 || end < display.len() as f64 {
            let scroll = format!(
                "  ({}/{})",
                js::number_to_string(self.selected + 1.0),
                display.len()
            );
            lines.push(self.theme.hint.apply(&truncate(&scroll, width - 2.0, "")?));
        }
        if let Some(description) =
            at(&display, self.selected).and_then(|&i| self.items[i].description.as_ref())
        {
            lines.push(String::new());
            for line in utils::wrap_text_with_ansi(description.clone(), width - 4.0)? {
                lines.push(self.theme.description.apply(&format!("  {line}")));
            }
        }
        self.add_hint(&mut lines, width)?;
        Ok(lines)
    }

    fn add_hint(&self, lines: &mut Vec<String>, width: f64) -> Result<(), String> {
        let hint = if self.search.is_some() {
            format!("  Type to search · {HINT_KEYS}")
        } else {
            format!("  {HINT_KEYS}")
        };
        lines.push(String::new());
        lines.push(truncate(&self.theme.hint.apply(&hint), width, "...")?);
        Ok(())
    }

    fn handle_mouse(&mut self, event: &Value) -> Result<Option<Value>, String> {
        if let Some((list, ..)) = &mut self.submenu {
            let mut signals = Vec::new();
            let result = list.handle_mouse(event, &mut signals);
            self.submenu_signals(signals)?;
            return Ok(with_focus(result));
        }
        let y = event.get("y").and_then(js::as_number);
        if let Some(search) = &mut self.search {
            if y == Some(0.0) {
                return Ok(with_focus(search.handle_mouse(event)?));
            }
            if y == Some(1.0) {
                return Ok(None);
            }
        }
        let display = self.display();
        let len = display.len() as f64;
        if display.is_empty() {
            return Ok(None);
        }
        let wheel = event.get("wheelDelta");
        if mouse_is(event, "type", "wheel") && truthy(wheel) {
            let delta = if wheel.and_then(js::as_number).is_some_and(|d| d < 0.0) {
                -1.0
            } else {
                1.0
            };
            let previous = self.selected;
            self.selected = js_max(0.0, js_min(len - 1.0, self.selected + delta));
            #[expect(clippy::float_cmp, reason = "JS `!==` on numbers")]
            let changed = self.selected != previous;
            return Ok(handled(&[("render", changed)]));
        }
        let press = mouse_is(event, "type", "press");
        if !mouse_is(event, "button", "left") || !(press || mouse_is(event, "type", "click")) {
            return Ok(None);
        }
        let offset = if self.search.is_some() { 2.0 } else { 0.0 };
        let (start, end) = visible_range(self.selected, len, self.max_visible);
        let index = start + mouse_num(event, "y") - offset;
        if index < start || index >= end {
            return Ok(None);
        }
        if press {
            self.pressed = Some(index);
            self.selected = index;
            return Ok(handled(&[("focus", true)]));
        }
        self.selected = self.pressed.take().unwrap_or(index);
        self.activate()?;
        Ok(handled(&[]))
    }

    fn handle_input(&mut self, data: &[u16]) -> Result<(), String> {
        let key = decode(data);
        if let Some((list, ..)) = &mut self.submenu {
            let mut signals = Vec::new();
            list.handle_input(&key, &mut signals)?;
            return self.submenu_signals(signals);
        }
        let len = self.display().len() as f64;
        let page = select_page_index(&key, self.selected, len, self.max_visible)?;
        let empty_query = self.search.as_ref().is_none_or(|s| s.value.is_empty());
        if kb(&key, "tui.select.up")? {
            if len > 0.0 {
                self.selected = if self.selected == 0.0 {
                    len - 1.0
                } else {
                    self.selected - 1.0
                };
            }
        } else if kb(&key, "tui.select.down")? {
            if len > 0.0 {
                #[expect(clippy::float_cmp, reason = "JS `===` on numbers")]
                let last = self.selected == len - 1.0;
                self.selected = if last { 0.0 } else { self.selected + 1.0 };
            }
        } else if let Some(page) = page {
            if len > 0.0 {
                self.selected = page;
            }
        } else if kb(&key, "tui.select.confirm")? || (key == " " && empty_query) {
            self.activate()?;
        } else if kb(&key, "tui.select.cancel")? {
            self.events.push(vec![json!("cancel")]);
        } else if let Some(search) = &mut self.search {
            // Cursor keys leave the query as it is and must not move the selection.
            let previous = search.value.clone();
            search.handle_input(data, &mut Vec::new())?;
            if search.value != previous {
                let query = decode(&search.value);
                let labels = self
                    .items
                    .iter()
                    .map(Setting::label)
                    .collect::<Result<Vec<_>, _>>()?;
                self.filtered = fuzzy::fuzzy_filter(&labels, &query);
                self.selected = 0.0;
            }
        }
        Ok(())
    }

    fn activate(&mut self) -> Result<(), String> {
        let Some(&index) = at(&self.display(), self.selected) else {
            return Ok(());
        };
        let item = &mut self.items[index];
        if let Some(spec) = item.submenu.clone() {
            self.submenu_index = Some(self.selected);
            self.events
                .push(vec![json!("submenu"), json!(item.id), json!(item.current)]);
            let values: Vec<String> = match field(&spec, "values").and_then(Value::as_array) {
                Some(v) => v
                    .iter()
                    .map(|v| text(Some(v)).ok_or("TypeError: values"))
                    .collect::<Result<_, _>>()?,
                None => {
                    return Err(
                        "TypeError: Cannot read properties of undefined (reading 'map')".into(),
                    );
                }
            };
            let options = values
                .iter()
                .map(|v| json!({ "value": v, "label": v }))
                .collect();
            let max_visible = num(field(&spec, "maxVisible")).unwrap_or(5.0);
            let mut list = SelectList::new(options, max_visible, self.theme.submenu.clone());
            if let Some(i) = values.iter().position(|v| *v == item.current) {
                list.set_selected_index(i as f64);
            }
            self.submenu = Some((list, index, spec));
        } else if let Some(values) = item.values.as_ref().filter(|v| !v.is_empty()) {
            let next = values
                .iter()
                .position(|v| *v == item.current)
                .map_or(0, |i| (i + 1) % values.len());
            item.current = values[next].clone();
            self.events
                .push(vec![json!("change"), json!(item.id), json!(item.current)]);
        }
        Ok(())
    }

    /// The submenu's `onSelect`/`onCancel`: `done(value, { navigateTo })`.
    fn submenu_signals(&mut self, signals: Vec<Signal>) -> Result<(), String> {
        for signal in signals {
            let Some((_, owner, spec)) = &self.submenu else {
                return Ok(());
            };
            let (owner, spec) = (*owner, spec.clone());
            let (value, navigate) = match signal {
                Signal::Select(item) => (
                    Some(str_field(&item, "value")?),
                    text(field(&spec, "navigateTo")),
                ),
                Signal::Cancel => (None, text(field(&spec, "cancelNavigateTo"))),
                Signal::Change(_) => continue,
            };
            if let Some(value) = value {
                let item = &mut self.items[owner];
                item.current = value;
                self.events
                    .push(vec![json!("change"), json!(item.id), json!(item.current)]);
            }
            if let Some(to) = navigate.filter(|to| !to.is_empty()) {
                self.navigate_after = Some(to);
            }
            self.close_submenu()?;
        }
        Ok(())
    }

    fn close_submenu(&mut self) -> Result<(), String> {
        self.submenu = None;
        if let Some(id) = self.navigate_after.take() {
            self.submenu_index = None;
            self.select_item(&id);
            self.activate()?;
        } else if let Some(index) = self.submenu_index.take() {
            self.selected = index;
        }
        Ok(())
    }
}

fn setting(v: &Value) -> Result<Setting, String> {
    if v.is_null() || js::is_undefined(v) {
        return Err("TypeError: Cannot destructure an item of null".into());
    }
    let values = match field(v, "values") {
        Some(Value::Array(a)) => Some(
            a.iter()
                .map(|x| text(Some(x)).unwrap_or_default())
                .collect(),
        ),
        _ => None,
    };
    Ok(Setting {
        id: text(field(v, "id")).unwrap_or_default(),
        label: text(field(v, "label")),
        description: text(field(v, "description")).filter(|d| !d.is_empty()),
        current: text(field(v, "currentValue")).unwrap_or_default(),
        values,
        submenu: field(v, "submenu").filter(|s| truthy(Some(s))).cloned(),
    })
}

/// Port of `settingsList` (`rust/list-input-wrap/wrap.ts:177`).
pub fn settings_list(
    items: Vec<serde_json::Value>,
    max_visible: f64,
    theme: Option<serde_json::Value>,
    options: serde_json::Value,
    ops: serde_json::Value,
) -> Result<Vec<Vec<serde_json::Value>>, String> {
    let items = items.iter().map(setting).collect::<Result<Vec<_>, _>>()?;
    let t = theme.as_ref().filter(|t| !t.is_null());
    let search = match &options {
        Value::Null => {
            return Err(
                "TypeError: Cannot read properties of null (reading 'enableSearch')".into(),
            );
        }
        o => truthy(field(o, "enableSearch")),
    };
    with_kitty_reset(|| {
        let mut list = SettingsList {
            filtered: (0..items.len()).collect(),
            items,
            theme: SettingsTheme {
                label: Wrap::read(t, "label"),
                label_selected: Wrap::read(t, "labelSelected"),
                value: Wrap::read(t, "value"),
                value_selected: Wrap::read(t, "valueSelected"),
                description: Wrap::read(t, "description"),
                cursor: t
                    .and_then(|t| field(t, "cursor"))
                    .filter(|c| !c.is_null())
                    .map_or(Ok("→ ".into()), |c| {
                        text(Some(c)).ok_or_else(|| "TypeError: cursor is not a string".to_string())
                    })?,
                hint: Wrap::read(t, "hint"),
                submenu: SelectTheme::read(t.and_then(|t| field(t, "submenu"))),
            },
            selected: 0.0,
            pressed: None,
            max_visible,
            search: search.then(|| Input::new(None)),
            submenu: None,
            submenu_index: None,
            navigate_after: None,
            events: Vec::new(),
        };
        for op in ops_of(&ops)? {
            match common(op)? {
                Some(Common::Render(w)) => {
                    let lines = list.render(w)?;
                    list.events.push(render_event(&lines));
                }
                Some(Common::Input(data)) => list.handle_input(&data)?,
                Some(Common::Mouse(m)) => {
                    let result = list.handle_mouse(m)?;
                    list.events.push(mouse_event(result));
                }
                Some(Common::Kitty(on)) => keys::set_kitty_protocol_active(on)?,
                None => {
                    if let Some(pair) = field(op, "updateValue") {
                        let id = text(pair.get(0)).unwrap_or_default();
                        list.update_value(&id, text(pair.get(1)).unwrap_or_default());
                    } else if let Some(id) = text(field(op, "selectItem")) {
                        list.select_item(&id);
                    }
                }
            }
        }
        Ok(list.events)
    })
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

/// What `Input` called back: `onSubmit(value)` or `onEscape()`.
enum InputSignal {
    Submit(Vec<u16>),
    Escape,
}

struct Input {
    value: Vec<u16>,
    cursor: usize,
    prompt: String,
    placeholder: String,
    placeholder_style: Wrap,
    rendered_start: f64,
    focused: bool,
    paste: Vec<u16>,
    in_paste: bool,
    kill_ring: editor::KillRing,
    last: Last,
    undo: Vec<(Vec<u16>, usize)>,
}

impl Input {
    fn new(options: Option<&Value>) -> Input {
        let o = options.filter(|o| !o.is_null());
        let get = |k| o.and_then(|o| field(o, k)).filter(|v| !v.is_null());
        Input {
            value: Vec::new(),
            cursor: 0,
            prompt: get("prompt")
                .map_or_else(|| "> ".into(), |p| text(Some(p)).unwrap_or_default()),
            placeholder: get("placeholder")
                .map_or_else(String::new, |p| text(Some(p)).unwrap_or_default()),
            placeholder_style: Wrap::read(o, "placeholderStyle"),
            rendered_start: 0.0,
            focused: false,
            paste: Vec::new(),
            in_paste: false,
            kill_ring: editor::KillRing::default(),
            last: Last::None,
            undo: Vec::new(),
        }
    }

    fn set_value(&mut self, value: Vec<u16>) {
        self.cursor = self.cursor.min(value.len());
        self.value = value;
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

    fn handle_mouse(&mut self, event: &Value) -> Result<Option<Value>, String> {
        let y = event.get("y").and_then(js::as_number);
        if !mouse_is(event, "type", "press") || !mouse_is(event, "button", "left") || y != Some(0.0)
        {
            return Ok(None);
        }
        let target = self.rendered_start + js_max(0.0, mouse_num(event, "x") - 2.0);
        let (mut column, mut index) = (0.0, 0);
        self.cursor = self.value.len();
        for g in decode(&self.value).graphemes(true) {
            let next = column + vw(g)?;
            if target < next {
                self.cursor = index;
                break;
            }
            column = next;
            index += len16(g);
        }
        self.last = Last::None;
        Ok(handled(&[("focus", true)]))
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

/// Port of `input` (`rust/list-input-wrap/wrap.ts:235`).
pub fn input(
    options: Option<serde_json::Value>,
    ops: serde_json::Value,
) -> Result<Vec<Vec<serde_json::Value>>, String> {
    with_kitty_reset(|| {
        let mut events = Vec::new();
        let mut field_ = Input::new(options.as_ref());
        for op in ops_of(&ops)? {
            match common(op)? {
                Some(Common::Render(w)) => {
                    let line = field_.render(w)?;
                    events.push(render_event(&[line]));
                }
                Some(Common::Input(data)) => {
                    let mut signals = Vec::new();
                    field_.handle_input(&data, &mut signals)?;
                    for s in signals {
                        events.push(match s {
                            InputSignal::Submit(v) => vec![json!("submit"), out(&decode(&v))],
                            InputSignal::Escape => vec![json!("escape")],
                        });
                    }
                }
                Some(Common::Mouse(m)) => {
                    let result = field_.handle_mouse(m)?;
                    events.push(mouse_event(result));
                }
                Some(Common::Kitty(on)) => keys::set_kitty_protocol_active(on)?,
                None => {
                    if let Some(value) = field(op, "setValue") {
                        field_.set_value(
                            js::string_units(value).ok_or("TypeError: setValue is not a string")?,
                        );
                    } else if truthy(field(op, "getValue")) {
                        events.push(vec![json!("value"), out(&decode(&field_.value))]);
                    } else if let Some(f) = field(op, "focused") {
                        field_.focused = truthy(Some(f));
                    }
                }
            }
        }
        Ok(events)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    #[test]
    fn lone_surrogates_round_trip_as_zero_width_graphemes() {
        let units = vec![0x61, 0xD83D, 0x62, 0xDE00];
        let s = decode(&units);
        assert_eq!(encode(&s), units);
        assert_eq!(len16(&s), 4);
        assert_eq!(graphemes(&units), vec![1, 1, 1, 1]);
        assert_eq!(vw(&s), Ok(2.0));
        assert_eq!(out(&s), json!([0x61, 0xD83D, 0x62, 0xDE00]));
        assert_eq!(out("é"), json!("é"));
    }

    #[test]
    fn typed_surrogate_halves_join_into_one_emoji() {
        let mut field = Input::new(None);
        let mut signals = Vec::new();
        for unit in u("a😀") {
            field
                .handle_input(&[unit], &mut signals)
                .unwrap_or_else(|e| unreachable!("{e}"));
        }
        assert_eq!(field.value, u("a😀"));
        field
            .handle_input(&u("\x1b[D"), &mut signals)
            .unwrap_or_else(|e| unreachable!("{e}"));
        assert_eq!(field.cursor, 1);
        assert!(signals.is_empty());
    }

    #[test]
    fn kill_and_yank_pop_cycle() {
        let mut field = Input::new(None);
        let mut signals = Vec::new();
        let mut key = |f: &mut Input, k: &str| {
            f.handle_input(&u(k), &mut signals)
                .unwrap_or_else(|e| unreachable!("{e}"))
        };
        field.set_value(u("one two"));
        key(&mut field, "\x05");
        key(&mut field, "\x17");
        key(&mut field, "\x02");
        key(&mut field, "\x17");
        key(&mut field, "\x19");
        assert_eq!(decode(&field.value), "one ");
        key(&mut field, "\x1by");
        assert_eq!(decode(&field.value), "two ");
        assert_eq!(field.cursor, 3);
    }

    #[test]
    fn select_list_wraps_and_pages() {
        let items = (0..12)
            .map(|i| json!({ "value": format!("v{i}"), "label": format!("L{i}") }))
            .collect();
        let mut list = SelectList::new(items, 5.0, SelectTheme::default());
        let mut signals = Vec::new();
        list.handle_input("\x1b[A", &mut signals)
            .unwrap_or_else(|e| unreachable!("{e}"));
        assert_eq!(list.selected, 11.0);
        list.handle_input("\x1b[B", &mut signals)
            .unwrap_or_else(|e| unreachable!("{e}"));
        list.handle_input("\x1b[6~", &mut signals)
            .unwrap_or_else(|e| unreachable!("{e}"));
        assert_eq!(list.selected, 5.0);
        assert_eq!(signals.len(), 3);
        let lines = list.render(40.0).unwrap_or_else(|e| unreachable!("{e}"));
        assert_eq!(lines.last().map(String::as_str), Some("  (6/12)"));
        assert!(lines.contains(&"→ L5".to_string()));
    }
}
