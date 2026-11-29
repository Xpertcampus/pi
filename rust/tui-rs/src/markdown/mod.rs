//! `packages/tui/src/components/markdown.ts`: the `Markdown` component, its token, block and render caches.
//! Shared with markdown-rs (copied from rust/markdown-rs/src/port/markdown.rs): the theme's data styles became the
//! theme functions, the wrapper's highlight and transform templates became callbacks, and the component is a
//! [`Component`].
//!
//! Widths are integers held as `f64`, so the table arithmetic (`Math.floor` of ratios) runs as in JS. The token and
//! block caches are plain fields: the original holds them in `WeakRef`s, which a synchronous run never sees collected.

mod latex;
mod lexer;
mod rules;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use serde_json::{Value, json};

use crate::js;
use crate::tui::Component;
use crate::utils::{apply_background_to_line, spaces, width_of, wrap_text_with_ansi};
use latex::render_latex;
use lexer::{Id, L, Lexer, Shape, js_trim, units};
use rules::Re;
use std::sync::LazyLock;

/// A theme function (`(text) => string`); `None` leaves text unchanged.
pub type Style = Option<Rc<dyn Fn(&str) -> String>>;

/// `highlightCode(code, lang)`: the highlighted lines.
pub type Highlight = Rc<dyn Fn(&str, Option<&str>) -> Vec<String>>;

/// `transform(markdown, availableWidth)`.
pub type Transform = Rc<dyn Fn(&str, f64) -> String>;

pub fn wrap(style: &Style, text: &str) -> String {
    match style {
        Some(f) => f(text),
        None => text.to_string(),
    }
}

#[derive(Default)]
pub struct Theme {
    pub heading: Style,
    pub link: Style,
    pub link_url: Style,
    pub code: Style,
    pub code_block: Style,
    pub code_block_border: Style,
    pub quote: Style,
    pub quote_border: Style,
    pub hr: Style,
    pub list_bullet: Style,
    pub bold: Style,
    pub italic: Style,
    pub strikethrough: Style,
    pub underline: Style,
    pub highlight_code: Option<Highlight>,
    pub code_block_indent: Option<String>,
}

#[derive(Default)]
pub struct TextStyle {
    pub color: Style,
    pub bg_color: Style,
    pub bold: bool,
    pub italic: bool,
    pub strikethrough: bool,
    pub underline: bool,
}

#[derive(Default)]
pub struct Options {
    pub preserve_ordered_list_markers: bool,
    pub preserve_backslash_escapes: bool,
    pub render_latex: bool,
    pub transform: Option<Transform>,
    /// `getCapabilities().hyperlinks`.
    pub hyperlinks: bool,
}

struct Block {
    width: f64,
    next_token_type: Option<&'static str>,
    lines: Vec<String>,
    highlighted_code: HashMap<String, Vec<String>>,
}

#[derive(Clone)]
enum Apply {
    Default,
    Heading { h1: bool },
    Identity,
}

#[derive(Clone)]
struct Ctx {
    apply: Apply,
    style_prefix: String,
}

struct Re2 {
    ordered_marker: Re,
    unordered_marker: Re,
    html_comment: Re,
    whitespace: Re,
    leading_blank: Re,
    fence_marker: Re,
}

static RE: LazyLock<Re2> = LazyLock::new(|| Re2 {
    ordered_marker: Re::new(r"^(?: {0,3})(\d{1,9}[.)])[ \t]+", ""),
    unordered_marker: Re::new(r"^(?: {0,3})([-+*])(?:[ \t]+|(?=\r?\n|$))", ""),
    html_comment: Re::new(r"<!--[\s\S]*?(?:-->|$)", "g"),
    whitespace: Re::new(r"\s+", ""),
    leading_blank: Re::new(r"^[ \t]+", ""),
    fence_marker: Re::new(r"^(`{3,}|~{3,})", ""),
});

const MAX_HYPERLINK_URL_LENGTH: usize = 8192;

/// terminal-image.ts `isImageLine`.
fn is_image_line(line: &str) -> bool {
    line.contains("\x1b_G") || line.contains("\x1b]1337;File=")
}

/// terminal-image.ts `hyperlink`.
fn hyperlink(text: &str, url: &str) -> String {
    if units(url) > MAX_HYPERLINK_URL_LENGTH {
        return text.to_string();
    }
    format!("\x1b]8;;{url}\x1b\\{text}\x1b]8;;\x1b\\")
}

fn strip_html_comments(html: &str) -> String {
    RE.html_comment.replace_all(html, |_| String::new())
}

/// `renderLatex(source, { display })` as a string, `None` for `undefined`.
fn latex(source: &str, display: bool) -> Result<Option<String>, String> {
    let options = if display {
        json!({ "display": true })
    } else {
        js::undefined()
    };
    let out = render_latex(source.to_string(), options)?;
    Ok(match &out {
        Value::String(s) => Some(s.clone()),
        v => js::string_units(v).map(|u| String::from_utf16_lossy(&u)),
    })
}

/// markdown.ts `trimPartialClosingFences`.
fn trim_partial_closing_fences(lx: &mut Lexer, list: L) {
    let Some(&id) = lx.lists[list].last() else {
        return;
    };
    match lx.toks[id].ty {
        "list" => {
            if let Some(&item) = lx.toks[id].items.last()
                && let Some(l) = lx.toks[item].tokens
            {
                trim_partial_closing_fences(lx, l);
            }
            return;
        }
        "blockquote" => {
            if let Some(l) = lx.toks[id].tokens {
                trim_partial_closing_fences(lx, l);
            }
            return;
        }
        "code" => {}
        _ => return,
    }
    let t = &mut lx.toks[id];
    let Some(marker) = RE.fence_marker.exec(&t.raw).map(|m| m.s(1).to_string()) else {
        return;
    };
    let last_line = t.raw.rsplit('\n').next().unwrap_or("");
    let n = units(last_line);
    let first = &marker[..1];
    if last_line.is_empty() || n >= units(&marker) || last_line != first.repeat(n) {
        return;
    }
    let len = units(&t.text);
    let text = lexer::slice_units(&t.text, 0, len.saturating_sub(n));
    t.text = text.strip_suffix('\n').unwrap_or(&text).to_string();
}

/// markdown.ts `removeHtmlCommentBlocks`.
fn remove_html_comment_blocks(lx: &mut Lexer, list: L) {
    let mut i = lx.lists[list].len() as i64 - 1;
    while i >= 0 {
        let id = lx.lists[list][i as usize];
        match lx.toks[id].ty {
            "list" => {
                for item in lx.toks[id].items.clone() {
                    if let Some(l) = lx.toks[item].tokens {
                        remove_html_comment_blocks(lx, l);
                    }
                }
            }
            "blockquote" => {
                if let Some(l) = lx.toks[id].tokens {
                    remove_html_comment_blocks(lx, l);
                }
            }
            "html" if js_trim(&strip_html_comments(&lx.toks[id].raw)).is_empty() => {
                let ty = |lx: &Lexer, j: i64| -> Option<&'static str> {
                    usize::try_from(j)
                        .ok()
                        .and_then(|j| lx.lists[list].get(j))
                        .map(|&t| lx.toks[t].ty)
                };
                lx.lists[list].remove(i as usize);
                if ty(lx, i) == Some("space") && (i == 0 || ty(lx, i - 1) == Some("space")) {
                    lx.lists[list].remove(i as usize);
                } else if i == lx.lists[list].len() as i64 && ty(lx, i - 1) == Some("space") {
                    i -= 1;
                    lx.lists[list].remove(i as usize);
                }
            }
            _ => {}
        }
        i -= 1;
    }
}

/// What `Markdown` lexes `text` into: the tab-expanded text, lexed and post-processed. `None` for blank text.
fn parse(normalized: &str) -> Result<Lexer, String> {
    let mut lx = Lexer::lex(normalized);
    if let Some(e) = lx.error.take() {
        return Err(e);
    }
    trim_partial_closing_fences(&mut lx, 0);
    remove_html_comment_blocks(&mut lx, 0);
    Ok(lx)
}

fn is_blank(text: &str) -> bool {
    text.is_empty() || js_trim(text).is_empty()
}

struct State {
    text: String,
    padding_x: f64,
    padding_y: f64,
    default_text_style: Option<TextStyle>,
    theme: Theme,
    options: Options,
    default_style_prefix: Option<String>,
    cached_text: Option<String>,
    cached_width: Option<f64>,
    cached_lines: Option<Vec<String>>,
    cached_tokens: Option<(String, Lexer)>,
    blocks: Option<HashMap<String, Block>>,
    block_highlighted_code: Option<HashMap<String, Vec<String>>>,
}

impl State {
    pub fn new(
        text: String,
        padding_x: f64,
        padding_y: f64,
        theme: Theme,
        default_text_style: Option<TextStyle>,
        options: Options,
    ) -> State {
        State {
            text,
            padding_x,
            padding_y,
            default_text_style,
            theme,
            options,
            default_style_prefix: None,
            cached_text: None,
            cached_width: None,
            cached_lines: None,
            cached_tokens: None,
            blocks: None,
            block_highlighted_code: None,
        }
    }

    pub fn set_text(&mut self, text: String) {
        self.text = text;
        self.clear_render_cache();
    }

    pub fn invalidate(&mut self) {
        self.clear_render_cache();
        self.blocks = None;
        self.default_style_prefix = None;
    }

    fn clear_render_cache(&mut self) {
        self.cached_text = None;
        self.cached_width = None;
        self.cached_lines = None;
    }

    pub fn render(&mut self, width: f64) -> Result<Vec<String>, String> {
        if let Some(lines) = &self.cached_lines
            && self.cached_text.as_deref() == Some(self.text.as_str())
            && self.cached_width == Some(width)
        {
            return Ok(lines.clone());
        }

        let content_width = 1f64.max(width - self.padding_x * 2.0);
        let text = match &self.options.transform {
            Some(transform) => transform(&self.text, content_width),
            None => self.text.clone(),
        };

        if is_blank(&text) {
            self.blocks = None;
            self.cached_text = Some(self.text.clone());
            self.cached_width = Some(width);
            self.cached_lines = Some(Vec::new());
            return Ok(Vec::new());
        }

        let normalized = text.replace('\t', "   ");
        let mut doc = match self.cached_tokens.take() {
            Some((source, lx)) if source == normalized => lx,
            _ => parse(&normalized)?,
        };

        let reuse_blocks = doc.links.is_empty();
        let mut previous = self.blocks.take();
        let mut blocks: HashMap<String, Block> = HashMap::new();
        let mut content_lines = Vec::new();
        let root = doc.lists[0].clone();
        let mut result = Ok(());
        for (i, &token) in root.iter().enumerate() {
            let next = root.get(i + 1).map(|&t| doc.toks[t].ty);
            let raw = doc.toks[token].raw.clone();
            let reused = if reuse_blocks {
                blocks
                    .remove(&raw)
                    .or_else(|| previous.as_mut().and_then(|p| p.remove(&raw)))
            } else {
                None
            };
            let mut block = reused.unwrap_or(Block {
                width: -1.0,
                next_token_type: next,
                lines: Vec::new(),
                highlighted_code: HashMap::new(),
            });
            if block.width != width || block.next_token_type != next {
                result = self.render_block(&doc, &mut block, token, next, width, content_width);
                if result.is_err() {
                    break;
                }
            }
            content_lines.extend(block.lines.iter().cloned());
            if reuse_blocks {
                blocks.insert(raw, block);
            }
        }
        self.blocks = Some(blocks);
        doc.error = None;
        self.cached_tokens = Some((normalized, doc));
        result?;

        let empty_line = spaces(width)?;
        let mut empty_lines = Vec::new();
        for _ in 0..self.padding_y as usize {
            let line = match self.default_text_style.as_ref().map(|s| &s.bg_color) {
                Some(bg @ Some(_)) => {
                    apply_background_to_line(&empty_line, width, |t| wrap(bg, t))?
                }
                _ => empty_line.clone(),
            };
            empty_lines.push(line);
        }
        let mut lines = empty_lines.clone();
        lines.extend(content_lines);
        lines.extend(empty_lines);

        self.cached_text = Some(self.text.clone());
        self.cached_width = Some(width);
        self.cached_lines = Some(lines.clone());
        Ok(if lines.is_empty() {
            vec![String::new()]
        } else {
            lines
        })
    }

    fn render_block(
        &mut self,
        doc: &Lexer,
        block: &mut Block,
        token: Id,
        next: Option<&'static str>,
        width: f64,
        content_width: f64,
    ) -> Result<(), String> {
        self.block_highlighted_code = Some(std::mem::take(&mut block.highlighted_code));
        let margin = spaces(self.padding_x)?;
        let bg = self
            .default_text_style
            .as_ref()
            .and_then(|s| s.bg_color.clone());
        let mut token_lines = Vec::new();
        for line in self.render_token(doc, token, content_width, next, None)? {
            if is_image_line(&line) {
                token_lines.extend(line.split('\n').map(str::to_string));
            } else {
                token_lines.push(line);
            }
        }
        let mut lines = Vec::new();
        for line in token_lines {
            if is_image_line(&line) {
                lines.push(line);
                continue;
            }
            for wrapped in wrap_text_with_ansi(line, content_width)? {
                let with_margins = format!("{margin}{wrapped}{margin}");
                if bg.is_some() {
                    lines.push(apply_background_to_line(&with_margins, width, |t| {
                        wrap(&bg, t)
                    })?);
                } else {
                    let padding = spaces(0f64.max(width - width_of(&with_margins)))?;
                    lines.push(with_margins + &padding);
                }
            }
        }
        block.highlighted_code = self.block_highlighted_code.take().unwrap_or_default();
        block.lines = lines;
        block.width = width;
        block.next_token_type = next;
        Ok(())
    }

    fn apply_default_style(&self, text: &str) -> String {
        let Some(s) = &self.default_text_style else {
            return text.to_string();
        };
        let mut styled = wrap(&s.color, text);
        if s.bold {
            styled = wrap(&self.theme.bold, &styled);
        }
        if s.italic {
            styled = wrap(&self.theme.italic, &styled);
        }
        if s.strikethrough {
            styled = wrap(&self.theme.strikethrough, &styled);
        }
        if s.underline {
            styled = wrap(&self.theme.underline, &styled);
        }
        styled
    }

    fn get_default_style_prefix(&mut self) -> String {
        if self.default_text_style.is_none() {
            return String::new();
        }
        if let Some(p) = &self.default_style_prefix {
            return p.clone();
        }
        let prefix = prefix_of(&self.apply_default_style("\0"));
        self.default_style_prefix = Some(prefix.clone());
        prefix
    }

    fn heading_style(&self, h1: bool, text: &str) -> String {
        let inner = if h1 {
            wrap(&self.theme.underline, text)
        } else {
            text.to_string()
        };
        wrap(&self.theme.heading, &wrap(&self.theme.bold, &inner))
    }

    fn apply(&self, apply: &Apply, text: &str) -> String {
        match apply {
            Apply::Default => self.apply_default_style(text),
            Apply::Heading { h1 } => self.heading_style(*h1, text),
            Apply::Identity => text.to_string(),
        }
    }

    fn render_token(
        &mut self,
        doc: &Lexer,
        token: Id,
        width: f64,
        next: Option<&'static str>,
        ctx: Option<&Ctx>,
    ) -> Result<Vec<String>, String> {
        let t = &doc.toks[token];
        let spaced = next.is_some_and(|n| n != "space");
        let mut lines = Vec::new();
        match t.ty {
            "heading" => {
                let h1 = t.depth == 1;
                let prefix = format!("{} ", "#".repeat(t.depth));
                let hctx = Ctx {
                    apply: Apply::Heading { h1 },
                    style_prefix: prefix_of(&self.heading_style(h1, "\0")),
                };
                let text = self.render_inline(doc, list(doc, t.tokens), Some(&hctx))?;
                lines.push(if t.depth >= 3 {
                    self.heading_style(h1, &prefix) + &text
                } else {
                    text
                });
                if spaced {
                    lines.push(String::new());
                }
            }
            "paragraph" => {
                lines.push(self.render_inline(doc, list(doc, t.tokens), ctx)?);
                if next.is_some_and(|n| n != "list" && n != "space") {
                    lines.push(String::new());
                }
            }
            "text" => lines.push(self.render_inline(doc, &[token], ctx)?),
            "latexBlock" => {
                let mut rendered = if !t.pending && self.options.render_latex {
                    latex(&t.text, true)?
                } else {
                    None
                };
                if rendered
                    .as_ref()
                    .is_none_or(|r| r.split('\n').any(|l| width_of(l) > width))
                {
                    rendered = Some(js_trim(&t.raw).to_string());
                }
                for line in rendered.unwrap_or_default().split('\n') {
                    lines.push(self.apply_default_style(line));
                }
                if spaced {
                    lines.push(String::new());
                }
            }
            "code" => {
                let indent = self
                    .theme
                    .code_block_indent
                    .clone()
                    .unwrap_or_else(|| "  ".into());
                let lang = (t.shape == Shape::CodeFenced).then_some(t.lang.as_str());
                lines.push(wrap(
                    &self.theme.code_block_border,
                    &format!("```{}", lang.unwrap_or("")),
                ));
                if let Some(highlight) = self.theme.highlight_code.clone() {
                    let key = format!("{}\0{}", lang.unwrap_or(""), t.text);
                    let cached = self
                        .block_highlighted_code
                        .as_ref()
                        .and_then(|m| m.get(&key))
                        .cloned();
                    let highlighted = match cached {
                        Some(h) => h,
                        None => {
                            let h = highlight(&t.text, lang);
                            if let Some(m) = self.block_highlighted_code.as_mut() {
                                m.insert(key, h.clone());
                            }
                            h
                        }
                    };
                    for line in highlighted {
                        lines.push(format!("{indent}{line}"));
                    }
                } else {
                    for line in t.text.split('\n') {
                        lines.push(format!("{indent}{}", wrap(&self.theme.code_block, line)));
                    }
                }
                lines.push(wrap(&self.theme.code_block_border, "```"));
                if spaced {
                    lines.push(String::new());
                }
            }
            "list" => lines.extend(self.render_list(doc, token, 0, width, ctx)?),
            "table" => lines.extend(self.render_table(doc, token, width, next, ctx)?),
            "blockquote" => {
                let quote_style =
                    |m: &State, s: &str| wrap(&m.theme.quote, &wrap(&m.theme.italic, s));
                let quote_prefix = prefix_of(&quote_style(self, "\0"));
                let children = list(doc, t.tokens).to_vec();
                if width < 3.0 {
                    for (i, &child) in children.iter().enumerate() {
                        let n = children.get(i + 1).map(|&c| doc.toks[c].ty);
                        lines.extend(self.render_token(doc, child, width, n, ctx)?);
                    }
                    return Ok(lines);
                }
                let quote_width = width - 2.0;
                let qctx = Ctx {
                    apply: Apply::Identity,
                    style_prefix: quote_prefix.clone(),
                };
                let mut quote_lines = Vec::new();
                for (i, &child) in children.iter().enumerate() {
                    let n = children.get(i + 1).map(|&c| doc.toks[c].ty);
                    quote_lines.extend(self.render_token(
                        doc,
                        child,
                        quote_width,
                        n,
                        Some(&qctx),
                    )?);
                }
                while quote_lines.last().is_some_and(String::is_empty) {
                    quote_lines.pop();
                }
                for line in quote_lines {
                    let styled = if quote_prefix.is_empty() {
                        quote_style(self, &line)
                    } else {
                        quote_style(
                            self,
                            &line.replace("\x1b[0m", &format!("\x1b[0m{quote_prefix}")),
                        )
                    };
                    for w in wrap_text_with_ansi(styled, quote_width)? {
                        lines.push(wrap(&self.theme.quote_border, "│ ") + &w);
                    }
                }
                if spaced {
                    lines.push(String::new());
                }
            }
            "hr" => {
                lines.push(wrap(&self.theme.hr, &"─".repeat(width.min(80.0) as usize)));
                if spaced {
                    lines.push(String::new());
                }
            }
            "html" => lines.push(self.apply_default_style(js_trim(&strip_html_comments(&t.raw)))),
            "space" => lines.push(String::new()),
            _ => {
                if t.has_text() {
                    lines.push(t.text.clone());
                }
            }
        }
        Ok(lines)
    }

    fn render_inline(
        &mut self,
        doc: &Lexer,
        tokens: &[Id],
        ctx: Option<&Ctx>,
    ) -> Result<String, String> {
        let resolved = match ctx {
            Some(c) => c.clone(),
            None => Ctx {
                apply: Apply::Default,
                style_prefix: self.get_default_style_prefix(),
            },
        };
        let prefix = resolved.style_prefix.clone();
        let nl = |m: &State, text: &str| {
            text.split('\n')
                .map(|s| m.apply(&resolved.apply, s))
                .collect::<Vec<_>>()
                .join("\n")
        };
        let mut result = String::new();
        let mut drop_leading_space = false;
        for (i, &id) in tokens.iter().enumerate() {
            let t = &doc.toks[id];
            let has_children = t.tokens.is_some_and(|l| !doc.lists[l].is_empty());
            let mut text = t.text.as_str();
            let trimmed;
            if drop_leading_space && t.ty == "text" && !has_children && RE.leading_blank.test(text)
            {
                trimmed = RE.leading_blank.replace(text, |_| String::new());
                text = &trimmed;
            }
            drop_leading_space = false;
            match t.ty {
                "latex" => {
                    let rendered = if !t.pending && self.options.render_latex {
                        latex(&t.text, false)?.unwrap_or_else(|| t.raw.clone())
                    } else {
                        t.raw.clone()
                    };
                    result += &nl(self, &rendered);
                }
                "escape" => {
                    let s = if self.options.preserve_backslash_escapes {
                        &t.raw
                    } else {
                        text
                    };
                    result += &nl(self, s);
                }
                "text" => {
                    if has_children {
                        result += &self.render_inline(doc, list(doc, t.tokens), Some(&resolved))?;
                    } else {
                        result += &nl(self, text);
                    }
                }
                "paragraph" => {
                    result += &self.render_inline(doc, list(doc, t.tokens), Some(&resolved))?;
                }
                "strong" | "em" | "del" => {
                    let inner = self.render_inline(doc, list(doc, t.tokens), Some(&resolved))?;
                    let style = match t.ty {
                        "strong" => &self.theme.bold,
                        "em" => &self.theme.italic,
                        _ => &self.theme.strikethrough,
                    };
                    result += &(wrap(style, &inner) + &prefix);
                }
                "codespan" => result += &(wrap(&self.theme.code, text) + &prefix),
                "link" => {
                    let link_text =
                        self.render_inline(doc, list(doc, t.tokens), Some(&resolved))?;
                    let styled = wrap(&self.theme.link, &wrap(&self.theme.underline, &link_text));
                    if self.options.hyperlinks {
                        result += &(hyperlink(&styled, &t.href) + &prefix);
                    } else {
                        let cmp = t.href.strip_prefix("mailto:").unwrap_or(&t.href);
                        if t.text == t.href || t.text == cmp {
                            result += &(styled + &prefix);
                        } else {
                            result += &(styled
                                + &wrap(&self.theme.link_url, &format!(" ({})", t.href))
                                + &prefix);
                        }
                    }
                }
                "br" => result.push('\n'),
                "html" => {
                    if t.raw.starts_with("<!--") {
                        drop_leading_space =
                            i == 0 || doc.toks[tokens[i - 1]].raw.ends_with([' ', '\t']);
                    } else {
                        result += &nl(self, &t.raw);
                    }
                }
                _ => {
                    if t.has_text() {
                        result += &nl(self, text);
                    }
                }
            }
        }
        while !prefix.is_empty() && result.ends_with(&prefix) {
            result.truncate(result.len() - prefix.len());
        }
        Ok(result)
    }

    fn render_list(
        &mut self,
        doc: &Lexer,
        token: Id,
        depth: usize,
        width: f64,
        ctx: Option<&Ctx>,
    ) -> Result<Vec<String>, String> {
        let t = &doc.toks[token];
        let mut lines = Vec::new();
        let indent = "    ".repeat(depth);
        let start = t.start.map_or(1, u64::from);
        let n = t.items.len();
        for (i, &item) in t.items.iter().enumerate() {
            let it = &doc.toks[item];
            let numbered = || format!("{}. ", start + i as u64);
            let bullet = if t.ordered {
                if self.options.preserve_ordered_list_markers {
                    RE.ordered_marker
                        .exec(&it.raw)
                        .map_or_else(numbered, |m| format!("{} ", m.s(1)))
                } else {
                    numbered()
                }
            } else if self.options.preserve_ordered_list_markers {
                RE.unordered_marker
                    .exec(&it.raw)
                    .map_or_else(|| "- ".into(), |m| format!("{} ", m.s(1)))
            } else {
                "- ".into()
            };
            let task = if it.task {
                format!("[{}] ", if it.checked == Some(true) { "x" } else { " " })
            } else {
                String::new()
            };
            let marker = bullet + &task;
            let first_prefix = indent.clone() + &wrap(&self.theme.list_bullet, &marker);
            let continuation = indent.clone() + &" ".repeat(width_of(&marker) as usize);
            let item_width = 1f64.max(width - width_of(&first_prefix));
            let mut rendered_any = false;
            for &child in list(doc, it.tokens) {
                if doc.toks[child].ty == "list" {
                    lines.extend(self.render_list(doc, child, depth + 1, width, ctx)?);
                    rendered_any = true;
                    continue;
                }
                for line in self.render_token(doc, child, item_width, None, ctx)? {
                    for w in wrap_text_with_ansi(line, item_width)? {
                        let p = if rendered_any {
                            &continuation
                        } else {
                            &first_prefix
                        };
                        lines.push(format!("{p}{w}"));
                        rendered_any = true;
                    }
                }
            }
            if !rendered_any {
                lines.push(first_prefix.clone());
            }
            if t.loose && i != n - 1 {
                lines.push(String::new());
            }
        }
        Ok(lines)
    }

    fn longest_word_width(text: &str, max_width: f64) -> f64 {
        let longest = RE
            .whitespace
            .split(text)
            .into_iter()
            .filter(|w| !w.is_empty())
            .map(width_of)
            .fold(0.0, f64::max);
        longest.min(max_width)
    }

    fn wrap_cell_text(
        text: String,
        max_width: f64,
        style_prefix: &str,
    ) -> Result<Vec<String>, String> {
        let lines = wrap_text_with_ansi(text, 1f64.max(max_width))?;
        let n = lines.len();
        Ok(lines
            .into_iter()
            .enumerate()
            .map(|(i, line)| {
                let reset = if i < n - 1 {
                    "\x1b[22;23;24;25;27;28;29;39m"
                } else {
                    ""
                };
                format!("{line}{reset}{style_prefix}")
            })
            .collect())
    }

    fn render_table(
        &mut self,
        doc: &Lexer,
        token: Id,
        available_width: f64,
        next: Option<&'static str>,
        ctx: Option<&Ctx>,
    ) -> Result<Vec<String>, String> {
        let t = &doc.toks[token];
        let mut lines = Vec::new();
        let num_cols = t.header.len();
        if num_cols == 0 {
            return Ok(lines);
        }
        let cols = num_cols as f64;
        let border_overhead = 3.0 * cols + 1.0;
        let available_for_cells = available_width - border_overhead;
        if available_for_cells < cols {
            let mut fallback = if t.raw.is_empty() {
                Vec::new()
            } else {
                wrap_text_with_ansi(t.raw.clone(), available_width)?
            };
            if next.is_some_and(|n| n != "space") {
                fallback.push(String::new());
            }
            return Ok(fallback);
        }
        let max_unbroken_word_width = 30.0;
        let mut natural = vec![0.0; num_cols];
        let mut min_words = vec![0.0; num_cols];
        for (i, cell) in t.header.iter().enumerate() {
            let text = self.render_inline(doc, &doc.lists[cell.tokens], ctx)?;
            natural[i] = width_of(&text);
            min_words[i] = 1f64.max(Self::longest_word_width(&text, max_unbroken_word_width));
        }
        for row in &t.rows {
            for (i, cell) in row.iter().enumerate() {
                let text = self.render_inline(doc, &doc.lists[cell.tokens], ctx)?;
                natural[i] = natural[i].max(width_of(&text));
                min_words[i] = (if min_words[i] == 0.0 {
                    1.0
                } else {
                    min_words[i]
                })
                .max(Self::longest_word_width(&text, max_unbroken_word_width));
            }
        }

        let mut min_cols = min_words.clone();
        let mut min_cells: f64 = min_cols.iter().sum();
        if min_cells > available_for_cells {
            min_cols = vec![1.0; num_cols];
            let remaining = available_for_cells - cols;
            if remaining > 0.0 {
                let total_weight: f64 = min_words.iter().map(|w| 0f64.max(w - 1.0)).sum();
                let growth: Vec<f64> = min_words
                    .iter()
                    .map(|w| {
                        let weight = 0f64.max(w - 1.0);
                        if total_weight > 0.0 {
                            ((weight / total_weight) * remaining).floor()
                        } else {
                            0.0
                        }
                    })
                    .collect();
                for i in 0..num_cols {
                    min_cols[i] += growth[i];
                }
                let allocated: f64 = growth.iter().sum();
                let mut leftover = remaining - allocated;
                let mut i = 0;
                while leftover > 0.0 && i < num_cols {
                    min_cols[i] += 1.0;
                    leftover -= 1.0;
                    i += 1;
                }
            }
            min_cells = min_cols.iter().sum();
        }

        let total_natural: f64 = natural.iter().sum::<f64>() + border_overhead;
        let widths: Vec<f64> = if total_natural <= available_width {
            natural
                .iter()
                .zip(&min_cols)
                .map(|(w, m)| w.max(*m))
                .collect()
        } else {
            let total_grow: f64 = natural
                .iter()
                .zip(&min_cols)
                .map(|(w, m)| 0f64.max(w - m))
                .sum();
            let extra = 0f64.max(available_for_cells - min_cells);
            let mut widths: Vec<f64> = min_cols
                .iter()
                .zip(&natural)
                .map(|(m, n)| {
                    let delta = 0f64.max(n - m);
                    let grow = if total_grow > 0.0 {
                        ((delta / total_grow) * extra).floor()
                    } else {
                        0.0
                    };
                    m + grow
                })
                .collect();
            let allocated: f64 = widths.iter().sum();
            let mut remaining = available_for_cells - allocated;
            while remaining > 0.0 {
                let mut grew = false;
                let mut i = 0;
                while i < num_cols && remaining > 0.0 {
                    if widths[i] < natural[i] {
                        widths[i] += 1.0;
                        remaining -= 1.0;
                        grew = true;
                    }
                    i += 1;
                }
                if !grew {
                    break;
                }
            }
            widths
        };

        let dashes = |sep: &str| {
            widths
                .iter()
                .map(|&w| "─".repeat(w as usize))
                .collect::<Vec<_>>()
                .join(sep)
        };
        lines.push(format!("┌─{}─┐", dashes("─┬─")));
        let style_prefix = ctx.map_or("", |c| c.style_prefix.as_str()).to_string();
        let mut header_cells = Vec::new();
        for (i, cell) in t.header.iter().enumerate() {
            let text = self.render_inline(doc, &doc.lists[cell.tokens], ctx)?;
            header_cells.push(Self::wrap_cell_text(text, widths[i], &style_prefix)?);
        }
        let count = header_cells.iter().map(Vec::len).max().unwrap_or(0);
        for li in 0..count {
            let mut parts = Vec::new();
            for (ci, cell_lines) in header_cells.iter().enumerate() {
                let text = cell_lines.get(li).map_or("", String::as_str);
                let padded = format!("{text}{}", spaces(0f64.max(widths[ci] - width_of(text)))?);
                parts.push(wrap(&self.theme.bold, &padded));
            }
            lines.push(format!("│ {} │", parts.join(" │ ")));
        }
        let separator = format!("├─{}─┤", dashes("─┼─"));
        lines.push(separator.clone());
        for (ri, row) in t.rows.iter().enumerate() {
            let mut row_cells = Vec::new();
            for (i, cell) in row.iter().enumerate() {
                let text = self.render_inline(doc, &doc.lists[cell.tokens], ctx)?;
                row_cells.push(Self::wrap_cell_text(text, widths[i], &style_prefix)?);
            }
            let count = row_cells.iter().map(Vec::len).max().unwrap_or(0);
            for li in 0..count {
                let mut parts = Vec::new();
                for (ci, cell_lines) in row_cells.iter().enumerate() {
                    let text = cell_lines.get(li).map_or("", String::as_str);
                    parts.push(format!(
                        "{text}{}",
                        spaces(0f64.max(widths[ci] - width_of(text)))?
                    ));
                }
                lines.push(format!("│ {} │", parts.join(" │ ")));
            }
            if ri + 1 < t.rows.len() {
                lines.push(separator.clone());
            }
        }
        lines.push(format!("└─{}─┘", dashes("─┴─")));
        if next.is_some_and(|n| n != "space") {
            lines.push(String::new());
        }
        Ok(lines)
    }
}

/// `Markdown`: the component. A render error is what the original throws from `render`, uncaught.
pub struct Markdown(RefCell<State>);

impl Markdown {
    pub fn new(
        text: &str,
        padding_x: f64,
        padding_y: f64,
        theme: Theme,
        default_text_style: Option<TextStyle>,
        options: Options,
    ) -> Markdown {
        Markdown(RefCell::new(State::new(
            text.to_string(),
            padding_x,
            padding_y,
            theme,
            default_text_style,
            options,
        )))
    }

    /// `setText(text)`.
    pub fn set_text(&self, text: &str) {
        self.0.borrow_mut().set_text(text.to_string());
    }
}

impl Component for Markdown {
    fn render(&self, width: f64) -> Vec<String> {
        let result = self.0.borrow_mut().render(width);
        result.unwrap_or_else(|e| {
            crate::runtime::uncaught(&e);
            Vec::new()
        })
    }

    fn invalidate(&self) {
        self.0.borrow_mut().invalidate();
    }
}

/// `getStylePrefix`: what a style writes before its text (found with a `\0` sentinel).
fn prefix_of(styled: &str) -> String {
    styled
        .find('\0')
        .map_or(String::new(), |i| styled[..i].to_string())
}

fn list(doc: &Lexer, l: Option<L>) -> &[Id] {
    l.map_or(&[], |l| &doc.lists[l])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_through_the_theme_functions_and_the_highlighter() {
        let theme = Theme {
            bold: Some(Rc::new(|t: &str| format!("<b>{t}</b>"))),
            code_block_border: Some(Rc::new(|t: &str| format!("[{t}]"))),
            highlight_code: Some(Rc::new(|code: &str, lang: Option<&str>| {
                code.split('\n')
                    .map(|l| format!("{}:{l}", lang.unwrap_or("-")))
                    .collect()
            })),
            ..Theme::default()
        };
        let options = Options {
            render_latex: true,
            ..Options::default()
        };
        let md = Markdown::new(
            "**hi** there\n\n```rs\nlet x;\n```",
            1.0,
            0.0,
            theme,
            None,
            options,
        );
        let lines: Vec<String> = md
            .render(24.0)
            .iter()
            .map(|l| l.trim_end().to_string())
            .collect();
        assert_eq!(
            lines,
            [" <b>hi</b> there", "", " [```rs]", "   rs:let x;", " [```]"]
        );
        md.set_text("");
        assert!(md.render(24.0).is_empty());
    }
}
