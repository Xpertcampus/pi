//! `explain.ts`: the errors of a failed value, a walk over the schema that reports each failing keyword at the value
//! it failed on, using the compiler's checks for subschemas.

use super::Fail;
use super::compiler::{Ann, Compiler, entries, enum_check, small_enum, type_bit};
use super::formats;
use super::resolver::{DEFAULT_BASE, str_kw};
use super::value::{
    Obj, V, compare, deep_equal, is_multiple, pointer, same_value_zero, strict_eq, stringify,
    to_js_string, units,
};
use serde_json::{Value, json};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::rc::Rc;

/// One failure: where it is (a JSON Pointer), the failing keyword and a message.
#[derive(Clone)]
pub struct E {
    path: String,
    keyword: String,
    message: String,
}

impl E {
    fn new(path: &str, keyword: &str, message: impl Into<String>) -> E {
        E {
            path: path.into(),
            keyword: keyword.into(),
            message: message.into(),
        }
    }

    pub fn to_json(&self) -> Value {
        json!({ "path": self.path, "keyword": self.keyword, "message": self.message })
    }
}

// The members of Object.prototype: reading one of them from a plain object never gives undefined.
const PROTO: [&str; 12] = [
    "constructor",
    "__proto__", // recorded-literal: an Object.prototype member name, as JS defines it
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
];

/// Explains failures of one compiled schema.
pub struct Explainer<'c> {
    c: &'c Compiler,
    /// The errors of `$ref` targets for object values (by target, then value identity), within one errors() call.
    memo: HashMap<usize, Vec<(usize, String, Vec<E>)>>,
}

const LISTED_VALUES: usize = 20;

/// `listValues`: `values` as JSON, at most LISTED_VALUES of them, then how many more there are.
fn list_values(values: &[V]) -> String {
    if values.len() <= LISTED_VALUES {
        return stringify(&V::Arr(Rc::new(values.to_vec())));
    }
    let listed = stringify(&V::Arr(Rc::new(values[..LISTED_VALUES].to_vec())));
    format!(
        "{}, ... and {} more]",
        &listed[..listed.len() - 1],
        values.len() - LISTED_VALUES
    )
}

fn contains_message(min: f64, max: f64) -> String {
    let n = |x: f64| to_js_string(&V::Num(x), false);
    let items = |x: f64| if x == 1.0 { "item" } else { "items" };
    if max == f64::INFINITY {
        return format!("expected at least {} matching {}", n(min), items(min));
    }
    if min == 0.0 {
        return format!("expected at most {} matching {}", n(max), items(max));
    }
    format!("expected between {} and {} matching items", n(min), n(max))
}

fn type_name(v: &V) -> String {
    match v {
        V::Null => "null",
        V::Arr(_) => "array",
        V::Bytes(_) => "bytes",
        V::Big(_) => "bigint",
        V::Num(n) if n.is_finite() && n.trunc() == *n => "integer",
        V::Num(n) if !n.is_finite() => return to_js_string(v, false),
        V::Num(_) => "number",
        V::Str(_) => "string",
        V::Bool(_) => "boolean",
        V::Undef => "undefined",
        V::Obj(_) => "object",
    }
    .into()
}

impl<'c> Explainer<'c> {
    pub fn new(c: &'c Compiler) -> Self {
        Explainer {
            c,
            memo: HashMap::new(),
        }
    }

    /// The errors of `value`, at least one (`value` failed the check).
    pub fn errors(&mut self, value: &V) -> Result<Vec<E>, Fail> {
        let mut out = Vec::new();
        let walked = self.walk(&self.c.schema.clone(), DEFAULT_BASE, value, "", &mut out);
        self.memo.clear();
        walked?;
        if out.is_empty() {
            out.push(E::new("", "schema", "invalid"));
        }
        Ok(out)
    }

    fn ok(&self, node: &V, base: &str, v: &V) -> Result<bool, Fail> {
        self.c.test(node, base, v)
    }

    fn walk(
        &mut self,
        node: &V,
        base: &str,
        v: &V,
        path: &str,
        out: &mut Vec<E>,
    ) -> Result<(), Fail> {
        let o = match node {
            V::Bool(false) => {
                out.push(E::new(path, "false", "no value is allowed here"));
                return Ok(());
            }
            V::Obj(o) => o,
            _ => return Ok(()),
        };
        let b = self.c.base_for(node, base);
        if self.ok(node, &b, v)? {
            return Ok(());
        }
        let start = out.len();
        if let (true, Some(r)) = (self.c.draft7, str_kw(node, "$ref")) {
            return self.walk_ref(r, &b, v, path, out);
        }
        if let Some(t) = o.get("type") {
            let types = match t {
                V::Arr(a) => a.to_vec(),
                t => vec![t.clone()],
            };
            if !types
                .iter()
                .any(|t| type_bit(t).is_some_and(|bit| v.type_bits() & bit != 0))
            {
                let names: Vec<String> = types.iter().map(|t| to_js_string(t, true)).collect();
                out.push(E::new(
                    path,
                    "type",
                    format!("expected {}, got {}", names.join(" or "), type_name(v)),
                ));
                return Ok(());
            }
        }
        if let Some(V::Arr(values)) = o.get("enum")
            && !enum_check(small_enum(values), values, v)
        {
            out.push(E::new(
                path,
                "enum",
                format!("expected one of {}", list_values(values)),
            ));
        }
        if let Some(c) = o.get("const")
            && !deep_equal(v, c)
        {
            out.push(E::new(path, "const", format!("expected {}", stringify(c))));
        }
        let bytes = str_kw(node, "type") == Some("bytes");
        match v {
            V::Str(s) if !bytes => self.walk_string(o, s, path, out)?,
            V::Bytes(x) if bytes => {
                for (k, word, fails) in [("minLength", "least", true), ("maxLength", "most", false)]
                {
                    if let Some(n) = o.get(k).and_then(V::num) {
                        let len = x.len() as f64;
                        if if fails { len < n } else { len > n } {
                            let n = to_js_string(&V::Num(n), false);
                            out.push(E::new(path, k, format!("expected at {word} {n} bytes")));
                        }
                    }
                }
            }
            V::Num(_) | V::Big(_) => walk_number(o, v, path, out),
            V::Obj(x) => self.walk_object(o, &b, v, x, path, out)?,
            V::Arr(x) => self.walk_array(o, &b, x, path, out)?,
            _ => {}
        }
        if let Some(V::Arr(all)) = o.get("allOf") {
            for s in all.iter() {
                self.walk(s, &b, v, path, out)?;
            }
        }
        for (k, one) in [("anyOf", false), ("oneOf", true)] {
            if let Some(V::Arr(branches)) = o.get(k) {
                self.walk_union(branches, &b, v, path, out, one)?;
            }
        }
        if let Some(s) = o.get("not")
            && self.ok(s, &b, v)?
        {
            out.push(E::new(path, "not", "must not match the schema in not"));
        }
        if let Some(cond) = o.get("if") {
            let branch = if self.ok(cond, &b, v)? {
                o.get("then")
            } else {
                o.get("else")
            };
            if let Some(branch) = branch {
                self.walk(branch, &b, v, path, out)?;
            }
        }
        if let Some(r) = str_kw(node, "$ref") {
            self.walk_ref(r, &b, v, path, out)?;
        }
        if out.len() == start
            && (o.contains_key("unevaluatedProperties") || o.contains_key("unevaluatedItems"))
        {
            self.walk_unevaluated(o, &b, v, path, out)?;
        }
        if out.len() == start && str_kw(node, "$dynamicRef").is_some() {
            out.push(E::new(
                path,
                "$dynamicRef",
                "does not match the dynamically referenced schema",
            ));
        }
        Ok(())
    }

    fn walk_ref(
        &mut self,
        r: &str,
        base: &str,
        v: &V,
        path: &str,
        out: &mut Vec<E>,
    ) -> Result<(), Fail> {
        let target = self.c.resolve(r, base)?;
        if matches!(target.node, V::Bool(false)) && self.c.r.borrow().is_unresolved(r, base) {
            out.push(E::new(path, "$ref", format!("unresolved reference {r}")));
            return Ok(());
        }
        if target.node.obj().is_none() || !v.is_js_object() {
            return self.walk(&target.node, &target.base, v, path, out);
        }
        let node = target.node.id();
        let known = self
            .memo
            .get(&node)
            .and_then(|values| values.iter().find(|(id, ..)| *id == v.id()));
        if let Some((_, _, errors)) = known.filter(|(_, at, _)| at == path) {
            out.extend(errors.iter().cloned());
            return Ok(());
        }
        let existed = self.memo.contains_key(&node);
        let mut errors = Vec::new();
        self.walk(&target.node, &target.base, v, path, &mut errors)?;
        // Like the TS: a target first explained here replaces what the walk below it memoized for it.
        if !existed {
            self.memo.insert(node, Vec::new());
        }
        let values = self.memo.entry(node).or_default();
        values.retain(|(id, ..)| *id != v.id());
        values.push((v.id(), path.into(), errors.clone()));
        out.extend(errors);
        Ok(())
    }

    fn walk_string(&self, o: &Obj, s: &str, path: &str, out: &mut Vec<E>) -> Result<(), Fail> {
        let n = s.chars().count() as f64;
        if let Some(min) = o.get("minLength").and_then(V::num).filter(|min| n < *min) {
            out.push(E::new(
                path,
                "minLength",
                format!(
                    "expected at least {} characters",
                    to_js_string(&V::Num(min), false)
                ),
            ));
        }
        if let Some(max) = o.get("maxLength").and_then(V::num).filter(|max| n > *max) {
            out.push(E::new(
                path,
                "maxLength",
                format!(
                    "expected at most {} characters",
                    to_js_string(&V::Num(max), false)
                ),
            ));
        }
        if let Some(V::Str(p)) = o.get("pattern")
            && !self.c.regex(p)?.test(s)
        {
            out.push(E::new(path, "pattern", format!("expected to match {p}")));
        }
        if let (true, Some(V::Str(name))) = (self.c.formats, o.get("format"))
            && formats::get(name).is_some_and(|f| !f(s))
        {
            out.push(E::new(path, "format", format!("expected format {name}")));
        }
        Ok(())
    }

    fn walk_object(
        &mut self,
        o: &Obj,
        b: &str,
        v: &V,
        x: &Obj,
        path: &str,
        out: &mut Vec<E>,
    ) -> Result<(), Fail> {
        let empty = Obj::new();
        let properties = o
            .get("properties")
            .and_then(V::obj)
            .map_or(&empty, |p| &**p);
        if let Some(V::Arr(required)) = o.get("required") {
            for k in required.iter().filter_map(V::str) {
                let undefined = match x.get(k) {
                    Some(V::Undef) => true,
                    None => !PROTO.contains(&k),
                    Some(_) => false,
                };
                // Present and set to undefined: missing unless its schema takes undefined (see declaredObject).
                let accepted = undefined
                    && properties.contains_key(k)
                    && self.ok(&properties[k], b, &V::Undef)?;
                if !x.contains_key(k) || (undefined && !accepted) {
                    out.push(E::new(&pointer(path, k), "required", "missing"));
                }
            }
        }
        for (k, s) in properties.iter() {
            if let Some(item) = x.get(k).filter(|item| !matches!(item, V::Undef)) {
                self.walk(s, b, item, &pointer(path, k), out)?;
            }
        }
        let patterns = entries(o.get("patternProperties"));
        for (k, item) in x.iter() {
            let at = pointer(path, k);
            let mut matched = properties.contains_key(k);
            for (p, s) in &patterns {
                if self.c.regex(p)?.test(k) {
                    matched = true;
                    self.walk(s, b, item, &at, out)?;
                }
            }
            match (matched, o.get("additionalProperties")) {
                (false, Some(V::Bool(false))) => {
                    out.push(E::new(&at, "additionalProperties", "unknown field"))
                }
                (false, Some(s)) => self.walk(s, b, item, &at, out)?,
                _ => {}
            }
            if let Some(s) = o.get("propertyNames")
                && !self.ok(s, b, &V::Str(k.as_str().into()))?
            {
                out.push(E::new(&at, "propertyNames", "invalid property name"));
            }
        }
        let count = x.len() as f64;
        if let Some(min) = o
            .get("minProperties")
            .and_then(V::num)
            .filter(|min| count < *min)
        {
            out.push(E::new(
                path,
                "minProperties",
                format!(
                    "expected at least {} properties",
                    to_js_string(&V::Num(min), false)
                ),
            ));
        }
        if let Some(max) = o
            .get("maxProperties")
            .and_then(V::num)
            .filter(|max| count > *max)
        {
            out.push(E::new(
                path,
                "maxProperties",
                format!(
                    "expected at most {} properties",
                    to_js_string(&V::Num(max), false)
                ),
            ));
        }
        // shortcut: the spread keeps the keys in insertion order; JS would move integer-like keys first.
        let mut dependencies: Obj = Obj::new();
        let required = if self.c.draft7 {
            None
        } else {
            o.get("dependentRequired")
        };
        for (k, d) in entries(required)
            .into_iter()
            .chain(entries(o.get("dependencies")))
        {
            dependencies.insert(k, d);
        }
        for (k, d) in dependencies.iter() {
            if !x.contains_key(k) {
                continue;
            }
            match d {
                V::Arr(list) => {
                    for r in list.iter().map(|r| to_js_string(r, false)) {
                        if !x.contains_key(&r) {
                            out.push(E::new(
                                &pointer(path, &r),
                                "dependentRequired",
                                format!("required when {k} is present"),
                            ));
                        }
                    }
                }
                d => self.walk(d, b, v, path, out)?,
            }
        }
        if !self.c.draft7 {
            for (k, s) in entries(o.get("dependentSchemas")) {
                if x.contains_key(&k) {
                    self.walk(&s, b, v, path, out)?;
                }
            }
        }
        Ok(())
    }

    fn walk_array(
        &mut self,
        o: &Obj,
        b: &str,
        x: &[V],
        path: &str,
        out: &mut Vec<E>,
    ) -> Result<(), Fail> {
        let (prefix, rest) = match (o.get("items"), o.get("prefixItems")) {
            (Some(V::Arr(items)), _) => (items.to_vec(), o.get("additionalItems")),
            (items, Some(V::Arr(prefix))) if !self.c.draft7 => (prefix.to_vec(), items),
            (items, _) => (Vec::new(), items),
        };
        for (i, item) in x.iter().enumerate() {
            if let Some(s) = prefix.get(i).or(if i < prefix.len() { None } else { rest }) {
                self.walk(s, b, item, &format!("{path}/{i}"), out)?;
            }
        }
        let n = x.len() as f64;
        if let Some(min) = o.get("minItems").and_then(V::num).filter(|min| n < *min) {
            out.push(E::new(
                path,
                "minItems",
                format!(
                    "expected at least {} items",
                    to_js_string(&V::Num(min), false)
                ),
            ));
        }
        if let Some(max) = o.get("maxItems").and_then(V::num).filter(|max| n > *max) {
            out.push(E::new(
                path,
                "maxItems",
                format!(
                    "expected at most {} items",
                    to_js_string(&V::Num(max), false)
                ),
            ));
        }
        if matches!(o.get("uniqueItems"), Some(V::Bool(true)))
            && (1..x.len()).any(|i| (0..i).any(|j| deep_equal(&x[i], &x[j])))
        {
            out.push(E::new(path, "uniqueItems", "expected unique items"));
        }
        if let Some(contains) = o.get("contains") {
            let bound = |k: &str, default: f64| {
                if self.c.draft7 {
                    default
                } else {
                    o.get(k).and_then(V::num).unwrap_or(default)
                }
            };
            let (min, max) = (
                bound("minContains", 1.0),
                bound("maxContains", f64::INFINITY),
            );
            let mut count = 0.0;
            let mut ok = true;
            for item in x {
                if self.ok(contains, b, item)? {
                    count += 1.0;
                    if count > max {
                        ok = false;
                        break;
                    }
                }
            }
            if !ok || count < min {
                out.push(E::new(path, "contains", contains_message(min, max)));
            }
        }
        Ok(())
    }

    fn walk_union(
        &mut self,
        branches: &[V],
        b: &str,
        v: &V,
        path: &str,
        out: &mut Vec<E>,
        one: bool,
    ) -> Result<(), Fail> {
        let mut matches = 0;
        for s in branches {
            if self.ok(s, b, v)? {
                matches += 1;
            }
        }
        if matches == 1 || (!one && matches > 0) {
            return Ok(());
        }
        let keyword = if one { "oneOf" } else { "anyOf" };
        if matches > 1 {
            out.push(E::new(path, keyword, "matches more than one alternative"));
            return Ok(());
        }
        // A tagged union reports the branch its tag selects; otherwise the branch whose first error is deepest.
        if let (Some((key, values)), Some(x)) = (self.tag_of(branches, b)?, v.obj()) {
            let tag = x.get(&key).cloned().unwrap_or(V::Undef);
            match values.iter().position(|t| strict_eq(t, &tag)) {
                None => out.push(E::new(
                    &pointer(path, &key),
                    keyword,
                    format!("expected one of {}", list_values(&values)),
                )),
                Some(i) => self.walk(&branches[i], b, v, path, out)?,
            }
            return Ok(());
        }
        // An object is blamed on the branch that declares most of its properties, then on the deepest first error.
        let mut best: Option<(Vec<E>, usize)> = None;
        for s in branches {
            let mut errors = Vec::new();
            self.walk(s, b, v, path, &mut errors)?;
            if errors.is_empty() {
                continue;
            }
            let declared = match v.obj() {
                Some(x) => self.declared_keys(s, b, x)?,
                None => 0,
            };
            let better = best.as_ref().is_none_or(|(e, d)| {
                declared > *d || (declared == *d && units(&errors[0].path) > units(&e[0].path))
            });
            if better {
                best = Some((errors, declared));
            }
        }
        match best {
            Some((errors, _)) => out.extend(errors),
            None => out.push(E::new(path, keyword, "matches no alternative")),
        }
        Ok(())
    }

    /// A branch through its `$ref`, as `declaredKeys` and `tagOf` read it.
    fn through_ref(&self, s: &V, b: &str) -> Result<V, Fail> {
        match str_kw(s, "$ref") {
            Some(r) => Ok(self.c.resolve(r, &self.c.base_for(s, b))?.node),
            None => Ok(s.clone()),
        }
    }

    fn declared_keys(&self, s: &V, b: &str, x: &Obj) -> Result<usize, Fail> {
        let node = self.through_ref(s, b)?;
        let properties = node
            .obj()
            .and_then(|o| o.get("properties"))
            .and_then(V::obj);
        Ok(properties.map_or(0, |p| x.keys().filter(|k| p.contains_key(*k)).count()))
    }

    fn tag_of(&self, branches: &[V], b: &str) -> Result<Option<(String, Vec<V>)>, Fail> {
        let resolved = branches
            .iter()
            .map(|s| self.through_ref(s, b))
            .collect::<Result<Vec<_>, _>>()?;
        let props = |s: &V| {
            s.obj()
                .and_then(|o| o.get("properties"))
                .and_then(V::obj)
                .cloned()
        };
        let Some(first) = resolved.first().and_then(props) else {
            return Ok(None);
        };
        for key in first.keys() {
            let values: Vec<V> = resolved
                .iter()
                .map(|s| match props(s).and_then(|p| p.get(key).cloned()) {
                    Some(V::Obj(tag)) => tag.get("const").cloned().unwrap_or(V::Undef),
                    _ => V::Undef,
                })
                .collect();
            let primitive = values
                .iter()
                .all(|x| !matches!(x, V::Undef) && !x.is_js_object());
            let distinct =
                (1..values.len()).all(|i| (0..i).all(|j| !same_value_zero(&values[i], &values[j])));
            if primitive && distinct {
                return Ok(Some((key.clone(), values)));
            }
        }
        Ok(None)
    }

    fn walk_unevaluated(
        &mut self,
        o: &Obj,
        b: &str,
        v: &V,
        path: &str,
        out: &mut Vec<E>,
    ) -> Result<(), Fail> {
        // `b` already applies the node's `$id`; the copy must not apply it again.
        let rest: Obj = o
            .iter()
            .filter(|(k, _)| {
                !matches!(
                    k.as_str(),
                    "unevaluatedProperties" | "unevaluatedItems" | "$id"
                )
            })
            .map(|(k, x)| (k.clone(), x.clone()))
            .collect();
        let rest = self.c.keep(V::Obj(Rc::new(rest)));
        let mut a = Ann::default();
        self.c.annotate(&rest, b, v, &mut a)?;
        if let (V::Obj(x), Some(s), false) = (v, o.get("unevaluatedProperties"), a.all_props) {
            for (k, item) in x.iter() {
                if a.props.as_ref().is_some_and(|p| p.contains(k)) {
                    continue;
                }
                match s {
                    V::Bool(false) => out.push(E::new(
                        &pointer(path, k),
                        "unevaluatedProperties",
                        "unknown field",
                    )),
                    s => self.walk(s, b, item, &pointer(path, k), out)?,
                }
            }
        }
        if let (V::Arr(x), Some(s), false) = (v, o.get("unevaluatedItems"), a.all_items) {
            for (i, item) in x.iter().enumerate().skip(a.items) {
                if a.indexes.as_ref().is_some_and(|x| x.contains(&i)) {
                    continue;
                }
                match s {
                    V::Bool(false) => out.push(E::new(
                        &format!("{path}/{i}"),
                        "unevaluatedItems",
                        "unexpected item",
                    )),
                    s => self.walk(s, b, item, &format!("{path}/{i}"), out)?,
                }
            }
        }
        Ok(())
    }
}

type Fails = fn(Ordering) -> bool;

/// `walkNumber`: numbers and bigints alike, bounds of either kind.
fn walk_number(o: &Obj, v: &V, path: &str, out: &mut Vec<E>) {
    let checks: [(&str, &str, Fails); 4] = [
        ("minimum", ">=", |c| c == Ordering::Less),
        ("maximum", "<=", |c| c == Ordering::Greater),
        ("exclusiveMinimum", ">", |c| c != Ordering::Greater),
        ("exclusiveMaximum", "<", |c| c != Ordering::Less),
    ];
    for (k, op, fails) in checks {
        if let Some(x) = o.get(k).filter(|x| x.is_numeric())
            && compare(v, x).is_some_and(fails)
        {
            out.push(E::new(
                path,
                k,
                format!("expected {op} {}", to_js_string(x, false)),
            ));
        }
    }
    if let Some(d) = o.get("multipleOf").filter(|d| d.is_numeric())
        && !is_multiple(v, d)
    {
        out.push(E::new(
            path,
            "multipleOf",
            format!("expected a multiple of {}", to_js_string(d, false)),
        ));
    }
}
