//! `marked` 18.0.11's `Lexer.ts`, `Tokenizer.ts` and `helpers.ts`, as markdown.ts configures them: GFM, the
//! `MarkdownTokenizer` overrides of `url` and `del`, `marked-cjk-friendly`'s `emStrong`, and the LaTeX block and inline
//! extensions (markdown.ts lines 1-245).
//!
//! Tokens live in an arena: marked fills a token's `tokens` array after creating it (the inline queue) and edits tokens
//! in place, so tokens and token arrays are indices here. Offsets are UTF-8 bytes; where marked cuts a string at a length
//! taken from another string, the cut is made in UTF-16 units (`slice_units`).

use serde_json::{Map, Value, json};

use super::rules::{BULLETS, CJK_RULES, Caps, RULES, Re, indent_index};
use super::utils::is_js_space;
use std::sync::LazyLock;

pub type Id = usize;
pub type L = usize;

/// Which object literal created a token: it decides which fields it has and their order.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Shape {
    /// `type, raw` (space, hr, br).
    #[default]
    Bare,
    /// `type, raw, codeBlockStyle, text`.
    CodeIndented,
    /// `type, raw, lang, text`.
    CodeFenced,
    /// `type, raw, depth, text, tokens`.
    Heading,
    /// `type, raw, tokens, text`.
    Blockquote,
    /// `type, raw, ordered, start, loose, items`.
    List,
    /// `type, raw, task, loose, text, tokens[, checked]`.
    ListItem,
    /// `type, raw, checked`.
    Checkbox,
    /// `type, block, raw, pre, text`.
    HtmlBlock,
    /// `type, tag, raw, href, title`.
    Def,
    /// `type, raw, header, align, rows`.
    Table,
    /// `type, raw, text, tokens` (paragraph, text, em, strong, del).
    Block,
    /// `type, raw, text` (escape, codespan, reflink fallback text).
    Plain,
    /// `type, raw, inLink, inRawBlock, block, text`.
    HtmlInline,
    /// `type, raw, href, title, text, tokens`.
    Link,
    /// `type, raw, text, href, tokens`.
    AutoLink,
    /// `type, raw, text, escaped`.
    InlineText,
    /// `type, raw, text[, pending]`.
    Latex,
}

#[derive(Clone, Default)]
pub struct Cell {
    pub text: String,
    pub tokens: L,
    pub header: bool,
    pub align: Option<&'static str>,
}

#[derive(Clone, Default)]
pub struct Tok {
    pub ty: &'static str,
    pub shape: Shape,
    pub raw: String,
    pub text: String,
    pub tokens: Option<L>,
    pub depth: usize,
    pub lang: String,
    pub escaped: bool,
    pub pre: bool,
    pub in_link: bool,
    pub in_raw_block: bool,
    pub tag: String,
    pub href: String,
    pub title: Option<String>,
    pub ordered: bool,
    pub start: Option<u32>,
    pub loose: bool,
    pub items: Vec<Id>,
    pub task: bool,
    pub checked: Option<bool>,
    pub header: Vec<Cell>,
    pub align: Vec<Option<&'static str>>,
    pub rows: Vec<Vec<Cell>>,
    pub pending: bool,
}

impl Tok {
    fn new(ty: &'static str, shape: Shape, raw: impl Into<String>) -> Tok {
        Tok {
            ty,
            shape,
            raw: raw.into(),
            ..Tok::default()
        }
    }

    fn with_text(mut self, text: impl Into<String>) -> Tok {
        self.text = text.into();
        self
    }

    /// Whether the token has a string `text` field.
    pub fn has_text(&self) -> bool {
        !matches!(
            self.shape,
            Shape::Bare | Shape::List | Shape::Checkbox | Shape::Def | Shape::Table
        )
    }
}

/// A lexed document: the token arena, the top-level list and `tokens.links`.
#[derive(Default)]
pub struct Lexer {
    pub toks: Vec<Tok>,
    pub lists: Vec<Vec<Id>>,
    /// `tokens.links` in insertion order: tag, href, title.
    pub links: Vec<(String, String, Option<String>)>,
    queue: Vec<(String, L)>,
    in_link: bool,
    in_raw_block: bool,
    link_emitted: bool,
    top: bool,
    pub error: Option<String>,
}

// ---- JS string helpers ------------------------------------------------------------------------

pub fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_space)
}

pub fn js_trim_end(s: &str) -> &str {
    s.trim_end_matches(is_js_space)
}

/// The UTF-16 length of `s`.
pub fn units(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// `s.slice(start, end)` in UTF-16 units, both already clamped to `0..=units(s)`. A cut inside a surrogate pair
/// becomes U+FFFD.
pub fn slice_units(s: &str, start: usize, end: usize) -> String {
    if s.is_ascii() {
        return s.get(start..end.max(start)).unwrap_or("").to_string();
    }
    let u: Vec<u16> = s.encode_utf16().collect();
    String::from_utf16_lossy(u.get(start..end.max(start)).unwrap_or(&[]))
}

/// `s.slice(n)` in UTF-16 units.
fn slice_from_units(s: &str, n: usize) -> String {
    slice_units(s, n.min(units(s)), units(s))
}

/// helpers.ts `rtrim(str, c)`.
fn rtrim(s: &str, c: char) -> &str {
    s.trim_end_matches(c)
}

/// The prefix of `s` before its first `\n` (`s.split('\n', 1)[0]`).
fn first_line(s: &str) -> &str {
    s.split('\n').next().unwrap_or("")
}

/// `s.substring(n)` for a byte count taken from a prefix of `s`.
fn after(s: &str, n: usize) -> &str {
    s.get(n.min(s.len())..).unwrap_or("")
}

/// helpers.ts `trimTrailingBlankLines`.
fn trim_trailing_blank_lines(s: &str) -> String {
    let lines: Vec<&str> = s.split('\n').collect();
    let mut end = lines.len() as i64 - 1;
    while end >= 0 && RULES.other.blank_line.test(lines[end as usize]) {
        end -= 1;
    }
    if lines.len() as i64 - end <= 2 {
        return s.to_string();
    }
    lines[..(end + 1) as usize].join("\n")
}

/// helpers.ts `splitCells`.
fn split_cells(table_row: &str, count: Option<usize>) -> Vec<String> {
    let bytes = table_row.as_bytes();
    let mut row = String::with_capacity(table_row.len() + 8);
    let mut last = 0;
    for (offset, _) in table_row.match_indices('|') {
        row.push_str(&table_row[last..offset]);
        let mut escaped = false;
        let mut curr = offset;
        while curr > 0 && bytes[curr - 1] == b'\\' {
            curr -= 1;
            escaped = !escaped;
        }
        row.push_str(if escaped { "|" } else { " |" });
        last = offset + 1;
    }
    row.push_str(&table_row[last..]);
    let mut cells: Vec<String> = RULES
        .other
        .split_pipe
        .split(&row)
        .into_iter()
        .map(str::to_string)
        .collect();
    if js_trim(&cells[0]).is_empty() {
        cells.remove(0);
    }
    if cells.last().is_some_and(|c| js_trim(c).is_empty()) {
        cells.pop();
    }
    if let Some(count) = count.filter(|&c| c > 0) {
        if cells.len() > count {
            cells.truncate(count);
        } else {
            while cells.len() < count {
                cells.push(String::new());
            }
        }
    }
    cells
        .iter()
        .map(|c| js_trim(c).replace("\\|", "|"))
        .collect()
}

/// helpers.ts `findClosingBracket(str, '()')`, as a byte index; -1 and -2 as in marked.
fn find_closing_bracket(s: &str) -> i64 {
    if !s.contains(')') {
        return -1;
    }
    let b = s.as_bytes();
    let mut level = 0;
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 1,
            b'(' => level += 1,
            b')' => {
                level -= 1;
                if level < 0 {
                    return i as i64;
                }
            }
            _ => {}
        }
        i += 1;
    }
    if level > 0 { -2 } else { -1 }
}

/// helpers.ts `expandTabs`.
fn expand_tabs(line: &str, indent: usize) -> String {
    let mut col = indent;
    let mut out = String::with_capacity(line.len());
    for c in line.chars() {
        if c == '\t' {
            let added = 4 - (col % 4);
            out.push_str(&" ".repeat(added));
            col += added;
        } else {
            out.push(c);
            col += 1;
        }
    }
    out
}

/// `s.search(/[^ ]/)`.
fn non_space(s: &str) -> i64 {
    s.find(|c| c != ' ').map_or(-1, |i| i as i64)
}

/// Tokenizer.ts `indentCodeCompensation`.
fn indent_code_compensation(raw: &str, text: &str) -> String {
    let Some(m) = RULES.other.indent_code_compensation.exec(raw) else {
        return text.to_string();
    };
    let indent = units(m.s(1));
    text.split('\n')
        .map(|node| match RULES.other.beginning_space.exec(node) {
            Some(n) if units(n.all()) >= indent => slice_from_units(node, indent),
            _ => node.to_string(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

// ---- markdown.ts LaTeX extensions -----------------------------------------------------------------

struct LatexRules {
    pending_math: Re,
    dollar_space: Re,
    ends_space: Re,
    starts_digit: Re,
    upper_ident: Re,
    ident: Re,
    table_delimiter_row: Re,
    dollar: Re,
    bracket: Re,
    pending_bracket: Re,
    pending_dollar: Re,
    block_start: Re,
    strict_strikethrough: Re,
    cjk_punctuation: Re,
}

static MD: LazyLock<LatexRules> = LazyLock::new(|| LatexRules {
    pending_math: Re::new(r"\\[A-Za-z]+|[_^=+*/<>()[\]|±≤≥≠≈∈→⇒∞∫∑√-]", ""),
    dollar_space: Re::new(r"^\$\s", ""),
    ends_space: Re::new(r"\s$", ""),
    starts_digit: Re::new(r"^\d", ""),
    upper_ident: Re::new(r"^[A-Z_][A-Z0-9_]*(?:[^A-Za-z0-9_\s])?$", ""),
    ident: Re::new(r"^[A-Za-z_][A-Za-z0-9_]*", ""),
    table_delimiter_row: Re::new(
        r"^ {0,3}\|?[ \t]*:?-+:?[ \t]*(?:\|[ \t]*:?-+:?[ \t]*)*\|?[ \t]*$",
        "",
    ),
    dollar: Re::new(r"^ {0,3}\$\$[ \t]*(?:\n)?([\s\S]*?)\$\$[ \t]*(?:\n|$)", ""),
    bracket: Re::new(r"^ {0,3}\\\[[ \t]*(?:\n)?([\s\S]*?)\\\][ \t]*(?:\n|$)", ""),
    pending_bracket: Re::new(r"^ {0,3}\\\[[ \t]*(?:\n)?([\s\S]*)$", ""),
    pending_dollar: Re::new(r"^ {0,3}\$\$[ \t]*(?:\n)?([\s\S]*)$", ""),
    block_start: Re::new(r"(?:^|\n) {0,3}(?:\$\$|\\\[)", ""),
    strict_strikethrough: Re::new(
        r"^(~~)(?=[^\s~])((?:\\.|[^\\])*?(?:\\.|[^\s~\\]))\1(?=[^~]|$)",
        "",
    ),
    // utils.ts `cjkPunctuationRegex`.
    cjk_punctuation: Re::new(
        r"(?:(?=\p{Punctuation})[\p{Script_Extensions=Han}\p{Script_Extensions=Hiragana}\p{Script_Extensions=Katakana}\p{Script_Extensions=Hangul}\p{Script_Extensions=Bopomofo}]|[，．：；！？（）［］｛｝“”‘’…—])",
        "u",
    ),
});

fn is_escaped(source: &str, index: usize) -> bool {
    source.as_bytes()[..index]
        .iter()
        .rev()
        .take_while(|&&b| b == b'\\')
        .count()
        % 2
        == 1
}

fn find_closing_delimiter(source: &str, closing: &str, start: usize) -> Option<usize> {
    let mut index = source.get(start..)?.find(closing).map(|i| i + start);
    while let Some(i) = index.filter(|&i| is_escaped(source, i)) {
        let from = i + closing.len();
        index = source
            .get(from..)
            .and_then(|s| s.find(closing))
            .map(|j| j + from);
    }
    index
}

fn looks_like_pending_dollar_math(source: &str) -> bool {
    MD.pending_math.test(source)
}

fn latex_token(ty: &'static str, raw: &str, text: &str, pending: bool) -> Tok {
    let mut t = Tok::new(ty, Shape::Latex, raw).with_text(text);
    t.pending = pending;
    t
}

fn tokenize_inline_latex(source: &str) -> Option<Tok> {
    let (opening, closing) = if source.starts_with("$$") {
        ("$$", "$$")
    } else if source.starts_with("\\(") {
        ("\\(", "\\)")
    } else if source.starts_with("\\[") {
        ("\\[", "\\]")
    } else if source.starts_with('$') && !MD.dollar_space.test(source) {
        ("$", "$")
    } else {
        return None;
    };
    let closing_index = find_closing_delimiter(source, closing, opening.len());
    if let Some(ci) = closing_index
        && opening == "$"
    {
        let inner = &source[opening.len()..ci];
        let rest = &source[ci + 1..];
        if MD.ends_space.test(inner)
            || MD.starts_digit.test(rest)
            || (MD.upper_ident.test(inner) && MD.ident.test(rest))
            || inner.contains('`')
        {
            return None;
        }
    }
    let Some(ci) = closing_index else {
        let pending = &source[opening.len()..];
        if opening.starts_with('\\')
            || (!MD.starts_digit.test(pending)
                && !pending.contains('\n')
                && looks_like_pending_dollar_math(pending))
        {
            return Some(latex_token("latex", source, pending, true));
        }
        return None;
    };
    let text = &source[opening.len()..ci];
    if text.is_empty() || text.contains('\n') {
        return None;
    }
    Some(latex_token(
        "latex",
        &source[..ci + closing.len()],
        text,
        false,
    ))
}

fn contains_table_start(source: &str) -> bool {
    let lines: Vec<&str> = source.split('\n').collect();
    (0..lines.len().saturating_sub(1)).any(|i| {
        let delimiter_row = lines[i + 1];
        (delimiter_row.contains('|') || lines[i].contains('|'))
            && MD.table_delimiter_row.test(delimiter_row)
    })
}

fn tokenize_block_latex(source: &str) -> Option<Tok> {
    let l = &*MD;
    for re in [&l.dollar, &l.bracket] {
        if let Some(m) = re.exec(source)
            && m.has(1)
            && !contains_table_start(m.s(1))
        {
            return Some(latex_token("latexBlock", m.all(), js_trim(m.s(1)), false));
        }
    }
    if let Some(m) = l.pending_bracket.exec(source)
        && m.has(1)
        && !contains_table_start(m.s(1))
    {
        return Some(latex_token("latexBlock", m.all(), m.s(1), true));
    }
    if let Some(m) = l.pending_dollar.exec(source)
        && m.has(1)
        && looks_like_pending_dollar_math(m.s(1))
        && !contains_table_start(m.s(1))
    {
        return Some(latex_token("latexBlock", m.all(), m.s(1), true));
    }
    None
}

fn latex_block_start(source: &str) -> Option<usize> {
    MD.block_start
        .exec(source)
        .map(|m| m.index() + usize::from(m.all().starts_with('\n')))
}

fn latex_inline_start(source: &str) -> Option<usize> {
    [source.find('$'), source.find("\\("), source.find("\\[")]
        .into_iter()
        .flatten()
        .min()
}

/// The lexer's `cutSrc`: `src` clipped where an extension's `start` (run on `src.slice(1)`) says one begins.
fn cut_src(src: &str, start: fn(&str) -> Option<usize>) -> &str {
    let Some(first) = src.chars().next() else {
        return src;
    };
    let rest = &src[first.len_utf8()..];
    let cut = if first.len_utf16() == 2 {
        // `src.slice(1)` starts with a lone low surrogate: one unit that matches nothing.
        let temp = format!("\u{FFFF}{rest}");
        start(&temp).map(|i| i + 1)
    } else {
        start(rest).map(|i| i + first.len_utf8())
    };
    match cut {
        Some(c) if c < src.len() => src.get(..c).unwrap_or(src),
        _ => src,
    }
}

// ---- marked-cjk-friendly ----------------------------------------------------------------------------

/// `prevChar` as marked passes it: the last UTF-16 unit of the previous text. An astral character's lone low surrogate
/// matches none of the classes it is tested against, so it stands as U+E000.
fn last_unit(s: &str) -> Option<char> {
    s.chars()
        .next_back()
        .map(|c| if c.len_utf16() == 2 { '\u{E000}' } else { c })
}

fn cjk_test(c: char) -> bool {
    let mut b = [0; 4];
    CJK_RULES.test.test(c.encode_utf8(&mut b))
}

fn char_test(re: &Re, c: Option<char>) -> bool {
    let mut b = [0; 4];
    c.is_some_and(|c| re.test(c.encode_utf8(&mut b)))
}

fn is_prev_char_cjk(prev_char: Option<char>, masked_src: &str, src: &str) -> bool {
    let mut prev_is_cjk = char_test(&CJK_RULES.punctuation, prev_char);
    if !prev_is_cjk && prev_char.is_some() {
        let prev_idx = masked_src.len() - src.len();
        let mut before = masked_src[..prev_idx].chars().rev();
        if let Some(mut c) = before.next() {
            if ('\u{FE00}'..='\u{FE0E}').contains(&c)
                && let Some(p) = before.next()
            {
                c = p;
            }
            prev_is_cjk = if c.len_utf16() == 2 {
                ('\u{E0100}'..='\u{E01EF}').contains(&c) || cjk_test(c)
            } else {
                cjk_test(c)
            };
        }
    }
    prev_is_cjk
}

fn is_cjk_adjacent_to_delimiter(m: &Caps<'_>, clipped: &str) -> bool {
    if !(m.has(1) || m.has(2) || m.has(3) || m.has(4)) {
        return false;
    }
    let before = m.all().chars().next();
    let after = clipped[m.end()..].chars().next();
    before.is_some_and(cjk_test) || after.is_some_and(cjk_test)
}

// ---- the lexer ----------------------------------------------------------------------------------

impl Lexer {
    fn new() -> Lexer {
        Lexer {
            lists: vec![Vec::new()],
            top: true,
            ..Lexer::default()
        }
    }

    /// `markdownParser.lexer(src)`; the top-level list is list 0.
    pub fn lex(src: &str) -> Lexer {
        let mut lexer = Lexer::new();
        let src = RULES
            .other
            .carriage_return
            .replace_all(src, |_| "\n".into());
        lexer.block_tokens(&src, 0, false);
        let queue = std::mem::take(&mut lexer.queue);
        for (src, tokens) in queue {
            if lexer.error.is_some() {
                break;
            }
            lexer.inline_tokens(&src, tokens);
        }
        lexer
    }

    fn new_list(&mut self) -> L {
        self.lists.push(Vec::new());
        self.lists.len() - 1
    }

    fn add(&mut self, t: Tok) -> Id {
        self.toks.push(t);
        self.toks.len() - 1
    }

    fn push(&mut self, list: L, t: Tok) -> Id {
        let id = self.add(t);
        self.lists[list].push(id);
        id
    }

    fn last(&self, list: L) -> Option<Id> {
        self.lists[list].last().copied()
    }

    fn infinite_loop_error(&mut self, src: &str) {
        let byte = src.encode_utf16().next().unwrap_or(0);
        self.error = Some(format!("Error: Infinite loop on byte: {byte}"));
    }

    /// `this.inlineQueue.at(-1)!.src = text`.
    fn set_queue_last(&mut self, text: String) {
        match self.queue.last_mut() {
            Some(q) => q.0 = text,
            None => {
                self.error =
                    Some("TypeError: Cannot set properties of undefined (setting 'src')".into())
            }
        }
    }

    fn inline(&mut self, src: &str) -> L {
        let l = self.new_list();
        self.queue.push((src.to_string(), l));
        l
    }

    /// Appends a merged block's raw and text to the last token, as the lexer does for continuations.
    fn merge_into_last(&mut self, last: Id, raw: &str, text: &str) {
        let t = &mut self.toks[last];
        if !t.raw.ends_with('\n') {
            t.raw.push('\n');
        }
        t.raw.push_str(raw);
        t.text.push('\n');
        t.text.push_str(text);
    }

    fn block_tokens(&mut self, src: &str, tokens: L, mut last_paragraph_clipped: bool) -> L {
        let mut src = src;
        let mut src_length = usize::MAX;
        while !src.is_empty() {
            if self.error.is_some() {
                break;
            }
            if src.len() < src_length {
                src_length = src.len();
            } else {
                self.infinite_loop_error(src);
                break;
            }

            if let Some(t) = tokenize_block_latex(src) {
                src = after(src, t.raw.len());
                self.push(tokens, t);
                continue;
            }

            if let Some(t) = self.space(src) {
                src = after(src, t.raw.len());
                match self.last(tokens) {
                    Some(last) if t.raw.len() == 1 => self.toks[last].raw.push('\n'),
                    _ => {
                        self.push(tokens, t);
                    }
                }
                continue;
            }

            if let Some(t) = self.code(src) {
                src = after(src, t.raw.len());
                match self.last(tokens) {
                    Some(last) if matches!(self.toks[last].ty, "paragraph" | "text") => {
                        self.merge_into_last(last, &t.raw, &t.text);
                        let text = self.toks[last].text.clone();
                        self.set_queue_last(text);
                    }
                    _ => {
                        self.push(tokens, t);
                    }
                }
                continue;
            }

            if let Some(t) = self.fences(src) {
                src = after(src, t.raw.len());
                self.push(tokens, t);
                continue;
            }
            if let Some(t) = self.heading(src) {
                src = after(src, t.raw.len());
                self.push(tokens, t);
                continue;
            }
            if let Some(t) = self.hr(src) {
                src = after(src, t.raw.len());
                self.push(tokens, t);
                continue;
            }
            if let Some(id) = self.blockquote(src) {
                src = after(src, self.toks[id].raw.len());
                self.lists[tokens].push(id);
                continue;
            }
            if let Some(id) = self.list(src) {
                src = after(src, self.toks[id].raw.len());
                self.lists[tokens].push(id);
                continue;
            }
            if let Some(t) = self.html(src) {
                src = after(src, t.raw.len());
                self.push(tokens, t);
                continue;
            }

            if let Some(t) = self.def(src) {
                src = after(src, t.raw.len());
                match self.last(tokens) {
                    Some(last) if matches!(self.toks[last].ty, "paragraph" | "text") => {
                        self.merge_into_last(last, &t.raw, &t.raw);
                        let text = self.toks[last].text.clone();
                        self.set_queue_last(text);
                    }
                    _ => {
                        if !self.links.iter().any(|l| l.0 == t.tag) {
                            self.links
                                .push((t.tag.clone(), t.href.clone(), t.title.clone()));
                            self.push(tokens, t);
                        }
                    }
                }
                continue;
            }

            if let Some(t) = self.table(src) {
                src = after(src, t.raw.len());
                self.push(tokens, t);
                continue;
            }
            if let Some(t) = self.lheading(src) {
                src = after(src, t.raw.len());
                self.push(tokens, t);
                continue;
            }

            let cut = cut_src(src, latex_block_start);
            if self.top
                && let Some(t) = self.paragraph(cut)
            {
                match self.last(tokens) {
                    Some(last) if last_paragraph_clipped && self.toks[last].ty == "paragraph" => {
                        self.merge_into_last(last, &t.raw, &t.text);
                        self.queue.pop();
                        let text = self.toks[last].text.clone();
                        self.set_queue_last(text);
                    }
                    _ => {
                        self.push(tokens, t.clone());
                    }
                }
                last_paragraph_clipped = cut.len() != src.len();
                src = after(src, t.raw.len());
                continue;
            }

            if let Some(t) = self.text(src) {
                src = after(src, t.raw.len());
                match self.last(tokens) {
                    Some(last) if self.toks[last].ty == "text" => {
                        self.merge_into_last(last, &t.raw, &t.text);
                        self.queue.pop();
                        let text = self.toks[last].text.clone();
                        self.set_queue_last(text);
                    }
                    _ => {
                        self.push(tokens, t);
                    }
                }
                continue;
            }

            if !src.is_empty() {
                self.infinite_loop_error(src);
                break;
            }
        }
        self.top = true;
        tokens
    }

    /// Lexer.ts `linkInText`.
    fn link_in_text(&self, text: &str) -> bool {
        if !text.contains('[') {
            return false;
        }
        let inline = &RULES.inline;
        for m in inline.block_skip.exec_all(text) {
            if inline.link.test(m.all()) && !text[..m.index()].ends_with('!') {
                return true;
            }
        }
        for m in inline.reflink_search.exec_all(text) {
            let match0 = m.all();
            let ref_start = match0.rfind('[').unwrap_or(0);
            if match0.starts_with('!') || !self.has_link(&match0[ref_start + 1..match0.len() - 1]) {
                continue;
            }
            if ref_start > 1 && self.link_in_text(&match0[1..ref_start - 1]) {
                continue;
            }
            return true;
        }
        false
    }

    fn has_link(&self, tag: &str) -> bool {
        self.links.iter().any(|l| l.0 == tag)
    }

    fn mask_reflink(&self, match0: &str) -> String {
        let ref_start = match0.rfind('[').unwrap_or(0);
        if !self.has_link(&match0[ref_start + 1..match0.len() - 1]) {
            return match0.to_string();
        }
        if ref_start > 1 && !match0.starts_with('!') {
            let text = &match0[1..ref_start - 1];
            if self.link_in_text(text) {
                let inner = RULES
                    .inline
                    .reflink_search
                    .replace_all(text, |c| self.mask_reflink(c.all()));
                return format!("[{inner}][{}]", "a".repeat(match0.len() - ref_start - 2));
            }
        }
        format!("[{}]", "a".repeat(match0.len() - 2))
    }

    fn inline_tokens(&mut self, src: &str, tokens: L) -> L {
        let inline = &RULES.inline;
        // Masks keep byte lengths, so `maskedSrc` lines up with `src` by its end, as in marked.
        let mut masked = src.to_string();
        if src.contains('[') {
            masked = inline
                .reflink_search
                .replace_all(&masked, |c| self.mask_reflink(c.all()));
        }
        masked = inline
            .any_punctuation
            .replace_all(&masked, |c| "+".repeat(c.all().len()));
        masked = inline
            .block_skip
            .replace_all(&masked, |c| format!("[{}]", "a".repeat(c.all().len() - 2)));

        let mut src = src;
        let mut keep_prev_char = false;
        let mut prev_char: Option<char> = None;
        let mut src_length = usize::MAX;
        while !src.is_empty() {
            if self.error.is_some() {
                break;
            }
            if src.len() < src_length {
                src_length = src.len();
            } else {
                self.infinite_loop_error(src);
                break;
            }
            if !keep_prev_char {
                prev_char = None;
            }
            keep_prev_char = false;

            if let Some(t) = tokenize_inline_latex(src) {
                src = after(src, t.raw.len());
                self.push(tokens, t);
                continue;
            }
            if let Some(t) = self.escape(src) {
                src = after(src, t.raw.len());
                self.push(tokens, t);
                continue;
            }
            if let Some(t) = self.tag(src) {
                src = after(src, t.raw.len());
                self.push(tokens, t);
                continue;
            }
            if let Some(t) = self.link(src) {
                src = after(src, t.raw.len());
                self.push(tokens, t);
                continue;
            }
            if let Some(t) = self.reflink(src) {
                src = after(src, t.raw.len());
                match self.last(tokens) {
                    Some(last) if t.ty == "text" && self.toks[last].ty == "text" => {
                        self.toks[last].raw.push_str(&t.raw);
                        self.toks[last].text.push_str(&t.text);
                    }
                    _ => {
                        self.push(tokens, t);
                    }
                }
                continue;
            }
            if let Some(t) = self.em_strong(src, &masked, prev_char) {
                src = after(src, t.raw.len());
                self.push(tokens, t);
                continue;
            }
            if let Some(t) = self.codespan(src) {
                src = after(src, t.raw.len());
                self.push(tokens, t);
                continue;
            }
            if let Some(t) = self.br(src) {
                src = after(src, t.raw.len());
                self.push(tokens, t);
                continue;
            }
            if let Some(t) = self.del(src) {
                src = after(src, t.raw.len());
                self.push(tokens, t);
                continue;
            }
            if let Some(t) = self.autolink(src) {
                src = after(src, t.raw.len());
                self.push(tokens, t);
                continue;
            }
            if !self.in_link
                && let Some(t) = self.markdown_url(src)
            {
                src = after(src, t.raw.len());
                self.push(tokens, t);
                continue;
            }

            let cut = cut_src(src, latex_inline_start);
            if let Some(t) = self.inline_text(cut) {
                src = after(src, t.raw.len());
                if !t.raw.ends_with('_') {
                    prev_char = last_unit(&t.raw);
                }
                keep_prev_char = true;
                match self.last(tokens) {
                    Some(last) if self.toks[last].ty == "text" => {
                        self.toks[last].raw.push_str(&t.raw);
                        self.toks[last].text.push_str(&t.text);
                    }
                    _ => {
                        self.push(tokens, t);
                    }
                }
                continue;
            }

            if !src.is_empty() {
                self.infinite_loop_error(src);
                break;
            }
        }
        tokens
    }

    fn inline_tokens_new(&mut self, src: &str) -> L {
        let l = self.new_list();
        self.inline_tokens(src, l)
    }

    // ---- block tokenizers ----

    fn space(&self, src: &str) -> Option<Tok> {
        let cap = RULES.block.newline.exec(src)?;
        (!cap.all().is_empty()).then(|| Tok::new("space", Shape::Bare, cap.all()))
    }

    fn code(&self, src: &str) -> Option<Tok> {
        let cap = RULES.block.code.exec(src)?;
        let raw = trim_trailing_blank_lines(cap.all());
        let text = RULES
            .other
            .code_remove_indent
            .replace_all(&raw, |_| String::new());
        Some(Tok::new("code", Shape::CodeIndented, raw).with_text(text))
    }

    fn fences(&self, src: &str) -> Option<Tok> {
        let cap = RULES.block.fences.exec(src)?;
        let raw = cap.all();
        let text = indent_code_compensation(raw, cap.s(3));
        let mut t = Tok::new("code", Shape::CodeFenced, raw).with_text(text);
        t.lang = if cap.has(2) {
            RULES
                .inline
                .any_punctuation
                .replace_all_group1(js_trim(cap.s(2)))
        } else {
            String::new()
        };
        Some(t)
    }

    fn heading(&mut self, src: &str) -> Option<Tok> {
        let cap = RULES.block.heading.exec(src)?;
        let mut text = js_trim(cap.s(2)).to_string();
        if text.ends_with('#') {
            let trimmed = rtrim(&text, '#');
            if trimmed.is_empty() || trimmed.ends_with(' ') {
                text = js_trim(trimmed).to_string();
            }
        }
        let mut t = Tok::new("heading", Shape::Heading, rtrim(cap.all(), '\n')).with_text(&text);
        t.depth = cap.s(1).len();
        t.tokens = Some(self.inline(&text));
        Some(t)
    }

    fn hr(&self, src: &str) -> Option<Tok> {
        let cap = RULES.block.hr.exec(src)?;
        Some(Tok::new("hr", Shape::Bare, rtrim(cap.all(), '\n')))
    }

    fn blockquote(&mut self, src: &str) -> Option<Id> {
        let cap = RULES.block.blockquote.exec(src)?;
        let other = &RULES.other;
        let mut lines: Vec<String> = rtrim(cap.all(), '\n')
            .split('\n')
            .map(str::to_string)
            .collect();
        let mut raw = String::new();
        let mut text = String::new();
        let tokens = self.new_list();
        while !lines.is_empty() {
            let mut in_blockquote = false;
            let mut current_lines: Vec<&str> = Vec::new();
            let mut i = 0;
            while i < lines.len() {
                if other.blockquote_start.test(&lines[i]) {
                    current_lines.push(&lines[i]);
                    in_blockquote = true;
                } else if !in_blockquote {
                    current_lines.push(&lines[i]);
                } else {
                    break;
                }
                i += 1;
            }
            let current_raw = current_lines.join("\n");
            lines.drain(..i);
            let current_text = other
                .blockquote_setext_replace
                .replace_all(&current_raw, |c| format!("\n    {}", c.s(1)));
            let current_text = other
                .blockquote_setext_replace2
                .replace_all(&current_text, |_| String::new());
            raw = if raw.is_empty() {
                current_raw
            } else {
                format!("{raw}\n{current_raw}")
            };
            text = if text.is_empty() {
                current_text.clone()
            } else {
                format!("{text}\n{current_text}")
            };

            let top = self.top;
            self.top = true;
            self.block_tokens(&current_text, tokens, true);
            self.top = top;

            if lines.is_empty() || self.error.is_some() {
                break;
            }
            let Some(last) = self.last(tokens) else {
                continue;
            };
            match self.toks[last].ty {
                "code" => break,
                "blockquote" => {
                    let continuation = lines.join("\n");
                    let new_text = format!(
                        "{}\n{}",
                        self.toks[last].raw,
                        other
                            .blockquote_setext_replace2
                            .replace_all(&continuation, |_| String::new())
                    );
                    let Some(new_token) = self.blockquote(&new_text) else {
                        self.error = Some(
                            "TypeError: Cannot read properties of undefined (reading 'text')"
                                .into(),
                        );
                        break;
                    };
                    let n = self.lists[tokens].len();
                    self.lists[tokens][n - 1] = new_token;
                    raw = format!("{raw}\n{continuation}");
                    let keep = units(&text).saturating_sub(units(&self.toks[last].text));
                    text = slice_units(&text, 0, keep) + &self.toks[new_token].text;
                    break;
                }
                "list" => {
                    let new_text = format!("{}\n{}", self.toks[last].raw, lines.join("\n"));
                    let Some(new_token) = self.list(&new_text) else {
                        self.error = Some(
                            "TypeError: Cannot read properties of undefined (reading 'raw')".into(),
                        );
                        break;
                    };
                    let n = self.lists[tokens].len();
                    self.lists[tokens][n - 1] = new_token;
                    let old_raw = units(&self.toks[last].raw);
                    let new_raw = self.toks[new_token].raw.clone();
                    raw = slice_units(&raw, 0, units(&raw).saturating_sub(old_raw)) + &new_raw;
                    text = slice_units(&text, 0, units(&text).saturating_sub(old_raw)) + &new_raw;
                    lines = slice_from_units(&new_text, units(&new_raw))
                        .split('\n')
                        .map(str::to_string)
                        .collect();
                    continue;
                }
                _ => {}
            }
        }
        let mut t = Tok::new("blockquote", Shape::Blockquote, raw).with_text(text);
        t.tokens = Some(tokens);
        Some(self.add(t))
    }

    fn list(&mut self, src: &str) -> Option<Id> {
        let other = &RULES.other;
        let cap = RULES.block.list.exec(src)?;
        let bull = js_trim(cap.s(1));
        let ordered = bull.len() > 1;
        let mut list = Tok::new("list", Shape::List, "");
        list.ordered = ordered;
        list.start = if ordered {
            bull[..bull.len() - 1].parse().ok()
        } else {
            None
        };
        let kind = if ordered {
            if bull.ends_with('.') { 0 } else { 1 }
        } else {
            BULLETS
                .iter()
                .position(|b| b.ends_with(&bull[bull.len() - 1..]))
                .unwrap_or(2)
        };
        let item_regex = &other.list_item[kind];
        let mut items: Vec<Tok> = Vec::new();
        let mut ends_with_blank_line = false;
        let mut src: String = src.to_string();
        while !src.is_empty() {
            let mut end_early = false;
            let Some(cap) = item_regex.exec(&src) else {
                break;
            };
            if RULES.block.hr.test(&src) {
                break;
            }
            let mut raw = cap.all().to_string();
            let cap1_len = cap.s(1).len();
            let mut line = expand_tabs(first_line(cap.s(2)), cap1_len);
            drop(cap);
            src = after(&src, raw.len()).to_string();
            let mut next_line = first_line(&src).to_string();
            let mut blank_line = js_trim(&line).is_empty();
            let mut item_contents = String::new();
            let mut indent: i64;
            if blank_line {
                indent = cap1_len as i64 + 1;
            } else {
                indent = non_space(&line);
                indent = if indent > 4 { 1 } else { indent };
                item_contents = slice_from_units(&line, indent as usize);
                indent += cap1_len as i64;
            }

            if blank_line && other.blank_line.test(&next_line) {
                raw.push_str(&next_line);
                raw.push('\n');
                src = after(&src, next_line.len() + 1).to_string();
                end_early = true;
            }

            if !end_early {
                let k = indent_index(indent);
                let (next_bullet, hr_regex, fences_begin, heading_begin, html_begin, quote_begin) = (
                    &other.next_bullet[k],
                    &other.hr[k],
                    &other.fences_begin[k],
                    &other.heading_begin[k],
                    &other.html_begin[k],
                    &other.blockquote_begin[k],
                );
                let mut pos = 0;
                while pos < src.len() {
                    let raw_line = first_line(&src[pos..]);
                    next_line = raw_line.to_string();
                    let without_tabs = next_line.replace('\t', "    ");
                    if fences_begin.test(&next_line)
                        || heading_begin.test(&next_line)
                        || html_begin.test(&next_line)
                        || quote_begin.test(&next_line)
                        || next_bullet.test(&next_line)
                        || hr_regex.test(&next_line)
                    {
                        break;
                    }
                    if non_space(&without_tabs) >= indent || js_trim(&next_line).is_empty() {
                        item_contents.push('\n');
                        item_contents.push_str(&slice_from_units(&without_tabs, indent as usize));
                    } else {
                        if blank_line
                            || non_space(&line.replace('\t', "    ")) >= 4
                            || fences_begin.test(&line)
                            || heading_begin.test(&line)
                            || hr_regex.test(&line)
                        {
                            break;
                        }
                        item_contents.push('\n');
                        item_contents.push_str(&next_line);
                    }
                    blank_line = js_trim(&next_line).is_empty();
                    raw.push_str(raw_line);
                    raw.push('\n');
                    pos = (pos + raw_line.len() + 1).min(src.len());
                    line = slice_from_units(&without_tabs, indent as usize);
                }
                src = src[pos..].to_string();
            }

            if !list.loose {
                if ends_with_blank_line {
                    list.loose = true;
                } else if other.double_blank_line.test(&raw) {
                    ends_with_blank_line = true;
                }
            }
            let mut item =
                Tok::new("list_item", Shape::ListItem, raw.clone()).with_text(item_contents); // recorded-literal: a marked token field value, from the library
            item.task = other.list_is_task.test(&item.text);
            items.push(item);
            list.raw.push_str(&raw);
        }

        let last = items.last_mut()?;
        last.raw = js_trim_end(&last.raw).to_string();
        last.text = js_trim_end(&last.text).to_string();
        list.raw = js_trim_end(&list.raw).to_string();

        let mut ids = Vec::with_capacity(items.len());
        for item in items {
            let text = item.text.clone();
            let id = self.add(item);
            ids.push(id);
            self.top = false;
            let l = self.new_list();
            self.toks[id].tokens = Some(l);
            self.block_tokens(&text, l, false);
            if !list.loose {
                let spacers: Vec<Id> = self.lists[l]
                    .iter()
                    .copied()
                    .filter(|&t| self.toks[t].ty == "space")
                    .collect();
                list.loose = !spacers.is_empty()
                    && spacers
                        .iter()
                        .any(|&t| other.any_line.test(&self.toks[t].raw));
            }
        }

        for &id in &ids {
            let l = self.toks[id].tokens.unwrap_or(0);
            let first = self.lists[l].first().copied();
            let first_type = first.map(|f| self.toks[f].ty);
            if self.toks[id].task && matches!(first_type, Some("text" | "paragraph")) {
                let strip = |s: &str| other.list_replace_task.replace(s, |_| String::new());
                let first = first.unwrap_or(0);
                self.toks[id].text = strip(&self.toks[id].text);
                self.toks[first].raw = strip(&self.toks[first].raw);
                self.toks[first].text = strip(&self.toks[first].text);
                for q in self.queue.iter_mut().rev() {
                    if other.list_is_task.test(&q.0) {
                        q.0 = strip(&q.0);
                        break;
                    }
                }
                if let Some(task_raw) = other.list_task_checkbox.exec(&self.toks[id].raw) {
                    let mut checkbox =
                        Tok::new("checkbox", Shape::Checkbox, format!("{} ", task_raw.all())); // recorded-literal: a marked token field value, from the library
                    checkbox.checked = Some(task_raw.all() != "[ ]");
                    self.toks[id].checked = checkbox.checked;
                    if list.loose {
                        let cb_raw = checkbox.raw.clone();
                        if let Some(inner) = self.toks[first].tokens {
                            let t = &mut self.toks[first];
                            t.raw = format!("{cb_raw}{}", t.raw);
                            t.text = format!("{cb_raw}{}", t.text);
                            let cb = self.add(checkbox);
                            self.lists[inner].insert(0, cb);
                        } else {
                            let cb = self.add(checkbox);
                            let inner = self.new_list();
                            self.lists[inner].push(cb);
                            let mut p = Tok::new("paragraph", Shape::Block, cb_raw.clone())
                                .with_text(cb_raw);
                            p.tokens = Some(inner);
                            let p = self.add(p);
                            self.lists[l].insert(0, p);
                        }
                    } else {
                        let cb = self.add(checkbox);
                        self.lists[l].insert(0, cb);
                    }
                }
            } else if self.toks[id].task {
                self.toks[id].task = false;
            }
        }

        if list.loose {
            for &id in &ids {
                self.toks[id].loose = true;
                let l = self.toks[id].tokens.unwrap_or(0);
                for t in self.lists[l].clone() {
                    if self.toks[t].ty == "text" {
                        self.toks[t].ty = "paragraph";
                    }
                }
            }
        }
        list.items = ids;
        Some(self.add(list))
    }

    fn html(&self, src: &str) -> Option<Tok> {
        let cap = RULES.block.html.exec(src)?;
        let raw = trim_trailing_blank_lines(cap.all());
        let mut t = Tok::new("html", Shape::HtmlBlock, raw.clone()).with_text(raw);
        t.pre = matches!(cap.get(1), Some("pre" | "script" | "style"));
        Some(t)
    }

    fn def(&self, src: &str) -> Option<Tok> {
        let cap = RULES.block.def.exec(src)?;
        let other = &RULES.other;
        let any_punct = &RULES.inline.any_punctuation;
        let mut t = Tok::new("def", Shape::Def, rtrim(cap.all(), '\n'));
        t.tag = other
            .multiple_space_global
            .replace_all(&cap.s(1).to_lowercase(), |_| " ".into());
        t.href = if cap.has(2) {
            any_punct.replace_all_group1(&other.href_brackets.replace(cap.s(2), |c| c.s(1).into()))
        } else {
            String::new()
        };
        t.title = cap
            .get(3)
            .filter(|s| !s.is_empty())
            .map(|s| any_punct.replace_all_group1(&s[1..s.len() - 1]));
        Some(t)
    }

    fn table(&mut self, src: &str) -> Option<Tok> {
        let cap = RULES.block.table.exec(src)?;
        let other = &RULES.other;
        if !cap.s(2).contains([':', '|']) {
            return None;
        }
        let headers = split_cells(cap.s(1), None);
        let aligns_src = other
            .table_align_chars
            .replace_all(cap.s(2), |_| String::new());
        let aligns: Vec<&str> = aligns_src.split('|').collect();
        let rows: Vec<String> = match cap.get(3) {
            Some(r) if !js_trim(r).is_empty() => other
                .table_row_blank_line
                .replace(r, |_| String::new())
                .split('\n')
                .map(str::to_string)
                .collect(),
            _ => Vec::new(),
        };
        let mut item = Tok::new("table", Shape::Table, rtrim(cap.all(), '\n'));
        if headers.len() != aligns.len() {
            return None;
        }
        for align in &aligns {
            item.align.push(if other.table_align_right.test(align) {
                Some("right")
            } else if other.table_align_center.test(align) {
                Some("center")
            } else if other.table_align_left.test(align) {
                Some("left")
            } else {
                None
            });
        }
        for (i, h) in headers.iter().enumerate() {
            let tokens = self.inline(h);
            item.header.push(Cell {
                text: h.clone(),
                tokens,
                header: true,
                align: item.align[i],
            });
        }
        for row in &rows {
            let cells = split_cells(row, Some(item.header.len()));
            let mut out = Vec::with_capacity(cells.len());
            for (i, cell) in cells.into_iter().enumerate() {
                let tokens = self.inline(&cell);
                out.push(Cell {
                    text: cell,
                    tokens,
                    header: false,
                    align: item.align.get(i).copied().flatten(),
                });
            }
            item.rows.push(out);
        }
        Some(item)
    }

    fn lheading(&mut self, src: &str) -> Option<Tok> {
        let cap = RULES.block.lheading.exec(src)?;
        let text = js_trim(cap.s(1));
        let mut t = Tok::new("heading", Shape::Heading, rtrim(cap.all(), '\n')).with_text(text);
        t.depth = if cap.s(2).starts_with('=') { 1 } else { 2 };
        t.tokens = Some(self.inline(text));
        Some(t)
    }

    fn paragraph(&mut self, src: &str) -> Option<Tok> {
        let cap = RULES.block.paragraph.exec(src)?;
        let c1 = cap.s(1);
        let text = c1.strip_suffix('\n').unwrap_or(c1);
        let mut t = Tok::new("paragraph", Shape::Block, cap.all()).with_text(text);
        t.tokens = Some(self.inline(text));
        Some(t)
    }

    fn text(&mut self, src: &str) -> Option<Tok> {
        let cap = RULES.block.text.exec(src)?;
        let mut t = Tok::new("text", Shape::Block, cap.all()).with_text(cap.all());
        t.tokens = Some(self.inline(cap.all()));
        Some(t)
    }

    // ---- inline tokenizers ----

    fn escape(&self, src: &str) -> Option<Tok> {
        let cap = RULES.inline.escape.exec(src)?;
        Some(Tok::new("escape", Shape::Plain, cap.all()).with_text(cap.s(1)))
    }

    fn tag(&mut self, src: &str) -> Option<Tok> {
        let cap = RULES.inline.tag.exec(src)?;
        let other = &RULES.other;
        let c0 = cap.all();
        if !self.in_link && other.start_a_tag.test(c0) {
            self.in_link = true;
        } else if self.in_link && other.end_a_tag.test(c0) {
            self.in_link = false;
        }
        if !self.in_raw_block && other.start_pre_script_tag.test(c0) {
            self.in_raw_block = true;
        } else if self.in_raw_block && other.end_pre_script_tag.test(c0) {
            self.in_raw_block = false;
        }
        let mut t = Tok::new("html", Shape::HtmlInline, c0).with_text(c0);
        t.in_link = self.in_link;
        t.in_raw_block = self.in_raw_block;
        Some(t)
    }

    /// Tokenizer.ts `outputLink`.
    fn output_link(
        &mut self,
        c0: &str,
        c1: &str,
        href: String,
        title: Option<String>,
        raw: &str,
    ) -> Option<Tok> {
        let text = RULES.other.output_link_replace.replace_all_group1(c1);
        let is_image = c0.starts_with('!');
        self.in_link = true;
        let outer_link_emitted = self.link_emitted;
        let outer_in_raw_block = self.in_raw_block;
        self.link_emitted = false;
        let tokens = self.inline_tokens_new(&text);
        let text_has_link = self.link_emitted;
        self.link_emitted = outer_link_emitted;
        self.in_link = false;
        if !is_image {
            if text_has_link {
                self.in_raw_block = outer_in_raw_block;
                return None;
            }
            self.link_emitted = true;
        }
        let mut t =
            Tok::new(if is_image { "image" } else { "link" }, Shape::Link, raw).with_text(text);
        t.href = href;
        t.title = title.filter(|t| !t.is_empty());
        t.tokens = Some(tokens);
        Some(t)
    }

    fn link(&mut self, src: &str) -> Option<Tok> {
        let cap = RULES.inline.link.exec(src)?;
        let mut c0 = cap.all().to_string();
        let c1 = cap.s(1);
        let mut c2 = cap.s(2).to_string();
        let mut c3 = cap.s(3).to_string();
        let trimmed_url = js_trim(&c2).to_string();
        if trimmed_url.starts_with('<') {
            if !trimmed_url.ends_with('>') {
                return None;
            }
            let rtrim_slash = rtrim(&trimmed_url[..trimmed_url.len() - 1], '\\');
            if (trimmed_url.len() - rtrim_slash.len()).is_multiple_of(2) {
                return None;
            }
        } else {
            let last_paren_index = find_closing_bracket(&c2);
            if last_paren_index == -2 {
                return None;
            }
            if last_paren_index > -1 {
                let idx = last_paren_index as usize;
                let start = if c0.starts_with('!') { 5 } else { 4 };
                let link_len = start + units(c1) + units(&c2[..idx]);
                c2.truncate(idx);
                c0 = js_trim(&slice_units(&c0, 0, link_len.min(units(&c0)))).to_string();
                c3 = String::new();
            }
        }
        let title = if c3.is_empty() {
            String::new()
        } else {
            slice_units(&c3, 1, units(&c3).saturating_sub(1))
        };
        let mut href = js_trim(&c2).to_string();
        if href.starts_with('<') {
            href = slice_units(&href, 1, units(&href).saturating_sub(1));
        }
        let any_punct = &RULES.inline.any_punctuation;
        let href = any_punct.replace_all_group1(&href);
        let title = any_punct.replace_all_group1(&title);
        self.output_link(&c0.clone(), c1, href, Some(title), &c0)
    }

    fn reflink(&mut self, src: &str) -> Option<Tok> {
        let inline = &RULES.inline;
        let cap = inline
            .reflink
            .exec(src)
            .or_else(|| inline.nolink.exec(src))?;
        let label = if cap.has(2) { cap.s(2) } else { cap.s(1) };
        let link_string = RULES
            .other
            .multiple_space_global
            .replace_all(label, |_| " ".into());
        let key = link_string.to_lowercase();
        let Some((_, href, title)) = self.links.iter().find(|l| l.0 == key).cloned() else {
            let text = &cap.all()[..1];
            return Some(Tok::new("text", Shape::Plain, text).with_text(text));
        };
        self.output_link(cap.all(), cap.s(1), href, title, cap.all())
    }

    /// marked-cjk-friendly's `emStrong` (its `false` returns fall back to marked's, which then also finds nothing).
    /// Its `isGfm` test of marked's `emStrongRDelimAst` source is always true here, so `*` closes with the GFM regex.
    fn em_strong(&mut self, src: &str, masked_src: &str, prev_char: Option<char>) -> Option<Tok> {
        let inline = &RULES.inline;
        let m = inline.em_strong_l_delim.exec(src)?;
        if !(m.has(1) || m.has(2) || m.has(3) || m.has(4)) {
            return None;
        }
        if m.has(4) && char_test(&RULES.other.unicode_alpha_numeric, prev_char) {
            return None;
        }
        let next_char = if m.has(1) { m.s(1) } else { m.s(3) };
        let prev_is_cjk = is_prev_char_cjk(prev_char, masked_src, src);
        if !(next_char.is_empty()
            || prev_char.is_none()
            || char_test(&inline.punctuation, prev_char)
            || prev_is_cjk
            || CJK_RULES.test.test(next_char))
        {
            return None;
        }
        let l_length = m.all().chars().count() - 1;
        let mut delim_total = l_length as i64;
        let mut mid_delim_total = 0i64;
        let delim_char = m.all().chars().next();
        let prev_is_same_delimiter = prev_char == delim_char;
        let end_reg = if delim_char == Some('*') {
            &CJK_RULES.r_delim_ast_gfm
        } else {
            &CJK_RULES.r_delim_und
        };
        let clip = (masked_src.len() - src.len() + l_length).min(masked_src.len());
        let clipped = &masked_src[clip..];
        for r in end_reg.exec_all(clipped) {
            let Some(r_delim) = (1..=6).map(|i| r.s(i)).find(|s| !s.is_empty()) else {
                continue;
            };
            let mut r_length = r_delim.chars().count() as i64;
            let is_cjk_adjacent = is_cjk_adjacent_to_delimiter(&r, clipped);
            let is_left_only = r.has(3) || r.has(4);
            let is_both = r.has(5) || r.has(6);
            if is_left_only && !is_cjk_adjacent {
                delim_total += r_length;
                continue;
            }
            let l = l_length as i64;
            if is_both || is_cjk_adjacent {
                if l % 3 != 0 && (l + r_length) % 3 == 0 {
                    mid_delim_total += r_length;
                    continue;
                }
                if prev_is_same_delimiter && is_both {
                    break;
                }
            }
            delim_total -= r_length;
            if delim_total > 0 {
                continue;
            }
            r_length = r_length.min(r_length + delim_total + mid_delim_total);
            let last_char_length = r.all().chars().next().map_or(1, char::len_utf8);
            let end = (l_length + r.index() + last_char_length) as i64 + r_length;
            let raw = src.get(..(end.max(0) as usize).min(src.len()))?;
            let (ty, cut) = if l.min(r_length) % 2 != 0 {
                ("em", 1)
            } else {
                ("strong", 2)
            };
            let text = raw.get(cut..raw.len().saturating_sub(cut)).unwrap_or("");
            let tokens = self.inline_tokens_new(text);
            let mut t = Tok::new(ty, Shape::Block, raw).with_text(text);
            t.tokens = Some(tokens);
            return Some(t);
        }
        None
    }

    fn codespan(&self, src: &str) -> Option<Tok> {
        let cap = RULES.inline.code.exec(src)?;
        let mut text = cap.s(2).replace('\n', " ");
        if text.contains(|c| c != ' ') && text.starts_with(' ') && text.ends_with(' ') {
            text = text[1..text.len() - 1].to_string();
        }
        Some(Tok::new("codespan", Shape::Plain, cap.all()).with_text(text))
    }

    fn br(&self, src: &str) -> Option<Tok> {
        let cap = RULES.inline.br.exec(src)?;
        Some(Tok::new("br", Shape::Bare, cap.all()))
    }

    /// markdown.ts `MarkdownTokenizer.del`: only `~~` strikes through.
    fn del(&mut self, src: &str) -> Option<Tok> {
        let m = MD.strict_strikethrough.exec(src)?;
        let text = m.s(2);
        let tokens = self.inline_tokens_new(text);
        let mut t = Tok::new("del", Shape::Block, m.all()).with_text(text);
        t.tokens = Some(tokens);
        Some(t)
    }

    fn link_token(&mut self, raw: &str, text: &str, href: String) -> Tok {
        let inner = self.new_list();
        let child = self.add(Tok::new("text", Shape::Plain, text).with_text(text));
        self.lists[inner].push(child);
        let mut t = Tok::new("link", Shape::AutoLink, raw).with_text(text);
        t.href = href;
        t.tokens = Some(inner);
        t
    }

    fn autolink(&mut self, src: &str) -> Option<Tok> {
        let cap = RULES.inline.autolink.exec(src)?;
        let text = cap.s(1);
        let href = if cap.get(2) == Some("@") {
            format!("mailto:{text}")
        } else {
            text.to_string()
        };
        Some(self.link_token(cap.all(), text, href))
    }

    /// Tokenizer.ts `url`.
    fn url(&mut self, src: &str) -> Option<Tok> {
        let cap = RULES.inline.url.exec(src)?;
        if cap.get(2) == Some("@") {
            let text = cap.all();
            return Some(self.link_token(text, text, format!("mailto:{text}")));
        }
        let mut c0 = cap.all().to_string();
        loop {
            let prev = c0.clone();
            c0 = RULES
                .inline
                .backpedal
                .exec(&c0)
                .map_or(String::new(), |m| m.all().to_string());
            if prev == c0 {
                break;
            }
        }
        let href = if cap.get(1) == Some("www.") {
            format!("http://{c0}")
        } else {
            c0.clone()
        };
        Some(self.link_token(&c0, &c0, href))
    }

    /// markdown.ts `MarkdownTokenizer.url`: bare URLs stop at CJK punctuation.
    fn markdown_url(&mut self, src: &str) -> Option<Tok> {
        let token = self.url(src)?;
        match MD.cjk_punctuation.search(&token.raw) {
            None => Some(token),
            Some(i) => {
                let raw = token.raw[..i].to_string();
                self.url(&raw)
            }
        }
    }

    fn inline_text(&self, src: &str) -> Option<Tok> {
        let cap = RULES.inline.text.exec(src)?;
        let mut t = Tok::new("text", Shape::InlineText, cap.all()).with_text(cap.all());
        t.escaped = self.in_raw_block;
        Some(t)
    }

    // ---- plain data ----

    /// The token list `l` as marked's token objects.
    pub fn list_json(&self, l: L) -> Value {
        Value::Array(self.lists[l].iter().map(|&id| self.tok_json(id)).collect())
    }

    fn cell_json(&self, c: &Cell) -> Value {
        json!({
            "text": c.text,
            "tokens": self.list_json(c.tokens),
            "header": c.header,
            "align": c.align,
        })
    }

    pub fn tok_json(&self, id: Id) -> Value {
        let t = &self.toks[id];
        let mut m = Map::new();
        let tokens = || t.tokens.map_or(Value::Array(vec![]), |l| self.list_json(l));
        m.insert("type".into(), t.ty.into());
        match t.shape {
            Shape::Bare => {
                m.insert("raw".into(), t.raw.clone().into());
            }
            Shape::CodeIndented => {
                m.insert("raw".into(), t.raw.clone().into());
                m.insert("codeBlockStyle".into(), "indented".into()); // recorded-literal: a marked token field value, from the library
                m.insert("text".into(), t.text.clone().into());
            }
            Shape::CodeFenced => {
                m.insert("raw".into(), t.raw.clone().into());
                m.insert("lang".into(), t.lang.clone().into());
                m.insert("text".into(), t.text.clone().into());
            }
            Shape::Heading => {
                m.insert("raw".into(), t.raw.clone().into());
                m.insert("depth".into(), t.depth.into());
                m.insert("text".into(), t.text.clone().into());
                m.insert("tokens".into(), tokens());
            }
            Shape::Blockquote => {
                m.insert("raw".into(), t.raw.clone().into());
                m.insert("tokens".into(), tokens());
                m.insert("text".into(), t.text.clone().into());
            }
            Shape::List => {
                m.insert("raw".into(), t.raw.clone().into());
                m.insert("ordered".into(), t.ordered.into());
                m.insert("start".into(), t.start.map_or("".into(), Value::from));
                m.insert("loose".into(), t.loose.into());
                let items = t.items.iter().map(|&i| self.tok_json(i)).collect();
                m.insert("items".into(), Value::Array(items));
            }
            Shape::ListItem => {
                m.insert("raw".into(), t.raw.clone().into());
                m.insert("task".into(), t.task.into());
                m.insert("loose".into(), t.loose.into());
                m.insert("text".into(), t.text.clone().into());
                m.insert("tokens".into(), tokens());
                if let Some(c) = t.checked {
                    m.insert("checked".into(), c.into());
                }
            }
            Shape::Checkbox => {
                m.insert("raw".into(), t.raw.clone().into());
                m.insert("checked".into(), t.checked.unwrap_or(false).into());
            }
            Shape::HtmlBlock => {
                m.insert("block".into(), true.into());
                m.insert("raw".into(), t.raw.clone().into());
                m.insert("pre".into(), t.pre.into());
                m.insert("text".into(), t.text.clone().into());
            }
            Shape::Def => {
                m.insert("tag".into(), t.tag.clone().into());
                m.insert("raw".into(), t.raw.clone().into());
                m.insert("href".into(), t.href.clone().into());
                if let Some(title) = &t.title {
                    m.insert("title".into(), title.clone().into());
                }
            }
            Shape::Table => {
                m.insert("raw".into(), t.raw.clone().into());
                let header = t.header.iter().map(|c| self.cell_json(c)).collect();
                m.insert("header".into(), Value::Array(header));
                m.insert("align".into(), json!(t.align));
                let rows = t
                    .rows
                    .iter()
                    .map(|r| Value::Array(r.iter().map(|c| self.cell_json(c)).collect()))
                    .collect();
                m.insert("rows".into(), Value::Array(rows));
            }
            Shape::Block => {
                m.insert("raw".into(), t.raw.clone().into());
                m.insert("text".into(), t.text.clone().into());
                m.insert("tokens".into(), tokens());
            }
            Shape::Plain => {
                m.insert("raw".into(), t.raw.clone().into());
                m.insert("text".into(), t.text.clone().into());
            }
            Shape::HtmlInline => {
                m.insert("raw".into(), t.raw.clone().into());
                m.insert("inLink".into(), t.in_link.into());
                m.insert("inRawBlock".into(), t.in_raw_block.into());
                m.insert("block".into(), false.into());
                m.insert("text".into(), t.text.clone().into());
            }
            Shape::Link => {
                m.insert("raw".into(), t.raw.clone().into());
                m.insert("href".into(), t.href.clone().into());
                m.insert("title".into(), json!(t.title));
                m.insert("text".into(), t.text.clone().into());
                m.insert("tokens".into(), tokens());
            }
            Shape::AutoLink => {
                m.insert("raw".into(), t.raw.clone().into());
                m.insert("text".into(), t.text.clone().into());
                m.insert("href".into(), t.href.clone().into());
                m.insert("tokens".into(), tokens());
            }
            Shape::InlineText => {
                m.insert("raw".into(), t.raw.clone().into());
                m.insert("text".into(), t.text.clone().into());
                m.insert("escaped".into(), t.escaped.into());
            }
            Shape::Latex => {
                m.insert("raw".into(), t.raw.clone().into());
                m.insert("text".into(), t.text.clone().into());
                if t.pending {
                    m.insert("pending".into(), true.into());
                }
            }
        }
        Value::Object(m)
    }

    /// `{ ...tokens.links }`: integer-like keys first, ascending, as JS orders an object's keys.
    pub fn links_json(&self) -> Value {
        let index = |k: &str| {
            k.parse::<u32>()
                .ok()
                .filter(|&n| n != u32::MAX && n.to_string() == k)
        };
        let mut keys: Vec<&(String, String, Option<String>)> = self.links.iter().collect();
        keys.sort_by_key(|l| index(&l.0).map_or((1, 0), |n| (0, n)));
        let mut m = Map::new();
        for (tag, href, title) in keys {
            let mut link = Map::new();
            link.insert("href".into(), href.clone().into());
            if let Some(t) = title {
                link.insert("title".into(), t.clone().into());
            }
            m.insert(tag.clone(), Value::Object(link));
        }
        Value::Object(m)
    }
}
