//! JS RegExps as highlight.js uses them, on `regress`, plus highlight.js's regex helpers (`join`,
//! `countMatchGroups`, `escape`). Without the `u` flag V8 matches UTF-16 code units; regress's UTF-16 input turns
//! off its prefix search (several times slower), so text and patterns are matched as UTF-8 with one char per code
//! unit: each surrogate unit becomes a stand-in in unassigned plane 14 (U+E01F0 + unit - 0xD800), and a class range
//! that covers surrogates also covers their stand-ins. Match offsets are mapped back to code units.
//!
//! regress's case-insensitive matching folds a few code units V8 keeps apart: `ı` (U+0131) and `ſ` (U+017F), whose
//! uppercase is ASCII (V8's Canonicalize keeps non-ASCII apart from ASCII), and the Greek letters with a
//! iota subscript, whose uppercase is two code units (V8 leaves them unfolded). Case-insensitive regexes therefore
//! run over a copy of the text where those are replaced by `ĸ` (U+0138), which no `i` grammar regex names and which
//! folds to nothing, like them. Positions do not move, so results read the original text. The Kelvin sign
//! (U+212A) is replaced too: regress adds `k` to a case-insensitive class holding it, so `[\W]` would match `k`;
//! inside classes of case-insensitive regexes `\W` is spelled out without U+0131, U+017F and U+212A for that reason.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use regress::{Flags, Regex};

pub struct JsRegex {
    re: Regex,
    /// The same regex, matching only at index 0 (`(?<![\s\S])(?:...)`), for `startsWith`.
    anchored: Regex,
    pub ci: bool,
}

/// A match: its index, and the captures (`[0]` is the whole match), in code units.
pub struct Found {
    pub index: usize,
    pub groups: Vec<Option<Range<usize>>>,
}

fn flags(ci: bool) -> Flags {
    Flags {
        icase: ci,
        multiline: true,
        ..Flags::default()
    }
}

/// The char a code unit is matched as: itself, or a surrogate's stand-in.
fn unit_char(u: u16) -> u32 {
    if (0xD800..=0xDFFF).contains(&u) {
        0xE01F0 + u32::from(u) - 0xD800
    } else {
        u32::from(u)
    }
}

/// The value of the class atom at `i` and the index after it; `None` for class escapes such as `\w`.
fn class_atom(p: &[u16], i: usize) -> (Option<u32>, usize) {
    if p[i] != u16::from(b'\\') || i + 1 >= p.len() {
        return (Some(u32::from(p[i])), i + 1);
    }
    let hex = |from: usize, n: usize| {
        let digits = p.get(from..from + n)?;
        u32::from_str_radix(&String::from_utf16(digits).ok()?, 16).ok()
    };
    match p[i + 1] {
        b if b == u16::from(b'u') => {
            hex(i + 2, 4).map_or((Some(u32::from(b'u')), i + 2), |v| (Some(v), i + 6))
        }
        b if b == u16::from(b'x') => {
            hex(i + 2, 2).map_or((Some(u32::from(b'x')), i + 2), |v| (Some(v), i + 4))
        }
        b if b < 128 && (b as u8).is_ascii_alphanumeric() => (None, i + 2),
        b => (Some(u32::from(b)), i + 2),
    }
}

/// A pattern as regress reads it: surrogate units as their stand-ins, and every class range that covers surrogates
/// extended by the stand-ins of the surrogates it covers.
fn pattern(p: &[u16]) -> Vec<u32> {
    let mut out = Vec::with_capacity(p.len());
    let (mut i, mut in_class) = (0, false);
    while i < p.len() {
        let u = p[i];
        if !in_class {
            // shortcut: a `\uD800`-style escape outside a class is left as is (no grammar has one); map it if one appears
            if u == u16::from(b'\\') && i + 1 < p.len() {
                out.extend([u32::from(u), unit_char(p[i + 1])]);
                i += 2;
                continue;
            }
            in_class = u == u16::from(b'[');
            out.push(unit_char(u));
            i += 1;
            if in_class && p.get(i) == Some(&u16::from(b'^')) {
                out.push(u32::from(b'^'));
                i += 1;
            }
            continue;
        }
        if u == u16::from(b']') {
            in_class = false;
            out.push(u32::from(u));
            i += 1;
            continue;
        }
        let (lo, next) = class_atom(p, i);
        let range = (p.get(next) == Some(&u16::from(b'-'))
            && next + 1 < p.len()
            && p[next + 1] != u16::from(b']'))
        .then(|| class_atom(p, next + 1))
        .filter(|(hi, _)| lo.is_some() && hi.is_some());
        let end = range.map_or(next, |(_, end)| end);
        match (lo, range.and_then(|(hi, _)| hi)) {
            (Some(lo), Some(hi)) if lo <= 0xDFFF && hi >= 0xD800 => {
                out.extend(p[i..end].iter().map(|&u| u32::from(u)));
                // `[a-b]` from code points: a surrogate's own `\uD800` escape would not match its stand-in
                out.extend([
                    unit_char(lo.max(0xD800) as u16),
                    u32::from(b'-'),
                    unit_char(hi.min(0xDFFF) as u16),
                ]);
            }
            (Some(v), None) if (0xD800..=0xDFFF).contains(&v) && end == next => {
                out.push(unit_char(v as u16))
            }
            _ => out.extend(p[i..end].iter().map(|&u| unit_char(u))),
        }
        i = end;
    }
    out
}

fn compile(units: &[u16], ci: bool) -> Result<Regex, String> {
    Regex::from_unicode(pattern(units).into_iter(), flags(ci))
        .map_err(|e| format!("SyntaxError: Invalid regular expression: {e}"))
}

impl JsRegex {
    /// `new RegExp(source, "m" + (ci ? "i" : ""))`.
    pub fn new(source: &[u16], ci: bool) -> Result<JsRegex, String> {
        let spelled;
        let source = if ci {
            spelled = spell_class_non_word(source);
            &spelled[..]
        } else {
            source
        };
        let re = compile(source, ci)?;
        let anchored: Vec<u16> = "(?<![\\s\\S])(?:"
            .encode_utf16()
            .chain(source.iter().copied())
            .chain([u16::from(b')')])
            .collect();
        Ok(JsRegex {
            re,
            anchored: compile(&anchored, ci)?,
            ci,
        })
    }

    /// `exec` with `lastIndex = start` (a `g` regex): the first match at or after `start`.
    pub fn exec(&self, text: &Text, start: usize) -> Option<Found> {
        let view = text.for_regex(self.ci);
        let from = *view.offsets.get(start)?;
        let m = self.re.find_from(&view.text, from as usize).next()?;
        let mut groups = Vec::with_capacity(m.captures.len() + 1);
        groups.push(Some(view.units(&m.range)));
        groups.extend(m.captures.iter().map(|c| c.as_ref().map(|r| view.units(r))));
        Some(Found {
            index: view.unit(m.range.start),
            groups,
        })
    }

    /// `startsWith(re, text.substr(start))`: whether the regex matches the text from `start` on at its index 0.
    pub fn matches_at_start(&self, text: &Text, start: usize) -> bool {
        let view = text.for_regex(self.ci);
        let from = view.offsets[start.min(view.offsets.len() - 1)] as usize;
        self.anchored
            .find_from(&view.text[from..], 0)
            .next()
            .is_some()
    }
}

/// `\W` inside character classes as ranges, leaving out the code units whose regress case folding reaches ASCII.
fn spell_class_non_word(source: &[u16]) -> Vec<u16> {
    const NON_WORD: &str = "\\x00-\\x2F\\x3A-\\x40\\x5B-\\x5E\\x60\\x7B-\\u0130\\u0132-\\u017E\\u0180-\\u2129\\u212B-\\uFFFF";
    let (mut out, mut in_class, mut i) = (Vec::with_capacity(source.len()), false, 0);
    while i < source.len() {
        let u = source[i];
        if u == u16::from(b'\\') && i + 1 < source.len() {
            if in_class && source[i + 1] == u16::from(b'W') {
                out.extend(NON_WORD.encode_utf16());
            } else {
                out.extend_from_slice(&source[i..i + 2]);
            }
            i += 2;
            continue;
        }
        if u == u16::from(b'[') {
            in_class = true;
        } else if u == u16::from(b']') {
            in_class = false;
        }
        out.push(u);
        i += 1;
    }
    out
}

/// Code units as regress matches them: one char per unit, and the byte offset of each unit (plus the end).
struct View {
    text: String,
    offsets: Vec<u32>,
}

impl View {
    fn new(units: &[u16]) -> View {
        let mut text = String::with_capacity(units.len());
        let mut offsets = Vec::with_capacity(units.len() + 1);
        for &u in units {
            offsets.push(text.len() as u32);
            // INFALLIBLE: `unit_char` is a BMP non-surrogate or a plane-14 code point
            text.push(char::from_u32(unit_char(u)).unwrap_or('\u{FFFD}'));
        }
        offsets.push(text.len() as u32);
        View { text, offsets }
    }

    fn unit(&self, byte: usize) -> usize {
        self.offsets.partition_point(|&o| (o as usize) < byte)
    }

    fn units(&self, r: &Range<usize>) -> Range<usize> {
        self.unit(r.start)..self.unit(r.end)
    }
}

/// A string as regexes read it: the code units, and for case-insensitive regexes the copy described above.
pub struct Text {
    pub units: Vec<u16>,
    view: View,
    folded: Option<View>,
}

fn unfoldable(u: u16) -> bool {
    matches!(
        u,
        0x0131 | 0x017F | 0x212A | 0x1F80
            ..=0x1FAF | 0x1FB3 | 0x1FBC | 0x1FC3 | 0x1FCC | 0x1FF3 | 0x1FFC
    )
}

impl Text {
    pub fn new(units: Vec<u16>) -> Text {
        let folded = units.iter().any(|&u| unfoldable(u)).then(|| {
            let f: Vec<u16> = units
                .iter()
                .map(|&u| if unfoldable(u) { 0x0138 } else { u })
                .collect();
            View::new(&f)
        });
        Text {
            view: View::new(&units),
            units,
            folded,
        }
    }

    fn for_regex(&self, ci: bool) -> &View {
        match &self.folded {
            Some(f) if ci => f,
            _ => &self.view,
        }
    }
}

thread_local! {
    static GROUPS: RefCell<HashMap<Rc<str>, usize>> = RefCell::new(HashMap::new());
    static BACKREF: Option<Regex> = Regex::new(r"\[(?:[^\\\]]|\\.)*\]|\(\??|\\([1-9][0-9]*)|\\.").ok();
}

/// `countMatchGroups(re)`: the number of capture groups in `source`.
pub fn count_match_groups(source: &Rc<str>) -> Result<usize, String> {
    if let Some(n) = GROUPS.with(|g| g.borrow().get(source).copied()) {
        return Ok(n);
    }
    let re = compile(
        &format!("{source}|").encode_utf16().collect::<Vec<_>>(),
        false,
    )?;
    let n = re.find_from("", 0).next().map_or(0, |m| m.captures.len());
    GROUPS.with(|g| g.borrow_mut().insert(source.clone(), n));
    Ok(n)
}

/// `join(regexps)`: each source in its own group, joined by `|`, with backreferences renumbered.
pub fn join(sources: &[&str]) -> Result<Vec<u16>, String> {
    BACKREF.with(|backref| {
        let backref = backref.as_ref().ok_or("SyntaxError: BACKREF_RE")?;
        let mut num_captures = 0;
        let mut out = String::new();
        for (i, source) in sources.iter().enumerate() {
            if i > 0 {
                out.push('|');
            }
            out.push('(');
            num_captures += 1;
            let offset = num_captures;
            let mut re: &str = source;
            while !re.is_empty() {
                let Some(m) = backref.find(re) else {
                    out.push_str(re);
                    break;
                };
                out.push_str(&re[..m.range.start]);
                let matched = &re[m.range.clone()];
                if matched.starts_with('\\')
                    && let Some(Some(group)) = m.captures.first()
                {
                    let n: usize = re[group.clone()].parse().unwrap_or(0);
                    out.push('\\');
                    out.push_str(&(n + offset).to_string());
                } else {
                    if matched == "(" {
                        num_captures += 1;
                    }
                    out.push_str(matched);
                }
                re = &re[m.range.end..];
            }
            out.push(')');
        }
        Ok(out.encode_utf16().collect())
    })
}
/// highlight.js's `escape(value)`: the RegExp matching `value` literally (flag `m`).
pub fn escape(value: &[u16]) -> Result<JsRegex, String> {
    let mut source = Vec::with_capacity(value.len() * 2);
    for &u in value {
        if u < 128 && b"-/\\^$*+?.()|[]{}".contains(&(u as u8)) {
            source.push(u16::from(b'\\'));
        }
        source.push(u);
    }
    JsRegex::new(&source, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exec(source: &str, text: &[u16]) -> Option<Range<usize>> {
        let re = JsRegex::new(&source.encode_utf16().collect::<Vec<_>>(), false).ok()?;
        re.exec(&Text::new(text.to_vec()), 0)?.groups[0].clone()
    }

    #[test]
    fn code_units_as_v8_matches_them() {
        let emoji: Vec<u16> = "a😀b".encode_utf16().collect();
        // a class range over surrogates covers each half of a pair, and offsets are code units
        assert_eq!(exec(r"[¡-￿]+", &emoji), Some(1..3));
        assert_eq!(exec(r"[^¡-￿]", &emoji[1..]), Some(2..3));
        // `.` matches one code unit, lone or paired
        assert_eq!(exec(r"\..", &[0x2E, 0xD800, 0x61]), Some(0..2));
        assert_eq!(exec("a.b", &emoji), None);
        // `[^-x]` is a negated class, not a range from `^`
        assert_eq!(
            exec("[^-x]", &"-x_".encode_utf16().collect::<Vec<_>>()),
            Some(2..3)
        );
    }
}
