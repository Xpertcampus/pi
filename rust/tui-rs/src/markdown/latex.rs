//! The Rust port of `packages/tui/src/latex.ts`: basic LaTeX math to terminal text.
//! Shared with latex-rs and markdown-rs (copied from rust/markdown-rs/src/port/latex.rs).
//!
//! The parser walks UTF-16 code units, as the original does, so an astral character taken as a
//! one-unit argument (`x^😀`) splits into lone surrogates exactly where JS splits it. Strings are
//! `Vec<u16>` throughout and become a JS string only at the end.

use std::borrow::Cow;

use icu_properties::props::{DefaultIgnorableCodePoint, GeneralCategory, GeneralCategoryGroup};
use icu_properties::{CodePointMapData, CodePointSetData};
use serde_json::Value;
use unicode_segmentation::UnicodeSegmentation;

use crate::js;

type W = Vec<u16>;

const ACCENTS: [(&str, &str); 18] = [
    ("acute", "\u{301}"),
    ("bar", "\u{305}"),
    ("breve", "\u{306}"),
    ("check", "\u{30c}"),
    ("ddot", "\u{308}"),
    ("dot", "\u{307}"),
    ("grave", "\u{300}"),
    ("hat", "\u{302}"),
    ("mathring", "\u{30a}"),
    ("overleftarrow", "\u{20d6}"),
    ("overleftrightarrow", "\u{20e1}"),
    ("overline", "\u{305}"),
    ("overrightarrow", "\u{20d7}"),
    ("tilde", "\u{303}"),
    ("underline", "\u{332}"),
    ("vec", "\u{20d7}"),
    ("widehat", "\u{302}"),
    ("widetilde", "\u{303}"),
];
const BLACKBOARD: [(&str, &str); 7] = [
    ("C", "ℂ"),
    ("H", "ℍ"),
    ("N", "ℕ"),
    ("P", "ℙ"),
    ("Q", "ℚ"),
    ("R", "ℝ"),
    ("Z", "ℤ"),
];
const DISPLAY_LIMIT_SYMBOLS: [&str; 16] = [
    "bigcap",
    "bigcup",
    "bigodot",
    "bigoplus",
    "bigotimes",
    "bigsqcup",
    "biguplus",
    "bigvee",
    "bigwedge",
    "coprod",
    "int",
    "iint",
    "iiint",
    "oint",
    "prod",
    "sum",
];
const FONT_SWITCH_COMMANDS: [&str; 7] = ["bf", "cal", "it", "rm", "sf", "sl", "tt"];
const IGNORED_COMMANDS: [&str; 6] = [
    "displaystyle",
    "limits",
    "nolimits",
    "scriptstyle",
    "scriptscriptstyle",
    "textstyle",
];
const LIMIT_OPERATORS: [&str; 11] = [
    "argmax", "argmin", "inf", "injlim", "lim", "liminf", "limsup", "max", "min", "projlim", "sup",
];
const NAMED_OPERATORS: [&str; 32] = [
    "arccos", "arcsin", "arctan", "arg", "cos", "cosh", "cot", "coth", "csc", "deg", "det", "dim",
    "exp", "gcd", "hom", "inf", "ker", "lg", "lim", "liminf", "limsup", "ln", "log", "max", "min",
    "Pr", "sec", "sin", "sinh", "sup", "tan", "tanh",
];
const NEGATED_SYMBOLS: [(&str, &str); 30] = [
    ("<", "≮"),
    (">", "≯"),
    ("=", "≠"),
    ("∈", "∉"),
    ("∋", "∌"),
    ("∣", "∤"),
    ("∥", "∦"),
    ("∼", "≁"),
    ("≃", "≄"),
    ("≅", "≇"),
    ("≈", "≉"),
    ("≡", "≢"),
    ("≤", "≰"),
    ("≥", "≱"),
    ("≺", "⊀"),
    ("≻", "⊁"),
    ("⊂", "⊄"),
    ("⊃", "⊅"),
    ("⊆", "⊈"),
    ("⊇", "⊉"),
    ("⊢", "⊬"),
    ("⊨", "⊭"),
    ("↔", "↮"),
    ("←", "↚"),
    ("→", "↛"),
    ("⇒", "⇏"),
    ("⇐", "⇍"),
    ("⇔", "⇎"),
    ("≼", "⋠"),
    ("≽", "⋡"),
];
const NEGATIVE_SPACING_COMMANDS: [&str; 4] = ["!", "negmedspace", "negthickspace", "negthinspace"];
const PLAIN_WRAPPERS: [&str; 30] = [
    "emph",
    "mathcal",
    "mathbf",
    "mathfrak",
    "mathit",
    "mathrm",
    "mathnormal",
    "mathscr",
    "mathsf",
    "mathtt",
    "mathup",
    "mbox",
    "overbrace",
    "pmb",
    "smash",
    "substack",
    "text",
    "textbf",
    "textit",
    "textmd",
    "textnormal",
    "textrm",
    "textsc",
    "textsf",
    "textsl",
    "texttt",
    "textup",
    "underbrace",
    "bm",
    "boldsymbol",
];
const RELATION_COMMANDS: [&str; 88] = [
    "Leftarrow",
    "Leftrightarrow",
    "Longleftarrow",
    "Longleftrightarrow",
    "Longrightarrow",
    "Rightarrow",
    "Join",
    "Vdash",
    "Vvdash",
    "approx",
    "asymp",
    "bowtie",
    "cong",
    "dashv",
    "fullouterjoin",
    "doteq",
    "downarrow",
    "equiv",
    "ge",
    "geq",
    "geqslant",
    "gets",
    "gg",
    "hookleftarrow",
    "hookrightarrow",
    "iff",
    "implies",
    "in",
    "leadsto",
    "le",
    "leftarrow",
    "leftharpoondown",
    "leftharpoonup",
    "leftrightarrow",
    "leftrightharpoons",
    "leftouterjoin",
    "leq",
    "leqslant",
    "ll",
    "longleftarrow",
    "longleftrightarrow",
    "longmapsto",
    "longrightarrow",
    "ltimes",
    "mapsto",
    "mid",
    "models",
    "ne",
    "nearrow",
    "neq",
    "ni",
    "notin",
    "nvdash",
    "nvDash",
    "nwarrow",
    "parallel",
    "perp",
    "prec",
    "preceq",
    "propto",
    "rightharpoondown",
    "rightharpoonup",
    "rightleftharpoons",
    "rightouterjoin",
    "rightarrow",
    "rightsquigarrow",
    "rtimes",
    "searrow",
    "sim",
    "simeq",
    "sqsubset",
    "sqsubseteq",
    "sqsupset",
    "sqsupseteq",
    "subset",
    "subseteq",
    "succ",
    "succeq",
    "supset",
    "supseteq",
    "swarrow",
    "to",
    "triangleleft",
    "triangleright",
    "twoheadleftarrow",
    "twoheadrightarrow",
    "uparrow",
    "vdash",
];
const SIZE_COMMANDS: [&str; 12] = [
    "big", "Big", "bigg", "Bigg", "bigl", "Bigl", "biggl", "Biggl", "bigr", "Bigr", "biggr",
    "Biggr",
];
const SPACING_COMMANDS: [&str; 12] = [
    ",",
    ":",
    ";",
    " ",
    ">",
    "enspace",
    "enskip",
    "medspace",
    "quad",
    "qquad",
    "thickspace",
    "thinspace",
];
const SUBSCRIPTS: [(&str, &str); 32] = [
    ("0", "₀"),
    ("1", "₁"),
    ("2", "₂"),
    ("3", "₃"),
    ("4", "₄"),
    ("5", "₅"),
    ("6", "₆"),
    ("7", "₇"),
    ("8", "₈"),
    ("9", "₉"),
    ("+", "₊"),
    ("-", "₋"),
    ("=", "₌"),
    ("(", "₍"),
    (")", "₎"),
    ("a", "ₐ"),
    ("e", "ₑ"),
    ("h", "ₕ"),
    ("i", "ᵢ"),
    ("j", "ⱼ"),
    ("k", "ₖ"),
    ("l", "ₗ"),
    ("m", "ₘ"),
    ("n", "ₙ"),
    ("o", "ₒ"),
    ("p", "ₚ"),
    ("r", "ᵣ"),
    ("s", "ₛ"),
    ("t", "ₜ"),
    ("u", "ᵤ"),
    ("v", "ᵥ"),
    ("x", "ₓ"),
];
const SUPERSCRIPTS: [(&str, &str); 40] = [
    ("0", "⁰"),
    ("1", "¹"),
    ("2", "²"),
    ("3", "³"),
    ("4", "⁴"),
    ("5", "⁵"),
    ("6", "⁶"),
    ("7", "⁷"),
    ("8", "⁸"),
    ("9", "⁹"),
    ("+", "⁺"),
    ("-", "⁻"),
    ("=", "⁼"),
    ("(", "⁽"),
    (")", "⁾"),
    ("a", "ᵃ"),
    ("b", "ᵇ"),
    ("c", "ᶜ"),
    ("d", "ᵈ"),
    ("e", "ᵉ"),
    ("f", "ᶠ"),
    ("g", "ᵍ"),
    ("h", "ʰ"),
    ("i", "ⁱ"),
    ("j", "ʲ"),
    ("k", "ᵏ"),
    ("l", "ˡ"),
    ("m", "ᵐ"),
    ("n", "ⁿ"),
    ("o", "ᵒ"),
    ("p", "ᵖ"),
    ("r", "ʳ"),
    ("s", "ˢ"),
    ("t", "ᵗ"),
    ("u", "ᵘ"),
    ("v", "ᵛ"),
    ("w", "ʷ"),
    ("x", "ˣ"),
    ("y", "ʸ"),
    ("z", "ᶻ"),
];
const SYMBOLS: [(&str, &str); 224] = [
    ("alpha", "α"),
    ("beta", "β"),
    ("gamma", "γ"),
    ("delta", "δ"),
    ("epsilon", "ϵ"),
    ("varepsilon", "ε"),
    ("zeta", "ζ"),
    ("eta", "η"),
    ("theta", "θ"),
    ("vartheta", "ϑ"),
    ("iota", "ι"),
    ("kappa", "κ"),
    ("varkappa", "ϰ"),
    ("lambda", "λ"),
    ("mu", "μ"),
    ("nu", "ν"),
    ("xi", "ξ"),
    ("pi", "π"),
    ("varpi", "ϖ"),
    ("rho", "ρ"),
    ("varrho", "ϱ"),
    ("sigma", "σ"),
    ("varsigma", "ς"),
    ("tau", "τ"),
    ("upsilon", "υ"),
    ("phi", "ϕ"),
    ("varphi", "φ"),
    ("chi", "χ"),
    ("psi", "ψ"),
    ("omega", "ω"),
    ("Gamma", "Γ"),
    ("Delta", "Δ"),
    ("Theta", "Θ"),
    ("Lambda", "Λ"),
    ("Xi", "Ξ"),
    ("Pi", "Π"),
    ("Sigma", "Σ"),
    ("Upsilon", "Υ"),
    ("Phi", "Φ"),
    ("Psi", "Ψ"),
    ("Omega", "Ω"),
    ("pm", "±"),
    ("mp", "∓"),
    ("times", "×"),
    ("div", "÷"),
    ("cdot", "·"),
    ("ast", "∗"),
    ("star", "⋆"),
    ("circ", "∘"),
    ("bullet", "•"),
    ("oplus", "⊕"),
    ("ominus", "⊖"),
    ("otimes", "⊗"),
    ("oslash", "⊘"),
    ("odot", "⊙"),
    ("bigcirc", "○"),
    ("dagger", "†"),
    ("ddagger", "‡"),
    ("amalg", "⨿"),
    ("uplus", "⊎"),
    ("sqcap", "⊓"),
    ("sqcup", "⊔"),
    ("bowtie", "⋈"),
    ("Join", "⋈"),
    ("ltimes", "⋉"),
    ("rtimes", "⋊"),
    ("leftouterjoin", "⟕"),
    ("rightouterjoin", "⟖"),
    ("fullouterjoin", "⟗"),
    ("triangleleft", "◁"),
    ("triangleright", "▷"),
    ("wr", "≀"),
    ("cap", "∩"),
    ("cup", "∪"),
    ("bigcap", "⋂"),
    ("bigcup", "⋃"),
    ("bigwedge", "⋀"),
    ("bigvee", "⋁"),
    ("bigsqcup", "⨆"),
    ("biguplus", "⨄"),
    ("bigoplus", "⨁"),
    ("bigotimes", "⨂"),
    ("bigodot", "⨀"),
    ("setminus", "∖"),
    ("in", "∈"),
    ("notin", "∉"),
    ("ni", "∋"),
    ("subset", "⊂"),
    ("supset", "⊃"),
    ("subseteq", "⊆"),
    ("supseteq", "⊇"),
    ("sqsubset", "⊏"),
    ("sqsupset", "⊐"),
    ("sqsubseteq", "⊑"),
    ("sqsupseteq", "⊒"),
    ("prec", "≺"),
    ("preceq", "≼"),
    ("succ", "≻"),
    ("succeq", "≽"),
    ("ll", "≪"),
    ("gg", "≫"),
    ("le", "≤"),
    ("leq", "≤"),
    ("leqslant", "≤"),
    ("ge", "≥"),
    ("geq", "≥"),
    ("geqslant", "≥"),
    ("ne", "≠"),
    ("neq", "≠"),
    ("equiv", "≡"),
    ("approx", "≈"),
    ("sim", "∼"),
    ("simeq", "≃"),
    ("cong", "≅"),
    ("asymp", "≍"),
    ("doteq", "≐"),
    ("propto", "∝"),
    ("parallel", "∥"),
    ("perp", "⊥"),
    ("mid", "∣"),
    ("vdash", "⊢"),
    ("dashv", "⊣"),
    ("models", "⊨"),
    ("Vdash", "⊩"),
    ("Vvdash", "⊪"),
    ("nvdash", "⊬"),
    ("nvDash", "⊭"),
    ("forall", "∀"),
    ("exists", "∃"),
    ("nexists", "∄"),
    ("neg", "¬"),
    ("land", "∧"),
    ("wedge", "∧"),
    ("lor", "∨"),
    ("vee", "∨"),
    ("to", "→"),
    ("rightarrow", "→"),
    ("longrightarrow", "→"),
    ("leftarrow", "←"),
    ("longleftarrow", "←"),
    ("gets", "←"),
    ("leftrightarrow", "↔"),
    ("longleftrightarrow", "↔"),
    ("hookleftarrow", "↩"),
    ("hookrightarrow", "↪"),
    ("twoheadleftarrow", "↞"),
    ("twoheadrightarrow", "↠"),
    ("leftharpoonup", "↼"),
    ("leftharpoondown", "↽"),
    ("rightharpoonup", "⇀"),
    ("rightharpoondown", "⇁"),
    ("rightleftharpoons", "⇌"),
    ("leftrightharpoons", "⇋"),
    ("nearrow", "↗"),
    ("searrow", "↘"),
    ("swarrow", "↙"),
    ("nwarrow", "↖"),
    ("rightsquigarrow", "⇝"),
    ("leadsto", "⇝"),
    ("Rightarrow", "⇒"),
    ("Longrightarrow", "⇒"),
    ("Leftarrow", "⇐"),
    ("Longleftarrow", "⇐"),
    ("Leftrightarrow", "⇔"),
    ("Longleftrightarrow", "⇔"),
    ("implies", "⇒"),
    ("iff", "⇔"),
    ("mapsto", "↦"),
    ("longmapsto", "↦"),
    ("uparrow", "↑"),
    ("downarrow", "↓"),
    ("partial", "∂"),
    ("nabla", "∇"),
    ("int", "∫"),
    ("iint", "∬"),
    ("iiint", "∭"),
    ("oint", "∮"),
    ("sum", "∑"),
    ("prod", "∏"),
    ("coprod", "∐"),
    ("infty", "∞"),
    ("emptyset", "∅"),
    ("varnothing", "∅"),
    ("angle", "∠"),
    ("therefore", "∴"),
    ("because", "∵"),
    ("aleph", "ℵ"),
    ("beth", "ℶ"),
    ("gimel", "ℷ"),
    ("daleth", "ℸ"),
    ("top", "⊤"),
    ("bot", "⊥"),
    ("triangle", "△"),
    ("square", "□"),
    ("lozenge", "◊"),
    ("checkmark", "✓"),
    ("complement", "∁"),
    ("wp", "℘"),
    ("prime", "′"),
    ("ldots", "…"),
    ("dots", "…"),
    ("cdots", "⋯"),
    ("vdots", "⋮"),
    ("ddots", "⋱"),
    ("ell", "ℓ"),
    ("hbar", "ℏ"),
    ("Im", "ℑ"),
    ("Re", "ℜ"),
    ("langle", "⟨"),
    ("rangle", "⟩"),
    ("vert", "|"),
    ("lvert", "|"),
    ("rvert", "|"),
    ("Vert", "‖"),
    ("lVert", "‖"),
    ("rVert", "‖"),
    ("lbrace", "{"),
    ("rbrace", "}"),
    ("backslash", "\\"),
    ("lfloor", "⌊"),
    ("rfloor", "⌋"),
    ("lceil", "⌈"),
    ("rceil", "⌉"),
    ("colon", ":"),
];

const NEGATIVE_SPACE: u16 = 0;
const NAMED_OPERATOR_START: char = '\u{f0004}';
const NAMED_OPERATOR_END: char = '\u{f0005}';
const LAYOUT_MARKER_START: char = '\u{f0000}';
const LAYOUT_MARKER_END: char = '\u{f0001}';
const PROTECTED_SPACE: char = '\u{f0002}';
/// Nesting past this throws the RangeError JS throws when its stack runs out (a marker that
/// refers to its own node recurses forever), well before Rust's own stack runs out.
/// shortcut: JS's stack allows ~10x deeper braces; raise it if real math ever nests deeper.
const MAX_DEPTH: usize = 256;
const STACK_OVERFLOW: &str = "RangeError: Maximum call stack size exceeded";

fn lookup(table: &[(&str, &'static str)], key: &str) -> Option<&'static str> {
    table.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
}

fn w(s: &str) -> W {
    s.encode_utf16().collect()
}

fn wc(c: char) -> W {
    let mut buf = [0; 2];
    c.encode_utf16(&mut buf).to_vec()
}

fn lossy(s: &[u16]) -> String {
    String::from_utf16_lossy(s)
}

fn cat(parts: &[&[u16]]) -> W {
    parts.concat()
}

fn repeat(c: char, n: usize) -> W {
    wc(c).repeat(n)
}

/// JS `\s` and the characters `trim()` removes (all in the BMP).
fn is_space(u: u16) -> bool {
    matches!(
        u,
        0x09..=0x0d | 0x20 | 0xa0 | 0x1680 | 0x2000..=0x200a | 0x2028 | 0x2029 | 0x202f | 0x205f
            | 0x3000 | 0xfeff
    )
}

fn trim_start(s: &[u16]) -> &[u16] {
    let start = s.iter().position(|&u| !is_space(u)).unwrap_or(s.len());
    &s[start..]
}

fn trim_end(s: &[u16]) -> &[u16] {
    let end = s.iter().rposition(|&u| !is_space(u)).map_or(0, |i| i + 1);
    &s[..end]
}

fn trim(s: &[u16]) -> &[u16] {
    trim_start(trim_end(s))
}

fn is_alpha(u: u16) -> bool {
    u8::try_from(u).is_ok_and(|b| b.is_ascii_alphabetic())
}

fn find(haystack: &[u16], needle: &[u16], from: usize) -> Option<usize> {
    (from..=haystack.len().checked_sub(needle.len())?).find(|&i| haystack[i..].starts_with(needle))
}

fn contains(haystack: &[u16], needle: &[u16]) -> bool {
    find(haystack, needle, 0).is_some()
}

fn split(s: &[u16], separator: u16) -> Vec<W> {
    s.split(|&u| u == separator).map(<[u16]>::to_vec).collect()
}

fn replace_all(s: &[u16], from: char, to: &[u16]) -> W {
    let from = wc(from);
    let mut out = W::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if s[i..].starts_with(&from) {
            out.extend_from_slice(to);
            i += from.len();
        } else {
            out.push(s[i]);
            i += 1;
        }
    }
    out
}

/// The code points `for...of` visits: lone surrogates come through as themselves.
fn code_points(s: &[u16]) -> Vec<u32> {
    char::decode_utf16(s.iter().copied())
        .map(|r| r.map_or_else(|e| u32::from(e.unpaired_surrogate()), u32::from))
        .collect()
}

fn cp_units(cp: u32) -> W {
    char::from_u32(cp).map_or_else(|| vec![cp as u16], wc)
}

fn cp_string(cp: u32) -> Option<String> {
    char::from_u32(cp).map(String::from)
}

/// `\p{L}` or `\p{N}` (a lone surrogate is neither).
fn is_letter_or_number(cp: u32) -> bool {
    char::from_u32(cp).is_some_and(|c| {
        let group = gc(c);
        GeneralCategoryGroup::Letter.contains(group) || GeneralCategoryGroup::Number.contains(group)
    })
}

/// `/^[\p{L}\p{N}.]+$/u`
fn is_simple(s: &[u16]) -> bool {
    !s.is_empty()
        && code_points(s)
            .into_iter()
            .all(|cp| cp == 0x2e || is_letter_or_number(cp))
}

fn width(s: &[u16]) -> usize {
    // A lone surrogate measures zero cells in the original, so it is dropped.
    let text: String = char::decode_utf16(s.iter().copied())
        .filter_map(Result::ok)
        .collect();
    width_of(&text) as usize
}

fn marker(index: usize) -> W {
    cat(&[
        &wc(LAYOUT_MARKER_START),
        &w(&index.to_string()),
        &wc(LAYOUT_MARKER_END),
    ])
}

/// The layout markers `/\u{f0000}(\d+)\u{f0001}/gu` finds: (start, end, node number).
fn markers(s: &[u16]) -> Vec<(usize, usize, Option<usize>)> {
    let (start, end) = (wc(LAYOUT_MARKER_START), wc(LAYOUT_MARKER_END));
    let mut found = Vec::new();
    let mut i = 0;
    while let Some(at) = find(s, &start, i) {
        let digits = s[at + 2..]
            .iter()
            .take_while(|&&u| (0x30..=0x39).contains(&u))
            .count();
        let after = at + 2 + digits;
        if digits > 0 && s[after..].starts_with(&end) {
            found.push((at, after + 2, lossy(&s[at + 2..after]).parse().ok()));
            i = after + 2;
        } else {
            i = at + 1;
        }
    }
    found
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Sub,
    Sup,
}

fn replace_characters(value: &[u16], table: &[(&str, &'static str)]) -> Option<W> {
    let mut result = W::new();
    for cp in code_points(value) {
        result.extend(w(lookup(table, &cp_string(cp)?)?));
    }
    Some(result)
}

/// `value.trim().replace(/\s*([=+-])\s*/g, "$1")`
fn normalize_script_value(value: &[u16]) -> W {
    let value = trim(value);
    let is_op = |u: u16| matches!(u, 0x3d | 0x2b | 0x2d);
    let mut out = W::new();
    let mut i = 0;
    while i < value.len() {
        let spaces = value[i..].iter().take_while(|&&u| is_space(u)).count();
        if value.get(i + spaces).is_some_and(|&u| is_op(u)) {
            out.push(value[i + spaces]);
            i += spaces + 1;
            i += value[i..].iter().take_while(|&&u| is_space(u)).count();
        } else {
            out.push(value[i]);
            i += 1;
        }
    }
    out
}

fn script_table(kind: Kind) -> &'static [(&'static str, &'static str)] {
    if kind == Kind::Sub {
        &SUBSCRIPTS
    } else {
        &SUPERSCRIPTS
    }
}

fn format_unicode_script(value: &[u16], kind: Kind) -> Option<W> {
    replace_characters(&normalize_script_value(value), script_table(kind))
}

fn format_script(value: &[u16], kind: Kind) -> W {
    let value = normalize_script_value(value);
    if let Some(unicode) = format_unicode_script(&value, kind) {
        return unicode;
    }
    let prefix = w(if kind == Kind::Sub { "_" } else { "^" });
    let letters = !value.is_empty() && value.iter().all(|&u| is_alpha(u));
    if code_points(&value).len() == 1 || (kind == Kind::Sub && letters) {
        return cat(&[&prefix, &value]);
    }
    cat(&[&prefix, &w("("), &value, &w(")")])
}

fn parenthesized(value: &[u16], bare: bool) -> W {
    if bare {
        value.to_vec()
    } else {
        cat(&[&w("("), value, &w(")")])
    }
}

fn format_fraction(numerator: &[u16], denominator: &[u16]) -> W {
    let (numerator, denominator) = (trim(numerator), trim(denominator));
    let simple_denominator = (!denominator.is_empty()
        && code_points(denominator).into_iter().all(|cp| {
            cp == 0x2e
                || char::from_u32(cp).is_some_and(|c| GeneralCategoryGroup::Number.contains(gc(c)))
        }))
        || code_points(denominator).len() == 1;
    cat(&[
        &parenthesized(numerator, is_simple(numerator)),
        &w("/"),
        &parenthesized(denominator, simple_denominator),
    ])
}

fn format_root(value: &[u16], symbol: &str) -> W {
    let value = trim(value);
    cat(&[&w(symbol), &parenthesized(value, is_simple(value))])
}

fn normalize_output(value: &[u16]) -> W {
    let points = code_points(value);
    // `(?<=[\p{L}\p{N})\]}\u{f0001}])\u{f0004}` becomes a space; every other start marker goes.
    let mut spaced = W::with_capacity(value.len());
    for (i, &cp) in points.iter().enumerate() {
        if cp == NAMED_OPERATOR_START as u32 {
            let previous = i.checked_sub(1).map(|j| points[j]);
            if previous.is_some_and(|p| {
                is_letter_or_number(p)
                    || matches!(p, 0x29 | 0x5d | 0x7d)
                    || p == LAYOUT_MARKER_END as u32
            }) {
                spaced.push(0x20);
            }
        } else {
            spaced.extend(cp_units(cp));
        }
    }
    // `\u{f0005}(?=[\p{L}\p{N}√\u{f0000}])` becomes a space; every other end marker goes.
    let points = code_points(&spaced);
    let mut joined = W::with_capacity(spaced.len());
    for (i, &cp) in points.iter().enumerate() {
        if cp == NAMED_OPERATOR_END as u32 {
            if points.get(i + 1).is_some_and(|&n| {
                is_letter_or_number(n) || n == 0x221a || n == LAYOUT_MARKER_START as u32
            }) {
                joined.push(0x20);
            }
        } else {
            joined.extend(cp_units(cp));
        }
    }
    let lines: Vec<W> = split(&joined, 0x0a)
        .into_iter()
        .map(|line| {
            let mut collapsed = W::with_capacity(line.len());
            for u in line {
                let blank = u == 0x20 || u == 0x09;
                if !blank || collapsed.last() != Some(&0x20) || collapsed.is_empty() {
                    collapsed.push(if blank { 0x20 } else { u });
                }
            }
            trim(&collapsed).to_vec()
        })
        .collect();
    let count = lines.len();
    let kept: Vec<W> = lines
        .into_iter()
        .enumerate()
        .filter(|(i, line)| !line.is_empty() || (*i > 0 && *i < count - 1))
        .map(|(_, line)| line)
        .collect();
    trim(&kept.join(&0x0a)).to_vec()
}

enum Node {
    Fraction {
        numerator: W,
        denominator: W,
    },
    Operator {
        operator: W,
        lower: Option<W>,
        upper: Option<W>,
    },
    Script {
        lower: Option<W>,
        upper: Option<W>,
    },
    Matrix {
        lines: Vec<W>,
        baseline: usize,
    },
}

struct Layout {
    lines: Vec<W>,
    width: usize,
    baseline: usize,
}

fn text_layout(text: W) -> Layout {
    Layout {
        width: width(&text),
        lines: vec![text],
        baseline: 0,
    }
}

fn pad_layout_line(line: &[u16], width_: usize, centered: bool) -> W {
    let padding = width_.saturating_sub(width(line));
    let left = if centered { padding / 2 } else { 0 };
    cat(&[&repeat(' ', left), line, &repeat(' ', padding - left)])
}

fn join_layouts(layouts: &[Layout]) -> Layout {
    if layouts.is_empty() {
        return Layout {
            lines: vec![W::new()],
            width: 0,
            baseline: 0,
        };
    }
    let baseline = layouts.iter().map(|l| l.baseline).max().unwrap_or(0) as i64;
    let below = layouts
        .iter()
        .map(|l| l.lines.len() as i64 - l.baseline as i64 - 1)
        .max()
        .unwrap_or(0);
    let mut lines = Vec::new();
    for row in 0..=baseline + below {
        let mut line = W::new();
        for layout in layouts {
            let source_row = row - baseline + layout.baseline as i64;
            match usize::try_from(source_row)
                .ok()
                .and_then(|r| layout.lines.get(r))
            {
                Some(source) => line.extend(pad_layout_line(source, layout.width, false)),
                None => line.extend(repeat(' ', layout.width)),
            }
        }
        lines.push(trim_end(&line).to_vec());
    }
    Layout {
        lines,
        width: layouts.iter().map(|l| l.width).sum(),
        baseline: baseline.max(0) as usize,
    }
}

fn starts_with_space(s: &[u16]) -> bool {
    s.first().is_some_and(|&u| is_space(u))
}

fn render_layout(source: &[u16], nodes: &[Node], depth: usize) -> Result<Layout, String> {
    if depth > MAX_DEPTH {
        return Err(STACK_OVERFLOW.into());
    }
    let nested = |s: &[u16]| render_layout(s, nodes, depth + 1);
    let mut rendered_lines: Vec<W> = Vec::new();
    let mut first_baseline = 0;
    for source_line in split(source, 0x0a) {
        let mut layouts = Vec::new();
        let mut position = 0;
        let mut previous: Option<&Node> = None;
        for (index, end, number) in markers(&source_line) {
            let Some(node) = number.and_then(|n| nodes.get(n)) else {
                continue;
            };
            let is_matrix = |n: Option<&Node>| matches!(n, Some(Node::Matrix { .. }));
            if index > position {
                let sliced = &source_line[position..index];
                let trimmed = trim_end(if previous.is_some() {
                    trim_start(sliced)
                } else {
                    sliced
                });
                let leading = is_matrix(previous) && starts_with_space(sliced);
                let trailing = is_matrix(Some(node)) && sliced.last().is_some_and(|&u| is_space(u));
                let text = if !trimmed.is_empty() {
                    cat(&[
                        &w(if leading { " " } else { "" }),
                        trimmed,
                        &w(if trailing { " " } else { "" }),
                    ])
                } else if leading || trailing {
                    w(" ")
                } else {
                    W::new()
                };
                layouts.push(text_layout(text));
            }
            layouts.push(match node {
                Node::Fraction {
                    numerator,
                    denominator,
                } => {
                    let (numerator, denominator) = (nested(numerator)?, nested(denominator)?);
                    let content_width = numerator.width.max(denominator.width).max(1);
                    let width_ = content_width + 2;
                    let rule = cat(&[&w(" "), &repeat('─', content_width), &w(" ")]);
                    let lines = numerator
                        .lines
                        .iter()
                        .map(|l| pad_layout_line(l, width_, true))
                        .chain([rule])
                        .chain(
                            denominator
                                .lines
                                .iter()
                                .map(|l| pad_layout_line(l, width_, true)),
                        )
                        .collect();
                    Layout {
                        lines,
                        width: width_,
                        baseline: numerator.lines.len(),
                    }
                }
                Node::Operator {
                    operator,
                    lower,
                    upper,
                } => {
                    let content_width = [Some(operator), lower.as_ref(), upper.as_ref()]
                        .into_iter()
                        .flatten()
                        .map(|s| width(s))
                        .max()
                        .unwrap_or(0);
                    let lines = [upper.as_ref(), Some(operator), lower.as_ref()]
                        .into_iter()
                        .flatten()
                        .map(|s| cat(&[&pad_layout_line(s, content_width, true), &w(" ")]))
                        .collect();
                    Layout {
                        lines,
                        width: content_width + 1,
                        baseline: usize::from(upper.is_some()),
                    }
                }
                Node::Script { lower, upper } => {
                    let upper = upper.as_deref().map(nested).transpose()?;
                    let lower = lower.as_deref().map(nested).transpose()?;
                    let width_ = upper
                        .as_ref()
                        .map_or(0, |l| l.width)
                        .max(lower.as_ref().map_or(0, |l| l.width));
                    let padded = |l: &Option<Layout>| {
                        l.iter()
                            .flat_map(|l| {
                                l.lines
                                    .iter()
                                    .map(|line| pad_layout_line(line, width_, false))
                            })
                            .collect::<Vec<_>>()
                    };
                    let lines =
                        [padded(&upper), vec![repeat(' ', width_)], padded(&lower)].concat();
                    Layout {
                        lines,
                        width: width_,
                        baseline: upper.map_or(0, |l| l.lines.len()),
                    }
                }
                Node::Matrix { lines, baseline } => {
                    let width_ = lines.iter().map(|l| width(l)).max().unwrap_or(0);
                    let lines = lines
                        .iter()
                        .map(|l| pad_layout_line(l, width_, false))
                        .collect();
                    Layout {
                        lines,
                        width: width_,
                        baseline: *baseline,
                    }
                }
            });
            position = end;
            previous = Some(node);
        }
        if position < source_line.len() {
            let sliced = &source_line[position..];
            let trimmed = if previous.is_some() {
                trim_start(sliced)
            } else {
                sliced
            };
            let text = if matches!(previous, Some(Node::Matrix { .. })) && starts_with_space(sliced)
            {
                cat(&[&w(" "), trimmed])
            } else {
                trimmed.to_vec()
            };
            layouts.push(text_layout(text));
        }
        let line_layout = join_layouts(&layouts);
        if rendered_lines.is_empty() {
            first_baseline = line_layout.baseline;
        }
        rendered_lines.extend(line_layout.lines);
    }
    Ok(Layout {
        width: rendered_lines.iter().map(|l| width(l)).max().unwrap_or(0),
        lines: rendered_lines,
        baseline: first_baseline,
    })
}

/// Shared by a parser and the nested parsers it starts.
struct Context {
    nodes: Vec<Node>,
    depth: usize,
    overflow: bool,
}

impl Context {
    fn push(&mut self, node: Node) -> W {
        self.nodes.push(node);
        marker(self.nodes.len() - 1)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum LowerStyle {
    Bracket,
    Script,
}

/// `\\` with an optional `[...]` after it: `/\\\\(?:\[[^\]\n]*\])?/`.
fn split_environment_rows(body: &[u16]) -> Vec<W> {
    let mut rows = Vec::new();
    let (mut start, mut i) = (0, 0);
    while i + 1 < body.len() {
        if body[i] == 0x5c && body[i + 1] == 0x5c {
            rows.push(body[start..i].to_vec());
            i += 2;
            if body.get(i) == Some(&0x5b) {
                let close = body[i + 1..].iter().position(|&u| u == 0x5d || u == 0x0a);
                if let Some(n) = close.filter(|&n| body[i + 1 + n] == 0x5d) {
                    i += n + 2;
                }
            }
            start = i;
        } else {
            i += 1;
        }
    }
    rows.push(body[start..].to_vec());
    rows
}

/// `body.replace(/^\s*\{[^}]*\}/, "")`
fn strip_column_spec(body: &[u16]) -> &[u16] {
    let rest = trim_start(body);
    if rest.first() == Some(&0x7b)
        && let Some(close) = rest.iter().position(|&u| u == 0x7d)
    {
        return &rest[close + 1..];
    }
    body
}

/// `value.replace(/,\s*$/, "")`
fn strip_trailing_comma(value: &[u16]) -> &[u16] {
    let trimmed = trim_end(value);
    match trimmed.split_last() {
        Some((&0x2c, rest)) => rest,
        _ => value,
    }
}

/// `/^(?:if|when|for|otherwise)\b/i` without the `u` flag: ASCII case folding and word characters.
fn starts_with_condition_word(condition: &[u16]) -> bool {
    ["if", "when", "for", "otherwise"].iter().any(|word| {
        let n = word.len();
        condition.len() >= n
            && condition[..n]
                .iter()
                .zip(word.bytes())
                .all(|(&u, b)| u8::try_from(u).is_ok_and(|c| c.eq_ignore_ascii_case(&b)))
            && !condition.get(n).is_some_and(|&u| {
                u8::try_from(u).is_ok_and(|c| c.is_ascii_alphanumeric() || c == b'_')
            })
    })
}

struct Parser<'a> {
    source: &'a [u16],
    ctx: &'a mut Context,
    display: bool,
    position: usize,
    supported: bool,
    stack_fractions: bool,
    script_depth: usize,
}

impl<'a> Parser<'a> {
    fn new(source: &'a [u16], ctx: &'a mut Context, display: bool) -> Self {
        Parser {
            source,
            ctx,
            display,
            position: 0,
            supported: true,
            stack_fractions: true,
            script_depth: 0,
        }
    }

    fn at(&self, i: usize) -> Option<u16> {
        self.source.get(i).copied()
    }

    fn render(&mut self) -> Option<W> {
        let rendered = self.parse_sequence(None);
        if !self.supported || self.position != self.source.len() || self.ctx.overflow {
            return None;
        }
        Some(normalize_output(&rendered))
    }

    fn skip(&mut self, pred: fn(u16) -> bool) {
        while self.at(self.position).is_some_and(pred) {
            self.position += 1;
        }
    }

    fn parse_sequence(&mut self, end: Option<u16>) -> W {
        self.ctx.depth += 1;
        let result = self.parse_sequence_inner(end);
        self.ctx.depth -= 1;
        result
    }

    fn parse_sequence_inner(&mut self, end: Option<u16>) -> W {
        if self.ctx.depth > MAX_DEPTH {
            self.ctx.overflow = true;
        }
        let end_marker = wc(NAMED_OPERATOR_END);
        let mut result = W::new();
        while !self.ctx.overflow && self.position < self.source.len() {
            let character = self.source[self.position];
            if Some(character) == end {
                self.position += 1;
                return result;
            }
            match character {
                0x7d => {
                    self.supported = false;
                    return result;
                }
                0x7b => {
                    self.position += 1;
                    let group = self.parse_sequence(Some(0x7d));
                    result.extend(group);
                }
                0x5c => {
                    let command = self.parse_command();
                    if command == [NEGATIVE_SPACE] {
                        result.truncate(trim_end(&result).len());
                        if result.ends_with(&end_marker) {
                            result.truncate(result.len() - end_marker.len());
                        }
                    } else {
                        result.extend(command);
                    }
                }
                0x5e | 0x5f => {
                    self.position += 1;
                    result.truncate(trim_end(&result).len());
                    let kind = if character == 0x5f {
                        Kind::Sub
                    } else {
                        Kind::Sup
                    };
                    let script = self.parse_scripts(kind);
                    if result.ends_with(&end_marker) {
                        result.truncate(result.len() - end_marker.len());
                        result.extend(script);
                        result.extend(&end_marker);
                    } else {
                        result.extend(script);
                    }
                }
                u if is_space(u) => result.extend(self.parse_whitespace()),
                0x3c..=0x3e => {
                    result.truncate(trim_end(&result).len());
                    result.extend([0x20, character, 0x20]);
                    self.position += 1;
                }
                0x26 => self.position += 1,
                0x7e => {
                    self.position += 1;
                    result.push(0x20);
                }
                _ => {
                    if character == 0x2e && self.append_to_trailing_matrix(&result) {
                        self.position += 1;
                        continue;
                    }
                    result.push(character);
                    self.position += 1;
                }
            }
        }
        if end.is_some() {
            self.supported = false;
        }
        result
    }

    /// A `.` right after a matrix marker joins the matrix's last line.
    fn append_to_trailing_matrix(&mut self, result: &[u16]) -> bool {
        let Some(&(_, end, number)) = markers(result).last() else {
            return false;
        };
        if end != result.len() {
            return false;
        }
        match number.and_then(|n| self.ctx.nodes.get_mut(n)) {
            Some(Node::Matrix { lines, .. }) => {
                if let Some(last) = lines.last_mut() {
                    last.push(0x2e);
                }
                true
            }
            _ => false,
        }
    }

    fn parse_scripts(&mut self, initial: Kind) -> W {
        let mut sub: Option<W> = None;
        let mut sup: Option<W> = None;
        let mut order = Vec::new();
        let mut parse = |this: &mut Self, kind: Kind| {
            this.script_depth += 1;
            let value = this.parse_required_argument(false);
            this.script_depth -= 1;
            *(if kind == Kind::Sub {
                &mut sub
            } else {
                &mut sup
            }) = Some(value);
            order.push(kind);
        };
        parse(self, initial);
        let mut next = self.position;
        while self.at(next).is_some_and(is_space) {
            next += 1;
        }
        let next_kind = match self.at(next) {
            Some(0x5e) => Some(Kind::Sup),
            Some(0x5f) => Some(Kind::Sub),
            _ => None,
        };
        if let Some(kind) = next_kind.filter(|&k| k != initial) {
            self.position = next + 1;
            parse(self, kind);
        }

        let sub_unicode = sub
            .as_deref()
            .and_then(|s| format_unicode_script(s, Kind::Sub));
        let sup_unicode = sup
            .as_deref()
            .and_then(|s| format_unicode_script(s, Kind::Sup));
        let start = wc(LAYOUT_MARKER_START);
        let can_use_layout = ![&sub, &sup].into_iter().flatten().any(|value| {
            value.contains(&0x2f)
                || (!contains(value, &start)
                    && code_points(value).len() > 1
                    && !value
                        .iter()
                        .any(|&u| (0x41..=0x5a).contains(&u) || u == 0x2a || u == 0x2217))
        });
        let needs_layout = self.display
            && can_use_layout
            && (self.script_depth > 0
                || (sub.is_some() && sub_unicode.is_none())
                || (sup.is_some() && sup_unicode.is_none()));
        if !needs_layout {
            return order
                .into_iter()
                .flat_map(|kind| match kind {
                    Kind::Sub => sub_unicode
                        .clone()
                        .unwrap_or_else(|| format_script(sub.as_deref().unwrap_or(&[]), kind)),
                    Kind::Sup => sup_unicode
                        .clone()
                        .unwrap_or_else(|| format_script(sup.as_deref().unwrap_or(&[]), kind)),
                })
                .collect();
        }
        self.ctx.push(Node::Script {
            lower: sub.as_deref().map(normalize_output),
            upper: sup.as_deref().map(normalize_output),
        })
    }

    fn parse_whitespace(&mut self) -> W {
        self.skip(is_space);
        w(" ")
    }

    fn parse_command(&mut self) -> W {
        self.position += 1;
        let Some(first) = self.at(self.position) else {
            self.supported = false;
            return W::new();
        };
        if first == 0x0a || first == 0x0d {
            self.position += 1;
            if first == 0x0d && self.at(self.position) == Some(0x0a) {
                self.position += 1;
            }
            return w(" ");
        }
        let command: W = if is_alpha(first) {
            let start = self.position;
            self.skip(is_alpha);
            self.source[start..self.position].to_vec()
        } else {
            self.position += 1;
            vec![first]
        };
        // Letters, or one code unit (a lone surrogate becomes U+FFFD, which no table holds).
        let name = lossy(&command);
        let name = name.as_str();
        let s = |text: &str| w(text);

        if name == "\\" {
            return s("\n");
        }
        if SPACING_COMMANDS.contains(&name) {
            return s(" ");
        }
        if NEGATIVE_SPACING_COMMANDS.contains(&name) {
            return vec![NEGATIVE_SPACE];
        }
        if FONT_SWITCH_COMMANDS.contains(&name) {
            self.skip(is_space);
            return W::new();
        }
        if IGNORED_COMMANDS.contains(&name) {
            return W::new();
        }
        if ["{", "}", "$", "%", "#", "_", "&"].contains(&name) {
            return command;
        }
        if name == "|" {
            return s("‖");
        }
        if name == "not" {
            let value = trim(&self.parse_required_argument(false)).to_vec();
            if let Some(negated) = lookup(&NEGATED_SYMBOLS, &lossy(&value))
                .filter(|_| String::from_utf16(&value).is_ok())
            {
                return s(&format!(" {negated} "));
            }
            let points = code_points(&value);
            let Some((&first, rest)) = points.split_first() else {
                self.supported = false;
                return W::new();
            };
            let rest: W = rest.iter().flat_map(|&cp| cp_units(cp)).collect();
            return cat(&[&s(" "), &cp_units(first), &[0x338], &rest, &s(" ")]);
        }
        if LIMIT_OPERATORS.contains(&name) {
            return self.parse_operator(command.clone(), LowerStyle::Bracket, true, true);
        }
        if let Some(symbol) = lookup(&SYMBOLS, name) {
            if DISPLAY_LIMIT_SYMBOLS.contains(&name) {
                return self.parse_operator(s(symbol), LowerStyle::Script, true, false);
            }
            let spaced = name == "cdot" || name == "times" || RELATION_COMMANDS.contains(&name);
            return if spaced {
                s(&format!(" {symbol} "))
            } else {
                s(symbol)
            };
        }
        if NAMED_OPERATORS.contains(&name) {
            return cat(&[&wc(NAMED_OPERATOR_START), &command, &wc(NAMED_OPERATOR_END)]);
        }
        if SIZE_COMMANDS.contains(&name) {
            return W::new();
        }
        match name {
            "left" | "middle" | "right" => {
                if self.at(self.position) == Some(0x2e) {
                    self.position += 1;
                }
                W::new()
            }
            "frac" | "dfrac" | "tfrac" => {
                let should_stack = self.display && self.stack_fractions && name != "tfrac";
                let numerator = self.parse_required_argument(!should_stack);
                let denominator = self.parse_required_argument(!should_stack);
                if should_stack {
                    return self.ctx.push(Node::Fraction {
                        numerator: normalize_output(&numerator),
                        denominator: normalize_output(&denominator),
                    });
                }
                format_fraction(&numerator, &denominator)
            }
            "sqrt" => {
                let degree = self.parse_optional_argument().map(|d| trim(&d).to_vec());
                let value = self.parse_required_argument(true);
                match degree.as_deref().map(lossy).as_deref() {
                    None | Some("2") => format_root(&value, "√"),
                    Some("3") => format_root(&value, "∛"),
                    Some("4") => format_root(&value, "∜"),
                    _ => cat(&[
                        &format_script(degree.as_deref().unwrap_or(&[]), Kind::Sup),
                        &format_root(&value, "√"),
                    ]),
                }
            }
            "boxed" | "fbox" => cat(&[&s("["), trim(&self.parse_required_argument(true)), &s("]")]),
            "binom" | "dbinom" | "tbinom" => {
                let top = self.parse_required_argument(true);
                let bottom = self.parse_required_argument(true);
                cat(&[&s("("), &top, &s(" choose "), &bottom, &s(")")])
            }
            _ => self.parse_argument_command(name, command.clone()),
        }
    }

    fn parse_argument_command(&mut self, name: &str, command: W) -> W {
        let s = |text: &str| w(text);
        if let Some(accent) = lookup(&ACCENTS, name) {
            let value = self.parse_required_argument(true);
            return if code_points(&value).len() == 1 {
                cat(&[&value, &s(accent)])
            } else {
                cat(&[&command, &s("("), &value, &s(")")])
            };
        }
        match name {
            "mathbb" => {
                let value = self.parse_required_argument(true);
                code_points(&value)
                    .into_iter()
                    .flat_map(|cp| {
                        cp_string(cp)
                            .and_then(|c| lookup(&BLACKBOARD, &c))
                            .map_or_else(|| cp_units(cp), s)
                    })
                    .collect()
            }
            "operatorname" => {
                let starred = self.at(self.position) == Some(0x2a);
                if starred {
                    self.position += 1;
                }
                let operator =
                    trim(&normalize_output(&self.parse_required_argument(true))).to_vec();
                self.parse_operator(operator, LowerStyle::Bracket, starred, true)
            }
            "mod" | "bmod" => s(" mod "),
            "pmod" | "pod" => {
                let value = trim(&self.parse_required_argument(true)).to_vec();
                let open = if name == "pmod" { " (mod " } else { " (" };
                cat(&[&s(open), &value, &s(")")])
            }
            "overset" | "stackrel" | "underset" => {
                let script = self.parse_required_argument(true);
                let value = trim(&self.parse_required_argument(true)).to_vec();
                let kind = if name == "underset" {
                    Kind::Sub
                } else {
                    Kind::Sup
                };
                cat(&[&value, &format_script(&script, kind)])
            }
            _ if PLAIN_WRAPPERS.contains(&name) => {
                let value = self.parse_required_argument(true);
                if name.starts_with("text") || name == "mbox" {
                    value
                } else {
                    trim(&value).to_vec()
                }
            }
            "begin" => self.parse_environment(),
            "end" => {
                self.supported = false;
                W::new()
            }
            _ => {
                self.supported = false;
                cat(&[&s("\\"), &command])
            }
        }
    }

    fn parse_operator(
        &mut self,
        operator: W,
        style: LowerStyle,
        display_limits: bool,
        spaced: bool,
    ) -> W {
        let blank = |u: u16| u == 0x20 || u == 0x09;
        let mut use_display_limits = display_limits;
        let mut modifier_position = self.position;
        while self.at(modifier_position).is_some_and(blank) {
            modifier_position += 1;
        }
        let rest = &self.source[modifier_position.min(self.source.len())..];
        for (name, limits) in [("\\limits", true), ("\\nolimits", false)] {
            let name = w(name);
            if rest.starts_with(&name) && !rest.get(name.len()).is_some_and(|&u| is_alpha(u)) {
                use_display_limits = limits;
                self.position = modifier_position + name.len();
            }
        }

        let mut lower: Option<W> = None;
        let mut upper: Option<W> = None;
        loop {
            let mut script_position = self.position;
            while self.at(script_position).is_some_and(blank) {
                script_position += 1;
            }
            let kind = self.at(script_position);
            if kind != Some(0x5f) && kind != Some(0x5e) {
                break;
            }
            self.position = script_position + 1;
            let mut value = normalize_output(&self.parse_required_argument(false));
            value.retain(|&u| u != 0x20);
            let slot = if kind == Some(0x5f) {
                &mut lower
            } else {
                &mut upper
            };
            if slot.is_some() {
                self.supported = false;
            }
            *slot = Some(value);
        }

        if self.display && use_display_limits && (lower.is_some() || upper.is_some()) {
            return self.ctx.push(Node::Operator {
                operator,
                lower,
                upper,
            });
        }
        let mut rendered = operator;
        if let Some(lower) = lower {
            rendered.extend(match style {
                LowerStyle::Bracket => cat(&[&w("["), &lower, &w("]")]),
                LowerStyle::Script => format_script(&lower, Kind::Sub),
            });
        }
        if let Some(upper) = upper {
            rendered.extend(format_script(&upper, Kind::Sup));
        }
        if spaced {
            cat(&[&w(" "), &rendered, &w(" ")])
        } else {
            rendered
        }
    }

    fn parse_required_argument(&mut self, stack_fractions: bool) -> W {
        let previous = self.stack_fractions;
        self.stack_fractions = previous && stack_fractions;
        let value = self.parse_required_argument_value();
        self.stack_fractions = previous;
        value
    }

    fn parse_required_argument_value(&mut self) -> W {
        self.skip(is_space);
        match self.at(self.position) {
            None => {
                self.supported = false;
                W::new()
            }
            Some(0x7b) => {
                self.position += 1;
                self.parse_sequence(Some(0x7d))
            }
            Some(0x5c) => self.parse_command(),
            Some(u) => {
                self.position += 1;
                vec![u]
            }
        }
    }

    fn parse_optional_argument(&mut self) -> Option<W> {
        self.skip(|u| u == 0x20 || u == 0x09);
        if self.at(self.position) != Some(0x5b) {
            return None;
        }
        let Some(end) = find(self.source, &[0x5d], self.position + 1) else {
            self.supported = false;
            return None;
        };
        let value = self.source[self.position + 1..end].to_vec();
        self.position = end + 1;
        Some(self.render_nested(&value, true))
    }

    fn read_raw_group(&mut self) -> Option<W> {
        self.skip(|u| u == 0x20 || u == 0x09);
        if self.at(self.position) != Some(0x7b) {
            self.supported = false;
            return None;
        }
        self.position += 1;
        let start = self.position;
        let mut depth = 1;
        while let Some(character) = self.at(self.position) {
            if character == 0x5c {
                self.position += 2;
                continue;
            }
            match character {
                0x7b => depth += 1,
                0x7d => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                let value = self.source[start..self.position].to_vec();
                self.position += 1;
                return Some(value);
            }
            self.position += 1;
        }
        self.supported = false;
        None
    }

    fn parse_environment(&mut self) -> W {
        let Some(environment) = self.read_raw_group().filter(|e| !e.is_empty()) else {
            return W::new();
        };
        let end_marker = cat(&[&w("\\end{"), &environment, &w("}")]);
        let Some(end) = find(
            self.source,
            &end_marker,
            self.position.min(self.source.len()),
        ) else {
            self.supported = false;
            return W::new();
        };
        let body = self.source[self.position..end].to_vec();
        self.position = end + end_marker.len();
        let name = lossy(&environment);
        let name = if String::from_utf16(&environment).is_ok() {
            name.as_str()
        } else {
            ""
        };
        match name {
            "equation" | "equation*" | "displaymath" => {
                trim(&self.render_nested(&body, true)).to_vec()
            }
            "aligned" | "align" | "align*" | "alignedat" | "alignat" | "alignat*" | "gather"
            | "gathered" | "multline" | "multline*" | "split" => {
                let aligned_at = ["alignedat", "alignat", "alignat*"].contains(&name);
                let aligned_body = if aligned_at {
                    strip_column_spec(&body)
                } else {
                    &body
                };
                let rows: Vec<W> = split_environment_rows(aligned_body)
                    .into_iter()
                    .map(|row| {
                        let cells = split(&row, 0x26);
                        let source = if aligned_at {
                            cells
                                .chunks(2)
                                .map(<[W]>::concat)
                                .collect::<Vec<_>>()
                                .join(&0x20)
                        } else {
                            cells.concat()
                        };
                        trim(&self.render_nested(&source, true)).to_vec()
                    })
                    .filter(|row| !row.is_empty())
                    .collect();
                rows.join(&0x0a)
            }
            "cases" | "cases*" => self.render_cases(&body),
            "array" | "matrix" | "smallmatrix" | "pmatrix" | "bmatrix" | "Bmatrix" | "vmatrix"
            | "Vmatrix" => {
                let matrix_body = if name == "array" {
                    strip_column_spec(&body)
                } else {
                    &body
                };
                self.render_matrix(name, matrix_body)
            }
            _ => {
                self.supported = false;
                body
            }
        }
    }

    fn cells(&mut self, body: &[u16]) -> Vec<Vec<W>> {
        split_environment_rows(body)
            .into_iter()
            .map(|row| {
                split(&row, 0x26)
                    .into_iter()
                    .map(|cell| trim(&self.render_nested(&cell, false)).to_vec())
                    .collect::<Vec<_>>()
            })
            .filter(|row| row.iter().any(|cell| !cell.is_empty()))
            .collect()
    }

    fn render_cases(&mut self, body: &[u16]) -> W {
        let rows = self.cells(body);
        let value_of =
            |row: &[W]| strip_trailing_comma(row.first().map_or(&[][..], |v| v)).to_vec();
        let value_width = rows
            .iter()
            .map(|row| width(&value_of(row)))
            .max()
            .unwrap_or(0);
        let contents: Vec<W> = rows
            .iter()
            .map(|row| {
                let value = value_of(row);
                let condition = row.get(1).cloned().unwrap_or_default();
                if condition.is_empty() {
                    return value;
                }
                let prefix = if starts_with_condition_word(&condition) {
                    " "
                } else {
                    " if "
                };
                cat(&[
                    &value,
                    &repeat(PROTECTED_SPACE, value_width - width(&value)),
                    &w(prefix),
                    &condition,
                ])
            })
            .collect();
        if contents.len() <= 1 {
            return contents
                .first()
                .map_or_else(W::new, |c| cat(&[&w("⎧ "), c]));
        }
        let middle = contents.len() / 2;
        let mut visual_rows: Vec<Option<W>> = contents.iter().cloned().map(Some).collect();
        if contents.len().is_multiple_of(2) {
            visual_rows.insert(middle, None);
        }
        let last = visual_rows.len() - 1;
        let lines = visual_rows
            .into_iter()
            .enumerate()
            .map(|(index, content)| {
                let delimiter = w(if index == 0 {
                    "⎧"
                } else if index == last {
                    "⎩"
                } else {
                    "⎨"
                });
                content.map_or_else(|| delimiter.clone(), |c| cat(&[&delimiter, &w(" "), &c]))
            })
            .collect();
        self.ctx.push(Node::Matrix {
            lines,
            baseline: middle,
        })
    }

    fn render_matrix(&mut self, environment: &str, body: &[u16]) -> W {
        let matrix = self.cells(body);
        let column_count = matrix.iter().map(Vec::len).max().unwrap_or(0);
        let column_widths: Vec<usize> = (0..column_count)
            .map(|c| {
                matrix
                    .iter()
                    .map(|row| row.get(c).map_or(0, |cell| width(cell)))
                    .max()
                    .unwrap_or(0)
            })
            .collect();
        let rows: Vec<W> = matrix
            .iter()
            .map(|row| {
                (0..column_count)
                    .map(|c| {
                        let cell = row.get(c).cloned().unwrap_or_default();
                        let pad = column_widths[c].saturating_sub(width(&cell));
                        cat(&[&cell, &repeat(PROTECTED_SPACE, pad)])
                    })
                    .collect::<Vec<_>>()
                    .join(&w(" │ ")[..])
            })
            .collect();
        let delimiters = match environment {
            "pmatrix" => Some(["⎛", "⎞", "⎜", "⎟", "⎝", "⎠"]),
            "bmatrix" => Some(["⎡", "⎤", "⎢", "⎥", "⎣", "⎦"]),
            "Bmatrix" => Some(["⎧", "⎫", "⎨", "⎬", "⎩", "⎭"]),
            "vmatrix" => Some(["│"; 6]),
            "Vmatrix" => Some(["║"; 6]),
            _ => None,
        };
        let lines: Vec<W> = match delimiters {
            // array, matrix and smallmatrix: no delimiters.
            None => rows,
            Some(d) => {
                let last = rows.len().saturating_sub(1);
                rows.iter()
                    .enumerate()
                    .map(|(index, row)| {
                        let (left, right) = if index == 0 {
                            (d[0], d[1])
                        } else if index == last {
                            (d[4], d[5])
                        } else {
                            (d[2], d[3])
                        };
                        cat(&[&w(left), &w(" "), row, &w(" "), &w(right)])
                    })
                    .collect()
            }
        };
        if lines.len() <= 1 {
            return lines.into_iter().next().unwrap_or_default();
        }
        self.ctx.push(Node::Matrix { lines, baseline: 0 })
    }

    fn render_nested(&mut self, source: &[u16], stack_fractions: bool) -> W {
        let display = self.display && stack_fractions;
        match Parser::new(source, self.ctx, display).render() {
            Some(rendered) => rendered,
            None => {
                self.supported = false;
                source.to_vec()
            }
        }
    }
}

/// Port of `renderLatex` (`packages/tui/src/latex.ts:1488`).
pub fn render_latex(source: String, options: Value) -> Result<Value, String> {
    let display = match &options {
        Value::Null => {
            return Err("TypeError: Cannot read properties of null (reading 'display')".into());
        }
        Value::Object(o) => o.get("display") == Some(&Value::Bool(true)),
        _ => false,
    };
    let source = w(&source);
    let mut ctx = Context {
        nodes: Vec::new(),
        depth: 0,
        overflow: false,
    };
    let rendered = Parser::new(&source, &mut ctx, display).render();
    if ctx.overflow {
        return Err(STACK_OVERFLOW.into());
    }
    let Some(rendered) = rendered else {
        return Ok(js::undefined());
    };
    if ctx.nodes.is_empty() {
        return Ok(js::utf16_string(&replace_all(
            &rendered,
            PROTECTED_SPACE,
            &w(" "),
        )));
    }
    let lines = render_layout(&rendered, &ctx.nodes, 0)?.lines;
    let indentation = lines
        .iter()
        .filter(|line| !trim(line).is_empty())
        .map(|line| line.len() - trim_start(line).len())
        .min();
    let joined = lines
        .iter()
        .map(|line| indentation.map_or(&[][..], |i| trim_end(&line[i.min(line.len())..])))
        .collect::<Vec<_>>()
        .join(&0x0a);
    Ok(js::utf16_string(&replace_all(
        trim_end(&joined),
        PROTECTED_SPACE,
        &w(" "),
    )))
}

// ---------------------------------------------------------------------------------------------
// `visibleWidth` from `packages/tui/src/utils.ts`.
// shared with utils-rs (copied from rust/utils-rs/src/port.rs)
// ---------------------------------------------------------------------------------------------

const ESC: u8 = 0x1b;

// get-east-asian-width 1.6.0 (`lookup-data.js`): its fullwidth and wide ranges, merged.
const WIDE: [(u32, u32); 125] = [
    (0x1100, 0x115F),
    (0x231A, 0x231B),
    (0x2329, 0x232A),
    (0x23E9, 0x23EC),
    (0x23F0, 0x23F0),
    (0x23F3, 0x23F3),
    (0x25FD, 0x25FE),
    (0x2614, 0x2615),
    (0x2630, 0x2637),
    (0x2648, 0x2653),
    (0x267F, 0x267F),
    (0x268A, 0x268F),
    (0x2693, 0x2693),
    (0x26A1, 0x26A1),
    (0x26AA, 0x26AB),
    (0x26BD, 0x26BE),
    (0x26C4, 0x26C5),
    (0x26CE, 0x26CE),
    (0x26D4, 0x26D4),
    (0x26EA, 0x26EA),
    (0x26F2, 0x26F3),
    (0x26F5, 0x26F5),
    (0x26FA, 0x26FA),
    (0x26FD, 0x26FD),
    (0x2705, 0x2705),
    (0x270A, 0x270B),
    (0x2728, 0x2728),
    (0x274C, 0x274C),
    (0x274E, 0x274E),
    (0x2753, 0x2755),
    (0x2757, 0x2757),
    (0x2795, 0x2797),
    (0x27B0, 0x27B0),
    (0x27BF, 0x27BF),
    (0x2B1B, 0x2B1C),
    (0x2B50, 0x2B50),
    (0x2B55, 0x2B55),
    (0x2E80, 0x2E99),
    (0x2E9B, 0x2EF3),
    (0x2F00, 0x2FD5),
    (0x2FF0, 0x2FFF),
    (0x3000, 0x3000),
    (0x3001, 0x303E),
    (0x3041, 0x3096),
    (0x3099, 0x30FF),
    (0x3105, 0x312F),
    (0x3131, 0x318E),
    (0x3190, 0x31E5),
    (0x31EF, 0x321E),
    (0x3220, 0x3247),
    (0x3250, 0xA48C),
    (0xA490, 0xA4C6),
    (0xA960, 0xA97C),
    (0xAC00, 0xD7A3),
    (0xF900, 0xFAFF),
    (0xFE10, 0xFE19),
    (0xFE30, 0xFE52),
    (0xFE54, 0xFE66),
    (0xFE68, 0xFE6B),
    (0xFF01, 0xFF60),
    (0xFFE0, 0xFFE6),
    (0x16FE0, 0x16FE4),
    (0x16FF0, 0x16FF6),
    (0x17000, 0x18CD5),
    (0x18CFF, 0x18D1E),
    (0x18D80, 0x18DF2),
    (0x1AFF0, 0x1AFF3),
    (0x1AFF5, 0x1AFFB),
    (0x1AFFD, 0x1AFFE),
    (0x1B000, 0x1B122),
    (0x1B132, 0x1B132),
    (0x1B150, 0x1B152),
    (0x1B155, 0x1B155),
    (0x1B164, 0x1B167),
    (0x1B170, 0x1B2FB),
    (0x1D300, 0x1D356),
    (0x1D360, 0x1D376),
    (0x1F004, 0x1F004),
    (0x1F0CF, 0x1F0CF),
    (0x1F18E, 0x1F18E),
    (0x1F191, 0x1F19A),
    (0x1F200, 0x1F202),
    (0x1F210, 0x1F23B),
    (0x1F240, 0x1F248),
    (0x1F250, 0x1F251),
    (0x1F260, 0x1F265),
    (0x1F300, 0x1F320),
    (0x1F32D, 0x1F335),
    (0x1F337, 0x1F37C),
    (0x1F37E, 0x1F393),
    (0x1F3A0, 0x1F3CA),
    (0x1F3CF, 0x1F3D3),
    (0x1F3E0, 0x1F3F0),
    (0x1F3F4, 0x1F3F4),
    (0x1F3F8, 0x1F43E),
    (0x1F440, 0x1F440),
    (0x1F442, 0x1F4FC),
    (0x1F4FF, 0x1F53D),
    (0x1F54B, 0x1F54E),
    (0x1F550, 0x1F567),
    (0x1F57A, 0x1F57A),
    (0x1F595, 0x1F596),
    (0x1F5A4, 0x1F5A4),
    (0x1F5FB, 0x1F64F),
    (0x1F680, 0x1F6C5),
    (0x1F6CC, 0x1F6CC),
    (0x1F6D0, 0x1F6D2),
    (0x1F6D5, 0x1F6D8),
    (0x1F6DC, 0x1F6DF),
    (0x1F6EB, 0x1F6EC),
    (0x1F6F4, 0x1F6FC),
    (0x1F7E0, 0x1F7EB),
    (0x1F7F0, 0x1F7F0),
    (0x1F90C, 0x1F93A),
    (0x1F93C, 0x1F945),
    (0x1F947, 0x1F9FF),
    (0x1FA70, 0x1FA7C),
    (0x1FA80, 0x1FA8A),
    (0x1FA8E, 0x1FAC6),
    (0x1FAC8, 0x1FAC8),
    (0x1FACD, 0x1FADC),
    (0x1FADF, 0x1FAEA),
    (0x1FAEF, 0x1FAF8),
    (0x20000, 0x2FFFD),
    (0x30000, 0x3FFFD),
];

/// `eastAsianWidth(cp)` with `ambiguousAsWide: false`.
fn east_asian_width(c: char) -> f64 {
    let cp = c as u32;
    let i = WIDE.partition_point(|&(_, end)| end < cp);
    if WIDE.get(i).is_some_and(|&(start, _)| start <= cp) {
        2.0
    } else {
        1.0
    }
}

fn gc(c: char) -> GeneralCategory {
    CodePointMapData::<GeneralCategory>::new().get(c)
}

fn is_mark(c: char) -> bool {
    GeneralCategoryGroup::Mark.contains(gc(c))
}

fn is_default_ignorable(c: char) -> bool {
    CodePointSetData::new::<DefaultIgnorableCodePoint>().contains(c)
}

/// `\p{Default_Ignorable_Code_Point}|\p{Control}|\p{Mark}` (a Rust string holds no surrogates).
fn is_zero_width(c: char) -> bool {
    is_default_ignorable(c) || gc(c) == GeneralCategory::Control || is_mark(c)
}

/// The zero-width set plus `\p{Format}`.
fn is_non_printing(c: char) -> bool {
    is_zero_width(c) || gc(c) == GeneralCategory::Format
}

fn is_terminal_spacing_mark(c: char) -> bool {
    (gc(c) == GeneralCategory::SpacingMark && !matches!(c, '\u{1734}' | '\u{302E}' | '\u{302F}'))
        || matches!(
            c,
            '\u{065F}' | '\u{0F7F}' | '\u{102B}' | '\u{102C}' | '\u{1031}' | '\u{1033}'..='\u{1035}'
                | '\u{1038}' | '\u{103A}'..='\u{103E}'
        )
}

/// `/^\p{RGI_Emoji}$/v`. The emojis crate lists the fully-qualified emoji of Emoji 18.0; RGI
/// `/^\p{RGI_Emoji}$/v`. The emojis crate lists the fully-qualified emoji of Emoji 18.0; RGI
/// also holds the skin tone and hair components on their own.
fn is_rgi_emoji(s: &str) -> bool {
    let mut chars = s.chars();
    if let (Some(c), None) = (chars.next(), chars.next())
        && matches!(c, '\u{1F3FB}'..='\u{1F3FF}' | '\u{1F9B0}'..='\u{1F9B3}')
    {
        return true;
    }
    emojis::get(s).is_some_and(|e| e.as_str() == s)
}

fn could_be_emoji(segment: &str) -> bool {
    let cp = segment.chars().next().map_or(0, |c| c as u32);
    (0x1f000..=0x1fbff).contains(&cp)
        || (0x2300..=0x23ff).contains(&cp)
        || (0x2600..=0x27bf).contains(&cp)
        || (0x2b50..=0x2b55).contains(&cp)
        || segment.contains('\u{FE0F}')
        || utf16_len(segment) > 2
}

fn utf16_len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// Length in bytes of the ANSI/OSC/APC escape sequence starting at `pos`, or 0.
fn ansi_len(s: &[u8], pos: usize) -> usize {
    if s.get(pos) != Some(&ESC) {
        return 0;
    }
    match s.get(pos + 1) {
        Some(b'[') => s[pos + 2..]
            .iter()
            .position(|c| b"mGKHJ".contains(c))
            .map_or(0, |j| j + 3),
        Some(b']' | b'_') => {
            let body = &s[pos + 2..];
            for (j, &c) in body.iter().enumerate() {
                if c == 0x07 {
                    return j + 3;
                }
                if c == ESC && body.get(j + 1) == Some(&b'\\') {
                    return j + 4;
                }
            }
            0
        }
        _ => 0,
    }
}

/// A piece of terminal text: an escape sequence, or the visible text up to the next one.
enum Part<'a> {
    Ansi,
    Text(&'a str),
}

fn parts(s: &str) -> impl Iterator<Item = Part<'_>> {
    let bytes = s.as_bytes();
    let mut i = 0;
    std::iter::from_fn(move || {
        if i >= s.len() {
            return None;
        }
        let start = i;
        let n = ansi_len(bytes, i);
        if n > 0 {
            i += n;
            return Some(Part::Ansi);
        }
        i += 1;
        while i < s.len() && !(bytes[i] == ESC && ansi_len(bytes, i) > 0) {
            i += 1;
        }
        Some(Part::Text(&s[start..i]))
    })
}

fn graphemes(s: &str) -> impl Iterator<Item = &str> {
    s.graphemes(true)
}

fn grapheme_width(segment: &str) -> f64 {
    let mut chars = segment.chars();
    if let (Some(c), None) = (chars.next(), chars.next())
        && c <= '\u{FFFF}'
    {
        if (' '..='~').contains(&c) {
            return 1.0;
        }
        if c == '\t' {
            return 3.0;
        }
    }
    cluster_width(segment)
}

fn cluster_width(segment: &str) -> f64 {
    if segment.chars().all(is_terminal_spacing_mark) {
        return segment.chars().count() as f64;
    }
    if segment.chars().all(is_zero_width) {
        return 0.0;
    }
    if could_be_emoji(segment) && is_rgi_emoji(segment) {
        return 2.0;
    }
    let mut chars = segment.trim_start_matches(is_non_printing).chars();
    let Some(base) = chars.next() else {
        return 0.0;
    };
    if ('\u{1F1E6}'..='\u{1F1FF}').contains(&base) {
        return 2.0;
    }
    let mut width = east_asian_width(base);
    let mut follows_mark = false;
    for c in chars {
        if is_terminal_spacing_mark(c) {
            width += 1.0;
            follows_mark = false;
        } else if is_mark(c) {
            follows_mark = true;
        } else if !is_non_printing(c) {
            if follows_mark || ('\u{FF00}'..='\u{FFEF}').contains(&c) {
                width += east_asian_width(c);
            } else if c == '\u{0E33}' || c == '\u{0EB3}' {
                width += 1.0;
            }
            follows_mark = false;
        }
    }
    width
}

fn ascii_visible_width(s: &str) -> Option<f64> {
    let bytes = s.as_bytes();
    let (mut width, mut i) = (0.0, 0);
    while i < bytes.len() {
        match bytes[i] {
            0x20..=0x7e => (width, i) = (width + 1.0, i + 1),
            0x09 => (width, i) = (width + 3.0, i + 1),
            ESC => match ansi_len(bytes, i) {
                0 => return None,
                n => i += n,
            },
            _ => return None,
        }
    }
    Some(width)
}

fn strip_ansi(s: &str) -> String {
    parts(s)
        .filter_map(|p| match p {
            Part::Text(t) => Some(t),
            Part::Ansi => None,
        })
        .collect()
}

fn width_of(s: &str) -> f64 {
    if s.is_empty() {
        return 0.0;
    }
    if let Some(w) = ascii_visible_width(s) {
        return w;
    }
    let mut clean = Cow::Borrowed(s);
    if s.contains('\t') {
        clean = Cow::Owned(s.replace('\t', "   "));
    }
    if clean.contains('\x1b') {
        clean = Cow::Owned(strip_ansi(&clean));
    }
    graphemes(&clean).map(grapheme_width).sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn render(source: &str, display: bool) -> Value {
        render_latex(source.into(), json!({ "display": display })).unwrap()
    }

    #[test]
    fn inline_text() {
        assert_eq!(
            render(r"\mathbb{C}^3 \to \mathbb{C}^3", false),
            json!("ℂ³ → ℂ³")
        );
        assert_eq!(
            render(r"F_1 = -\frac{1}{4x^2}.", false),
            json!("F₁ = -1/(4x²).")
        );
        assert_eq!(render(r"\sin x", false), json!("sin x"));
        assert!(js::is_undefined(&render(r"\unknown", false)));
    }

    #[test]
    fn display_stacks_fractions() {
        assert_eq!(render(r"\frac{a}{b}", true), json!("a\n─\nb"));
    }

    #[test]
    fn helpers() {
        assert_eq!(
            split_environment_rows(&w(r"a\\[2pt]b\\c")),
            vec![w("a"), w("b"), w("c")]
        );
        assert!(starts_with_condition_word(&w("Otherwise x")));
        assert!(!starts_with_condition_word(&w("iffy")));
        assert_eq!(normalize_script_value(&w(" n + 1 ")), w("n+1"));
        assert_eq!(strip_trailing_comma(&w("a, ")), &w("a")[..]);
    }

    #[test]
    fn self_referential_marker_overflows() {
        let source = "x^{\u{f0000}0\u{f0001}}";
        assert_eq!(
            render_latex(source.into(), json!({"display": true})),
            Err(STACK_OVERFLOW.into())
        );
        assert!(render_latex("x".into(), Value::Null).is_err());
        let deep = format!(
            "{}x{}",
            "{".repeat(MAX_DEPTH + 1),
            "}".repeat(MAX_DEPTH + 1)
        );
        assert_eq!(
            render_latex(deep, js::undefined()),
            Err(STACK_OVERFLOW.into())
        );
        let ok = format!(
            "{}x{}",
            "{".repeat(MAX_DEPTH - 2),
            "}".repeat(MAX_DEPTH - 2)
        );
        assert_eq!(render_latex(ok, js::undefined()), Ok(json!("x")));
    }
}
