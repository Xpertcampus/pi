//! The Rust port of `packages/schema/src/checks.ts`: the exports that take and return data. The check factories
//! take or return closures and stay in TypeScript (see `rust-anything.json`).

#![forbid(unsafe_code)]

use crate::js;
use num_bigint::BigInt;
use num_traits::{FromPrimitive, Zero};
use serde_json::{Value, json};

/// Whether `v` is the one-key wire marker `key`.
fn marker<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    v.as_object()
        .filter(|o| o.len() == 1)
        .and_then(|o| o.get(key))
}

fn is_bigint(v: &Value) -> bool {
    marker(v, "$bigint").is_some()
}

fn is_bytes(v: &Value) -> bool {
    marker(v, "$bytes")
        .or_else(|| marker(v, "$buffer"))
        .is_some()
}

/// `typeof v === "object" && v !== null`: plain objects, arrays, and the Map, Set, Date and bytes markers.
fn is_js_object(v: &Value) -> bool {
    match v {
        Value::Array(_) => true,
        Value::Object(_) => {
            !(js::is_undefined(v)
                || js::as_number(v).is_some()
                || js::string_units(v).is_some()
                || is_bigint(v))
        }
        _ => false,
    }
}

/// `Object.keys(v)` with the values: Map, Set and Date have none, bytes their indexes.
fn own_entries(v: &Value) -> Vec<(String, Value)> {
    if let Some(Value::Array(bytes)) = marker(v, "$bytes").or_else(|| marker(v, "$buffer")) {
        return bytes
            .iter()
            .enumerate()
            .map(|(i, b)| (i.to_string(), b.clone()))
            .collect();
    }
    if ["$map", "$set", "$date"]
        .iter()
        .any(|k| marker(v, k).is_some())
    {
        return Vec::new();
    }
    v.as_object()
        .map(|o| o.iter().map(|(k, x)| (k.clone(), x.clone())).collect())
        .unwrap_or_default()
}

/// `a === b`: objects are never the same object, as every wire value is a fresh copy.
fn strict_equal(a: &Value, b: &Value) -> bool {
    if let (Some(x), Some(y)) = (js::as_number(a), js::as_number(b)) {
        return x == y;
    }
    if let (Some(x), Some(y)) = (js::string_units(a), js::string_units(b)) {
        return x == y;
    }
    if let (Some(x), Some(y)) = (marker(a, "$bigint"), marker(b, "$bigint")) {
        return x == y;
    }
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        _ => js::is_undefined(a) && js::is_undefined(b),
    }
}

/// `String(v)` of a primitive or an array, as `ToPrimitive` reads it.
fn to_js_string(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Array(items) => items.iter().map(to_js_string).collect::<Vec<_>>().join(","),
        Value::String(s) => s.clone(),
        Value::Bool(b) => b.to_string(),
        _ if js::is_undefined(v) => String::new(),
        _ => js::as_number(v).map_or_else(|| "[object Object]".into(), js::number_to_string),
    }
}

/// JS `Number(v)` for the values a bound can hold. shortcut: no hex, octal or binary strings; add them if a schema
/// writes a bound as one.
fn to_number(v: &Value) -> f64 {
    match v {
        Value::Null => 0.0,
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::Array(_) => to_number(&Value::String(to_js_string(v))),
        Value::String(s) => match s.trim() {
            "" => 0.0,
            t if t.trim_start_matches(['+', '-']) == "Infinity" => {
                if t.starts_with('-') {
                    f64::NEG_INFINITY
                } else {
                    f64::INFINITY
                }
            }
            t if t
                .chars()
                .any(|c| c.is_ascii_alphabetic() && !matches!(c, 'e' | 'E')) =>
            {
                f64::NAN
            }
            t => t.parse().unwrap_or(f64::NAN),
        },
        _ => js::as_number(v).unwrap_or(f64::NAN),
    }
}

/// JS `BigInt(v)` for a bigint, an integer number, a boolean or a decimal string.
fn to_bigint(v: &Value) -> Result<BigInt, String> {
    if let Some(Value::String(s)) = marker(v, "$bigint") {
        return s
            .parse()
            .map_err(|_| format!("SyntaxError: Cannot convert {s} to a BigInt"));
    }
    match v {
        Value::Bool(b) => Ok(BigInt::from(u8::from(*b))),
        Value::Array(_) => to_bigint(&Value::String(to_js_string(v))),
        Value::String(s) if s.trim().is_empty() => Ok(BigInt::zero()),
        Value::String(s) => s
            .trim()
            .parse()
            .map_err(|_| format!("SyntaxError: Cannot convert {s} to a BigInt")),
        _ => js::as_number(v)
            .and_then(BigInt::from_f64)
            .ok_or_else(|| format!("TypeError: Cannot convert {v} to a BigInt")),
    }
}

fn is_integer(x: f64) -> bool {
    x.is_finite() && x.trunc() == x
}

/// Port of `ALWAYS` (`packages/schema/src/checks.ts:7`).
pub fn always() -> Result<Value, String> {
    Ok(json!(true))
}

/// Port of `NEVER` (`packages/schema/src/checks.ts:8`).
pub fn never() -> Result<Value, String> {
    Ok(json!(false))
}

/// Port of `IS_ARRAY` (`packages/schema/src/checks.ts:14`).
pub fn is_array(v: Value) -> Result<Value, String> {
    Ok(json!(v.is_array()))
}

/// Port of `IS_OBJECT` (`packages/schema/src/checks.ts:18`): `isObject`, with bytes arriving as their marker.
pub fn is_object(v: Value) -> Result<Value, String> {
    Ok(json!(is_js_object(&v) && !v.is_array() && !is_bytes(&v)))
}

/// Port of `typeMask` (`packages/schema/src/checks.ts:191`).
pub fn type_mask(types: Value) -> Result<f64, String> {
    const BITS: [&str; 10] = [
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
    // `for...of`: a string iterates characters (never a type name), a Set its values.
    let types = match (&types, marker(&types, "$set")) {
        (Value::Array(items), _) | (_, Some(Value::Array(items))) => items.clone(),
        _ if js::string_units(&types).is_some() => Vec::new(),
        _ => return Err("TypeError: types is not iterable".into()),
    };
    let mask = types
        .iter()
        .filter_map(|t| BITS.iter().position(|b| Some(*b) == t.as_str()))
        .fold(0u32, |mask, bit| mask | (1 << bit));
    Ok(f64::from(mask))
}

/// Port of `codePoints` (`packages/schema/src/checks.ts:234`).
pub fn code_points(s: Value) -> Result<f64, String> {
    match js::string_units(&s) {
        Some(units) => Ok(char::decode_utf16(units).count() as f64),
        None if s.is_null() || js::is_undefined(&s) => {
            Err("TypeError: Cannot read properties of null (reading 'length')".into())
        }
        // `length` of a non-string is undefined (no loop) or, for an array, `charCodeAt` is not a function.
        None if s.as_array().is_some_and(|a| !a.is_empty()) => {
            Err("TypeError: s.charCodeAt is not a function".into())
        }
        None => Ok(0.0),
    }
}

/// `decimal(x)`: `|x|` as an integer coefficient and a power of ten, read from its JS string.
fn decimal(x: f64) -> Result<(BigInt, i64), String> {
    let text = js::number_to_string(x.abs());
    let (mantissa, exponent) = text.split_once('e').unwrap_or((&text, "0"));
    let fraction = mantissa.find('.').map_or(0, |p| mantissa.len() - p - 1);
    let coefficient = mantissa
        .replacen('.', "", 1)
        .parse()
        .map_err(|_| format!("SyntaxError: Cannot convert {mantissa} to a BigInt"))?;
    let exponent: i64 = exponent.trim_start_matches('+').parse().unwrap_or(0);
    // INFALLIBLE: a JS number string has at most 21 digits after its point.
    Ok((coefficient, exponent - fraction as i64))
}

/// Port of `isMultiple` (`packages/schema/src/checks.ts:313`).
pub fn is_multiple(v: Value, d: Value) -> Result<bool, String> {
    if is_bigint(&v) || is_bigint(&d) {
        let fractional = |x: &Value| js::as_number(x).is_some_and(|n| !is_integer(n));
        if fractional(&v) || fractional(&d) {
            return Ok(false);
        }
        let divisor = to_bigint(&d)?;
        return Ok(!divisor.is_zero() && (to_bigint(&v)? % divisor).is_zero());
    }
    let (v, d) = (to_number(&v), to_number(&d));
    let q = v / d;
    if is_integer(q) {
        return Ok(true);
    }
    if !q.is_finite() {
        return Ok(v % d == 0.0);
    }
    let ((vc, ve), (dc, de)) = (decimal(v)?, decimal(d)?);
    let ten = |e: i64| num_traits::pow(BigInt::from(10), e.unsigned_abs() as usize);
    Ok(if ve >= de {
        (vc * ten(ve - de) % dc).is_zero()
    } else {
        (vc % (dc * ten(de - ve))).is_zero()
    })
}

/// Port of `uniqueCheck` (`packages/schema/src/checks.ts:513`): `v` is read as an array-like, as JS reads it.
pub fn unique_check(v: Value) -> Result<bool, String> {
    let list: Vec<Value> = if let Value::Array(items) = v {
        items
    } else if let Some(units) = js::string_units(&v) {
        units.iter().map(|u| js::utf16_string(&[*u])).collect()
    } else if v.is_null() || js::is_undefined(&v) {
        let what = if v.is_null() { "null" } else { "undefined" };
        return Err(format!(
            "TypeError: Cannot read properties of {what} (reading 'length')"
        ));
    } else {
        let entries = own_entries(&v);
        let get = |k: &str| {
            entries
                .iter()
                .find(|(key, _)| key == k)
                .map(|(_, x)| x.clone())
        };
        let length = if is_bytes(&v) {
            entries.len() as f64
        } else {
            get("length").map_or(f64::NAN, |l| to_number(&l))
        };
        (0..)
            .take_while(|&i| f64::from(i) < length)
            .map(|i: u32| get(&i.to_string()).unwrap_or_else(js::undefined))
            .collect()
    };
    Ok(!(1..list.len()).any(|i| (0..i).any(|j| equal(&list[i], &list[j]))))
}

fn equal(a: &Value, b: &Value) -> bool {
    if strict_equal(a, b) {
        return true;
    }
    if !is_js_object(a) || !is_js_object(b) {
        return false;
    }
    match (a, b) {
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| equal(p, q))
        }
        (Value::Array(_), _) | (_, Value::Array(_)) => false,
        _ => {
            let (x, y) = (own_entries(a), own_entries(b));
            x.len() == y.len()
                && x.iter().all(|(k, p)| {
                    y.iter()
                        .find(|(key, _)| key == k)
                        .is_some_and(|(_, q)| equal(p, q))
                })
        }
    }
}

/// Port of `deepEqual` (`packages/schema/src/checks.ts:580`).
pub fn deep_equal(a: Value, b: Value) -> Result<bool, String> {
    Ok(equal(&a, &b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multiples_are_exact_for_decimals() {
        assert!(is_multiple(json!(0.0075), json!(0.0001)).unwrap());
        assert!(!is_multiple(json!(10), json!(3)).unwrap());
        assert!(is_multiple(json!(1e-7), json!(1e-8)).unwrap());
        assert!(is_multiple(json!({"$bigint": "10"}), json!(5)).unwrap());
        assert!(!is_multiple(json!({"$bigint": "10"}), json!({"$bigint": "0"})).unwrap());
        assert!(!is_multiple(json!({"$bigint": "10"}), json!(0.5)).unwrap());
    }

    #[test]
    fn equality_ignores_key_order() {
        assert!(deep_equal(json!({"a": 1, "b": [1]}), json!({"b": [1], "a": 1})).unwrap());
        assert!(!deep_equal(json!({"$num": "NaN"}), json!({"$num": "NaN"})).unwrap());
        assert!(deep_equal(json!({"$map": [[1, 2]]}), json!({"$set": []})).unwrap());
        assert!(!unique_check(json!([0, {"$num": "-0"}])).unwrap());
        assert!(!unique_check(json!("aba")).unwrap());
        assert!(unique_check(json!(5)).unwrap());
        assert!(unique_check(Value::Null).is_err());
        assert_eq!(code_points(json!({"$utf16": [55296, 97]})).unwrap(), 2.0);
        assert!(is_multiple(json!([]), json!(3)).unwrap());
        assert_eq!(type_mask(json!(["number", "integer", 5])).unwrap(), 6.0);
    }
}
