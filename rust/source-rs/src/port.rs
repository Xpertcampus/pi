//! The Rust port of `packages/codemode/src/source.ts`.

#![forbid(unsafe_code)]

use serde_json::{Map, Value, json};

use crate::js;

const CODEMODE_OPTIONS_PREFIX: &str = "// @options:";
const SUPPORTED_FIELDS: [&str; 2] = ["max_output_tokens", "timeout_ms"];
const SUPPORTED_FIELDS_TEXT: &str = "`max_output_tokens` and `timeout_ms`";
const MAX_TIMEOUT_MS: f64 = 2_147_483_647.0;

/// JS WhiteSpace and LineTerminator, which `trim` strips (Rust's `trim` differs: no U+FEFF, but U+0085).
fn js_ws(c: char) -> bool {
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

fn js_trim(s: &str) -> &str {
    s.trim_matches(js_ws)
}

/// `Number.isSafeInteger(value) && value >= 0`.
fn safe_integer(value: &Value) -> Option<f64> {
    let n = value.as_f64()?;
    (n.fract() == 0.0 && n.abs() <= 9_007_199_254_740_991.0 && n >= 0.0).then_some(n)
}

fn not_object() -> String {
    format!("@options must be a JSON object with supported fields {SUPPORTED_FIELDS_TEXT}")
}

fn parse_options(directive: &str) -> Result<Value, String> {
    if directive.is_empty() {
        return Err(not_object());
    }
    // shortcut: the JSON detail is serde_json's wording, not V8's; the prefix matches.
    let value: Value = serde_json::from_str(directive).map_err(|e| {
        format!("@options must be valid JSON with supported fields {SUPPORTED_FIELDS_TEXT}: {e}")
    })?;
    let Value::Object(fields) = value else {
        return Err(not_object());
    };
    if let Some(key) = fields
        .keys()
        .find(|k| !SUPPORTED_FIELDS.contains(&k.as_str()))
    {
        return Err(format!(
            "@options only supports {SUPPORTED_FIELDS_TEXT}; got `{key}`"
        ));
    }
    let mut options = Map::new();
    if let Some(v) = fields.get("max_output_tokens") {
        let n = safe_integer(v).ok_or(
            "@options field `max_output_tokens` must be a non-negative safe integer".to_string(),
        )?;
        options.insert("maxOutputTokens".into(), js::number(n));
    }
    if let Some(v) = fields.get("timeout_ms") {
        let n = safe_integer(v)
            .filter(|&n| n != 0.0 && n <= MAX_TIMEOUT_MS)
            .ok_or(format!(
                "@options field `timeout_ms` must be a positive integer up to {MAX_TIMEOUT_MS}"
            ))?;
        options.insert("timeoutMs".into(), js::number(n));
    }
    Ok(Value::Object(options))
}

/// Port of `parseCodemodeSource` (`packages/codemode/src/source.ts:101`).
pub fn parse_codemode_source(input: String) -> Result<Value, String> {
    if js_trim(&input).is_empty() {
        return Err("Expected JavaScript source text (non-empty). Provide JS only, optionally with a first line `// @options: {\"max_output_tokens\": 1000}`.".into());
    }
    let mut lines = input.split('\n');
    // INFALLIBLE: `split` yields at least one item.
    let first = lines.next().unwrap_or_default();
    if let Some(i) = lines.position(|line| {
        line.trim_start_matches(js_ws)
            .starts_with(CODEMODE_OPTIONS_PREFIX)
    }) {
        return Err(format!(
            "The {CODEMODE_OPTIONS_PREFIX} line must be the first line of the input; found one on line {}",
            i + 2
        ));
    }
    let first_line = first.strip_suffix('\r').unwrap_or(first);
    let Some(rest) = first_line
        .trim_start_matches(js_ws)
        .strip_prefix(CODEMODE_OPTIONS_PREFIX)
    else {
        return Ok(json!({ "code": input, "options": {} }));
    };
    let code = input.find('\n').map_or("", |i| &input[i..]);
    if js_trim(code).is_empty() {
        return Err(
            "The @options line must be followed by JavaScript source on subsequent lines".into(),
        );
    }
    Ok(json!({ "code": code, "options": parse_options(js_trim(rest))? }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: &str) -> Result<Value, String> {
        parse_codemode_source(s.into())
    }

    #[test]
    fn options_line() {
        assert_eq!(
            parse("// @options: {\"timeout_ms\": 5}\r\ntext(1)").unwrap(),
            json!({ "code": "\ntext(1)", "options": { "timeoutMs": 5 } })
        );
        assert_eq!(
            parse("text(1)").unwrap(),
            json!({ "code": "text(1)", "options": {} })
        );
        assert!(parse("\u{feff}").is_err());
        assert!(parse("// @options: {}").is_err());
        assert!(parse("// @options: {\"timeout_ms\": 0}\nx").is_err());
        assert!(
            parse("// @options: {\"a\": 1}\nx")
                .unwrap_err()
                .contains("got `a`")
        );
        assert!(
            parse("x\n  // @options: {}")
                .unwrap_err()
                .ends_with("line 2")
        );
        // V8 reads 1e400 as Infinity, which is not a safe integer.
        assert!(
            parse("// @options: {\"max_output_tokens\": 1e400}\nx")
                .unwrap_err()
                .contains("safe integer")
        );
    }
}
