//! The Rust port of `packages/tui/src/oklab.ts`: Oklab and OKHSL <-> sRGB, after Björn
//! Ottosson's reference implementation (https://bottosson.github.io/posts/colorpicker/),
//! Copyright (c) 2021 Björn Ottosson, MIT license.

#![forbid(unsafe_code)]
#![expect(
    clippy::excessive_precision,
    reason = "constants copied digit for digit from the reference implementations"
)]

use crate::js;
use serde_json::{Value, json};

type Vector = [f64; 3];
type Matrix = [Vector; 3];

fn multiply(m: &Matrix, [x, y, z]: Vector) -> Vector {
    m.map(|row| row[0] * x + row[1] * y + row[2] * z)
}

const LINEAR_SRGB_TO_LMS: Matrix = [
    [0.4122214694707629, 0.5363325372617349, 0.0514459932675022],
    [0.2119034958178251, 0.6806995506452344, 0.1073969535369405],
    [0.0883024591900564, 0.2817188391361215, 0.6299787016738222],
];
const LMS_TO_LAB: Matrix = [
    [0.210454268309314, 0.793617774702305, -0.0040720430116193],
    [1.9779985324311684, -2.42859224204858, 0.450593709617411],
    [0.0259040424655478, 0.7827717124575296, -0.8086757549230774],
];
const LAB_TO_LMS: Matrix = [
    [1.0, 0.3963377773761749, 0.2158037573099136],
    [1.0, -0.1055613458156586, -0.0638541728258133],
    [1.0, -0.0894841775298119, -1.2914855480194092],
];
const LMS_TO_LINEAR_SRGB: Matrix = [
    [4.0767416360759583, -3.3077115392580629, 0.2309699031821043],
    [-1.2684379732850315, 2.6097573492876882, -0.341319376002657],
    [-0.0041960761386756, -0.7034186179359362, 1.7076146940746117],
];
/// Per sRGB channel: the (a, b) half-plane where it clips first, and the max-saturation fit there.
const SATURATION_FIT: [([f64; 2], [f64; 5]); 3] = [
    (
        [-1.8817031, -0.80936501],
        [1.19086277, 1.76576728, 0.59662641, 0.75515197, 0.56771245],
    ),
    (
        [1.8144408, -1.19445267],
        [0.73956515, -0.45954404, 0.08285427, 0.12541073, -0.14503204],
    ),
    (
        [0.13110758, 1.81333971],
        [1.35733652, -0.00915799, -1.1513021, -0.50559606, 0.00692167],
    ),
];
const K1: f64 = 0.206;
const K2: f64 = 0.03;
const K3: f64 = (1.0 + K1) / (1.0 + K2);

/// JS `Math.max` of two numbers: NaN wins, and +0 beats -0.
fn js_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == b {
        if a.is_sign_positive() { a } else { b }
    } else {
        a.max(b)
    }
}

/// JS `Math.min` of two numbers: NaN wins, and -0 beats +0.
fn js_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == b {
        if a.is_sign_negative() { a } else { b }
    } else {
        a.min(b)
    }
}

/// JS `Math.hypot(x, y)` as V8 computes it: scaled by the larger magnitude, Kahan-summed.
fn js_hypot(x: f64, y: f64) -> f64 {
    let (x, y) = (x.abs(), y.abs());
    if x.is_infinite() || y.is_infinite() {
        return f64::INFINITY;
    }
    if x.is_nan() || y.is_nan() {
        return f64::NAN;
    }
    let max = x.max(y);
    if max == 0.0 {
        return 0.0;
    }
    let (mut sum, mut compensation) = (0.0, 0.0);
    for value in [x, y] {
        let n = value / max;
        let summand = n * n - compensation;
        let preliminary = sum + summand;
        compensation = (preliminary - sum) - summand;
        sum = preliminary;
    }
    sum.sqrt() * max
}

/// JS `Math.cbrt` as V8 computes it (FreeBSD's `s_cbrt.c`); the `libm` crate and the platform
/// `cbrt` round some results differently.
fn js_cbrt(x: f64) -> f64 {
    const B1: u32 = 715094163;
    const B2: u32 = 696219795;
    const P0: f64 = 1.87595182427177009643;
    const P1: f64 = -1.88497979543377169875;
    const P2: f64 = 1.621429720105354466140;
    const P3: f64 = -0.758397934778766047437;
    const P4: f64 = 0.145996192886612446982;

    let bits = x.to_bits();
    let (mut hx, low) = ((bits >> 32) as u32, bits as u32);
    let sign = hx & 0x8000_0000;
    hx ^= sign;
    if hx >= 0x7ff0_0000 {
        return x + x;
    }
    let words = |high: u32| f64::from_bits(u64::from(high) << 32);
    let mut t = if hx < 0x0010_0000 {
        if hx | low == 0 {
            return x;
        }
        let scaled = words(0x4350_0000) * x;
        let high = (scaled.to_bits() >> 32) as u32;
        words(sign | ((high & 0x7fff_ffff) / 3 + B2))
    } else {
        words(sign | (hx / 3 + B1))
    };
    let r = (t * t) * (t / x);
    t *= (P0 + r * (P1 + r * P2)) + ((r * r) * r) * (P3 + r * P4);
    t = f64::from_bits((t.to_bits().wrapping_add(0x8000_0000)) & 0xffff_ffff_c000_0000);
    let s = t * t;
    let r = x / s;
    let w = t + t;
    let r = (r - t) / (w + r);
    t + t * r
}

/// JS `x ** 2`: V8 multiplies, where the platform `pow` can round differently. Other
/// exponents go through `powf`, the platform `pow` that V8 calls too.
fn square(x: f64) -> f64 {
    x * x
}

/// `a * b + c` as clang compiles it inside V8's C++ math: fused on arm64, where it contracts
/// multiply-adds, and two roundings on x86-64, whose baseline has no FMA.
fn contract(a: f64, b: f64, c: f64) -> f64 {
    if cfg!(target_arch = "aarch64") {
        a.mul_add(b, c)
    } else {
        a * b + c
    }
}

/// JS `Math.atan` for finite x >= 0 as V8 computes it (fdlibm `s_atan.c`, multiply-adds contracted).
fn js_atan(x: f64) -> f64 {
    const ATANHI: [f64; 4] = [
        4.63647609000806093515e-01,
        std::f64::consts::FRAC_PI_4,
        9.82793723247329054082e-01,
        std::f64::consts::FRAC_PI_2,
    ];
    const ATANLO: [f64; 4] = [
        2.26987774529616870924e-17,
        3.06161699786838301793e-17,
        1.39033110312309984516e-17,
        6.12323399573676603587e-17,
    ];
    const AT: [f64; 11] = [
        3.33333333333329318027e-01,
        -1.99999999998764832476e-01,
        1.42857142725034663711e-01,
        -1.11111104054623557880e-01,
        9.09088713343650656196e-02,
        -7.69187620504482999495e-02,
        6.66107313738753120669e-02,
        -5.83357013379057348645e-02,
        4.97687799461593236017e-02,
        -3.65315727442169155270e-02,
        1.62858201153657823623e-02,
    ];
    let ix = ((x.to_bits() >> 32) as u32) & 0x7fff_ffff;
    if !(0x3e40_0000..0x4410_0000).contains(&ix) {
        return libm::atan(x); // |x| >= 2^66 or < 2^-27: constant or x itself, no polynomial
    }
    let (x, id) = if ix < 0x3fdc_0000 {
        (x, None)
    } else {
        if ix < 0x3fe6_0000 {
            (contract(2.0, x, -1.0) / (2.0 + x), Some(0))
        } else if ix < 0x3ff3_0000 {
            ((x - 1.0) / (x + 1.0), Some(1))
        } else if ix < 0x4003_8000 {
            ((x - 1.5) / contract(1.5, x, 1.0), Some(2))
        } else {
            (-1.0 / x, Some(3))
        }
    };
    let z = x * x;
    let w = z * z;
    let poly = |coefficients: &[f64]| {
        coefficients
            .iter()
            .rev()
            .copied()
            .reduce(|acc, c| contract(w, acc, c))
            .unwrap_or(0.0)
    };
    let s1 = z * poly(&[AT[0], AT[2], AT[4], AT[6], AT[8], AT[10]]);
    let s2 = w * poly(&[AT[1], AT[3], AT[5], AT[7], AT[9]]);
    let Some(id) = id else {
        return contract(-x, s1 + s2, x);
    };
    ATANHI[id] - (contract(x, s1 + s2, -ATANLO[id]) - x)
}

/// JS `Math.atan2` as V8 computes it (fdlibm `e_atan2.c`). The `libm` crate is the same
/// fdlibm code without contraction; it handles the cases that return a constant.
fn js_atan2(y: f64, x: f64) -> f64 {
    const PI: f64 = std::f64::consts::PI;
    const PI_LO: f64 = 1.2246467991473531772E-16;
    let high = |v: f64| ((v.to_bits() >> 32) as u32 & 0x7fff_ffff) as i32;
    let k = (high(y) - high(x)) >> 20;
    if !y.is_finite() || !x.is_finite() || y == 0.0 || x == 0.0 || !(-60..=60).contains(&k) {
        return libm::atan2(y, x);
    }
    let z = js_atan((y / x).abs());
    match (y.is_sign_negative(), x.is_sign_negative()) {
        (false, false) => z,
        (true, false) => -z,
        (false, true) => PI - (z - PI_LO),
        (true, true) => (z - PI_LO) - PI,
    }
}

/// Port of `oklabToOkhslLightness` (`packages/tui/src/oklab.ts:72`).
pub fn oklab_to_okhsl_lightness(x: f64) -> Result<f64, String> {
    Ok(0.5 * (K3 * x - K1 + (square(K3 * x - K1) + 4.0 * K2 * K3 * x).sqrt()))
}

fn okhsl_to_oklab_lightness(x: f64) -> f64 {
    (x * x + K1 * x) / (K3 * (x + K2))
}

fn linear_to_srgb(value: f64) -> f64 {
    if value > 0.0031308 {
        1.055 * value.powf(1.0 / 2.4) - 0.055
    } else {
        12.92 * value
    }
}

fn srgb_to_linear(value: f64) -> f64 {
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

fn to_linear_srgb(lab: Vector) -> Vector {
    multiply(
        &LMS_TO_LINEAR_SRGB,
        multiply(&LAB_TO_LMS, lab).map(|v| v.powf(3.0)),
    )
}

/// JS `Number(value)` for the element values callers pass.
fn to_number(value: &Value) -> f64 {
    match value {
        Value::Null => 0.0,
        Value::Bool(b) => f64::from(u8::from(*b)),
        // shortcut: only plain decimal strings convert (no hex, `Infinity`); callers pass numbers.
        Value::String(s) if s.trim().is_empty() => 0.0,
        Value::String(s) if s.trim().bytes().all(|b| b"0123456789.eE+-".contains(&b)) => {
            s.trim().parse().unwrap_or(f64::NAN)
        }
        other => js::as_number(other).unwrap_or(f64::NAN),
    }
}

/// `[x, y, z] = value` with JS's iteration errors and missing elements as NaN.
fn destructure_vector(value: &Value) -> Result<Vector, String> {
    let items: Vec<f64> = match value {
        Value::Array(items) => items.iter().map(to_number).collect(),
        Value::String(s) => s
            .chars()
            .map(|c| to_number(&Value::String(c.into())))
            .collect(),
        Value::Null => {
            return Err("TypeError: object null is not iterable (cannot read property Symbol(Symbol.iterator))".into());
        }
        Value::Bool(b) => {
            return Err(format!(
                "TypeError: boolean {b} is not iterable (cannot read property Symbol(Symbol.iterator))"
            ));
        }
        Value::Number(_) => {
            let n = js::number_to_string(to_number(value));
            return Err(format!(
                "TypeError: number {n} is not iterable (cannot read property Symbol(Symbol.iterator))"
            ));
        }
        Value::Object(_) => {
            return Err(
                "TypeError: object is not iterable (cannot read property Symbol(Symbol.iterator))"
                    .into(),
            );
        }
    };
    Ok(std::array::from_fn(|i| {
        items.get(i).copied().unwrap_or(f64::NAN)
    }))
}

fn vector_value(v: Vector) -> Value {
    Value::Array(v.map(js::number).to_vec())
}

/// Port of `oklabToLinearSrgb` (`packages/tui/src/oklab.ts:84`).
pub fn oklab_to_linear_srgb(lab: Value) -> Result<Value, String> {
    Ok(vector_value(to_linear_srgb(destructure_vector(&lab)?)))
}

fn linear_srgb_to_oklab(rgb: Vector) -> Vector {
    multiply(&LMS_TO_LAB, multiply(&LINEAR_SRGB_TO_LMS, rgb).map(js_cbrt))
}

/// `{ r, g, b } = value`, each as a number (NaN when missing).
fn destructure_rgb(value: &Value) -> Result<Vector, String> {
    if value.is_null() {
        return Err(
            "TypeError: Cannot destructure property 'r' of 'object null' as it is null.".into(),
        );
    }
    let field = |key: &str| {
        value
            .as_object()
            .filter(|o| !o.contains_key("$num"))
            .and_then(|o| o.get(key))
            .map_or(f64::NAN, to_number)
    };
    Ok([field("r"), field("g"), field("b")])
}

fn rgb_to_oklab_vector(rgb: Vector) -> Vector {
    linear_srgb_to_oklab(rgb.map(|c| srgb_to_linear(c / 255.0)))
}

/// Port of `rgbToOklab` (`packages/tui/src/oklab.ts:94`).
pub fn rgb_to_oklab(arg0: Value) -> Result<Value, String> {
    Ok(vector_value(rgb_to_oklab_vector(destructure_rgb(&arg0)?)))
}

fn to_channel(value: f64) -> f64 {
    js::math_round(js_min(1.0, js_max(0.0, linear_to_srgb(value))) * 255.0)
}

fn rgb_value([r, g, b]: Vector) -> Value {
    json!({ "r": js::number(r), "g": js::number(g), "b": js::number(b) })
}

/// Port of `linearSrgbToRgb` (`packages/tui/src/oklab.ts:99`).
pub fn linear_srgb_to_rgb(linear: Value) -> Result<Value, String> {
    let Value::Array(items) = &linear else {
        if linear.is_null() {
            return Err("TypeError: Cannot read properties of null (reading 'map')".into());
        }
        return Err(
            "TypeError: linear.map is not a function or its return value is not iterable".into(),
        );
    };
    let channel = |i: usize| {
        items
            .get(i)
            .map_or_else(js::undefined, |v| js::number(to_channel(to_number(v))))
    };
    Ok(json!({ "r": channel(0), "g": channel(1), "b": channel(2) }))
}

fn lms_slopes(a: f64, b: f64) -> Vector {
    LAB_TO_LMS.map(|row| row[1] * a + row[2] * b)
}

/// Largest saturation (C/L) inside sRGB for hue (a, b): polynomial fit plus one Halley step.
fn max_saturation(a: f64, b: f64) -> f64 {
    let channel = (0..3)
        .find(|&i| {
            let [x, y] = SATURATION_FIT[i].0;
            i == 2 || x * a + y * b > 1.0
        })
        .unwrap_or(2);
    let [k0, k1, k2, k3, k4] = SATURATION_FIT[channel].1;
    let weights = LMS_TO_LINEAR_SRGB[channel];
    let saturation = k0 + k1 * a + k2 * b + k3 * a * a + k4 * a * b;

    let slopes = lms_slopes(a, b);
    let base = slopes.map(|k| 1.0 + saturation * k);
    let dot = |values: Vector| (0..3).fold(0.0, |sum, i| sum + weights[i] * values[i]);
    let f = dot(base.map(|v| v.powf(3.0)));
    let f1 = dot(std::array::from_fn(|i| 3.0 * slopes[i] * square(base[i])));
    let f2 = dot(std::array::from_fn(|i| 6.0 * square(slopes[i]) * base[i]));
    saturation - (f * f1) / (f1 * f1 - 0.5 * f * f2)
}

fn cusp(a: f64, b: f64) -> (f64, f64) {
    let saturation = max_saturation(a, b);
    let [r, g, bl] = to_linear_srgb([1.0, saturation * a, saturation * b]);
    let lightness = js_cbrt(1.0 / js_max(js_max(r, g), bl));
    (lightness, lightness * saturation)
}

/// Chroma where the constant-lightness line at `lightness` leaves the sRGB gamut.
fn max_chroma(a: f64, b: f64, lightness: f64, (cusp_l, cusp_c): (f64, f64)) -> f64 {
    if lightness <= cusp_l {
        return (cusp_c * lightness) / cusp_l;
    }
    let t = (cusp_c * (lightness - 1.0)) / (cusp_l - 1.0);
    let slopes = lms_slopes(a, b);
    let lms = slopes.map(|k| lightness + t * k);
    let cubes = lms.map(|v| v.powf(3.0));
    let first: Vector = std::array::from_fn(|i| 3.0 * slopes[i] * square(lms[i]));
    let second: Vector = std::array::from_fn(|i| 6.0 * square(slopes[i]) * lms[i]);
    let dot = |row: Vector, v: Vector| row[0] * v[0] + row[1] * v[1] + row[2] * v[2];
    let steps = LMS_TO_LINEAR_SRGB.map(|row| {
        let f = dot(row, cubes) - 1.0;
        let f1 = dot(row, first);
        let f2 = dot(row, second);
        let u = f1 / (f1 * f1 - 0.5 * f * f2);
        if u >= 0.0 { -f * u } else { f64::MAX }
    });
    t + js_min(js_min(steps[0], steps[1]), steps[2])
}

/// OKHSL's chroma reference points at lightness L and hue (a, b): [c0, cMid, cMax].
#[expect(non_snake_case, reason = "keeps the reference implementation's names")]
fn chroma_stops(L: f64, a: f64, b: f64) -> Vector {
    let peak = cusp(a, b);
    let c_max = max_chroma(a, b, L, peak);
    let k = c_max / js_min(L * (peak.1 / peak.0), (1.0 - L) * (peak.1 / (1.0 - peak.0)));
    let mid_s = 0.11516993
        + 1.0
            / (7.4477897
                + 4.1590124 * b
                + a * (-2.19557347
                    + 1.75198401 * b
                    + a * (-2.13704948 - 10.02301043 * b
                        + a * (-4.24894561 + 5.38770819 * b + 4.69891013 * a))));
    let mid_t = 0.11239642
        + 1.0
            / (1.6132032 - 0.68124379 * b
                + a * (0.40370612
                    + 0.90148123 * b
                    + a * (-0.27087943
                        + 0.6122399 * b
                        + a * (0.00299215 - 0.45399568 * b - 0.14661872 * a))));
    let c_mid = 0.9
        * k
        * (1.0 / (1.0 / (L * mid_s).powf(4.0) + 1.0 / ((1.0 - L) * mid_t).powf(4.0)))
            .sqrt()
            .sqrt();
    let c0 = (1.0 / (1.0 / square(L * 0.4) + 1.0 / square((1.0 - L) * 0.8))).sqrt();
    [c0, c_mid, c_max]
}

/// Port of `okhslToRgb` (`packages/tui/src/oklab.ts:187`).
#[expect(non_snake_case, reason = "keeps the reference implementation's names")]
pub fn okhsl_to_rgb(hue: f64, saturation: f64, lightness: f64) -> Result<Value, String> {
    let L = okhsl_to_oklab_lightness(lightness);
    let mut lab = [L, 0.0, 0.0];
    if L > 0.0 && L < 1.0 && saturation > 0.0 {
        let angle = (2.0 * std::f64::consts::PI * (((hue % 360.0) + 360.0) % 360.0)) / 360.0;
        let (a, b) = (angle.cos(), angle.sin());
        let [c0, c_mid, c_max] = chroma_stops(L, a, b);
        let chroma = if saturation < 0.8 {
            let t = 1.25 * saturation;
            let k1 = 0.8 * c0;
            (t * k1) / (1.0 - (1.0 - k1 / c_mid) * t)
        } else {
            let t = 5.0 * (saturation - 0.8);
            let k1 = (0.2 * square(c_mid) * square(1.25)) / c0;
            c_mid + (t * k1) / (1.0 - (1.0 - k1 / (c_max - c_mid)) * t)
        };
        lab = [L, chroma * a, chroma * b];
    }
    Ok(rgb_value(to_linear_srgb(lab).map(to_channel)))
}

/// Port of `rgbToOkhsl` (`packages/tui/src/oklab.ts:215`).
#[expect(non_snake_case, reason = "keeps the reference implementation's names")]
pub fn rgb_to_okhsl(rgb: Value) -> Result<Value, String> {
    let [L, lab_a, lab_b] = rgb_to_oklab_vector(destructure_rgb(&rgb)?);
    let chroma = js_hypot(lab_a, lab_b);
    let lightness = oklab_to_okhsl_lightness(L)?;
    if chroma < 1e-9 || lightness <= 0.0 || lightness >= 1.0 {
        return Ok(json!({ "h": 0, "s": 0, "l": js::number(lightness) }));
    }
    let hue = ((js_atan2(lab_b, lab_a) * 180.0) / std::f64::consts::PI + 360.0) % 360.0;
    let [c0, c_mid, c_max] = chroma_stops(L, lab_a / chroma, lab_b / chroma);
    let saturation = if chroma < c_mid {
        let k1 = 0.8 * c0;
        0.8 * (chroma / (k1 + (1.0 - k1 / c_mid) * chroma))
    } else {
        let k1 = (0.2 * square(c_mid) * square(1.25)) / c0;
        let offset = chroma - c_mid;
        0.8 + 0.2 * (offset / (k1 + (1.0 - k1 / (c_max - c_mid)) * offset))
    };
    let s = js_min(1.0, js_max(0.0, saturation));
    Ok(json!({ "h": js::number(hue), "s": js::number(s), "l": js::number(lightness) }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn white_and_black() {
        let white = rgb_to_okhsl(json!({"r": 255, "g": 255, "b": 255})).unwrap();
        assert_eq!(white["s"], 0);
        assert_eq!(
            okhsl_to_rgb(0.0, 0.0, 1.0).unwrap(),
            json!({"r": 255, "g": 255, "b": 255})
        );
        assert_eq!(
            okhsl_to_rgb(120.0, 1.0, 0.0).unwrap(),
            json!({"r": 0, "g": 0, "b": 0})
        );
    }

    #[test]
    fn round_trips_a_color() {
        let hsl = rgb_to_okhsl(json!({"r": 200, "g": 64, "b": 17})).unwrap();
        let back = okhsl_to_rgb(
            hsl["h"].as_f64().unwrap(),
            hsl["s"].as_f64().unwrap(),
            hsl["l"].as_f64().unwrap(),
        )
        .unwrap();
        assert_eq!(back, json!({"r": 200, "g": 64, "b": 17}));
    }

    #[test]
    fn atan2_matches_fdlibm_shape() {
        // Values recorded from Node on arm64; x86-64 Node rounds without FMA.
        assert_eq!(js_atan2(1.0, 1.0), std::f64::consts::FRAC_PI_4);
        assert_eq!(js_atan2(0.0, -1.0), std::f64::consts::PI);
        assert!(js_atan2(f64::NAN, 1.0).is_nan());
        assert!((js_atan2(-0.5, -0.2) - (-0.5f64).atan2(-0.2)).abs() < 1e-15);
    }

    #[test]
    fn js_math_edges() {
        assert!(js_max(f64::NAN, 1.0).is_nan());
        assert!(js_min(-0.0, 0.0).is_sign_negative());
        assert_eq!(js_hypot(3.0, 4.0), 5.0);
        assert!(oklab_to_linear_srgb(Value::Null).is_err());
        assert_eq!(linear_srgb_to_rgb(json!([])).unwrap()["r"], js::undefined());
    }
}
