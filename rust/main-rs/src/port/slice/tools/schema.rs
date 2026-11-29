//! Tool argument coercion and validation, as `validateToolArguments` (`packages/ai/src/utils/validation.ts`)
//! runs pi-schema's `compile(schema, {coerce: true}).parse(args)` (`packages/schema/src/coerce.ts`,
//! `explain.ts`), for the keywords the built-in tool schemas use: `type`, `properties`,
//! `required` and `items`.

use crate::js;
use serde_json::{Map, Value};

/// The coerced arguments, or the formatted error lines (`  - path: message`).
pub fn parse(schema: &Value, args: &Value) -> Result<Value, String> {
    let value = drop_optional_nulls(args, schema);
    let value = convert(schema, &value);
    let value = coerce_types(&value, schema);
    if check(schema, &value) {
        return Ok(value);
    }
    let mut errors = Vec::new();
    walk(schema, &value, "", &mut errors);
    if errors.is_empty() {
        errors.push((String::new(), "invalid".to_string()));
    }
    Err(errors
        .iter()
        .map(|(path, message)| format!("  - {}: {message}", format_path(path)))
        .collect::<Vec<_>>()
        .join("\n"))
}

fn format_path(pointer: &str) -> String {
    if pointer.is_empty() {
        return "root".into();
    }
    pointer[1..]
        .split('/')
        .map(|s| s.replace("~1", "/").replace("~0", "~"))
        .collect::<Vec<_>>()
        .join(".")
}

fn pointer(path: &str, key: &str) -> String {
    format!("{path}/{}", key.replace('~', "~0").replace('/', "~1"))
}

fn schema_type(schema: &Value) -> Option<&str> {
    schema.get("type").and_then(Value::as_str)
}

fn properties(schema: &Value) -> Option<&Map<String, Value>> {
    schema.get("properties").and_then(Value::as_object)
}

fn required(schema: &Value) -> Vec<&str> {
    schema
        .get("required")
        .and_then(Value::as_array)
        .map(|r| r.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default()
}

fn type_check(ty: &str, v: &Value) -> bool {
    match ty {
        "string" => v.is_string(),
        "number" => v.is_number(),
        "integer" => v.as_f64().is_some_and(|n| n.fract() == 0.0),
        "boolean" => v.is_boolean(),
        "null" => v.is_null(),
        "array" => v.is_array(),
        "object" => v.is_object(),
        _ => false,
    }
}

fn check(schema: &Value, v: &Value) -> bool {
    if let Some(ty) = schema_type(schema)
        && !type_check(ty, v)
    {
        return false;
    }
    if let Value::Object(o) = v {
        if !required(schema).iter().all(|k| o.contains_key(*k)) {
            return false;
        }
        if let Some(props) = properties(schema)
            && !props
                .iter()
                .all(|(k, s)| o.get(k).is_none_or(|item| check(s, item)))
        {
            return false;
        }
    }
    if let (Value::Array(items), Some(item_schema)) = (v, schema.get("items")) {
        return items.iter().all(|item| check(item_schema, item));
    }
    true
}

/// `Explainer.walk`.
fn walk(schema: &Value, v: &Value, path: &str, out: &mut Vec<(String, String)>) {
    if check(schema, v) {
        return;
    }
    if let Some(ty) = schema_type(schema)
        && !type_check(ty, v)
    {
        out.push((path.into(), format!("expected {ty}, got {}", type_name(v))));
        return;
    }
    if let Value::Object(o) = v {
        for k in required(schema) {
            if !o.contains_key(k) {
                out.push((pointer(path, k), "missing".into()));
            }
        }
        if let Some(props) = properties(schema) {
            for (k, s) in props {
                if let Some(item) = o.get(k) {
                    walk(s, item, &pointer(path, k), out);
                }
            }
        }
    }
    if let (Value::Array(items), Some(item_schema)) = (v, schema.get("items")) {
        for (i, item) in items.iter().enumerate() {
            walk(item_schema, item, &format!("{path}/{i}"), out);
        }
    }
}

fn type_name(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Array(_) => "array",
        Value::Number(n) if n.as_f64().is_some_and(|n| n.fract() == 0.0) => "integer",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Bool(_) => "boolean",
        Value::Object(_) => "object",
    }
}

/// Pass 1: an optional property set to `null` that its schema rejects is dropped.
fn drop_optional_nulls(value: &Value, schema: &Value) -> Value {
    match value {
        Value::Array(items) => match schema.get("items") {
            Some(item_schema) => Value::Array(
                items
                    .iter()
                    .map(|item| drop_optional_nulls(item, item_schema))
                    .collect(),
            ),
            None => value.clone(),
        },
        Value::Object(o) => {
            let Some(props) = properties(schema) else {
                return value.clone();
            };
            let required = required(schema);
            let mut out = o.clone();
            for (key, property) in props {
                let Some(item) = o.get(key) else { continue };
                if item.is_null()
                    && !required.contains(&key.as_str())
                    && !check(property, &Value::Null)
                {
                    out.shift_remove(key);
                    continue;
                }
                out.insert(key.clone(), drop_optional_nulls(item, property));
            }
            Value::Object(out)
        }
        _ => value.clone(),
    }
}

/// Pass 2: TypeBox's `Value.Convert`.
fn convert(schema: &Value, value: &Value) -> Value {
    match schema_type(schema) {
        Some("string") => try_string(value)
            .map(Value::String)
            .unwrap_or_else(|| value.clone()),
        Some("number") => try_number(value)
            .map(js::number)
            .unwrap_or_else(|| value.clone()),
        Some("boolean") => try_boolean(value)
            .map(Value::Bool)
            .unwrap_or_else(|| value.clone()),
        Some("array") => {
            let item_schema = schema.get("items");
            match (value, item_schema) {
                (Value::Array(items), Some(s)) => {
                    Value::Array(items.iter().map(|i| convert(s, i)).collect())
                }
                (Value::Array(_), None) => value.clone(),
                (_, Some(s)) => Value::Array(vec![convert(s, value)]),
                (_, None) => Value::Array(vec![value.clone()]),
            }
        }
        Some("object") => match (value, properties(schema)) {
            (Value::Object(o), Some(props)) => {
                let mut out = o.clone();
                for (key, item) in o {
                    if let Some(s) = props.get(key) {
                        out.insert(key.clone(), convert(s, item));
                    }
                }
                Value::Object(out)
            }
            _ => value.clone(),
        },
        _ => value.clone(),
    }
}

fn try_string(value: &Value) -> Option<String> {
    match value {
        Value::Bool(b) => Some(b.to_string()),
        Value::Number(n) => Some(js::number_to_string(n.as_f64()?)),
        Value::Null => Some("null".into()),
        Value::String(s) => Some(s.clone()),
        _ => None,
    }
}

const MAX_SAFE: f64 = 9_007_199_254_740_991.0;

fn try_number(value: &Value) -> Option<f64> {
    match value {
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        Value::Number(n) => n.as_f64(),
        Value::Null => Some(0.0),
        Value::String(s) => {
            let coerced = js_to_number(s);
            if coerced.is_finite() {
                return Some(coerced);
            }
            let lower = s.to_lowercase();
            if lower == "false" {
                return Some(0.0);
            }
            if lower == "true" {
                return Some(1.0);
            }
            big_int_of_string(s).filter(|b| b.abs() <= MAX_SAFE)
        }
        _ => None,
    }
}

/// TypeBox's TryBigInt of a string: `12n`, `12.5` (truncated) or `12`, as a number.
fn big_int_of_string(s: &str) -> Option<f64> {
    let digits = |t: &str| {
        let t = t.strip_prefix('-').unwrap_or(t);
        !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit()) && (t == "0" || !t.starts_with('0'))
    };
    let int = if let Some(t) = s.strip_suffix('n') {
        t
    } else if let Some((int, frac)) = s.split_once('.') {
        if frac.is_empty() || !frac.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        int
    } else {
        s
    };
    if !digits(int) {
        return None;
    }
    int.parse::<f64>().ok()
}

fn try_boolean(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(b) => Some(*b),
        Value::Number(n) => match n.as_f64()? {
            0.0 => Some(false),
            1.0 => Some(true),
            _ => None,
        },
        Value::Null => Some(false),
        Value::String(s) => {
            let lower = s.to_lowercase();
            if lower == "false" || s == "0" {
                Some(false)
            } else if lower == "true" || s == "1" {
                Some(true)
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Pass 3: primitive coercion by type.
fn coerce_types(value: &Value, schema: &Value) -> Value {
    let Some(ty) = schema_type(schema) else {
        return value.clone();
    };
    let next = coerce_primitive(value, ty);
    match (&next, ty) {
        (Value::Object(o), "object") => {
            let mut out = o.clone();
            if let Some(props) = properties(schema) {
                for (key, property) in props {
                    if let Some(item) = o.get(key) {
                        out.insert(key.clone(), coerce_types(item, property));
                    }
                }
            }
            Value::Object(out)
        }
        (Value::Array(items), "array") => match schema.get("items") {
            Some(s) => Value::Array(items.iter().map(|i| coerce_types(i, s)).collect()),
            None => next,
        },
        _ => next,
    }
}

fn coerce_primitive(value: &Value, ty: &str) -> Value {
    match (ty, value) {
        ("number", Value::Null) => js::number(0.0),
        ("number", Value::String(s)) if !js_trim(s).is_empty() => {
            let parsed = js_to_number(s);
            if parsed.is_finite() {
                js::number(parsed)
            } else {
                value.clone()
            }
        }
        ("number", Value::Bool(b)) => js::number(if *b { 1.0 } else { 0.0 }),
        ("boolean", Value::Null) => Value::Bool(false),
        ("boolean", Value::String(s)) if s == "true" => Value::Bool(true),
        ("boolean", Value::String(s)) if s == "false" => Value::Bool(false),
        ("boolean", Value::Number(n)) if n.as_f64() == Some(1.0) => Value::Bool(true),
        ("boolean", Value::Number(n)) if n.as_f64() == Some(0.0) => Value::Bool(false),
        ("string", Value::Null) => Value::String(String::new()),
        ("string", Value::Number(n)) => {
            Value::String(js::number_to_string(n.as_f64().unwrap_or(0.0)))
        }
        ("string", Value::Bool(b)) => Value::String(b.to_string()),
        _ => value.clone(),
    }
}

/// JS `String.prototype.trim` whitespace: WhiteSpace and LineTerminator.
pub fn is_js_whitespace(c: char) -> bool {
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

pub fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_whitespace)
}

/// JS `Number(string)`.
pub fn js_to_number(s: &str) -> f64 {
    let t = js_trim(s);
    if t.is_empty() {
        return 0.0;
    }
    for (prefix, radix) in [
        ("0x", 16),
        ("0X", 16),
        ("0o", 8),
        ("0O", 8),
        ("0b", 2),
        ("0B", 2),
    ] {
        if let Some(digits) = t.strip_prefix(prefix) {
            if digits.is_empty() || !digits.chars().all(|c| c.is_digit(radix)) {
                return f64::NAN;
            }
            return digits.chars().fold(0.0, |acc, c| {
                acc * f64::from(radix) + f64::from(c.to_digit(radix).unwrap_or(0))
            });
        }
    }
    let unsigned = t.strip_prefix(['+', '-']).unwrap_or(t);
    if unsigned == "Infinity" {
        return if t.starts_with('-') {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        };
    }
    // StrDecimalLiteral: digits, one dot, an exponent; Rust's parser also takes "inf" and "nan".
    let valid = !unsigned.is_empty()
        && unsigned
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '.' | 'e' | 'E' | '+' | '-'))
        && unsigned.starts_with(|c: char| c.is_ascii_digit() || c == '.');
    if !valid {
        return f64::NAN;
    }
    t.parse::<f64>().unwrap_or(f64::NAN)
}

/// `JSON.stringify(value, null, 2)`.
pub fn stringify_pretty(value: &Value) -> String {
    let mut out = String::new();
    write_pretty(value, 0, &mut out);
    out
}

fn write_pretty(value: &Value, indent: usize, out: &mut String) {
    match value {
        Value::Number(n) => out.push_str(&js::number_to_string(n.as_f64().unwrap_or(0.0))),
        Value::Array(items) if items.is_empty() => out.push_str("[]"),
        Value::Object(o) if o.is_empty() => out.push_str("{}"),
        Value::Array(items) => {
            out.push_str("[\n");
            for (i, item) in items.iter().enumerate() {
                out.push_str(&" ".repeat(indent + 2));
                write_pretty(item, indent + 2, out);
                out.push_str(if i + 1 < items.len() { ",\n" } else { "\n" });
            }
            out.push_str(&" ".repeat(indent));
            out.push(']');
        }
        Value::Object(o) => {
            out.push_str("{\n");
            for (i, (k, item)) in o.iter().enumerate() {
                out.push_str(&" ".repeat(indent + 2));
                out.push_str(&serde_json::to_string(k).unwrap_or_default());
                out.push_str(": ");
                write_pretty(item, indent + 2, out);
                out.push_str(if i + 1 < o.len() { ",\n" } else { "\n" });
            }
            out.push_str(&" ".repeat(indent));
            out.push('}');
        }
        other => out.push_str(&serde_json::to_string(other).unwrap_or_default()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn coerces_and_explains() {
        let schema = json!({"type":"object","required":["path"],"properties":{"path":{"type":"string"},"offset":{"type":"number"}}});
        assert_eq!(
            parse(&schema, &json!({"nopath": 1})),
            Err("  - path: missing".into())
        );
        assert_eq!(
            parse(&schema, &json!({"path": 3, "offset": "5"})),
            Ok(json!({"path": "3", "offset": 5}))
        );
        assert_eq!(
            parse(&schema, &json!({"path": "a", "offset": null})),
            Ok(json!({"path": "a"}))
        );
        assert_eq!(
            parse(&schema, &json!({"path": "a", "offset": "x"})),
            Err("  - offset: expected number, got string".into())
        );
        assert_eq!(js_to_number(" 0x1f "), 31.0);
        assert!(js_to_number("inf").is_nan());
        assert_eq!(
            stringify_pretty(&json!({"a": [1.0, {}], "b": "x"})),
            "{\n  \"a\": [\n    1,\n    {}\n  ],\n  \"b\": \"x\"\n}"
        );
    }
}
