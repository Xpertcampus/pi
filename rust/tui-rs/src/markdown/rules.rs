//! `marked` 18.0.11's `rules.ts` (the GFM grammar, the only one pi's parser uses) and the regexes of
//! `marked-cjk-friendly` 0.1.2 and `markdown.ts`, on `regress` (ECMAScript semantics).
//!
//! Patterns are built from the same sources with the same `edit` steps as rules.ts. Strings are UTF-8 and offsets are
//! bytes: every place the port slices by a JS length uses a length taken from the same string, so the cuts agree.
//! Shared with markdown-rs (copied from rust/markdown-rs/src/port/rules.rs).

use std::sync::LazyLock;

use regress::{Flags, Regex};

/// A compiled JS regex.
pub struct Re(Regex);

/// One match: `cap[i]` is `get(i)`.
pub struct Caps<'t> {
    text: &'t str,
    m: regress::Match,
}

impl<'t> Caps<'t> {
    /// `cap[i]`, `None` for an unmatched group.
    pub fn get(&self, i: usize) -> Option<&'t str> {
        self.m.group(i).map(|r| &self.text[r])
    }

    /// `cap[i] || ''`.
    pub fn s(&self, i: usize) -> &'t str {
        self.get(i).unwrap_or("")
    }

    /// Whether `cap[i]` is a non-empty string (JS truthiness).
    pub fn has(&self, i: usize) -> bool {
        !self.s(i).is_empty()
    }

    pub fn all(&self) -> &'t str {
        &self.text[self.m.range()]
    }

    pub fn index(&self) -> usize {
        self.m.start()
    }

    pub fn end(&self) -> usize {
        self.m.end()
    }
}

impl Re {
    pub fn new(source: &str, flags: &str) -> Re {
        let flags = Flags::from(flags);
        match Regex::with_flags(source, flags) {
            Ok(re) => Re(re),
            // INFALLIBLE: every pattern is a fixed marked/markdown.ts pattern that V8 compiles; tests compile them all.
            Err(e) => unreachable!("regex {source:?}: {e}"),
        }
    }

    /// `re.exec(s)` from index 0.
    pub fn exec<'t>(&self, s: &'t str) -> Option<Caps<'t>> {
        self.0.find(s).map(|m| Caps { text: s, m })
    }

    pub fn test(&self, s: &str) -> bool {
        self.0.find(s).is_some()
    }

    /// `s.search(re)`.
    pub fn search(&self, s: &str) -> Option<usize> {
        self.0.find(s).map(|m| m.start())
    }

    /// Every match, as a global regex's `exec` loop or `matchAll` finds them.
    pub fn exec_all<'r, 't>(&'r self, s: &'t str) -> impl Iterator<Item = Caps<'t>> + 'r
    where
        't: 'r,
    {
        self.0.find_iter(s).map(move |m| Caps { text: s, m })
    }

    /// `s.replace(re, f)` for a global `re`; `first` replaces only the first match (no `g` flag).
    fn replace_with(&self, s: &str, first: bool, mut f: impl FnMut(&Caps<'_>) -> String) -> String {
        let mut out = String::with_capacity(s.len());
        let mut last = 0;
        for c in self.exec_all(s) {
            out.push_str(&s[last..c.index()]);
            out.push_str(&f(&c));
            last = c.end();
            if first {
                break;
            }
        }
        out.push_str(&s[last..]);
        out
    }

    /// `s.replace(re, f)` with a global `re`.
    pub fn replace_all(&self, s: &str, f: impl FnMut(&Caps<'_>) -> String) -> String {
        self.replace_with(s, false, f)
    }

    /// `s.replace(re, f)` with a non-global `re`.
    pub fn replace(&self, s: &str, f: impl FnMut(&Caps<'_>) -> String) -> String {
        self.replace_with(s, true, f)
    }

    /// `s.replace(re, '$1')`.
    pub fn replace_all_group1(&self, s: &str) -> String {
        self.replace_all(s, |c| c.s(1).to_string())
    }

    /// `s.split(re)` for a regex without groups.
    pub fn split<'t>(&self, s: &'t str) -> Vec<&'t str> {
        let mut out = Vec::new();
        let mut last = 0;
        for c in self.exec_all(s) {
            if c.end() == c.index() {
                continue;
            }
            out.push(&s[last..c.index()]);
            last = c.end();
        }
        out.push(&s[last..]);
        out
    }
}

/// `String.prototype.replace`'s `GetSubstitution` for a pattern without groups.
fn substitute(out: &mut String, replacement: &str, matched: &str, before: &str, after: &str) {
    let mut rest = replacement;
    while let Some(i) = rest.find('$') {
        out.push_str(&rest[..i]);
        let tail = &rest[i + 1..];
        match tail.as_bytes().first() {
            Some(b'$') => out.push('$'),
            Some(b'&') => out.push_str(matched),
            Some(b'`') => out.push_str(before),
            Some(b'\'') => out.push_str(after),
            _ => {
                out.push('$');
                rest = tail;
                continue;
            }
        }
        rest = &tail[1..];
    }
    out.push_str(rest);
}

/// rules.ts `edit`: a source string with named parts replaced.
struct Edit {
    source: String,
    flags: &'static str,
}

static CARET: LazyLock<Re> = LazyLock::new(|| Re::new(r"(^|[^\[])\^", "g"));

fn edit(source: &str, flags: &'static str) -> Edit {
    Edit {
        source: source.to_string(),
        flags,
    }
}

impl Edit {
    /// `.replace(name, val)`: a string `name` (first occurrence) or a `/name/g` regex (`all`).
    fn rep(mut self, name: &str, val: &str, all: bool) -> Edit {
        let val = CARET.replace_all_group1(val);
        let mut out = String::with_capacity(self.source.len() + val.len());
        let mut last = 0;
        for (i, _) in self.source.match_indices(name) {
            out.push_str(&self.source[last..i]);
            substitute(
                &mut out,
                &val,
                name,
                &self.source[..i],
                &self.source[i + name.len()..],
            );
            last = i + name.len();
            if !all {
                break;
            }
        }
        out.push_str(&self.source[last..]);
        self.source = out;
        self
    }

    fn replace(self, name: &str, val: &str) -> Edit {
        self.rep(name, val, false)
    }

    fn replace_g(self, name: &str, val: &str) -> Edit {
        self.rep(name, val, true)
    }

    fn get(self) -> Re {
        Re::new(&self.source, self.flags)
    }

    fn src(self) -> String {
        self.source
    }
}

/// `other` in rules.ts.
pub struct Other {
    pub code_remove_indent: Re,
    pub output_link_replace: Re,
    pub indent_code_compensation: Re,
    pub beginning_space: Re,
    pub multiple_space_global: Re,
    pub blank_line: Re,
    pub double_blank_line: Re,
    pub blockquote_start: Re,
    pub blockquote_setext_replace: Re,
    pub blockquote_setext_replace2: Re,
    pub list_is_task: Re,
    pub list_replace_task: Re,
    pub list_task_checkbox: Re,
    pub any_line: Re,
    pub href_brackets: Re,
    pub table_align_chars: Re,
    pub table_row_blank_line: Re,
    pub table_align_right: Re,
    pub table_align_center: Re,
    pub table_align_left: Re,
    pub start_a_tag: Re,
    pub end_a_tag: Re,
    pub start_pre_script_tag: Re,
    pub end_pre_script_tag: Re,
    pub unicode_alpha_numeric: Re,
    pub split_pipe: Re,
    pub carriage_return: Re,
    /// `listItemRegex(bull)` for the five bullets the list tokenizer builds.
    pub list_item: [Re; 5],
    pub next_bullet: [Re; 4],
    pub hr: [Re; 4],
    pub fences_begin: [Re; 4],
    pub heading_begin: [Re; 4],
    pub html_begin: [Re; 4],
    pub blockquote_begin: [Re; 4],
}

/// The bullets `listItemRegex` is called with, in `Other::list_item` order.
pub const BULLETS: [&str; 5] = [r"\d{1,9}\.", r"\d{1,9}\)", r"\*", r"\+", r"\-"];

/// `cachedIndentRegex`: the regex for `indent` is built for `max(0, min(3, indent - 1))`.
pub fn indent_index(indent: i64) -> usize {
    (indent - 1).clamp(0, 3) as usize
}

fn indented(f: impl Fn(usize) -> Re) -> [Re; 4] {
    [f(0), f(1), f(2), f(3)]
}

/// The GFM block grammar.
pub struct Block {
    pub newline: Re,
    pub code: Re,
    pub fences: Re,
    pub hr: Re,
    pub heading: Re,
    pub blockquote: Re,
    pub list: Re,
    pub html: Re,
    pub def: Re,
    pub table: Re,
    pub lheading: Re,
    pub paragraph: Re,
    pub text: Re,
}

/// The GFM inline grammar (the parts the configured tokenizer uses).
pub struct Inline {
    pub escape: Re,
    pub tag: Re,
    pub link: Re,
    pub reflink: Re,
    pub nolink: Re,
    pub reflink_search: Re,
    pub block_skip: Re,
    pub any_punctuation: Re,
    pub em_strong_l_delim: Re,
    pub punctuation: Re,
    pub code: Re,
    pub br: Re,
    pub autolink: Re,
    pub url: Re,
    pub backpedal: Re,
    pub text: Re,
}

pub struct Rules {
    pub other: Other,
    pub block: Block,
    pub inline: Inline,
}

pub static RULES: LazyLock<Rules> = LazyLock::new(build);

const TAG: &str = "address|article|aside|base|basefont|blockquote|body|caption|center|col|colgroup|dd|details|dialog|dir|div|dl|dt|fieldset|figcaption|figure|footer|form|frame|frameset|h[1-6]|head|header|hr|html|iframe|legend|li|link|main|menu|menuitem|meta|nav|noframes|ol|optgroup|option|p|param|search|section|summary|table|tbody|td|tfoot|th|thead|title|tr|track|ul";

fn build() -> Rules {
    let other = Other {
        code_remove_indent: Re::new(r"^(?: {1,4}| {0,3}\t)", "gm"),
        output_link_replace: Re::new(r"\\([\[\]])", "g"),
        indent_code_compensation: Re::new(r"^(\s+)(?:```)", ""),
        beginning_space: Re::new(r"^\s+", ""),
        multiple_space_global: Re::new(r"\s+", "g"),
        blank_line: Re::new(r"^[ \t]*$", ""),
        double_blank_line: Re::new(r"\n[ \t]*\n[ \t]*$", ""),
        blockquote_start: Re::new(r"^ {0,3}>", ""),
        blockquote_setext_replace: Re::new(r"\n {0,3}((?:=+|-+) *)(?=\n|$)", "g"),
        blockquote_setext_replace2: Re::new(r"^ {0,3}>[ \t]?", "gm"),
        list_is_task: Re::new(r"^\[[ xX]\] +\S", ""),
        list_replace_task: Re::new(r"^\[[ xX]\] +", ""),
        list_task_checkbox: Re::new(r"\[[ xX]\]", ""),
        any_line: Re::new(r"\n.*\n", ""),
        href_brackets: Re::new(r"^<(.*)>$", ""),
        table_align_chars: Re::new(r"^\||\| *$", "g"),
        table_row_blank_line: Re::new(r"\n[ \t]*$", ""),
        table_align_right: Re::new(r"^ *-+: *$", ""),
        table_align_center: Re::new(r"^ *:-+: *$", ""),
        table_align_left: Re::new(r"^ *:-+ *$", ""),
        start_a_tag: Re::new(r"^<a ", "i"),
        end_a_tag: Re::new(r"^</a>", "i"),
        start_pre_script_tag: Re::new(r"^<(pre|code|kbd|script)(\s|>)", "i"),
        end_pre_script_tag: Re::new(r"^</(pre|code|kbd|script)(\s|>)", "i"),
        unicode_alpha_numeric: Re::new(r"[\p{L}\p{N}]", "u"),
        split_pipe: Re::new(r" \|", ""),
        carriage_return: Re::new(r"\r\n|\r", "g"),
        list_item: BULLETS
            .map(|bull| Re::new(&format!(r"^( {{0,3}}{bull})((?:[\t ][^\n]*)?(?:\n|$))"), "")),
        next_bullet: indented(|i| {
            Re::new(
                &format!("^ {{0,{i}}}(?:[*+-]|\\d{{1,9}}[.)])((?:[ \t][^\\n]*)?(?:\\n|$))"),
                "",
            )
        }),
        hr: indented(|i| {
            Re::new(
                &format!(r"^ {{0,{i}}}((?:- *){{3,}}|(?:_ *){{3,}}|(?:\* *){{3,}})(?:\n+|$)"),
                "",
            )
        }),
        fences_begin: indented(|i| Re::new(&format!(r"^ {{0,{i}}}(?:```|~~~)"), "")),
        heading_begin: indented(|i| Re::new(&format!(r"^ {{0,{i}}}#"), "")),
        html_begin: indented(|i| Re::new(&format!(r"^ {{0,{i}}}<(?:[a-z].*>|!--)"), "i")),
        blockquote_begin: indented(|i| Re::new(&format!(r"^ {{0,{i}}}>"), "")),
    };

    // Block-level grammar.
    let newline = Re::new(r"^(?:[ \t]*(?:\n|$))+", "");
    let block_code = Re::new(r"^((?: {4}| {0,3}\t)[^\n]+(?:\n(?:[ \t]*(?:\n|$))*)?)+", "");
    let fences = Re::new(
        r"^ {0,3}(`{3,}(?=[^`\n]*(?:\n|$))|~{3,})([^\n]*)(?:\n|$)(?:|([\s\S]*?)(?:\n|$))(?: {0,3}\1[~`]* *(?=\n|$)|$)",
        "",
    );
    let hr = r"^ {0,3}((?:-[\t ]*){3,}|(?:_[ \t]*){3,}|(?:\*[ \t]*){3,})(?:\n+|$)";
    let heading = Re::new(r"^ {0,3}(#{1,6})(?=\s|$)(.*)(?:\n+|$)", "");
    let bullet = r" {0,3}(?:[*+-]|\d{1,9}[.)])";
    let lheading_core = r"^(?!bull |blockCode|fences|blockquote|heading|html|table)((?:.|\n(?!\s*?\n|bull |blockCode|fences|blockquote|heading|html|table))+?)\n {0,3}(=+|-+) *(?:\n+|$)";
    let lheading_gfm = edit(lheading_core, "")
        .replace_g("bull", bullet)
        .replace_g("blockCode", r"(?: {4}| {0,3}\t)")
        .replace_g("fences", r" {0,3}(?:`{3,}|~{3,})")
        .replace_g("blockquote", r" {0,3}>")
        .replace_g("heading", r" {0,3}#{1,6}(?:\s|$)")
        .replace_g("html", r" {0,3}<[^\n>]+>\n")
        .replace_g("table", r" {0,3}\|?(?:[:\- ]*\|)+[\:\- ]*\n")
        .get();
    let paragraph_src =
        r"^([^\n]+(?:\n(?!hr|heading|lheading|blockquote|fences|list|html|table|[ \t]+\n)[^\n]+)*)";
    let block_text = Re::new(r"^[^\n]+", "");
    let block_label = r"(?!\s*\])(?:\\[\s\S]|[^\[\]\\])+";
    let def = edit(
        r"^ {0,3}\[(label)\]: *(?:\n[ \t]*)?([^<\s][^\s]*|<.*?>)(?:(?: +(?:\n[ \t]*)?| *\n[ \t]*)(title))? *(?:\n+|$)",
        "",
    )
    .replace("label", block_label)
    .replace(
        "title",
        r#"(?:"(?:\\"?|[^"\\])*"|'[^'\n]*(?:\n[^'\n]+)*\n?'|\([^()]*\))"#,
    )
    .get();
    let list = edit(r"^(bull)([ \t][^\n]*?)?(?:\n|$)", "")
        .replace_g("bull", bullet)
        .get();
    let comment = r"<!--(?:-?>|[\s\S]*?(?:-->|$))";
    let html = edit(
        concat!(
            "^ {0,3}(?:",
            r"<(script|pre|style|textarea)[\s>][\s\S]*?(?:</\1>[^\n]*\n*|$)",
            r"|comment[^\n]*(\n+|$)",
            r"|<\?[\s\S]*?(?:\?>[^\n]*\n*|$)",
            r"|<![A-Z][\s\S]*?(?:>[^\n]*\n*|$)",
            r"|<!\[CDATA\[[\s\S]*?(?:\]\]>[^\n]*\n*|$)",
            "|</?(tag)(?: +|\\n|/?>)[\\s\\S]*?(?:(?:\\n[ \t]*)+\\n|$)",
            "|<(?!script|pre|style|textarea)([a-z][\\w-]*)(?:attribute)*? */?>(?=[ \\t]*(?:\\n|$))[\\s\\S]*?(?:(?:\\n[ \t]*)+\\n|$)",
            "|</(?!script|pre|style|textarea)[a-z][\\w-]*\\s*>(?=[ \\t]*(?:\\n|$))[\\s\\S]*?(?:(?:\\n[ \t]*)+\\n|$)",
            ")"
        ),
        "i",
    )
    .replace("comment", comment)
    .replace("tag", TAG)
    .replace(
        "attribute",
        r#" +[a-zA-Z:_][\w.:-]*(?: *= *"[^"\n]*"| *= *'[^'\n]*'| *= *[^\s"'=<>`]+)?"#,
    )
    .get();
    let blockquote_paragraph = edit(paragraph_src, "")
        .replace("hr", hr)
        .replace("heading", " {0,3}#{1,6}(?:\\s|$)")
        .replace("|lheading", "")
        .replace("|table", "")
        .replace("blockquote", " {0,3}>")
        .replace(
            "fences",
            " {0,3}(?:`{3,}(?=[^`\\n]*(?:\\n|$))|~~~)[^\\n]*(?:\\n|$)",
        )
        .replace("list", r" {0,3}(?:[*+-]|\d{1,9}[.)])(?:[ \t]|\n|$)")
        .replace(
            "html",
            "</?(?:tag)(?: +|\\n|/?>)|<(?:script|pre|style|textarea|!--)",
        )
        .replace("tag", TAG)
        .src();
    let blockquote = edit(r"^( {0,3}> ?(paragraph|[^\n]*)(?:\n|$))+", "")
        .replace("paragraph", &blockquote_paragraph)
        .get();
    let gfm_table = edit(
        concat!(
            "^ *([^\\n ].*)\\n",
            " {0,3}((?:\\| *)?:?-+:? *(?:\\| *:?-+:? *)*(?:\\| *)?)",
            "(?:\\n((?:(?! *\\n|hr|heading|blockquote|code|fences|list|html).*(?:\\n|$))*)\\n*|$)"
        ),
        "",
    )
    .replace("hr", hr)
    .replace("heading", " {0,3}#{1,6}(?:\\s|$)")
    .replace("blockquote", " {0,3}>")
    .replace("code", "(?: {4}| {0,3}\t)[^\\n]")
    .replace(
        "fences",
        " {0,3}(?:`{3,}(?=[^`\\n]*(?:\\n|$))|~~~)[^\\n]*(?:\\n|$)",
    )
    .replace("list", " {0,3}(?:[*+-]|1[.)])[ \\t]")
    .replace(
        "html",
        "</?(?:tag)(?: +|\\n|/?>)|<(?:script|pre|style|textarea|!--)",
    )
    .replace("tag", TAG)
    .src();
    let paragraph = edit(paragraph_src, "")
        .replace("hr", hr)
        .replace("heading", " {0,3}#{1,6}(?:\\s|$)")
        .replace("|lheading", "")
        .replace("table", &gfm_table)
        .replace("blockquote", " {0,3}>")
        .replace(
            "fences",
            " {0,3}(?:`{3,}(?=[^`\\n]*(?:\\n|$))|~~~)[^\\n]*(?:\\n|$)",
        )
        .replace("list", " {0,3}(?:[*+-]|1[.)])[ \\t]+[^ \\t\\n]")
        .replace(
            "html",
            "</?(?:tag)(?: +|\\n|/?>)|<(?:script|pre|style|textarea|!--)",
        )
        .replace("tag", TAG)
        .get();
    let block = Block {
        newline,
        code: block_code,
        fences,
        hr: Re::new(hr, ""),
        heading,
        blockquote,
        list,
        html,
        def,
        table: Re::new(&gfm_table, ""),
        lheading: lheading_gfm,
        paragraph,
        text: block_text,
    };

    // Inline-level grammar.
    let punctuation_src = r"[\p{P}\p{S}]";
    let punctuation_or_space = r"[\s\p{P}\p{S}]";
    let punctuation = edit(r"^((?![*_])punctSpace)", "u")
        .replace_g("punctSpace", punctuation_or_space)
        .get();
    let punctuation_gfm = r"(?!~)[\p{P}\p{S}]";
    let block_skip = edit(r"link|precode-code|html", "g")
        .replace(
            "link",
            r"\[(?:[^\[\]`]|(?<a>`+)[^`]+\k<a>(?!`))*?\]\((?:\\[\s\S]|[^\\\(\)]|\((?:\\[\s\S]|[^\\\(\)])*\))*\)",
        )
        .replace("precode-", "(?<!`)()")
        .replace("code", r"(?<b>`+)[^`]+\k<b>(?!`)")
        .replace("html", r"<(?! )[^<>]*?>")
        .get();
    let em_strong_l_delim = edit(
        r"^(?:\*+(?:((?!\*)punct)|([^\s*]))?)|^_+(?:((?!_)punct)|([^\s_]))?",
        "u",
    )
    .replace_g("punct", punctuation_gfm)
    .get();
    let any_punctuation = edit(r"\\(punct)", "gu")
        .replace_g("punct", punctuation_src)
        .get();
    let autolink = edit(r"^<(scheme:[^\s\x00-\x1f<>]*|email)>", "")
        .replace("scheme", r"[a-zA-Z][a-zA-Z0-9+.-]{1,31}")
        .replace(
            "email",
            r"[a-zA-Z0-9.!#$%&'*+/=?^_`{|}~-]+(@)[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?(?:\.[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?)+(?![-_])",
        )
        .get();
    let inline_comment = edit(comment, "").replace("(?:-->|$)", "-->").src();
    let tag = edit(
        concat!(
            "^comment",
            r"|^</[a-zA-Z][\w:-]*\s*>",
            r"|^<[a-zA-Z][\w-]*(?:attribute)*?\s*/?>",
            r"|^<\?[\s\S]*?\?>",
            r"|^<![a-zA-Z]+\s[\s\S]*?>",
            r"|^<!\[CDATA\[[\s\S]*?\]\]>"
        ),
        "",
    )
    .replace("comment", &inline_comment)
    .replace(
        "attribute",
        r#"\s+[a-zA-Z:_][\w.:-]*(?:\s*=\s*"[^"]*"|\s*=\s*'[^']*'|\s*=\s*[^\s"'=<>`]+)?"#,
    )
    .get();
    let inline_label =
        r"(?:\[(?:\\[\s\S]|[^\[\]\\])*\]|\\[\s\S]|`+(?!`)[^`]*?`+(?!`)|``+(?=\])|[^\[\]\\`])*?";
    let link = edit(
        r"^!?\[(label)\]\(\s*(href)(?:(?:[ \t]+(?:\n[ \t]*)?|\n[ \t]*)(title))?\s*\)",
        "",
    )
    .replace("label", inline_label)
    .replace("href", r"<(?:\\.|[^\n<>\\])+>|[^ \t\n\x00-\x1f]+|(?=\))")
    .replace(
        "title",
        r#""(?:\\"?|[^"\\])*"|'(?:\\'?|[^'\\])*'|\((?:\\\)?|[^)\\])*\)"#,
    )
    .src();
    let reflink = edit(r"^!?\[(label)\]\[(ref)\]", "")
        .replace("label", inline_label)
        .replace("ref", block_label)
        .src();
    let nolink = edit(r"^!?\[(ref)\](?:\[\])?", "")
        .replace("ref", block_label)
        .src();
    let reflink_search = edit(r"reflink|nolink(?!\()", "g")
        .replace("reflink", &reflink)
        .replace("nolink", &nolink)
        .get();
    let protocol = r"[hH][tT][tT][pP][sS]?|[fF][tT][pP]";
    let inline = Inline {
        escape: Re::new(r##"^\\([!"#$%&'()*+,\-./:;<=>?@\[\]\\^_`{|}~])"##, ""),
        tag,
        link: Re::new(&link, ""),
        reflink: Re::new(&reflink, ""),
        nolink: Re::new(&nolink, ""),
        reflink_search,
        block_skip,
        any_punctuation,
        em_strong_l_delim,
        punctuation,
        code: Re::new(r"^(`+)([^`]|[^`][\s\S]*?[^`])\1(?!`)", ""),
        br: Re::new(r"^( {2,}|\\)\n(?!\s*$)", ""),
        autolink,
        url: edit(r"^((?:protocol):\/\/|www\.)(?:[a-zA-Z0-9\-]+\.?)+[^\s<]*|^email", "")
            .replace("protocol", protocol)
            .replace(
                "email",
                r"[A-Za-z0-9._+-]+(@)[a-zA-Z0-9-_]+(?:\.[a-zA-Z0-9-_]*[a-zA-Z0-9])+(?![-_])",
            )
            .get(),
        backpedal: Re::new(
            r#"(?:[^?!.,:;*_'"~()&]+|\([^)]*\)|&(?![a-zA-Z0-9]+;$)|[?!.,:;*_'"~)]+(?!$))+"#,
            "",
        ),
        text: edit(
            r"^(`+|~+|[^`~])(?:(?=[`~])|(?= {2,}\n)|(?=[a-zA-Z0-9.!#$%&'*+\/=?_`{\|}~-]+@)|[\s\S]*?(?:(?=[\\<!\[`*~_]|\b_|protocol:\/\/|www\.|$)|[^ ](?= {2,}\n)|[^a-zA-Z0-9.!#$%&'*+\/=?_`{\|}~-](?=[a-zA-Z0-9.!#$%&'*+\/=?_`{\|}~-]+@)))",
            "",
        )
        .replace("protocol", protocol)
        .get(),
    };
    Rules {
        other,
        block,
        inline,
    }
}

// marked-cjk-friendly 0.1.2.
const CJK: &str = r"\u1100-\u11ff\u20a9\u2329-\u232a\u2630-\u2637\u268a-\u268f\u2e80-\u2e99\u2e9b-\u2ef3\u2f00-\u2fd5\u2ff0-\u303e\u3041-\u3096\u3099-\u30ff\u3105-\u312f\u3131-\u318e\u3190-\u31e5\u31ef-\u321e\u3220-\u3247\u3250-\ua48c\ua490-\ua4c6\ua960-\ua97c\uac00-\ud7a3\ud7b0-\ud7c6\ud7cb-\ud7fb\uf900-\ufaff\ufe10-\ufe19\ufe30-\ufe52\ufe54-\ufe66\ufe68-\ufe6b\uff01-\uffbe\uffc2-\uffc7\uffca-\uffcf\uffd2-\uffd7\uffda-\uffdc\uffe0-\uffe6\uffe8-\uffee\u{16fe0}-\u{16fe4}\u{16ff0}-\u{16ff6}\u{17000}-\u{18cda}\u{18cff}-\u{18d20}\u{18d80}-\u{18df2}\u{18e00}-\u{19191}\u{191a0}-\u{191d2}\u{1aff0}-\u{1aff3}\u{1aff5}-\u{1affb}\u{1affd}-\u{1affe}\u{1b000}-\u{1b128}\u{1b132}\u{1b150}-\u{1b152}\u{1b155}\u{1b164}-\u{1b168}\u{1b170}-\u{1b2fb}\u{1d300}-\u{1d356}\u{1d360}-\u{1d376}\u{1f1ae}\u{1f200}\u{1f202}\u{1f210}-\u{1f219}\u{1f21b}-\u{1f22e}\u{1f230}-\u{1f231}\u{1f237}\u{1f23b}\u{1f240}-\u{1f248}\u{1f260}-\u{1f265}\u{1f7da}\u{20000}-\u{3fffd}";

pub struct Cjk {
    pub test: Re,
    pub punctuation: Re,
    pub r_delim_ast_gfm: Re,
    pub r_delim_und: Re,
}

fn r_delim_ast(punct: &str, punct_space: &str, not_punct_space: &str) -> Re {
    Re::new(
        &format!(
            r"^[^_*]*?__[^_*]*?\*[^_*]*?(?=__)|[^*]+(?=[^*])|(?!\*){punct}(\*+)(?=[\s]|$)|{not_punct_space}(\*+)(?!\*)(?={punct_space}|$)|(?!\*){punct_space}(\*+)(?={not_punct_space})|[\s](\*+)(?!\*)(?={punct})|(?!\*){punct}(\*+)(?!\*)(?={punct})|{not_punct_space}(\*+)(?={not_punct_space})"
        ),
        "gu",
    )
}

fn r_delim_und(punct: &str, punct_space: &str, not_punct_space: &str) -> Re {
    Re::new(
        &format!(
            r"^[^_*]*?\*\*[^_*]*?_[^_*]*?(?=\*\*)|[^_]+(?=[^_])|(?!_){punct}(_+)(?=[\s]|$)|{not_punct_space}(_+)(?!_)(?={punct_space}|$)|(?!_){punct_space}(_+)(?={not_punct_space})|[\s](_+)(?!_)(?={punct})|(?!_){punct}(_+)(?!_)(?={punct})"
        ),
        "gu",
    )
}

pub static CJK_RULES: LazyLock<Cjk> = LazyLock::new(|| {
    let punct = format!(r"[\p{{P}}\p{{S}}{CJK}]");
    let punct_space = format!(r"[\s\p{{P}}\p{{S}}{CJK}]");
    let not_punct_space = format!(r"[^\s\p{{P}}\p{{S}}{CJK}]");
    let punct_gfm = format!(r"(?!~)[\p{{P}}\p{{S}}{CJK}]");
    let punct_space_gfm = format!(r"(?!~)[\s\p{{P}}\p{{S}}{CJK}]");
    let not_punct_space_gfm = format!(r"(?:[^\s\p{{P}}\p{{S}}{CJK}]|~)");
    Cjk {
        test: Re::new(&format!("[{CJK}]"), "u"),
        punctuation: Re::new(&format!(r"^((?![*_])[\s\p{{P}}\p{{S}}{CJK}])"), "u"),
        r_delim_ast_gfm: r_delim_ast(&punct_gfm, &punct_space_gfm, &not_punct_space_gfm),
        r_delim_und: r_delim_und(&punct, &punct_space, &not_punct_space),
    }
});

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pattern_compiles() {
        let r = &*RULES;
        assert!(r.block.heading.test("# a"));
        assert!(CJK_RULES.test.test("中"));
        assert!(!CJK_RULES.test.test("a"));
    }
}
