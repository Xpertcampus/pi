//! `utils/ansi.ts` (`stripAnsi`, `splitIncompleteAnsiSuffix`) and `utils/shell.ts`'s `sanitizeBinaryOutput`.

use std::sync::LazyLock;

/// ansi-regex as `utils/ansi.ts` builds it: OSC to its first ST, or a CSI-like sequence.
static ANSI: LazyLock<regex::Regex> = LazyLock::new(|| {
    let st = r"(?:\x07|\x1B\x5C|\x{9C})";
    let csi_start =
        r"(?:(?:\x1B\[|\x{9B})[<=>]|[\x1B\x{9B}][\[\]()#;?]*)(?:[0-9]{1,4}(?:[;:][0-9]{0,4})*)?";
    let csi_final = r"[0-9A-PR-TZcf-nq-uy=><~]";
    regex::Regex::new(&format!(r"(?:\x1B\](?s:.)*?{st})|{csi_start}{csi_final}"))
        .expect("valid pattern")
});

/// `stripAnsi(value)`.
pub fn strip_ansi(value: &str) -> String {
    if !value.contains(['\x1b', '\u{9b}']) {
        return value.to_string();
    }
    ANSI.replace_all(value, "").into_owned()
}

/// `sanitizeBinaryOutput(str)`.
pub fn sanitize_binary_output(s: &str) -> String {
    s.chars()
        .filter(|&c| {
            !(matches!(c, '\x00'..='\x08' | '\x0b' | '\x0c' | '\x0e'..='\x1f')
                || ('\u{fff9}'..='\u{fffb}').contains(&c))
        })
        .collect()
}

/// `MAX_PENDING_ANSI_LENGTH`, in UTF-16 units.
const MAX_PENDING_ANSI_LENGTH: usize = 256;

static CSI_START_TO_END: LazyLock<regex::Regex> = LazyLock::new(|| {
    // INFALLIBLE: a fixed pattern.
    regex::Regex::new(
        r"^(?:(?:\x1B\[|\x{9B})[<=>]|[\x1B\x{9B}][\[\]()#;?]*)(?:[0-9]{1,4}(?:[;:][0-9]{0,4})*)?$",
    )
    .expect("valid pattern")
});

/// The first alternative of `unfinishedAnsiAtEndRegex`: an OSC with no terminator (BEL, ST, or ESC `\\`) after it.
fn is_unfinished_osc(s: &str) -> bool {
    let Some(rest) = s.strip_prefix("\x1b]") else {
        return false;
    };
    let mut chars = rest.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x07' | '\u{9c}' => return false,
            '\x1b' if chars.peek() == Some(&'\\') => return false,
            _ => {}
        }
    }
    true
}

/// `splitIncompleteAnsiSuffix(value)`: the text before an escape sequence the chunk cut off, and that sequence,
/// kept for the next chunk. Only the last 256 UTF-16 units are searched, leftmost match first.
pub fn split_incomplete_ansi_suffix(value: &str) -> (&str, &str) {
    if !value.contains(['\x1b', '\u{9b}']) {
        return (value, "");
    }
    let units = value.encode_utf16().count();
    let mut skip = units.saturating_sub(MAX_PENDING_ANSI_LENGTH);
    for (at, c) in value.char_indices() {
        if skip > 0 {
            skip = skip.saturating_sub(c.len_utf16());
            continue;
        }
        let tail = &value[at..];
        if is_unfinished_osc(tail) || CSI_START_TO_END.is_match(tail) {
            return value.split_at(at);
        }
    }
    (value, "")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_a_cut_off_escape() {
        assert_eq!(split_incomplete_ansi_suffix("plain"), ("plain", ""));
        assert_eq!(
            split_incomplete_ansi_suffix("red \x1b[31"),
            ("red ", "\x1b[31")
        );
        assert_eq!(
            split_incomplete_ansi_suffix("a\x1b[31mb"),
            ("a\x1b[31mb", "")
        );
        assert_eq!(
            split_incomplete_ansi_suffix("x\x1b]8;;http://a"),
            ("x", "\x1b]8;;http://a")
        );
        assert_eq!(
            split_incomplete_ansi_suffix("x\x1b]8;;u\x07y"),
            ("x\x1b]8;;u\x07y", "")
        );
        assert_eq!(split_incomplete_ansi_suffix("end\x1b"), ("end", "\x1b"));
        // Expected values from the original's splitIncompleteAnsiSuffix.
        assert_eq!(
            split_incomplete_ansi_suffix("a\x1b]x\x1b\\b\x1b["),
            ("a\x1b]x\x1b\\b", "\x1b[")
        );
        assert_eq!(split_incomplete_ansi_suffix("\u{9b}1;"), ("", "\u{9b}1;"));
        assert_eq!(strip_ansi("\x1b[1mbold\x1b[22m"), "bold");
    }
}
