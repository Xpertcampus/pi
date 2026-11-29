//! The Rust port of `packages/codemode/src/identifier.ts`.

#![forbid(unsafe_code)]

/// Port of `toCodemodeIdentifier` (`packages/codemode/src/identifier.ts:5`).
pub fn to_codemode_identifier(name: String) -> Result<String, String> {
    // `for...of` walks code points, so each invalid one (even an astral one) becomes one `_`.
    let mut identifier = String::with_capacity(name.len());
    for c in name.chars() {
        let valid = c.is_ascii_alphabetic()
            || c == '_'
            || c == '$'
            || (!identifier.is_empty() && c.is_ascii_digit());
        identifier.push(if valid { c } else { '_' });
    }
    Ok(if identifier.is_empty() {
        "_".to_string()
    } else {
        identifier
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(s: &str) -> String {
        to_codemode_identifier(s.into()).unwrap()
    }

    #[test]
    fn identifiers() {
        assert_eq!(id("mcp__docs__search"), "mcp__docs__search");
        assert_eq!(id("my-tool"), "my_tool");
        assert_eq!(id("9lives"), "_lives");
        assert_eq!(id(""), "_");
        assert_eq!(id("a😀b"), "a_b");
        assert_eq!(id("é1"), "_1");
        assert_eq!(id("$x"), "$x");
    }
}
