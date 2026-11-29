//! The Rust port of `packages/schema/src/formats/typebox/idna/` (`hostname.ts`, `idn-hostname.ts`).
//!
//! Unicode data (properties and NFC) comes from ICU4X 2.4, Unicode 18.0, the version Node 26 runs.

#![forbid(unsafe_code)]

use icu_normalizer::ComposingNormalizerBorrowed;
use icu_properties::CodePointMapData;
use icu_properties::props::{GeneralCategory as Gc, GeneralCategoryGroup, Script};

// ------------------------------------------------------------------
// Shared with label-rs: the pattern sets, bidi and punycode it reads.
// ------------------------------------------------------------------

fn gc(c: char) -> Gc {
    CodePointMapData::<Gc>::new().get(c)
}

fn script(c: char) -> Script {
    CodePointMapData::<Script>::new().get(c)
}

// ------------------------------------------------------------------
// pattern.ts: the sets `label` reads.
// ------------------------------------------------------------------

const VIRAMA: &str = "\u{094d}\u{09cd}\u{0a4d}\u{0acd}\u{0b4d}\u{0bcd}\u{0c4d}\u{0ccd}\u{0d3b}\u{0d3c}\u{0d4d}\u{0dca}\u{1b44}\u{1baa}\u{1bab}\u{a9c0}\u{11046}\u{1107f}\u{110b9}\u{11133}\u{11134}\u{111c0}\u{11235}\u{1134d}\u{11442}\u{114c2}\u{115bf}\u{1163f}\u{116b6}\u{11c3f}\u{11d44}\u{11d45}";
const RFC5892_DISALLOWED: &str =
    "\u{0640}\u{07fa}\u{302e}\u{302f}\u{3031}\u{3032}\u{3033}\u{3034}\u{3035}\u{303b}";
/// `RE_EUROPEAN_SEPARATOR`, `RE_COMMON_SEPARATOR`, `RE_CONTEXTO_EXCEPTIONS` and `RE_PVALID_EXCEPTIONS`.
const PERMITTED_EXTRA: &str = "-+.,:/\u{00b7}\u{0375}\u{05f3}\u{05f4}\u{200c}\u{200d}\u{30fb}\u{00df}\u{03c2}\u{06fd}\u{06fe}\u{0f0b}\u{3007}";

fn is_virama(c: char) -> bool {
    VIRAMA.contains(c)
}

/// `RE_PERMITTED_CATEGORY`.
fn is_permitted(c: char) -> bool {
    let g = gc(c);
    GeneralCategoryGroup::Letter.contains(g)
        || matches!(g, Gc::DecimalNumber | Gc::NonspacingMark | Gc::SpacingMark)
        || PERMITTED_EXTRA.contains(c)
}

// ------------------------------------------------------------------
// format/bidi.ts, shared with format-rs (on label-rs's ICU4X tables).
// ------------------------------------------------------------------

fn bidi_class(c: char) -> &'static str {
    let s = script(c);
    if c.is_ascii_digit() || ('\u{06f0}'..='\u{06f9}').contains(&c) {
        "EN"
    } else if ('\u{0660}'..='\u{0669}').contains(&c) {
        "AN"
    } else if gc(c) == Gc::NonspacingMark {
        "NSM"
    } else if s == Script::Hebrew {
        "R"
    } else if [
        Script::Arabic,
        Script::Syriac,
        Script::Thaana,
        Script::Mandaic,
    ]
    .contains(&s)
    {
        "AL"
    } else if GeneralCategoryGroup::Letter.contains(gc(c)) {
        "L"
    } else {
        "ON"
    }
}

fn has_right_to_left_characters(value: &str) -> bool {
    value
        .chars()
        .any(|c| matches!(bidi_class(c), "R" | "AL" | "AN"))
}

fn satisfies_bidi_rule(value: &str) -> bool {
    const RTL: [&str; 10] = ["R", "AL", "AN", "EN", "ES", "CS", "ET", "ON", "BN", "NSM"];
    const LTR: [&str; 8] = ["L", "EN", "ES", "CS", "ET", "ON", "BN", "NSM"];
    let mut is_rtl = false;
    let (mut saw_en, mut saw_an) = (false, false);
    for (index, c) in value.chars().enumerate() {
        let class = bidi_class(c);
        if index == 0 {
            if !matches!(class, "L" | "R" | "AL") {
                return false;
            }
            is_rtl = class != "L";
        }
        let allowed: &[&str] = if is_rtl { &RTL } else { &LTR };
        if !allowed.contains(&class) {
            return false;
        }
        saw_en |= class == "EN";
        saw_an |= class == "AN";
    }
    !(is_rtl && saw_en && saw_an)
}

// ------------------------------------------------------------------
// format/puny.ts (RFC 3492), shared with format-rs and label-rs. Arithmetic stays in f64, as JS runs it.
// ------------------------------------------------------------------

const BASE: f64 = 36.0;
const TMIN: f64 = 1.0;
const TMAX: f64 = 26.0;
const SKEW: f64 = 38.0;
const DAMP: f64 = 700.0;

/// JS `ToInt32`.
fn to_int32(x: f64) -> i32 {
    if !x.is_finite() {
        return 0;
    }
    // INFALLIBLE: rem_euclid leaves an integer in [0, 2^32), which u32 holds exactly.
    (x.trunc().rem_euclid(4_294_967_296.0) as u32) as i32
}

fn adapt(delta: f64, num_points: f64, first_time: bool) -> f64 {
    let mut delta = if first_time {
        (delta / DAMP).floor()
    } else {
        f64::from(to_int32(delta) >> 1)
    };
    delta += (delta / num_points).floor();
    let mut k = 0.0;
    while delta > f64::from(((BASE - TMIN) * TMAX) as i32 >> 1) {
        delta = (delta / (BASE - TMIN)).floor();
        k += BASE;
    }
    k + (((BASE - TMIN + 1.0) * delta) / (delta + SKEW)).floor()
}

fn threshold(k: f64, bias: f64) -> f64 {
    if k <= bias {
        TMIN
    } else if k >= bias + TMAX {
        TMAX
    } else {
        k - bias
    }
}

/// `Decode` up to its `String.fromCodePoint`: the code points, or `None` where it throws.
fn decode(value: &str) -> Option<Vec<f64>> {
    // Every non-ASCII unit throws: before the delimiter as a non-basic code point, after it as a bad digit.
    if !value.is_ascii() {
        return None;
    }
    let bytes = value.as_bytes();
    let mut output: Vec<f64> = Vec::new();
    let (mut n, mut i, mut bias) = (128.0, 0.0, 72.0);
    let delim = bytes.iter().rposition(|&b| b == b'-');
    if let Some(d) = delim.filter(|&d| d > 0) {
        output.extend(bytes[..d].iter().map(|&b| f64::from(b)));
    }
    let mut at = delim.map_or(0, |d| d + 1);
    while at < bytes.len() {
        let old_i = i;
        let (mut w, mut k) = (1.0, BASE);
        loop {
            let ch = *bytes.get(at)?;
            at += 1;
            let digit = f64::from(match ch {
                b'a'..=b'z' => ch - b'a',
                b'0'..=b'9' => ch - b'0' + 26,
                _ => return None,
            });
            i += digit * w;
            let t = threshold(k, bias);
            if digit < t {
                break;
            }
            w *= BASE - t;
            k += BASE;
        }
        let out_len = (output.len() + 1) as f64;
        bias = adapt(i - old_i, out_len, old_i == 0.0);
        n += (i / out_len).floor();
        i %= out_len;
        // INFALLIBLE: i is in [0, out_len), an index into output or its end.
        output.insert(i as usize, n);
        i += 1.0;
    }
    Some(output)
}

fn digit_to_char(digit: f64) -> char {
    // INFALLIBLE: digits are in [0, 36), so both arms stay ASCII.
    char::from(if digit < 26.0 {
        digit as u8 + b'a'
    } else {
        (digit - 26.0) as u8 + b'0'
    })
}

fn encode(input: &str) -> String {
    let basic: String = input.chars().filter(char::is_ascii).collect();
    let basic_length = basic.len() as f64;
    let mut result = basic;
    if basic_length > 0.0 {
        result.push('-');
    }
    let code_points: Vec<f64> = input.chars().map(|c| f64::from(u32::from(c))).collect();
    let (mut n, mut delta, mut bias) = (128.0, 0.0, 72.0);
    let mut handled = basic_length;
    while handled < code_points.len() as f64 {
        let m = code_points
            .iter()
            .copied()
            .filter(|&cp| cp >= n)
            .fold(f64::INFINITY, f64::min);
        delta += (m - n) * (handled + 1.0);
        n = m;
        for &cp in &code_points {
            if cp < n {
                delta += 1.0;
            }
            if cp == n {
                let mut q = delta;
                let mut k = BASE;
                loop {
                    let t = threshold(k, bias);
                    if q < t {
                        break;
                    }
                    result.push(digit_to_char(t + (q - t) % (BASE - t)));
                    q = ((q - t) / (BASE - t)).floor();
                    k += BASE;
                }
                result.push(digit_to_char(q));
                bias = adapt(delta, handled + 1.0, handled == basic_length);
                delta = 0.0;
                handled += 1.0;
            }
        }
        delta += 1.0;
        n += 1.0;
    }
    result
}

// ------------------------------------------------------------------
// label/, shared with label-rs.
// ------------------------------------------------------------------

/// `IsAsciiLabel` (`label/ascii.ts:34`), shared with label-rs.
fn is_ascii_label(value: &str) -> bool {
    let b = value.as_bytes();
    b.iter().all(|&c| c.is_ascii_alphanumeric() || c == b'-')
        && b.first() != Some(&b'-')
        && b.last() != Some(&b'-')
        && b.get(2..4) != Some(b"--")
}

/// `IsPunyLabel` (`label/puny.ts:36`), shared with label-rs.
fn is_puny_label(value: &str) -> bool {
    if !value.to_lowercase().starts_with("xn--") {
        return false;
    }
    // Only ASCII lowercases to "xn--", so byte 4 is UTF-16 unit 4.
    let Some(body) = value.get(4..).map(str::to_lowercase) else {
        return false;
    };
    // A payload of only a hyphen, or starting with the delimiter, is malformed.
    if body.rfind('-') == Some(0) {
        return false;
    }
    // Every throw inside the original's try ends in its `catch { return false }`.
    decode_units(&body)
        .and_then(|units| String::from_utf16(&units).ok())
        .is_some_and(|decoded| !decoded.is_ascii() && unicode_label(&decoded))
}

/// `IsUnicodeLabel` (`label/unicode.ts:63`), shared with label-rs.
fn unicode_label(value: &str) -> bool {
    // RFC 5890 §2.3.2.1: the A-label must fit 63 octets.
    if !value.is_ascii() && encode(value).len() + 4 > 63 {
        return false;
    }
    if has_right_to_left_characters(value) && !satisfies_bidi_rule(value) {
        return false;
    }
    let chars: Vec<char> = value.chars().collect();
    // RFC 5891 §4.2.3.2: hyphens, counted in code points.
    if chars.first() == Some(&'-')
        || chars.last() == Some(&'-')
        || chars.get(2..4) == Some(&['-', '-'][..])
    {
        return false;
    }
    if chars.first().is_some_and(|&c| {
        matches!(
            gc(c),
            Gc::NonspacingMark | Gc::SpacingMark | Gc::EnclosingMark
        )
    }) {
        return false;
    }
    let mut has_japanese = false;
    for (i, &c) in chars.iter().enumerate() {
        if RFC5892_DISALLOWED.contains(c) || !is_permitted(c) {
            return false;
        }
        has_japanese |= [Script::Hiragana, Script::Katakana, Script::Han].contains(&script(c));
        // JS `!prev` / `!next` is also true for code point 0.
        let prev = i.checked_sub(1).map(|j| chars[j]).filter(|&p| p != '\0');
        let next = chars.get(i + 1).copied().filter(|&n| n != '\0');
        let ok = match c {
            '\u{00b7}' => prev == Some('l') && next == Some('l'),
            '\u{0375}' => next.is_some_and(|n| script(n) == Script::Greek),
            '\u{05f3}' | '\u{05f4}' => prev.is_some_and(|p| script(p) == Script::Hebrew),
            '\u{200c}' => prev.is_some_and(|p| !p.is_ascii() || is_virama(p)),
            '\u{200d}' => prev.is_some_and(is_virama),
            _ => true,
        };
        if !ok {
            return false;
        }
    }
    // RFC 5892 Appendix A.7: KATAKANA MIDDLE DOT needs a Japanese character.
    !(value.contains('\u{30fb}') && !has_japanese)
}

/// `Decode` then `String.fromCodePoint`, as UTF-16 units: `None` where either throws. Surrogate code
/// points stay single units, so a high one followed by a low one pairs up as in JS.
fn decode_units(value: &str) -> Option<Vec<u16>> {
    let mut units = Vec::new();
    for cp in decode(value)? {
        if cp > 1_114_111.0 {
            return None;
        }
        // INFALLIBLE: cp is an integer in [0, 0x10FFFF]; a non-char one is a surrogate, below 0x10000.
        match char::from_u32(cp as u32) {
            Some(c) => units.extend_from_slice(c.encode_utf16(&mut [0; 2])),
            None => units.push(cp as u16),
        }
    }
    Some(units)
}

/// `HasBidiChars` (`format/bidi.ts:47`), shared with format-rs. A lone surrogate is class ON, as U+FFFD is.
fn has_bidi_chars(value: &str) -> bool {
    if !value.to_lowercase().starts_with("xn--") {
        return has_right_to_left_characters(value);
    }
    // `xn--` lowercases from ASCII only, so byte 4 is UTF-16 unit 4.
    decode_units(&value[4..].to_lowercase()).is_some_and(|units| {
        char::decode_utf16(units)
            .any(|c| matches!(bidi_class(c.unwrap_or('\u{fffd}')), "R" | "AL" | "AN"))
    })
}

/// `value.length`, in UTF-16 units.
fn js_len(value: &str) -> usize {
    value.encode_utf16().count()
}

/// Port of `IsHostname` (`packages/schema/src/formats/typebox/idna/hostname.ts:38`).
pub fn is_hostname(value: String) -> Result<bool, String> {
    if value.is_empty() || js_len(&value) > 253 || value.ends_with('.') {
        return Ok(false);
    }
    Ok(value.split('.').all(|label| {
        (1..=63).contains(&js_len(label)) && (is_puny_label(label) || is_ascii_label(label))
    }))
}

/// `NormalizeHostname` (`idn-hostname.ts:50`): fullwidth to ASCII, NFC, drop ignored code points, map full stops.
fn normalize_hostname(value: &str) -> String {
    let fullwidth: String = value
        .chars()
        .map(|c| match c {
            // INFALLIBLE: U+FF01..U+FF5E minus 0xFEE0 is U+0021..U+007E.
            '\u{ff01}'..='\u{ff5e}' => char::from_u32(u32::from(c) - 0xfee0).unwrap_or(c),
            _ => c,
        })
        .collect();
    ComposingNormalizerBorrowed::new_nfc()
        .normalize(&fullwidth)
        .chars()
        .filter(|c| {
            !matches!(c, '\u{00ad}' | '\u{034f}' | '\u{180b}'..='\u{180d}' | '\u{200b}'
                | '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}')
        })
        .map(|c| match c {
            '\u{3002}' | '\u{ff0e}' | '\u{ff61}' => '.',
            _ => c,
        })
        .collect()
}

/// Port of `IsIdnHostname` (`packages/schema/src/formats/typebox/idna/idn-hostname.ts:65`).
pub fn is_idn_hostname(value: String) -> Result<bool, String> {
    if value.is_empty() || value.contains(' ') {
        return Ok(false);
    }
    let normalized = normalize_hostname(&value);
    if js_len(&normalized) > 253 {
        return Ok(false);
    }
    let labels: Vec<&str> = normalized.split('.').collect();
    let has_bidi = labels.iter().any(|label| has_bidi_chars(label));
    Ok(labels.iter().all(|&label| {
        (1..=63).contains(&js_len(label))
            && (is_puny_label(label) || unicode_label(label))
            && (!has_bidi || satisfies_bidi_rule(label))
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(x: &str) -> String {
        x.to_string()
    }

    #[test]
    fn hostnames() {
        assert!(is_hostname(s("xn--bcher-kva.example.com")).unwrap());
        assert!(!is_hostname(s("example.com.")).unwrap());
        assert!(!is_hostname(s("a..b")).unwrap());
        assert!(!is_hostname(s(&"a".repeat(64))).unwrap());
        assert!(!is_hostname(s("bücher.ch")).unwrap());
    }

    #[test]
    fn idn_hostnames() {
        assert!(is_idn_hostname(s("例え。テスト")).unwrap());
        assert!(is_idn_hostname(s("ｅｘａｍｐｌｅ．ｃｏｍ")).unwrap());
        assert!(is_idn_hostname(s("so\u{ad}ft.com")).unwrap());
        assert!(!is_idn_hostname(s("a b.com")).unwrap());
        assert!(!is_idn_hostname(s("example.com.")).unwrap());
        assert!(is_idn_hostname(s("مثال.إختبار")).unwrap());
        assert!(!is_idn_hostname(s("a.1א")).unwrap());
        // A U+20000 surrogate pair decoded as two code points still pairs up.
        assert!(has_bidi_chars("xn--4gbrim") && !has_bidi_chars("xn--cd9bq2e"));
    }
}
