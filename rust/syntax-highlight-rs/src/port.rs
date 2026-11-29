//! The Rust port of `packages/coding-agent/src/utils/syntax-highlight.ts` and the highlight.js 10.7.3 it drives
//! (ADR-016), recorded through `rust/syntax-highlight-wrap/wrap.ts` (ADR-015).
//!
//! highlight.js's core is ported line for line in `port/compile.rs` (mode compilation), `port/hljs.rs` (matcher,
//! `_highlight`, `highlightAuto`, emitter) and `port/regex.rs` (JS regexes on `regress`); its 191 grammars are data
//! (`port/grammars.json`, written by `rust/syntax-highlight-wrap/convert.ts`), with their JS callbacks ported by
//! hand (`hljs.rs`'s `callback`, `compile.rs`'s `r_before_match`). Strings are UTF-16 code units throughout, as JS
//! indexes them.

#![forbid(unsafe_code)]

mod compile;
mod grammar;
mod hljs;
mod regex;
mod render;
mod timsort;

use serde_json::{Map, Value};

use crate::js;
use hljs::{AutoResult, Hljs};
use render::{Theme, render_highlighted_html};

fn units(o: &Map<String, Value>, key: &str) -> Result<Vec<u16>, String> {
    o.get(key)
        .and_then(js::string_units)
        .ok_or_else(|| format!("TypeError: {key} is not a string"))
}

/// A wrapper theme (`{scope: [before, after]}`).
fn theme(v: Option<&Value>) -> Theme {
    let mut theme = Theme::new();
    if let Some(Value::Object(o)) = v {
        for (scope, pair) in o {
            if let Some([before, after]) = pair.as_array().map(Vec::as_slice)
                && let (Some(before), Some(after)) =
                    (js::string_units(before), js::string_units(after))
            {
                theme.insert(scope.clone(), (before, after));
            }
        }
    }
    theme
}

/// `language ? hljs.highlight(code, {language, ignoreIllegals}) : hljs.highlightAuto(code, languageSubset)`.
fn hljs_highlight(hljs: &Hljs, o: &Map<String, Value>) -> Result<AutoResult, String> {
    let code = units(o, "code")?;
    match o
        .get("language")
        .and_then(Value::as_str)
        .filter(|l| !l.is_empty())
    {
        Some(language) => Ok((
            hljs.highlight(&code, language, o.get("ignoreIllegals").is_some_and(truthy))?,
            None,
        )),
        None => {
            let subset: Option<Vec<String>> =
                o.get("languageSubset").and_then(Value::as_array).map(|a| {
                    a.iter()
                        .map(|v| v.as_str().unwrap_or_default().to_string())
                        .collect()
                });
            hljs.highlight_auto(&code, subset.as_deref())
        }
    }
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|n| n != 0.0),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

/// Port of `syntaxHighlight` (`rust/syntax-highlight-wrap/wrap.ts`): runs `ops` against a fresh highlight.js with
/// the eager languages registered.
pub fn syntax_highlight(ops: serde_json::Value) -> Result<Vec<serde_json::Value>, String> {
    let ops = match ops {
        Value::Array(ops) => ops,
        // `for (const o of "...")` visits characters, which are no ops
        Value::String(_) => Vec::new(),
        _ => return Err("TypeError: ops is not iterable".into()),
    };
    let mut hljs = Hljs::new()?;
    let mut results = Vec::with_capacity(ops.len());
    for op in &ops {
        let o = match op {
            Value::Object(o) => o,
            Value::Null => {
                return Err("TypeError: Cannot read properties of null (reading 'op')".into());
            }
            _ => continue,
        };
        results.push(match o.get("op").and_then(Value::as_str) {
            Some("highlight") => {
                let html = hljs_highlight(&hljs, o)?.0.value;
                js::utf16_string(&render_highlighted_html(&html, &theme(o.get("theme")))?)
            }
            Some("hljs") => {
                let (r, second) = hljs_highlight(&hljs, o)?;
                let language = |l: Option<String>| l.map_or(Value::Null, Value::String);
                let second = second.map_or(Value::Null, |(l, n)| {
                    Value::Array(vec![language(l), js::number(n)])
                });
                Value::Array(vec![
                    js::utf16_string(&r.value),
                    js::number(r.relevance),
                    language(r.language),
                    Value::Bool(r.illegal),
                    second,
                ])
            }
            Some("supportsLanguage") => {
                let name = o.get("name").and_then(Value::as_str).unwrap_or_default();
                Value::Bool(hljs.get_language(name).is_some())
            }
            Some("getHighlightLanguageCount") => Value::from(hljs.count()),
            Some("loadAllHighlightLanguages") => {
                hljs.load_all()?;
                Value::Null
            }
            Some("renderHighlightedHtml") => js::utf16_string(&render_highlighted_html(
                &units(o, "html")?,
                &theme(o.get("theme")),
            )?),
            _ => continue,
        });
    }
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Rust compiler reproduces highlight.js's compiled mode tree for every grammar (hashes from convert.ts).
    #[test]
    fn compiles_every_grammar_as_highlight_js() {
        let mut bad = Vec::new();
        for (name, want) in &grammar::grammars().compiled {
            let lang = compile::compiled(name).unwrap_or_else(|e| panic!("{name}: {e}"));
            let dump = compile::dump(&lang);
            let mut h: u64 = 0xcbf29ce484222325;
            for u in dump.encode_utf16() {
                h = (h ^ u64::from(u)).wrapping_mul(0x100000001b3);
            }
            if format!("{h:x}") != *want {
                bad.push(name.clone());
            }
        }
        bad.sort();
        assert!(
            bad.is_empty(),
            "compiled differently: {bad:?} (compare with node rust/syntax-highlight-wrap/convert.ts --dump <name>)"
        );
    }

    /// `SH_DUMP=<language> cargo test dump_one -- --ignored --nocapture` prints the Rust side of the check above.
    #[test]
    #[ignore]
    fn dump_one() {
        let name = std::env::var("SH_DUMP").unwrap_or_default();
        println!(
            "{}",
            compile::dump(&compile::compiled(&name).unwrap_or_else(|e| panic!("{e}")))
        );
    }

    #[test]
    fn highlights_and_themes() {
        let ops: Value = serde_json::from_str(
            r#"[{"op":"highlight","code":"let x = 1; // hi","language":"rust","theme":{"keyword":["<",">"],"comment":["[","]"]}},
                {"op":"supportsLanguage","name":"xml"},{"op":"loadAllHighlightLanguages"},{"op":"supportsLanguage","name":"HTML"},
                {"op":"getHighlightLanguageCount"}]"#,
        )
        .unwrap_or_default();
        let out = syntax_highlight(ops).unwrap_or_default();
        assert_eq!(
            out,
            serde_json::json!(["<let> x = 1; [// hi]", false, null, true, 191])
                .as_array()
                .cloned()
                .unwrap_or_default()
        );
    }
}
