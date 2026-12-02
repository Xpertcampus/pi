//! The Rust port of `packages/tui/src/fuzzy.ts`.
//!
//! `fuzzyFilter` stays in TypeScript: it takes a `getText` callback.

#![forbid(unsafe_code)]

use serde_json::{Value, json};

use crate::{js, utf16};

/// JS `\s` (WhiteSpace and LineTerminator) on one UTF-16 code unit.
fn is_js_space(u: u16) -> bool {
    matches!(
        u,
        0x09..=0x0d
            | 0x20
            | 0xa0
            | 0x1680
            | 0x2000..=0x200a
            | 0x2028
            | 0x2029
            | 0x202f
            | 0x205f
            | 0x3000
            | 0xfeff
    )
}

/// `/[\s\-_./:]/`
fn is_boundary(u: u16) -> bool {
    is_js_space(u) || matches!(u, 0x2d | 0x5f | 0x2e | 0x2f | 0x3a)
}

fn score_positions(text: &[u16], positions: &[usize]) -> f64 {
    let mut score = 0.0;
    let mut last: isize = -1;
    let mut consecutive = 0.0;
    for &i in positions {
        let ii = i as isize;
        // A first match at 0 counts as consecutive to the -1 start, as in the original.
        if last == ii - 1 {
            consecutive += 1.0;
            score -= consecutive * 5.0;
        } else {
            consecutive = 0.0;
            if last >= 0 {
                score += (ii - last - 1) as f64 * 2.0;
            }
        }
        if i == 0 || is_boundary(text[i - 1]) {
            score -= 10.0;
        }
        score += i as f64 * 0.1;
        last = ii;
    }
    score
}

/// `matchQuery`: the score when the query matches.
fn match_query(query: &[u16], text: &[u16]) -> Option<f64> {
    if query.is_empty() {
        return Some(0.0);
    }
    if query.len() > text.len() {
        return None;
    }
    let mut positions = Vec::with_capacity(query.len());
    let mut from = 0;
    for &q in query {
        let i = utf16::index_of(text, &[q], from)?;
        positions.push(i);
        from = i + 1;
    }
    let mut score = score_positions(text, &positions);
    let mut start = utf16::index_of(text, query, 0);
    while let Some(s) = start {
        for (k, p) in positions.iter_mut().enumerate() {
            *p = s + k;
        }
        score = score.min(score_positions(text, &positions));
        start = utf16::index_of(text, query, s + 1);
    }
    if query == text {
        score -= 100.0;
    }
    Some(score)
}

/// `^[a-z]+[0-9]+$` or `^[0-9]+[a-z]+$`, swapped; empty when neither matches.
fn swapped(query: &str) -> String {
    let split = query
        .find(|c: char| c.is_ascii_digit() != query.starts_with(|c: char| c.is_ascii_digit()))
        .unwrap_or(query.len());
    let (head, tail) = query.split_at(split);
    let all = |s: &str, f: fn(&u8) -> bool| !s.is_empty() && s.bytes().all(|b| f(&b));
    let lower = |b: &u8| b.is_ascii_lowercase();
    let digit = |b: &u8| b.is_ascii_digit();
    if (all(head, lower) && all(tail, digit)) || (all(head, digit) && all(tail, lower)) {
        format!("{tail}{head}")
    } else {
        String::new()
    }
}

fn result(score: Option<f64>) -> Value {
    json!({ "matches": score.is_some(), "score": js::number(score.unwrap_or(0.0)) })
}

/// Port of `fuzzyMatch` (`packages/tui/src/fuzzy.ts:88`).
pub fn fuzzy_match(query: String, text: String) -> Result<Value, String> {
    let query_lower = query.to_lowercase();
    let text_lower = utf16::units(&text.to_lowercase());
    let primary = match_query(&utf16::units(&query_lower), &text_lower);
    if primary.is_some() {
        return Ok(result(primary));
    }
    let swapped_query = swapped(&query_lower);
    if swapped_query.is_empty() {
        return Ok(result(None));
    }
    Ok(result(
        match_query(&utf16::units(&swapped_query), &text_lower).map(|s| s + 5.0),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn score(q: &str, t: &str) -> Option<f64> {
        let v = fuzzy_match(q.into(), t.into()).unwrap();
        v["matches"]
            .as_bool()
            .unwrap()
            .then(|| v["score"].as_f64().unwrap())
    }

    #[test]
    fn matching() {
        assert_eq!(score("", "anything"), Some(0.0));
        assert_eq!(score("longquery", "short"), None);
        assert_eq!(score("abc", "cba"), None);
        assert!(score("foo", "foobar").unwrap() < score("foo", "f_o_o_bar").unwrap());
        assert!(score("fb", "foo-bar").unwrap() < score("fb", "afbx").unwrap());
        let opus = score("opus", "openrouter openrouter/anthropic/claude-opus-4.1").unwrap();
        let sonnet = score("opus", "openrouter openrouter/anthropic/claude-sonnet-4.5").unwrap();
        assert!(opus < sonnet);
    }

    #[test]
    fn swapped_queries() {
        assert_eq!(swapped("gpt5"), "5gpt");
        assert_eq!(swapped("12ab"), "ab12");
        assert_eq!(swapped("a1b"), "");
        assert_eq!(swapped("abc"), "");
        assert!(score("5gpt", "gpt-5").is_some());
    }
}
