//! The Rust port of `packages/mcp/src/naming.ts`. `createMcpToolName` takes a callback and stays in TS.

#![forbid(unsafe_code)]

/// JS `String.prototype.trim` (WhiteSpace and LineTerminator; Rust's `trim` differs at U+FEFF and U+0085).
fn js_trim(s: &str) -> &str {
    s.trim_matches(|c: char| {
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
    })
}

/// Port of `mcpNamespace` (`packages/mcp/src/naming.ts:33`).
pub fn mcp_namespace(server: String) -> Result<String, String> {
    Ok(format!("mcp__{}", server.replace('-', "_")))
}

/// Port of `mcpServerSummary` (`packages/mcp/src/naming.ts:41`).
pub fn mcp_server_summary(
    description: Option<String>,
    instructions: Option<String>,
) -> Result<String, String> {
    let fields = [description, instructions];
    let text = fields
        .iter()
        .flatten()
        .map(|s| js_trim(s))
        .find(|s| !s.is_empty())
        .unwrap_or("");
    Ok(js_trim(text.split('\n').next().unwrap_or("")).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(mcp_namespace("my-server".into()).unwrap(), "mcp__my_server");
        let s = |d: Option<&str>, i: Option<&str>| {
            mcp_server_summary(d.map(Into::into), i.map(Into::into)).unwrap()
        };
        assert_eq!(s(Some(" \u{feff} "), Some("Hi\r\nthere")), "Hi");
        assert_eq!(s(Some("Docs.\nMore"), Some("x")), "Docs.");
        assert_eq!(s(None, None), "");
    }
}
