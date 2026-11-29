//! The Rust port of `packages/codemode/src/declarations.ts`.
//!
//! `renderDeclarations`, `renderToolSignature` and `renderToolSample` take `CodemodeTool`s (which
//! carry an `execute` callback) and stay in TypeScript; this ports the schema rendering they use.

#![forbid(unsafe_code)]

use crate::js;
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::sync::LazyLock;

const INDENT: &str = "  ";
const MAX_REF_EXPANSIONS: u32 = 32;
const TAG_KEYWORDS: [&str; 11] = [
    "minimum",
    "exclusiveMinimum",
    "maximum",
    "exclusiveMaximum",
    "multipleOf",
    "minLength",
    "maxLength",
    "pattern",
    "format",
    "minItems",
    "maxItems",
];
const LOWER_BOUNDS: [&str; 4] = ["minimum", "exclusiveMinimum", "minLength", "minItems"];
const UPPER_BOUNDS: [&str; 4] = ["maximum", "exclusiveMaximum", "maxLength", "maxItems"];
const MAX_TAG_CHARS: usize = 80;
const LINE_TERMINATORS: [char; 4] = ['\r', '\n', '\u{2028}', '\u{2029}'];

/// What `#/__proto__` resolves to: `Object.prototype`, an object with no own enumerable keys.
static OBJECT_PROTOTYPE: LazyLock<Value> = LazyLock::new(|| Value::Object(Map::new()));

/// Port of `renderToolOutputType` (`packages/codemode/src/declarations.ts:100`).
pub fn render_tool_output_type(schema: Option<serde_json::Value>) -> Result<String, String> {
    match schema {
        Some(schema) if !js::is_undefined(&schema) => schema_to_type(schema, js::undefined()),
        _ => Ok("unknown".into()),
    }
}

/// Port of `schemaToType` (`packages/codemode/src/declarations.ts:139`).
pub fn schema_to_type(
    schema: serde_json::Value,
    options: serde_json::Value,
) -> Result<String, String> {
    // A plain `Value`, not `Option`: `null` throws where `undefined` takes the default.
    if options.is_null() {
        return Err("TypeError: Cannot read properties of null (reading 'maxChars')".into());
    }
    let max_chars = object(&options).and_then(|o| defined(o.get("maxChars")));
    let render = |tags| {
        let mut context = Context {
            root: &schema,
            resolving: HashSet::new(),
            expansions: 0,
            tags,
        };
        to_type(&schema, &mut context)
    };
    let ty = render(true);
    let Some(max) = max_chars.map(to_number) else {
        return Ok(ty);
    };
    let fits = |s: &str| (s.encode_utf16().count() as f64) <= max;
    if fits(&ty) {
        return Ok(ty);
    }
    let untagged = render(false);
    Ok(if fits(&untagged) {
        untagged
    } else {
        "unknown".into()
    })
}

/// Port of `resolveSchemaRef` (`packages/codemode/src/declarations.ts:160`).
pub fn resolve_schema_ref(
    r#ref: String,
    root: serde_json::Value,
) -> Result<Option<serde_json::Value>, String> {
    // `None` would cross as `null`; the original returns `undefined`.
    Ok(Some(
        resolve(&r#ref, &root)
            .cloned()
            .unwrap_or_else(js::undefined),
    ))
}

struct Context<'a> {
    root: &'a Value,
    resolving: HashSet<String>,
    expansions: u32,
    tags: bool,
}

/// A plain JS object: not a marker for `undefined` or a number that JSON cannot hold.
fn object(value: &Value) -> Option<&Map<String, Value>> {
    match value {
        Value::Object(o) if !js::is_undefined(value) && js::as_number(value).is_none() => Some(o),
        _ => None,
    }
}

/// A property read: `None` for a missing key and for `undefined`.
fn defined(value: Option<&Value>) -> Option<&Value> {
    value.filter(|v| !js::is_undefined(v))
}

/// JS `Number(value)` for the values a JSON argument can hold.
fn to_number(value: &Value) -> f64 {
    match value {
        Value::Null => 0.0,
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::String(s) if js_trim(s).is_empty() => 0.0,
        Value::String(s) => js_trim(s).parse().unwrap_or(f64::NAN),
        _ => js::as_number(value).unwrap_or(f64::NAN),
    }
}

/// JS `String.prototype.trim`: Unicode spaces and line terminators, plus U+FEFF but not U+0085.
fn js_trim(s: &str) -> &str {
    s.trim_matches(|c: char| (c.is_whitespace() && c != '\u{85}') || c == '\u{FEFF}')
}

/// `JSON.stringify(value)`, `None` where it returns `undefined`.
fn stringify(value: &Value) -> Option<String> {
    if js::is_undefined(value) {
        return None;
    }
    if let Some(n) = js::as_number(value) {
        return Some(if n.is_finite() {
            js::number_to_string(n)
        } else {
            "null".into()
        });
    }
    Some(match value {
        Value::Array(items) => {
            let items: Vec<_> = items
                .iter()
                .map(|v| stringify(v).unwrap_or_else(|| "null".into()))
                .collect();
            format!("[{}]", items.join(","))
        }
        Value::Object(o) => {
            let entries: Vec<_> = o
                .iter()
                .filter_map(|(k, v)| Some(format!("{}:{}", quote(k), stringify(v)?)))
                .collect();
            format!("{{{}}}", entries.join(","))
        }
        Value::String(s) => quote(s),
        other => other.to_string(),
    })
}

fn quote(s: &str) -> String {
    Value::String(s.into()).to_string()
}

fn utf16_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

fn property_key(name: &str) -> String {
    let mut chars = name.chars();
    let valid = chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == '$')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$');
    if valid { name.into() } else { quote(name) }
}

fn union(types: Vec<String>) -> String {
    let mut unique: Vec<String> = Vec::with_capacity(types.len());
    for ty in types {
        if !unique.contains(&ty) {
            unique.push(ty);
        }
    }
    if unique.iter().any(|t| t == "unknown") {
        return "unknown".into();
    }
    if unique.is_empty() {
        "never".into()
    } else {
        unique.join(" | ")
    }
}

/// Decodes a pointer segment as `decodeURIComponent` does, `None` where it throws `URIError`.
fn decode_uri_component(segment: &str) -> Option<String> {
    let bytes = segment.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn resolve<'a>(r#ref: &str, root: &'a Value) -> Option<&'a Value> {
    if r#ref != "#" && !r#ref.starts_with("#/") {
        return None;
    }
    let mut current = Some(root);
    let segments: Vec<&str> = r#ref
        .get(2..)
        .unwrap_or("")
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    for (index, segment) in segments.iter().enumerate() {
        let key = decode_uri_component(segment)?
            .replace("~1", "/")
            .replace("~0", "~");
        let map = object(current?)?;
        current = match map.get(&key) {
            Some(value) if js::is_undefined(value) => None,
            Some(value) => Some(value),
            // Inherited keys: `__proto__` is `Object.prototype`, whose members are all functions.
            None if key == "__proto__" && index + 1 == segments.len() => Some(&*OBJECT_PROTOTYPE),
            None => return None,
        };
    }
    current.filter(|v| v.is_boolean() || object(v).is_some())
}

fn to_type(schema: &Value, context: &mut Context<'_>) -> String {
    let schema = match schema {
        Value::Bool(true) => return "unknown".into(),
        Value::Bool(false) => return "never".into(),
        _ => match object(schema) {
            Some(o) => o,
            None => return "unknown".into(),
        },
    };
    if let Some(Value::String(r#ref)) = schema.get("$ref") {
        if context.resolving.contains(r#ref) || context.expansions >= MAX_REF_EXPANSIONS {
            return "unknown".into();
        }
        let Some(target) = resolve(r#ref, context.root) else {
            return "unknown".into();
        };
        context.expansions += 1;
        context.resolving.insert(r#ref.clone());
        let ty = to_type(target, context);
        context.resolving.remove(r#ref);
        return ty;
    }

    if let Some(value) = schema.get("const") {
        return stringify(value).unwrap_or_else(|| "unknown".into());
    }
    if let Some(Value::Array(values)) = schema.get("enum") {
        return union(
            values
                .iter()
                .map(|v| stringify(v).unwrap_or_else(|| "unknown".into()))
                .collect(),
        );
    }
    let variants = match (schema.get("anyOf"), schema.get("oneOf")) {
        (Some(Value::Array(v)), _) | (_, Some(Value::Array(v))) => Some(v),
        _ => None,
    };
    if let Some(variants) = variants {
        return union(variants.iter().map(|v| to_type(v, context)).collect());
    }
    if let Some(Value::Array(all)) = schema.get("allOf") {
        let parts: Vec<String> = all
            .iter()
            .map(|part| to_type(part, context))
            .filter(|part| part != "unknown")
            .collect();
        if parts.is_empty() {
            return "unknown".into();
        }
        let parts: Vec<String> = parts
            .into_iter()
            .map(|p| {
                if p.contains(" | ") {
                    format!("({p})")
                } else {
                    p
                }
            })
            .collect();
        return parts.join(" & ");
    }

    match defined(schema.get("type")) {
        Some(Value::Array(types)) => {
            let types = types
                .iter()
                .map(|entry| {
                    let mut copy = schema.clone();
                    copy.insert("type".into(), entry.clone());
                    to_type(&Value::Object(copy), context)
                })
                .collect();
            union(types)
        }
        Some(Value::String(ty)) => match ty.as_str() {
            "string" => "string".into(),
            "number" | "integer" => "number".into(),
            "boolean" => "boolean".into(),
            "null" => "null".into(),
            "array" => array_type(schema, context),
            "object" => object_type(schema, context),
            _ => "unknown".into(),
        },
        Some(_) => "unknown".into(),
        None => {
            let has = |k: &str| schema.contains_key(k);
            if has("properties") || has("additionalProperties") || has("required") {
                object_type(schema, context)
            } else if has("items") || has("prefixItems") {
                array_type(schema, context)
            } else {
                "unknown".into()
            }
        }
    }
}

fn array_type(schema: &Map<String, Value>, context: &mut Context<'_>) -> String {
    let items = defined(schema.get("items"));
    if let Some(items) = items.filter(|v| !v.is_array()) {
        return format!("Array<{}>", to_type(items, context));
    }
    let tuple = match (schema.get("prefixItems"), items) {
        (Some(Value::Array(t)), _) | (_, Some(Value::Array(t))) => t.as_slice(),
        _ => &[],
    };
    if tuple.is_empty() {
        return "unknown[]".into();
    }
    let types: Vec<String> = tuple.iter().map(|item| to_type(item, context)).collect();
    format!("[{}]", types.join(", "))
}

fn description_of(property: &Value) -> &str {
    match object(property).and_then(|o| o.get("description")) {
        Some(Value::String(s)) => js_trim(s),
        _ => "",
    }
}

/// A constraint keyword of one branch, after the draft-04 boolean `exclusiveMinimum`/`exclusiveMaximum` rewrite.
fn keyword<'a>(schema: &'a Map<String, Value>, keyword: &str) -> Option<&'a Value> {
    let exclusive = |k: &str| schema.get(k) == Some(&Value::Bool(true));
    let get = |k: &str| defined(schema.get(k));
    match keyword {
        "minimum" if exclusive("exclusiveMinimum") => None,
        "exclusiveMinimum" if exclusive("exclusiveMinimum") => get("minimum"),
        "maximum" if exclusive("exclusiveMaximum") => None,
        "exclusiveMaximum" if exclusive("exclusiveMaximum") => get("maximum"),
        _ => get(keyword),
    }
}

fn constraint_tags(schema: &Value) -> String {
    let Some(property) = object(schema) else {
        return String::new();
    };
    let variants = match property.get("anyOf") {
        Some(Value::Array(v)) => Some(v),
        _ => match property.get("oneOf") {
            Some(Value::Array(v)) => Some(v),
            _ => None,
        },
    };
    let non_null: Vec<&Value> = variants
        .into_iter()
        .flatten()
        .filter(|v| object(v).and_then(|o| o.get("type")) != Some(&Value::String("null".into())))
        .collect();
    let mut schemas = vec![property];
    if let [branch] = non_null.as_slice()
        && let Some(branch) = object(branch)
    {
        schemas.push(branch);
    }

    let mut tags: Vec<String> = Vec::new();
    let is_integer = |ty: Option<&Value>| match ty {
        Some(Value::String(s)) => s == "integer",
        Some(Value::Array(a)) => a.iter().any(|t| t == "integer"),
        _ => false,
    };
    if schemas.iter().any(|s| is_integer(defined(s.get("type")))) {
        tags.push("@integer".into());
    }
    for kw in TAG_KEYWORDS {
        let values: Vec<Option<&Value>> = schemas.iter().map(|s| keyword(s, kw)).collect();
        let lower = LOWER_BOUNDS.contains(&kw);
        if lower || UPPER_BOUNDS.contains(&kw) {
            let numbers: Vec<f64> = values
                .iter()
                .flatten()
                .filter_map(|v| js::as_number(v))
                .collect();
            if numbers.is_empty() {
                continue;
            }
            // Math.max/min: NaN wins.
            let bound = if numbers.iter().any(|n| n.is_nan()) {
                f64::NAN
            } else if lower {
                numbers.iter().copied().fold(f64::NEG_INFINITY, f64::max)
            } else {
                numbers.iter().copied().fold(f64::INFINITY, f64::min)
            };
            tags.push(format!("@{kw} {}", js::number_to_string(bound)));
            continue;
        }
        // `new Set(values)`: a number and a string never collide, and equal numbers print alike.
        let mut seen: Vec<(bool, String)> = Vec::new();
        for value in values.into_iter().flatten() {
            let text = match (value, js::as_number(value)) {
                (Value::String(s), _) => (true, s.clone()),
                (_, Some(n)) => (false, js::number_to_string(n)),
                _ => continue,
            };
            if !seen.contains(&text) {
                tags.push(format!("@{kw} {}", text.1));
                seen.push(text);
            }
        }
    }
    if schemas
        .iter()
        .any(|s| s.get("uniqueItems") == Some(&Value::Bool(true)))
    {
        tags.push("@uniqueItems".into());
    }
    if let Some(default) = defined(property.get("default")).filter(|v| !v.is_null()) {
        let text = stringify(default).unwrap_or_else(|| "undefined".into());
        tags.push(format!("@default {text}"));
    }
    if property.get("deprecated") == Some(&Value::Bool(true)) {
        tags.push("@deprecated".into());
    }
    let tags: Vec<String> = tags
        .into_iter()
        .filter(|tag| tag.encode_utf16().count() <= MAX_TAG_CHARS)
        .map(|tag| {
            let mut out = String::with_capacity(tag.len());
            for c in tag.chars() {
                if LINE_TERMINATORS.contains(&c) {
                    out.push_str(&format!("\\u{:04x}", u32::from(c)));
                } else {
                    out.push(c);
                }
            }
            out
        })
        .collect();
    tags.join(" ")
}

fn object_type(schema: &Map<String, Value>, context: &mut Context<'_>) -> String {
    static EMPTY: LazyLock<Map<String, Value>> = LazyLock::new(Map::new);
    let properties = schema.get("properties").and_then(object).unwrap_or(&EMPTY);
    let required: Vec<&Value> = match schema.get("required") {
        Some(Value::Array(r)) => r.iter().collect(),
        _ => Vec::new(),
    };
    let mut names: Vec<&String> = properties.keys().collect();
    names.sort_by(|a, b| utf16_cmp(a, b));
    let mut members: Vec<String> = names
        .iter()
        .map(|name| {
            let optional = if required.iter().any(|r| r.as_str() == Some(name.as_str())) {
                ""
            } else {
                "?"
            };
            format!(
                "{}{optional}: {};",
                property_key(name),
                to_type(&properties[name.as_str()], context)
            )
        })
        .collect();
    match defined(schema.get("additionalProperties")) {
        Some(Value::Bool(false)) => {}
        Some(additional) => {
            let ty = if additional == &Value::Bool(true) {
                "unknown".into()
            } else {
                to_type(additional, context)
            };
            members.push(format!("[key: string]: {ty};"));
        }
        None if names.is_empty() => members.push("[key: string]: unknown;".into()),
        None => {}
    }
    if members.is_empty() {
        return "{}".into();
    }
    let comments: Vec<Vec<String>> = names
        .iter()
        .map(|name| {
            let property = &properties[name.as_str()];
            let mut lines: Vec<String> = description_of(property)
                .split(LINE_TERMINATORS)
                .map(js_trim)
                .filter(|line| !line.is_empty())
                .map(String::from)
                .collect();
            let tags = if context.tags {
                constraint_tags(property)
            } else {
                String::new()
            };
            if !tags.is_empty() {
                lines.push(tags);
            }
            lines
        })
        .collect();
    if comments.iter().all(Vec::is_empty) {
        return format!("{{ {} }}", members.join(" "));
    }

    let mut lines = vec!["{".to_string()];
    for (comment, member) in comments.iter().zip(&members) {
        for line in comment {
            lines.push(format!("{INDENT}// {line}"));
        }
        lines.push(format!(
            "{INDENT}{}",
            member.replace('\n', &format!("\n{INDENT}"))
        ));
    }
    for member in &members[names.len()..] {
        lines.push(format!("{INDENT}{member}"));
    }
    lines.push("}".into());
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ty(schema: Value) -> String {
        schema_to_type(schema, js::undefined()).unwrap()
    }

    #[test]
    fn renders_types() {
        assert_eq!(ty(json!({"type": ["string", "null"]})), "string | null");
        assert_eq!(ty(json!({"enum": ["a", 1, null]})), "\"a\" | 1 | null");
        assert_eq!(ty(json!({"const": 1e21})), "1e+21");
        assert_eq!(
            ty(json!({"properties": {"b": {}, "a": {"type": "string"}}, "required": ["a"]})),
            "{ a: string; b?: unknown; }"
        );
        assert_eq!(
            ty(
                json!({"properties": {"n": {"type": "integer", "minimum": 0, "exclusiveMinimum": true}}})
            ),
            "{\n  // @integer @exclusiveMinimum 0\n  n?: number;\n}"
        );
        assert_eq!(
            ty(json!({"$defs": {"n": {"$ref": "#/$defs/n"}}, "$ref": "#/$defs/n"})),
            "unknown"
        );
        assert!(schema_to_type(json!(true), Value::Null).is_err());
    }

    #[test]
    fn resolves_refs() {
        let root = json!({"a b": {"x/y": true}});
        assert_eq!(resolve("#/a%20b/x~1y", &root), Some(&Value::Bool(true)));
        assert_eq!(resolve("#/%E0%A4%A", &root), None);
        assert_eq!(resolve("#/__proto__", &json!({})), Some(&json!({})));
        assert_eq!(resolve("#/toString", &json!({})), None);
        assert_eq!(js_trim("\u{feff} a\u{85}"), "a\u{85}");
    }
}
