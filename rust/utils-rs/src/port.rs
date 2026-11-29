//! The Rust port of `packages/tui/src/utils.ts`.
//!
//! Strings are walked by UTF-8 byte offsets: every byte the source looks at (ESC, tab, the
//! ANSI terminators) is ASCII, so those offsets cut the text where the source's UTF-16 offsets
//! do. Only `extractAnsiCode` takes and returns UTF-16 offsets.

#![forbid(unsafe_code)]

use std::borrow::Cow;

use icu_properties::props::{
    DefaultIgnorableCodePoint, GeneralCategory, GeneralCategoryGroup, Script,
};
use icu_properties::script::ScriptWithExtensions;
use icu_properties::{CodePointMapData, CodePointSetData};
use serde_json::{Value, json};
use unicode_segmentation::UnicodeSegmentation;

use crate::js;

const ESC: u8 = 0x1b;
const RESET: &str = "\x1b[0m";

// get-east-asian-width 1.6.0 (`lookup-data.js`): its fullwidth and wide ranges, merged.
const WIDE: [(u32, u32); 125] = [
    (0x1100, 0x115F),
    (0x231A, 0x231B),
    (0x2329, 0x232A),
    (0x23E9, 0x23EC),
    (0x23F0, 0x23F0),
    (0x23F3, 0x23F3),
    (0x25FD, 0x25FE),
    (0x2614, 0x2615),
    (0x2630, 0x2637),
    (0x2648, 0x2653),
    (0x267F, 0x267F),
    (0x268A, 0x268F),
    (0x2693, 0x2693),
    (0x26A1, 0x26A1),
    (0x26AA, 0x26AB),
    (0x26BD, 0x26BE),
    (0x26C4, 0x26C5),
    (0x26CE, 0x26CE),
    (0x26D4, 0x26D4),
    (0x26EA, 0x26EA),
    (0x26F2, 0x26F3),
    (0x26F5, 0x26F5),
    (0x26FA, 0x26FA),
    (0x26FD, 0x26FD),
    (0x2705, 0x2705),
    (0x270A, 0x270B),
    (0x2728, 0x2728),
    (0x274C, 0x274C),
    (0x274E, 0x274E),
    (0x2753, 0x2755),
    (0x2757, 0x2757),
    (0x2795, 0x2797),
    (0x27B0, 0x27B0),
    (0x27BF, 0x27BF),
    (0x2B1B, 0x2B1C),
    (0x2B50, 0x2B50),
    (0x2B55, 0x2B55),
    (0x2E80, 0x2E99),
    (0x2E9B, 0x2EF3),
    (0x2F00, 0x2FD5),
    (0x2FF0, 0x2FFF),
    (0x3000, 0x3000),
    (0x3001, 0x303E),
    (0x3041, 0x3096),
    (0x3099, 0x30FF),
    (0x3105, 0x312F),
    (0x3131, 0x318E),
    (0x3190, 0x31E5),
    (0x31EF, 0x321E),
    (0x3220, 0x3247),
    (0x3250, 0xA48C),
    (0xA490, 0xA4C6),
    (0xA960, 0xA97C),
    (0xAC00, 0xD7A3),
    (0xF900, 0xFAFF),
    (0xFE10, 0xFE19),
    (0xFE30, 0xFE52),
    (0xFE54, 0xFE66),
    (0xFE68, 0xFE6B),
    (0xFF01, 0xFF60),
    (0xFFE0, 0xFFE6),
    (0x16FE0, 0x16FE4),
    (0x16FF0, 0x16FF6),
    (0x17000, 0x18CD5),
    (0x18CFF, 0x18D1E),
    (0x18D80, 0x18DF2),
    (0x1AFF0, 0x1AFF3),
    (0x1AFF5, 0x1AFFB),
    (0x1AFFD, 0x1AFFE),
    (0x1B000, 0x1B122),
    (0x1B132, 0x1B132),
    (0x1B150, 0x1B152),
    (0x1B155, 0x1B155),
    (0x1B164, 0x1B167),
    (0x1B170, 0x1B2FB),
    (0x1D300, 0x1D356),
    (0x1D360, 0x1D376),
    (0x1F004, 0x1F004),
    (0x1F0CF, 0x1F0CF),
    (0x1F18E, 0x1F18E),
    (0x1F191, 0x1F19A),
    (0x1F200, 0x1F202),
    (0x1F210, 0x1F23B),
    (0x1F240, 0x1F248),
    (0x1F250, 0x1F251),
    (0x1F260, 0x1F265),
    (0x1F300, 0x1F320),
    (0x1F32D, 0x1F335),
    (0x1F337, 0x1F37C),
    (0x1F37E, 0x1F393),
    (0x1F3A0, 0x1F3CA),
    (0x1F3CF, 0x1F3D3),
    (0x1F3E0, 0x1F3F0),
    (0x1F3F4, 0x1F3F4),
    (0x1F3F8, 0x1F43E),
    (0x1F440, 0x1F440),
    (0x1F442, 0x1F4FC),
    (0x1F4FF, 0x1F53D),
    (0x1F54B, 0x1F54E),
    (0x1F550, 0x1F567),
    (0x1F57A, 0x1F57A),
    (0x1F595, 0x1F596),
    (0x1F5A4, 0x1F5A4),
    (0x1F5FB, 0x1F64F),
    (0x1F680, 0x1F6C5),
    (0x1F6CC, 0x1F6CC),
    (0x1F6D0, 0x1F6D2),
    (0x1F6D5, 0x1F6D8),
    (0x1F6DC, 0x1F6DF),
    (0x1F6EB, 0x1F6EC),
    (0x1F6F4, 0x1F6FC),
    (0x1F7E0, 0x1F7EB),
    (0x1F7F0, 0x1F7F0),
    (0x1F90C, 0x1F93A),
    (0x1F93C, 0x1F945),
    (0x1F947, 0x1F9FF),
    (0x1FA70, 0x1FA7C),
    (0x1FA80, 0x1FA8A),
    (0x1FA8E, 0x1FAC6),
    (0x1FAC8, 0x1FAC8),
    (0x1FACD, 0x1FADC),
    (0x1FADF, 0x1FAEA),
    (0x1FAEF, 0x1FAF8),
    (0x20000, 0x2FFFD),
    (0x30000, 0x3FFFD),
];

/// `eastAsianWidth(cp)` with `ambiguousAsWide: false`.
fn east_asian_width(c: char) -> f64 {
    let cp = c as u32;
    let i = WIDE.partition_point(|&(_, end)| end < cp);
    if WIDE.get(i).is_some_and(|&(start, _)| start <= cp) {
        2.0
    } else {
        1.0
    }
}

fn gc(c: char) -> GeneralCategory {
    CodePointMapData::<GeneralCategory>::new().get(c)
}

fn is_mark(c: char) -> bool {
    GeneralCategoryGroup::Mark.contains(gc(c))
}

fn is_default_ignorable(c: char) -> bool {
    CodePointSetData::new::<DefaultIgnorableCodePoint>().contains(c)
}

/// `\p{Default_Ignorable_Code_Point}|\p{Control}|\p{Mark}` (a Rust string holds no surrogates).
fn is_zero_width(c: char) -> bool {
    is_default_ignorable(c) || gc(c) == GeneralCategory::Control || is_mark(c)
}

/// The zero-width set plus `\p{Format}`.
fn is_non_printing(c: char) -> bool {
    is_zero_width(c) || gc(c) == GeneralCategory::Format
}

fn is_terminal_spacing_mark(c: char) -> bool {
    (gc(c) == GeneralCategory::SpacingMark && !matches!(c, '\u{1734}' | '\u{302E}' | '\u{302F}'))
        || matches!(
            c,
            '\u{065F}' | '\u{0F7F}' | '\u{102B}' | '\u{102C}' | '\u{1031}' | '\u{1033}'..='\u{1035}'
                | '\u{1038}' | '\u{103A}'..='\u{103E}'
        )
}

/// `/^\p{RGI_Emoji}$/v`. The emojis crate lists the fully-qualified emoji of Emoji 18.0; RGI
/// also holds the skin tone and hair components on their own.
fn is_rgi_emoji(s: &str) -> bool {
    let mut chars = s.chars();
    if let (Some(c), None) = (chars.next(), chars.next())
        && matches!(c, '\u{1F3FB}'..='\u{1F3FF}' | '\u{1F9B0}'..='\u{1F9B3}')
    {
        return true;
    }
    emojis::get(s).is_some_and(|e| e.as_str() == s)
}

fn could_be_emoji(segment: &str) -> bool {
    let cp = segment.chars().next().map_or(0, |c| c as u32);
    (0x1f000..=0x1fbff).contains(&cp)
        || (0x2300..=0x23ff).contains(&cp)
        || (0x2600..=0x27bf).contains(&cp)
        || (0x2b50..=0x2b55).contains(&cp)
        || segment.contains('\u{FE0F}')
        || utf16_len(segment) > 2
}

fn utf16_len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// `cjkBreakRegex`: Script_Extensions Han, Hiragana, Katakana, Hangul or Bopomofo, anywhere.
fn has_cjk(s: &str) -> bool {
    let scx = ScriptWithExtensions::new();
    s.chars().any(|c| {
        [
            Script::Han,
            Script::Hiragana,
            Script::Katakana,
            Script::Hangul,
            Script::Bopomofo,
        ]
        .into_iter()
        .any(|script| scx.has_script(c, script))
    })
}

/// JS `\s` and the characters `trim()` removes.
fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

fn trim_end(s: &str) -> &str {
    s.trim_end_matches(is_js_space)
}

fn is_printable_ascii(s: &str) -> bool {
    s.bytes().all(|b| (0x20..=0x7e).contains(&b))
}

/// `" ".repeat(n)`, with its RangeErrors.
fn spaces(n: f64) -> Result<String, String> {
    let count = if n.is_nan() { 0.0 } else { n.trunc() };
    if count < 0.0 || count.is_infinite() {
        return Err(format!(
            "RangeError: Invalid count value: {}",
            js::number_to_string(n)
        ));
    }
    if count > 536_870_888.0 {
        return Err("RangeError: Invalid string length".into());
    }
    Ok(" ".repeat(count as usize))
}

/// JS `Math.max(a, b)` / `Math.min(a, b)`: NaN wins.
fn js_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.max(b)
    }
}

fn js_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.min(b)
    }
}

/// The end index `str.slice(0, end)` uses on a string of `len` units.
fn slice_end(end: f64, len: usize) -> usize {
    let end = if end.is_nan() { 0.0 } else { end.trunc() };
    let end = if end < 0.0 {
        (len as f64 + end).max(0.0)
    } else {
        end
    };
    end.min(len as f64) as usize
}

/// Length in bytes of the ANSI/OSC/APC escape sequence starting at `pos`, or 0.
fn ansi_len(s: &[u8], pos: usize) -> usize {
    if s.get(pos) != Some(&ESC) {
        return 0;
    }
    match s.get(pos + 1) {
        Some(b'[') => s[pos + 2..]
            .iter()
            .position(|c| b"mGKHJ".contains(c))
            .map_or(0, |j| j + 3),
        Some(b']' | b'_') => {
            let body = &s[pos + 2..];
            for (j, &c) in body.iter().enumerate() {
                if c == 0x07 {
                    return j + 3;
                }
                if c == ESC && body.get(j + 1) == Some(&b'\\') {
                    return j + 4;
                }
            }
            0
        }
        _ => 0,
    }
}

/// A piece of terminal text: an escape sequence, or the visible text up to the next one.
enum Part<'a> {
    Ansi(&'a str),
    Text(&'a str),
}

fn parts(s: &str) -> impl Iterator<Item = Part<'_>> {
    let bytes = s.as_bytes();
    let mut i = 0;
    std::iter::from_fn(move || {
        if i >= s.len() {
            return None;
        }
        let start = i;
        let n = ansi_len(bytes, i);
        if n > 0 {
            i += n;
            return Some(Part::Ansi(&s[start..i]));
        }
        i += 1;
        while i < s.len() && !(bytes[i] == ESC && ansi_len(bytes, i) > 0) {
            i += 1;
        }
        Some(Part::Text(&s[start..i]))
    })
}

fn graphemes(s: &str) -> impl Iterator<Item = &str> {
    s.graphemes(true)
}

fn grapheme_width(segment: &str) -> f64 {
    let mut chars = segment.chars();
    if let (Some(c), None) = (chars.next(), chars.next())
        && c <= '\u{FFFF}'
    {
        if (' '..='~').contains(&c) {
            return 1.0;
        }
        if c == '\t' {
            return 3.0;
        }
    }
    cluster_width(segment)
}

fn cluster_width(segment: &str) -> f64 {
    if segment.chars().all(is_terminal_spacing_mark) {
        return segment.chars().count() as f64;
    }
    if segment.chars().all(is_zero_width) {
        return 0.0;
    }
    if could_be_emoji(segment) && is_rgi_emoji(segment) {
        return 2.0;
    }
    let mut chars = segment.trim_start_matches(is_non_printing).chars();
    let Some(base) = chars.next() else {
        return 0.0;
    };
    if ('\u{1F1E6}'..='\u{1F1FF}').contains(&base) {
        return 2.0;
    }
    let mut width = east_asian_width(base);
    let mut follows_mark = false;
    for c in chars {
        if is_terminal_spacing_mark(c) {
            width += 1.0;
            follows_mark = false;
        } else if is_mark(c) {
            follows_mark = true;
        } else if !is_non_printing(c) {
            if follows_mark || ('\u{FF00}'..='\u{FFEF}').contains(&c) {
                width += east_asian_width(c);
            } else if c == '\u{0E33}' || c == '\u{0EB3}' {
                width += 1.0;
            }
            follows_mark = false;
        }
    }
    width
}

fn ascii_visible_width(s: &str) -> Option<f64> {
    let bytes = s.as_bytes();
    let (mut width, mut i) = (0.0, 0);
    while i < bytes.len() {
        match bytes[i] {
            0x20..=0x7e => (width, i) = (width + 1.0, i + 1),
            0x09 => (width, i) = (width + 3.0, i + 1),
            ESC => match ansi_len(bytes, i) {
                0 => return None,
                n => i += n,
            },
            _ => return None,
        }
    }
    Some(width)
}

fn strip_ansi(s: &str) -> String {
    parts(s)
        .filter_map(|p| match p {
            Part::Text(t) => Some(t),
            Part::Ansi(_) => None,
        })
        .collect()
}

fn ansi_codes(s: &str) -> String {
    parts(s)
        .filter_map(|p| match p {
            Part::Ansi(c) => Some(c),
            Part::Text(_) => None,
        })
        .collect()
}

fn width_of(s: &str) -> f64 {
    if s.is_empty() {
        return 0.0;
    }
    if let Some(w) = ascii_visible_width(s) {
        return w;
    }
    let mut clean = Cow::Borrowed(s);
    if s.contains('\t') {
        clean = Cow::Owned(s.replace('\t', "   "));
    }
    if clean.contains('\x1b') {
        clean = Cow::Owned(strip_ansi(&clean));
    }
    graphemes(&clean).map(grapheme_width).sum()
}

/// Port of `visibleWidth` (`packages/tui/src/utils.ts:326`).
pub fn visible_width(str: String) -> Result<f64, String> {
    Ok(width_of(&str))
}

/// Port of `stripTerminalSequences` (`packages/tui/src/utils.ts:389`).
pub fn strip_terminal_sequences(str: String) -> Result<String, String> {
    Ok(if str.contains('\x1b') {
        strip_ansi(&str)
    } else {
        str
    })
}

/// Port of `replaceControlCharacters` (`packages/tui/src/utils.ts:451`).
pub fn replace_control_characters(str: String) -> Result<String, String> {
    let is_control = |c: char| c <= '\u{1f}' || ('\u{7f}'..='\u{9f}').contains(&c);
    let mut out = String::with_capacity(str.len());
    let mut in_run = false;
    for c in str.chars() {
        if !is_control(c) {
            out.push(c);
        } else if !in_run {
            out.push(' ');
        }
        in_run = is_control(c);
    }
    Ok(out)
}

/// Port of `getGraphemeCellRange` (`packages/tui/src/utils.ts:461`).
pub fn get_grapheme_cell_range(line: String, column: f64) -> Result<Option<Value>, String> {
    let range =
        |start: f64, end: f64| Some(json!({ "start": js::number(start), "end": js::number(end) }));
    let mut col = 0.0;
    for part in parts(&line) {
        let Part::Text(text) = part else { continue };
        if is_printable_ascii(text) {
            if column >= col && column < col + text.len() as f64 {
                return Ok(range(column, column + 1.0));
            }
            col += text.len() as f64;
            continue;
        }
        for segment in graphemes(text) {
            let width = grapheme_width(segment);
            if width > 0.0 && column >= col && column < col + width {
                return Ok(range(col, col + width));
            }
            col += width;
        }
    }
    Ok(None)
}

/// The URL of an OSC 8 code, as `/^\x1b\]8;[^;]*;([^\x07\x1b]*)(?:\x07|\x1b\\)$/` captures it.
fn osc8_url(code: &str) -> Option<&str> {
    let body = code.strip_prefix("\x1b]8;")?;
    let rest = &body[body.find(';')? + 1..];
    let url = rest
        .strip_suffix('\x07')
        .or_else(|| rest.strip_suffix("\x1b\\"))?;
    (!url.contains(['\x07', '\x1b'])).then_some(url)
}

/// Port of `getOsc8LinkAtColumn` (`packages/tui/src/utils.ts:493`).
pub fn get_osc8_link_at_column(line: String, column: f64) -> Result<Option<String>, String> {
    let mut active: Option<&str> = None;
    let mut col = 0.0;
    for part in parts(&line) {
        match part {
            Part::Ansi(code) => {
                if let Some(url) = osc8_url(code) {
                    active = Some(url).filter(|u| !u.is_empty());
                }
            }
            Part::Text(text) => {
                for segment in graphemes(text) {
                    let width = grapheme_width(segment);
                    if column >= col && column < col + width {
                        return Ok(active.map(str::to_string));
                    }
                    col += width;
                }
            }
        }
    }
    Ok(None)
}

/// Port of `normalizeTerminalOutput` (`packages/tui/src/utils.ts:528`).
pub fn normalize_terminal_output(str: String) -> Result<String, String> {
    let mut normalized = str;
    if normalized.contains(['\u{0e33}', '\u{0eb3}']) {
        normalized = normalized
            .replace('\u{0e33}', "\u{0e4d}\u{0e32}")
            .replace('\u{0eb3}', "\u{0ecd}\u{0eb2}");
    }
    if !normalized.contains('\t') {
        return Ok(normalized);
    }
    Ok(parts(&normalized)
        .map(|p| match p {
            Part::Ansi(code) => Cow::Borrowed(code),
            Part::Text(text) => Cow::Owned(text.replace('\t', "   ")),
        })
        .collect())
}

/// Port of `extractAnsiCode` (`packages/tui/src/utils.ts:555`). `pos` is a UTF-16 offset; any
/// other than a whole index of the string finds nothing, as in JS (`str[1.5]` is undefined).
pub fn extract_ansi_code(str: String, pos: f64) -> Result<Option<Value>, String> {
    if !(pos >= 0.0 && pos.fract() == 0.0) {
        return Ok(None);
    }
    let mut units = 0.0;
    let Some(start) = str.char_indices().find_map(|(i, c)| {
        let here = units;
        units += c.len_utf16() as f64;
        (here == pos).then_some(i)
    }) else {
        return Ok(None);
    };
    let n = ansi_len(str.as_bytes(), start);
    if n == 0 {
        return Ok(None);
    }
    let code = &str[start..start + n];
    Ok(Some(
        json!({ "code": code, "length": js::number(utf16_len(code) as f64) }),
    ))
}

#[derive(Clone)]
struct Hyperlink {
    params: String,
    url: String,
    bel: bool,
}

impl Hyperlink {
    fn terminator(&self) -> &'static str {
        if self.bel { "\x07" } else { "\x1b\\" }
    }
}

/// `parseOsc8Hyperlink`: `None` for no OSC 8 code, `Some(None)` for a close, else the link.
fn parse_osc8(code: &str) -> Option<Option<Hyperlink>> {
    if !code.starts_with("\x1b]8;") {
        return None;
    }
    let bel = code.ends_with('\x07');
    let body = code
        .get(4..code.len() - if bel { 1 } else { 2 })
        .unwrap_or("");
    let sep = body.find(';')?;
    let url = &body[sep + 1..];
    Some((!url.is_empty()).then(|| Hyperlink {
        params: body[..sep].into(),
        url: url.into(),
        bel,
    }))
}

fn osc8_close(link: &Hyperlink) -> String {
    format!("\x1b]8;;{}", link.terminator())
}

fn active_osc8_close(prefix: &str) -> String {
    if !prefix.contains("\x1b]8;") {
        return String::new();
    }
    let mut active = None;
    for part in parts(prefix) {
        if let Part::Ansi(code) = part
            && let Some(link) = parse_osc8(code)
        {
            active = link;
        }
    }
    active.as_ref().map(osc8_close).unwrap_or_default()
}

/// The SGR attributes in output order, as bits of `Tracker::attrs`.
const ATTR_CODES: [&str; 8] = ["1", "2", "3", "4", "5", "7", "8", "9"];

fn attr_bit(code: i64) -> u8 {
    ATTR_CODES
        .iter()
        .position(|a| a.parse() == Ok(code))
        .map_or(0, |k| 1 << k)
}
const UNDERLINE: u8 = 1 << 3;
const STRIKE: u8 = 1 << 7;

/// `AnsiCodeTracker`.
#[derive(Default)]
struct Tracker {
    attrs: u8,
    fg: Option<String>,
    bg: Option<String>,
    link: Option<Hyperlink>,
}

/// The parameters of the first `\x1b[` + `[\d;]*` + `m` in `code`.
fn sgr_params(code: &str) -> Option<&str> {
    code.match_indices("\x1b[").find_map(|(i, _)| {
        let rest = &code[i + 2..];
        let n = rest
            .bytes()
            .take_while(|b| b.is_ascii_digit() || *b == b';')
            .count();
        (rest.as_bytes().get(n) == Some(&b'm')).then(|| &rest[..n])
    })
}

impl Tracker {
    fn process(&mut self, code: &str) {
        if let Some(link) = parse_osc8(code) {
            self.link = link;
            return;
        }
        if !code.ends_with('m') {
            return;
        }
        let Some(params) = sgr_params(code) else {
            return;
        };
        if params.is_empty() || params == "0" {
            self.reset();
            return;
        }
        let parts: Vec<&str> = params.split(';').collect();
        let mut i = 0;
        while i < parts.len() {
            // parseInt of digits only; "" is NaN.
            let code = parts[i].parse::<f64>().unwrap_or(f64::NAN);
            if code == 38.0 || code == 48.0 {
                let n = match parts.get(i + 1) {
                    Some(&"5") if i + 2 < parts.len() => 3,
                    Some(&"2") if i + 4 < parts.len() => 5,
                    _ => 0,
                };
                if n > 0 {
                    let color = Some(parts[i..i + n].join(";"));
                    if code == 38.0 {
                        self.fg = color
                    } else {
                        self.bg = color
                    }
                    i += n;
                    continue;
                }
            }
            match if code.is_nan() { -1 } else { code as i64 } {
                0 => self.reset(),
                c @ (1..=5 | 7..=9) => self.attrs |= attr_bit(c),
                21 => self.attrs &= !attr_bit(1),
                22 => self.attrs &= !(attr_bit(1) | attr_bit(2)),
                c @ (23..=25 | 27..=29) => self.attrs &= !attr_bit(c - 20),
                39 => self.fg = None,
                49 => self.bg = None,
                30..=37 | 90..=97 => self.fg = Some(js::number_to_string(code)),
                40..=47 | 100..=107 => self.bg = Some(js::number_to_string(code)),
                _ => {}
            }
            i += 1;
        }
    }

    fn reset(&mut self) {
        let link = self.link.take();
        *self = Tracker {
            link,
            ..Tracker::default()
        };
    }

    fn update(&mut self, text: &str) {
        for part in parts(text) {
            if let Part::Ansi(code) = part {
                self.process(code);
            }
        }
    }

    fn active_codes(&self) -> String {
        let mut codes: Vec<&str> = (0..8)
            .filter(|k| self.attrs & (1 << k) != 0)
            .map(|k| ATTR_CODES[k])
            .collect();
        codes.extend(self.fg.as_deref());
        codes.extend(self.bg.as_deref());
        let mut out = if codes.is_empty() {
            String::new()
        } else {
            format!("\x1b[{}m", codes.join(";"))
        };
        if let Some(l) = &self.link {
            out += &format!("\x1b]8;{};{}{}", l.params, l.url, l.terminator());
        }
        out
    }

    fn line_end_reset(&self) -> String {
        let mut out = String::new();
        if self.attrs & UNDERLINE != 0 {
            out += "\x1b[24m";
        }
        if self.attrs & STRIKE != 0 {
            out += "\x1b[29m";
        }
        if let Some(l) = &self.link {
            out += &osc8_close(l);
        }
        out
    }
}

/// Port of `getActiveBackgroundAnsi` (`packages/tui/src/utils.ts:923`).
pub fn get_active_background_ansi(text: String) -> Result<String, String> {
    let mut tracker = Tracker::default();
    tracker.update(&text);
    Ok(tracker
        .bg
        .map(|bg| format!("\x1b[{bg}m"))
        .unwrap_or_default())
}

/// Port of `flattenLines` (`packages/tui/src/utils.ts:1033`): a V8 memory hint, nothing to do.
pub fn flatten_lines(lines: Vec<String>) -> Result<(), String> {
    let _ = lines;
    Ok(())
}

fn split_tokens(text: &str) -> Vec<String> {
    let mut tokens: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut pending = String::new();
    let mut kind_is_space = false;
    for part in parts(text) {
        let chunk = match part {
            Part::Ansi(code) => {
                pending += code;
                continue;
            }
            Part::Text(chunk) => chunk,
        };
        let ascii = is_printable_ascii(chunk);
        let segments: Box<dyn Iterator<Item = &str>> = if ascii {
            Box::new((0..chunk.len()).map(|k| &chunk[k..k + 1]))
        } else {
            Box::new(graphemes(chunk))
        };
        for segment in segments {
            let is_space = segment == " ";
            if !ascii && !is_space && has_cjk(segment) {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
                tokens.push(std::mem::take(&mut pending) + segment);
                continue;
            }
            if !current.is_empty() && kind_is_space != is_space {
                tokens.push(std::mem::take(&mut current));
            }
            current += &std::mem::take(&mut pending);
            kind_is_space = is_space;
            current += segment;
        }
    }
    if !pending.is_empty() {
        match tokens.last_mut() {
            Some(last) if current.is_empty() => *last += &pending,
            _ => current += &pending,
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

/// `isWhitespaceToken`.
fn is_whitespace_token(token: &str) -> bool {
    let bytes = token.as_bytes();
    let mut i = 0;
    while i < token.len() {
        let b = bytes[i];
        if b == ESC {
            match ansi_len(bytes, i) {
                0 => return false,
                n => i += n,
            }
        } else if b == b' ' || (0x09..=0x0d).contains(&b) {
            i += 1;
        } else if b < 0x80 {
            return false;
        } else {
            match token[i..].chars().next() {
                Some(c) if is_js_space(c) => i += c.len_utf8(),
                _ => return false,
            }
        }
    }
    true
}

/// Port of `wrapTextWithAnsi` (`packages/tui/src/utils.ts:1037`).
pub fn wrap_text_with_ansi(text: String, width: f64) -> Result<Vec<String>, String> {
    if text.is_empty() {
        return Ok(vec![String::new()]);
    }
    let mut result: Vec<String> = Vec::new();
    let mut tracker = Tracker::default();
    for input_line in text.split("\r\n").flat_map(|l| l.split(['\r', '\n'])) {
        let prefix = if result.is_empty() {
            String::new()
        } else {
            tracker.active_codes()
        };
        result.extend(wrap_single_line(prefix + input_line, width));
        tracker.update(input_line);
    }
    Ok(result)
}

fn wrap_single_line(line: String, width: f64) -> Vec<String> {
    if line.is_empty() {
        return vec![String::new()];
    }
    if width_of(&line) <= width {
        return vec![line];
    }
    let mut wrapped: Vec<String> = Vec::new();
    let mut tracker = Tracker::default();
    let mut current = String::new();
    let mut current_width = 0.0;
    for token in split_tokens(&line) {
        let token_width = width_of(&token);
        let is_whitespace = is_whitespace_token(&token);
        if token_width > width && !is_whitespace {
            if !current.is_empty() {
                let line = trim_end(&current).to_string() + &tracker.line_end_reset();
                wrapped.push(line);
            }
            let mut broken = break_long_word(&token, width, &mut tracker);
            current = broken.pop().unwrap_or_default();
            wrapped.extend(broken);
            current_width = width_of(&current);
            continue;
        }
        let total = current_width + token_width;
        if total > width && current_width > 0.0 {
            let mut line = trim_end(&current).to_string();
            if is_whitespace {
                line += &ansi_codes(&token);
                tracker.update(&token);
            }
            line += &tracker.line_end_reset();
            wrapped.push(line);
            if is_whitespace {
                current = tracker.active_codes();
                current_width = 0.0;
                continue;
            }
            current = tracker.active_codes() + &token;
            current_width = token_width;
        } else if is_whitespace && total > width && token.contains('\x1b') {
            current += &ansi_codes(&token);
        } else {
            current += &token;
            current_width += token_width;
        }
        tracker.update(&token);
    }
    if !current.is_empty() {
        wrapped.push(current);
    }
    if wrapped.is_empty() {
        return vec![String::new()];
    }
    wrapped.iter().map(|l| trim_end(l).to_string()).collect()
}

/// Port of `isWhitespaceChar` (`packages/tui/src/utils.ts:1160`).
pub fn is_whitespace_char(char: String) -> Result<bool, String> {
    Ok(char.chars().any(is_js_space))
}

/// Port of `isPunctuationChar` (`packages/tui/src/utils.ts:1167`).
pub fn is_punctuation_char(char: String) -> Result<bool, String> {
    Ok(char.contains(|c| "(){}[]<>.,;:'\"!?+-=*/\\|&%^$#@~`".contains(c)))
}

fn break_long_word(word: &str, width: f64, tracker: &mut Tracker) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = tracker.active_codes();
    let mut current_width = 0.0;
    for part in parts(word) {
        let text = match part {
            Part::Ansi(code) => {
                current += code;
                tracker.process(code);
                continue;
            }
            Part::Text(text) => text,
        };
        for grapheme in graphemes(text) {
            let w = width_of(grapheme);
            if current_width + w > width {
                current += &tracker.line_end_reset();
                lines.push(std::mem::replace(&mut current, tracker.active_codes()));
                current_width = 0.0;
            }
            current += grapheme;
            current_width += w;
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

fn padded(text: String, pad: bool, n: f64) -> Result<String, String> {
    Ok(if pad { text + &spaces(n)? } else { text })
}

fn finalize(
    prefix: &str,
    prefix_width: f64,
    ellipsis: &str,
    ellipsis_width: f64,
    max_width: f64,
    pad: bool,
) -> Result<String, String> {
    let mut out = format!("{prefix}{}{RESET}", active_osc8_close(prefix));
    if !ellipsis.is_empty() {
        out += ellipsis;
        out += RESET;
    }
    padded(
        out,
        pad,
        (max_width - (prefix_width + ellipsis_width)).max(0.0),
    )
}

/// `truncateFragmentToWidth`.
fn truncate_fragment(text: &str, max_width: f64) -> (String, f64) {
    if max_width <= 0.0 || text.is_empty() {
        return (String::new(), 0.0);
    }
    if is_printable_ascii(text) {
        let n = slice_end(max_width, text.len());
        return (text[..n].to_string(), n as f64);
    }
    let (mut out, mut width, mut pending) = (String::new(), 0.0, String::new());
    for part in parts(text) {
        let text = match part {
            Part::Ansi(code) => {
                pending += code;
                continue;
            }
            Part::Text(text) => text,
        };
        for (k, piece) in text.split('\t').enumerate() {
            if k > 0 {
                if width + 3.0 > max_width {
                    return (out, width);
                }
                out += &std::mem::take(&mut pending);
                out.push('\t');
                width += 3.0;
            }
            for segment in graphemes(piece) {
                let w = grapheme_width(segment);
                if width + w > max_width {
                    return (out, width);
                }
                out += &std::mem::take(&mut pending);
                out += segment;
                width += w;
            }
        }
    }
    (out, width)
}

/// Port of `truncateToWidth` (`packages/tui/src/utils.ts:1270`).
pub fn truncate_to_width(
    text: String,
    max_width: f64,
    ellipsis: Option<String>,
    pad: Option<bool>,
) -> Result<String, String> {
    let ellipsis = ellipsis.unwrap_or_else(|| "...".into());
    let pad = pad.unwrap_or(false);
    if max_width <= 0.0 {
        return Ok(String::new());
    }
    if text.is_empty() {
        return if pad {
            spaces(max_width)
        } else {
            Ok(String::new())
        };
    }
    let ellipsis_width = width_of(&ellipsis);
    if ellipsis_width >= max_width {
        let text_width = width_of(&text);
        if text_width <= max_width {
            return padded(text, pad, max_width - text_width);
        }
        let (clipped, clipped_width) = truncate_fragment(&ellipsis, max_width);
        if clipped_width == 0.0 {
            return if pad {
                spaces(max_width)
            } else {
                Ok(String::new())
            };
        }
        return finalize("", 0.0, &clipped, clipped_width, max_width, pad);
    }
    let target = max_width - ellipsis_width;
    if is_printable_ascii(&text) {
        let len = text.len() as f64;
        if len <= max_width {
            return padded(text, pad, max_width - len);
        }
        return finalize(
            &text[..slice_end(target, text.len())],
            target,
            &ellipsis,
            ellipsis_width,
            max_width,
            pad,
        );
    }

    let mut result = String::new();
    let mut pending = String::new();
    let (mut visible, mut kept) = (0.0, 0.0);
    let mut keep = true;
    let mut overflowed = false;
    // One visible cell run (a grapheme or a tab); returns whether the input overflowed.
    let mut take = |segment: &str, w: f64, pending: &mut String| {
        if keep && kept + w <= target {
            result += &std::mem::take(pending);
            result += segment;
            kept += w;
        } else {
            keep = false;
            pending.clear();
        }
        visible += w;
        visible > max_width
    };
    'outer: for part in parts(&text) {
        let run = match part {
            Part::Ansi(code) => {
                pending += code;
                continue;
            }
            Part::Text(run) => run,
        };
        for (k, piece) in run.split('\t').enumerate() {
            if k > 0 && take("\t", 3.0, &mut pending) {
                overflowed = true;
                break 'outer;
            }
            for segment in graphemes(piece) {
                if take(segment, grapheme_width(segment), &mut pending) {
                    overflowed = true;
                    break 'outer;
                }
            }
        }
    }
    if !overflowed {
        return padded(text, pad, (max_width - visible).max(0.0));
    }
    finalize(&result, kept, &ellipsis, ellipsis_width, max_width, pad)
}

/// Port of `sliceByColumn` (`packages/tui/src/utils.ts:1412`).
pub fn slice_by_column(
    line: String,
    start_col: f64,
    length: f64,
    strict: Option<bool>,
) -> Result<String, String> {
    Ok(slice(&line, start_col, length, strict.unwrap_or(false)).0)
}

fn slice(line: &str, start_col: f64, length: f64, strict: bool) -> (String, f64) {
    if length <= 0.0 {
        return (String::new(), 0.0);
    }
    let end_col = start_col + length;
    let (mut result, mut result_width, mut col, mut pending) =
        (String::new(), 0.0, 0.0, String::new());
    for part in parts(line) {
        let text = match part {
            Part::Ansi(code) => {
                if col >= start_col && col < end_col {
                    result += &std::mem::take(&mut pending);
                    result += code;
                } else if col < start_col && !code.starts_with("\x1b_") {
                    pending += code;
                }
                continue;
            }
            Part::Text(text) => text,
        };
        if is_printable_ascii(text) {
            let from = js_max(0.0, start_col - col);
            let to = js_min(text.len() as f64, end_col - col);
            if to > from {
                result += &std::mem::take(&mut pending);
                result += &text[from.trunc() as usize..to.trunc() as usize];
                result_width += to - from;
            }
            col += text.len() as f64;
            if col >= end_col {
                break;
            }
            continue;
        }
        for segment in graphemes(text) {
            let w = grapheme_width(segment);
            if col >= start_col && col < end_col && (!strict || col + w <= end_col) {
                result += &std::mem::take(&mut pending);
                result += segment;
                result_width += w;
            }
            col += w;
            if col >= end_col {
                break;
            }
        }
        if col >= end_col {
            break;
        }
    }
    (result, result_width)
}

/// Port of `sliceWithWidth` (`packages/tui/src/utils.ts:1417`).
pub fn slice_with_width(
    line: String,
    start_col: f64,
    length: f64,
    strict: Option<bool>,
) -> Result<Value, String> {
    let (text, width) = slice(&line, start_col, length, strict.unwrap_or(false));
    Ok(json!({ "text": text, "width": js::number(width) }))
}

/// Port of `extractSegments` (`packages/tui/src/utils.ts:1493`).
pub fn extract_segments(
    line: String,
    before_end: f64,
    after_start: f64,
    after_len: f64,
    strict_after: Option<bool>,
) -> Result<Value, String> {
    let strict_after = strict_after.unwrap_or(false);
    let (mut before, mut before_width, mut after, mut after_width) =
        (String::new(), 0.0, String::new(), 0.0);
    let (mut col, mut pending, mut after_started) = (0.0, String::new(), false);
    let after_end = after_start + after_len;
    let done = |col: f64| {
        if after_len <= 0.0 {
            col >= before_end
        } else {
            col >= after_end
        }
    };
    let mut tracker = Tracker::default();
    for part in parts(&line) {
        let text = match part {
            Part::Ansi(code) => {
                tracker.process(code);
                if col < before_end {
                    pending += code;
                } else if col >= after_start
                    && col < after_end
                    && (after_started || code.starts_with("\x1b_"))
                {
                    after += code;
                }
                continue;
            }
            Part::Text(text) => text,
        };
        for segment in graphemes(text) {
            let w = grapheme_width(segment);
            if col < before_end && col + w <= before_end {
                before += &std::mem::take(&mut pending);
                before += segment;
                before_width += w;
            } else if col >= after_start
                && col < after_end
                && (!strict_after || col + w <= after_end)
            {
                if !after_started {
                    after += &tracker.active_codes();
                    after_started = true;
                }
                after += segment;
                after_width += w;
            }
            col += w;
            if done(col) {
                break;
            }
        }
        if done(col) {
            break;
        }
    }
    Ok(json!({
        "before": before,
        "beforeWidth": js::number(before_width),
        "after": after,
        "afterWidth": js::number(after_width),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(s: &str) -> f64 {
        width_of(s)
    }

    #[test]
    fn widths() {
        assert_eq!(w("hello"), 5.0);
        assert_eq!(w("\t"), 3.0);
        assert_eq!(w("\x1b[31m日本\x1b[0m"), 4.0);
        assert_eq!(w("👨‍👩‍👧‍👦"), 2.0);
        assert_eq!(w("e\u{301}"), 1.0);
        assert_eq!(w("\u{200b}"), 0.0);
        assert_eq!(w("🇯"), 2.0);
        assert_eq!(w("\u{1F3FB}"), 2.0);
        assert_eq!(w("ｶﾀｶﾅ"), 4.0);
        assert_eq!(east_asian_width('\u{3000}'), 2.0);
        assert_eq!(east_asian_width('\u{30000}'), 2.0);
        assert_eq!(east_asian_width('a'), 1.0);
    }

    #[test]
    fn wrapping_keeps_styles() {
        let lines =
            wrap_text_with_ansi("\x1b[4mhello world\x1b[24m".into(), 5.0).unwrap_or_default();
        assert_eq!(lines, vec!["\x1b[4mhello\x1b[24m", "\x1b[4mworld\x1b[24m"]);
        assert_eq!(
            wrap_text_with_ansi(String::new(), 5.0),
            Ok(vec![String::new()])
        );
    }

    #[test]
    fn truncation() {
        assert_eq!(
            truncate_to_width("hello world".into(), 8.0, None, None),
            Ok("hello\x1b[0m...\x1b[0m".into())
        );
        assert_eq!(
            truncate_to_width("日本語".into(), 4.0, Some("".into()), Some(true)),
            Ok("日本\x1b[0m".into())
        );
        assert!(truncate_to_width("".into(), f64::INFINITY, None, Some(true)).is_err());
    }

    #[test]
    fn ansi_offsets_are_utf16() {
        let s = "日\x1b[1mx".to_string();
        assert_eq!(
            extract_ansi_code(s.clone(), 1.0),
            Ok(Some(json!({"code": "\x1b[1m", "length": 4})))
        );
        assert_eq!(extract_ansi_code(s.clone(), 1.5), Ok(None));
        assert_eq!(extract_ansi_code(s, 0.0), Ok(None));
    }

    #[test]
    fn tracker_parses_sgr() {
        let mut t = Tracker::default();
        t.update("\x1b[1;38;5;240;48;2;1;2;3m\x1b]8;;u\x07");
        assert_eq!(t.active_codes(), "\x1b[1;38;5;240;48;2;1;2;3m\x1b]8;;u\x07");
        t.update("\x1b[22;0m");
        assert_eq!(t.active_codes(), "\x1b]8;;u\x07");
        assert_eq!(
            get_active_background_ansi("\x1b[44mx".into()),
            Ok("\x1b[44m".into())
        );
    }
}
