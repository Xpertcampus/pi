//! `String.prototype.localeCompare` with ICU's root collation, approximated: the exact order of
//! ASCII (taken from V8), accents as secondary differences after NFD, C0 controls ignored.
//! shortcut: other non-ASCII characters sort by code point after `z`; ICU interleaves them by
//! script and puts symbols before digits. Use a real UCA table when ls must order such names.

use std::cmp::Ordering;
use unicode_normalization::UnicodeNormalization;

/// ASCII in ICU root order, as `[...].sort((a, b) => a.localeCompare(b))` gives it.
const ASCII_ORDER: &str =
    "\t\n\u{b}\u{c}\r _-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$0123456789abcdefghijklmnopqrstuvwxyz";

fn is_combining(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36f}' | '\u{1ab0}'..='\u{1aff}' | '\u{1dc0}'..='\u{1dff}' | '\u{20d0}'..='\u{20ff}' | '\u{fe20}'..='\u{fe2f}')
}

/// Primary and secondary weights.
fn key(s: &str) -> (Vec<u32>, Vec<u32>) {
    let mut primary = Vec::new();
    let mut secondary = Vec::new();
    for c in s.nfd() {
        let c = if c == '\u{a0}' { ' ' } else { c };
        if is_combining(c) {
            secondary.push(c as u32);
            continue;
        }
        let weight = match ASCII_ORDER.find(c.to_ascii_lowercase()) {
            Some(i) if c.is_ascii() => i as u32 + 1,
            _ if (c as u32) < 0x20 || c == '\u{7f}' => continue,
            _ => 0x1000 + c as u32,
        };
        primary.push(weight);
        secondary.push(0);
    }
    (primary, secondary)
}

pub fn compare(a: &str, b: &str) -> Ordering {
    let (ka, kb) = (key(a), key(b));
    ka.0.cmp(&kb.0).then_with(|| ka.1.cmp(&kb.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orders_like_icu() {
        let mut names = vec![
            "ab", "a.b", "a-b", "a_b", "a b", "é", "f", "e", "~a", "10", "9",
        ];
        names.sort_by(|a, b| compare(a, b));
        assert_eq!(
            names,
            vec![
                "~a", "10", "9", "a b", "a_b", "a-b", "a.b", "ab", "e", "é", "f"
            ]
        );
    }
}
