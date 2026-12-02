//! The Rust port of `packages/schema/src/formats/typebox/idna/format/` (`bidi.ts` and `puny.ts`).

#![forbid(unsafe_code)]

use regex::Regex;
use std::sync::LazyLock;

// ------------------------------------------------------------------
// bidi.ts
// ------------------------------------------------------------------

/// The single-character tests of `pattern.ts` that `GetBidiClass` reads, in its order. JS `\p{Script=X}` is the
/// Script property, so `sc=`, not the bare name (Script_Extensions in the regex crate).
static BIDI_CLASSES: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    [
        (r"[0-9]|[\x{06f0}-\x{06f9}]", "EN"),
        (r"[\x{0660}-\x{0669}]", "AN"),
        (r"\p{Mn}", "NSM"),
        (r"\p{sc=Hebrew}", "R"),
        (
            r"[\p{sc=Arabic}\p{sc=Syriac}\p{sc=Thaana}\p{sc=Mandaic}]",
            "AL",
        ),
        (r"\p{L}", "L"),
    ]
    .into_iter()
    .filter_map(|(re, class)| Regex::new(re).ok().map(|re| (re, class)))
    .collect()
});

fn bidi_class(ch: char) -> &'static str {
    let mut buf = [0; 4];
    let s = ch.encode_utf8(&mut buf);
    BIDI_CLASSES
        .iter()
        .find(|(re, _)| re.is_match(s))
        .map_or("ON", |(_, class)| class)
}

/// Port of `HasBidiChars` (`packages/schema/src/formats/typebox/idna/format/bidi.ts:47`).
pub fn has_bidi_chars(value: String) -> Result<bool, String> {
    if is_ace_prefixed(value.clone())? {
        // The first four characters are `xn--` in some case: ASCII, so byte 4 is UTF-16 unit 4.
        return Ok(decode(value[4..].to_lowercase())
            .and_then(has_right_to_left_characters)
            .unwrap_or(false));
    }
    has_right_to_left_characters(value)
}

/// Port of `HasRightToLeftCharacters` (`packages/schema/src/formats/typebox/idna/format/bidi.ts:86`).
pub fn has_right_to_left_characters(value: String) -> Result<bool, String> {
    Ok(value
        .chars()
        .any(|ch| matches!(bidi_class(ch), "R" | "AL" | "AN")))
}

/// Port of `SatisfiesBidiRule` (`packages/schema/src/formats/typebox/idna/format/bidi.ts:93`).
pub fn satisfies_bidi_rule(value: String) -> Result<bool, String> {
    const RTL: [&str; 10] = ["R", "AL", "AN", "EN", "ES", "CS", "ET", "ON", "BN", "NSM"];
    const LTR: [&str; 8] = ["L", "EN", "ES", "CS", "ET", "ON", "BN", "NSM"];
    let mut is_rtl = false;
    let (mut saw_en, mut saw_an) = (false, false);
    for (index, ch) in value.chars().enumerate() {
        let class = bidi_class(ch);
        if index == 0 {
            if !matches!(class, "L" | "R" | "AL") {
                return Ok(false);
            }
            is_rtl = class != "L";
        }
        let allowed: &[&str] = if is_rtl { &RTL } else { &LTR };
        if !allowed.contains(&class) {
            return Ok(false);
        }
        saw_en |= class == "EN";
        saw_an |= class == "AN";
    }
    Ok(!(is_rtl && saw_en && saw_an))
}

// ------------------------------------------------------------------
// puny.ts (RFC 3492). Arithmetic stays in f64, as JS runs it: inputs can push it past 2^31 and 2^53.
// ------------------------------------------------------------------

const BASE: f64 = 36.0;
const TMIN: f64 = 1.0;
const TMAX: f64 = 26.0;
const SKEW: f64 = 38.0;
const DAMP: f64 = 700.0;
const INITIAL_BIAS: f64 = 72.0;
const INITIAL_N: f64 = 128.0;

/// `ThrowDontCare`: the original throws `null`; its callers only catch.
const DONT_CARE: &str = "null";

/// Port of `IsAcePrefixed` (`packages/schema/src/formats/typebox/idna/format/puny.ts:51`).
pub fn is_ace_prefixed(value: String) -> Result<bool, String> {
    Ok(value.to_lowercase().starts_with("xn--"))
}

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

/// Port of `Decode` (`packages/schema/src/formats/typebox/idna/format/puny.ts:70`).
pub fn decode(value: String) -> Result<String, String> {
    // Every non-ASCII unit throws: before the delimiter as a non-basic code point, after it as a bad digit.
    if !value.is_ascii() {
        return Err(DONT_CARE.into());
    }
    let bytes = value.as_bytes();
    let mut output: Vec<f64> = Vec::new();
    let (mut n, mut i, mut bias) = (INITIAL_N, 0.0, INITIAL_BIAS);
    let delim = bytes.iter().rposition(|&b| b == b'-');
    if let Some(d) = delim.filter(|&d| d > 0) {
        output.extend(bytes[..d].iter().map(|&b| f64::from(b)));
    }
    let mut at = delim.map_or(0, |d| d + 1);
    while at < bytes.len() {
        let old_i = i;
        let (mut w, mut k) = (1.0, BASE);
        loop {
            let ch = *bytes.get(at).ok_or(DONT_CARE)?;
            at += 1;
            let digit = f64::from(match ch {
                b'a'..=b'z' => ch - b'a',
                b'0'..=b'9' => ch - b'0' + 26,
                _ => return Err(DONT_CARE.into()),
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
    output
        .iter()
        .map(|&cp| {
            u32::try_from(cp as u64)
                .ok()
                .filter(|_| cp <= 1_114_111.0)
                .and_then(char::from_u32)
                .ok_or_else(|| format!("RangeError: Invalid code point {}", cp))
        })
        .collect()
}

fn digit_to_char(digit: f64) -> char {
    // INFALLIBLE: digits are in [0, 36), so both arms stay ASCII.
    char::from(if digit < 26.0 {
        digit as u8 + b'a'
    } else {
        (digit - 26.0) as u8 + b'0'
    })
}

/// Port of `Encode` (`packages/schema/src/formats/typebox/idna/format/puny.ts:128`).
pub fn encode(input: String) -> Result<String, String> {
    let basic: String = input.chars().filter(char::is_ascii).collect();
    let basic_length = basic.len() as f64;
    let mut result = basic;
    if basic_length > 0.0 {
        result.push('-');
    }
    let code_points: Vec<f64> = input.chars().map(|c| f64::from(u32::from(c))).collect();
    let (mut n, mut delta, mut bias) = (INITIAL_N, 0.0, INITIAL_BIAS);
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
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(x: &str) -> String {
        x.to_string()
    }

    #[test]
    fn punycode_round_trips() {
        assert_eq!(encode(s("münchen")).unwrap(), "mnchen-3ya");
        assert_eq!(decode(s("mnchen-3ya")).unwrap(), "münchen");
        assert_eq!(decode(s("fiqs8s")).unwrap(), "中国");
        assert!(decode(s("MNCHEN-3YA")).is_err());
        assert!(decode(s("zzzzzzzzzzzzzzzzzzzz")).is_err());
    }

    #[test]
    fn bidi_rules() {
        assert!(has_bidi_chars(s("xn--4gbrim")).unwrap());
        assert!(!has_bidi_chars(s("xn--ä")).unwrap());
        assert!(satisfies_bidi_rule(s("مثال")).unwrap());
        assert!(!satisfies_bidi_rule(s("אב١1")).unwrap());
        assert!(!satisfies_bidi_rule(s("1abc")).unwrap());
        assert!(is_ace_prefixed(s("XN--abc")).unwrap());
        assert_eq!(to_int32(4_294_967_297.0), 1);
    }
}
