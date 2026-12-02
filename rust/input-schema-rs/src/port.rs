//! The Rust port of `packages/mcp/src/input-schema.ts`.

#![forbid(unsafe_code)]

use serde_json::{Map, Value, json};

use crate::js;

/// JS `{ ...value }`: own enumerable keys; a string spreads its UTF-16 code units by index.
fn spread(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(map) => map,
        Value::Array(items) => items
            .into_iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v))
            .collect(),
        Value::String(s) => s
            .encode_utf16()
            .enumerate()
            .map(|(i, u)| (i.to_string(), js::utf16_string(&[u])))
            .collect(),
        _ => Map::new(),
    }
}

/// Port of `normalizeMcpInputSchema` (`packages/mcp/src/input-schema.ts:7`).
pub fn normalize_mcp_input_schema(schema: Value) -> Result<Value, String> {
    if schema.is_null() {
        return Err("TypeError: Cannot read properties of null (reading 'type')".into());
    }
    let missing = |v: Option<&Value>| v.is_none_or(js::is_undefined);
    let (no_type, no_properties) = match &schema {
        Value::Object(map) => (
            missing(map.get("type")) || map["type"].is_null(),
            missing(map.get("properties")),
        ),
        _ => (true, true),
    };
    let mut out = spread(schema);
    if no_type {
        out.insert("type".into(), json!("object"));
    }
    if no_properties {
        out.insert("properties".into(), json!({}));
    }
    Ok(Value::Object(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes() {
        let n = |v: Value| normalize_mcp_input_schema(v).unwrap();
        assert_eq!(n(json!({})), json!({ "type": "object", "properties": {} }));
        assert_eq!(
            n(json!({ "type": null, "x": 1 })),
            json!({ "type": "object", "x": 1, "properties": {} })
        );
        assert_eq!(
            n(json!("ab")),
            json!({ "0": "a", "1": "b", "type": "object", "properties": {} })
        );
        assert!(normalize_mcp_input_schema(Value::Null).is_err());
    }
}
