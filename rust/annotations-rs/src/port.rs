//! The Rust port of `packages/schema/src/annotations.ts`.
//!
//! Only the data-only exports cross the bridge. The check combinators (`annotateObject`,
//! `unevaluatedProperties`, ...) take or return closures, so they stay in TypeScript, and with
//! them the private `merge`/`addProp`/`addIndex` that only those closures call.

#![forbid(unsafe_code)]

use serde_json::{Value, json};

/// Port of `newAnnotations` (`packages/schema/src/annotations.ts:20`).
pub fn new_annotations() -> Result<Value, String> {
    // Key order is the original's literal order (serde_json has `preserve_order` on).
    Ok(json!({ "props": null, "allProps": false, "items": 0, "allItems": false, "indexes": null }))
}

/// Port of `ANNOTATING_TRUE` (`packages/schema/src/annotations.ts:42`): `() => true`.
pub fn annotating_true() -> Result<Value, String> {
    Ok(json!(true))
}

/// Port of `ANNOTATING_FALSE` (`packages/schema/src/annotations.ts:43`): `() => false`.
pub fn annotating_false() -> Result<Value, String> {
    Ok(json!(false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_annotations_keep_key_order() {
        let a = new_annotations().unwrap();
        let keys: Vec<&str> = a.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys, ["props", "allProps", "items", "allItems", "indexes"]);
        assert_eq!(a["items"], json!(0));
        assert!(a["props"].is_null() && a["indexes"].is_null());
    }

    #[test]
    fn constant_checks() {
        assert_eq!(annotating_true().unwrap(), json!(true));
        assert_eq!(annotating_false().unwrap(), json!(false));
    }
}
