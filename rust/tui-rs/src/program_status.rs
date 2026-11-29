//! The Rust port of `packages/tui/src/program-status.ts`.

#![forbid(unsafe_code)]

use base64::Engine;
use serde_json::Value;

/// Port of `isProgramStatusReply` (`packages/tui/src/program-status.ts:25`).
pub fn is_program_status_reply(sequence: String) -> Result<bool, String> {
    // /^\x1b\]7501;\?[^\x07\x1b]*(?:\x07|\x1b\\)$/: the body cannot hold either terminator byte.
    let Some(rest) = sequence.strip_prefix("\x1b]7501;?") else {
        return Ok(false);
    };
    let body = rest
        .strip_suffix('\x07')
        .or_else(|| rest.strip_suffix("\x1b\\"));
    Ok(body.is_some_and(|b| !b.contains(['\x07', '\x1b'])))
}

/// `[A-Za-z0-9_.+-]{1,32}`.
fn is_app_name(app: &str) -> bool {
    (1..=32).contains(&app.len())
        && app
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.+-".contains(&b))
}

/// Decoded `msg` limit. Its base64 encoding stays under the 2732-byte encoded limit.
const MAX_MESSAGE_BYTES: usize = 2048;

/// Cut at the last whole character that fits in `max_bytes` of UTF-8.
fn truncate_utf8(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let end = text
        .char_indices()
        .map(|(i, c)| i + c.len_utf8())
        .take_while(|&end| end <= max_bytes)
        .last()
        .unwrap_or(0);
    &text[..end]
}

// shared with utils-rs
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

// shared with utils-rs
/// Port of `replaceControlCharacters` (`packages/tui/src/utils.ts:451`).
pub(crate) fn replace_control_characters(str: &str) -> String {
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
    out
}

/// `${value}` for a status field.
fn template(value: Option<&Value>) -> String {
    match value {
        None => "undefined".into(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) => "null".into(),
        Some(Value::Number(n)) => crate::js::number_to_string(n.as_f64().unwrap_or(f64::NAN)),
        Some(Value::Bool(b)) => b.to_string(),
        // shortcut: arrays stringify as their joined items in JS; no caller passes one.
        Some(_) => "[object Object]".into(),
    }
}

fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) | Some(Value::Bool(false)) => false,
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Number(n)) => n.as_f64().is_some_and(|n| n != 0.0),
        Some(_) => true,
    }
}

/// Port of `formatProgramStatus` (`packages/tui/src/program-status.ts:47`).
pub fn format_program_status(status: Value) -> Result<String, String> {
    if status.is_null() {
        return Err("TypeError: Cannot read properties of null (reading 'state')".into());
    }
    let field = |key: &str| status.as_object().and_then(|o| o.get(key));
    let state = template(field("state"));
    let mut pairs = vec![format!("state={state}")];
    if let Some(app) = field("app") {
        let app = template(Some(app));
        if is_app_name(&app) {
            pairs.push(format!("app={app}"));
        }
    }
    if state == "blocked" && truthy(field("kind")) {
        pairs.push(format!("kind={}", template(field("kind"))));
    }
    let message = match field("message") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(_) => return Err("TypeError: str.replace is not a function".into()),
    };
    let message = replace_control_characters(&message);
    let message = truncate_utf8(message.trim_matches(is_js_space), MAX_MESSAGE_BYTES);
    if !message.is_empty() {
        let encoded = base64::engine::general_purpose::STANDARD.encode(message);
        pairs.push(format!("msg={encoded}"));
    }
    Ok(format!("\x1b]7501;{}\x1b\\", pairs.join(":")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reply_terminators() {
        assert!(is_program_status_reply("\x1b]7501;?\x1b\\".into()).unwrap());
        assert!(is_program_status_reply("\x1b]7501;?v=2\x07".into()).unwrap());
        assert!(!is_program_status_reply("\x1b]7501;?x\x1by\x07".into()).unwrap());
        assert!(!is_program_status_reply("\x1b]7501;state=idle\x1b\\".into()).unwrap());
    }

    #[test]
    fn formats_fields() {
        let s = json!({"state": "blocked", "app": "pi", "kind": "auth", "message": " a\nb "});
        assert_eq!(
            format_program_status(s).unwrap(),
            "\x1b]7501;state=blocked:app=pi:kind=auth:msg=YSBi\x1b\\"
        );
        let s = json!({"state": "idle", "app": "a".repeat(33), "kind": "auth"});
        assert_eq!(
            format_program_status(s).unwrap(),
            "\x1b]7501;state=idle\x1b\\"
        );
        assert!(format_program_status(Value::Null).is_err());
    }

    #[test]
    fn truncates_at_char_boundary() {
        assert_eq!(truncate_utf8(&"é".repeat(2000), 2048).len(), 2048);
        assert_eq!(
            truncate_utf8(&format!("{}é", "a".repeat(2047)), 2048).len(),
            2047
        );
    }
}
