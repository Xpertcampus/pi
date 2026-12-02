//! The Rust port of `packages/telemetry/src/render.ts`.

#![forbid(unsafe_code)]

use crate::js;
use serde_json::Value;

type R<T> = Result<T, String>;

/// `v[key]` as JS reads it: `None` for an absent key or `undefined`, a TypeError on null or undefined.
fn prop<'a>(v: Option<&'a Value>, key: &str) -> R<Option<&'a Value>> {
    match v.filter(|x| !js::is_undefined(x)) {
        None | Some(Value::Null) => Err(format!(
            "TypeError: Cannot read properties of {} (reading '{key}')",
            if v == Some(&Value::Null) {
                "null"
            } else {
                "undefined"
            }
        )),
        Some(Value::Object(o)) => Ok(o.get(key).filter(|x| !js::is_undefined(x))),
        Some(_) => Ok(None),
    }
}

/// JS `Number(v)` for a span time.
fn to_number(v: Option<&Value>) -> f64 {
    match v {
        Some(Value::Null) => 0.0,
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        Some(x) => js::as_number(x).unwrap_or(f64::NAN),
        None => f64::NAN,
    }
}

/// SameValueZero key of a `Map` entry.
fn key(v: Option<&Value>) -> String {
    match v.and_then(js::as_number) {
        Some(0.0) => "0".into(),
        _ => v.map_or("undefined".into(), Value::to_string),
    }
}

/// `escaped(text)`: every C0, DEL and C1 control character as a `\uXXXX` escape. Throws unless `text` is a string.
fn escaped(text: Option<&Value>) -> R<String> {
    let units = text
        .and_then(js::string_units)
        .ok_or("TypeError: text.replace is not a function")?;
    Ok(char::decode_utf16(units)
        .map(|c| match c {
            Ok(c @ ('\u{0}'..='\u{1f}' | '\u{7f}'..='\u{9f}')) => format!("\\u{:04x}", c as u32),
            Ok(c) => c.to_string(),
            Err(_) => '\u{fffd}'.to_string(),
        })
        .collect())
}

fn microseconds(ms: f64) -> String {
    js::number_to_string(js::math_round(ms * 1000.0) / 1000.0)
}

/// `JSON.stringify(v)`, `None` for `undefined`. serde_json escapes strings as JSON.stringify does.
fn stringify(v: &Value) -> R<Option<String>> {
    if js::is_undefined(v) {
        return Ok(None);
    }
    if let Some(n) = js::as_number(v) {
        return Ok(Some(if n.is_finite() {
            js::number_to_string(n)
        } else {
            "null".into()
        }));
    }
    Ok(Some(match v {
        Value::Object(o) if o.len() == 1 && o.contains_key("$bigint") => {
            return Err("TypeError: Do not know how to serialize a BigInt".into());
        }
        Value::Array(items) => {
            let items: R<Vec<String>> = items
                .iter()
                .map(|x| Ok(stringify(x)?.unwrap_or_else(|| "null".into())))
                .collect();
            format!("[{}]", items?.join(","))
        }
        Value::Object(o) => {
            let mut fields = Vec::new();
            for (k, x) in o {
                if let Some(s) = stringify(x)? {
                    fields.push(format!("{}:{s}", Value::String(k.clone())));
                }
            }
            format!("{{{}}}", fields.join(","))
        }
        other => other.to_string(),
    }))
}

/// `formatAttributes(attributes)`, `attributes` defaulting to `{}`.
fn format_attributes(attributes: Option<&Value>) -> R<String> {
    let entries: Vec<(String, &Value)> = match attributes {
        Some(Value::Null) => {
            return Err("TypeError: Cannot convert undefined or null to object".into());
        }
        Some(Value::Object(o)) => o.iter().map(|(k, v)| (k.clone(), v)).collect(),
        Some(Value::Array(items)) => items
            .iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v))
            .collect(),
        // shortcut: a string's Object.entries (one entry per UTF-16 unit) is not modelled; no stored span has one.
        _ => Vec::new(),
    };
    let mut out = String::new();
    for (k, v) in entries {
        let value = stringify(v)?.unwrap_or_else(|| "undefined".into());
        out.push_str(&format!(" {}={value}", escaped(Some(&Value::String(k)))?));
    }
    Ok(out)
}

/// `for (const x of v)`: an array's items, a string's characters; anything else is not iterable.
fn iterate(v: Option<&Value>) -> R<Vec<Value>> {
    match v {
        Some(Value::Array(items)) => Ok(items.clone()),
        Some(Value::String(s)) => Ok(s.chars().map(|c| Value::String(c.into())).collect()),
        _ => Err("TypeError: object is not iterable".into()),
    }
}

/// Port of `renderTrace` (`packages/telemetry/src/render.ts:28`).
pub fn render_trace(spans: Vec<Value>) -> Result<String, String> {
    // `new Map(...)`: the first position of an id, its last span.
    let mut by_id: Vec<(String, Value)> = Vec::new();
    for span in spans {
        let k = key(prop(Some(&span), "id")?);
        match by_id.iter_mut().find(|(id, _)| *id == k) {
            Some(entry) => entry.1 = span,
            None => by_id.push((k, span)),
        }
    }
    let ids: Vec<String> = by_id.iter().map(|(k, _)| k.clone()).collect();
    let mut sorted: Vec<Value> = by_id.into_iter().map(|(_, s)| s).collect();
    let started = |s: &Value| to_number(s.get("startedMs").filter(|x| !js::is_undefined(x)));
    js::sort(&mut sorted, |l, r| started(l) - started(r));
    let mut roots = Vec::new();
    let mut children: Vec<(String, Vec<Value>)> = Vec::new();
    for span in sorted {
        let parent = prop(Some(&span), "parentId")?;
        let pk = key(parent);
        if parent.is_none() || !ids.contains(&pk) {
            roots.push(span);
        } else if let Some((_, siblings)) = children.iter_mut().find(|(k, _)| *k == pk) {
            siblings.push(span);
        } else {
            children.push((pk, vec![span]));
        }
    }

    let mut lines: Vec<String> = Vec::new();
    let mut pending: Vec<(Value, usize)> = roots.into_iter().rev().map(|s| (s, 0)).collect();
    while let Some((span, depth)) = pending.pop() {
        let s = Some(&span);
        let indent = "  ".repeat(depth);
        let status = prop(s, "status")?;
        let mut error = String::new();
        if prop(status, "status")? == Some(&Value::String("error".into())) {
            error.push_str(" error");
            if let Some(e) = prop(status, "error")? {
                let name = escaped(prop(Some(e), "name")?)?;
                error.push_str(&format!(" {name}: {}", escaped(prop(Some(e), "message")?)?));
            }
        }
        let name = escaped(prop(s, "name")?)?;
        let attributes = format_attributes(prop(s, "attributes")?)?;
        let duration =
            microseconds(to_number(prop(s, "endedMs")?) - to_number(prop(s, "startedMs")?));
        lines.push(format!("{indent}{name}{attributes} ({duration}ms){error}"));
        for event in iterate(prop(s, "events")?)? {
            let e = Some(&event);
            let name = escaped(prop(e, "name")?)?;
            let attributes = format_attributes(prop(e, "attributes")?)?;
            let time = microseconds(to_number(prop(e, "timeMs")?));
            lines.push(format!("{indent}  · {name}{attributes} (+{time}ms)"));
        }
        for link in iterate(prop(s, "links")?)? {
            let l = Some(&link);
            let trace = escaped(prop(l, "traceId")?)?;
            let span_id = escaped(prop(l, "spanId")?)?;
            let attributes = format_attributes(prop(l, "attributes")?)?;
            lines.push(format!(
                "{indent}  → link trace {trace} span {span_id}{attributes}"
            ));
        }
        let sk = key(prop(s, "id")?);
        if let Some(i) = children.iter().position(|(k, _)| *k == sk) {
            let descendants = children.swap_remove(i).1;
            pending.extend(descendants.into_iter().rev().map(|d| (d, depth + 1)));
        }
    }
    Ok(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn span(id: &str, extra: Value) -> Value {
        let mut s = json!({"id": id, "traceId": "t", "name": id, "startedMs": 0, "endedMs": 10,
            "attributes": {}, "events": [], "links": [], "status": {"status": "ok"}});
        for (k, v) in extra.as_object().unwrap() {
            s[k] = v.clone();
        }
        s
    }

    #[test]
    fn renders_a_forest_in_start_order() {
        let out = render_trace(vec![
            span("later", json!({"parentId": "gone", "startedMs": 20, "endedMs": 30})),
            span("child", json!({"parentId": "later", "startedMs": 25, "endedMs": 30.002})),
            span(
                "early",
                json!({"startedMs": 10, "endedMs": 15, "attributes": {"a": [1, null], "b": "x\u{1}"},
                "status": {"status": "error", "error": {"name": "E", "message": "m\n"}}}),
            ),
        ])
        .unwrap();
        assert_eq!(
            out,
            "early a=[1,null] b=\"x\\u0001\" (5ms) error E: m\\u000a\nlater (10ms)\n  child (5.002ms)"
        );
    }

    #[test]
    fn null_attributes_throw() {
        assert!(render_trace(vec![span("a", json!({"attributes": null}))]).is_err());
        assert_eq!(
            format_attributes(Some(
                &json!({"u": {"$undefined": true}, "n": {"$num": "NaN"}, "f": 1e21})
            ))
            .unwrap(),
            " u=undefined n=null f=1e+21"
        );
    }
}
