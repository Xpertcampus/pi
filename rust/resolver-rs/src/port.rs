//! The Rust port of `packages/schema/src/resolver.ts`. `Resolver` stays in TypeScript: its public `baseOf` and
//! `dynamicAnchors` maps are keyed by object identity.

#![forbid(unsafe_code)]

use crate::js;
use serde_json::Value;

/// Port of `isSchemaObject` (`packages/schema/src/resolver.ts:192`).
pub fn is_schema_object(value: Value) -> Result<bool, String> {
    // A one-key marker object is `typeof "object"` in JS only for Map, Set, Date and bytes.
    let primitive_marker = js::is_undefined(&value)
        || js::as_number(&value).is_some()
        || js::string_units(&value).is_some()
        || value
            .as_object()
            .is_some_and(|o| o.len() == 1 && o.contains_key("$bigint"));
    Ok(value.is_object() && !primitive_marker)
}

/// Port of `resolveUri` (`packages/schema/src/resolver.ts:197`): `new URL(ref, base).href`, the `url` crate being
/// the same WHATWG parser.
pub fn resolve_uri(r#ref: String, base: String) -> Result<String, String> {
    match url::Url::parse(&base).and_then(|b| b.join(&r#ref)) {
        Ok(uri) => Ok(uri.into()),
        Err(_) if r#ref.starts_with('#') => Ok(document_of(base)? + &r#ref),
        Err(_) => Ok(r#ref),
    }
}

/// Port of `documentOf` (`packages/schema/src/resolver.ts:206`).
pub fn document_of(uri: String) -> Result<String, String> {
    Ok(match uri.find('#') {
        Some(hash) => uri[..hash].to_string(),
        None => uri,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn s(x: &str) -> String {
        x.to_string()
    }

    #[test]
    fn resolves_against_the_base() {
        let base = s("https://json-schema.invalid/root.json");
        assert_eq!(
            resolve_uri(s("#/$defs/a"), base.clone()).unwrap(),
            "https://json-schema.invalid/root.json#/$defs/a"
        );
        assert_eq!(
            resolve_uri(s("../x.json"), s("https://ex.com/a/b/c")).unwrap(),
            "https://ex.com/a/x.json"
        );
        assert_eq!(
            resolve_uri(s("#f"), s("not a url#g")).unwrap(),
            "not a url#f"
        );
        assert_eq!(resolve_uri(s("x.json"), s("urn:a:b")).unwrap(), "x.json");
        assert_eq!(document_of(s("a#b#c")).unwrap(), "a");
    }

    #[test]
    fn schema_objects() {
        assert!(is_schema_object(json!({"type": "string"})).unwrap());
        assert!(is_schema_object(json!({"$map": []})).unwrap());
        assert!(!is_schema_object(json!([])).unwrap());
        assert!(!is_schema_object(json!({"$num": "NaN"})).unwrap());
    }
}
