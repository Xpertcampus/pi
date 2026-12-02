//! highlight.js 10.7.3's mode compiler (`compileLanguage` in `lib/core.js`), line for line over a heap of JS
//! objects: compilation mutates the grammar's objects and clones some of them, and which object is shared with
//! which decides the result (a keyword table's `$pattern` is deleted by the first mode compiling it, variants are
//! compiled once for their first parent). The result is a [`CLang`]: the heap plus a runtime view of each mode.

use std::cell::OnceCell;
use std::collections::HashMap;
use std::rc::Rc;

use super::grammar::{Callback, Keywords, Obj, Val, grammars};
use super::regex::{JsRegex, count_match_groups, join};

/// A RegExp built by `langRe` (flags `m`, plus `i` for case-insensitive languages).
pub struct RegexDef {
    pub source: Rc<str>,
    pub ci: bool,
    pub re: OnceCell<Result<Rc<JsRegex>, String>>,
}

impl RegexDef {
    pub fn get(&self) -> Result<Rc<JsRegex>, String> {
        self.re
            .get_or_init(|| {
                JsRegex::new(&self.source.encode_utf16().collect::<Vec<_>>(), self.ci).map(Rc::new)
            })
            .clone()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RuleKind {
    /// Begins the mode at this heap index.
    Begin(usize),
    End,
    Illegal,
}

/// A `MultiRegex` over `rules[start..]`: the joined regex and which capture group starts which rule.
pub struct Multi {
    pub re: Option<JsRegex>,
    /// `matchIndexes`: (group index, rule index).
    pub groups: Vec<(usize, usize)>,
}

/// A `ResumableMultiRegex`'s rules; the `MultiRegex`es are built per start index on first use.
pub struct MatcherDef {
    pub rules: Vec<(Rc<str>, RuleKind)>,
    pub count: usize,
    pub ci: bool,
    pub multis: Vec<OnceCell<Result<Rc<Multi>, String>>>,
}

impl MatcherDef {
    /// The regexes of `getMatcher(start)`, built once per language.
    pub fn multi(&self, start: usize) -> Result<Rc<Multi>, String> {
        let Some(cell) = self.multis.get(start) else {
            return Ok(Rc::new(Multi {
                re: None,
                groups: Vec::new(),
            }));
        };
        cell.get_or_init(|| {
            let rules = &self.rules[start..];
            let mut groups = Vec::with_capacity(rules.len());
            let mut match_at = 1;
            for (i, (source, _)) in rules.iter().enumerate() {
                groups.push((match_at, start + i));
                match_at += count_match_groups(source)? + 1;
            }
            let re = if rules.is_empty() {
                None
            } else {
                let sources: Vec<&str> = rules.iter().map(|(s, _)| &**s).collect();
                Some(JsRegex::new(&join(&sources)?, self.ci)?)
            };
            Ok(Rc::new(Multi { re, groups }))
        })
        .clone()
    }
}

/// A compiled mode as the highlighter reads it (a frame's prototype).
#[derive(Default)]
pub struct RMode {
    pub class_name: Option<Rc<str>>,
    pub relevance: f64,
    pub keywords: Option<Rc<Keywords>>,
    pub keyword_pattern: Option<usize>,
    pub matcher: Option<usize>,
    pub end_re: Option<usize>,
    pub skip: bool,
    pub return_begin: bool,
    pub exclude_begin: bool,
    pub return_end: bool,
    pub exclude_end: bool,
    pub ends_parent: bool,
    pub ends_with_parent: bool,
    pub end_same_as_begin: bool,
    /// `subLanguage != null`, and whether it is truthy.
    pub sub_language: Option<SubLanguage>,
    pub sub_language_truthy: bool,
    pub starts: Option<usize>,
    pub before_begin: bool,
    pub on_begin: Option<Callback>,
    pub on_end: Option<Callback>,
}

#[derive(Clone)]
pub enum SubLanguage {
    Name(Rc<str>),
    List(Vec<Rc<str>>),
    /// Any other non-null value: highlighted as a list of no languages.
    Other,
}

/// A compiled language.
pub struct CLang {
    pub case_insensitive: bool,
    pub disable_autodetect: bool,
    pub superset_of: Option<Rc<str>>,
    pub aliases: Vec<String>,
    pub class_name_aliases: HashMap<String, Rc<str>>,
    pub root: usize,
    #[cfg(test)]
    pub objs: Vec<Obj>,
    pub modes: Vec<RMode>,
    pub regexes: Vec<RegexDef>,
    pub matchers: Vec<MatcherDef>,
}

impl CLang {
    /// `language.classNameAliases[kind] || kind`.
    pub fn alias<'a>(&'a self, kind: &'a str) -> &'a str {
        match self.class_name_aliases.get(kind) {
            Some(a) if !a.is_empty() => a,
            _ => kind,
        }
    }
}

thread_local! {
    static CACHE: std::cell::RefCell<HashMap<String, Rc<CLang>>> = std::cell::RefCell::new(HashMap::new());
}

/// The compiled language `name` (compilation gives the same result for every registration of a grammar).
pub fn compiled(name: &str) -> Result<Rc<CLang>, String> {
    if let Some(lang) = CACHE.with(|c| c.borrow().get(name).cloned()) {
        return Ok(lang);
    }
    let lang = Rc::new(Compiler::new(name)?.compile_language()?);
    CACHE.with(|c| c.borrow_mut().insert(name.to_string(), lang.clone()));
    Ok(lang)
}

/// `source(re)`: `null` for falsy values.
fn source(v: &Val) -> Option<Rc<str>> {
    match v {
        _ if !v.truthy() => None,
        Val::Str(s) | Val::Re(s) => Some(s.clone()),
        // a non-RegExp object's `.source`
        _ => None,
    }
}

const COMMON_KEYWORDS: [&str; 11] = [
    "of", "and", "for", "in", "not", "or", "if", "then", "parent", "list", "value",
];

struct Compiler {
    ci: bool,
    extensions: Vec<Callback>,
    objs: Vec<Obj>,
    regexes: Vec<RegexDef>,
    matchers: Vec<MatcherDef>,
}

impl Compiler {
    fn new(name: &str) -> Result<Self, String> {
        let objs = grammars().objects(name)?;
        let root = &objs[0];
        let ci = root.truthy("case_insensitive");
        let extensions = match root.get("compilerExtensions") {
            Some(Val::Arr(a)) => a
                .iter()
                .filter_map(|v| if let Val::Fn(f) = v { Some(*f) } else { None })
                .collect(),
            _ => Vec::new(),
        };
        Ok(Compiler {
            ci,
            extensions,
            objs,
            regexes: Vec::new(),
            matchers: Vec::new(),
        })
    }

    fn get(&self, id: usize, key: &str) -> Val {
        self.objs[id].val(key)
    }

    fn truthy(&self, id: usize, key: &str) -> bool {
        self.objs[id].truthy(key)
    }

    fn set(&mut self, id: usize, key: &str, v: Val) {
        self.objs[id].set(key, v);
    }

    fn alloc(&mut self, obj: Obj) -> usize {
        self.objs.push(obj);
        self.objs.len() - 1
    }

    /// `inherit(original, ...objects)`: a new object with their properties, later ones winning.
    fn inherit(
        &mut self,
        original: usize,
        objects: &[Vec<(&str, Val)>],
        more: Option<usize>,
    ) -> usize {
        let mut out = Obj::default();
        for (k, v) in &self.objs[original].props {
            out.set(k, v.clone());
        }
        for obj in objects {
            for (k, v) in obj {
                out.set(k, v.clone());
            }
        }
        if let Some(m) = more {
            for (k, v) in self.objs[m].props.clone() {
                out.set(&k, v);
            }
        }
        self.alloc(out)
    }

    /// `langRe(value)`.
    fn lang_re(&mut self, value: &Val) -> Result<usize, String> {
        let source = source(value).ok_or("TypeError: Cannot read properties of null")?;
        self.regexes.push(RegexDef {
            source,
            ci: self.ci,
            re: OnceCell::new(),
        });
        Ok(self.regexes.len() - 1)
    }

    fn compile_language(mut self) -> Result<CLang, String> {
        let root = 0;
        if let Val::Arr(c) = self.get(root, "contains")
            && c.iter().any(|v| v.as_str() == Some("self"))
        {
            return Err("Error: ERR: contains `self` is not supported at the top-level of a language.  See documentation.".into());
        }
        let mut class_name_aliases = HashMap::new();
        if let Val::Ref(a) = self.get(root, "classNameAliases") {
            for (k, v) in &self.objs[a].props {
                if let Val::Str(s) = v {
                    class_name_aliases.insert(k.to_string(), s.clone());
                }
            }
        }
        self.compile_mode(root, None)?;
        let modes = (0..self.objs.len())
            .map(|id| self.runtime_mode(id))
            .collect();
        let r = &self.objs[root];
        let aliases = match r.val("aliases") {
            Val::Str(s) => vec![s.to_string()],
            Val::Arr(a) => a
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect(),
            _ => Vec::new(),
        };
        Ok(CLang {
            case_insensitive: self.ci,
            disable_autodetect: r.truthy("disableAutodetect"),
            superset_of: r.val("supersetOf").as_str().map(Rc::from),
            aliases,
            class_name_aliases,
            root,
            modes,
            #[cfg(test)]
            objs: self.objs,
            regexes: self.regexes,
            matchers: self.matchers,
        })
    }

    fn compile_mode(&mut self, mode: usize, parent: Option<usize>) -> Result<(), String> {
        if self.truthy(mode, "isCompiled") {
            return Ok(());
        }
        // compileMatch
        if self.truthy(mode, "match") {
            if self.truthy(mode, "begin") || self.truthy(mode, "end") {
                return Err("Error: begin & end are not supported with match".into());
            }
            let m = self.get(mode, "match");
            self.set(mode, "begin", m);
            self.objs[mode].delete("match");
        }
        for ext in self.extensions.clone() {
            if ext == Callback::RBeforeMatch {
                self.r_before_match(mode)?;
            }
        }
        self.set(mode, "__beforeBegin", Val::Null);
        // beginKeywords
        if parent.is_some() && self.truthy(mode, "beginKeywords") {
            let words = match self.get(mode, "beginKeywords") {
                Val::Str(s) => s.split(' ').collect::<Vec<_>>().join("|"),
                _ => return Err("TypeError: mode.beginKeywords.split is not a function".into()),
            };
            self.set(
                mode,
                "begin",
                Val::str(&format!("\\b({words})(?!\\.)(?=\\b|\\s)")),
            );
            self.set(
                mode,
                "__beforeBegin",
                Val::Fn(Callback::SkipIfHasPrecedingDot),
            );
            if !self.truthy(mode, "keywords") {
                let bk = self.get(mode, "beginKeywords");
                self.set(mode, "keywords", bk);
            }
            self.objs[mode].delete("beginKeywords");
            if matches!(self.get(mode, "relevance"), Val::Undef) {
                self.set(mode, "relevance", Val::Num(0.0));
            }
        }
        // compileIllegal
        if let Val::Arr(a) = self.get(mode, "illegal") {
            let parts: Vec<String> = a
                .iter()
                .map(|v| source(v).map(|s| s.to_string()).unwrap_or_default())
                .collect();
            self.set(mode, "illegal", Val::str(&format!("({})", parts.join("|"))));
        }
        // compileRelevance
        if matches!(self.get(mode, "relevance"), Val::Undef) {
            self.set(mode, "relevance", Val::Num(1.0));
        }
        self.set(mode, "isCompiled", Val::Bool(true));

        let mut keyword_pattern = Val::Undef;
        let keywords = self.get(mode, "keywords");
        if keywords.is_object() {
            match keywords {
                Val::Null => {
                    return Err(
                        "TypeError: Cannot read properties of null (reading '$pattern')".into(),
                    );
                }
                Val::Ref(k) => {
                    keyword_pattern = self.get(k, "$pattern");
                    self.objs[k].delete("$pattern");
                }
                _ => {}
            }
        }
        if keywords.truthy() {
            let compiled = self.compile_keywords(&keywords, "keyword")?;
            self.set(mode, "keywords", Val::Keywords(Rc::new(compiled)));
        }
        if self.truthy(mode, "lexemes") && keyword_pattern.truthy() {
            return Err("Error: ERR: Prefer `keywords.$pattern` to `mode.lexemes`, BOTH are not allowed. (see mode reference) ".into());
        }
        if !keyword_pattern.truthy() {
            keyword_pattern = self.get(mode, "lexemes");
        }
        if !keyword_pattern.truthy() {
            keyword_pattern = Val::Re(Rc::from("\\w+"));
        }
        let kp = self.lang_re(&keyword_pattern)?;
        self.set(mode, "keywordPatternRe", Val::Regex(kp));

        if let Some(parent) = parent {
            if !self.truthy(mode, "begin") {
                self.set(mode, "begin", Val::Re(Rc::from("\\B|\\b")));
            }
            let begin = self.get(mode, "begin");
            let begin_re = self.lang_re(&begin)?;
            self.set(mode, "beginRe", Val::Regex(begin_re));
            if self.truthy(mode, "endSameAsBegin") {
                self.set(mode, "end", begin);
            }
            if !self.truthy(mode, "end") && !self.truthy(mode, "endsWithParent") {
                self.set(mode, "end", Val::Re(Rc::from("\\B|\\b")));
            }
            let end = self.get(mode, "end");
            if end.truthy() {
                let end_re = self.lang_re(&end)?;
                self.set(mode, "endRe", Val::Regex(end_re));
            }
            let mut terminator = source(&end).map(|s| s.to_string()).unwrap_or_default();
            if self.truthy(mode, "endsWithParent") && self.truthy(parent, "terminatorEnd") {
                let p = source(&self.get(parent, "terminatorEnd")).unwrap_or_else(|| Rc::from(""));
                terminator = format!("{terminator}{}{p}", if end.truthy() { "|" } else { "" });
            }
            self.set(mode, "terminatorEnd", Val::str(&terminator));
        }
        if self.truthy(mode, "illegal") {
            let illegal = self.get(mode, "illegal");
            let re = self.lang_re(&illegal)?;
            self.set(mode, "illegalRe", Val::Regex(re));
        }
        if !self.truthy(mode, "contains") {
            self.set(mode, "contains", Val::Arr(Rc::new(Vec::new())));
        }
        let contains = match self.get(mode, "contains") {
            Val::Arr(a) => a,
            _ => return Err("TypeError: mode.contains.map is not a function".into()),
        };
        let mut expanded = Vec::new();
        for c in contains.iter() {
            let c = match c {
                Val::Str(s) if &**s == "self" => mode,
                Val::Ref(r) => *r,
                _ => return Err("TypeError: Cannot read properties of a non-mode".into()),
            };
            expanded.extend(self.expand_or_clone_mode(c));
        }
        self.set(
            mode,
            "contains",
            Val::Arr(Rc::new(expanded.iter().map(|&c| Val::Ref(c)).collect())),
        );
        for &c in &expanded {
            self.compile_mode(c, Some(mode))?;
        }
        if let Val::Ref(starts) = self.get(mode, "starts") {
            self.compile_mode(starts, parent)?;
        }
        let matcher = self.build_mode_regex(mode, &expanded)?;
        self.set(mode, "matcher", Val::Matcher(matcher));
        Ok(())
    }

    /// `compileKeywords(rawKeywords, caseInsensitive, className)`.
    fn compile_keywords(&self, raw: &Val, class_name: &str) -> Result<Keywords, String> {
        let mut out = Keywords::new();
        let list = |words: Vec<String>, class_name: &str, out: &mut Keywords| {
            for word in words {
                let word = if self.ci { word.to_lowercase() } else { word };
                let mut pair = word.split('|');
                let key = pair.next().unwrap_or_default();
                let score = score_for_keyword(key, pair.next());
                // a plain object: `__proto__` sets the prototype instead of a key
                if key != "__proto__" {
                    out.insert(key.to_string(), (class_name.to_string(), score));
                }
            }
        };
        match raw {
            Val::Str(s) => list(
                s.split(' ').map(str::to_string).collect(),
                class_name,
                &mut out,
            ),
            Val::Arr(a) => list(a.iter().map(js_string).collect(), class_name, &mut out),
            Val::Ref(r) => {
                for (k, v) in &self.objs[*r].props {
                    out.extend(self.compile_keywords(v, k)?);
                }
            }
            _ => {}
        }
        Ok(out)
    }

    /// `expandOrCloneMode(mode)`.
    fn expand_or_clone_mode(&mut self, mode: usize) -> Vec<usize> {
        if self.truthy(mode, "variants") && !self.truthy(mode, "cachedVariants") {
            let variants = match self.get(mode, "variants") {
                Val::Arr(a) => a
                    .iter()
                    .filter_map(|v| if let Val::Ref(r) = v { Some(*r) } else { None })
                    .collect(),
                _ => Vec::new(),
            };
            let cached: Vec<Val> = variants
                .into_iter()
                .map(|v| Val::Ref(self.inherit(mode, &[vec![("variants", Val::Null)]], Some(v))))
                .collect();
            self.set(mode, "cachedVariants", Val::Arr(Rc::new(cached)));
        }
        if let Val::Arr(cached) = self.get(mode, "cachedVariants") {
            return cached
                .iter()
                .filter_map(|v| if let Val::Ref(r) = v { Some(*r) } else { None })
                .collect();
        }
        if self.dependency_on_parent(Some(mode)) {
            let starts = match self.get(mode, "starts") {
                Val::Ref(s) => Val::Ref(self.inherit(s, &[], None)),
                _ => Val::Null,
            };
            return vec![self.inherit(mode, &[vec![("starts", starts)]], None)];
        }
        if self.objs[mode].frozen {
            return vec![self.inherit(mode, &[], None)];
        }
        vec![mode]
    }

    fn dependency_on_parent(&self, mode: Option<usize>) -> bool {
        let Some(mode) = mode else { return false };
        self.truthy(mode, "endsWithParent")
            || self.dependency_on_parent(match self.get(mode, "starts") {
                Val::Ref(s) => Some(s),
                _ => None,
            })
    }

    /// `buildModeRegex(mode)`.
    fn build_mode_regex(&mut self, mode: usize, contains: &[usize]) -> Result<usize, String> {
        let mut rules = Vec::new();
        for &term in contains {
            let begin = source(&self.get(term, "begin"))
                .ok_or("TypeError: Cannot read properties of null (reading 'length')")?;
            rules.push((begin, RuleKind::Begin(term)));
        }
        let count = rules.len();
        if let Some(end) = source(&self.get(mode, "terminatorEnd")) {
            rules.push((end, RuleKind::End));
        }
        if self.truthy(mode, "illegal") {
            let illegal = source(&self.get(mode, "illegal"))
                .ok_or("TypeError: Cannot read properties of null (reading 'length')")?;
            rules.push((illegal, RuleKind::Illegal));
        }
        let multis = (0..=rules.len()).map(|_| OnceCell::new()).collect();
        self.matchers.push(MatcherDef {
            rules,
            count,
            ci: self.ci,
            multis,
        });
        Ok(self.matchers.len() - 1)
    }

    /// highlight.js's R grammar compiler extension: `beforeMatch` qualifies a mode's begin.
    fn r_before_match(&mut self, mode: usize) -> Result<(), String> {
        if !self.truthy(mode, "beforeMatch") {
            return Ok(());
        }
        if self.truthy(mode, "starts") {
            return Err("Error: beforeMatch cannot be used with starts".into());
        }
        let original = self.alloc(Obj {
            frozen: false,
            props: self.objs[mode].props.clone(),
        });
        if !self.objs[mode].frozen {
            self.objs[mode].props.clear();
        }
        let before = source(&self.get(original, "beforeMatch")).unwrap_or_else(|| Rc::from(""));
        let begin = source(&self.get(original, "begin")).unwrap_or_else(|| Rc::from(""));
        self.set(mode, "begin", Val::str(&format!("{before}(?={begin})")));
        self.set(original, "endsParent", Val::Bool(true));
        let starts = self.alloc(Obj {
            frozen: false,
            props: vec![
                (Rc::from("relevance"), Val::Num(0.0)),
                (
                    Rc::from("contains"),
                    Val::Arr(Rc::new(vec![Val::Ref(original)])),
                ),
            ],
        });
        self.set(mode, "starts", Val::Ref(starts));
        self.set(mode, "relevance", Val::Num(0.0));
        self.objs[original].delete("beforeMatch");
        Ok(())
    }

    fn runtime_mode(&self, id: usize) -> RMode {
        let o = &self.objs[id];
        let regex = |k: &str| {
            if let Some(Val::Regex(r)) = o.get(k) {
                Some(*r)
            } else {
                None
            }
        };
        let callback = |k: &str| {
            if let Some(Val::Fn(f)) = o.get(k) {
                Some(*f)
            } else {
                None
            }
        };
        let sub_language = match o.val("subLanguage") {
            Val::Undef | Val::Null => None,
            Val::Str(s) => Some(SubLanguage::Name(s)),
            Val::Arr(a) => Some(SubLanguage::List(
                a.iter().map(|v| Rc::from(js_string(v).as_str())).collect(),
            )),
            _ => Some(SubLanguage::Other),
        };
        RMode {
            class_name: match o.val("className") {
                v if !v.truthy() => None,
                v => Some(Rc::from(js_string(&v).as_str())),
            },
            relevance: match o.val("relevance") {
                Val::Num(n) => n,
                Val::Null => 0.0,
                Val::Bool(b) => f64::from(u8::from(b)),
                _ => f64::NAN,
            },
            keywords: match o.get("keywords") {
                Some(Val::Keywords(k)) => Some(k.clone()),
                Some(v) if v.truthy() => Some(Rc::new(Keywords::new())),
                _ => None,
            },
            keyword_pattern: regex("keywordPatternRe"),
            matcher: if let Some(Val::Matcher(m)) = o.get("matcher") {
                Some(*m)
            } else {
                None
            },
            end_re: regex("endRe"),
            skip: o.truthy("skip"),
            return_begin: o.truthy("returnBegin"),
            exclude_begin: o.truthy("excludeBegin"),
            return_end: o.truthy("returnEnd"),
            exclude_end: o.truthy("excludeEnd"),
            ends_parent: o.truthy("endsParent"),
            ends_with_parent: o.truthy("endsWithParent"),
            end_same_as_begin: o.truthy("endSameAsBegin"),
            sub_language_truthy: o.truthy("subLanguage"),
            sub_language,
            starts: match o.get("starts") {
                Some(Val::Ref(s)) => Some(*s),
                _ => None,
            },
            before_begin: matches!(o.get("__beforeBegin"), Some(Val::Fn(_))),
            on_begin: callback("on:begin"),
            on_end: callback("on:end"),
        }
    }
}

/// `scoreForKeyword(keyword, providedScore)`.
fn score_for_keyword(keyword: &str, provided: Option<&str>) -> f64 {
    if let Some(p) = provided.filter(|p| !p.is_empty()) {
        return js_number(p);
    }
    if COMMON_KEYWORDS.contains(&keyword.to_lowercase().as_str()) {
        0.0
    } else {
        1.0
    }
}

/// `Number(text)` for the decimal strings keyword scores use.
fn js_number(text: &str) -> f64 {
    let t = text.trim();
    if t.is_empty() {
        return 0.0;
    }
    // shortcut: decimal numbers only (all highlight.js scores are); hex, Infinity and the like give NaN.
    if !t.chars().all(|c| c.is_ascii_digit() || ".eE+-".contains(c)) {
        return f64::NAN;
    }
    t.parse::<f64>().unwrap_or(f64::NAN)
}

/// `String(v)` for the values grammars put in keyword lists and names.
fn js_string(v: &Val) -> String {
    match v {
        Val::Str(s) | Val::Re(s) => s.to_string(),
        Val::Num(n) => tui_rs::js::number_to_string(*n),
        Val::Bool(b) => b.to_string(),
        Val::Null => "null".into(),
        Val::Undef => "undefined".into(),
        _ => "[object Object]".into(),
    }
}

/// The compiled mode tree in `convert.ts`'s `compiledDump` format, for the check against highlight.js.
#[cfg(test)]
pub fn dump(lang: &CLang) -> String {
    let mut ids: HashMap<usize, usize> = HashMap::new();
    let mut lines: Vec<String> = Vec::new();
    fn visit(
        lang: &CLang,
        m: usize,
        ids: &mut HashMap<usize, usize>,
        lines: &mut Vec<String>,
    ) -> usize {
        if let Some(&id) = ids.get(&m) {
            return id;
        }
        let id = ids.len();
        ids.insert(m, id);
        lines.push(String::new());
        let o = &lang.objs[m];
        let contains: Vec<String> = match o.get("contains") {
            Some(Val::Arr(a)) => a
                .iter()
                .filter_map(|v| {
                    if let Val::Ref(r) = v {
                        Some(visit(lang, *r, ids, lines).to_string())
                    } else {
                        None
                    }
                })
                .collect(),
            _ => Vec::new(),
        };
        let starts = match o.get("starts") {
            Some(Val::Ref(s)) => visit(lang, *s, ids, lines) as i64,
            _ => -1,
        };
        let src = |k: &str| match o.get(k) {
            Some(Val::Regex(r)) => v8_source(&lang.regexes[*r].source),
            _ => String::new(),
        };
        let mut keywords: Vec<(Vec<u16>, String)> = match o.get("keywords") {
            Some(Val::Keywords(k)) => k
                .iter()
                .map(|(w, (c, s))| {
                    (
                        w.encode_utf16().collect(),
                        format!("{w}:{c}:{}", tui_rs::js::number_to_string(*s)),
                    )
                })
                .collect(),
            _ => Vec::new(),
        };
        keywords.sort();
        let keywords: Vec<String> = keywords.into_iter().map(|(_, line)| line).collect();
        let flags: Vec<&str> = [
            "excludeBegin",
            "returnBegin",
            "excludeEnd",
            "returnEnd",
            "skip",
            "endsParent",
            "endsWithParent",
            "endSameAsBegin",
        ]
        .into_iter()
        .filter(|f| o.truthy(f))
        .collect();
        let sub = match o.val("subLanguage") {
            Val::Str(s) => serde_json::to_string(&*s).unwrap_or_default(),
            Val::Arr(a) => serde_json::to_string(&a.iter().map(js_string).collect::<Vec<_>>())
                .unwrap_or_default(),
            _ => "null".into(),
        };
        let mode = &lang.modes[m];
        let (rules, joined) = match mode.matcher {
            Some(mi) => {
                let def = &lang.matchers[mi];
                let rules: Vec<String> = def
                    .rules
                    .iter()
                    .map(|(_, k)| match k {
                        RuleKind::Begin(r) => {
                            format!("begin{}", ids.get(r).copied().unwrap_or(usize::MAX))
                        }
                        RuleKind::End => "end".into(),
                        RuleKind::Illegal => "illegal".into(),
                    })
                    .collect();
                let sources: Vec<&str> = def.rules.iter().map(|(s, _)| &**s).collect();
                // an empty matcher's regex is `langRe(null)`, never run
                let joined = if sources.is_empty() {
                    "null".into()
                } else {
                    v8_source(&String::from_utf16_lossy(
                        &join(&sources).unwrap_or_default(),
                    ))
                };
                (rules.join(","), joined)
            }
            None => (String::new(), String::new()),
        };
        lines[id] = [
            id.to_string(),
            match o.val("className") {
                Val::Null | Val::Undef => String::new(),
                v => js_string(&v),
            },
            o.get("relevance").map(js_string).unwrap_or_default(),
            src("beginRe"),
            src("endRe"),
            o.get("terminatorEnd").map(js_string).unwrap_or_default(),
            src("illegalRe"),
            src("keywordPatternRe"),
            keywords.join(" "),
            flags.join(","),
            sub,
            contains.join(","),
            starts.to_string(),
            if mode.before_begin {
                "dot".into()
            } else {
                String::new()
            },
            mode.on_begin
                .map(|c| c.name().to_string())
                .unwrap_or_default(),
            mode.on_end
                .map(|c| c.name().to_string())
                .unwrap_or_default(),
            rules,
            joined,
        ]
        .join("\t");
        id
    }
    visit(lang, lang.root, &mut ids, &mut lines);
    lines.join("\n")
}

/// `new RegExp(source).source`: V8 escapes `/` outside classes and line terminators; empty is `(?:)`.
#[cfg(test)]
fn v8_source(source: &str) -> String {
    if source.is_empty() {
        return "(?:)".into();
    }
    let (mut out, mut in_class, mut chars) = (String::new(), false, source.chars().peekable());
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                out.push(c);
                match chars.next() {
                    Some('\n') => out.push('n'),
                    Some('\r') => out.push('r'),
                    Some('\u{2028}') => out.push_str("u2028"),
                    Some('\u{2029}') => out.push_str("u2029"),
                    Some(n) => out.push(n),
                    None => {}
                }
            }
            '/' if !in_class => out.push_str("\\/"),
            '[' => {
                in_class = true;
                out.push(c);
            }
            ']' => {
                in_class = false;
                out.push(c);
            }
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            _ => out.push(c),
        }
    }
    out
}
