//! The Rust port of `packages/tui/src/terminal-colors.ts`.

#![forbid(unsafe_code)]

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};

use crate::js;

// JS `\d` without the `u` flag is ASCII, and `$` without `m` is the end of the string.
static OSC_COLOR_RESPONSE_PATTERN: LazyLock<Regex> = LazyLock::new(|| {
    // INFALLIBLE: a constant pattern.
    Regex::new(r"^\x1b\](?:(1[01])|4;([0-9]{1,3}));([^\x07\x1b]*)(?:\x07|\x1b\\)$").unwrap()
});
static COLOR_SCHEME_REPORT_PATTERN: LazyLock<Regex> = LazyLock::new(|| {
    // INFALLIBLE: a constant pattern.
    Regex::new(r"^(?:\x1b\[\?997;(1|2)n)+$").unwrap()
});

fn rgb(r: f64, g: f64, b: f64) -> Value {
    json!({ "r": js::number(r), "g": js::number(g), "b": js::number(b) })
}

fn is_hex(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|c| c.is_ascii_hexdigit())
}

/// JS `parseInt(s, 16)` for a string of hex digits only: exact up to 32 digits, then as V8's
/// double arithmetic gives it (Infinity past 256 digits).
fn parse_hex(s: &str) -> f64 {
    match u128::from_str_radix(s, 16) {
        Ok(n) => n as f64,
        Err(_) => s.bytes().fold(0.0, |acc, c| {
            acc * 16.0 + f64::from((c as char).to_digit(16).unwrap_or(0))
        }),
    }
}

fn hex_to_rgb(hex: &str) -> Value {
    let n = hex.strip_prefix('#').unwrap_or(hex);
    rgb(
        parse_hex(&n[0..2]),
        parse_hex(&n[2..4]),
        parse_hex(&n[4..6]),
    )
}

fn parse_osc_hex_channel(channel: &str) -> Option<f64> {
    if !is_hex(channel) {
        return None;
    }
    let max = 16f64.powi(i32::try_from(channel.len()).unwrap_or(i32::MAX)) - 1.0;
    if max <= 0.0 {
        return None;
    }
    Some(js::math_round((parse_hex(channel) / max) * 255.0))
}

/// JS `String.prototype.trim`: WhiteSpace and LineTerminator, which differ from Rust's `trim`
/// (JS trims U+FEFF, Rust trims U+0085).
fn js_trim(s: &str) -> &str {
    let ws = |c: char| {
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
    };
    s.trim_matches(ws)
}

fn channels(r: Option<f64>, g: Option<f64>, b: Option<f64>) -> Value {
    match (r, g, b) {
        (Some(r), Some(g), Some(b)) => rgb(r, g, b),
        _ => js::undefined(),
    }
}

fn parse_osc_color_value(raw_value: &str) -> Value {
    let value = js_trim(raw_value);
    if let Some(hex) = value.strip_prefix('#') {
        if hex.len() == 6 && is_hex(hex) {
            return hex_to_rgb(value);
        }
        if hex.len() == 12 && is_hex(hex) {
            let ch = |i: usize| parse_osc_hex_channel(&hex[i..i + 4]);
            return channels(ch(0), ch(4), ch(8));
        }
        return js::undefined();
    }
    // `/^rgba?:/i` without `u`: ASCII case folding only.
    let lower = |n: usize| value.get(..n).map(str::to_ascii_lowercase);
    let rgb_value = if lower(5).as_deref() == Some("rgba:") {
        &value[5..]
    } else if lower(4).as_deref() == Some("rgb:") {
        &value[4..]
    } else {
        value
    };
    let mut parts = rgb_value.split('/');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(r), Some(g), Some(b)) => channels(
            parse_osc_hex_channel(r),
            parse_osc_hex_channel(g),
            parse_osc_hex_channel(b),
        ),
        _ => js::undefined(),
    }
}

/// Port of `parseOscColorResponse` (`packages/tui/src/terminal-colors.ts:48`).
pub fn parse_osc_color_response(data: String) -> Result<Option<Value>, String> {
    let Some(m) = OSC_COLOR_RESPONSE_PATTERN.captures(&data) else {
        return Ok(None);
    };
    let target = match m.get(1).map(|g| g.as_str()) {
        Some("10") => json!("foreground"),
        Some(_) => json!("background"),
        // INFALLIBLE: the pattern matched group 2 as 1 to 3 ASCII digits.
        None => json!(m[2].parse::<u16>().unwrap()),
    };
    Ok(Some(
        json!({ "target": target, "rgb": parse_osc_color_value(&m[3]) }),
    ))
}

/// Port of `parseTerminalColorSchemeReport` (`packages/tui/src/terminal-colors.ts:85`).
pub fn parse_terminal_color_scheme_report(data: String) -> Result<Option<String>, String> {
    // The regex crate reports a repeated group's last match, as JS does.
    Ok(COLOR_SCHEME_REPORT_PATTERN
        .captures(&data)
        .map(|m| if &m[1] == "2" { "light" } else { "dark" }.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn osc_replies() {
        let r = parse_osc_color_response("\x1b]11;rgb:ffff/0000/8080\x07".into())
            .unwrap()
            .unwrap();
        assert_eq!(
            r,
            json!({ "target": "background", "rgb": { "r": 255, "g": 0, "b": 128 } })
        );
        let r = parse_osc_color_response("\x1b]4;7;#ABCDEF\x1b\\".into())
            .unwrap()
            .unwrap();
        assert_eq!(
            r,
            json!({ "target": 7, "rgb": { "r": 171, "g": 205, "b": 239 } })
        );
        let r = parse_osc_color_response("\x1b]10;rgb:zz/0/0\x07".into())
            .unwrap()
            .unwrap();
        assert_eq!(r["rgb"], js::undefined());
        assert_eq!(
            parse_osc_color_response("\x1b]12;rgb:0/0/0\x07".into()).unwrap(),
            None
        );
    }

    #[test]
    fn huge_channel_is_nan() {
        let reply = format!("\x1b]11;rgb:{}/0/0\x07", "f".repeat(300));
        let r = parse_osc_color_response(reply).unwrap().unwrap();
        assert_eq!(r["rgb"]["r"], json!({ "$num": "NaN" }));
    }

    #[test]
    fn trim_is_js_trim() {
        assert_eq!(js_trim("\u{feff} #abcdef\u{3000}"), "#abcdef");
        assert_eq!(js_trim("\u{85}x"), "\u{85}x");
    }

    #[test]
    fn scheme_reports_use_last() {
        let f = |s: &str| parse_terminal_color_scheme_report(s.into()).unwrap();
        assert_eq!(f("\x1b[?997;1n\x1b[?997;2n").as_deref(), Some("light"));
        assert_eq!(f("\x1b[?997;2n\x1b[?997;1n").as_deref(), Some("dark"));
        assert_eq!(f("\x1b[?997;3n"), None);
    }
}
