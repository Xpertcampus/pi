//! `syntax-highlight.ts`'s `renderHighlightedHtml` (highlight.js HTML to themed text) and `html.ts`'s
//! `decodeHtmlEntityAt`, over UTF-16 code units.

use std::collections::HashMap;

use super::regex::{JsRegex, Text};

/// A theme: per scope, the text a formatter puts before and after each line.
pub type Theme = HashMap<String, (Vec<u16>, Vec<u16>)>;

/// `hljs-`, `<span`, `</span>` as UTF-16.
const PREFIX: [u16; 5] = [0x68, 0x6C, 0x6A, 0x73, 0x2D];
const SPAN_OPEN: [u16; 5] = [0x3C, 0x73, 0x70, 0x61, 0x6E];
const SPAN_CLOSE: [u16; 7] = [0x3C, 0x2F, 0x73, 0x70, 0x61, 0x6E, 0x3E];

fn starts_with(s: &[u16], at: usize, prefix: &[u16]) -> bool {
    s.get(at..at + prefix.len()) == Some(prefix)
}

/// JS `\s` (WhiteSpace and LineTerminator).
fn is_js_space(u: u16) -> bool {
    matches!(u, 0x09..=0x0D | 0x20 | 0xA0 | 0x1680 | 0x2000..=0x200A | 0x2028 | 0x2029 | 0x202F | 0x205F | 0x3000 | 0xFEFF)
}

thread_local! {
    static CLASS_RE: Option<JsRegex> = JsRegex::new(&r#"\sclass\s*=\s*(?:"([^"]*)"|'([^']*)')"#.encode_utf16().collect::<Vec<_>>(), false).ok();
}

/// `getScopeFromSpanTag(tag)`.
fn scope_from_span_tag(tag: &[u16]) -> Option<String> {
    let value = CLASS_RE.with(|re| {
        let m = re.as_ref()?.exec(&Text::new(tag.to_vec()), 0)?;
        let range = m.groups[1..].iter().flatten().next()?.clone();
        Some(tag[range].to_vec())
    })?;
    value
        .split(|&u| is_js_space(u))
        .find(|class| starts_with(class, 0, &PREFIX))
        .map(|class| String::from_utf16_lossy(&class[PREFIX.len()..]))
}

/// A theme's formatter: a wrapper's `(s) => before + s + after`, or a function the theme object inherits from
/// `Object.prototype` (pi's theme is an object literal, so `theme["constructor"]` is `Object`).
enum Formatter<'t> {
    Wrap(&'t [u16], &'t [u16]),
    Inherited(&'static str),
}

const INHERITED: [&str; 12] = [
    "constructor", // recorded-literal: Object.prototype's property names, which a JS object literal inherits
    "toString",
    "toLocaleString",
    "valueOf",
    "hasOwnProperty",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "__defineGetter__",
    "__defineSetter__",
    "__lookupGetter__",
    "__lookupSetter__",
    "__proto__", // recorded-literal: Object.prototype's property names, which a JS object literal inherits
];

/// `theme[key]`, when truthy.
fn lookup<'t>(theme: &'t Theme, key: &str) -> Option<Formatter<'t>> {
    match theme.get(key) {
        Some((before, after)) => Some(Formatter::Wrap(before, after)),
        None => INHERITED
            .into_iter()
            .find(|k| *k == key)
            .map(Formatter::Inherited),
    }
}

impl Formatter<'_> {
    /// `formatter(line)`, called without a `this`.
    fn apply(&self, line: &[u16], out: &mut Vec<u16>) -> Result<(), String> {
        match self {
            Formatter::Wrap(before, after) => {
                out.extend_from_slice(before);
                out.extend_from_slice(line);
                out.extend_from_slice(after);
            }
            Formatter::Inherited("constructor") => out.extend_from_slice(line),
            Formatter::Inherited("toString") => out.extend("[object Undefined]".encode_utf16()),
            Formatter::Inherited("isPrototypeOf") => out.extend("false".encode_utf16()),
            Formatter::Inherited("__proto__") => {
                return Err("TypeError: formatter is not a function".into());
            }
            Formatter::Inherited(_) => {
                return Err("TypeError: Cannot convert undefined or null to object".into());
            }
        }
        Ok(())
    }
}

/// `getScopeFormatter(scope, theme)`.
fn scope_formatter<'t>(scope: &str, theme: &'t Theme) -> Option<Formatter<'t>> {
    if let Some(f) = lookup(theme, scope) {
        return Some(f);
    }
    for sep in ['.', '-'] {
        if let Some(i) = scope.find(sep)
            && let Some(f) = lookup(theme, &scope[..i])
        {
            return Some(f);
        }
    }
    None
}

/// `renderHighlightedHtml(html, theme)`.
pub fn render_highlighted_html(html: &[u16], theme: &Theme) -> Result<Vec<u16>, String> {
    let mut output = Vec::with_capacity(html.len());
    let mut text: Vec<u16> = Vec::new();
    let mut scopes: Vec<Option<String>> = Vec::new();
    let flush = |output: &mut Vec<u16>,
                 text: &mut Vec<u16>,
                 scopes: &[Option<String>]|
     -> Result<(), String> {
        if text.is_empty() {
            return Ok(());
        }
        let formatter = scopes
            .iter()
            .rev()
            .flatten()
            .filter(|s| !s.is_empty())
            .find_map(|s| scope_formatter(s, theme))
            .or_else(|| lookup(theme, "default").filter(|_| theme.contains_key("default")));
        match formatter {
            Some(f) => {
                for (i, line) in text.split(|&u| u == 0x0A).enumerate() {
                    if i > 0 {
                        output.push(0x0A);
                    }
                    if !line.is_empty() {
                        f.apply(line, output)?;
                    }
                }
            }
            None => output.extend_from_slice(text),
        }
        text.clear();
        Ok(())
    };
    let mut index = 0;
    while index < html.len() {
        if starts_with(html, index, &SPAN_OPEN)
            && matches!(html.get(index + 5), Some(0x3E | 0x20 | 0x09 | 0x0A | 0x0D))
            && let Some(end) = super::utf16::index_of(html, &[0x3E], index + 5)
        {
            flush(&mut output, &mut text, &scopes)?;
            scopes.push(scope_from_span_tag(&html[index..=end]));
            index = end + 1;
            continue;
        }
        if starts_with(html, index, &SPAN_CLOSE) {
            flush(&mut output, &mut text, &scopes)?;
            scopes.pop();
            index += SPAN_CLOSE.len();
            continue;
        }
        if html[index] == 0x26
            && let Some((decoded, len)) = decode_html_entity_at(html, index)
        {
            text.extend(decoded);
            index += len;
            continue;
        }
        text.push(html[index]);
        index += 1;
    }
    flush(&mut output, &mut text, &scopes)?;
    Ok(output)
}

/// `decodeHtmlEntityAt(html, index)`: the decoded text and the entity's length.
pub fn decode_html_entity_at(html: &[u16], index: usize) -> Option<(Vec<u16>, usize)> {
    let semicolon = super::utf16::index_of(html, &[0x3B], index + 1)?;
    if semicolon - index > 16 {
        return None;
    }
    let entity = String::from_utf16_lossy(&html[index + 1..semicolon]);
    let decoded = decode_html_entity(&entity)?;
    Some((decoded, semicolon - index + 1))
}

/// `decodeHtmlEntity(entity)`.
fn decode_html_entity(entity: &str) -> Option<Vec<u16>> {
    let named = match entity {
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" => "\"",
        "apos" => "'",
        _ => "",
    };
    if !named.is_empty() {
        return Some(named.encode_utf16().collect());
    }
    let n = if let Some(hex) = entity
        .strip_prefix("#x")
        .or_else(|| entity.strip_prefix("#X"))
    {
        parse_int(hex, 16)
    } else {
        parse_int(entity.strip_prefix('#')?, 10)
    };
    decode_code_point(n)
}

/// `decodeCodePoint(codePoint)`: `String.fromCodePoint` of an integer in range.
fn decode_code_point(n: f64) -> Option<Vec<u16>> {
    if n.is_nan() || n.fract() != 0.0 || !(0.0..=1_114_111.0).contains(&n) {
        return None;
    }
    let cp = n as u32;
    Some(match char::from_u32(cp) {
        Some(c) => c.encode_utf16(&mut [0; 2]).to_vec(),
        None => vec![cp as u16],
    })
}

/// `Number.parseInt(text, radix)` for radix 10 and 16.
fn parse_int(text: &str, radix: u32) -> f64 {
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut i = units.iter().take_while(|&&u| is_js_space(u)).count();
    let mut sign = 1.0;
    if let Some(&u) = units.get(i)
        && (u == u16::from(b'+') || u == u16::from(b'-'))
    {
        if u == u16::from(b'-') {
            sign = -1.0;
        }
        i += 1;
    }
    if radix == 16
        && units.get(i) == Some(&u16::from(b'0'))
        && matches!(units.get(i + 1), Some(0x78 | 0x58))
    {
        i += 2;
    }
    let digits: Vec<u32> = units[i..]
        .iter()
        .map_while(|&u| char::from_u32(u32::from(u))?.to_digit(radix))
        .collect();
    if digits.is_empty() {
        return f64::NAN;
    }
    sign * digits
        .iter()
        .fold(0.0, |acc, &d| acc * f64::from(radix) + f64::from(d))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    #[test]
    fn decodes_entities_as_html_ts() {
        for (html, want) in [
            ("&amp;", Some("&")),
            ("&#x41;", Some("A")),
            ("&#X1F600;", Some("😀")),
            ("&#65;", Some("A")),
            ("&# 65;", Some("A")),
            ("&#x0x41;", Some("A")),
            ("&#-0;", Some("\0")),
            ("&#-1;", None),
            ("&#1114112;", None),
            ("&nbsp;", None),
            ("&#;", None),
            ("&amp", None),
            ("&#0000000000000065;", None),
        ] {
            let got = decode_html_entity_at(&u(html), 0).map(|(t, _)| String::from_utf16_lossy(&t));
            assert_eq!(got.as_deref(), want, "{html}");
        }
    }

    #[test]
    fn renders_scopes_with_prefix_fallbacks() {
        let theme: Theme = [
            ("keyword".to_string(), (u("<k>"), u("</k>"))),
            ("meta".to_string(), (u("<m>"), u("</m>"))),
        ]
        .into();
        let html = u(
            "<span class=\"hljs-keyword\">if</span> <span class=\"hljs-meta-string\">a\nb</span>&lt;",
        );
        let render = |html: &[u16]| {
            String::from_utf16_lossy(&render_highlighted_html(html, &theme).unwrap_or_default())
        };
        assert_eq!(render(&html), "<k>if</k> <m>a</m>\n<m>b</m><");
        let html =
            u("<span class=\"hljs-constructor\">Ok</span><span class=\"hljs-toString\">x</span>");
        assert_eq!(render(&html), "Ok[object Undefined]");
    }
}
