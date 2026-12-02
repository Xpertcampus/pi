//! The Rust port of `rust/markdown-wrap/wrap.ts` (ADR-015, ADR-016): pi-tui's `Markdown` component
//! (`components/markdown.ts`) and the `marked` 18.0.11 lexer it configures, with `marked-cjk-friendly`'s `emStrong`.
//!
//! - `rules`: marked's GFM grammar and the CJK delimiter regexes, on `regress` (ECMAScript semantics).
//! - `lexer`: marked's `Lexer`, `Tokenizer` and helpers, plus markdown.ts's tokenizer overrides and LaTeX extensions.
//! - `markdown`: the component.
//! - `utils`, `latex`: shared with components-rs and latex-rs (copied).
//!
//! The wrapper checks its inputs strictly; `check` here throws (returns `Err`) on exactly the same shapes.

#![forbid(unsafe_code)]

mod latex;
mod lexer;
mod markdown;
mod rules;
mod utils;

use serde_json::{Map, Value, json};

use crate::js;
use markdown::{Markdown, Options, Style, TextStyle, Theme};

fn fail<T>(what: &str) -> Result<T, String> {
    Err(format!("TypeError: invalid {what}"))
}

/// A property of a checked object; a missing key and `undefined` are both `None`.
fn get<'a>(o: &'a Map<String, Value>, key: &str) -> Option<&'a Value> {
    o.get(key).filter(|v| !js::is_undefined(v))
}

fn obj<'a>(v: Option<&'a Value>, what: &str) -> Result<Option<&'a Map<String, Value>>, String> {
    match v.filter(|v| !js::is_undefined(v)) {
        None => Ok(None),
        Some(Value::Object(o)) => Ok(Some(o)),
        Some(_) => fail(what),
    }
}

fn string(v: &Value, what: &str) -> Result<String, String> {
    match v {
        Value::String(s) => Ok(s.clone()),
        _ => fail(what),
    }
}

fn int(v: &Value, what: &str, max: f64) -> Result<f64, String> {
    match v.as_f64() {
        Some(n) if v.is_number() && n.fract() == 0.0 && (0.0..=max).contains(&n) => Ok(n),
        _ => fail(what),
    }
}

fn boolean(v: Option<&Value>, what: &str) -> Result<Option<bool>, String> {
    match v {
        None => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => fail(what),
    }
}

fn style(v: Option<&Value>, what: &str) -> Result<Style, String> {
    match v {
        None => Ok(None),
        Some(Value::Array(a)) if a.len() == 2 => {
            Ok(Some((string(&a[0], what)?, string(&a[1], what)?)))
        }
        Some(_) => fail(what),
    }
}

fn theme(v: Option<&Value>) -> Result<Theme, String> {
    let Some(t) = obj(v, "theme")? else {
        return Ok(Theme::default());
    };
    let s = |key: &str| style(get(t, key), "theme");
    Ok(Theme {
        heading: s("heading")?,
        link: s("link")?,
        link_url: s("linkUrl")?,
        code: s("code")?,
        code_block: s("codeBlock")?,
        code_block_border: s("codeBlockBorder")?,
        quote: s("quote")?,
        quote_border: s("quoteBorder")?,
        hr: s("hr")?,
        list_bullet: s("listBullet")?,
        bold: s("bold")?,
        italic: s("italic")?,
        strikethrough: s("strikethrough")?,
        underline: s("underline")?,
        highlight_code: s("highlightCode")?,
        code_block_indent: get(t, "codeBlockIndent")
            .map(|v| string(v, "theme.codeBlockIndent"))
            .transpose()?,
    })
}

enum Step {
    Render(f64),
    SetText(String),
    Invalidate,
}

fn step(op: &Value) -> Result<Step, String> {
    let Value::Object(o) = op else {
        return fail("op");
    };
    let Some((key, v)) = o.iter().next().filter(|_| o.len() == 1) else {
        return fail("op");
    };
    match key.as_str() {
        "render" if !js::is_undefined(v) => Ok(Step::Render(int(v, "width", 100_000.0)?)),
        "setText" if !js::is_undefined(v) => Ok(Step::SetText(string(v, "setText")?)),
        "invalidate" if *v == Value::Bool(true) => Ok(Step::Invalidate),
        _ => fail("op"),
    }
}

/// Port of `lex` (`rust/markdown-wrap/wrap.ts`): the tokens `Markdown` lexes `text` into, with the reference links.
pub fn lex(text: String) -> Result<serde_json::Value, String> {
    if markdown::is_blank(&text) {
        return Ok(json!({ "tokens": [], "links": {} }));
    }
    let doc = markdown::parse(&text.replace('\t', "   "))?;
    Ok(json!({ "tokens": doc.list_json(0), "links": doc.links_json() }))
}

/// Port of `markdown` (`rust/markdown-wrap/wrap.ts`): runs `ops` on a `Markdown` component.
pub fn markdown(
    text: String,
    options: serde_json::Value,
    theme: serde_json::Value,
    ops: Vec<serde_json::Value>,
) -> Result<Vec<Vec<serde_json::Value>>, String> {
    let empty = Map::new();
    let o = obj(Some(&options), "options")?.unwrap_or(&empty);
    let padding_x = get(o, "paddingX").map_or(Ok(0.0), |v| int(v, "paddingX", 100.0))?;
    let padding_y = get(o, "paddingY").map_or(Ok(0.0), |v| int(v, "paddingY", 100.0))?;
    let text_style = match obj(get(o, "defaultTextStyle"), "defaultTextStyle")? {
        None => None,
        Some(s) => Some(TextStyle {
            color: style(get(s, "color"), "color")?,
            bg_color: style(get(s, "bgColor"), "bgColor")?,
            bold: boolean(get(s, "bold"), "bold")?.unwrap_or(false),
            italic: boolean(get(s, "italic"), "italic")?.unwrap_or(false),
            strikethrough: boolean(get(s, "strikethrough"), "strikethrough")?.unwrap_or(false),
            underline: boolean(get(s, "underline"), "underline")?.unwrap_or(false),
        }),
    };
    let transform = get(o, "transform")
        .map(|v| string(v, "transform"))
        .transpose()?;
    let hyperlinks = boolean(get(o, "hyperlinks"), "hyperlinks")?.unwrap_or(false);
    let theme = self::theme(Some(&theme))?;
    let steps = ops.iter().map(step).collect::<Result<Vec<_>, _>>()?;
    let options = Options {
        preserve_ordered_list_markers: boolean(
            get(o, "preserveOrderedListMarkers"),
            "preserveOrderedListMarkers",
        )?
        .unwrap_or(false),
        preserve_backslash_escapes: boolean(
            get(o, "preserveBackslashEscapes"),
            "preserveBackslashEscapes",
        )?
        .unwrap_or(false),
        render_latex: boolean(get(o, "renderLatex"), "renderLatex")?.unwrap_or(true),
        transform,
        hyperlinks,
    };
    let mut md = Markdown::new(text, padding_x, padding_y, theme, text_style, options);
    let mut events = Vec::new();
    for s in steps {
        match s {
            Step::Render(width) => {
                let lines = md.render(width)?;
                events.append(&mut md.events);
                events.push(vec!["render".into(), json!(lines)]);
            }
            Step::SetText(t) => md.set_text(t),
            Step::Invalidate => md.invalidate(),
        }
    }
    Ok(events)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(text: &str, width: f64) -> Vec<Value> {
        let out = markdown(
            text.into(),
            js::undefined(),
            js::undefined(),
            vec![json!({ "render": width })],
        )
        .unwrap_or_else(|e| unreachable!("{e}"));
        out[0][1].as_array().cloned().unwrap_or_default()
    }

    #[test]
    fn lexes_a_document() {
        let out =
            lex("# Hi *there*\n\n- [x] a\n- b".into()).unwrap_or_else(|e| unreachable!("{e}"));
        assert_eq!(out["tokens"][0]["type"], "heading");
        assert_eq!(out["tokens"][0]["tokens"][1]["type"], "em");
        assert_eq!(out["tokens"][2]["items"][0]["checked"], true);
    }

    #[test]
    fn renders_cjk_emphasis_and_tables() {
        assert_eq!(
            render("**中文粗体**测试", 20.0),
            vec![json!("中文粗体测试        ")]
        );
        let table = render("| a | b |\n|---|--:|\n| 1 | 2 |", 20.0);
        assert_eq!(table[0], "┌───┬───┐           ");
        assert_eq!(table.len(), 5);
    }

    #[test]
    fn rejects_bad_ops() {
        assert!(
            markdown(
                "x".into(),
                js::undefined(),
                js::undefined(),
                vec![json!({ "render": 1.5 })]
            )
            .is_err()
        );
        assert!(
            markdown(
                "x".into(),
                js::undefined(),
                js::undefined(),
                vec![json!({ "nope": 1 })]
            )
            .is_err()
        );
    }
}
