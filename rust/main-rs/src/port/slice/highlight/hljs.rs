//! highlight.js 10.7.3's highlighter (`HLJS` in `lib/core.js`): the language registry, `_highlight` with its
//! resumable multi-regex matcher, `highlightAuto` and the HTML emitter, line for line.
//!
//! State that JS keeps on the compiled mode objects lives in [`Lang`], one per registration: a mode's `data`
//! (`_beginMatch` of the `END_SAME_AS_BEGIN` callbacks), `endRe`s set while highlighting, and each matcher's
//! `regexIndex` and rule positions. Rule positions are shared between a matcher's `MultiRegex`es, so building the
//! matcher for a later start index renumbers them for the earlier ones too, as in JS.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use super::compile::{CLang, RMode, RuleKind, SubLanguage, compiled};
use super::grammar::{Callback, grammars};
use super::regex::{JsRegex, Text, escape};
use super::timsort::sort;
use super::utf16::index_of;

/// The HTML output of a highlight: text escaped, scopes as `<span class="hljs-...">`.
#[derive(Clone, Default)]
pub struct Emitter {
    buf: Vec<u16>,
    /// Open nodes below the root, and whether each wrote a span.
    open: Vec<bool>,
}

fn push_str(buf: &mut Vec<u16>, s: &str) {
    buf.extend(s.encode_utf16());
}

/// `escapeHTML(value)`.
pub fn escape_html(out: &mut Vec<u16>, text: &[u16]) {
    for &u in text {
        match u {
            0x26 => push_str(out, "&amp;"),
            0x3C => push_str(out, "&lt;"),
            0x3E => push_str(out, "&gt;"),
            0x22 => push_str(out, "&quot;"),
            0x27 => push_str(out, "&#x27;"),
            _ => out.push(u),
        }
    }
}

impl Emitter {
    fn add_text(&mut self, text: &[u16]) {
        escape_html(&mut self.buf, text);
    }

    fn open_node(&mut self, kind: &str) {
        let wraps = !kind.is_empty();
        if wraps {
            push_str(&mut self.buf, &format!("<span class=\"hljs-{kind}\">"));
        }
        self.open.push(wraps);
    }

    fn close_node(&mut self) {
        if let Some(wraps) = self.open.pop()
            && wraps
        {
            push_str(&mut self.buf, "</span>");
        }
    }

    fn add_keyword(&mut self, text: &[u16], kind: &str) {
        if text.is_empty() {
            return;
        }
        self.open_node(kind);
        self.add_text(text);
        self.close_node();
    }

    fn add_sublanguage(&mut self, other: &Emitter, name: Option<&str>) {
        let name = name.filter(|n| !n.is_empty());
        if let Some(name) = name {
            push_str(&mut self.buf, &format!("<span class=\"{name}\">"));
        }
        self.buf.extend(other.html());
        if name.is_some() {
            push_str(&mut self.buf, "</span>");
        }
    }

    /// `toHTML()`: the tree walk closes every open node.
    pub fn html(&self) -> Vec<u16> {
        let mut out = self.buf.clone();
        for _ in self.open.iter().filter(|w| **w) {
            push_str(&mut out, "</span>");
        }
        out
    }
}

/// A `ResumableMultiRegex`'s state.
struct MState {
    positions: Vec<usize>,
    built: Vec<bool>,
    regex_index: usize,
}

/// A registered language: its compiled grammar and the state highlight.js keeps on its objects.
pub struct Lang {
    pub c: Rc<CLang>,
    /// `mode.data._beginMatch` per mode with a `data` object.
    data: RefCell<HashMap<usize, Option<Vec<u16>>>>,
    /// `mode.endRe` assigned while highlighting (`None`: assigned `undefined`).
    end_re: RefCell<HashMap<usize, Option<Rc<JsRegex>>>>,
    matchers: RefCell<HashMap<usize, MState>>,
}

/// A mode on the stack (`Object.create(mode, {parent})`); `own_data` once it got a `data` object of its own.
#[derive(Clone, Copy)]
pub struct Frame {
    mode: usize,
    own_data: bool,
}

/// A `HighlightResult`.
pub struct HResult {
    pub relevance: f64,
    pub value: Vec<u16>,
    pub language: Option<String>,
    #[expect(
        dead_code,
        reason = "highlight.js's result field; only the wrapper's `hljs` op read it"
    )]
    pub illegal: bool,
    emitter: Emitter,
    top: Option<Vec<Frame>>,
}

/// An `AutoHighlightResult`: the best result, and the second best's language and relevance.
pub type AutoResult = (HResult, Option<(Option<String>, f64)>);

/// The highlight.js instance: registered languages in order, and aliases.
pub struct Hljs {
    languages: Vec<(String, Rc<Lang>)>,
    aliases: HashMap<String, String>,
}

enum Fail {
    Illegal,
    Other,
}

impl From<String> for Fail {
    fn from(_: String) -> Fail {
        Fail::Other
    }
}

/// One `RegExpMatchArray` of a matcher, enhanced with its rule.
struct Match {
    index: usize,
    groups: Vec<Option<std::ops::Range<usize>>>,
    kind: RuleKind,
    position: usize,
}

impl Hljs {
    /// highlight.js with `syntax-highlight.ts`'s eager languages registered.
    pub fn new() -> Result<Hljs, String> {
        let mut hljs = Hljs {
            languages: Vec::new(),
            aliases: HashMap::new(),
        };
        for name in &grammars().eager {
            hljs.register(name)?;
        }
        Ok(hljs)
    }

    /// `import("highlight.js/lib/index.js")`: registers every language again, in its order.
    pub fn load_all(&mut self) -> Result<(), String> {
        for name in &grammars().order {
            self.register(name)?;
        }
        Ok(())
    }

    fn register(&mut self, name: &str) -> Result<(), String> {
        let c = compiled(name)?;
        let lang = Rc::new(Lang {
            c,
            data: RefCell::default(),
            end_re: RefCell::default(),
            matchers: RefCell::default(),
        });
        for alias in &lang.c.aliases {
            self.aliases.insert(alias.to_lowercase(), name.to_string());
        }
        match self.languages.iter_mut().find(|(n, _)| n == name) {
            Some(entry) => entry.1 = lang,
            None => self.languages.push((name.to_string(), lang)),
        }
        Ok(())
    }

    fn exact(&self, name: &str) -> Option<Rc<Lang>> {
        self.languages
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, l)| l.clone())
    }

    /// `getLanguage(name)`.
    pub fn get_language(&self, name: &str) -> Option<Rc<Lang>> {
        let name = name.to_lowercase();
        self.exact(&name)
            .or_else(|| self.aliases.get(&name).and_then(|n| self.exact(n)))
    }

    /// `highlight(code, {language, ignoreIllegals})`.
    pub fn highlight(
        &self,
        code: &[u16],
        language: &str,
        ignore_illegals: bool,
    ) -> Result<HResult, String> {
        self.highlight_inner(language, code, ignore_illegals, None)
    }

    /// `_highlight(languageName, codeToHighlight, ignoreIllegals, continuation)`.
    fn highlight_inner(
        &self,
        name: &str,
        code: &[u16],
        ignore_illegals: bool,
        continuation: Option<Vec<Frame>>,
    ) -> Result<HResult, String> {
        let Some(lang) = self.get_language(name) else {
            return Err(format!("Error: Unknown language: \"{name}\""));
        };
        let root = lang.c.root;
        let mut run = Run {
            hljs: self,
            lang: lang.clone(),
            code: Text::new(code.to_vec()),
            ignore_illegals,
            top: continuation.unwrap_or_else(|| {
                vec![Frame {
                    mode: root,
                    own_data: false,
                }]
            }),
            emitter: Emitter::default(),
            mode_buffer: Vec::new(),
            relevance: 0.0,
            iterations: 0,
            resume: false,
            last_match: None,
            continuations: HashMap::new(),
        };
        run.process_continuations();
        let mut index = 0;
        let outcome = run.run(&mut index);
        let language = Some(name.to_string());
        let mut escaped = Vec::new();
        escape_html(&mut escaped, code);
        Ok(match outcome {
            Ok(()) => HResult {
                relevance: run.relevance.floor(),
                value: run.emitter.html(),
                language,
                illegal: false,
                emitter: run.emitter,
                top: Some(run.top),
            },
            Err(Fail::Illegal) => HResult {
                relevance: 0.0,
                value: escaped,
                language: None,
                illegal: true,
                emitter: run.emitter,
                top: None,
            },
            Err(Fail::Other) => HResult {
                relevance: 0.0,
                value: escaped,
                language,
                illegal: false,
                emitter: run.emitter,
                top: Some(run.top),
            },
        })
    }

    /// `highlightAuto(code, languageSubset)`.
    pub fn highlight_auto(
        &self,
        code: &[u16],
        subset: Option<&[String]>,
    ) -> Result<AutoResult, String> {
        let names: Vec<String> = match subset {
            Some(s) => s.to_vec(),
            None => self.languages.iter().map(|(n, _)| n.clone()).collect(),
        };
        let mut plaintext = HResult {
            relevance: 0.0,
            value: Vec::new(),
            language: None,
            illegal: false,
            emitter: Emitter::default(),
            top: None,
        };
        escape_html(&mut plaintext.value, code);
        plaintext.emitter.add_text(code);
        let names: Vec<&String> = names
            .iter()
            .filter(|n| {
                self.get_language(n)
                    .is_some_and(|l| !l.c.disable_autodetect)
            })
            .collect();
        let mut results = vec![plaintext];
        for name in names {
            results.push(self.highlight_inner(name, code, false, None)?);
        }
        let mut order: Vec<usize> = (0..results.len()).collect();
        sort(&mut order, |&a, &b| {
            let (a, b) = (&results[a], &results[b]);
            if a.relevance != b.relevance {
                return b.relevance - a.relevance;
            }
            if let (Some(al), Some(bl)) = (&a.language, &b.language) {
                let superset = |x: &str, y: &str| {
                    self.get_language(x)
                        .and_then(|l| l.c.superset_of.clone())
                        .is_some_and(|s| &*s == y)
                };
                if superset(al, bl) {
                    return 1.0;
                } else if superset(bl, al) {
                    return -1.0;
                }
            }
            0.0
        });
        let second = order
            .get(1)
            .map(|&i| (results[i].language.clone(), results[i].relevance));
        Ok((results.swap_remove(order[0]), second))
    }
}

/// The state of one `_highlight` call.
struct Run<'h> {
    hljs: &'h Hljs,
    lang: Rc<Lang>,
    code: Text,
    ignore_illegals: bool,
    top: Vec<Frame>,
    emitter: Emitter,
    mode_buffer: Vec<u16>,
    relevance: f64,
    iterations: usize,
    resume: bool,
    /// `lastMatch`: whether it was a begin, and its index.
    last_match: Option<(bool, usize)>,
    continuations: HashMap<Rc<str>, Option<Vec<Frame>>>,
}

impl Run<'_> {
    fn mode(&self, id: usize) -> &RMode {
        &self.lang.c.modes[id]
    }

    fn top_mode(&self) -> Result<usize, Fail> {
        self.top.last().map(|f| f.mode).ok_or(Fail::Other)
    }

    fn run(&mut self, index: &mut usize) -> Result<(), Fail> {
        self.consider_all()?;
        loop {
            self.iterations += 1;
            if self.resume {
                self.resume = false;
            } else {
                self.consider_all()?;
            }
            let Some(m) = self.exec(*index)? else { break };
            let before = self.code.units[*index..m.index].to_vec();
            let processed = self.process_lexeme(&before, Some(&m))?;
            *index = m.index + processed;
        }
        let rest = self.code.units[(*index).min(self.code.units.len())..].to_vec();
        self.process_lexeme(&rest, None)?;
        while !self.emitter.open.is_empty() {
            self.emitter.close_node();
        }
        Ok(())
    }

    fn matcher(&self) -> Result<usize, Fail> {
        self.mode(self.top_mode()?).matcher.ok_or(Fail::Other)
    }

    fn consider_all(&mut self) -> Result<(), Fail> {
        let m = self.matcher()?;
        let c = &self.lang.c;
        self.lang
            .matchers
            .borrow_mut()
            .entry(m)
            .or_insert_with(|| new_state(c.matchers[m].rules.len()))
            .regex_index = 0;
        Ok(())
    }

    /// `top.matcher.exec(codeToHighlight)` with `lastIndex = index`.
    fn exec(&mut self, last_index: usize) -> Result<Option<Match>, Fail> {
        let mi = self.matcher()?;
        let lang = self.lang.clone();
        let def = &lang.c.matchers[mi];
        let mut states = lang.matchers.borrow_mut();
        let state = states
            .entry(mi)
            .or_insert_with(|| new_state(def.rules.len()));
        let mut result = self.multi_exec(state, mi, state.regex_index, last_index)?;
        if state.regex_index != 0 && !result.as_ref().is_some_and(|r| r.index == last_index) {
            result = self.multi_exec(state, mi, 0, last_index + 1)?;
        }
        if let Some(r) = &result {
            state.regex_index += r.position + 1;
            if state.regex_index == def.count {
                state.regex_index = 0;
            }
        }
        Ok(result)
    }

    /// `getMatcher(start)` then its `exec`.
    fn multi_exec(
        &self,
        state: &mut MState,
        mi: usize,
        start: usize,
        last_index: usize,
    ) -> Result<Option<Match>, Fail> {
        let def = &self.lang.c.matchers[mi];
        if start < state.built.len() && !state.built[start] {
            state.built[start] = true;
            for (j, p) in state.positions[start..].iter_mut().enumerate() {
                *p = j;
            }
        }
        let multi = def.multi(start)?;
        let Some(re) = &multi.re else { return Ok(None) };
        let Some(found) = re.exec(&self.code, last_index) else {
            return Ok(None);
        };
        let i = found
            .groups
            .iter()
            .skip(1)
            .position(Option::is_some)
            .map(|i| i + 1)
            .ok_or(Fail::Other)?;
        let rule = multi
            .groups
            .iter()
            .find(|(g, _)| *g == i)
            .map(|(_, r)| *r)
            .ok_or(Fail::Other)?;
        Ok(Some(Match {
            index: found.index,
            groups: found.groups[i..].to_vec(),
            kind: def.rules[rule].1,
            position: state.positions[rule],
        }))
    }

    fn group(&self, m: &Match, i: usize) -> Option<Vec<u16>> {
        m.groups
            .get(i)
            .cloned()
            .flatten()
            .map(|r| self.code.units[r].to_vec())
    }

    fn process_lexeme(&mut self, before: &[u16], m: Option<&Match>) -> Result<usize, Fail> {
        self.mode_buffer.extend_from_slice(before);
        let Some(m) = m else {
            self.process_buffer()?;
            return Ok(0);
        };
        let lexeme = self.group(m, 0).unwrap_or_default();
        if self
            .last_match
            .is_some_and(|(begin, index)| begin && index == m.index)
            && m.kind == RuleKind::End
            && lexeme.is_empty()
        {
            let end = (m.index + 1).min(self.code.units.len());
            let skipped = self.code.units[m.index.min(end)..end].to_vec();
            self.mode_buffer.extend(skipped);
            return Ok(1);
        }
        self.last_match = Some((matches!(m.kind, RuleKind::Begin(_)), m.index));
        match m.kind {
            RuleKind::Begin(rule) => return self.do_begin_match(m, rule, &lexeme),
            RuleKind::Illegal if !self.ignore_illegals => return Err(Fail::Illegal),
            RuleKind::End => {
                if let Some(processed) = self.do_end_match(m, &lexeme)? {
                    return Ok(processed);
                }
            }
            RuleKind::Illegal => {}
        }
        if m.kind == RuleKind::Illegal && lexeme.is_empty() {
            return Ok(1);
        }
        if self.iterations > 100_000 && self.iterations > m.index * 3 {
            return Err(Fail::Other);
        }
        self.mode_buffer.extend_from_slice(&lexeme);
        Ok(lexeme.len())
    }

    /// Runs a callback; whether it ignored the match. `frame` is the frame of an `on:end` (else the begin rule's
    /// own `data`).
    fn callback(
        &mut self,
        cb: Callback,
        m: &Match,
        lexeme: &[u16],
        mode: usize,
        frame: Option<usize>,
    ) -> bool {
        let code = &self.code.units;
        match cb {
            Callback::Shebang => m.index != 0,
            Callback::SkipIfHasPrecedingDot => m.index > 0 && code[m.index - 1] == u16::from(b'.'),
            Callback::EndSameAsBeginBegin => {
                let g = self.group(m, 1);
                self.lang.data.borrow_mut().insert(mode, g);
                false
            }
            Callback::EndSameAsBeginEnd => {
                let begin = match frame {
                    Some(f) if self.top[f].own_data => None,
                    Some(f) => match self.lang.data.borrow().get(&mode) {
                        Some(v) => v.clone(),
                        None => {
                            self.top[f].own_data = true;
                            None
                        }
                    },
                    None => self.lang.data.borrow().get(&mode).cloned().flatten(),
                };
                begin != self.group(m, 1)
            }
            Callback::XmlIsTrulyOpeningTag => {
                let after = lexeme.len() + m.index;
                match code.get(after) {
                    Some(0x3C) => true,
                    Some(0x3E) => {
                        let mut tag: Vec<u16> = "</".encode_utf16().collect();
                        tag.extend_from_slice(lexeme.get(1..).unwrap_or_default());
                        index_of(code, &tag, after).is_none()
                    }
                    _ => false,
                }
            }
            Callback::MathematicaSystemSymbol => !grammars().system_symbols.contains(lexeme),
            Callback::RBeforeMatch => false,
        }
    }

    fn do_begin_match(
        &mut self,
        m: &Match,
        new_mode: usize,
        lexeme: &[u16],
    ) -> Result<usize, Fail> {
        self.lang.data.borrow_mut().entry(new_mode).or_insert(None);
        let rm = self.mode(new_mode);
        let callbacks = [
            rm.before_begin.then_some(Callback::SkipIfHasPrecedingDot),
            rm.on_begin,
        ];
        for cb in callbacks.into_iter().flatten() {
            if self.callback(cb, m, lexeme, new_mode, None) {
                return Ok(self.do_ignore(lexeme));
            }
        }
        let rm = self.mode(new_mode);
        if rm.end_same_as_begin {
            let re = escape(lexeme).map(Rc::new)?;
            self.lang.end_re.borrow_mut().insert(new_mode, Some(re));
        }
        let (skip, exclude_begin, return_begin) = (rm.skip, rm.exclude_begin, rm.return_begin);
        if skip {
            self.mode_buffer.extend_from_slice(lexeme);
        } else {
            if exclude_begin {
                self.mode_buffer.extend_from_slice(lexeme);
            }
            self.process_buffer()?;
            if !return_begin && !exclude_begin {
                self.mode_buffer = lexeme.to_vec();
            }
        }
        self.start_new_mode(new_mode);
        Ok(if return_begin { 0 } else { lexeme.len() })
    }

    fn do_ignore(&mut self, lexeme: &[u16]) -> usize {
        let index = self
            .matcher()
            .ok()
            .and_then(|m| self.lang.matchers.borrow().get(&m).map(|s| s.regex_index));
        if index == Some(0) {
            match lexeme.first() {
                Some(&u) => self.mode_buffer.push(u),
                None => self.mode_buffer.extend("undefined".encode_utf16()),
            }
            1
        } else {
            self.resume = true;
            0
        }
    }

    fn start_new_mode(&mut self, mode: usize) {
        if let Some(class) = self.mode(mode).class_name.clone() {
            let kind = self.lang.c.alias(&class).to_string();
            self.emitter.open_node(&kind);
        }
        self.top.push(Frame {
            mode,
            own_data: false,
        });
    }

    /// `mode.endRe` of a mode.
    fn end_re(&self, mode: usize) -> Result<Option<Rc<JsRegex>>, Fail> {
        if let Some(re) = self.lang.end_re.borrow().get(&mode) {
            return Ok(re.clone());
        }
        match self.mode(mode).end_re {
            Some(r) => Ok(Some(self.lang.c.regexes[r].get()?)),
            None => Ok(None),
        }
    }

    /// `endOfMode(mode, match, matchPlusRemainder)`: the frame that ends, if any.
    fn end_of_mode(
        &mut self,
        f: usize,
        m: &Match,
        lexeme: &[u16],
        rest: usize,
    ) -> Result<Option<usize>, Fail> {
        let mode = self.top[f].mode;
        let mut matched = self
            .end_re(mode)?
            .is_some_and(|re| re.matches_at_start(&self.code, rest));
        if matched {
            if let Some(cb) = self.mode(mode).on_end
                && self.callback(cb, m, lexeme, mode, Some(f))
            {
                matched = false;
            }
            if matched {
                let mut f = f;
                while self.mode(self.top[f].mode).ends_parent && f > 0 {
                    f -= 1;
                }
                return Ok(Some(f));
            }
        }
        if self.mode(mode).ends_with_parent {
            if f == 0 {
                return Err(Fail::Other);
            }
            return self.end_of_mode(f - 1, m, lexeme, rest);
        }
        Ok(None)
    }

    fn do_end_match(&mut self, m: &Match, lexeme: &[u16]) -> Result<Option<usize>, Fail> {
        let Some(end) = self.end_of_mode(self.top.len() - 1, m, lexeme, m.index)? else {
            return Ok(None);
        };
        let origin = self.mode(self.top_mode()?);
        let (skip, return_end, exclude_end) = (origin.skip, origin.return_end, origin.exclude_end);
        if skip {
            self.mode_buffer.extend_from_slice(lexeme);
        } else {
            if !(return_end || exclude_end) {
                self.mode_buffer.extend_from_slice(lexeme);
            }
            self.process_buffer()?;
            if exclude_end {
                self.mode_buffer = lexeme.to_vec();
            }
        }
        let end_mode = self.top[end].mode;
        loop {
            let frame = self.top.pop().ok_or(Fail::Other)?;
            let mode = self.mode(frame.mode);
            let (class, counts, relevance) = (
                mode.class_name.is_some(),
                !mode.skip && !mode.sub_language_truthy,
                mode.relevance,
            );
            if class {
                self.emitter.close_node();
            }
            if counts {
                self.relevance += relevance;
            }
            if self.top.len() <= end {
                break;
            }
        }
        if let Some(starts) = self.mode(end_mode).starts {
            if self.mode(end_mode).end_same_as_begin {
                let re = self.end_re(end_mode)?;
                self.lang.end_re.borrow_mut().insert(starts, re);
            }
            self.start_new_mode(starts);
        }
        Ok(Some(if return_end { 0 } else { lexeme.len() }))
    }

    fn process_continuations(&mut self) {
        let classes: Vec<Rc<str>> = self.top[1..]
            .iter()
            .filter_map(|f| self.mode(f.mode).class_name.clone())
            .collect();
        for class in classes {
            self.emitter.open_node(&class);
        }
    }

    fn process_buffer(&mut self) -> Result<(), Fail> {
        if self.mode(self.top_mode()?).sub_language.is_some() {
            self.process_sub_language()?;
        } else {
            self.process_keywords()?;
        }
        self.mode_buffer.clear();
        Ok(())
    }

    fn process_keywords(&mut self) -> Result<(), Fail> {
        let mode = self.mode(self.top_mode()?);
        let Some(keywords) = mode.keywords.clone() else {
            self.emitter.add_text(&self.mode_buffer);
            return Ok(());
        };
        let pattern = self.lang.c.regexes[mode.keyword_pattern.ok_or(Fail::Other)?].get()?;
        let buffer = Text::new(std::mem::take(&mut self.mode_buffer));
        let units = &buffer.units;
        let (mut last, mut buf) = (0, Vec::new());
        let mut found = pattern.exec(&buffer, 0);
        while let Some(f) = found {
            let range = f.groups[0].clone().unwrap_or_default();
            buf.extend_from_slice(&units[last..range.start]);
            let word = &units[range.clone()];
            let text = String::from_utf16_lossy(word);
            let key = if self.lang.c.case_insensitive {
                text.to_lowercase()
            } else {
                text
            };
            match keywords.get(&key) {
                Some((kind, relevance)) => {
                    self.emitter.add_text(&buf);
                    buf.clear();
                    self.relevance += relevance;
                    if kind.starts_with('_') {
                        buf.extend_from_slice(word);
                    } else {
                        let class = self.lang.c.alias(kind).to_string();
                        self.emitter.add_keyword(word, &class);
                    }
                }
                None => buf.extend_from_slice(word),
            }
            last = range.end;
            // JS loops forever on an empty match here; no grammar has a keyword pattern that matches nothing.
            found = if range.is_empty() {
                None
            } else {
                pattern.exec(&buffer, range.end)
            };
        }
        buf.extend_from_slice(&units[last..]);
        self.emitter.add_text(&buf);
        self.mode_buffer = buffer.units;
        Ok(())
    }

    fn process_sub_language(&mut self) -> Result<(), Fail> {
        if self.mode_buffer.is_empty() {
            return Ok(());
        }
        let mode = self.mode(self.top_mode()?);
        let (sub, mode_relevance) = (mode.sub_language.clone(), mode.relevance);
        let result = match sub {
            Some(SubLanguage::Name(name)) => {
                if self.hljs.exact(&name).is_none() {
                    self.emitter.add_text(&self.mode_buffer);
                    return Ok(());
                }
                let continuation = self.continuations.remove(&name).flatten();
                let result =
                    self.hljs
                        .highlight_inner(&name, &self.mode_buffer, true, continuation)?;
                self.continuations.insert(name, result.top.clone());
                result
            }
            Some(SubLanguage::List(list)) if !list.is_empty() => {
                let list: Vec<String> = list.iter().map(|s| s.to_string()).collect();
                self.hljs.highlight_auto(&self.mode_buffer, Some(&list))?.0
            }
            _ => self.hljs.highlight_auto(&self.mode_buffer, None)?.0,
        };
        if mode_relevance > 0.0 {
            self.relevance += result.relevance;
        }
        self.emitter
            .add_sublanguage(&result.emitter, result.language.as_deref());
        Ok(())
    }
}

fn new_state(rules: usize) -> MState {
    MState {
        positions: vec![0; rules],
        built: vec![false; rules + 1],
        regex_index: 0,
    }
}
