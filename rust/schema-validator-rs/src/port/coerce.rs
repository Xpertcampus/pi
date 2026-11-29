//! `coerce.ts`: a loosely typed value turned into the value a schema most likely meant, in three copy-on-write
//! passes (optional nulls, TypeBox's conversions, primitive coercion by `type`). An unchanged member stays the same
//! `Rc`, so identity comparisons (`===`, `Object.is`, the memo's Map keys) behave as in JS.

use super::Fail;
use super::compiler::{Compiler, Re, entries};
use super::resolver::{DEFAULT_BASE, str_kw};
use super::value::{
    Obj, V, is_integer, js_trim, object_is, same_value_zero, strict_eq, string_to_number,
    to_js_string,
};
use num_bigint::BigInt;
use num_traits::{ToPrimitive, Zero};
use std::collections::HashMap;
use std::rc::Rc;

/// `Number.MAX_SAFE_INTEGER`.
const MAX_SAFE: f64 = (1u64 << 53) as f64 - 1.0;

/// Coerces values for one compiled schema.
pub struct Coercer<'c> {
    c: &'c Compiler,
    /// The (schema node, value) pairs pass 2 is converting through a re-entry point, as a stack.
    entered: Vec<(usize, V)>,
    cuts: usize,
    /// Results of `$ref` targets by (node, value) within one coerce() call.
    memo: HashMap<usize, Vec<(V, V)>>,
}

fn get(o: &Obj, k: &str) -> V {
    o.get(k).cloned().unwrap_or(V::Undef)
}

/// Copy-on-write: `out` is `value`'s copy once a member changes.
fn set(value: &Obj, out: &mut Option<Obj>, key: &str, next: V) {
    let current = out
        .as_ref()
        .map_or_else(|| get(value, key), |o| get(o, key));
    if strict_eq(&next, &current) {
        return;
    }
    out.get_or_insert_with(|| value.clone())
        .insert(key.to_string(), next);
}

fn finish(value: &V, out: Option<Obj>) -> V {
    out.map_or_else(|| value.clone(), |o| V::Obj(Rc::new(o)))
}

/// `mapItems`: the same array when every item maps to itself.
fn map_items(
    items: &Rc<Vec<V>>,
    mut map: impl FnMut(&V, usize) -> Result<V, Fail>,
) -> Result<V, Fail> {
    let mut out: Option<Vec<V>> = None;
    for (i, item) in items.iter().enumerate() {
        let next = map(item, i)?;
        if strict_eq(&next, item) {
            continue;
        }
        out.get_or_insert_with(|| items.to_vec())[i] = next;
    }
    Ok(out.map_or_else(|| V::Arr(items.clone()), |o| V::Arr(Rc::new(o))))
}

/// `itemSchemaAt`: the schema of an array's item at `index`.
fn item_schema_at(schema: &Obj, index: usize) -> Option<V> {
    match (schema.get("items"), schema.get("prefixItems")) {
        (Some(V::Arr(items)), _) => items.get(index).cloned(),
        (_, Some(V::Arr(prefix))) if index < prefix.len() => Some(prefix[index].clone()),
        (items, _) => items.cloned(),
    }
}

fn schema_obj(v: Option<&V>) -> Option<V> {
    v.filter(|v| v.obj().is_some()).cloned()
}

impl<'c> Coercer<'c> {
    pub fn new(c: &'c Compiler) -> Self {
        Coercer {
            c,
            entered: Vec::new(),
            cuts: 0,
            memo: HashMap::new(),
        }
    }

    /// `value` coerced: a copy along the changed paths only, or `value` itself when nothing changes.
    pub fn coerce(&mut self, value: &V) -> Result<V, Fail> {
        let schema = self.c.schema.clone();
        let without_nulls = self.drop_optional_nulls(value, &schema, DEFAULT_BASE)?;
        let converted = self.convert(&schema, DEFAULT_BASE, &without_nulls);
        self.memo.clear();
        self.cuts = 0;
        self.coerce_types(&converted?, &schema, DEFAULT_BASE)
    }

    fn reenter(&mut self, node: &V, base: &str, value: &V, memoize: bool) -> Result<V, Fail> {
        if self
            .entered
            .iter()
            .any(|(n, x)| *n == node.id() && object_is(x, value))
        {
            self.cuts += 1;
            return Ok(value.clone());
        }
        if memoize {
            let known = self
                .memo
                .get(&node.id())
                .and_then(|m| m.iter().find(|(k, _)| same_value_zero(k, value)));
            if let Some((_, result)) = known {
                return Ok(result.clone());
            }
        }
        let cuts = self.cuts;
        self.entered.push((node.id(), value.clone()));
        let result = self.convert(node, base, value);
        self.entered.pop();
        let result = result?;
        if memoize && self.cuts == cuts {
            let values = self.memo.entry(node.id()).or_default();
            values.retain(|(k, _)| !same_value_zero(k, value));
            values.push((value.clone(), result.clone()));
        }
        Ok(result)
    }

    /// Whether `value` passes `node`; None when `node` cannot be compiled.
    fn passes(&self, node: &V, base: &str, value: &V) -> Option<bool> {
        self.c.test(node, &self.base_of(node, base), value).ok()
    }

    fn base_of(&self, node: &V, base: &str) -> String {
        if node.obj().is_some() {
            self.c.base_for(node, base)
        } else {
            base.to_string()
        }
    }

    fn patterns(&self, schema: &Obj, key: &str) -> Result<Vec<(Rc<Re>, V)>, Fail> {
        entries(schema.get(key))
            .into_iter()
            .map(|(p, s)| Ok((self.c.regex(&p)?, s)))
            .collect()
    }

    // Pass 1: an optional `null` whose schema rejects null is dropped, as if omitted.
    fn drop_optional_nulls(&mut self, value: &V, schema: &V, base: &str) -> Result<V, Fail> {
        let Some(s) = schema.obj() else {
            return Ok(value.clone());
        };
        let b = self.base_of(schema, base);
        if let V::Arr(items) = value {
            return map_items(items, |item, i| match item_schema_at(s, i) {
                None => Ok(item.clone()),
                Some(item_schema) => self.drop_optional_nulls(item, &item_schema, &b),
            });
        }
        let Some(o) = value.obj() else {
            return Ok(value.clone());
        };
        let properties = entries(s.get("properties"));
        let patterns = self.patterns(s, "patternProperties")?;
        let additional = schema_obj(s.get("additionalProperties"));
        if patterns.is_empty()
            && additional.is_none()
            && s.get("properties").and_then(V::obj).is_none()
        {
            return Ok(value.clone());
        }
        let required: Vec<V> = s
            .get("required")
            .and_then(V::arr)
            .map(|r| r.to_vec())
            .unwrap_or_default();
        let mut out: Option<Obj> = None;
        for (key, property) in &properties {
            let Some(x) = o.get(key) else { continue };
            let optional = !required.iter().any(|r| r.str() == Some(key.as_str()));
            if matches!(x, V::Null)
                && optional
                && str_kw(property, "$ref").is_none()
                && self.passes(property, &b, &V::Null) == Some(false)
            {
                out.get_or_insert_with(|| (**o).clone()).shift_remove(key);
                continue;
            }
            let next = self.drop_optional_nulls(x, property, &b)?;
            set(o, &mut out, key, next);
        }
        if !patterns.is_empty() || additional.is_some() {
            for (key, x) in o.iter() {
                let mut matched = properties.iter().any(|(k, _)| k == key);
                for (re, item) in &patterns {
                    if !re.test(key) {
                        continue;
                    }
                    matched = true;
                    let current = out.as_ref().map_or_else(|| x.clone(), |o| get(o, key));
                    let next = self.drop_optional_nulls(&current, item, &b)?;
                    set(o, &mut out, key, next);
                }
                if let (false, Some(a)) = (matched, &additional) {
                    let next = self.drop_optional_nulls(x, a, &b)?;
                    set(o, &mut out, key, next);
                }
            }
        }
        Ok(finish(value, out))
    }

    // Pass 2: TypeBox's conversion rules.
    fn convert(&mut self, node: &V, base: &str, value: &V) -> Result<V, Fail> {
        let Some(o) = node.obj() else {
            return Ok(value.clone());
        };
        let b = self.base_of(node, base);
        if let Some(r) = str_kw(node, "$ref") {
            let Ok(target) = self.c.resolve(r, &b) else {
                return Ok(value.clone());
            };
            return if target.node.obj().is_some() {
                self.reenter(&target.node, &target.base, value, true)
            } else {
                Ok(value.clone())
            };
        }
        self.convert_node(node, o, &b, value)
    }

    /// One schema node's conversion: its first keyword among `const`, `enum`, the unions, `allOf` and `type`.
    fn convert_node(&mut self, node: &V, o: &Obj, b: &str, value: &V) -> Result<V, Fail> {
        if let Some(c) = o.get("const") {
            return Ok(convert_literal(c, value));
        }
        if let Some(V::Arr(values)) = o.get("enum") {
            if values.iter().any(|m| strict_eq(m, value)) {
                return Ok(value.clone());
            }
            for member in values.iter() {
                let candidate = convert_literal(member, value);
                if !strict_eq(&candidate, value) && self.passes(node, b, &candidate) == Some(true) {
                    return Ok(candidate);
                }
            }
            return Ok(value.clone());
        }
        for k in ["anyOf", "oneOf"] {
            if let Some(V::Arr(branches)) = o.get(k) {
                return self.convert_union(node, o, branches, b, value);
            }
        }
        if let Some(V::Arr(all)) = o.get("allOf") {
            let mut next = value.clone();
            for member in all.iter() {
                next = self.convert(member, b, &next)?;
            }
            return self.convert_members(o, b, &next);
        }
        let or = |r: Option<V>| r.unwrap_or_else(|| value.clone());
        Ok(match o.get("type") {
            Some(V::Str(t)) => match &**t {
                "string" => or(try_string(value)),
                "number" => or(try_number(value)),
                "integer" => try_number(value)
                    .map_or_else(|| value.clone(), |n| V::Num(n.num().unwrap_or(0.0).trunc())),
                "boolean" => or(try_boolean(value)),
                "null" => or(try_null(value)),
                "bigint" => or(try_bigint(value).map(|b| V::Big(Rc::new(b)))),
                "undefined" => or(try_undefined(value)),
                "array" => return self.convert_array(o, b, value),
                "object" => return self.convert_object(o, b, value),
                _ => value.clone(),
            },
            None | Some(V::Undef) => {
                if o.contains_key("properties") || o.contains_key("patternProperties") {
                    return self.convert_object(o, b, value);
                }
                if o.contains_key("items") || o.contains_key("prefixItems") {
                    return self.convert_array(o, b, value);
                }
                value.clone()
            }
            _ => value.clone(),
        })
    }

    /// A value one branch accepts stays; else the first branch's conversion that the whole union accepts.
    fn convert_union(
        &mut self,
        node: &V,
        o: &Obj,
        branches: &[V],
        base: &str,
        value: &V,
    ) -> Result<V, Fail> {
        if branches
            .iter()
            .any(|branch| self.passes(branch, base, value) == Some(true))
        {
            return self.convert_members(o, base, value);
        }
        for branch in branches {
            let converted = self.convert(branch, base, value)?;
            let candidate = self.convert_members(o, base, &converted)?;
            if self.passes(node, base, &candidate) == Some(true) {
                return Ok(candidate);
            }
        }
        self.convert_members(o, base, value)
    }

    fn convert_members(&mut self, o: &Obj, base: &str, value: &V) -> Result<V, Fail> {
        if ["properties", "patternProperties", "additionalProperties"]
            .iter()
            .any(|k| o.contains_key(*k))
        {
            self.convert_object(o, base, value)
        } else {
            Ok(value.clone())
        }
    }

    fn convert_array(&mut self, o: &Obj, base: &str, value: &V) -> Result<V, Fail> {
        let prefix = match (o.get("items"), o.get("prefixItems")) {
            (Some(V::Arr(p)), _) | (_, Some(V::Arr(p))) => Some(p.clone()),
            _ => None,
        };
        if let Some(prefix) = prefix {
            // A tuple converts its items and never wraps a single value.
            let V::Arr(items) = value else {
                return Ok(value.clone());
            };
            let rest = if let Some(V::Arr(_)) = o.get("items") {
                None
            } else {
                o.get("items").cloned()
            };
            return map_items(items, |item, i| {
                match prefix.get(i).cloned().or_else(|| rest.clone()) {
                    None => Ok(item.clone()),
                    Some(s) => self.convert(&s, base, item),
                }
            });
        }
        let item_schema = o.get("items").cloned();
        if let V::Arr(items) = value {
            return match item_schema {
                None => Ok(value.clone()),
                Some(s) => map_items(items, |item, _| self.convert(&s, base, item)),
            };
        }
        // The wrapped single value is converted by the item schema with the same value: a re-entry point.
        let item = match item_schema {
            Some(s) if s.obj().is_some() => self.reenter(&s, base, value, false)?,
            _ => value.clone(),
        };
        Ok(V::Arr(Rc::new(vec![item])))
    }

    fn convert_object(&mut self, o: &Obj, base: &str, value: &V) -> Result<V, Fail> {
        let Some(x) = value.obj() else {
            return Ok(value.clone());
        };
        let empty = Obj::new();
        let properties = o
            .get("properties")
            .and_then(V::obj)
            .map_or(&empty, |p| &**p);
        let patterns = self.patterns(o, "patternProperties")?;
        let additional = schema_obj(o.get("additionalProperties"));
        let mut out: Option<Obj> = None;
        for (key, member) in x.iter() {
            // An undefined property counts as absent.
            if matches!(member, V::Undef) {
                continue;
            }
            let mut next = member.clone();
            let mut matched = properties.contains_key(key);
            if let Some(s) = properties.get(key) {
                next = self.convert(s, base, &next)?;
            }
            for (re, s) in &patterns {
                if re.test(key) {
                    matched = true;
                    next = self.convert(s, base, &next)?;
                }
            }
            if let (false, Some(a)) = (matched, &additional) {
                next = self.convert(a, base, &next)?;
            }
            if !strict_eq(&next, member) {
                out.get_or_insert_with(|| (**x).clone())
                    .insert(key.clone(), next);
            }
        }
        Ok(finish(value, out))
    }

    // Pass 3: primitive coercion by type.
    fn coerce_types(&mut self, value: &V, schema: &V, base: &str) -> Result<V, Fail> {
        let Some(s) = schema.obj() else {
            return Ok(value.clone());
        };
        let b = self.base_of(schema, base);
        let mut next = value.clone();
        if let Some(V::Arr(all)) = s.get("allOf") {
            for member in all.iter() {
                next = self.coerce_types(&next, member, &b)?;
            }
        }
        for k in ["anyOf", "oneOf"] {
            if let Some(V::Arr(branches)) = s.get(k) {
                next = self.coerce_union(&next, branches, &b)?;
            }
        }
        let types: Vec<&str> = match s.get("type") {
            Some(V::Str(t)) => vec![&**t],
            Some(V::Arr(t)) => t.iter().filter_map(V::str).collect(),
            _ => Vec::new(),
        };
        let matches_member = types.len() > 1 && types.iter().any(|t| matches_type(&next, t));
        if !matches_member {
            for t in &types {
                let candidate = coerce_primitive(&next, t);
                if !strict_eq(&candidate, &next) {
                    next = candidate;
                    break;
                }
            }
        }
        if let (true, V::Obj(x)) = (types.contains(&"object"), &next) {
            let x = x.clone();
            next = self.coerce_properties(&next, &x, s, &b)?;
        }
        if let (true, V::Arr(items)) = (types.contains(&"array"), &next) {
            let items = items.clone();
            next = map_items(&items, |item, i| match item_schema_at(s, i) {
                Some(item_schema) if item_schema.obj().is_some() => {
                    self.coerce_types(item, &item_schema, &b)
                }
                _ => Ok(item.clone()),
            })?;
        }
        Ok(next)
    }

    fn coerce_union(&mut self, value: &V, branches: &[V], base: &str) -> Result<V, Fail> {
        if branches
            .iter()
            .any(|branch| self.passes(branch, base, value) == Some(true))
        {
            return Ok(value.clone());
        }
        for branch in branches {
            let coerced = self.coerce_types(value, branch, base)?;
            if self.passes(branch, base, &coerced) == Some(true) {
                return Ok(coerced);
            }
        }
        Ok(value.clone())
    }

    fn coerce_properties(&mut self, value: &V, x: &Obj, s: &Obj, base: &str) -> Result<V, Fail> {
        let properties = entries(s.get("properties"));
        let patterns = self.patterns(s, "patternProperties")?;
        let additional = schema_obj(s.get("additionalProperties"));
        let mut out: Option<Obj> = None;
        // shortcut: `key in value` also sees Object.prototype members; coercing one changes nothing, except a
        // `__proto__` property schema of type object, which no tool schema declares.
        for (key, property) in &properties {
            if let Some(member) = x.get(key) {
                let next = self.coerce_types(member, property, base)?;
                set(x, &mut out, key, next);
            }
        }
        for (key, member) in x.iter() {
            let mut matched = properties.iter().any(|(k, _)| k == key);
            for (re, item) in &patterns {
                if !re.test(key) {
                    continue;
                }
                matched = true;
                let current = out.as_ref().map_or_else(|| member.clone(), |o| get(o, key));
                let next = self.coerce_types(&current, item, base)?;
                set(x, &mut out, key, next);
            }
            if let (false, Some(a)) = (matched, &additional) {
                let next = self.coerce_types(member, a, base)?;
                set(x, &mut out, key, next);
            }
        }
        Ok(finish(value, out))
    }
}

/// A literal taken from a value of another type that converts to exactly it.
fn convert_literal(literal: &V, value: &V) -> V {
    if strict_eq(literal, value) {
        return value.clone();
    }
    let result = match literal {
        V::Str(_) => try_string(value),
        V::Num(_) => try_number(value),
        V::Bool(_) => try_boolean(value),
        V::Big(_) => try_bigint(value).map(|b| V::Big(Rc::new(b))),
        _ => None,
    };
    result
        .filter(|r| strict_eq(r, literal))
        .unwrap_or_else(|| value.clone())
}

fn finite(v: &V) -> Option<f64> {
    v.num().filter(|n| n.is_finite())
}

fn lower(v: &V) -> Option<String> {
    v.str().map(str::to_lowercase)
}

fn try_string(value: &V) -> Option<V> {
    match value {
        V::Big(_) | V::Bool(_) => Some(V::Str(to_js_string(value, false).into())),
        V::Num(n) if n.is_finite() => Some(V::Str(to_js_string(value, false).into())),
        V::Null => Some(V::Str("null".into())),
        V::Str(_) => Some(value.clone()),
        V::Undef => Some(V::Str("".into())),
        _ => None,
    }
}

fn safe(b: &BigInt) -> Option<V> {
    b.to_f64().filter(|n| n.abs() <= MAX_SAFE).map(V::Num)
}

fn try_number(value: &V) -> Option<V> {
    match value {
        V::Big(b) => safe(b),
        V::Bool(b) => Some(V::Num(if *b { 1.0 } else { 0.0 })),
        V::Num(n) if n.is_finite() => Some(value.clone()),
        V::Null | V::Undef => Some(V::Num(0.0)),
        V::Str(s) => {
            let n = string_to_number(s);
            if n.is_finite() {
                return Some(V::Num(n));
            }
            match s.to_lowercase().as_str() {
                "false" => Some(V::Num(0.0)),
                "true" => Some(V::Num(1.0)),
                _ => bigint_of_string(s).and_then(|b| safe(&b)),
            }
        }
        _ => None,
    }
}

/// TypeBox's TryBigInt of a string: `12n`, `12.5` (truncated) or `12`.
fn bigint_of_string(value: &str) -> Option<BigInt> {
    let integer = |s: &str| {
        let digits = s.strip_prefix('-').unwrap_or(s);
        let ok = digits == "0"
            || (digits.starts_with(|c: char| ('1'..='9').contains(&c))
                && digits.bytes().all(|b| b.is_ascii_digit()));
        if ok { s.parse::<BigInt>().ok() } else { None }
    };
    if let Some(n) = value.strip_suffix('n') {
        return integer(n);
    }
    match value.split_once('.') {
        Some((int, frac)) if !frac.is_empty() && frac.bytes().all(|b| b.is_ascii_digit()) => {
            integer(int)
        }
        Some(_) => None,
        None => integer(value),
    }
}

fn try_bigint(value: &V) -> Option<BigInt> {
    match value {
        V::Big(b) => Some((**b).clone()),
        V::Bool(b) => Some(BigInt::from(u8::from(*b))),
        V::Num(n) if n.is_finite() => num_traits::FromPrimitive::from_f64(n.trunc()),
        V::Null | V::Undef => Some(BigInt::zero()),
        V::Str(s) => bigint_of_string(s).or_else(|| match s.to_lowercase().as_str() {
            "false" => Some(BigInt::zero()),
            "true" => Some(BigInt::from(1)),
            _ => None,
        }),
        _ => None,
    }
}

fn nullish_string(value: &V) -> bool {
    lower(value).is_some_and(|l| l == "undefined" || l == "null")
        || matches!(value.str(), Some("" | "0"))
}

fn try_undefined(value: &V) -> Option<V> {
    let zero = matches!(value, V::Big(b) if b.is_zero()) || value.num() == Some(0.0);
    let falsy = matches!(value, V::Undef | V::Null | V::Bool(false)) || zero;
    (falsy || nullish_string(value)).then_some(V::Undef)
}

fn try_boolean(value: &V) -> Option<V> {
    let b = match value {
        V::Big(b) if b.is_zero() => false,
        V::Big(b) if *b.as_ref() == BigInt::from(1) => true,
        V::Bool(b) => *b,
        V::Num(_) => {
            let n = finite(value)?;
            if n == 0.0 {
                false
            } else if n == 1.0 {
                true
            } else {
                return None;
            }
        }
        V::Null | V::Undef => false,
        V::Str(s) => match (s.to_lowercase().as_str(), &**s) {
            ("false", _) | (_, "0") => false,
            ("true", _) | (_, "1") => true,
            _ => return None,
        },
        _ => return None,
    };
    Some(V::Bool(b))
}

fn try_null(value: &V) -> Option<V> {
    let ok = match value {
        V::Big(b) => b.is_zero(),
        V::Bool(b) => !b,
        V::Num(_) => finite(value) == Some(0.0),
        V::Null | V::Undef => true,
        V::Str(_) => nullish_string(value),
        _ => false,
    };
    ok.then_some(V::Null)
}

fn matches_type(value: &V, t: &str) -> bool {
    match t {
        "number" => finite(value).is_some(),
        "integer" => value.num().is_some_and(is_integer),
        "boolean" => matches!(value, V::Bool(_)),
        "string" => matches!(value, V::Str(_)),
        "null" => matches!(value, V::Null),
        "bigint" => matches!(value, V::Big(_)),
        "undefined" => matches!(value, V::Undef),
        "array" => matches!(value, V::Arr(_)),
        "object" => matches!(value, V::Obj(_)),
        _ => false,
    }
}

fn coerce_primitive(value: &V, t: &str) -> V {
    match (t, value) {
        ("number" | "integer", V::Null) => V::Num(0.0),
        ("number" | "integer", V::Str(s)) if !js_trim(s).is_empty() => {
            let parsed = string_to_number(s);
            let ok = if t == "number" {
                parsed.is_finite()
            } else {
                is_integer(parsed)
            };
            if ok { V::Num(parsed) } else { value.clone() }
        }
        ("number" | "integer", V::Bool(b)) => V::Num(if *b { 1.0 } else { 0.0 }),
        ("boolean", V::Null) => V::Bool(false),
        ("boolean", V::Str(s)) if &**s == "true" => V::Bool(true),
        ("boolean", V::Str(s)) if &**s == "false" => V::Bool(false),
        ("boolean", V::Num(n)) if *n == 1.0 => V::Bool(true),
        ("boolean", V::Num(n)) if *n == 0.0 => V::Bool(false),
        ("string", V::Null) => V::Str("".into()),
        ("string", V::Num(_) | V::Bool(_)) => V::Str(to_js_string(value, false).into()),
        ("null", V::Num(n)) if *n == 0.0 => V::Null,
        ("null", V::Bool(false)) => V::Null,
        ("null", V::Str(s)) if s.is_empty() => V::Null,
        _ => value.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversions() {
        assert_eq!(
            try_number(&V::Str("12n".into())).and_then(|v| v.num()),
            Some(12.0)
        );
        assert_eq!(
            try_number(&V::Str("TRUE".into())).and_then(|v| v.num()),
            Some(1.0)
        );
        assert!(try_number(&V::Str("ten".into())).is_none());
        assert!(matches!(
            try_boolean(&V::Str("0".into())),
            Some(V::Bool(false))
        ));
        assert!(
            matches!(coerce_primitive(&V::Str(" 3 ".into()), "integer"), V::Num(n) if n == 3.0)
        );
        assert!(matches!(
            coerce_primitive(&V::Str("3.5".into()), "integer"),
            V::Str(_)
        ));
        assert!(bigint_of_string("01").is_none() && bigint_of_string("-0").is_some());
    }
}
