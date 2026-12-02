//! `packages/coding-agent/src/utils/syntax-highlight.ts` and the highlight.js 10.7.3 it drives (ADR-016), for the
//! interactive Markdown code blocks (`theme.ts` `highlightCode`). Shared with syntax-highlight-rs (copied from
//! rust/syntax-highlight-rs/src/port/): the wrapper's op list became these functions on one highlight.js instance per
//! thread, as the module's own `hljs` is one per process.

mod compile;
mod grammar;
mod hljs;
mod regex;
mod render;
mod timsort;
mod utf16;

use std::cell::RefCell;

pub use render::Theme;

thread_local! {
    /// highlight.js with the eager languages registered; `Err` if a grammar failed to compile.
    static HLJS: RefCell<Result<hljs::Hljs, String>> = RefCell::new(hljs::Hljs::new());
}

/// `loadAllHighlightLanguages()`: the deferred grammars register (once the import resolves in the original).
pub fn load_all_highlight_languages() -> Result<(), String> {
    HLJS.with(|h| match &mut *h.borrow_mut() {
        Ok(hljs) => hljs.load_all(),
        Err(e) => Err(e.clone()),
    })
}

/// `supportsLanguage(name)`.
pub fn supports_language(name: &str) -> bool {
    HLJS.with(|h| {
        h.borrow()
            .as_ref()
            .is_ok_and(|hljs| hljs.get_language(name).is_some())
    })
}

/// `highlight(code, { language, ignoreIllegals: true, theme })`: highlight.js's HTML rendered with the theme.
pub fn highlight(code: &str, language: &str, theme: &Theme) -> Result<String, String> {
    HLJS.with(|h| {
        let h = h.borrow();
        let hljs = h.as_ref().map_err(Clone::clone)?;
        let code: Vec<u16> = code.encode_utf16().collect();
        let html = hljs.highlight(&code, language, true)?.value;
        Ok(String::from_utf16_lossy(&render::render_highlighted_html(
            &html, theme,
        )?))
    })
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
        assert!(bad.is_empty(), "compiled differently: {bad:?}");
    }

    #[test]
    fn highlights_with_the_theme_after_the_eager_languages() {
        let theme: Theme = [("keyword", ("<", ">")), ("comment", ("[", "]"))]
            .into_iter()
            .map(|(k, (a, b))| {
                (
                    k.to_string(),
                    (a.encode_utf16().collect(), b.encode_utf16().collect()),
                )
            })
            .collect();
        assert_eq!(
            highlight("let x = 1; // hi", "rust", &theme).as_deref(),
            Ok("<let> x = 1; [// hi]")
        );
        assert!(supports_language("Python"));
        assert!(!supports_language("xml"));
        assert_eq!(load_all_highlight_languages(), Ok(()));
        assert!(supports_language("HTML"));
    }
}
