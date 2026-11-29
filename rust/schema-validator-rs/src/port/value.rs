//! JS values as the validator sees them: schemas and data alike. Objects and arrays are shared (`Rc`), so a shallow
//! copy keeps its members' identity, which the compiler's caches and the coercer's copy-on-write rely on.

use crate::js;
use indexmap::IndexMap;
use num_bigint::BigInt;
use num_traits::{FromPrimitive, ToPrimitive, Zero};
use serde_json::Value;
use std::cmp::Ordering;
use std::rc::Rc;

pub type Obj = IndexMap<String, V>;

#[derive(Clone, Debug)]
pub enum V {
    Undef,
    Null,
    Bool(bool),
    Num(f64),
    Str(Rc<str>),
    Big(Rc<BigInt>),
    Bytes(Rc<Vec<u8>>),
    Arr(Rc<Vec<V>>),
    Obj(Rc<Obj>),
}

impl V {
    /// A value received from JS, with the wire markers for what JSON cannot hold.
    pub fn from_json(v: &Value) -> V {
        match v {
            Value::Null => V::Null,
            Value::Bool(b) => V::Bool(*b),
            Value::Number(n) => V::Num(n.as_f64().unwrap_or(f64::NAN)),
            Value::String(s) => V::Str(s.as_str().into()),
            Value::Array(items) => V::Arr(Rc::new(items.iter().map(V::from_json).collect())),
            Value::Object(o) => {
                if js::is_undefined(v) {
                    return V::Undef;
                }
                if let Some(n) = js::as_number(v) {
                    return V::Num(n);
                }
                // shortcut: a string with a lone surrogate is read lossily; such strings never reach a tool schema.
                if let Some(units) = js::string_units(v) {
                    return V::Str(String::from_utf16_lossy(&units).into());
                }
                if o.len() == 1 {
                    if let Some(Value::String(s)) = o.get("$bigint")
                        && let Ok(b) = s.parse()
                    {
                        return V::Big(Rc::new(b));
                    }
                    if let Some(Value::Array(b)) = o.get("$bytes").or_else(|| o.get("$buffer")) {
                        let bytes = b.iter().map(|x| x.as_u64().unwrap_or(0) as u8).collect();
                        return V::Bytes(Rc::new(bytes));
                    }
                }
                V::Obj(Rc::new(
                    o.iter()
                        .map(|(k, x)| (k.clone(), V::from_json(x)))
                        .collect(),
                ))
            }
        }
    }

    pub fn to_json(&self) -> Value {
        match self {
            V::Undef => js::undefined(),
            V::Null => Value::Null,
            V::Bool(b) => Value::Bool(*b),
            V::Num(n) => js::number(*n),
            V::Str(s) => Value::String(s.to_string()),
            V::Big(b) => serde_json::json!({ "$bigint": b.to_string() }),
            V::Bytes(b) => serde_json::json!({ "$bytes": **b }),
            V::Arr(items) => Value::Array(items.iter().map(V::to_json).collect()),
            V::Obj(o) => Value::Object(o.iter().map(|(k, x)| (k.clone(), x.to_json())).collect()),
        }
    }

    /// `isObject` (checks.ts): a JSON object, not an array or bytes. `isSchemaObject` and `isPlainObject` also take
    /// bytes in JS; shortcut: here they do not, as bytes never reach a schema from JSON.
    pub fn obj(&self) -> Option<&Rc<Obj>> {
        match self {
            V::Obj(o) => Some(o),
            _ => None,
        }
    }

    pub fn arr(&self) -> Option<&Rc<Vec<V>>> {
        match self {
            V::Arr(a) => Some(a),
            _ => None,
        }
    }

    pub fn str(&self) -> Option<&str> {
        match self {
            V::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn num(&self) -> Option<f64> {
        match self {
            V::Num(n) => Some(*n),
            _ => None,
        }
    }

    /// A number or a bigint: what a number keyword compares.
    pub fn is_numeric(&self) -> bool {
        matches!(self, V::Num(_) | V::Big(_))
    }

    /// `typeof v === "object" && v !== null`.
    pub fn is_js_object(&self) -> bool {
        matches!(self, V::Obj(_) | V::Arr(_) | V::Bytes(_))
    }

    /// The identity of an object or array; primitives have none.
    pub fn id(&self) -> usize {
        match self {
            V::Obj(o) => Rc::as_ptr(o) as usize,
            V::Arr(a) => Rc::as_ptr(a) as usize,
            V::Bytes(b) => Rc::as_ptr(b) as usize,
            _ => 0,
        }
    }

    /// `typeBits` (checks.ts).
    pub fn type_bits(&self) -> u32 {
        match self {
            V::Str(_) => 1,
            V::Num(n) if is_integer(*n) => 6,
            V::Num(n) if n.is_finite() => 2,
            V::Num(_) => 0,
            V::Bool(_) => 8,
            V::Null => 16,
            V::Arr(_) => 32,
            V::Obj(_) => 64,
            V::Bytes(_) => 128,
            V::Big(_) => 256,
            V::Undef => 512,
        }
    }
}

pub fn is_integer(x: f64) -> bool {
    x.is_finite() && x.trunc() == x
}

/// `a === b`.
pub fn strict_eq(a: &V, b: &V) -> bool {
    match (a, b) {
        (V::Undef, V::Undef) | (V::Null, V::Null) => true,
        (V::Bool(x), V::Bool(y)) => x == y,
        (V::Num(x), V::Num(y)) => x == y,
        (V::Str(x), V::Str(y)) => x == y,
        (V::Big(x), V::Big(y)) => x == y,
        _ => a.id() != 0 && a.id() == b.id(),
    }
}

/// SameValueZero, as `Set` and `Map` compare keys: `===` but NaN equals itself.
pub fn same_value_zero(a: &V, b: &V) -> bool {
    strict_eq(a, b) || matches!((a, b), (V::Num(x), V::Num(y)) if x.is_nan() && y.is_nan())
}

/// `Object.is`: SameValueZero, but 0 and -0 differ.
pub fn object_is(a: &V, b: &V) -> bool {
    match (a, b) {
        (V::Num(x), V::Num(y)) if *x == 0.0 && *y == 0.0 => {
            x.is_sign_negative() == y.is_sign_negative()
        }
        _ => same_value_zero(a, b),
    }
}

/// `deepEqual` (checks.ts).
pub fn deep_equal(a: &V, b: &V) -> bool {
    if strict_eq(a, b) {
        return true;
    }
    match (a, b) {
        (V::Arr(x), V::Arr(y)) => {
            x.len() == y.len() && x.iter().zip(y.iter()).all(|(p, q)| deep_equal(p, q))
        }
        (V::Obj(x), V::Obj(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(k, p)| y.get(k).is_some_and(|q| deep_equal(p, q)))
        }
        _ => false,
    }
}

/// `a` compared with `b` as JS relational operators compare numbers and bigints (None: NaN on a side).
pub fn compare(a: &V, b: &V) -> Option<Ordering> {
    match (a, b) {
        (V::Num(x), V::Num(y)) => x.partial_cmp(y),
        (V::Big(x), V::Big(y)) => Some(x.cmp(y)),
        (V::Big(x), V::Num(y)) => compare_big(x, *y),
        (V::Num(x), V::Big(y)) => compare_big(y, *x).map(Ordering::reverse),
        _ => None,
    }
}

fn compare_big(x: &BigInt, y: f64) -> Option<Ordering> {
    if y.is_nan() {
        return None;
    }
    if y.is_infinite() {
        return Some(if y > 0.0 {
            Ordering::Less
        } else {
            Ordering::Greater
        });
    }
    let floor = BigInt::from_f64(y.floor())?;
    Some(match x.cmp(&floor) {
        Ordering::Equal if y.fract() != 0.0 => Ordering::Less,
        o => o,
    })
}

/// `isMultiple` (checks.ts), shared with checks-rs.
pub fn is_multiple(v: &V, d: &V) -> bool {
    if let (V::Num(v), V::Num(d)) = (v, d) {
        let (v, d) = (*v, *d);
        let q = v / d;
        if is_integer(q) {
            return true;
        }
        if !q.is_finite() {
            return v % d == 0.0;
        }
        let ((vc, ve), (dc, de)) = (decimal(v), decimal(d));
        let ten = |e: i64| num_traits::pow(BigInt::from(10), e.unsigned_abs() as usize);
        return if ve >= de {
            (vc * ten(ve - de) % dc).is_zero()
        } else {
            (vc % (dc * ten(de - ve))).is_zero()
        };
    }
    let big = |x: &V| match x {
        V::Big(b) => Some((**b).clone()),
        V::Num(n) if is_integer(*n) => BigInt::from_f64(*n),
        _ => None,
    };
    match (big(v), big(d)) {
        (Some(v), Some(d)) => !d.is_zero() && (v % d).is_zero(),
        _ => false,
    }
}

/// `decimal(x)` (checks.ts): `|x|` as an integer coefficient and a power of ten, read from its JS string.
fn decimal(x: f64) -> (BigInt, i64) {
    let text = js::number_to_string(x.abs());
    let (mantissa, exponent) = text.split_once('e').unwrap_or((&text, "0"));
    let fraction = mantissa.find('.').map_or(0, |p| mantissa.len() - p - 1);
    let coefficient = mantissa.replacen('.', "", 1).parse().unwrap_or_default();
    let exponent: i64 = exponent.trim_start_matches('+').parse().unwrap_or(0);
    (coefficient, exponent - fraction as i64)
}

/// The number of UTF-16 code units of `s` (JS `length`).
pub fn units(s: &str) -> usize {
    if s.is_ascii() {
        s.len()
    } else {
        s.encode_utf16().count()
    }
}

/// `JSON.stringify(v)`; `"undefined"` where it returns undefined, as a template literal prints it.
pub fn stringify(v: &V) -> String {
    let mut out = String::new();
    if !write_json(v, &mut out) {
        return "undefined".into();
    }
    out
}

fn write_json(v: &V, out: &mut String) -> bool {
    match v {
        V::Undef => return false,
        V::Null => out.push_str("null"),
        V::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        V::Num(n) if n.is_finite() => out.push_str(&js::number_to_string(*n)),
        V::Num(_) => out.push_str("null"),
        // shortcut: JSON.stringify throws on a bigint; it prints its digits here, bigints never come from JSON.
        V::Big(b) => out.push_str(&b.to_string()),
        V::Str(s) => quote(s, out),
        V::Arr(items) => {
            out.push('[');
            for (i, x) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                if !write_json(x, out) {
                    out.push_str("null");
                }
            }
            out.push(']');
        }
        V::Bytes(b) => {
            let o: Obj = b
                .iter()
                .enumerate()
                .map(|(i, x)| (i.to_string(), V::Num(f64::from(*x))))
                .collect();
            return write_json(&V::Obj(Rc::new(o)), out);
        }
        V::Obj(o) => {
            out.push('{');
            let mut first = true;
            for (k, x) in o.iter() {
                if matches!(x, V::Undef) {
                    continue;
                }
                if !first {
                    out.push(',');
                }
                first = false;
                quote(k, out);
                out.push(':');
                write_json(x, out);
            }
            out.push('}');
        }
    }
    true
}

fn quote(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// `String(v)`; inside `Array.prototype.join` (`joined`), null and undefined print nothing.
pub fn to_js_string(v: &V, joined: bool) -> String {
    match v {
        V::Undef | V::Null if joined => String::new(),
        V::Undef => "undefined".into(),
        V::Null => "null".into(),
        V::Bool(b) => b.to_string(),
        V::Num(n) => js::number_to_string(*n),
        V::Str(s) => s.to_string(),
        V::Big(b) => b.to_string(),
        V::Bytes(b) => b
            .iter()
            .map(|x| x.to_string())
            .collect::<Vec<_>>()
            .join(","),
        V::Arr(items) => items
            .iter()
            .map(|x| to_js_string(x, true))
            .collect::<Vec<_>>()
            .join(","),
        V::Obj(_) => "[object Object]".into(),
    }
}

/// The white space `String.prototype.trim` and `Number(string)` strip.
fn js_space(c: char) -> bool {
    (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}'
}

pub fn js_trim(s: &str) -> &str {
    s.trim_matches(js_space)
}

/// `Number(s)` of a string (StringToNumber).
pub fn string_to_number(s: &str) -> f64 {
    let t = js_trim(s);
    if t.is_empty() {
        return 0.0;
    }
    for (prefix, radix) in [
        ("0x", 16),
        ("0X", 16),
        ("0o", 8),
        ("0O", 8),
        ("0b", 2),
        ("0B", 2),
    ] {
        if let Some(digits) = t.strip_prefix(prefix) {
            return match BigInt::parse_bytes(digits.as_bytes(), radix) {
                Some(n) if !digits.is_empty() && digits.chars().all(|c| c.is_digit(radix)) => {
                    n.to_f64().unwrap_or(f64::INFINITY)
                }
                _ => f64::NAN,
            };
        }
    }
    let unsigned = t.strip_prefix(['+', '-']).unwrap_or(t);
    if unsigned == "Infinity" {
        return if t.starts_with('-') {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        };
    }
    let (mantissa, exponent) = match unsigned.find(['e', 'E']) {
        Some(i) => (&unsigned[..i], Some(&unsigned[i + 1..])),
        None => (unsigned, None),
    };
    let (int, frac) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits = |x: &str| x.bytes().all(|b| b.is_ascii_digit());
    let exponent_ok = exponent.is_none_or(|e| {
        let e = e.strip_prefix(['+', '-']).unwrap_or(e);
        !e.is_empty() && digits(e)
    });
    if (int.is_empty() && frac.is_empty()) || !digits(int) || !digits(frac) || !exponent_ok {
        return f64::NAN;
    }
    t.parse().unwrap_or(f64::NAN)
}

/// A JSON Pointer `path` extended by `key`.
pub fn pointer(path: &str, key: &str) -> String {
    format!("{path}/{}", key.replace('~', "~0").replace('/', "~1"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_from_strings() {
        assert_eq!(string_to_number(" 12 "), 12.0);
        assert_eq!(string_to_number("1e3"), 1000.0);
        assert_eq!(string_to_number(".5"), 0.5);
        assert_eq!(string_to_number("5."), 5.0);
        assert_eq!(string_to_number("0x1f"), 31.0);
        assert!(string_to_number("inf").is_nan());
        assert!(string_to_number("1e").is_nan());
        assert!(string_to_number("-0x1").is_nan());
        assert_eq!(string_to_number("-Infinity"), f64::NEG_INFINITY);
        assert_eq!(string_to_number(""), 0.0);
    }

    #[test]
    fn json_and_equality() {
        let v =
            V::from_json(&serde_json::json!({"a": [1, "x\n", null], "b": {"$undefined": true}}));
        assert_eq!(stringify(&v), r#"{"a":[1,"x\n",null]}"#);
        assert!(deep_equal(&v, &v.clone()));
        assert!(is_multiple(&V::Num(0.0075), &V::Num(0.0001)));
        assert!(!is_multiple(&V::Num(10.0), &V::Num(3.0)));
        assert_eq!(
            compare(&V::Big(Rc::new(BigInt::from(3))), &V::Num(2.5)),
            Some(Ordering::Greater)
        );
        assert!(
            !object_is(&V::Num(0.0), &V::Num(-0.0))
                && same_value_zero(&V::Num(f64::NAN), &V::Num(f64::NAN))
        );
    }
}
