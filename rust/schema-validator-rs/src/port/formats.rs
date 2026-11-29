//! The format checks of `packages/schema/src/formats/index.ts`, for `formats: true`.
//!
//! Everything below `get` is shared with typebox-rs (its `src/port.rs`, copied unchanged): JS regexes without the
//! `u` flag run as byte regexes with `(?-u)`; Unicode data (properties, NFC) is ICU4X 2.4, Unicode 18.0, as Node 26.

/// The check of a format `formats` names (`Object.hasOwn(formats, name)`).
pub fn get(name: &str) -> Option<fn(&str) -> bool> {
    Some(match name {
        "date" => |s| is_date(s.into()).unwrap_or(false),
        "date-time" => |s| is_date_time(s.into()).unwrap_or(false),
        "duration" => |s| is_duration(s.into()).unwrap_or(false),
        "email" => |s| is_email(s.into()).unwrap_or(false),
        "hostname" => |s| is_hostname(s.into()).unwrap_or(false),
        "idn-email" => |s| is_idn_email(s.into()).unwrap_or(false),
        "idn-hostname" => |s| is_idn_hostname(s.into()).unwrap_or(false),
        "ipv4" => |s| is_i_pv4(s.into()).unwrap_or(false),
        "ipv6" => |s| is_i_pv6(s.into()).unwrap_or(false),
        "iri" => |s| is_iri(s.into()).unwrap_or(false),
        "iri-reference" => |s| is_iri_reference(s.into()).unwrap_or(false),
        "json-pointer" => |s| is_json_pointer(s.into()).unwrap_or(false),
        "json-pointer-uri-fragment" => |s| is_json_pointer_uri_fragment(s.into()).unwrap_or(false),
        "regex" => |s| is_regex(s.into()).unwrap_or(false),
        "relative-json-pointer" => |s| is_relative_json_pointer(s.into()).unwrap_or(false),
        // `formats` passes only the value: IsTime's strictTimeZone keeps its default.
        "time" => |s| is_time(s.into(), None).unwrap_or(false),
        "uri" => |s| is_uri(s.into()).unwrap_or(false),
        "uri-reference" => |s| is_uri_reference(s.into()).unwrap_or(false),
        "uri-template" => |s| is_uri_template(s.into()).unwrap_or(false),
        "url" => |s| is_url(s.into()).unwrap_or(false),
        "uuid" => |s| is_uuid(s.into()).unwrap_or(false),
        _ => return None,
    })
}

// ------------------------------------------------------------------
// Shared with typebox-rs.
// ------------------------------------------------------------------

use icu_normalizer::ComposingNormalizerBorrowed;
use icu_properties::props::{
    GeneralCategory as Gc, GeneralCategoryGroup, IdContinue, IdStart, Script,
};
use icu_properties::{CodePointMapData, CodePointSetData, PropertyParser};
use regex::bytes::Regex;
use std::sync::LazyLock;

/// A lazily compiled byte regex: `None` only if the pattern fails to compile (a unit test checks all).
macro_rules! re {
    ($p:expr) => {{
        static R: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new($p).ok());
        R.as_ref()
    }};
}

/// `RegExp.prototype.test`.
fn test(r: Option<&Regex>, value: &str) -> bool {
    r.is_some_and(|r| r.is_match(value.as_bytes()))
}

const DAYS: [u32; 13] = [0, 31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];

fn is_leap_year(year: u32) -> bool {
    year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400))
}

/// The number in ASCII digits `d` (`+matches[n]`).
fn num(d: &[u8]) -> u32 {
    d.iter().fold(0, |n, &b| n * 10 + u32::from(b - b'0'))
}

/// Port of `IsDate` (`packages/schema/src/formats/typebox/date.ts:40`).
pub fn is_date(value: String) -> Result<bool, String> {
    let b = value.as_bytes();
    let digits = |r: std::ops::Range<usize>| b[r].iter().all(u8::is_ascii_digit);
    if b.len() != 10
        || b[4] != b'-'
        || b[7] != b'-'
        || !digits(0..4)
        || !digits(5..7)
        || !digits(8..10)
    {
        return Ok(false);
    }
    let (year, month, day) = (num(&b[0..4]), num(&b[5..7]), num(&b[8..10]));
    let max = if month == 2 && is_leap_year(year) {
        29
    } else {
        DAYS.get(month as usize).copied().unwrap_or(0)
    };
    Ok((1..=12).contains(&month) && day >= 1 && day <= max)
}

/// Port of `IsDateTime` (`packages/schema/src/formats/typebox/date_time.ts:37`).
pub fn is_date_time(value: String) -> Result<bool, String> {
    let parts: Vec<&str> = value.split(['t', 'T']).collect();
    Ok(parts.len() == 2 && is_date(parts[0].into())? && is_time(parts[1].into(), None)?)
}

/// Port of `IsDuration` (`packages/schema/src/formats/typebox/duration.ts:36`).
pub fn is_duration(value: String) -> Result<bool, String> {
    Ok(test(
        re!(
            r"(?-u)^P((\d+Y(\d+M(\d+D)?)?|\d+M(\d+D)?|\d+D)(T(\d+H(\d+M(\d+S)?)?|\d+M(\d+S)?|\d+S))?|T(\d+H(\d+M(\d+S)?)?|\d+M(\d+S)?|\d+S)|\d+W)$"
        ),
        &value,
    ))
}

/// Port of `IsEmail` (`packages/schema/src/formats/typebox/email.ts:36`).
pub fn is_email(value: String) -> Result<bool, String> {
    Ok(test(
        re!(
            r#"(?i-u)^(?:[a-z0-9!#$%&'*+/=?^_`{|}~-]+(?:\.[a-z0-9!#$%&'*+/=?^_`{|}~-]+)*|"(?:[^"\\]|\\[\x20-\x7e])*")@(?:[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?(?:\.[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?)*|\[(?:IPv6:[a-f0-9:]+|(?:25[0-5]|2[0-4][0-9]|1[0-9]{2}|[1-9]?[0-9])(?:\.(?:25[0-5]|2[0-4][0-9]|1[0-9]{2}|[1-9]?[0-9])){3})\])$"#
        ),
        &value,
    ))
}

/// `[\p{L}\p{N}]` under `/iu`: U+0345 folds to a letter (the only such code point in Unicode 18).
fn is_letter_or_number(c: char) -> bool {
    let g = gc(c);
    GeneralCategoryGroup::Letter.contains(g)
        || GeneralCategoryGroup::Number.contains(g)
        || c == '\u{345}'
}

/// The `IdnEmail` local part (`[A-Za-z0-9!#$%&'*+/=?^_`{|}~\u{0080}-\u{10FFFF}-]` atoms or a quoted
/// string) and its `@`: the rest after it, or `None`.
fn idn_local(v: &str) -> Option<&str> {
    if let Some(q) = v.strip_prefix('"') {
        let mut it = q.char_indices();
        loop {
            match it.next()? {
                // `\\.`: `.` with `u` matches all but the line terminators.
                (_, '\\') => {
                    if matches!(it.next()?.1, '\n' | '\r' | '\u{2028}' | '\u{2029}') {
                        return None;
                    }
                }
                (i, '"') => return q[i + 1..].strip_prefix('@'),
                _ => {}
            }
        }
    }
    let (local, rest) = v.split_once('@')?;
    let atom =
        |c: char| !c.is_ascii() || c.is_ascii_alphanumeric() || "!#$%&'*+/=?^_`{|}~-".contains(c);
    local
        .split('.')
        .all(|a| !a.is_empty() && a.chars().all(atom))
        .then_some(rest)
}

/// Port of `IsIdnEmail` (`packages/schema/src/formats/typebox/idn_email.ts:36`).
pub fn is_idn_email(value: String) -> Result<bool, String> {
    let v = ComposingNormalizerBorrowed::new_nfc().normalize(&value);
    // Each label: `[\p{L}\p{N}](?:[\p{L}\p{N}-]{0,62})(?<!-)`, counted in code points.
    Ok(idn_local(&v).is_some_and(|domain| {
        domain.split('.').all(|label| {
            let n = label.chars().count();
            (1..=63).contains(&n)
                && label.chars().all(|c| c == '-' || is_letter_or_number(c))
                && !label.starts_with('-')
                && !label.ends_with('-')
        })
    }))
}

/// Port of `IsIPv4` (`packages/schema/src/formats/typebox/ipv4.ts:35`).
pub fn is_i_pv4(value: String) -> Result<bool, String> {
    Ok(test(
        re!(
            r"(?-u)^(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)$"
        ),
        &value,
    ))
}

/// Port of `IsIPv6` (`packages/schema/src/formats/typebox/ipv6.ts:36`).
pub fn is_i_pv6(value: String) -> Result<bool, String> {
    Ok(test(
        re!(
            r"(?i-u)^(?:(?:(?:[0-9a-f]{1,4}:){6}|::(?:[0-9a-f]{1,4}:){5}|(?:[0-9a-f]{1,4})?::(?:[0-9a-f]{1,4}:){4}|(?:(?:[0-9a-f]{1,4}:)?[0-9a-f]{1,4})?::(?:[0-9a-f]{1,4}:){3}|(?:(?:[0-9a-f]{1,4}:){0,2}[0-9a-f]{1,4})?::(?:[0-9a-f]{1,4}:){2}|(?:(?:[0-9a-f]{1,4}:){0,3}[0-9a-f]{1,4})?::[0-9a-f]{1,4}:|(?:(?:[0-9a-f]{1,4}:){0,4}[0-9a-f]{1,4})?::)(?:[0-9a-f]{1,4}:[0-9a-f]{1,4}|(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d))|(?:(?:[0-9a-f]{1,4}:){0,5}[0-9a-f]{1,4})?::[0-9a-f]{1,4}|(?:(?:[0-9a-f]{1,4}:){0,6}[0-9a-f]{1,4})?::)$"
        ),
        &value,
    ))
}

/// `%(?![0-9a-fA-F]{2})`: a `%` not followed by two hex digits.
fn bad_percent(b: &[u8]) -> bool {
    b.iter().enumerate().any(|(i, &c)| {
        c == b'%'
            && !b
                .get(i + 1..i + 3)
                .is_some_and(|h| h.iter().all(u8::is_ascii_hexdigit))
    })
}

/// `URL.canParse(value, base)`, on the `url` crate (WHATWG URL, as Node's ada), where they differ
/// patched to ada: ada skips IDNA for an ASCII host (no `xn--` check), fails a non-special
/// authority ending in `@`, and reads three or more leading slashes against a base as `//`.
fn can_parse(value: &str, base: Option<&str>) -> bool {
    // The URL parser trims C0 controls and spaces, and drops tabs and newlines anywhere.
    let s: String = value
        .trim_matches(|c: char| c <= ' ')
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .collect();
    let scheme_end = s.find(':').filter(|&i| {
        s.as_bytes()[0].is_ascii_alphabetic()
            && s[..i]
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b))
    });
    let special = scheme_end.is_some_and(|i| {
        ["http", "https", "ws", "wss", "ftp", "file"]
            .contains(&s[..i].to_ascii_lowercase().as_str())
    });
    let rest = &s[scheme_end.map_or(0, |i| i + 1)..];
    if let (Some(_), false, Some(authority)) = (scheme_end, special, rest.strip_prefix("//"))
        && authority
            .split(['/', '?', '#'])
            .next()
            .is_some_and(|a| a.ends_with('@'))
    {
        return false;
    }
    let slashes = rest.len() - rest.trim_start_matches(['/', '\\']).len();
    let input = match (scheme_end, base) {
        (None, Some(_)) if slashes > 2 => format!("//{}", &rest[slashes..]),
        _ => s.clone(),
    };
    let parse = |input: &str| match base {
        None => url::Url::parse(input),
        Some(b) => url::Url::parse(b).and_then(|b| b.join(input)),
    };
    match parse(&input) {
        Ok(_) => true,
        Err(url::ParseError::IdnaError) => {
            // The host: after the slashes, up to the path, query or fragment, past userinfo and port.
            let start = input.len() - rest.len() + slashes;
            let end = input[start..]
                .find(['/', '\\', '?', '#'])
                .map_or(input.len(), |e| start + e);
            let start = input[start..end]
                .rfind('@')
                .map_or(start, |a| start + a + 1);
            let end = input[start..end].rfind(':').map_or(end, |c| start + c);
            let decoded: Vec<u8> = percent_decode(&input.as_bytes()[start..end]);
            if !decoded.is_ascii() {
                return false;
            }
            // shortcut: retries with each `xn--` label renamed `xn-a`, which the `url` crate's ASCII path reads as ada does.
            let mut host = String::new();
            for (i, label) in decoded.split(|&b| b == b'.').enumerate() {
                if i > 0 {
                    host.push('.');
                }
                let label = match label.get(..4) {
                    Some(p) if p.eq_ignore_ascii_case(b"xn--") => [b"xn-a", &label[4..]].concat(),
                    _ => label.to_vec(),
                };
                for b in label {
                    if b.is_ascii_alphanumeric() || b == b'-' {
                        host.push(char::from(b));
                    } else {
                        host.push_str(&format!("%{b:02X}"));
                    }
                }
            }
            parse(&format!("{}{host}{}", &input[..start], &input[end..])).is_ok()
        }
        Err(_) => false,
    }
}

/// Percent-decoding, as the URL host parser does: a `%` without two hex digits stays.
fn percent_decode(b: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = b
            .get(i + 1..i + 3)
            .filter(|h| h.iter().all(u8::is_ascii_hexdigit))
            .and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        match (b[i], hex) {
            (b'%', Some(v)) => {
                out.push(v);
                i += 3;
            }
            (c, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

/// Port of `IsIri` (`packages/schema/src/formats/typebox/iri.ts:55`).
pub fn is_iri(value: String) -> Result<bool, String> {
    if value
        .bytes()
        .any(|b| b <= 0x20 || b"<>^`{|}\\".contains(&b))
        || bad_percent(value.as_bytes())
    {
        return Ok(false);
    }
    // NarrowIpvFuture: the first IPvFuture literal becomes `[::1]`, under 2048 UTF-16 units only.
    static IPV_FUTURE: LazyLock<Option<regex::Regex>> =
        LazyLock::new(|| regex::Regex::new(r"\[[vV][0-9a-fA-F]+\.[^\]]+\]").ok());
    let narrowed = match IPV_FUTURE.as_ref() {
        Some(r) if js_len(&value) < 2048 => r.replace(&value, "[::1]"),
        _ => value.as_str().into(),
    };
    Ok(can_parse(&narrowed, None))
}

/// Port of `IsIriReference` (`packages/schema/src/formats/typebox/iri_reference.ts:39`).
pub fn is_iri_reference(value: String) -> Result<bool, String> {
    let b = value.as_bytes();
    let invalid = b.iter().any(|&c| c <= 0x20 || c == 0x7f || c == b'\\') || bad_percent(b);
    Ok(!invalid
        && !test(re!(r"(?-u)^[a-zA-Z][a-zA-Z0-9+\-.]*//"), &value)
        && can_parse(&value, Some("http://example.com")))
}

/// Port of `IsJsonPointer` (`packages/schema/src/formats/typebox/json_pointer.ts:36`).
pub fn is_json_pointer(value: String) -> Result<bool, String> {
    Ok(test(re!(r"(?-u)^(?:\/(?:[^~/]|~0|~1)*)*$"), &value))
}

/// Port of `IsJsonPointerUriFragment` (`packages/schema/src/formats/typebox/json_pointer_uri_fragment.ts:36`).
pub fn is_json_pointer_uri_fragment(value: String) -> Result<bool, String> {
    Ok(test(
        re!(r"(?i-u)^#(?:\/(?:[a-z0-9_\-.!$&'()*+,;:=@]|%[0-9a-f]{2}|~0|~1)*)*$"),
        &value,
    ))
}

/// Port of `IsRegex` (`packages/schema/src/formats/typebox/regex.ts:31`): whether
/// `new RegExp(value, "u")` parses, by V8's (Node 26) rules for the `u` flag.
pub fn is_regex(value: String) -> Result<bool, String> {
    let p: Vec<char> = value.chars().collect();
    Ok(regex_syntax::validate(&p).is_some())
}

/// Port of `IsRelativeJsonPointer` (`packages/schema/src/formats/typebox/relative_json_pointer.ts:36`).
pub fn is_relative_json_pointer(value: String) -> Result<bool, String> {
    Ok(test(
        re!(r"(?-u)^(?:0|[1-9][0-9]*)(?:#|(?:\/(?:[^~/]|~0|~1)*)*)$"),
        &value,
    ))
}

/// Port of `IsTime` (`packages/schema/src/formats/typebox/time.ts:32`).
pub fn is_time(value: String, strict_time_zone: Option<bool>) -> Result<bool, String> {
    let Some(m) = re!(r"(?-u)^(\d\d):(\d\d):(\d\d)(?:\.\d+)?(?:([Zz])|([+-])(\d\d):(\d\d))?$")
        .and_then(|r| r.captures(value.as_bytes()))
    else {
        return Ok(false);
    };
    let group = |i: usize| m.get(i).map(|g| g.as_bytes());
    let (zulu, sign) = (group(4), group(5));
    if strict_time_zone.unwrap_or(true) && zulu.is_none() && sign.is_none() {
        return Ok(false);
    }
    let field = |i: usize| group(i).map_or(0, num);
    let (hr, min, sec) = (field(1), field(2), field(3));
    let (tz_h, tz_m) = (field(6), field(7));
    if hr > 23 || min > 59 || sec > 60 || (sign.is_some() && (tz_h > 23 || tz_m > 59)) {
        return Ok(false);
    }
    if sec < 60 {
        return Ok(true);
    }
    // A leap second must fall on 23:59:60 UTC.
    let offset = i64::from(tz_h * 60 + tz_m) * if sign == Some(b"-") { -1 } else { 1 };
    Ok((i64::from(hr * 60 + min) - offset).rem_euclid(1440) == 1439)
}

/// Port of `IsUri` (`packages/schema/src/formats/typebox/uri.ts:36`).
pub fn is_uri(value: String) -> Result<bool, String> {
    Ok(test(
        re!(
            r#"(?i-u)^[a-z][a-z0-9+\-.]*:(?:\/\/(?:(?:[-a-z0-9._~!$&'()*+,;=:]|%[0-9a-f]{2})*@)?(?:\[(?:(?:(?:[\da-f]{1,4}:){6}(?:[\da-f]{1,4}:[\da-f]{1,4}|(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d))|::(?:[\da-f]{1,4}:){5}(?:[\da-f]{1,4}:[\da-f]{1,4}|(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d))|(?:[\da-f]{1,4})?::(?:[\da-f]{1,4}:){4}(?:[\da-f]{1,4}:[\da-f]{1,4}|(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d))|(?:(?:[\da-f]{1,4}:){0,1}[\da-f]{1,4})?::(?:[\da-f]{1,4}:){3}(?:[\da-f]{1,4}:[\da-f]{1,4}|(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d))|(?:(?:[\da-f]{1,4}:){0,2}[\da-f]{1,4})?::(?:[\da-f]{1,4}:){2}(?:[\da-f]{1,4}:[\da-f]{1,4}|(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d))|(?:(?:[\da-f]{1,4}:){0,3}[\da-f]{1,4})?::[\da-f]{1,4}:(?:[\da-f]{1,4}:[\da-f]{1,4}|(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d))|(?:(?:[\da-f]{1,4}:){0,4}[\da-f]{1,4})?::(?:[\da-f]{1,4}:[\da-f]{1,4}|(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d))|(?:(?:[\da-f]{1,4}:){0,5}[\da-f]{1,4})?::[\da-f]{1,4}|(?:(?:[\da-f]{1,4}:){0,6}[\da-f]{1,4})?::)|v[0-9a-f]+\.[-a-z0-9._~!$&'()*+,;=:]+)\]|(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)|(?:[-a-z0-9._~!$&'()*+,;=]|%[0-9a-f]{2})*)(?::\d*)?(?:\/(?:[-a-z0-9._~!$&'()*+,;=:@]|%[0-9a-f]{2})*)*|\/(?:(?:[-a-z0-9._~!$&'()*+,;=:@]|%[0-9a-f]{2})+(?:\/(?:[-a-z0-9._~!$&'()*+,;=:@]|%[0-9a-f]{2})*)*)?|(?:[-a-z0-9._~!$&'()*+,;=:@]|%[0-9a-f]{2})+(?:\/(?:[-a-z0-9._~!$&'()*+,;=:@]|%[0-9a-f]{2})*)*)?(?:\?(?:[-a-z0-9._~!$&'()*+,;=:@/?]|%[0-9a-f]{2})*)?(?:#(?:[-a-z0-9._~!$&'()*+,;=:@/?]|%[0-9a-f]{2})*)?$"#
        ),
        &value,
    ))
}

/// Port of `IsUriReference` (`packages/schema/src/formats/typebox/uri_reference.ts:36`).
pub fn is_uri_reference(value: String) -> Result<bool, String> {
    Ok(test(
        re!(
            r#"(?i-u)^(?:[a-z][a-z0-9+\-.]*:(?:\/\/(?:(?:[-a-z0-9._~!$&'()*+,;=:]|%[0-9a-f]{2})*@)?(?:\[(?:(?:(?:[\da-f]{1,4}:){6}(?:[\da-f]{1,4}:[\da-f]{1,4}|(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d))|::(?:[\da-f]{1,4}:){5}(?:[\da-f]{1,4}:[\da-f]{1,4}|(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d))|(?:[\da-f]{1,4})?::(?:[\da-f]{1,4}:){4}(?:[\da-f]{1,4}:[\da-f]{1,4}|(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d))|(?:(?:[\da-f]{1,4}:){0,1}[\da-f]{1,4})?::(?:[\da-f]{1,4}:){3}(?:[\da-f]{1,4}:[\da-f]{1,4}|(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d))|(?:(?:[\da-f]{1,4}:){0,2}[\da-f]{1,4})?::(?:[\da-f]{1,4}:){2}(?:[\da-f]{1,4}:[\da-f]{1,4}|(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d))|(?:(?:[\da-f]{1,4}:){0,3}[\da-f]{1,4})?::[\da-f]{1,4}:(?:[\da-f]{1,4}:[\da-f]{1,4}|(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d))|(?:(?:[\da-f]{1,4}:){0,4}[\da-f]{1,4})?::(?:[\da-f]{1,4}:[\da-f]{1,4}|(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d))|(?:(?:[\da-f]{1,4}:){0,5}[\da-f]{1,4})?::[\da-f]{1,4}|(?:(?:[\da-f]{1,4}:){0,6}[\da-f]{1,4})?::)|v[0-9a-f]+\.[-a-z0-9._~!$&'()*+,;=:]+)\]|(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)|(?:[-a-z0-9._~!$&'()*+,;=]|%[0-9a-f]{2})*)(?::\d*)?(?:\/(?:[-a-z0-9._~!$&'()*+,;=:@]|%[0-9a-f]{2})*)*|\/(?:(?:[-a-z0-9._~!$&'()*+,;=:@]|%[0-9a-f]{2})+(?:\/(?:[-a-z0-9._~!$&'()*+,;=:@]|%[0-9a-f]{2})*)*)?|(?:[-a-z0-9._~!$&'()*+,;=:@]|%[0-9a-f]{2})+(?:\/(?:[-a-z0-9._~!$&'()*+,;=:@]|%[0-9a-f]{2})*)*)?|(?:\/\/(?:(?:[-a-z0-9._~!$&'()*+,;=:]|%[0-9a-f]{2})*@)?(?:\[(?:(?:(?:[\da-f]{1,4}:){6}(?:[\da-f]{1,4}:[\da-f]{1,4}|(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d))|::(?:[\da-f]{1,4}:){5}(?:[\da-f]{1,4}:[\da-f]{1,4}|(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d))|(?:[\da-f]{1,4})?::(?:[\da-f]{1,4}:){4}(?:[\da-f]{1,4}:[\da-f]{1,4}|(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d))|(?:(?:[\da-f]{1,4}:){0,1}[\da-f]{1,4})?::(?:[\da-f]{1,4}:){3}(?:[\da-f]{1,4}:[\da-f]{1,4}|(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d))|(?:(?:[\da-f]{1,4}:){0,2}[\da-f]{1,4})?::(?:[\da-f]{1,4}:){2}(?:[\da-f]{1,4}:[\da-f]{1,4}|(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d))|(?:(?:[\da-f]{1,4}:){0,3}[\da-f]{1,4})?::[\da-f]{1,4}:(?:[\da-f]{1,4}:[\da-f]{1,4}|(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d))|(?:(?:[\da-f]{1,4}:){0,4}[\da-f]{1,4})?::(?:[\da-f]{1,4}:[\da-f]{1,4}|(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d))|(?:(?:[\da-f]{1,4}:){0,5}[\da-f]{1,4})?::[\da-f]{1,4}|(?:(?:[\da-f]{1,4}:){0,6}[\da-f]{1,4})?::)|v[0-9a-f]+\.[-a-z0-9._~!$&'()*+,;=:]+)\]|(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)|(?:[-a-z0-9._~!$&'()*+,;=]|%[0-9a-f]{2})*)(?::\d*)?(?:\/(?:[-a-z0-9._~!$&'()*+,;=:@]|%[0-9a-f]{2})*)*|\/(?:(?:[-a-z0-9._~!$&'()*+,;=:@]|%[0-9a-f]{2})+(?:\/(?:[-a-z0-9._~!$&'()*+,;=:@]|%[0-9a-f]{2})*)*)?|(?:[-a-z0-9._~!$&'()*+,;=@]|%[0-9a-f]{2})+(?:\/(?:[-a-z0-9._~!$&'()*+,;=:@]|%[0-9a-f]{2})*)*)?)(?:\?(?:[-a-z0-9._~!$&'()*+,;=:@/?]|%[0-9a-f]{2})*)?(?:#(?:[-a-z0-9._~!$&'()*+,;=:@/?]|%[0-9a-f]{2})*)?$"#
        ),
        &value,
    ))
}

/// Port of `IsUriTemplate` (`packages/schema/src/formats/typebox/uri_template.ts:37`).
pub fn is_uri_template(value: String) -> Result<bool, String> {
    Ok(test(
        re!(
            r#"(?i-u)^(?:(?:[^\x00-\x20"<>%\\^`{|}\x7f]|%[0-9a-f]{2})|\{[+#./;?&=,!@|]?(?:[a-z0-9_]|%[0-9a-f]{2})+(?:\.(?:[a-z0-9_]|%[0-9a-f]{2})+)*(?::[1-9]\d{0,3}|\*)?(?:,(?:[a-z0-9_]|%[0-9a-f]{2})+(?:\.(?:[a-z0-9_]|%[0-9a-f]{2})+)*(?::[1-9]\d{0,3}|\*)?)*\})*$"#
        ),
        &value,
    ))
}

/// Port of `IsUrl` (`packages/schema/src/formats/typebox/url.ts:34`).
pub fn is_url(value: String) -> Result<bool, String> {
    Ok(can_parse(&value, None))
}

/// Port of `IsUuid` (`packages/schema/src/formats/typebox/uuid.ts:36`).
pub fn is_uuid(value: String) -> Result<bool, String> {
    Ok(test(
        re!(r"(?i-u)^[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}$"),
        &value,
    ))
}

/// V8's `RegExpParser` with the `u` flag (Node 26, V8 14.6), as a yes/no: the syntax, the early
/// errors (backreferences, group names, duplicate names, quantifier bounds, class ranges, property
/// names) and the 32767-capture limit. Iterative, as V8 is, so deep nesting cannot overflow.
mod regex_syntax {
    use super::*;

    #[derive(Clone, Copy, PartialEq)]
    enum Kind {
        Group,
        Lookahead,
        Lookbehind,
    }

    /// A group's enclosing (disjunction id, alternative index) pairs, outermost first.
    type Path = Vec<(usize, usize)>;

    /// V8's `kMaxCaptures`, and the `kInfinity` that quantifier bounds saturate to.
    const MAX_CAPTURES: u64 = 32767;
    const INFINITY: u64 = i32::MAX as u64;

    /// The binary properties V8 accepts in `\p{..}` with `u`, by every alias ICU knows.
    const BINARY: &str = " Alphabetic Alpha ASCII_Hex_Digit AHex Bidi_Control Bidi_C Bidi_Mirrored Bidi_M \
        Case_Ignorable CI Cased Changes_When_Casefolded CWCF Changes_When_Casemapped CWCM \
        Changes_When_Lowercased CWL Changes_When_NFKC_Casefolded CWKCF Changes_When_Titlecased CWT \
        Changes_When_Uppercased CWU Dash Default_Ignorable_Code_Point DI Deprecated Dep Diacritic Dia \
        Emoji Emoji_Component EComp Emoji_Modifier EMod Emoji_Modifier_Base EBase Emoji_Presentation \
        EPres Extended_Pictographic ExtPict Extender Ext Grapheme_Base Gr_Base Grapheme_Extend Gr_Ext \
        Hex_Digit Hex IDS_Binary_Operator IDSB IDS_Trinary_Operator IDST ID_Continue IDC ID_Start IDS \
        Ideographic Ideo Join_Control Join_C Logical_Order_Exception LOE Lowercase Lower Math \
        Noncharacter_Code_Point NChar Pattern_Syntax Pat_Syn Pattern_White_Space Pat_WS Quotation_Mark \
        QMark Radical Regional_Indicator RI Sentence_Terminal STerm Soft_Dotted SD Terminal_Punctuation \
        Term Unified_Ideograph UIdeo Uppercase Upper Variation_Selector VS White_Space WSpace space \
        XID_Continue XIDC XID_Start XIDS Any ASCII Assigned ";

    fn hex(p: &[char], i: &mut usize, n: usize) -> Option<u32> {
        let digits = p.get(*i..*i + n)?;
        let v = digits
            .iter()
            .try_fold(0, |v, c| Some(v * 16 + c.to_digit(16)?))?;
        *i += n;
        Some(v)
    }

    /// `\u` after the backslash and `u`: `{hex}` up to 0x10FFFF, or 4 hex digits that pair a lead
    /// surrogate with an escaped trail one.
    fn unicode_escape(p: &[char], i: &mut usize) -> Option<u32> {
        if p.get(*i) == Some(&'{') {
            *i += 1;
            let start = *i;
            let mut v: u32 = 0;
            while let Some(d) = p.get(*i).and_then(|c| c.to_digit(16)) {
                v = v
                    .checked_mul(16)?
                    .checked_add(d)
                    .filter(|&v| v <= 0x10ffff)?;
                *i += 1;
            }
            if *i == start || p.get(*i) != Some(&'}') {
                return None;
            }
            *i += 1;
            return Some(v);
        }
        let lead = hex(p, i, 4)?;
        if (0xd800..0xdc00).contains(&lead)
            && p.get(*i) == Some(&'\\')
            && p.get(*i + 1) == Some(&'u')
        {
            let mut j = *i + 2;
            if let Some(trail) = hex(p, &mut j, 4).filter(|t| (0xdc00..0xe000).contains(t)) {
                *i = j;
                return Some(0x10000 + ((lead - 0xd800) << 10) + (trail - 0xdc00));
            }
        }
        Some(lead)
    }

    /// `\p{..}` / `\P{..}` after the `p`: `[A-Za-z0-9_]` names, matched exactly.
    fn property(p: &[char], i: &mut usize) -> Option<()> {
        if p.get(*i) != Some(&'{') {
            return None;
        }
        *i += 1;
        let (mut name, mut value) = (String::new(), None::<String>);
        loop {
            let c = *p.get(*i)?;
            *i += 1;
            match c {
                '}' => break,
                '=' if value.is_none() => value = Some(String::new()),
                c if c.is_ascii_alphanumeric() || c == '_' => {
                    value.as_mut().unwrap_or(&mut name).push(c)
                }
                _ => return None,
            }
        }
        let gc = |v: &str| {
            PropertyParser::<GeneralCategoryGroup>::new()
                .get_strict(v)
                .is_some()
        };
        let ok = match value {
            None => gc(&name) || (!name.is_empty() && BINARY.contains(&format!(" {name} "))),
            Some(v) => match name.as_str() {
                "General_Category" | "gc" => gc(&v),
                // ICU names only scripts with characters (not `Hrkt` or ISO 15924's `Hans`, `Zsym`..).
                "Script" | "sc" | "Script_Extensions" | "scx" => PropertyParser::<Script>::new()
                    .get_strict(&v)
                    .is_some_and(|s| {
                        CodePointMapData::<Script>::new()
                            .iter_ranges_for_value(s)
                            .next()
                            .is_some()
                    }),
                _ => false,
            },
        };
        ok.then_some(())
    }

    /// An escape after the backslash, but `\b`, `\B`, `\k` and backreferences outside a class:
    /// `Some(Some(code point))`, `Some(None)` for a class escape, `None` for a syntax error.
    fn escape(p: &[char], i: &mut usize, in_class: bool) -> Option<Option<u32>> {
        let c = *p.get(*i)?;
        *i += 1;
        Some(Some(match c {
            'd' | 'D' | 's' | 'S' | 'w' | 'W' => return Some(None),
            'p' | 'P' => return property(p, i).map(|()| None),
            'f' => 0xc,
            'n' => 0xa,
            'r' => 0xd,
            't' => 0x9,
            'v' => 0xb,
            'b' if in_class => 0x8,
            '-' if in_class => u32::from('-'),
            'c' => {
                let l = p.get(*i).filter(|l| l.is_ascii_alphabetic())?;
                *i += 1;
                u32::from(*l) % 32
            }
            '0' if !p.get(*i).is_some_and(char::is_ascii_digit) => 0,
            'x' => hex(p, i, 2)?,
            'u' => unicode_escape(p, i)?,
            '^' | '$' | '\\' | '.' | '*' | '+' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '|'
            | '/' => u32::from(c),
            _ => return None,
        }))
    }

    /// A class after its `[`, through its `]`.
    fn class(p: &[char], i: &mut usize) -> Option<()> {
        if p.get(*i) == Some(&'^') {
            *i += 1;
        }
        let atom = |i: &mut usize| -> Option<Option<u32>> {
            let c = *p.get(*i)?;
            *i += 1;
            if c == '\\' {
                escape(p, i, true)
            } else {
                Some(Some(u32::from(c)))
            }
        };
        loop {
            if *p.get(*i)? == ']' {
                *i += 1;
                return Some(());
            }
            let from = atom(i)?;
            if p.get(*i) == Some(&'-') && p.get(*i + 1).is_some_and(|&c| c != ']') {
                *i += 1;
                // A range needs two single characters, in order.
                match (from, atom(i)?) {
                    (Some(a), Some(b)) if a <= b => {}
                    _ => return None,
                }
            }
        }
    }

    /// A `RegExpIdentifierName` and its `>`, escapes resolved.
    fn group_name(p: &[char], i: &mut usize) -> Option<Vec<u32>> {
        let mut name = Vec::new();
        loop {
            let mut c = u32::from(*p.get(*i)?);
            *i += 1;
            if c == u32::from('\\') && p.get(*i) == Some(&'u') {
                *i += 1;
                c = unicode_escape(p, i)?;
            }
            let ok = if name.is_empty() {
                c == u32::from('$')
                    || c == u32::from('_')
                    || CodePointSetData::new::<IdStart>().contains32(c)
            } else if c == u32::from('>') {
                return Some(name);
            } else {
                matches!(c, 0x24 | 0x200c | 0x200d)
                    || CodePointSetData::new::<IdContinue>().contains32(c)
            };
            if !ok || c == u32::from('\\') {
                return None;
            }
            name.push(c);
        }
    }

    /// `(?ims-ims:` after the `(?`.
    fn modifiers(p: &[char], i: &mut usize) -> Option<()> {
        let (mut seen, mut count, mut negated) = (String::new(), 0, false);
        loop {
            let c = *p.get(*i)?;
            *i += 1;
            match c {
                'i' | 'm' | 's' if !seen.contains(c) => {
                    seen.push(c);
                    count += 1;
                }
                '-' if !negated => negated = true,
                ':' if !(negated && count == 0) => return Some(()),
                _ => return None,
            }
        }
    }

    fn decimal(p: &[char], i: &mut usize) -> Option<u64> {
        let start = *i;
        let mut v: u64 = 0;
        while let Some(d) = p.get(*i).and_then(|c| c.to_digit(10)) {
            v = (v * 10 + u64::from(d)).min(INFINITY);
            *i += 1;
        }
        (*i > start).then_some(v)
    }

    /// `{n}`, `{n,}` or `{n,m}` after the `{`.
    fn interval(p: &[char], i: &mut usize) -> Option<(u64, u64)> {
        let min = decimal(p, i)?;
        let max = if p.get(*i) == Some(&',') {
            *i += 1;
            if p.get(*i) == Some(&'}') {
                INFINITY
            } else {
                decimal(p, i)?
            }
        } else {
            min
        };
        (p.get(*i) == Some(&'}')).then(|| *i += 1)?;
        Some((min, max))
    }

    pub fn validate(p: &[char]) -> Option<()> {
        // Open groups as (kind, disjunction id, alternative index); the root is disjunction 0.
        let mut stack: Vec<(Kind, usize, usize)> = vec![(Kind::Group, 0, 0)];
        let (mut disjunctions, mut captures, mut max_backref) = (1, 0u64, 0u64);
        let mut names: Vec<(Vec<u32>, Path)> = Vec::new();
        let mut refs: Vec<Vec<u32>> = Vec::new();
        let mut quantifiable = false;
        let mut i = 0;
        while i < p.len() {
            let c = p[i];
            i += 1;
            quantifiable = match c {
                '|' => {
                    stack.last_mut()?.2 += 1;
                    false
                }
                ')' if stack.len() > 1 => stack.pop()?.0 == Kind::Group,
                '(' => {
                    let mut kind = Kind::Group;
                    if p.get(i) == Some(&'?') {
                        i += 1;
                        match p.get(i)? {
                            ':' => i += 1,
                            '=' | '!' => (kind, i) = (Kind::Lookahead, i + 1),
                            '<' if matches!(p.get(i + 1), Some('=' | '!')) => {
                                (kind, i) = (Kind::Lookbehind, i + 2)
                            }
                            '<' => {
                                i += 1;
                                let path = stack.iter().map(|f| (f.1, f.2)).collect();
                                names.push((group_name(p, &mut i)?, path));
                                captures += 1;
                            }
                            _ => modifiers(p, &mut i)?,
                        }
                    } else {
                        captures += 1;
                    }
                    if captures > MAX_CAPTURES {
                        return None;
                    }
                    stack.push((kind, disjunctions, 0));
                    disjunctions += 1;
                    false
                }
                '^' | '$' => false,
                '*' | '+' | '?' | '{' => {
                    if c == '{' && interval(p, &mut i).is_none_or(|(min, max)| min > max) {
                        return None;
                    }
                    if !quantifiable {
                        return None;
                    }
                    if p.get(i) == Some(&'?') {
                        i += 1;
                    }
                    false
                }
                ')' | '}' | ']' => return None,
                '[' => {
                    class(p, &mut i)?;
                    true
                }
                '\\' => match *p.get(i)? {
                    'b' | 'B' => {
                        i += 1;
                        false
                    }
                    'k' => {
                        i += 1;
                        (p.get(i) == Some(&'<')).then(|| i += 1)?;
                        refs.push(group_name(p, &mut i)?);
                        true
                    }
                    '1'..='9' => {
                        max_backref = max_backref.max(decimal(p, &mut i)?);
                        true
                    }
                    _ => {
                        escape(p, &mut i, false)?;
                        true
                    }
                },
                _ => true,
            };
        }
        if stack.len() != 1
            || max_backref > captures
            || !refs.iter().all(|r| names.iter().any(|n| &n.0 == r))
        {
            return None;
        }
        // Two groups may share a name only in different alternatives of a disjunction holding both.
        // shortcut: pairwise over same-named groups, quadratic in one name's count; fine for real patterns.
        for (a, (name, path)) in names.iter().enumerate() {
            for (other, other_path) in &names[a + 1..] {
                let apart = path
                    .iter()
                    .zip(other_path)
                    .take_while(|(x, y)| x.0 == y.0)
                    .any(|(x, y)| x.1 != y.1);
                if name == other && !apart {
                    return None;
                }
            }
        }
        Some(())
    }
}

// ------------------------------------------------------------------
// hostname.ts and idn_hostname.ts call idna/: shared with idna-rs (its port, verbatim).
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
    fn every_regex_compiles() {
        for f in [
            is_duration,
            is_email,
            is_i_pv4,
            is_i_pv6,
            is_json_pointer,
            is_relative_json_pointer,
            is_uri,
            is_uri_reference,
            is_uri_template,
            is_uuid,
        ] {
            assert!(f(s("")).is_ok());
        }
        assert!(is_json_pointer_uri_fragment(s("#/a")).unwrap());
        assert!(is_time(s("23:59:60Z"), None).unwrap());
        assert!(is_uri(s("http://[v1.x]/")).unwrap() && is_uri_reference(s("//a/b")).unwrap());
        assert!(is_email(s("a@B.com")).unwrap() && !is_email(s("a@\u{212a}.com")).unwrap());
        assert!(is_i_pv6(s("::FFFF:1.2.3.4")).unwrap() && is_uri_template(s("{+A}")).unwrap());
        assert!(
            is_duration(s("P1W")).unwrap()
                && is_i_pv4(s("1.2.3.4")).unwrap()
                && is_uuid(s("2EB8AA08-aa98-11ea-b4aa-73b441d16380")).unwrap()
        );
    }

    #[test]
    fn dates_and_times() {
        assert!(is_date(s("2000-02-29")).unwrap() && !is_date(s("1900-02-29")).unwrap());
        assert!(!is_date(s("2020-1\u{ff12}-12")).unwrap());
        assert!(
            is_time(s("15:59:60-08:00"), None).unwrap() && !is_time(s("12:00:60Z"), None).unwrap()
        );
        assert!(
            !is_time(s("12:00:00"), None).unwrap() && is_time(s("12:00:00"), Some(false)).unwrap()
        );
        assert!(
            is_date_time(s("2020-12-12t20:20:40z")).unwrap()
                && !is_date_time(s("2020-12-12TT20:20:40Z")).unwrap()
        );
    }

    #[test]
    fn idn_emails() {
        assert!(is_idn_email(s("\u{5b9e}\u{4f8b}@\u{5b9e}\u{4f8b}.\u{6d4b}\u{8bd5}")).unwrap());
        assert!(
            is_idn_email(s("joe@\u{345}.com")).unwrap() && !is_idn_email(s("joe@x-.com")).unwrap()
        );
        assert!(
            is_idn_email(s("\"a\\\"b\"@x")).unwrap() && !is_idn_email(s("\"a\\\nb\"@x")).unwrap()
        );
    }

    #[test]
    fn iris() {
        assert!(is_iri(s("http://[v1.x]/")).unwrap() && !is_iri(s("http://a/%zz")).unwrap());
        assert!(
            is_iri_reference(s("../a")).unwrap()
                && !is_iri_reference(s("httpx//example.com")).unwrap()
        );
        assert!(is_url(s("a:b")).unwrap() && !is_url(s("//a")).unwrap());
    }

    #[test]
    fn regexes() {
        for ok in [
            "",
            "(?<n>a)|(?<n>b)",
            "\\p{sc=Latn}",
            "a{2147483648,2147483647}",
            "(?i-:a)",
            "[a-z-\\d]",
            "\\u{10FFFF}",
            "(?<a\\u{200c}>a)",
        ] {
            assert!(is_regex(s(ok)).unwrap(), "{ok}");
        }
        for bad in [
            "(?:(?<n>a)|b)(?<n>c)",
            "\\p{sc=Hrkt}",
            "x{2,1}",
            "(?-:a)",
            "(?=a)*",
            "[\\d-z]",
            "\\a",
            "(a)\\2",
            "\\k<a>",
            "{",
            "(?i)a",
        ] {
            assert!(!is_regex(s(bad)).unwrap(), "{bad}");
        }
        assert!(
            is_regex(s(&"(a)".repeat(32767))).unwrap()
                && !is_regex(s(&"(a)".repeat(32768))).unwrap()
        );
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
