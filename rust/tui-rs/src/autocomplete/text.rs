// shared with autocomplete-rs: copied from rust/autocomplete-rs/src/port/text.rs.
//! JS string, regex and `node:path` (POSIX) semantics that `autocomplete.ts` relies on.

use std::cmp::Ordering;
use std::sync::LazyLock;

use icu_collator::options::CollatorOptions;
use icu_collator::{Collator, CollatorBorrowed};
use icu_properties::CodePointMapData;
use icu_properties::props::{GeneralCategory, GeneralCategoryGroup, Script};
use icu_properties::script::ScriptWithExtensions;

/// JS `\s` and what `trim()` removes.
fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\t'..='\r'
            | ' '
            | '\u{a0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200a}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202f}'
            | '\u{205f}'
            | '\u{3000}'
            | '\u{feff}'
    )
}

pub fn trim(s: &str) -> &str {
    s.trim_matches(is_js_space)
}

pub fn trim_start(s: &str) -> &str {
    s.trim_start_matches(is_js_space)
}

/// `cjkPunctuationRegex` (`utils.ts`) on one code point.
fn is_cjk_punctuation(c: char) -> bool {
    if "，．：；！？（）［］｛｝“”‘’…—".contains(c) {
        return true;
    }
    if !GeneralCategoryGroup::Punctuation
        .contains(CodePointMapData::<GeneralCategory>::new().get(c))
    {
        return false;
    }
    let scx = ScriptWithExtensions::new();
    [
        Script::Han,
        Script::Hiragana,
        Script::Katakana,
        Script::Hangul,
        Script::Bopomofo,
    ]
    .into_iter()
    .any(|script| scx.has_script(c, script))
}

/// `autocompleteSeparatorRegex` on one code point.
pub fn is_separator(c: char) -> bool {
    is_js_space(c) || is_cjk_punctuation(c)
}

/// `autocompleteSeparatorRegex.test(s)`.
pub fn has_separator(s: &str) -> bool {
    s.chars().any(is_separator)
}

/// `tokenStartRegex.test(s)`: empty, or ending in a separator.
pub fn is_token_start(s: &str) -> bool {
    s.chars().next_back().is_none_or(is_separator)
}

/// JS `s.length`.
pub fn len16(s: &str) -> i64 {
    s.encode_utf16().count() as i64
}

/// A JS `slice` bound: negative counts from the end, then clamped.
fn bound(len: usize, i: i64) -> usize {
    let len = len as i64;
    (if i < 0 { (len + i).max(0) } else { i.min(len) }) as usize
}

/// JS `s.slice(start, end)` (UTF-16 offsets; a cut surrogate pair becomes U+FFFD).
pub fn slice(s: &str, start: i64, end: Option<i64>) -> String {
    let units: Vec<u16> = s.encode_utf16().collect();
    let from = bound(units.len(), start);
    let to = end.map_or(units.len(), |e| bound(units.len(), e));
    String::from_utf16_lossy(&units[from..to.max(from)])
}

/// JS `a.localeCompare(b)`: ICU's root collation, as V8's default locale uses it.
pub fn locale_compare(a: &str, b: &str) -> Ordering {
    static COLLATOR: LazyLock<Option<CollatorBorrowed<'static>>> =
        LazyLock::new(|| Collator::try_new(Default::default(), CollatorOptions::default()).ok());
    // INFALLIBLE: the root collator is compiled in; without it, fall back to code point order.
    COLLATOR
        .as_ref()
        .map_or_else(|| a.cmp(b), |c| c.compare(a, b))
}

// ---- node:path (POSIX) ----------------------------------------------------------------------------------------------

/// `path.normalize`.
pub fn normalize(path: &str) -> String {
    if path.is_empty() {
        return ".".into();
    }
    let absolute = path.starts_with('/');
    let trailing = path.ends_with('/');
    let mut segments: Vec<&str> = Vec::new();
    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if segments.last().is_some_and(|s| *s != "..") {
                    segments.pop();
                } else if !absolute {
                    segments.push("..");
                }
            }
            _ => segments.push(seg),
        }
    }
    let mut out = segments.join("/");
    if out.is_empty() {
        return match (absolute, trailing) {
            (true, _) => "/".into(),
            (false, true) => "./".into(),
            (false, false) => ".".into(),
        };
    }
    if trailing {
        out.push('/');
    }
    if absolute { format!("/{out}") } else { out }
}

/// `path.join(a, b)`.
pub fn join(a: &str, b: &str) -> String {
    let joined = match (a.is_empty(), b.is_empty()) {
        (true, true) => return ".".into(),
        (true, false) => b.to_string(),
        (false, true) => a.to_string(),
        (false, false) => format!("{a}/{b}"),
    };
    normalize(&joined)
}

/// `path.dirname`.
pub fn dirname(path: &str) -> String {
    let bytes = path.as_bytes();
    if bytes.is_empty() {
        return ".".into();
    }
    let has_root = bytes[0] == b'/';
    let mut end = None;
    let mut matched_slash = true;
    for i in (1..bytes.len()).rev() {
        if bytes[i] == b'/' {
            if !matched_slash {
                end = Some(i);
                break;
            }
        } else {
            matched_slash = false;
        }
    }
    match end {
        None => (if has_root { "/" } else { "." }).into(),
        Some(1) if has_root => "//".into(),
        Some(e) => path[..e].into(),
    }
}

/// `path.basename`.
pub fn basename(path: &str) -> &str {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return "";
    }
    trimmed.rsplit('/').next().unwrap_or(trimmed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths() {
        assert_eq!(join("/a/b", "../c/"), "/a/c/");
        assert_eq!(join("/a", ""), "/a");
        assert_eq!(join("a", ".."), ".");
        assert_eq!(join("a", "../../b"), "../b");
        assert_eq!(join("/", "../x"), "/x");
        assert_eq!(normalize("./"), "./");
        assert_eq!(dirname("/a/b/"), "/a");
        assert_eq!(dirname("/a"), "/");
        assert_eq!(dirname("a"), ".");
        assert_eq!(dirname("//a"), "//");
        assert_eq!(basename("a/b/"), "b");
        assert_eq!(basename("/"), "");
    }

    #[test]
    fn strings() {
        assert_eq!(slice("abc", 0, Some(-1)), "ab");
        assert_eq!(slice("abc", -5, None), "abc");
        assert_eq!(slice("日本", 1, Some(9)), "本");
        assert!(is_separator('，') && is_separator('\u{3000}') && !is_separator('日'));
        assert!(is_token_start("") && is_token_start("a ") && !is_token_start("a"));
        assert_eq!(trim("\u{feff} x \u{85}"), "x \u{85}");
        assert_eq!(locale_compare("a", "B"), Ordering::Less);
        assert_eq!(locale_compare("éclair", "eclair"), Ordering::Greater);
    }
}
