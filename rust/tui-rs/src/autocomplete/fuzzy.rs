// shared with autocomplete-rs: copied from rust/autocomplete-rs/src/port/fuzzy.rs.
// shared with fuzzy-rs: copied from rust/fuzzy-rs/src/port.rs (fuzzyFilter as in rust/list-input-rs); trimmed to what this crate calls.
//! The Rust port of `packages/tui/src/fuzzy.ts`.
//!
//! `fuzzyFilter` takes the items' texts here instead of a `getText` callback.

use crate::utf16;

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

/// `fuzzyMatch(query, text)`: the score when it matches.
fn fuzzy_score(query: &str, text: &str) -> Option<f64> {
    let query_lower = query.to_lowercase();
    let text_lower = utf16::units(&text.to_lowercase());
    let primary = match_query(&utf16::units(&query_lower), &text_lower);
    if primary.is_some() {
        return primary;
    }
    let swapped_query = swapped(&query_lower);
    if swapped_query.is_empty() {
        return None;
    }
    match_query(&utf16::units(&swapped_query), &text_lower).map(|s| s + 5.0)
}

/// Port of `fuzzyFilter` (`packages/tui/src/fuzzy.ts:124`) over `texts`: the indexes of the items whose text matches
/// every whitespace- or slash-separated token, best first (stable).
pub(super) fn fuzzy_filter(texts: &[&str], query: &str) -> Vec<usize> {
    let space = |c: char| c.len_utf16() == 1 && is_js_space(c as u16);
    let tokens: Vec<&str> = query
        .trim_matches(space)
        .split(|c| space(c) || c == '/')
        .filter(|t| !t.is_empty())
        .collect();
    if tokens.is_empty() {
        return (0..texts.len()).collect();
    }
    let mut results: Vec<(usize, f64)> = texts
        .iter()
        .enumerate()
        .filter_map(|(i, text)| {
            tokens
                .iter()
                .map(|t| fuzzy_score(t, text))
                .sum::<Option<f64>>()
                .map(|s| (i, s))
        })
        .collect();
    results.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
    results.into_iter().map(|(i, _)| i).collect()
}
