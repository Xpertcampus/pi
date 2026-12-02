//! The Rust port of `packages/tui/src/keys.ts`.
//!
//! Numbers parsed from sequences stay `f64`, as in JS, and go through `to_int32` / `to_uint16`
//! where the original applies bitwise operators or `String.fromCharCode`.

#![forbid(unsafe_code)]

use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};

use regex::Regex;
use serde_json::Value;

use crate::{js, utf16};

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

const KITTY_FUNCTIONAL_PUA_START: f64 = 57344.0;
const KITTY_FUNCTIONAL_PUA_END: f64 = 63743.0;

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

fn legacy_sequence_key_id(data: &str) -> Option<&'static str> {
    Some(match data {
        "\x1bOA" => "up",
        "\x1bOB" => "down",
        "\x1bOC" => "right",
        "\x1bOD" => "left",
        "\x1bOH" => "home",
        "\x1bOF" => "end",
        "\x1b[E" | "\x1bOE" => "clear",
        "\x1bOe" => "ctrl+clear",
        "\x1b[e" => "shift+clear",
        "\x1b[2~" => "insert",
        "\x1b[2$" => "shift+insert",
        "\x1b[2^" => "ctrl+insert",
        "\x1b[3$" => "shift+delete",
        "\x1b[3^" => "ctrl+delete",
        "\x1b[[5~" => "pageUp",
        "\x1b[[6~" => "pageDown",
        "\x1b[a" => "shift+up",
        "\x1b[b" => "shift+down",
        "\x1b[c" => "shift+right",
        "\x1b[d" => "shift+left",
        "\x1bOa" => "ctrl+up",
        "\x1bOb" => "ctrl+down",
        "\x1bOc" => "ctrl+right",
        "\x1bOd" => "ctrl+left",
        "\x1b[5$" => "shift+pageUp",
        "\x1b[6$" => "shift+pageDown",
        "\x1b[7$" => "shift+home",
        "\x1b[8$" => "shift+end",
        "\x1b[5^" => "ctrl+pageUp",
        "\x1b[6^" => "ctrl+pageDown",
        "\x1b[7^" => "ctrl+home",
        "\x1b[8^" => "ctrl+end",
        "\x1bOP" | "\x1b[11~" | "\x1b[[A" => "f1",
        "\x1bOQ" | "\x1b[12~" | "\x1b[[B" => "f2",
        "\x1bOR" | "\x1b[13~" | "\x1b[[C" => "f3",
        "\x1bOS" | "\x1b[14~" | "\x1b[[D" => "f4",
        "\x1b[[E" | "\x1b[15~" => "f5",
        "\x1b[17~" => "f6",
        "\x1b[18~" => "f7",
        "\x1b[19~" => "f8",
        "\x1b[20~" => "f9",
        "\x1b[21~" => "f10",
        "\x1b[23~" => "f11",
        "\x1b[24~" => "f12",
        "\x1bb" => "alt+left",
        "\x1bf" => "alt+right",
        "\x1bp" => "alt+up",
        "\x1bn" => "alt+down",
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

/// Port of `setKittyProtocolActive` (`packages/tui/src/keys.ts:31`).
pub fn set_kitty_protocol_active(active: bool) -> Result<(), String> {
    KITTY_PROTOCOL_ACTIVE.store(active, Ordering::Relaxed);
    Ok(())
}

/// Port of `isKittyProtocolActive` (`packages/tui/src/keys.ts:38`).
pub fn is_kitty_protocol_active() -> Result<bool, String> {
    Ok(kitty_active())
}

fn has_event_marker(data: &str, event: char) -> bool {
    !data.contains("\x1b[200~")
        && "u~ABCDHFPQS"
            .chars()
            .any(|end| data.contains(&format!(":{event}{end}")))
}

/// Port of `isKeyRelease` (`packages/tui/src/keys.ts:559`).
pub fn is_key_release(data: String) -> Result<bool, String> {
    Ok(has_event_marker(&data, '3'))
}

/// Port of `isKeyRepeat` (`packages/tui/src/keys.ts:592`).
pub fn is_key_repeat(data: String) -> Result<bool, String> {
    Ok(has_event_marker(&data, '2'))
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

fn format_key_name_with_modifiers(key_name: &str, modifier: f64) -> Option<String> {
    let effective = to_int32(modifier) & !LOCK_MASK;
    if effective & !(SHIFT | CTRL | ALT | SUPER) != 0 {
        return None;
    }
    let mut out = String::new();
    for (bit, name) in [
        (SHIFT, "shift+"),
        (CTRL, "ctrl+"),
        (ALT, "alt+"),
        (SUPER, "super+"),
    ] {
        if effective & bit != 0 {
            out.push_str(name);
        }
    }
    out.push_str(key_name);
    Some(out)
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
pub fn matches_key(data: String, key_id: Value) -> Result<bool, String> {
    let key_id = match &key_id {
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
    Ok(parse_key_id(&key_id).is_some_and(|(key, modifier)| matches_key_str(&data, &key, modifier)))
}

fn format_parsed_key(
    codepoint: f64,
    modifier: f64,
    base_layout_key: Option<f64>,
) -> Option<String> {
    let normalized = normalize_kitty_functional_codepoint(codepoint);
    let identity = normalize_shifted_letter_identity_codepoint(normalized, modifier);
    let is_latin_letter = (97.0..=122.0).contains(&identity);
    let is_digit = (48.0..=57.0).contains(&identity);
    let effective = if is_latin_letter || is_digit || has_char_code(SYMBOL_KEYS, identity) {
        identity
    } else {
        base_layout_key.unwrap_or(identity)
    };
    let char_name = || char::from_u32(u32::from(to_uint16(effective))).map(String::from);
    let key_name = match effective {
        ESCAPE => "escape".to_string(),
        TAB => "tab".into(),
        ENTER | KP_ENTER => "enter".into(),
        SPACE => "space".into(),
        BACKSPACE => "backspace".into(),
        DELETE => "delete".into(),
        INSERT => "insert".into(),
        HOME => "home".into(),
        END => "end".into(),
        PAGE_UP => "pageUp".into(),
        PAGE_DOWN => "pageDown".into(),
        n if (F12..=F1).contains(&n) => format!("f{}", js::number_to_string(F1 - n + 1.0)),
        UP => "up".into(),
        DOWN => "down".into(),
        LEFT => "left".into(),
        RIGHT => "right".into(),
        n if (48.0..=57.0).contains(&n) || (97.0..=122.0).contains(&n) => char_name()?,
        n if has_char_code(SYMBOL_KEYS, n) => char_name()?,
        _ => return None,
    };
    format_key_name_with_modifiers(&key_name, modifier)
}

/// Port of `parseKey` (`packages/tui/src/keys.ts:1344`).
// shortcut: data such as "constructor" reads Object.prototype in the original's lookup table; here it is no key.
pub fn parse_key(data: String) -> Result<Option<String>, String> {
    let data = data.as_str();
    if let Some(kitty) = parse_kitty_sequence(data) {
        let logical = logical_shifted_symbol(kitty.shifted_key, kitty.modifier, SYMBOL_KEYS);
        return Ok(format_parsed_key(
            logical.map_or(kitty.codepoint, |l| l.0),
            logical.map_or(kitty.modifier, |l| f64::from(l.1)),
            kitty.base_layout_key,
        ));
    }
    if let Some((cp, modifier)) = parse_modify_other_keys(data) {
        let logical = logical_shifted_symbol(Some(cp), modifier, SHIFTED_SYMBOL_KEYS);
        return Ok(format_parsed_key(
            logical.map_or(cp, |l| l.0),
            logical.map_or(modifier, |l| f64::from(l.1)),
            None,
        ));
    }
    let kitty = kitty_active();
    if kitty && (data == "\x1b\r" || data == "\n") {
        return Ok(Some("shift+enter".into()));
    }
    if let Some(id) = legacy_sequence_key_id(data) {
        return Ok(Some(id.into()));
    }
    let fixed = match data {
        "\x1b" => Some("escape"),
        "\x1c" => Some("ctrl+\\"),
        "\x1d" => Some("ctrl+]"),
        "\x1f" => Some("ctrl+-"),
        "\x1b\x1b" => Some("ctrl+alt+["),
        "\x1b\x1c" => Some("ctrl+alt+\\"),
        "\x1b\x1d" => Some("ctrl+alt+]"),
        "\x1b\x1f" => Some("ctrl+alt+-"),
        "\t" => Some("tab"),
        "\r" | "\x1bOM" => Some("enter"),
        "\n" if !kitty => Some("enter"),
        "\x00" => Some("ctrl+space"),
        " " => Some("space"),
        "\x7f" => Some("backspace"),
        "\x08" if is_windows_terminal_session() => Some("ctrl+backspace"),
        "\x08" => Some("backspace"),
        "\x1b[Z" => Some("shift+tab"),
        "\x1b\r" if !kitty => Some("alt+enter"),
        "\x1b " if !kitty => Some("alt+space"),
        "\x1b\x7f" | "\x1b\x08" => Some("alt+backspace"),
        "\x1bB" if !kitty => Some("alt+left"),
        "\x1bF" if !kitty => Some("alt+right"),
        _ => None,
    };
    if let Some(id) = fixed {
        return Ok(Some(id.into()));
    }
    let units = utf16::units(data);
    if !kitty && units.len() == 2 && units[0] == 0x1b {
        let code = units[1];
        if (1..=26).contains(&code) {
            return Ok(Some(format!("ctrl+alt+{}", char::from(code as u8 + 96))));
        }
        if (97..=122).contains(&code) || (48..=57).contains(&code) || in_set(SYMBOL_KEYS, code) {
            return Ok(Some(format!("alt+{}", char::from(code as u8))));
        }
    }
    let fixed = match data {
        "\x1b[A" => Some("up"),
        "\x1b[B" => Some("down"),
        "\x1b[C" => Some("right"),
        "\x1b[D" => Some("left"),
        "\x1b[H" | "\x1bOH" => Some("home"),
        "\x1b[F" | "\x1bOF" => Some("end"),
        "\x1b[3~" => Some("delete"),
        "\x1b[5~" => Some("pageUp"),
        "\x1b[6~" => Some("pageDown"),
        _ => None,
    };
    if let Some(id) = fixed {
        return Ok(Some(id.into()));
    }
    if let &[code] = units.as_slice() {
        if (1..=26).contains(&code) {
            return Ok(Some(format!("ctrl+{}", char::from(code as u8 + 96))));
        }
        if (32..=126).contains(&code) {
            return Ok(Some(data.to_string()));
        }
    }
    Ok(None)
}

/// `String.fromCodePoint`, lone surrogates included; undefined where it throws.
fn from_code_point(cp: f64) -> Value {
    if cp.fract() != 0.0 || !(0.0..=1_114_111.0).contains(&cp) {
        return js::undefined();
    }
    let mut buf = [0u16; 2];
    // INFALLIBLE: the range check above keeps `cp` a valid u32 below 0x110000.
    let cp = cp as u32;
    let units: &[u16] = match char::from_u32(cp) {
        Some(c) => c.encode_utf16(&mut buf),
        None => {
            buf[0] = cp as u16;
            &buf[..1]
        }
    };
    js::utf16_string(units)
}

/// Port of `decodeKittyPrintable` (`packages/tui/src/keys.ts:1456`).
pub fn decode_kitty_printable(data: String) -> Result<Value, String> {
    let Some(m) = CSI_U.captures(&data) else {
        return Ok(js::undefined());
    };
    let codepoint = parse_int(&m[1]);
    if !codepoint.is_finite() {
        return Ok(js::undefined());
    }
    let shifted_key = m
        .get(2)
        .filter(|g| !g.is_empty())
        .map(|g| parse_int(g.as_str()));
    let mod_value = m.get(4).map_or(1.0, |g| parse_int(g.as_str()));
    let modifier = if mod_value.is_finite() {
        to_int32(mod_value - 1.0)
    } else {
        0
    };
    if modifier & !(SHIFT | LOCK_MASK) != 0 || modifier & (ALT | CTRL) != 0 {
        return Ok(js::undefined());
    }
    let mut effective = codepoint;
    if modifier & SHIFT != 0
        && let Some(shifted) = shifted_key
    {
        effective = shifted;
    }
    effective = normalize_kitty_functional_codepoint(effective);
    if !effective.is_finite()
        || effective < 32.0
        || (KITTY_FUNCTIONAL_PUA_START..=KITTY_FUNCTIONAL_PUA_END).contains(&effective)
    {
        return Ok(js::undefined());
    }
    Ok(from_code_point(effective))
}

fn decode_modify_other_keys_printable(data: &str) -> Value {
    let Some((cp, modifier)) = parse_modify_other_keys(data) else {
        return js::undefined();
    };
    if (to_int32(modifier) & !LOCK_MASK) & !SHIFT != 0 || !cp.is_finite() || cp < 32.0 {
        return js::undefined();
    }
    from_code_point(cp)
}

/// Port of `decodePrintableKey` (`packages/tui/src/keys.ts:1509`).
pub fn decode_printable_key(data: String) -> Result<Value, String> {
    let kitty = decode_kitty_printable(data.clone())?;
    Ok(if js::is_undefined(&kitty) {
        decode_modify_other_keys_printable(&data)
    } else {
        kitty
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(data: &str, id: &str) -> bool {
        matches_key(data.into(), Value::from(id)).unwrap()
    }
    fn parse(data: &str) -> Option<String> {
        parse_key(data.into()).unwrap()
    }

    #[test]
    fn legacy_and_kitty_matching() {
        assert!(key("\x03", "ctrl+c"));
        assert!(key("\x1b[99;5u", "ctrl+c"));
        assert!(key("\x1b[1089::99;5u", "ctrl+c"));
        assert!(!key("\x1b[107::118;5u", "ctrl+v"));
        assert!(key("\x1b[61:43;2u", "+"));
        assert!(key("\x1b[61:43;2u", "shift+="));
        assert!(key("\x1b[27;2;33~", "!"));
        assert!(key("\x1b[1;5D", "ctrl+left"));
        assert!(key("\x1b[A", "up") && !key("\x1b[A", "shift+up"));
        assert!(!key("\x03", "ctrl+ctrl+c"));
        assert!(matches_key("x".into(), Value::Null).is_err());
    }

    #[test]
    fn parsing() {
        assert_eq!(parse("\x1b[97;5u").as_deref(), Some("ctrl+a"));
        assert_eq!(parse("\x1b[1;6B").as_deref(), Some("shift+ctrl+down"));
        assert_eq!(parse("\x1b[24;8~").as_deref(), Some("shift+ctrl+alt+f12"));
        assert_eq!(parse("\x1b[97;17u"), None);
        assert_eq!(parse("\x1b\x01").as_deref(), Some("ctrl+alt+a"));
        assert_eq!(parse("~").as_deref(), Some("~"));
        assert_eq!(parse("\x1b[13;2u").as_deref(), Some("shift+enter"));
    }

    #[test]
    fn printable_decoding() {
        let s = |d: &str| decode_printable_key(d.into()).unwrap();
        assert_eq!(s("\x1b[97:65;2u"), Value::from("A"));
        assert_eq!(s("\x1b[57399u"), Value::from("0"));
        assert!(js::is_undefined(&s("\x1b[57376u")));
        assert!(js::is_undefined(&s("\x1b[97;5u")));
        assert_eq!(s("\x1b[55296u"), serde_json::json!({ "$utf16": [55296] }));
        assert_eq!(to_int32(4_294_967_301.0), 5);
        assert_eq!(to_uint16(65_579.0), 43);
    }
}
