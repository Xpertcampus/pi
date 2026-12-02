//! The Rust port of `packages/mcp/src/config.ts`. `validateMcpServerConfig` takes options with a
//! callback (`checkMetadataDocumentCallback`) and stays in TS.

#![forbid(unsafe_code)]

use serde_json::Value;

use crate::js;

/// Port of `isMcpServerOverride` (`packages/mcp/src/config.ts:241`).
pub fn is_mcp_server_override(entry: Value) -> Result<bool, String> {
    if entry.is_null() || js::is_undefined(&entry) {
        let kind = if entry.is_null() { "null" } else { "undefined" };
        return Err(format!(
            "TypeError: Cannot read properties of {kind} (reading 'command')"
        ));
    }
    let Value::Object(map) = &entry else {
        // Strings, numbers, booleans and arrays have no `command`, `url` or `type`.
        return Ok(true);
    };
    Ok(["command", "url", "type"]
        .iter()
        .all(|k| map.get(*k).is_none_or(js::is_undefined)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn overrides() {
        assert!(is_mcp_server_override(json!({ "enabled": false })).unwrap());
        assert!(!is_mcp_server_override(json!({ "command": null })).unwrap());
        assert!(!is_mcp_server_override(json!({ "url": "https://x" })).unwrap());
        assert!(is_mcp_server_override(json!({ "type": js::undefined() })).unwrap());
        assert!(is_mcp_server_override(Value::Null).is_err());
    }
}
