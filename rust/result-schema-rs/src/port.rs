//! The Rust port of `packages/mcp/src/result-schema.ts`.

#![forbid(unsafe_code)]

use serde_json::{Map, Value, json};

/// Keywords whose values are data, so a `$ref` key in them is not a reference.
const SCHEMA_DATA_KEYWORDS: [&str; 4] = ["const", "enum", "default", "examples"];
/// Keywords whose values map names to schemas, so their keys are names, not keywords.
const SCHEMA_MAP_KEYWORDS: [&str; 6] = [
    "properties",
    "patternProperties",
    "dependentSchemas",
    "dependencies",
    "$defs",
    "definitions",
];

/// JS truthiness of a JSON value.
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

/// Port of `createMcpResultSchema` (`packages/mcp/src/result-schema.ts:26`).
pub fn create_mcp_result_schema(structured_content_schema: Option<Value>) -> Result<Value, String> {
    let structured = match structured_content_schema {
        Some(s) if truthy(&s) => relocate_schema(s, "#/properties/structuredContent"),
        _ => json!({}),
    };
    let content_block = json!({
        "type": "object",
        "properties": {
            "type": { "enum": ["text", "image", "audio", "resource_link", "resource"] },
            "text": { "type": "string" },
            "data": { "type": "string" },
            "mimeType": { "type": "string" },
        },
        "required": ["type"],
        "additionalProperties": true,
    });
    Ok(json!({
        "type": "object",
        "properties": {
            "content": { "type": "array", "items": content_block },
            "structuredContent": structured,
            "isError": { "type": "boolean" },
        },
        "required": ["content"],
        "additionalProperties": true,
    }))
}

fn relocate_schema(schema: Value, pointer: &str) -> Value {
    match schema {
        Value::Array(items) => Value::Array(
            items
                .into_iter()
                .map(|item| relocate_schema(item, pointer))
                .collect(),
        ),
        Value::Object(map) => {
            let mut relocated = Map::new();
            for (key, value) in map {
                let value = match value {
                    Value::String(r) if key == "$ref" && (r == "#" || r.starts_with("#/")) => {
                        Value::String(format!("{pointer}{}", &r[1..]))
                    }
                    v if SCHEMA_DATA_KEYWORDS.contains(&key.as_str()) => v,
                    Value::Object(names) if SCHEMA_MAP_KEYWORDS.contains(&key.as_str()) => {
                        Value::Object(
                            names
                                .into_iter()
                                .map(|(name, sub)| (name, relocate_schema(sub, pointer)))
                                .collect(),
                        )
                    }
                    v => relocate_schema(v, pointer),
                };
                // `relocated[key] = ...` with `__proto__` sets the prototype (or nothing), not an own key.
                if key != "__proto__" {
                    relocated.insert(key, value);
                }
            }
            Value::Object(relocated)
        }
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relocates_local_refs() {
        let s = create_mcp_result_schema(Some(json!({
            "$ref": "#/$defs/A",
            "$defs": { "A": { "$ref": "#" }, "default": { "$ref": "#" } },
            "default": { "$ref": "#" },
            "items": { "$ref": "https://x" },
        })))
        .unwrap();
        assert_eq!(
            s["properties"]["structuredContent"],
            json!({
                "$ref": "#/properties/structuredContent/$defs/A",
                "$defs": {
                    "A": { "$ref": "#/properties/structuredContent" },
                    "default": { "$ref": "#/properties/structuredContent" },
                },
                "default": { "$ref": "#" },
                "items": { "$ref": "https://x" },
            })
        );
        let empty = create_mcp_result_schema(Some(json!(0))).unwrap();
        assert_eq!(empty["properties"]["structuredContent"], json!({}));
    }
}
