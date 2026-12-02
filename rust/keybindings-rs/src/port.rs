//! The Rust port of `packages/tui/src/keybindings.ts`: `KeybindingsManager`. The JSON values
//! it holds keep JS's shapes, so junk definitions and bindings fail where the original does.

#![forbid(unsafe_code)]

use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};

use indexmap::IndexMap;
use regex::Regex;
use serde_json::{Map, Value, json};

use crate::js;

/// Names `in` finds on every plain object through `Object.prototype`.
const OBJECT_PROTOTYPE: [&str; 12] = [
    "constructor",
    "hasOwnProperty",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toLocaleString",
    "toString",
    "valueOf",
    "__proto__",
    "__defineGetter__",
    "__defineSetter__",
    "__lookupGetter__",
    "__lookupSetter__",
];

/// `String(value)` for a primitive, as JS error messages and property keys print it.
fn js_string(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        v if js::is_undefined(v) => "undefined".into(),
        v if js::as_number(v).is_some() => js::number_to_string(js::as_number(v).unwrap_or(0.0)),
        Value::Array(items) => items
            .iter()
            .map(|v| {
                if v.is_null() || js::is_undefined(v) {
                    String::new()
                } else {
                    js_string(v)
                }
            })
            .collect::<Vec<_>>()
            .join(","),
        _ => "[object Object]".into(),
    }
}

/// A plain object, not one of the wire's `$undefined` / `$num` markers.
fn as_object(value: &Value) -> Option<&Map<String, Value>> {
    value
        .as_object()
        .filter(|_| !js::is_undefined(value) && js::as_number(value).is_none())
}

/// The characters of a string with their UTF-16 index keys.
fn string_entries(s: &str) -> Vec<(String, Value)> {
    let mut index = 0;
    s.chars()
        .map(|c| {
            // shortcut: an astral character stays one entry; JS splits it into two surrogates.
            let entry = (index.to_string(), Value::String(c.into()));
            index += c.len_utf16();
            entry
        })
        .collect()
}

/// `Object.entries(value)`.
fn entries(value: &Value) -> Result<Vec<(String, Value)>, String> {
    if value.is_null() || js::is_undefined(value) {
        return Err("TypeError: Cannot convert undefined or null to object".into());
    }
    Ok(match value {
        Value::Array(items) => items
            .iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v.clone()))
            .collect(),
        Value::String(s) => string_entries(s),
        v => as_object(v).map_or_else(Vec::new, |o| {
            o.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
        }),
    })
}

/// `key in value`.
fn has_property(key: &str, value: &Value) -> Result<bool, String> {
    let inherited = OBJECT_PROTOTYPE.contains(&key);
    match value {
        // shortcut: Array.prototype methods (`map`, `push`, ...) are not listed.
        Value::Array(items) => {
            Ok(key == "length" || key.parse::<usize>().is_ok_and(|i| i < items.len()) || inherited)
        }
        v => match as_object(v) {
            Some(o) => Ok(o.contains_key(key) || inherited),
            None => Err(format!(
                "TypeError: Cannot use 'in' operator to search for '{key}' in {}",
                js_string(v)
            )),
        },
    }
}

/// `value[key]`, undefined when missing.
fn get_property(value: &Value, key: &str) -> Result<Value, String> {
    if value.is_null() || js::is_undefined(value) {
        return Err(format!(
            "TypeError: Cannot read properties of {} (reading '{key}')",
            js_string(value)
        ));
    }
    let found = match value {
        Value::Array(items) if key == "length" => Some(json!(items.len())),
        Value::Array(items) => key
            .parse::<usize>()
            .ok()
            .and_then(|i| items.get(i).cloned()),
        Value::String(s) if key == "length" => Some(json!(s.encode_utf16().count())),
        Value::String(s) => string_entries(s)
            .into_iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v),
        // shortcut: inherited `Object.prototype` members (functions) read as undefined.
        v => as_object(v).and_then(|o| o.get(key).cloned()),
    };
    Ok(found.unwrap_or_else(js::undefined))
}

/// SameValueZero, as `Set` and `Map` compare keys. Objects are never equal: each JSON value
/// stands for a distinct JS object.
fn same_value_zero(a: &Value, b: &Value) -> bool {
    match (js::as_number(a), js::as_number(b)) {
        (Some(x), Some(y)) => x == y || (x.is_nan() && y.is_nan()),
        _ if js::is_undefined(a) || js::is_undefined(b) => {
            js::is_undefined(a) && js::is_undefined(b)
        }
        _ => !a.is_object() && !a.is_array() && a == b,
    }
}

fn normalize_keys(keys: &Value) -> Vec<Value> {
    if js::is_undefined(keys) {
        return Vec::new();
    }
    let list = match keys {
        Value::Array(items) => items.as_slice(),
        other => std::slice::from_ref(other),
    };
    let mut result: Vec<Value> = Vec::new();
    for key in list {
        if !result.iter().any(|seen| same_value_zero(seen, key)) {
            result.push(key.clone());
        }
    }
    result
}

/// Port of class `KeybindingsManager` (`packages/tui/src/keybindings.ts:231`).
pub struct KeybindingsManager {
    definitions: Value,
    user_bindings: Value,
    keys_by_id: IndexMap<String, Vec<Value>>,
    conflicts: Vec<(Value, Vec<String>)>,
}

impl KeybindingsManager {
    /// Port of `KeybindingsManager` constructor (`packages/tui/src/keybindings.ts:231`).
    /// `user_bindings` stays a `Value`: JS's default applies to undefined only, and null throws.
    pub fn new(definitions: Value, user_bindings: Value) -> Result<Self, String> {
        let user_bindings = if js::is_undefined(&user_bindings) {
            json!({})
        } else {
            user_bindings
        };
        let mut manager = Self {
            definitions,
            user_bindings,
            keys_by_id: IndexMap::new(),
            conflicts: Vec::new(),
        };
        manager.rebuild()?;
        Ok(manager)
    }

    /// Mutates in the original's order, so a throw leaves the same partial state.
    fn rebuild(&mut self) -> Result<(), String> {
        self.keys_by_id.clear();
        self.conflicts.clear();

        let mut user_claims: Vec<(Value, Vec<String>)> = Vec::new();
        for (keybinding, keys) in entries(&self.user_bindings)? {
            if !has_property(&keybinding, &self.definitions)? {
                continue;
            }
            for key in normalize_keys(&keys) {
                match user_claims
                    .iter_mut()
                    .find(|(k, _)| same_value_zero(k, &key))
                {
                    Some((_, claimants)) if claimants.contains(&keybinding) => {}
                    Some((_, claimants)) => claimants.push(keybinding.clone()),
                    None => user_claims.push((key, vec![keybinding.clone()])),
                }
            }
        }
        self.conflicts = user_claims
            .into_iter()
            .filter(|(_, claimants)| claimants.len() > 1)
            .collect();

        for (id, definition) in entries(&self.definitions)? {
            let user_keys = get_property(&self.user_bindings, &id)?;
            let keys = if js::is_undefined(&user_keys) {
                normalize_keys(&get_property(&definition, "defaultKeys")?)
            } else {
                normalize_keys(&user_keys)
            };
            self.keys_by_id.insert(id, keys);
        }
        Ok(())
    }

    fn keys(&self, keybinding: &Value) -> &[Value] {
        keybinding
            .as_str()
            .and_then(|id| self.keys_by_id.get(id))
            .map_or(&[], Vec::as_slice)
    }

    /// Port of `KeybindingsManager.matches` (`packages/tui/src/keybindings.ts:270`).
    pub fn matches(&mut self, data: String, keybinding: Value) -> Result<bool, String> {
        for key in self.keys(&keybinding) {
            if matches_key(&data, key)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Port of `KeybindingsManager.getKeys` (`packages/tui/src/keybindings.ts:278`).
    pub fn get_keys(&mut self, keybinding: Value) -> Result<Vec<Value>, String> {
        Ok(self.keys(&keybinding).to_vec())
    }

    /// Port of `KeybindingsManager.getDefinition` (`packages/tui/src/keybindings.ts:282`).
    pub fn get_definition(&mut self, keybinding: Value) -> Result<Value, String> {
        get_property(&self.definitions, &js_string(&keybinding))
    }

    /// Port of `KeybindingsManager.getConflicts` (`packages/tui/src/keybindings.ts:286`).
    pub fn get_conflicts(&mut self) -> Result<Vec<Value>, String> {
        Ok(self
            .conflicts
            .iter()
            .map(|(key, keybindings)| json!({ "key": key, "keybindings": keybindings }))
            .collect())
    }

    /// Port of `KeybindingsManager.setUserBindings` (`packages/tui/src/keybindings.ts:290`).
    pub fn set_user_bindings(&mut self, user_bindings: Value) -> Result<(), String> {
        self.user_bindings = user_bindings;
        self.rebuild()
    }

    /// Port of `KeybindingsManager.getUserBindings` (`packages/tui/src/keybindings.ts:295`).
    pub fn get_user_bindings(&mut self) -> Result<Value, String> {
        let spread = match &self.user_bindings {
            Value::Array(_) | Value::String(_) => entries(&self.user_bindings)?,
            v => as_object(v).map_or_else(Vec::new, |o| {
                o.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
            }),
        };
        Ok(Value::Object(spread.into_iter().collect()))
    }

    /// Port of `KeybindingsManager.getResolvedBindings` (`packages/tui/src/keybindings.ts:299`).
    pub fn get_resolved_bindings(&mut self) -> Result<Value, String> {
        let mut resolved = Map::new();
        for (id, _) in entries(&self.definitions)? {
            let keys = self.keys_by_id.get(&id).map_or(&[][..], Vec::as_slice);
            let value = match keys {
                [only] => only.clone(),
                many => Value::Array(many.to_vec()),
            };
            resolved.insert(id, value);
        }
        Ok(Value::Object(resolved))
    }
}

// ---------------------------------------------------------------------------------------------
// `matchesKey` and what it needs from `packages/tui/src/keys.ts`.
// shared with keys-rs (copied from rust/keys-rs/src/port.rs)
// ---------------------------------------------------------------------------------------------

static KITTY_PROTOCOL_ACTIVE: AtomicBool = AtomicBool::new(false);

fn kitty_active() -> bool {
    KITTY_PROTOCOL_ACTIVE.load(Ordering::Relaxed)
}

// JS `\d` without the `u` flag is ASCII, and `$` without `m` is the end of the string.
fn re(pattern: &str) -> Regex {
    // INFALLIBLE: constant patterns.
    Regex::new(pattern).unwrap()
}
static CSI_U: LazyLock<Regex> = LazyLock::new(|| {
    re(r"^\x1b\[([0-9]+)(?::([0-9]*))?(?::([0-9]+))?(?:;([0-9]+))?(?::([0-9]+))?u$")
});
static ARROW: LazyLock<Regex> = LazyLock::new(|| re(r"^\x1b\[1;([0-9]+)(?::([0-9]+))?([ABCD])$"));
static FUNC: LazyLock<Regex> =
    LazyLock::new(|| re(r"^\x1b\[([0-9]+)(?:;([0-9]+))?(?::([0-9]+))?~$"));
static HOME_END: LazyLock<Regex> = LazyLock::new(|| re(r"^\x1b\[1;([0-9]+)(?::([0-9]+))?([HF])$"));
static F_KEY: LazyLock<Regex> =
    LazyLock::new(|| re(r"^\x1b\[(?:1;([0-9]+)(?::([0-9]+))?)?([PQS])$"));
static MODIFY_OTHER_KEYS: LazyLock<Regex> = LazyLock::new(|| re(r"^\x1b\[27;([0-9]+);([0-9]+)~$"));

const SYMBOL_KEYS: &str = "`-=[]\\;',./!@#$%^&*()_+|~{}:<>?";
const SHIFTED_SYMBOL_KEYS: &str = "~!@#$%^&*()_+|{}:<>?";

const SHIFT: i32 = 1;
const ALT: i32 = 2;
const CTRL: i32 = 4;
const SUPER: i32 = 8;
const LOCK_MASK: i32 = 64 + 128;

const ESCAPE: f64 = 27.0;
const TAB: f64 = 9.0;
const ENTER: f64 = 13.0;
const SPACE: f64 = 32.0;
const BACKSPACE: f64 = 127.0;
const KP_ENTER: f64 = 57414.0;

const UP: f64 = -1.0;
const DOWN: f64 = -2.0;
const RIGHT: f64 = -3.0;
const LEFT: f64 = -4.0;

const DELETE: f64 = -10.0;
const INSERT: f64 = -11.0;
const PAGE_UP: f64 = -12.0;
const PAGE_DOWN: f64 = -13.0;
const HOME: f64 = -14.0;
const END: f64 = -15.0;
const F1: f64 = -21.0;
const F12: f64 = -32.0;

/// JS `ToInt32`, what bitwise operators apply to a number.
fn to_int32(x: f64) -> i32 {
    if !x.is_finite() {
        return 0;
    }
    x.trunc().rem_euclid(4_294_967_296.0) as u32 as i32
}

/// JS `ToUint16`, what `String.fromCharCode` applies to a number.
fn to_uint16(x: f64) -> u16 {
    if !x.is_finite() {
        return 0;
    }
    x.trunc().rem_euclid(65_536.0) as u16
}

fn in_set(set: &str, unit: u16) -> bool {
    u8::try_from(unit).is_ok_and(|b| set.as_bytes().contains(&b))
}

/// `SET.has(String.fromCharCode(n))`
fn has_char_code(set: &str, n: f64) -> bool {
    in_set(set, to_uint16(n))
}

/// `parseInt` of an ASCII digit string.
fn parse_int(digits: &str) -> f64 {
    digits.parse().unwrap_or(f64::NAN)
}

fn normalize_kitty_functional_codepoint(cp: f64) -> f64 {
    match cp {
        57399.0..=57408.0 if cp.fract() == 0.0 => cp - 57399.0 + 48.0,
        57409.0 => 46.0,
        57410.0 => 47.0,
        57411.0 => 42.0,
        57412.0 => 45.0,
        57413.0 => 43.0,
        57415.0 => 61.0,
        57416.0 => 44.0,
        57417.0 => LEFT,
        57418.0 => RIGHT,
        57419.0 => UP,
        57420.0 => DOWN,
        57421.0 => PAGE_UP,
        57422.0 => PAGE_DOWN,
        57423.0 => HOME,
        57424.0 => END,
        57425.0 => INSERT,
        57426.0 => DELETE,
        _ => cp,
    }
}

fn normalize_shifted_letter_identity_codepoint(cp: f64, modifier: f64) -> f64 {
    let effective = to_int32(modifier) & !LOCK_MASK;
    if effective & SHIFT != 0 && (65.0..=90.0).contains(&cp) {
        cp + 32.0
    } else {
        cp
    }
}

/// `getLogicalShiftedSymbolCandidate`: the symbol's codepoint and the modifier without Shift.
fn logical_shifted_symbol(cp: Option<f64>, modifier: f64, allowed: &str) -> Option<(f64, i32)> {
    let cp = cp?;
    if to_int32(modifier) & SHIFT == 0 {
        return None;
    }
    let normalized = normalize_kitty_functional_codepoint(cp);
    has_char_code(allowed, normalized).then_some((normalized, to_int32(modifier) & !SHIFT))
}

fn legacy_key_sequences(key: &str) -> &'static [&'static str] {
    match key {
        "up" => &["\x1b[A", "\x1bOA"],
        "down" => &["\x1b[B", "\x1bOB"],
        "right" => &["\x1b[C", "\x1bOC"],
        "left" => &["\x1b[D", "\x1bOD"],
        "home" => &["\x1b[H", "\x1bOH", "\x1b[1~", "\x1b[7~"],
        "end" => &["\x1b[F", "\x1bOF", "\x1b[4~", "\x1b[8~"],
        "insert" => &["\x1b[2~"],
        "delete" => &["\x1b[3~"],
        "pageup" => &["\x1b[5~", "\x1b[[5~"],
        "pagedown" => &["\x1b[6~", "\x1b[[6~"],
        "clear" => &["\x1b[E", "\x1bOE"],
        "f1" => &["\x1bOP", "\x1b[11~", "\x1b[[A"],
        "f2" => &["\x1bOQ", "\x1b[12~", "\x1b[[B"],
        "f3" => &["\x1bOR", "\x1b[13~", "\x1b[[C"],
        "f4" => &["\x1bOS", "\x1b[14~", "\x1b[[D"],
        "f5" => &["\x1b[15~", "\x1b[[E"],
        "f6" => &["\x1b[17~"],
        "f7" => &["\x1b[18~"],
        "f8" => &["\x1b[19~"],
        "f9" => &["\x1b[20~"],
        "f10" => &["\x1b[21~"],
        "f11" => &["\x1b[23~"],
        "f12" => &["\x1b[24~"],
        _ => &[],
    }
}

/// `LEGACY_SHIFT_SEQUENCES` and `LEGACY_CTRL_SEQUENCES`: one sequence per key.
fn legacy_modifier_sequence(key: &str, ctrl: bool) -> Option<&'static str> {
    Some(match (key, ctrl) {
        ("up", false) => "\x1b[a",
        ("down", false) => "\x1b[b",
        ("right", false) => "\x1b[c",
        ("left", false) => "\x1b[d",
        ("clear", false) => "\x1b[e",
        ("insert", false) => "\x1b[2$",
        ("delete", false) => "\x1b[3$",
        ("pageup", false) => "\x1b[5$",
        ("pagedown", false) => "\x1b[6$",
        ("home", false) => "\x1b[7$",
        ("end", false) => "\x1b[8$",
        ("up", true) => "\x1bOa",
        ("down", true) => "\x1bOb",
        ("right", true) => "\x1bOc",
        ("left", true) => "\x1bOd",
        ("clear", true) => "\x1bOe",
        ("insert", true) => "\x1b[2^",
        ("delete", true) => "\x1b[3^",
        ("pageup", true) => "\x1b[5^",
        ("pagedown", true) => "\x1b[6^",
        ("home", true) => "\x1b[7^",
        ("end", true) => "\x1b[8^",
        _ => return None,
    })
}

fn matches_legacy_modifier_sequence(data: &str, key: &str, modifier: i32) -> bool {
    let ctrl = match modifier {
        SHIFT => false,
        CTRL => true,
        _ => return false,
    };
    legacy_modifier_sequence(key, ctrl) == Some(data)
}

/// `ParsedKittySequence`, without the event type, which no caller reads.
struct Kitty {
    codepoint: f64,
    shifted_key: Option<f64>,
    base_layout_key: Option<f64>,
    modifier: f64,
}

fn parse_kitty_sequence(data: &str) -> Option<Kitty> {
    let simple = |codepoint, mod_value: f64| Kitty {
        codepoint,
        shifted_key: None,
        base_layout_key: None,
        modifier: mod_value - 1.0,
    };
    if let Some(m) = CSI_U.captures(data) {
        return Some(Kitty {
            codepoint: parse_int(&m[1]),
            shifted_key: m
                .get(2)
                .filter(|g| !g.is_empty())
                .map(|g| parse_int(g.as_str())),
            base_layout_key: m.get(3).map(|g| parse_int(g.as_str())),
            modifier: m.get(4).map_or(1.0, |g| parse_int(g.as_str())) - 1.0,
        });
    }
    if let Some(m) = ARROW.captures(data) {
        let cp = match &m[3] {
            "A" => UP,
            "B" => DOWN,
            "C" => RIGHT,
            _ => LEFT,
        };
        return Some(simple(cp, parse_int(&m[1])));
    }
    if let Some(m) = FUNC.captures(data) {
        let cp = match parse_int(&m[1]) {
            2.0 => Some(INSERT),
            3.0 => Some(DELETE),
            5.0 => Some(PAGE_UP),
            6.0 => Some(PAGE_DOWN),
            7.0 => Some(HOME),
            8.0 => Some(END),
            n @ 11.0..=15.0 => Some(F1 - (n - 11.0)),
            n @ 17.0..=21.0 => Some(F1 - (n - 12.0)),
            23.0 => Some(-31.0),
            24.0 => Some(F12),
            _ => None,
        };
        if let Some(cp) = cp {
            return Some(simple(cp, m.get(2).map_or(1.0, |g| parse_int(g.as_str()))));
        }
    }
    if let Some(m) = HOME_END.captures(data) {
        let cp = if &m[3] == "H" { HOME } else { END };
        return Some(simple(cp, parse_int(&m[1])));
    }
    if let Some(m) = F_KEY.captures(data) {
        let cp = match &m[3] {
            "P" => F1,
            "Q" => -22.0,
            _ => -24.0,
        };
        return Some(simple(cp, m.get(1).map_or(1.0, |g| parse_int(g.as_str()))));
    }
    None
}

fn matches_kitty_sequence(data: &str, expected_codepoint: f64, expected_modifier: i32) -> bool {
    let Some(parsed) = parse_kitty_sequence(data) else {
        return false;
    };
    let actual_mod = to_int32(parsed.modifier) & !LOCK_MASK;
    let expected_mod = expected_modifier & !LOCK_MASK;
    let normalized = normalize_shifted_letter_identity_codepoint(
        normalize_kitty_functional_codepoint(parsed.codepoint),
        parsed.modifier,
    );
    let normalized_expected = normalize_shifted_letter_identity_codepoint(
        normalize_kitty_functional_codepoint(expected_codepoint),
        f64::from(expected_modifier),
    );
    if actual_mod == expected_mod && normalized == normalized_expected {
        return true;
    }
    if let Some((cp, m)) =
        logical_shifted_symbol(parsed.shifted_key, f64::from(actual_mod), SYMBOL_KEYS)
        && m & !LOCK_MASK == expected_mod
        && cp == normalize_kitty_functional_codepoint(expected_codepoint)
    {
        return true;
    }
    if actual_mod != expected_mod {
        return false;
    }
    if parsed.base_layout_key == Some(expected_codepoint) {
        let is_latin_letter = (97.0..=122.0).contains(&normalized);
        if !is_latin_letter && !has_char_code(SYMBOL_KEYS, normalized) {
            return true;
        }
    }
    false
}

/// `parseModifyOtherKeysSequence`: codepoint and modifier.
fn parse_modify_other_keys(data: &str) -> Option<(f64, f64)> {
    let m = MODIFY_OTHER_KEYS.captures(data)?;
    Some((parse_int(&m[2]), parse_int(&m[1]) - 1.0))
}

fn matches_modify_other_keys(data: &str, keycode: f64, modifier: i32) -> bool {
    parse_modify_other_keys(data).is_some_and(|(cp, m)| cp == keycode && m == f64::from(modifier))
}

fn is_windows_terminal_session() -> bool {
    let set = |k| std::env::var_os(k).is_some_and(|v| !v.is_empty());
    set("WT_SESSION") && !set("SSH_CONNECTION") && !set("SSH_CLIENT") && !set("SSH_TTY")
}

fn matches_raw_backspace(data: &str, expected_modifier: i32) -> bool {
    match data {
        "\x7f" => expected_modifier == 0,
        "\x08" if is_windows_terminal_session() => expected_modifier == CTRL,
        "\x08" => expected_modifier == 0,
        _ => false,
    }
}

/// `rawCtrlChar` for a single ASCII key.
fn raw_ctrl_char(key: u8) -> Option<String> {
    let c = key.to_ascii_lowercase();
    if c.is_ascii_lowercase() || matches!(c, b'[' | b'\\' | b']' | b'_') {
        return Some(char::from(c & 0x1f).to_string());
    }
    (c == b'-').then(|| "\x1f".to_string())
}

fn matches_printable_modify_other_keys(data: &str, keycode: f64, expected_modifier: i32) -> bool {
    let Some((cp, modifier)) = parse_modify_other_keys(data) else {
        return false;
    };
    let expected = f64::from(expected_modifier);
    if modifier == expected
        && normalize_shifted_letter_identity_codepoint(cp, modifier)
            == normalize_shifted_letter_identity_codepoint(keycode, expected)
    {
        return true;
    }
    logical_shifted_symbol(Some(cp), modifier, SHIFTED_SYMBOL_KEYS)
        .is_some_and(|(c, m)| m == expected_modifier && c == keycode)
}

/// `parseKeyId`: the lowercased key and the modifier bits.
fn parse_key_id(key_id: &str) -> Option<(String, i32)> {
    let mut key = key_id.to_lowercase();
    let mut modifier = 0;
    while let Some((name, bit)) = [
        ("shift", SHIFT),
        ("alt", ALT),
        ("ctrl", CTRL),
        ("super", SUPER),
    ]
    .into_iter()
    .find(|(name, _)| key.starts_with(name) && key[name.len()..].starts_with('+'))
    {
        if modifier & bit != 0 {
            return None;
        }
        modifier |= bit;
        key = key[name.len() + 1..].to_string();
    }
    if key.is_empty() || (key.contains('+') && key != "+") {
        return None;
    }
    Some((key, modifier))
}

/// The keys whose legacy, modified-legacy and Kitty forms follow one pattern.
fn navigation_codepoint(key: &str) -> Option<f64> {
    Some(match key {
        "insert" => INSERT,
        "delete" => DELETE,
        "home" => HOME,
        "end" => END,
        "pageup" => PAGE_UP,
        "pagedown" => PAGE_DOWN,
        "up" => UP,
        "down" => DOWN,
        "left" => LEFT,
        "right" => RIGHT,
        _ => return None,
    })
}

fn function_key_codepoint(key: &str) -> Option<f64> {
    let n: u8 = key.strip_prefix('f')?.parse().ok()?;
    (key.len() <= 3 && (1..=12).contains(&n) && !key[1..].starts_with('0'))
        .then(|| F1 - f64::from(n - 1))
}

fn matches_key_str(data: &str, key: &str, modifier: i32) -> bool {
    let kitty = kitty_active();
    let k = |cp, m| matches_kitty_sequence(data, cp, m);
    let mo = |cp, m| matches_modify_other_keys(data, cp, m);
    let legacy = |key| legacy_key_sequences(key).contains(&data);
    match key {
        "escape" | "esc" => {
            return modifier == 0 && (data == "\x1b" || k(ESCAPE, 0) || mo(ESCAPE, 0));
        }
        "space" => {
            if !kitty
                && ((modifier == CTRL && data == "\x00") || (modifier == ALT && data == "\x1b "))
            {
                return true;
            }
            if modifier == 0 {
                return data == " " || k(SPACE, 0) || mo(SPACE, 0);
            }
            return k(SPACE, modifier) || mo(SPACE, modifier);
        }
        "tab" => {
            return match modifier {
                SHIFT => data == "\x1b[Z" || k(TAB, SHIFT) || mo(TAB, SHIFT),
                0 => data == "\t" || k(TAB, 0),
                _ => k(TAB, modifier) || mo(TAB, modifier),
            };
        }
        "enter" | "return" => {
            let csi = |m| k(ENTER, m) || k(KP_ENTER, m);
            return match modifier {
                SHIFT => {
                    csi(SHIFT) || mo(ENTER, SHIFT) || (kitty && (data == "\x1b\r" || data == "\n"))
                }
                ALT => csi(ALT) || mo(ENTER, ALT) || (!kitty && data == "\x1b\r"),
                0 => data == "\r" || (!kitty && data == "\n") || data == "\x1bOM" || csi(0),
                _ => csi(modifier) || mo(ENTER, modifier),
            };
        }
        "backspace" => {
            return match modifier {
                ALT => {
                    data == "\x1b\x7f"
                        || data == "\x1b\x08"
                        || k(BACKSPACE, ALT)
                        || mo(BACKSPACE, ALT)
                }
                CTRL | 0 => {
                    matches_raw_backspace(data, modifier)
                        || k(BACKSPACE, modifier)
                        || mo(BACKSPACE, modifier)
                }
                _ => k(BACKSPACE, modifier) || mo(BACKSPACE, modifier),
            };
        }
        "clear" => {
            return if modifier == 0 {
                legacy(key)
            } else {
                matches_legacy_modifier_sequence(data, key, modifier)
            };
        }
        _ => {}
    }
    if let Some(cp) = navigation_codepoint(key) {
        let special = match (key, modifier) {
            ("up", ALT) => Some(data == "\x1bp"),
            ("down", ALT) => Some(data == "\x1bn"),
            ("left", ALT) => {
                Some(data == "\x1b[1;3D" || (!kitty && data == "\x1bB") || data == "\x1bb")
            }
            ("right", ALT) => {
                Some(data == "\x1b[1;3C" || (!kitty && data == "\x1bF") || data == "\x1bf")
            }
            ("left", CTRL) => {
                Some(data == "\x1b[1;5D" || matches_legacy_modifier_sequence(data, key, CTRL))
            }
            ("right", CTRL) => {
                Some(data == "\x1b[1;5C" || matches_legacy_modifier_sequence(data, key, CTRL))
            }
            _ => None,
        };
        if let Some(hit) = special {
            return hit || k(cp, modifier);
        }
        if modifier == 0 {
            return legacy(key) || k(cp, 0);
        }
        return matches_legacy_modifier_sequence(data, key, modifier) || k(cp, modifier);
    }
    if let Some(cp) = function_key_codepoint(key) {
        return (modifier == 0 && legacy(key)) || k(cp, modifier);
    }

    let &[byte] = key.as_bytes() else {
        return false;
    };
    let is_letter = byte.is_ascii_lowercase();
    let is_digit = byte.is_ascii_digit();
    if !(is_letter || is_digit || in_set(SYMBOL_KEYS, u16::from(byte))) {
        return false;
    }
    let codepoint = f64::from(byte);
    let raw_ctrl = raw_ctrl_char(byte);
    let pmo = |m| matches_printable_modify_other_keys(data, codepoint, m);
    if modifier == CTRL + ALT
        && !kitty
        && let Some(raw) = &raw_ctrl
        && data.strip_prefix('\x1b') == Some(raw.as_str())
    {
        return true;
    }
    if modifier == ALT && !kitty && data.strip_prefix('\x1b') == Some(key) {
        return true;
    }
    match modifier {
        CTRL => raw_ctrl.as_deref() == Some(data) || k(codepoint, CTRL) || pmo(CTRL),
        SHIFT => {
            (is_letter && data == key.to_ascii_uppercase()) || k(codepoint, SHIFT) || pmo(SHIFT)
        }
        0 => data == key || k(codepoint, 0) || pmo(0),
        _ => k(codepoint, modifier) || pmo(modifier),
    }
}

/// Port of `matchesKey` (`packages/tui/src/keys.ts:909`).
/// Port of `matchesKey` (`packages/tui/src/keys.ts:909`).
fn matches_key(data: &str, key_id: &Value) -> Result<bool, String> {
    let key_id = match key_id {
        Value::String(s) => s.clone(),
        Value::Null => {
            return Err("TypeError: Cannot read properties of null (reading 'toLowerCase')".into());
        }
        v if js::is_undefined(v) => {
            return Err(
                "TypeError: Cannot read properties of undefined (reading 'toLowerCase')".into(),
            );
        }
        v => match js::string_units(v) {
            // shortcut: lone surrogates become U+FFFD; no key name holds one.
            Some(units) => String::from_utf16_lossy(&units),
            None => return Err("TypeError: keyId.toLowerCase is not a function".into()),
        },
    };
    Ok(parse_key_id(&key_id).is_some_and(|(key, modifier)| matches_key_str(data, &key, modifier)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn defs() -> Value {
        json!({
            "a": {"defaultKeys": ["ctrl+a", "ctrl+a", "home"]},
            "b": {"defaultKeys": "enter"},
        })
    }

    #[test]
    fn defaults_dedupe_and_match() {
        let mut m = KeybindingsManager::new(defs(), js::undefined()).unwrap();
        assert_eq!(
            m.get_keys(json!("a")).unwrap(),
            vec![json!("ctrl+a"), json!("home")]
        );
        assert!(m.matches("\x01".into(), json!("a")).unwrap());
        assert!(m.matches("\r".into(), json!("b")).unwrap());
        assert!(!m.matches("\r".into(), json!("missing")).unwrap());
        assert_eq!(
            m.get_resolved_bindings().unwrap(),
            json!({"a": ["ctrl+a", "home"], "b": "enter"})
        );
    }

    #[test]
    fn user_conflicts_keep_claim_order() {
        let user = json!({"a": "ctrl+x", "b": ["ctrl+x"], "toString": "ctrl+x", "zz": "ctrl+x"});
        let mut m = KeybindingsManager::new(defs(), user).unwrap();
        assert_eq!(
            m.get_conflicts().unwrap(),
            vec![json!({"key": "ctrl+x", "keybindings": ["a", "b", "toString"]})]
        );
        assert_eq!(m.get_keys(json!("b")).unwrap(), vec![json!("ctrl+x")]);
    }

    #[test]
    fn failed_rebuild_leaves_cleared_state() {
        let mut m = KeybindingsManager::new(defs(), js::undefined()).unwrap();
        assert!(m.set_user_bindings(Value::Null).is_err());
        assert!(m.get_keys(json!("a")).unwrap().is_empty());
        assert!(KeybindingsManager::new(json!("x"), json!({"a": 1})).is_err());
    }
}
