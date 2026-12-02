//! The Rust port of `packages/mcp/src/protocol/` (`content.ts`, `jsonrpc.ts`; `types.ts` is
//! types only). The error classes and `toError` (`instanceof`) stay in TS.

#![forbid(unsafe_code)]

use serde_json::{Map, Value, json};

use crate::js;

/// JS `typeof v === "string"`: a plain string, or a `$utf16` marker (lone surrogates).
fn is_string(v: &Value) -> bool {
    v.is_string() || (v.is_object() && js::string_units(v).is_some())
}

/// JS `typeof v === "number"`: a plain number, or a `$num` marker (NaN, the infinities, -0).
fn is_number(v: &Value) -> bool {
    js::as_number(v).is_some()
}

/// A JS object that is not one of the wire's markers for undefined, numbers and strings.
fn as_object(v: &Value) -> Option<&Map<String, Value>> {
    let map = v.as_object()?;
    (!js::is_undefined(v) && !is_number(v) && !is_string(v)).then_some(map)
}

/// JS `String(v)`, as template literals print values.
fn js_string(v: &Value) -> String {
    match v {
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::String(s) => s.clone(),
        Value::Array(items) => items
            .iter()
            .map(|x| {
                if x.is_null() || js::is_undefined(x) {
                    String::new()
                } else {
                    js_string(x)
                }
            })
            .collect::<Vec<_>>()
            .join(","),
        _ if js::is_undefined(v) => "undefined".into(),
        _ if is_number(v) => js::number_to_string(js::as_number(v).unwrap_or(f64::NAN)),
        // shortcut: a lone surrogate prints as U+FFFD; upgrade if MCP text can carry one.
        _ if is_string(v) => String::from_utf16_lossy(&js::string_units(v).unwrap_or_default()),
        _ => "[object Object]".into(),
    }
}

/// `JSON.stringify(v, null, 2)`, or None where it returns undefined.
fn stringify(v: &Value, indent: &str, out: &mut String) -> Option<()> {
    if js::is_undefined(v) {
        return None;
    }
    if let Some(n) = js::as_number(v) {
        out.push_str(&if n.is_finite() {
            js::number_to_string(n)
        } else {
            "null".into()
        });
        return Some(());
    }
    if is_string(v) {
        let units = js::string_units(v).unwrap_or_default();
        out.push_str(&quote(&units));
        return Some(());
    }
    let inner = format!("{indent}  ");
    match v {
        Value::Array(items) if !items.is_empty() => {
            out.push('[');
            for (i, x) in items.iter().enumerate() {
                out.push_str(if i == 0 { "\n" } else { ",\n" });
                out.push_str(&inner);
                if stringify(x, &inner, out).is_none() {
                    out.push_str("null");
                }
            }
            out.push('\n');
            out.push_str(indent);
            out.push(']');
        }
        Value::Object(map) => {
            let mut first = true;
            for (k, x) in map {
                if js::is_undefined(x) {
                    continue;
                }
                out.push_str(if first { "{\n" } else { ",\n" });
                first = false;
                out.push_str(&inner);
                out.push_str(&quote(&k.encode_utf16().collect::<Vec<_>>()));
                out.push_str(": ");
                stringify(x, &inner, out);
            }
            if first {
                out.push_str("{}");
            } else {
                out.push('\n');
                out.push_str(indent);
                out.push('}');
            }
        }
        other => out.push_str(&other.to_string()),
    }
    Some(())
}

/// A JSON string literal as `JSON.stringify` writes it (lone surrogates as `\udXXX`).
fn quote(units: &[u16]) -> String {
    let mut out = String::with_capacity(units.len() + 2);
    out.push('"');
    for c in char::decode_utf16(units.iter().copied()) {
        match c {
            Ok('"') => out.push_str("\\\""),
            Ok('\\') => out.push_str("\\\\"),
            Ok('\u{8}') => out.push_str("\\b"),
            Ok('\u{c}') => out.push_str("\\f"),
            Ok('\n') => out.push_str("\\n"),
            Ok('\r') => out.push_str("\\r"),
            Ok('\t') => out.push_str("\\t"),
            Ok(c) if c < ' ' => out.push_str(&format!("\\u{:04x}", c as u32)),
            Ok(c) => out.push(c),
            Err(e) => out.push_str(&format!("\\u{:04x}", e.unpaired_surrogate())),
        }
    }
    out.push('"');
    out
}

fn text(t: impl Into<Value>) -> Value {
    json!({ "type": "text", "text": t.into() })
}

fn field(map: &Map<String, Value>, key: &str) -> Value {
    map.get(key).cloned().unwrap_or_else(js::undefined)
}

/// `value.prop` where `value` is null or undefined throws.
fn read_error(v: &Value, prop: &str) -> Option<String> {
    let kind = if v.is_null() {
        "null"
    } else if js::is_undefined(v) {
        "undefined"
    } else {
        return None;
    };
    Some(format!(
        "TypeError: Cannot read properties of {kind} (reading '{prop}')"
    ))
}

fn block_to_llm_content(block: &Value) -> Result<Value, String> {
    if let Some(e) = read_error(block, "type") {
        return Err(e);
    }
    let empty = Map::new();
    let b = as_object(block).unwrap_or(&empty);
    let get = |k: &str| field(b, k);
    Ok(match b.get("type").and_then(Value::as_str) {
        Some("text") => text(get("text")),
        Some("image") => {
            json!({ "type": "image", "data": get("data"), "mimeType": get("mimeType") })
        }
        Some("audio") => text(format!("[audio {} omitted]", js_string(&get("mimeType")))),
        Some("resource_link") => text(format!(
            "{}: {}",
            js_string(&get("name")),
            js_string(&get("uri"))
        )),
        Some("resource") => {
            let resource = get("resource");
            let Some(r) = as_object(&resource).or(resource.as_array().map(|_| &empty)) else {
                return Err(format!(
                    "TypeError: Cannot use 'in' operator to search for 'text' in {}",
                    js_string(&resource)
                ));
            };
            if r.contains_key("text") {
                return Ok(text(field(r, "text")));
            }
            let mime = field(r, "mimeType");
            let is_image = if mime.is_null() || js::is_undefined(&mime) {
                false
            } else if is_string(&mime) {
                js::string_units(&mime)
                    .unwrap_or_default()
                    .starts_with(&"image/".encode_utf16().collect::<Vec<_>>())
            } else {
                return Err("TypeError: resource.mimeType?.startsWith is not a function".into());
            };
            if is_image {
                return Ok(json!({ "type": "image", "data": field(r, "blob"), "mimeType": mime }));
            }
            let mime = if mime.is_null() || js::is_undefined(&mime) {
                "unknown type".into()
            } else {
                js_string(&mime)
            };
            text(format!(
                "[binary resource {} ({mime}) omitted]",
                js_string(&field(r, "uri"))
            ))
        }
        _ => text(format!(
            "[unsupported MCP content {}]",
            js_string(&get("type"))
        )),
    })
}

/// Port of `toLlmContent` (`packages/mcp/src/protocol/content.ts:112`).
pub fn to_llm_content(result: Value) -> Result<Vec<Value>, String> {
    if let Some(e) = read_error(&result, "content") {
        return Err(e);
    }
    let empty = Map::new();
    let r = as_object(&result).unwrap_or(&empty);
    let content = field(r, "content");
    let mut out = match &content {
        Value::Array(blocks) => blocks
            .iter()
            .map(block_to_llm_content)
            .collect::<Result<Vec<_>, _>>()?,
        Value::Null => Vec::new(),
        c if js::is_undefined(c) => Vec::new(),
        _ => return Err("TypeError: (result.content ?? []).map is not a function".into()),
    };
    let structured = field(r, "structuredContent");
    if out.is_empty() && !js::is_undefined(&structured) {
        let mut s = String::new();
        stringify(&structured, "", &mut s);
        out.push(text(s));
    }
    Ok(out)
}

/// Port of `normalizeOwnRequestId` (`packages/mcp/src/protocol/jsonrpc.ts:7`).
pub fn normalize_own_request_id(id: Value) -> Result<Value, String> {
    // `/^(0|[1-9]\d*)$/` without `u`: ASCII digits, `$` only at the very end.
    if let Value::String(s) = &id {
        let b = s.as_bytes();
        if s == "0" || (!b.is_empty() && b[0] != b'0' && b.iter().all(u8::is_ascii_digit)) {
            return Ok(js::number(s.parse::<f64>().unwrap_or(f64::INFINITY)));
        }
    }
    Ok(id)
}

/// Port of `isObject` (`packages/mcp/src/protocol/jsonrpc.ts:89`).
pub fn is_object(value: Value) -> Result<bool, String> {
    Ok(as_object(&value).is_some())
}

/// Port of `isJsonRpcId` (`packages/mcp/src/protocol/jsonrpc.ts:97`).
pub fn is_json_rpc_id(value: Value) -> Result<bool, String> {
    Ok(is_id(&value))
}

fn is_id(v: &Value) -> bool {
    is_string(v) || js::as_number(v).is_some_and(f64::is_finite)
}

/// `isObject(message) && message.jsonrpc === "2.0"`.
fn envelope(message: &Value) -> Option<&Map<String, Value>> {
    as_object(message).filter(|m| m.get("jsonrpc").and_then(Value::as_str) == Some("2.0"))
}

fn has_method(m: &Map<String, Value>) -> bool {
    m.get("method").is_some_and(is_string)
}

fn has_id(m: &Map<String, Value>) -> bool {
    m.get("id").is_some_and(is_id)
}

/// Port of `isJsonRpcRequest` (`packages/mcp/src/protocol/jsonrpc.ts:101`).
pub fn is_json_rpc_request(message: Value) -> Result<bool, String> {
    Ok(envelope(&message).is_some_and(|m| has_id(m) && has_method(m)))
}

/// Port of `isJsonRpcNotification` (`packages/mcp/src/protocol/jsonrpc.ts:107`).
pub fn is_json_rpc_notification(message: Value) -> Result<bool, String> {
    Ok(envelope(&message).is_some_and(|m| !m.contains_key("id") && has_method(m)))
}

/// Port of `isJsonRpcResponse` (`packages/mcp/src/protocol/jsonrpc.ts:111`).
pub fn is_json_rpc_response(message: Value) -> Result<bool, String> {
    Ok(envelope(&message).filter(|m| has_id(m)).is_some_and(|m| {
        if m.contains_key("result") {
            return !m.contains_key("error");
        }
        m.get("error").and_then(as_object).is_some_and(|e| {
            e.get("code").is_some_and(is_number) && e.get("message").is_some_and(is_string)
        })
    }))
}

/// Port of `parseJsonRpcMessage` (`packages/mcp/src/protocol/jsonrpc.ts:118`).
pub fn parse_json_rpc_message(value: Value) -> Result<Value, String> {
    let ok = envelope(&value)
        .is_some_and(|m| (has_id(m) && has_method(m)) || (!m.contains_key("id") && has_method(m)))
        || is_json_rpc_response(value.clone())?;
    // shortcut: the original throws `McpError` with `code: -32600`; across the bridge it is a plain Error.
    if ok {
        Ok(value)
    } else {
        Err("Invalid JSON-RPC message".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jsonrpc() {
        let req = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" });
        assert!(is_json_rpc_request(req.clone()).unwrap());
        assert!(!is_json_rpc_notification(req.clone()).unwrap());
        assert!(parse_json_rpc_message(req).is_ok());
        assert!(
            is_json_rpc_notification(
                json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })
            )
            .unwrap()
        );
        let err =
            json!({ "jsonrpc": "2.0", "id": "1", "error": { "code": -32601, "message": "x" } });
        assert!(is_json_rpc_response(err).unwrap());
        assert!(
            !is_json_rpc_response(json!({ "jsonrpc": "2.0", "id": 1, "result": 1, "error": {} }))
                .unwrap()
        );
        assert!(parse_json_rpc_message(json!({ "jsonrpc": "1.0" })).is_err());
        assert!(!is_object(js::undefined()).unwrap());
        assert!(!is_json_rpc_id(json!({ "$num": "NaN" })).unwrap());
        assert_eq!(normalize_own_request_id(json!("42")).unwrap(), json!(42));
        assert_eq!(normalize_own_request_id(json!("01")).unwrap(), json!("01"));
    }

    #[test]
    fn content() {
        let out = to_llm_content(json!({ "content": [
            { "type": "audio", "data": "x", "mimeType": "audio/wav" },
            { "type": "resource_link", "uri": "file:///a", "name": "a" },
            { "type": "resource", "resource": { "uri": "u", "blob": "b" } },
            { "type": 5 },
        ] }))
        .unwrap();
        assert_eq!(out[0]["text"], "[audio audio/wav omitted]");
        assert_eq!(out[1]["text"], "a: file:///a");
        assert_eq!(out[2]["text"], "[binary resource u (unknown type) omitted]");
        assert_eq!(out[3]["text"], "[unsupported MCP content 5]");
        let s = to_llm_content(
            json!({ "content": [], "structuredContent": { "a": [1, {}], "b": 1e21 } }),
        )
        .unwrap();
        assert_eq!(
            s[0]["text"],
            "{\n  \"a\": [\n    1,\n    {}\n  ],\n  \"b\": 1e+21\n}"
        );
        assert!(to_llm_content(json!({ "content": "x" })).is_err());
    }
}
