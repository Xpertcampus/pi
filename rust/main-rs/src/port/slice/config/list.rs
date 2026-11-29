//! Port of `packages/coding-agent/src/cli/list-models.ts` (`--list-models [search]`) and the
//! `fuzzyFilter` it uses (`packages/tui/src/fuzzy.ts`).

use std::cmp::Ordering;

use super::Decline;
use super::collate::{locale_compare, to_fixed};
use super::json::{is_js_space, js_trim};
use super::models::{Model, Registry};
use crate::js::number_to_string;
use crate::utf16;

// shared with fuzzy-rs (`rust/fuzzy-rs/src/port.rs`), the port of `fuzzyMatch`.
fn is_boundary(u: u16) -> bool {
    is_js_space(u) || matches!(u, 0x2d | 0x5f | 0x2e | 0x2f | 0x3a)
}

fn score_positions(text: &[u16], positions: &[usize]) -> f64 {
    let mut score = 0.0;
    let mut last: isize = -1;
    let mut consecutive = 0.0;
    for &i in positions {
        let ii = i as isize;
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

/// `fuzzyMatch(query, text)`: the score when it matches, lower is better.
fn fuzzy_match(query: &str, text: &str) -> Option<f64> {
    let query_lower = query.to_lowercase();
    let text_lower = utf16::units(&text.to_lowercase());
    if let Some(score) = match_query(&utf16::units(&query_lower), &text_lower) {
        return Some(score);
    }
    let swapped_query = swapped(&query_lower);
    if swapped_query.is_empty() {
        return None;
    }
    match_query(&utf16::units(&swapped_query), &text_lower).map(|s| s + 5.0)
}
// end shared with fuzzy-rs

/// `fuzzyFilter(items, query, getText)`: items matching every token, best first.
fn fuzzy_filter<'m>(
    items: Vec<&'m Model>,
    query: &str,
    text: impl Fn(&Model) -> String,
) -> Vec<&'m Model> {
    let tokens: Vec<&str> = js_trim(query)
        .split(|c: char| c == '/' || (c.len_utf16() == 1 && is_js_space(c as u32 as u16)))
        .filter(|t| !t.is_empty())
        .collect();
    if tokens.is_empty() {
        return items;
    }
    let mut results: Vec<(&Model, f64)> = items
        .into_iter()
        .filter_map(|item| {
            let t = text(item);
            tokens
                .iter()
                .try_fold(0.0, |total, token| {
                    fuzzy_match(token, &t).map(|s| total + s)
                })
                .map(|s| (item, s))
        })
        .collect();
    results.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(Ordering::Equal));
    results.into_iter().map(|(item, _)| item).collect()
}

/// `formatTokenCount`: 200000 -> "200K", 1000000 -> "1M".
fn format_token_count(count: f64) -> String {
    for (unit, suffix) in [(1_000_000.0, "M"), (1_000.0, "K")] {
        if count >= unit {
            let scaled = count / unit;
            let text = if scaled % 1.0 == 0.0 {
                number_to_string(scaled)
            } else {
                to_fixed(scaled, 1)
            };
            return format!("{text}{suffix}");
        }
    }
    number_to_string(count)
}

fn pad_end(s: &str, width: usize) -> String {
    let len = s.encode_utf16().count();
    format!("{s}{}", " ".repeat(width.saturating_sub(len)))
}

/// The lines `listModels` prints with `console.log`, `no_models` being
/// `formatNoModelsAvailableMessage()`.
pub fn list_models(
    registry: &Registry,
    search: Option<&str>,
    no_models: &str,
) -> Result<String, Decline> {
    let models = registry.available();
    if models.is_empty() {
        return Ok(format!("{no_models}\n"));
    }
    let mut filtered = match search.filter(|s| !s.is_empty()) {
        Some(pattern) => fuzzy_filter(models, pattern, |m| format!("{} {}", m.provider, m.id)),
        None => models,
    };
    if filtered.is_empty() {
        return Ok(format!(
            "No models matching \"{}\"\n",
            search.unwrap_or_default()
        ));
    }
    if filtered
        .iter()
        .any(|m| locale_compare(&m.provider, &m.id).is_none())
    {
        return Err(Decline("collation"));
    }
    filtered.sort_by(|a, b| {
        locale_compare(&a.provider, &b.provider)
            .unwrap_or(Ordering::Equal)
            .then_with(|| locale_compare(&a.id, &b.id).unwrap_or(Ordering::Equal))
    });
    let headers = [
        "provider", "model", "context", "max-out", "thinking", "images",
    ]
    .map(String::from);
    let rows: Vec<[String; 6]> = filtered
        .iter()
        .map(|m| {
            [
                m.provider.clone(),
                m.id.clone(),
                format_token_count(m.context_window),
                format_token_count(m.max_tokens),
                (if m.reasoning { "yes" } else { "no" }).into(),
                (if m.input.iter().any(|i| i == "image") {
                    "yes"
                } else {
                    "no"
                })
                .into(),
            ]
        })
        .collect();
    let widths: Vec<usize> = (0..6)
        .map(|c| {
            rows.iter()
                .chain(std::iter::once(&headers))
                .map(|r| r[c].encode_utf16().count())
                .max()
                .unwrap_or(0)
        })
        .collect();
    let line = |r: &[String; 6]| {
        let cells: Vec<String> = r
            .iter()
            .zip(&widths)
            .map(|(cell, w)| pad_end(cell, *w))
            .collect();
        format!("{}\n", cells.join("  "))
    };
    Ok(std::iter::once(&headers).chain(&rows).map(line).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port::slice::config::models::{CustomProvider, builtin_models};

    fn registry() -> Registry {
        let text = r#"{"providers": {"fake": {"baseUrl": "http://127.0.0.1:47811/v1", "api": "openai-completions", "apiKey": "test-key", "models": [{"id": "fake-1", "name": "Fake 1"}, {"id": "fake-2", "name": "Fake Two", "reasoning": true}]}}}"#;
        let dir = std::env::temp_dir().join(format!("pi-list-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("models.json");
        std::fs::write(&path, text).unwrap();
        let custom: Vec<CustomProvider> = super::super::models::load_models_json(&path)
            .unwrap()
            .providers;
        Registry::new(builtin_models(), &custom, &Default::default()).unwrap()
    }

    #[test]
    fn lists_available_models() {
        let r = registry();
        assert_eq!(
            list_models(&r, None, "none").unwrap(),
            "provider  model   context  max-out  thinking  images\n\
             fake      fake-1  128K     16.4K    no        no    \n\
             fake      fake-2  128K     16.4K    yes       no    \n"
        );
        assert_eq!(
            list_models(&r, Some("two"), "none").unwrap(),
            "No models matching \"two\"\n"
        );
        assert_eq!(
            list_models(&r, Some(""), "none").unwrap().lines().count(),
            3
        );
        assert_eq!(
            list_models(&r, Some("fake 2"), "none")
                .unwrap()
                .lines()
                .count(),
            2
        );
        let empty = Registry::new(builtin_models(), &[], &Default::default()).unwrap();
        assert_eq!(list_models(&empty, None, "none").unwrap(), "none\n");
    }

    #[test]
    fn token_counts() {
        assert_eq!(format_token_count(200000.0), "200K");
        assert_eq!(format_token_count(1_000_000.0), "1M");
        assert_eq!(format_token_count(1_048_576.0), "1.0M");
        assert_eq!(format_token_count(16384.0), "16.4K");
        assert_eq!(format_token_count(999.0), "999");
    }

    #[test]
    fn fuzzy_scores() {
        assert!(fuzzy_match("fb", "foo-bar").unwrap() < fuzzy_match("fb", "afbx").unwrap());
        assert_eq!(fuzzy_match("abc", "cba"), None);
        assert!(fuzzy_match("x5", "5x").is_some());
    }
}
