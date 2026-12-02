//! `getKeybindings().matches(data, "tui.select.cancel")` with the default keys `escape` and `ctrl+c`, and what
//! `matchesKey` needs from `packages/tui/src/keys.ts` for them: shared with keys-rs (copied from
//! rust/keys-rs/src/port.rs). Neither key's match reads the Kitty protocol flag.

use std::sync::LazyLock;

use regex::Regex;

const SYMBOL_KEYS: &str = "`-=[]\\;',./!@#$%^&*()_+|~{}:<>?";
const SHIFTED_SYMBOL_KEYS: &str = "~!@#$%^&*()_+|{}:<>?";

const SHIFT: i32 = 1;
const CTRL: i32 = 4;
const LOCK_MASK: i32 = 64 + 128;

const ESCAPE: f64 = 27.0;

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

/// `matchesKey(data, "escape") || matchesKey(data, "ctrl+c")` (keys.ts `matchesKey`, the `escape` and the
/// ctrl-letter branches).
pub fn is_cancel(data: &str) -> bool {
    let k = |cp, m| matches_kitty_sequence(data, cp, m);
    if data == "\x1b" || k(ESCAPE, 0) || matches_modify_other_keys(data, ESCAPE, 0) {
        return true;
    }
    let c = f64::from(b'c');
    raw_ctrl_char(b'c').as_deref() == Some(data)
        || k(c, CTRL)
        || matches_printable_modify_other_keys(data, c, CTRL)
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
