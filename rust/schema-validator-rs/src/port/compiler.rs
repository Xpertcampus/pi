//! `compiler.ts`, with the closures of `checks.ts` and `annotations.ts`: a schema compiles once into a tree of
//! checks that `run` interprets. The TS specializations that only make a check faster (leaf codes, declared vs open
//! objects, list vs items arrays, strict vs loose groups, tagged and const unions) fold into one form each: the type
//! check always comes first and every group passes other types, which is the same boolean.

use super::formats;
use super::resolver::{DEFAULT_BASE, Resolved, Resolver, document_of, resolve_uri, str_kw};
use super::value::{
    Obj, V, compare, deep_equal, is_multiple, same_value_zero, strict_eq, stringify, to_js_string,
    units,
};
use super::{Fail, Opts};
use std::cell::{OnceCell, RefCell};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};

pub type C = Rc<Check>;
pub type A = Rc<ACheck>;
type Format = fn(&str) -> bool;

const INF: f64 = f64::INFINITY;

/// Keywords that never affect a check.
pub const NEUTRAL_KEYWORDS: [&str; 16] = [
    "$schema",
    "$comment",
    "title",
    "description",
    "default",
    "examples",
    "deprecated",
    "readOnly",
    "writeOnly",
    "$defs",
    "definitions",
    "contentEncoding",
    "contentMediaType",
    "minContains",
    "maxContains",
    "$vocabulary",
];

const ANNOTATING: [&str; 20] = [
    "properties",
    "patternProperties",
    "additionalProperties",
    "prefixItems",
    "items",
    "additionalItems",
    "contains",
    "minContains",
    "maxContains",
    "allOf",
    "anyOf",
    "oneOf",
    "if",
    "then",
    "else",
    "$ref",
    "$dynamicRef",
    "dependentSchemas",
    "unevaluatedProperties",
    "unevaluatedItems",
];

const TYPE_NAMES: [&str; 10] = [
    "string",
    "number",
    "integer",
    "boolean",
    "null",
    "array",
    "object",
    "bytes",
    "bigint",
    "undefined",
];

/// The bit of a `type` name (`TYPE_BITS`).
pub fn type_bit(name: &V) -> Option<u32> {
    let name = name.str()?;
    TYPE_NAMES.iter().position(|t| *t == name).map(|i| 1 << i)
}

/// A `pattern`: an ECMAScript regular expression with the `u` flag, or without it when `u` rejects the source.
pub struct Re {
    re: regress::Regex,
    unicode: bool,
}

impl Re {
    /// `sharedRegex`.
    pub fn new(source: &str) -> Result<Re, Fail> {
        match regress::Regex::with_flags(source, "u") {
            Ok(re) => Ok(Re { re, unicode: true }),
            Err(_) => match regress::Regex::with_flags(source, "") {
                Ok(re) => Ok(Re { re, unicode: false }),
                Err(e) => Err(Fail::Syntax(format!(
                    "Invalid regular expression: /{source}/: {e}"
                ))),
            },
        }
    }

    /// `re.test(s)`; without `u` the pattern reads UTF-16 code units, as JS does.
    pub fn test(&self, s: &str) -> bool {
        if self.unicode || s.is_ascii() {
            return self.re.find(s).is_some();
        }
        let text: Vec<u16> = s.encode_utf16().collect();
        self.re.find_from_ucs2(&text, 0).next().is_some()
    }
}

pub enum Check {
    Always,
    Never,
    Type(u32),
    And(Vec<C>),
    Indirect(OnceCell<Weak<Check>>),
    Scoped(String, C),
    Bytes(f64, f64),
    Str(f64, f64, Option<Rc<Re>>, Option<Format>),
    Num(Box<[V; 4]>, Option<V>),
    Obj(Box<ObjGroup>),
    Arr(Box<ArrGroup>),
    Enum(bool, Vec<V>),
    Const(V),
    Any(Vec<C>),
    One(Vec<C>),
    Not(C),
    If(C, C, C),
    Dynamic(Box<Dyn<C>>),
    Fresh(A),
}

#[derive(Default)]
pub struct ObjGroup {
    props: Vec<(String, C, bool)>,
    extra_required: Vec<String>,
    patterns: Vec<(Rc<Re>, C)>,
    additional: Option<C>,
    open: bool,
    names: Option<C>,
    count: Option<(f64, f64)>,
    dep_required: Vec<(String, Vec<String>)>,
    dep_schemas: Vec<(String, C)>,
}

pub struct ArrGroup {
    prefix: Vec<C>,
    rest: Option<C>,
    min: f64,
    max: f64,
    contains: Option<(C, f64, f64)>,
    unique: bool,
}

/// A bookended `$dynamicRef`: resolved against the dynamic scope at run time.
pub struct Dyn<T> {
    fallback: T,
    name: String,
    found: RefCell<HashMap<String, Option<T>>>,
}

pub enum ACheck {
    True,
    False,
    Indirect(OnceCell<Weak<ACheck>>),
    Ignore(C),
    Scoped(String, A),
    Isolate(A),
    All(C, Vec<A>),
    Object(Vec<(String, C)>, Vec<(Rc<Re>, C)>, Option<C>),
    Array(Vec<C>, Option<C>, Option<C>, f64, f64),
    Any(Vec<A>, bool),
    If(A, Option<A>, Option<A>),
    Dependent(String, A),
    UnevalProps(C),
    UnevalItems(C),
    Dynamic(Box<Dyn<A>>),
}

/// `Annotations`: what a schema evaluated.
#[derive(Default)]
pub struct Ann {
    pub props: Option<HashSet<String>>,
    pub all_props: bool,
    pub items: usize,
    pub all_items: bool,
    pub indexes: Option<HashSet<usize>>,
}

impl Ann {
    fn merge(&mut self, b: Ann) {
        if let Some(props) = b.props {
            self.props.get_or_insert_default().extend(props);
        }
        self.all_props |= b.all_props;
        self.items = self.items.max(b.items);
        self.all_items |= b.all_items;
        if let Some(indexes) = b.indexes {
            self.indexes.get_or_insert_default().extend(indexes);
        }
    }
}

/// A schema object's keywords; `rest` hides the keywords an annotating check handles itself.
#[derive(Clone, Copy)]
struct N<'a> {
    o: &'a Obj,
    rest: bool,
}

impl<'a> N<'a> {
    fn get(&self, k: &str) -> Option<&'a V> {
        if self.rest && ANNOTATING.contains(&k) {
            None
        } else {
            self.o.get(k)
        }
    }
}

fn num(v: Option<&V>) -> Option<f64> {
    v.and_then(V::num)
}

fn bound(v: Option<&V>) -> Option<V> {
    v.filter(|v| v.is_numeric()).cloned()
}

/// `entries`: the members of a schema object, none for anything else.
pub fn entries(v: Option<&V>) -> Vec<(String, V)> {
    v.and_then(V::obj)
        .map(|o| o.iter().map(|(k, x)| (k.clone(), x.clone())).collect())
        .unwrap_or_default()
}

fn and(mut parts: Vec<C>) -> C {
    match parts.len() {
        0 => Rc::new(Check::Always),
        1 => parts.remove(0),
        _ => Rc::new(Check::And(parts)),
    }
}

/// `typeCheck`.
fn type_check(types: &[V]) -> C {
    let mask = match types {
        [one] => type_bit(one).unwrap_or(0),
        _ => types.iter().filter_map(type_bit).fold(0, |m, b| m | b),
    };
    Rc::new(Check::Type(mask))
}

pub fn not_schema(node: &V) -> Fail {
    Fail::Error(format!(
        "A schema must be an object or a boolean, got {}",
        stringify(node)
    ))
}

/// `lengthOk`: UTF-16 units bound code points from both sides; the comparisons are the TS ones, NaN bounds included.
fn length_ok(s: &str, min: f64, max: f64) -> bool {
    let u = units(s) as f64;
    let points = || s.chars().count() as f64;
    if u < min || (u < 2.0 * min && points() < min) {
        return false;
    }
    u <= max || points() <= max
}

/// One compile of a schema (`Compiler`).
pub struct Compiler {
    pub r: RefCell<Resolver>,
    pub draft7: bool,
    pub formats: bool,
    dynamic: bool,
    pub schema: V,
    scope: RefCell<Vec<String>>,
    cache: RefCell<HashMap<usize, C>>,
    acache: RefCell<HashMap<usize, A>>,
    regexes: RefCell<HashMap<String, Rc<Re>>>,
    pending: RefCell<Option<Fail>>,
    keep: RefCell<Vec<V>>,
}

/// `compiler()` (validator.ts): a schema with a bookended `$dynamicRef` compiles again, tracking the dynamic scope.
pub fn compiler(schema: &V, o: &Opts) -> Result<Compiler, Fail> {
    let plain = Compiler::new(schema, o, false);
    match plain.root() {
        Ok(_) => Ok(plain),
        Err(Fail::Restart) => {
            let c = Compiler::new(schema, o, true);
            c.root()?;
            Ok(c)
        }
        Err(e) => Err(e),
    }
}

impl Compiler {
    fn new(schema: &V, o: &Opts, dynamic: bool) -> Self {
        Compiler {
            r: RefCell::new(Resolver::new(
                schema.clone(),
                o.draft7,
                o.schemas.clone(),
                o.reject,
            )),
            draft7: o.draft7,
            formats: o.formats,
            dynamic,
            schema: schema.clone(),
            scope: RefCell::default(),
            cache: RefCell::default(),
            acache: RefCell::default(),
            regexes: RefCell::default(),
            pending: RefCell::default(),
            keep: RefCell::default(),
        }
    }

    pub fn root(&self) -> Result<C, Fail> {
        self.check(&self.schema.clone(), DEFAULT_BASE)
    }

    /// Keeps a schema copy alive while the caches may hold its address.
    pub fn keep(&self, node: V) -> V {
        self.keep.borrow_mut().push(node.clone());
        node
    }

    pub fn regex(&self, source: &str) -> Result<Rc<Re>, Fail> {
        if let Some(re) = self.regexes.borrow().get(source) {
            return Ok(re.clone());
        }
        let re = Rc::new(Re::new(source)?);
        self.regexes
            .borrow_mut()
            .insert(source.to_string(), re.clone());
        Ok(re)
    }

    pub fn base_for(&self, node: &V, base: &str) -> String {
        self.r.borrow_mut().base_for(node, base)
    }

    pub fn resolve(&self, r: &str, base: &str) -> Result<Resolved, Fail> {
        self.r.borrow_mut().resolve(r, base)
    }

    /// Whether `v` passes `node`: the check compiled (or taken from the cache), then run.
    pub fn test(&self, node: &V, base: &str, v: &V) -> Result<bool, Fail> {
        let check = self.check(node, base)?;
        let ok = self.run(&check, v);
        self.pending.take().map_or(Ok(ok), Err)
    }

    /// The annotating check of `node` run on `v` into `a`.
    pub fn annotate(&self, node: &V, base: &str, v: &V, a: &mut Ann) -> Result<bool, Fail> {
        let check = self.annotating(node, base)?;
        let ok = self.arun(&check, v, a);
        self.pending.take().map_or(Ok(ok), Err)
    }

    // A compile error inside a running check (a dynamic target compiled on first use) is raised once it returns.
    fn fail(&self, e: Fail) {
        let mut pending = self.pending.borrow_mut();
        if pending.is_none() {
            *pending = Some(e);
        }
    }

    /// `check`: the check of a schema, cached by schema object; a recursive reference goes through an indirection.
    pub fn check(&self, node: &V, base: &str) -> Result<C, Fail> {
        let o = match node {
            V::Bool(true) => return Ok(Rc::new(Check::Always)),
            V::Bool(false) => return Ok(Rc::new(Check::Never)),
            V::Obj(o) => o,
            _ => return Err(not_schema(node)),
        };
        if let Some(c) = self.cache.borrow().get(&node.id()) {
            return Ok(c.clone());
        }
        if let Some(c) = bare_type(o) {
            return Ok(c);
        }
        let slot = Rc::new(Check::Indirect(OnceCell::new()));
        self.cache.borrow_mut().insert(node.id(), slot.clone());
        let b = self.base_for(node, base);
        let check = self.build(node, o, &b)?;
        if let Check::Indirect(cell) = &*slot {
            let _ = cell.set(Rc::downgrade(&check));
        }
        self.cache.borrow_mut().insert(node.id(), check.clone());
        Ok(check)
    }

    fn build(&self, node: &V, o: &Obj, base: &str) -> Result<C, Fail> {
        if let (true, Some(r)) = (self.draft7, str_kw(node, "$ref")) {
            return self.reference(r, base);
        }
        if !self.draft7
            && (o.contains_key("unevaluatedProperties") || o.contains_key("unevaluatedItems"))
        {
            return Ok(Rc::new(Check::Fresh(self.annotating(node, base)?)));
        }
        let check = self.plain(N { o, rest: false }, base)?;
        Ok(
            if self.dynamic && self.r.borrow_mut().is_resource(node, base) {
                Rc::new(Check::Scoped(base.into(), check))
            } else {
                check
            },
        )
    }

    fn plain(&self, n: N, base: &str) -> Result<C, Fail> {
        let mut parts = Vec::new();
        let types = n.get("type").map(|t| match t {
            V::Arr(a) => a.to_vec(),
            t => vec![t.clone()],
        });
        if let Some(types) = &types {
            parts.push(type_check(types));
        }
        let single = types
            .as_deref()
            .and_then(|t| if let [one] = t { one.str() } else { None });
        if single == Some("bytes") {
            let (min, max) = (
                num(n.get("minLength")).unwrap_or(0.0),
                num(n.get("maxLength")).unwrap_or(INF),
            );
            parts.push(Rc::new(Check::Bytes(min, max)));
        } else {
            parts.extend(self.string_group(n)?);
            parts.extend(number_group(n));
            parts.extend(self.object_group(n, base)?);
            parts.extend(self.array_group(n, base)?);
        }
        self.in_place(n, base, &mut parts)?;
        Ok(and(parts))
    }

    fn in_place(&self, n: N, base: &str, parts: &mut Vec<C>) -> Result<(), Fail> {
        if let Some(V::Arr(values)) = n.get("enum") {
            parts.push(Rc::new(Check::Enum(small_enum(values), values.to_vec())));
        }
        if let Some(c) = n.get("const") {
            parts.push(Rc::new(Check::Const(c.clone())));
        }
        if let Some(V::Arr(all)) = n.get("allOf") {
            let checks = all
                .iter()
                .map(|s| self.check(s, base))
                .collect::<Result<_, _>>()?;
            parts.push(and(checks));
        }
        for (k, one) in [("anyOf", false), ("oneOf", true)] {
            if let Some(V::Arr(branches)) = n.get(k) {
                parts.push(self.union(branches, base, one)?);
            }
        }
        if let Some(s) = n.get("not") {
            parts.push(Rc::new(Check::Not(self.check(s, base)?)));
        }
        if let (Some(cond), true) = (
            n.get("if"),
            n.get("then").is_some() || n.get("else").is_some(),
        ) {
            let then = n
                .get("then")
                .map_or(Ok(Rc::new(Check::Always)), |s| self.check(s, base))?;
            let otherwise = n
                .get("else")
                .map_or(Ok(Rc::new(Check::Always)), |s| self.check(s, base))?;
            parts.push(Rc::new(Check::If(self.check(cond, base)?, then, otherwise)));
        }
        if let Some(V::Str(r)) = n.get("$ref") {
            parts.push(self.reference(r, base)?);
        }
        if let (false, Some(V::Str(r))) = (self.draft7, n.get("$dynamicRef")) {
            parts.push(self.dynamic_ref(r, base)?);
        }
        Ok(())
    }

    fn union(&self, branches: &[V], base: &str, exactly_one: bool) -> Result<C, Fail> {
        // `tagged` resolves the `$ref` branches before compiling any: the same reference fails first.
        if branches.len() >= 2 {
            for branch in branches {
                let Some(o) = branch.obj() else { break };
                let node = match (o.len(), str_kw(branch, "$ref")) {
                    (1, Some(r)) => self.resolve(r, &self.base_for(branch, base))?.node,
                    _ => branch.clone(),
                };
                if node.obj().is_none() {
                    break;
                }
            }
        }
        let checks = branches
            .iter()
            .map(|s| self.check(s, base))
            .collect::<Result<_, _>>()?;
        Ok(Rc::new(if exactly_one {
            Check::One(checks)
        } else {
            Check::Any(checks)
        }))
    }

    fn reference(&self, r: &str, base: &str) -> Result<C, Fail> {
        let target = self.resolve(r, base)?;
        let check = self.check(&target.node, &target.base)?;
        Ok(if self.dynamic && target.base != base {
            Rc::new(Check::Scoped(target.base, check))
        } else {
            check
        })
    }

    fn dynamic_ref(&self, r: &str, base: &str) -> Result<C, Fail> {
        let Some((initial, name)) = self.bookended(r, base)? else {
            return self.reference(r, base);
        };
        let fallback = self.check(&initial.node, &initial.base)?;
        Ok(Rc::new(Check::Dynamic(Box::new(Dyn {
            fallback,
            name,
            found: RefCell::default(),
        }))))
    }

    /// `bookended`: the initial target and anchor name of a `$dynamicRef` that resolves dynamically.
    fn bookended(&self, r: &str, base: &str) -> Result<Option<(Resolved, String)>, Fail> {
        let initial = self.resolve(r, base)?;
        let uri = resolve_uri(r, base);
        let name = uri
            .get(document_of(&uri).len() + 1..)
            .unwrap_or("")
            .to_string();
        let anchored = str_kw(&initial.node, "$dynamicAnchor") == Some(name.as_str());
        if name.is_empty() || name.starts_with('/') || !anchored {
            return Ok(None);
        }
        if !self.dynamic {
            return Err(Fail::Restart);
        }
        Ok(Some((initial, name)))
    }

    /// `dynamicLookup`: the check a dynamic anchor names at `uri`, compiled on first use.
    fn lookup<T: Clone>(
        &self,
        d: &Dyn<T>,
        uri: &str,
        compile: impl Fn(&V, &str) -> Result<T, Fail>,
    ) -> Option<T> {
        let key = format!("{uri}#{}", d.name);
        if let Some(found) = d.found.borrow().get(&key) {
            return found.clone();
        }
        let target = self.r.borrow().dynamic_anchors.get(&key).cloned();
        let check = match target {
            None => None,
            Some(t) => {
                let b = self
                    .r
                    .borrow()
                    .base_of
                    .get(&t.id())
                    .cloned()
                    .unwrap_or_else(|| uri.to_string());
                match compile(&t, &b) {
                    Ok(c) => Some(c),
                    Err(e) => {
                        self.fail(e);
                        return None;
                    }
                }
            }
        };
        d.found.borrow_mut().insert(key, check.clone());
        check
    }

    fn string_group(&self, n: N) -> Result<Option<C>, Fail> {
        let min = num(n.get("minLength")).unwrap_or(0.0);
        let max = num(n.get("maxLength")).unwrap_or(INF);
        let re = match n.get("pattern") {
            Some(V::Str(p)) => Some(self.regex(p)?),
            _ => None,
        };
        let format = match (self.formats, n.get("format")) {
            (true, Some(V::Str(f))) => formats::get(f),
            _ => None,
        };
        if min == 0.0 && max == INF && re.is_none() && format.is_none() {
            return Ok(None);
        }
        Ok(Some(Rc::new(Check::Str(min, max, re, format))))
    }

    fn object_group(&self, n: N, base: &str) -> Result<Option<C>, Fail> {
        let mut g = self.object_core(n, base)?.unwrap_or_default();
        if let Some(s) = n.get("propertyNames") {
            g.names = Some(self.check(s, base)?);
        }
        let (min, max) = (num(n.get("minProperties")), num(n.get("maxProperties")));
        if min.is_some() || max.is_some() {
            g.count = Some((min.unwrap_or(0.0), max.unwrap_or(INF)));
        }
        let dep_list = |list: &[V]| list.iter().map(|r| to_js_string(r, false)).collect();
        if !self.draft7 {
            for (k, list) in entries(n.get("dependentRequired")) {
                if let V::Arr(list) = list {
                    g.dep_required.push((k, dep_list(&list)));
                }
            }
            for (k, s) in entries(n.get("dependentSchemas")) {
                g.dep_schemas.push((k, self.check(&s, base)?));
            }
        }
        for (k, d) in entries(n.get("dependencies")) {
            match d {
                V::Arr(list) => g.dep_required.push((k, dep_list(&list))),
                d => g.dep_schemas.push((k, self.check(&d, base)?)),
            }
        }
        let empty = g.props.is_empty() && g.extra_required.is_empty() && !g.open;
        let none = g.names.is_none()
            && g.count.is_none()
            && g.dep_required.is_empty()
            && g.dep_schemas.is_empty();
        Ok(if empty && none {
            None
        } else {
            Some(Rc::new(Check::Obj(Box::new(g))))
        })
    }

    fn object_core(&self, n: N, base: &str) -> Result<Option<ObjGroup>, Fail> {
        let empty = Obj::new();
        let properties = n
            .get("properties")
            .and_then(V::obj)
            .map_or(&empty, |o| &**o);
        let required: Vec<&str> = match n.get("required") {
            Some(V::Arr(r)) => r.iter().filter_map(V::str).collect(),
            _ => Vec::new(),
        };
        let patterns = entries(n.get("patternProperties"));
        let additional = n
            .get("additionalProperties")
            .filter(|a| !matches!(a, V::Bool(true)));
        if properties.is_empty()
            && required.is_empty()
            && patterns.is_empty()
            && additional.is_none()
        {
            return Ok(None);
        }
        let mut g = ObjGroup::default();
        for (k, s) in properties.iter() {
            g.props.push((
                k.clone(),
                self.check(s, base)?,
                required.contains(&k.as_str()),
            ));
        }
        g.extra_required = required
            .iter()
            .filter(|k| !properties.contains_key(**k))
            .map(|k| k.to_string())
            .collect();
        for (p, s) in &patterns {
            g.patterns.push((self.regex(p)?, self.check(s, base)?));
        }
        g.additional = additional.map(|a| self.check(a, base)).transpose()?;
        g.open = !g.patterns.is_empty() || g.additional.is_some();
        Ok(Some(g))
    }

    fn array_group(&self, n: N, base: &str) -> Result<Option<C>, Fail> {
        let (prefix, rest) = match (n.get("items"), n.get("prefixItems")) {
            (Some(V::Arr(items)), _) => (items.to_vec(), n.get("additionalItems")),
            (items, Some(V::Arr(prefix))) if !self.draft7 => (prefix.to_vec(), items),
            (items, _) => (Vec::new(), items),
        };
        let prefix = prefix
            .iter()
            .map(|s| self.check(s, base))
            .collect::<Result<Vec<_>, _>>()?;
        let rest = rest
            .filter(|r| !matches!(r, V::Bool(true)))
            .map(|r| self.check(r, base))
            .transpose()?;
        let (min, max) = (num(n.get("minItems")), num(n.get("maxItems")));
        let contains = match n.get("contains") {
            Some(s) if self.draft7 => Some((self.check(s, base)?, 1.0, INF)),
            Some(s) => Some((
                self.check(s, base)?,
                num(n.get("minContains")).unwrap_or(1.0),
                num(n.get("maxContains")).unwrap_or(INF),
            )),
            None => None,
        };
        let unique = matches!(n.get("uniqueItems"), Some(V::Bool(true)));
        if prefix.is_empty()
            && rest.is_none()
            && min.is_none()
            && max.is_none()
            && contains.is_none()
            && !unique
        {
            return Ok(None);
        }
        let (min, max) = (min.unwrap_or(0.0), max.unwrap_or(INF));
        Ok(Some(Rc::new(Check::Arr(Box::new(ArrGroup {
            prefix,
            rest,
            min,
            max,
            contains,
            unique,
        })))))
    }

    /// `annotating`: the annotating check of a schema evaluated in place (below `unevaluated*`).
    pub fn annotating(&self, node: &V, base: &str) -> Result<A, Fail> {
        let o = match node {
            V::Bool(true) => return Ok(Rc::new(ACheck::True)),
            V::Bool(false) => return Ok(Rc::new(ACheck::False)),
            V::Obj(o) => o,
            _ => return Err(not_schema(node)),
        };
        if let Some(c) = self.acache.borrow().get(&node.id()) {
            return Ok(c.clone());
        }
        let slot = Rc::new(ACheck::Indirect(OnceCell::new()));
        self.acache.borrow_mut().insert(node.id(), slot.clone());
        let b = self.base_for(node, base);
        let check = self.build_annotating(node, o, &b)?;
        if let ACheck::Indirect(cell) = &*slot {
            let _ = cell.set(Rc::downgrade(&check));
        }
        self.acache.borrow_mut().insert(node.id(), check.clone());
        Ok(check)
    }

    fn build_annotating(&self, node: &V, o: &Obj, base: &str) -> Result<A, Fail> {
        let plain = self.plain(N { o, rest: true }, base)?;
        let mut parts = Vec::new();
        if o.keys().any(|k| ANNOTATING.contains(&k.as_str())) {
            self.annotating_parts(o, base, &mut parts)?;
        }
        let all = Rc::new(if parts.is_empty() {
            ACheck::Ignore(plain)
        } else {
            ACheck::All(plain, parts)
        });
        let own = if o.contains_key("unevaluatedProperties") || o.contains_key("unevaluatedItems") {
            Rc::new(ACheck::Isolate(all))
        } else {
            all
        };
        Ok(
            if self.dynamic && self.r.borrow_mut().is_resource(node, base) {
                Rc::new(ACheck::Scoped(base.into(), own))
            } else {
                own
            },
        )
    }

    fn annotating_parts(&self, o: &Obj, base: &str, parts: &mut Vec<A>) -> Result<(), Fail> {
        let checks = |list: &[V]| {
            list.iter()
                .map(|s| self.check(s, base))
                .collect::<Result<Vec<_>, _>>()
        };
        let annotating = |list: &[V]| {
            list.iter()
                .map(|s| self.annotating(s, base))
                .collect::<Result<Vec<_>, _>>()
        };
        if ["properties", "patternProperties", "additionalProperties"]
            .iter()
            .any(|k| o.contains_key(*k))
        {
            let mut props = Vec::new();
            for (k, s) in entries(o.get("properties")) {
                props.push((k, self.check(&s, base)?));
            }
            let mut pats = Vec::new();
            for (p, s) in entries(o.get("patternProperties")) {
                pats.push((self.regex(&p)?, self.check(&s, base)?));
            }
            let extra = o
                .get("additionalProperties")
                .map(|s| self.check(s, base))
                .transpose()?;
            parts.push(Rc::new(ACheck::Object(props, pats, extra)));
        }
        if ["prefixItems", "items", "contains"]
            .iter()
            .any(|k| o.contains_key(*k))
        {
            let items = o.get("items");
            let prefix = match (o.get("prefixItems"), items) {
                (Some(V::Arr(p)), _) | (_, Some(V::Arr(p))) => p.to_vec(),
                _ => Vec::new(),
            };
            let rest = if let Some(V::Arr(_)) = items {
                o.get("additionalItems")
            } else {
                items
            };
            let prefix = checks(&prefix)?;
            let rest = rest.map(|s| self.check(s, base)).transpose()?;
            let contains = o.get("contains").map(|s| self.check(s, base)).transpose()?;
            let (min, max) = (
                num(o.get("minContains")).unwrap_or(1.0),
                num(o.get("maxContains")).unwrap_or(INF),
            );
            parts.push(Rc::new(ACheck::Array(prefix, rest, contains, min, max)));
        }
        if let Some(V::Arr(all)) = o.get("allOf") {
            parts.extend(annotating(all)?);
        }
        for (k, one) in [("anyOf", false), ("oneOf", true)] {
            if let Some(V::Arr(branches)) = o.get(k) {
                parts.push(Rc::new(ACheck::Any(annotating(branches)?, one)));
            }
        }
        if let Some(cond) = o.get("if") {
            let then = o
                .get("then")
                .map(|s| self.annotating(s, base))
                .transpose()?;
            let otherwise = o
                .get("else")
                .map(|s| self.annotating(s, base))
                .transpose()?;
            parts.push(Rc::new(ACheck::If(
                self.annotating(cond, base)?,
                then,
                otherwise,
            )));
        }
        if let Some(V::Str(r)) = o.get("$ref") {
            parts.push(self.annotating_ref(r, base)?);
        }
        if let Some(V::Str(r)) = o.get("$dynamicRef") {
            parts.push(match self.bookended(r, base)? {
                None => self.annotating_ref(r, base)?,
                Some((initial, name)) => {
                    let fallback = self.annotating(&initial.node, &initial.base)?;
                    Rc::new(ACheck::Dynamic(Box::new(Dyn {
                        fallback,
                        name,
                        found: RefCell::default(),
                    })))
                }
            });
        }
        for (k, s) in entries(o.get("dependentSchemas")) {
            parts.push(Rc::new(ACheck::Dependent(k, self.annotating(&s, base)?)));
        }
        if let Some(s) = o.get("unevaluatedProperties") {
            parts.push(Rc::new(ACheck::UnevalProps(self.check(s, base)?)));
        }
        if let Some(s) = o.get("unevaluatedItems") {
            parts.push(Rc::new(ACheck::UnevalItems(self.check(s, base)?)));
        }
        Ok(())
    }

    fn annotating_ref(&self, r: &str, base: &str) -> Result<A, Fail> {
        let target = self.resolve(r, base)?;
        let check = self.annotating(&target.node, &target.base)?;
        Ok(if self.dynamic && target.base != base {
            Rc::new(ACheck::Scoped(target.base, check))
        } else {
            check
        })
    }

    fn scoped<T>(&self, uri: &str, f: impl FnOnce() -> T) -> T {
        self.scope.borrow_mut().push(uri.to_string());
        let out = f();
        self.scope.borrow_mut().pop();
        out
    }

    /// The scope entries in order, each looked up until one names the dynamic anchor.
    fn dynamic_target<T: Clone>(
        &self,
        d: &Dyn<T>,
        compile: impl Fn(&V, &str) -> Result<T, Fail>,
    ) -> T {
        let n = self.scope.borrow().len();
        for i in 0..n {
            let uri = self.scope.borrow()[i].clone();
            if let Some(check) = self.lookup(d, &uri, &compile) {
                return check;
            }
        }
        d.fallback.clone()
    }

    pub fn run(&self, c: &Check, v: &V) -> bool {
        match c {
            Check::Always => true,
            Check::Never => false,
            Check::Type(mask) => v.type_bits() & mask != 0,
            Check::And(parts) => parts.iter().all(|p| self.run(p, v)),
            Check::Indirect(cell) => match cell.get().and_then(Weak::upgrade) {
                Some(c) => self.run(&c, v),
                None => {
                    self.fail(Fail::Error(
                        "TypeError: slot.check is not a function".into(),
                    ));
                    false
                }
            },
            Check::Scoped(uri, c) => self.scoped(uri, || self.run(c, v)),
            Check::Bytes(min, max) => {
                matches!(v, V::Bytes(b) if b.len() as f64 >= *min && b.len() as f64 <= *max)
            }
            Check::Str(min, max, re, format) => match v {
                V::Str(s) => {
                    length_ok(s, *min, *max)
                        && re.as_ref().is_none_or(|re| re.test(s))
                        && format.is_none_or(|f| f(s))
                }
                _ => true,
            },
            Check::Num(b, multiple) => {
                let ge = |x: &V| matches!(compare(v, x), Some(Ordering::Greater | Ordering::Equal));
                let le = |x: &V| matches!(compare(v, x), Some(Ordering::Less | Ordering::Equal));
                !v.is_numeric()
                    || (ge(&b[0])
                        && le(&b[1])
                        && compare(v, &b[2]) == Some(Ordering::Greater)
                        && compare(v, &b[3]) == Some(Ordering::Less)
                        && multiple.as_ref().is_none_or(|d| is_multiple(v, d)))
            }
            Check::Obj(g) => v.obj().is_none_or(|o| self.run_object(g, v, o)),
            Check::Arr(g) => v.arr().is_none_or(|a| self.run_array(g, a)),
            Check::Enum(small, values) => enum_check(*small, values, v),
            Check::Const(x) => deep_equal(v, x),
            Check::Any(checks) => checks.iter().any(|c| self.run(c, v)),
            Check::One(checks) => {
                let mut n = 0;
                for c in checks {
                    if self.run(c, v) {
                        n += 1;
                        if n > 1 {
                            return false;
                        }
                    }
                }
                n == 1
            }
            Check::Not(c) => !self.run(c, v),
            Check::If(cond, then, otherwise) => {
                if self.run(cond, v) {
                    self.run(then, v)
                } else {
                    self.run(otherwise, v)
                }
            }
            Check::Dynamic(d) => {
                let check = self.dynamic_target(d, |node, b| self.check(node, b));
                self.run(&check, v)
            }
            Check::Fresh(a) => self.arun(a, v, &mut Ann::default()),
        }
    }

    fn run_object(&self, g: &ObjGroup, v: &V, o: &Obj) -> bool {
        for (k, c, required) in &g.props {
            match o.get(k) {
                None if *required => return false,
                None => {}
                // An optional property set to undefined counts as absent.
                Some(V::Undef) if !required => {}
                Some(x) if !self.run(c, x) => return false,
                Some(_) => {}
            }
        }
        if g.extra_required.iter().any(|k| !o.contains_key(k)) {
            return false;
        }
        if g.open {
            for (k, x) in o.iter() {
                let mut matched = g.props.iter().any(|(p, ..)| p == k);
                for (re, c) in &g.patterns {
                    if re.test(k) {
                        matched = true;
                        if !self.run(c, x) {
                            return false;
                        }
                    }
                }
                if let (false, Some(a)) = (matched, &g.additional)
                    && !self.run(a, x)
                {
                    return false;
                }
            }
        }
        if let Some(names) = &g.names
            && !o
                .keys()
                .all(|k| self.run(names, &V::Str(k.as_str().into())))
        {
            return false;
        }
        if let Some((min, max)) = g.count {
            let n = o.len() as f64;
            if n < min || n > max {
                return false;
            }
        }
        for (k, list) in &g.dep_required {
            if o.contains_key(k) && list.iter().any(|r| !o.contains_key(r)) {
                return false;
            }
        }
        g.dep_schemas
            .iter()
            .all(|(k, c)| !o.contains_key(k) || self.run(c, v))
    }

    fn run_array(&self, g: &ArrGroup, a: &[V]) -> bool {
        let n = a.len() as f64;
        if n < g.min || n > g.max {
            return false;
        }
        if !a.iter().zip(&g.prefix).all(|(x, c)| self.run(c, x)) {
            return false;
        }
        if let Some(rest) = &g.rest
            && !a.iter().skip(g.prefix.len()).all(|x| self.run(rest, x))
        {
            return false;
        }
        if let Some((c, min, max)) = &g.contains {
            let mut count = 0.0;
            for x in a {
                if self.run(c, x) {
                    count += 1.0;
                    if count > *max {
                        return false;
                    }
                }
            }
            if count < *min {
                return false;
            }
        }
        !g.unique || (1..a.len()).all(|i| (0..i).all(|j| !deep_equal(&a[i], &a[j])))
    }

    /// An annotating check: whether `v` passes, recording what it evaluated into `a`.
    pub fn arun(&self, c: &ACheck, v: &V, a: &mut Ann) -> bool {
        match c {
            ACheck::True => true,
            ACheck::False => false,
            ACheck::Indirect(cell) => match cell.get().and_then(Weak::upgrade) {
                Some(c) => self.arun(&c, v, a),
                None => {
                    self.fail(Fail::Error(
                        "TypeError: slot.check is not a function".into(),
                    ));
                    false
                }
            },
            ACheck::Ignore(c) => self.run(c, v),
            ACheck::Scoped(uri, c) => self.scoped(uri, || self.arun(c, v, a)),
            ACheck::Isolate(c) => {
                let mut b = Ann::default();
                if !self.arun(c, v, &mut b) {
                    return false;
                }
                a.merge(b);
                true
            }
            ACheck::All(plain, parts) => {
                self.run(plain, v) && parts.iter().all(|p| self.arun(p, v, a))
            }
            ACheck::Object(props, pats, additional) => {
                let Some(o) = v.obj() else { return true };
                let mut seen = Vec::new();
                for (k, c) in props {
                    let Some(x) = o.get(k) else { continue };
                    if !self.run(c, x) {
                        return false;
                    }
                    seen.push(k.clone());
                }
                for (k, x) in o.iter() {
                    let mut matched = props.iter().any(|(p, _)| p == k);
                    for (re, c) in pats {
                        if re.test(k) {
                            if !self.run(c, x) {
                                return false;
                            }
                            matched = true;
                            seen.push(k.clone());
                        }
                    }
                    if let (false, Some(extra)) = (matched, additional) {
                        if !self.run(extra, x) {
                            return false;
                        }
                        seen.push(k.clone());
                    }
                }
                a.props.get_or_insert_default().extend(seen);
                true
            }
            ACheck::Array(prefix, rest, contains, min, max) => {
                let Some(list) = v.arr() else { return true };
                let m = list.len().min(prefix.len());
                if !(0..m).all(|i| self.run(&prefix[i], &list[i])) {
                    return false;
                }
                if let Some(rest) = rest {
                    if !list.iter().skip(prefix.len()).all(|x| self.run(rest, x)) {
                        return false;
                    }
                    a.all_items = true;
                }
                a.items = a.items.max(m);
                if let Some(c) = contains {
                    let mut n = 0.0;
                    for (i, x) in list.iter().enumerate() {
                        if self.run(c, x) {
                            n += 1.0;
                            a.indexes.get_or_insert_default().insert(i);
                        }
                    }
                    if n < *min || n > *max {
                        return false;
                    }
                }
                true
            }
            ACheck::Any(branches, exactly_one) => {
                let mut n = 0;
                for branch in branches {
                    let mut b = Ann::default();
                    if self.arun(branch, v, &mut b) {
                        n += 1;
                        a.merge(b);
                    }
                }
                if *exactly_one { n == 1 } else { n > 0 }
            }
            ACheck::If(cond, then, otherwise) => {
                let mut b = Ann::default();
                if self.arun(cond, v, &mut b) {
                    a.merge(b);
                    return then.as_ref().is_none_or(|t| self.arun(t, v, a));
                }
                otherwise.as_ref().is_none_or(|o| self.arun(o, v, a))
            }
            ACheck::Dependent(k, c) => {
                v.obj().is_none_or(|o| !o.contains_key(k)) || self.arun(c, v, a)
            }
            ACheck::UnevalProps(c) => {
                let Some(o) = v.obj() else { return true };
                if a.all_props {
                    return true;
                }
                let evaluated = |k: &String| a.props.as_ref().is_some_and(|p| p.contains(k));
                if !o.iter().all(|(k, x)| evaluated(k) || self.run(c, x)) {
                    return false;
                }
                a.all_props = true;
                true
            }
            ACheck::UnevalItems(c) => {
                let Some(list) = v.arr() else { return true };
                if a.all_items {
                    return true;
                }
                let evaluated = |i: usize| a.indexes.as_ref().is_some_and(|x| x.contains(&i));
                if !(a.items..list.len()).all(|i| evaluated(i) || self.run(c, &list[i])) {
                    return false;
                }
                a.all_items = true;
                true
            }
            ACheck::Dynamic(d) => {
                let check = self.dynamic_target(d, |node, b| self.annotating(node, b));
                self.arun(&check, v, a)
            }
        }
    }
}

/// `enumCheck`: up to 8 primitives by `===`, more by a Set (SameValueZero), objects and arrays by deep equality.
pub fn enum_check(small: bool, values: &[V], v: &V) -> bool {
    if small {
        return values.iter().any(|x| strict_eq(x, v));
    }
    values.iter().any(|x| {
        if x.is_js_object() {
            v.is_js_object() && deep_equal(v, x)
        } else {
            same_value_zero(x, v)
        }
    })
}

/// Whether `enum` values take the small path.
pub fn small_enum(values: &[V]) -> bool {
    values.len() <= 8 && values.iter().all(|x| !x.is_js_object())
}

/// `bareType`: a schema that is only a `type` (with annotations), or has no assertion at all.
fn bare_type(o: &Obj) -> Option<C> {
    let mut ty = None;
    for (k, x) in o.iter() {
        if k == "type" {
            ty = Some(x);
        } else if !NEUTRAL_KEYWORDS.contains(&k.as_str()) {
            return None;
        }
    }
    match ty {
        None => Some(Rc::new(Check::Always)),
        Some(t) => type_bit(t).map(|bit| Rc::new(Check::Type(bit))),
    }
}

fn number_group(n: N) -> Option<C> {
    let b = [
        "minimum",
        "maximum",
        "exclusiveMinimum",
        "exclusiveMaximum",
        "multipleOf",
    ]
    .map(|k| bound(n.get(k)));
    if b.iter().all(Option::is_none) {
        return None;
    }
    let [min, max, xmin, xmax, multiple] = b;
    let (lo, hi) = (V::Num(-INF), V::Num(INF));
    let bounds = [
        min.unwrap_or(lo.clone()),
        max.unwrap_or(hi.clone()),
        xmin.unwrap_or(lo),
        xmax.unwrap_or(hi),
    ];
    Some(Rc::new(Check::Num(Box::new(bounds), multiple)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ok(schema: serde_json::Value, value: serde_json::Value) -> bool {
        let o = Opts::read(None);
        let c = compiler(&V::from_json(&schema), &o).unwrap();
        c.test(&c.schema.clone(), DEFAULT_BASE, &V::from_json(&value))
            .unwrap()
    }

    #[test]
    fn checks() {
        assert!(ok(
            json!({"type": "object", "required": ["a"], "properties": {"a": {"type": "integer"}}}),
            json!({"a": 1})
        ));
        assert!(!ok(json!({"type": "object", "required": ["a"]}), json!({})));
        assert!(ok(json!({"type": "string", "minLength": 2}), json!("😀😀")));
        assert!(!ok(
            json!({"type": "string", "minLength": 3}),
            json!("😀😀")
        ));
        assert!(ok(json!({"pattern": "^\\p{L}+$"}), json!("ünï")));
        assert!(!ok(json!({"multipleOf": 0.0001}), json!(0.00751)));
        assert!(ok(
            json!({"$ref": "#/$defs/a", "$defs": {"a": {"items": {"$ref": "#/$defs/a"}}}}),
            json!([[[]]])
        ));
        assert!(!ok(
            json!({"unevaluatedProperties": false, "properties": {"a": true}}),
            json!({"a": 1, "b": 2})
        ));
        assert!(!ok(
            json!({"type": "array", "uniqueItems": true}),
            json!([{"a": 1}, {"a": 1}])
        ));
        assert!(Re::new("(").is_err() && Re::new("\\c").is_ok());
    }
}
