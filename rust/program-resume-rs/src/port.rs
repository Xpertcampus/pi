//! The Rust port of `packages/tui/src/program-resume.ts`.
//!
//! `takeProgramResumeToken` stays in TypeScript: it deletes the token from the caller's env object.

#![forbid(unsafe_code)]

use base64::Engine;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::js;

const MAX_SEQUENCE_BYTES: usize = 2048;
const MAX_ARGV_ELEMENTS: usize = 64;

fn type_error(what: &str) -> String {
    format!("TypeError: {what}")
}

/// A JS string received from JS: its text (lone surrogates replaced) and whether it was well formed.
fn as_js_string(v: &Value) -> Option<(String, bool)> {
    if let Value::String(s) = v {
        return Some((s.clone(), true));
    }
    js::string_units(v).map(|u| match String::from_utf16(&u) {
        Ok(s) => (s, true),
        Err(_) => (String::from_utf16_lossy(&u), false),
    })
}

/// JS `String(v)` as a template literal prints it.
// shortcut: an object with its own `toString` key prints "[object Object]" here; JS would call or reject it.
fn js_to_string(v: &Value) -> String {
    if let Some(n) = js::as_number(v) {
        return js::number_to_string(n);
    }
    if js::is_undefined(v) {
        return "undefined".into();
    }
    if let Some((s, _)) = as_js_string(v) {
        return s;
    }
    match v {
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Array(items) => items
            .iter()
            .map(|i| {
                if i.is_null() || js::is_undefined(i) {
                    String::new()
                } else {
                    js_to_string(i)
                }
            })
            .collect::<Vec<_>>()
            .join(","),
        _ => "[object Object]".into(),
    }
}

/// JS `obj.key`, throwing where JS reads a property of null or undefined.
fn prop<'a>(obj: &'a Value, key: &str) -> Result<Option<&'a Value>, String> {
    if obj.is_null() || js::is_undefined(obj) {
        return Err(type_error(&format!(
            "Cannot read properties of {} (reading '{key}')",
            js_to_string(obj)
        )));
    }
    let is_plain_object =
        obj.is_object() && js::as_number(obj).is_none() && js::string_units(obj).is_none();
    Ok(obj
        .get(key)
        .filter(|v| is_plain_object && !js::is_undefined(v)))
}

/// Posix `path.isAbsolute`, which throws for a non-string.
fn is_absolute(v: &Value) -> Result<bool, String> {
    as_js_string(v)
        .map(|(s, _)| s.starts_with('/'))
        .ok_or_else(|| type_error("The \"path\" argument must be of type string"))
}

/// `isReportableText`, which throws for a non-string.
fn is_reportable_text(v: &Value) -> Result<bool, String> {
    let (s, well_formed) =
        as_js_string(v).ok_or_else(|| type_error("text.isWellFormed is not a function"))?;
    Ok(well_formed
        && !s
            .chars()
            .any(|c| matches!(c, '\u{0}'..='\u{1f}' | '\u{7f}'..='\u{9f}')))
}

/// The argv strings and the cwd of a reportable command.
type Reportable = (Vec<String>, Option<String>);

/// `isReportableCommand`; returns the argv strings and cwd when reportable.
fn reportable_command(command: &Value) -> Result<Option<Reportable>, String> {
    let argv = prop(command, "argv")?;
    let not_iterable = || type_error("command.argv is not iterable");
    let (program, len, items) = match argv {
        Some(Value::Array(items)) => (items.first().cloned(), items.len(), Some(items)),
        Some(v) => {
            // A string argv destructures to its first code point and has no `every`.
            let (s, _) = as_js_string(v).ok_or_else(not_iterable)?;
            let units = js::string_units(v).unwrap_or_default();
            (
                s.chars().next().map(|c| Value::from(c.to_string())),
                units.len(),
                None,
            )
        }
        None => return Err(not_iterable()),
    };
    let Some(program) = program.filter(|p| !js::is_undefined(p)) else {
        return Ok(None);
    };
    if len > MAX_ARGV_ELEMENTS {
        return Ok(None);
    }
    let is_bare_name = match (&program, as_js_string(&program)) {
        (_, Some((s, _))) => !s.is_empty() && !s.starts_with('-') && !s.contains(['\\', '/']),
        (Value::Null, _) => return Err(type_error("Cannot read properties of null")),
        (Value::Array(a), _) if !a.is_empty() => {
            return Err(type_error("program.startsWith is not a function"));
        }
        _ => false,
    };
    if !is_bare_name && !is_absolute(&program)? {
        return Ok(None);
    }
    let cwd = prop(command, "cwd")?;
    if let Some(cwd) = cwd
        && !(is_absolute(cwd)? && is_reportable_text(cwd)?)
    {
        return Ok(None);
    }
    let items = items.ok_or_else(|| type_error("command.argv.every is not a function"))?;
    for item in items {
        if !is_reportable_text(item)? {
            return Ok(None);
        }
    }
    let strings = items.iter().map(js_to_string).collect();
    Ok(Some((strings, cwd.map(js_to_string))))
}

fn encode_text(text: &str) -> String {
    base64::engine::general_purpose::STANDARD.encode(text)
}

fn format_report(pairs: &[String], sender: &Value) -> Result<String, String> {
    let field = |key| prop(sender, key).map(|v| v.map_or("undefined".into(), js_to_string));
    let (pid, time, token) = (field("pid")?, field("time")?, field("token")?);
    let mut body = format!("pid={pid}:time={time}");
    for pair in pairs {
        body.push(':');
        body.push_str(pair);
    }
    let digest = Sha256::digest(format!("{body}:{token}"));
    let mac: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    Ok(format!("\x1b]7577;{body}:mac={mac}\x1b\\"))
}

/// Port of `formatProgramResume` (`packages/tui/src/program-resume.ts:50`).
pub fn format_program_resume(command: Value, sender: Value) -> Result<Option<String>, String> {
    let Some((argv, cwd)) = reportable_command(&command)? else {
        return Ok(None);
    };
    let encoded: Vec<String> = argv.iter().map(|a| encode_text(a)).collect();
    let mut pairs = vec![format!("argv={}", encoded.join(","))];
    if let Some(cwd) = cwd {
        pairs.push(format!("cwd={}", encode_text(&cwd)));
    }
    let sequence = format_report(&pairs, &sender)?;
    Ok((sequence.len() <= MAX_SEQUENCE_BYTES).then_some(sequence))
}

/// Port of `formatProgramResumeClear` (`packages/tui/src/program-resume.ts:59`).
pub fn format_program_resume_clear(sender: Value) -> Result<String, String> {
    format_report(&["clear=1".to_string()], &sender)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sender() -> Value {
        json!({ "token": "dummy-token-replace-me", "pid": 74877, "time": 1795543200 })
    }

    #[test]
    fn spec_examples() {
        assert_eq!(
            format_program_resume(
                json!({ "argv": ["lazygit"], "cwd": "/home/user/src/project" }),
                sender()
            )
            .unwrap()
            .unwrap(),
            "\x1b]7577;pid=74877:time=1795543200:argv=bGF6eWdpdA==:cwd=L2hvbWUvdXNlci9zcmMvcHJvamVjdA==:mac=35cb909805c380336efd3689a125acc774a9dec8422a1d21492ebec06ca758e1\x1b\\"
        );
        assert_eq!(
            format_program_resume_clear(sender()).unwrap(),
            "\x1b]7577;pid=74877:time=1795543200:clear=1:mac=c30603369f98fef581a4098be889175b0c74f0641e49f8b25f4326cb38f97c93\x1b\\"
        );
    }

    #[test]
    fn unreportable_and_throws() {
        for cmd in [
            json!({ "argv": [] }),
            json!({ "argv": ["./run.sh"] }),
            json!({ "argv": ["pi", "a\nb"] }),
            json!({ "argv": ["pi"], "cwd": "rel" }),
        ] {
            assert_eq!(format_program_resume(cmd, sender()).unwrap(), None);
        }
        assert!(format_program_resume(json!(null), sender()).is_err());
        assert!(format_program_resume(json!({ "argv": "pi" }), sender()).is_err());
        assert!(format_program_resume(json!({ "argv": ["pi", 2] }), sender()).is_err());
        assert!(format_program_resume_clear(json!(null)).is_err());
        assert_eq!(js_to_string(&json!([1, [2, null], "a"])), "1,2,,a");
    }
}
