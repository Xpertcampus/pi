//! The Rust port of `packages/tui/src/colors.ts`: color values, parsing, conversion, mixing and
//! ANSI styling. The Oklab and OKHSL math below is shared with oklab-rs (`oklab.ts`), copied
//! until the lift folds the crates together.

#![forbid(unsafe_code)]
#![expect(
    clippy::excessive_precision,
    reason = "constants copied digit for digit from the reference implementations"
)]

use crate::js;
use regex::Regex;
use serde_json::{Value, json};
use std::sync::LazyLock;

// ---- shared with oklab-rs (`packages/tui/src/oklab.ts`) ----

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

pub fn oklab_to_okhsl_lightness(x: f64) -> f64 {
    0.5 * (K3 * x - K1 + (square(K3 * x - K1) + 4.0 * K2 * K3 * x).sqrt())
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

fn linear_srgb_to_oklab(rgb: Vector) -> Vector {
    multiply(&LMS_TO_LAB, multiply(&LINEAR_SRGB_TO_LMS, rgb).map(js_cbrt))
}

fn rgb_to_oklab_vector(rgb: Vector) -> Vector {
    linear_srgb_to_oklab(rgb.map(|c| srgb_to_linear(c / 255.0)))
}

fn to_channel(value: f64) -> f64 {
    js::math_round(js_min(1.0, js_max(0.0, linear_to_srgb(value))) * 255.0)
}

fn rgb_value([r, g, b]: Vector) -> Value {
    json!({ "r": js::number(r), "g": js::number(g), "b": js::number(b) })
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

/// `okhslToRgb` (`oklab.ts:187`).
#[expect(non_snake_case, reason = "keeps the reference implementation's names")]
fn okhsl_to_rgb(hue: f64, saturation: f64, lightness: f64) -> Vector {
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
    to_linear_srgb(lab).map(to_channel)
}

/// `rgbToOkhsl` (`oklab.ts:215`).
#[expect(non_snake_case, reason = "keeps the reference implementation's names")]
fn rgb_to_okhsl(rgb: Vector) -> Value {
    let [L, lab_a, lab_b] = rgb_to_oklab_vector(rgb);
    let chroma = js_hypot(lab_a, lab_b);
    let lightness = oklab_to_okhsl_lightness(L);
    if chroma < 1e-9 || lightness <= 0.0 || lightness >= 1.0 {
        return json!({ "h": 0, "s": 0, "l": js::number(lightness) });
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
    json!({ "h": js::number(hue), "s": js::number(s), "l": js::number(lightness) })
}

// ---- colors.ts ----

fn require_finite(value: f64, name: &str) -> Result<(), String> {
    if value.is_finite() {
        Ok(())
    } else {
        Err(format!("{name} must be finite"))
    }
}

/// Port of `indexedColor` (`packages/tui/src/colors.ts:62`).
pub fn indexed_color(index: f64) -> Result<Value, String> {
    if !index.is_finite() || index.trunc() != index || !(0.0..=255.0).contains(&index) {
        let shown = js::number_to_string(index);
        return Err(format!(
            "ANSI color index must be an integer from 0 to 255: {shown}"
        ));
    }
    Ok(json!({ "kind": "indexed", "index": js::number(index) }))
}

/// Port of `rgbColor` (`packages/tui/src/colors.ts:69`).
pub fn rgb_color(red: f64, green: f64, blue: f64) -> Result<Value, String> {
    for (name, value) in [("r", red), ("g", green), ("b", blue)] {
        require_finite(value, name)?;
        if !(0.0..=255.0).contains(&value) {
            let shown = js::number_to_string(value);
            return Err(format!("{name} must be between 0 and 255: {shown}"));
        }
    }
    Ok(
        json!({ "kind": "rgb", "r": js::number(red), "g": js::number(green), "b": js::number(blue) }),
    )
}

/// Port of `oklchColor` (`packages/tui/src/colors.ts:81`).
pub fn oklch_color(l: f64, c: f64, h: f64) -> Result<Value, String> {
    require_finite(l, "l")?;
    require_finite(c, "c")?;
    require_finite(h, "h")?;
    if !(0.0..=1.0).contains(&l) {
        return Err(format!(
            "l must be between 0 and 1: {}",
            js::number_to_string(l)
        ));
    }
    if c < 0.0 {
        return Err(format!(
            "c must not be negative: {}",
            js::number_to_string(c)
        ));
    }
    let hue = ((h % 360.0) + 360.0) % 360.0;
    Ok(json!({ "kind": "oklch", "l": js::number(l), "c": js::number(c), "h": js::number(hue) }))
}

// JS `\s`, ASCII `\d` and ASCII-only `i` (no `u` flag), spelled out: Rust's classes and case
// folding are Unicode (`ſ` would match `s`, U+0085 would count as a space).
const SPACE: &str = r"[\t\n\x0B\x0C\r \u{A0}\u{1680}\u{2000}-\u{200A}\u{2028}\u{2029}\u{202F}\u{205F}\u{3000}\u{FEFF}]";
const NUMBER: &str = r"([+-]?(?:[0-9]+(?:\.[0-9]*)?|\.[0-9]+)(?:[eE][+-]?[0-9]+)?)";
const DEG: &str = "(?:[dD][eE][gG])?";

static OKLCH_PATTERN: LazyLock<Regex> = LazyLock::new(|| {
    let s = SPACE;
    let pattern =
        format!(r"^[oO][kK][lL][cC][hH]\({s}*{NUMBER}(%)?{s}+{NUMBER}{s}+{NUMBER}{DEG}{s}*\)$");
    // INFALLIBLE: a constant pattern.
    Regex::new(&pattern).unwrap()
});
static OKHSL_PATTERN: LazyLock<Regex> = LazyLock::new(|| {
    let s = SPACE;
    let pattern =
        format!(r"^[oO][kK][hH][sS][lL]\({s}*{NUMBER}{DEG}{s}+{NUMBER}(%)?{s}+{NUMBER}(%)?{s}*\)$");
    // INFALLIBLE: a constant pattern.
    Regex::new(&pattern).unwrap()
});

/// Port of `okhslColor` (`packages/tui/src/colors.ts:107`).
pub fn okhsl_color(h: f64, s: f64, l: f64) -> Result<Value, String> {
    require_finite(h, "h")?;
    require_finite(s, "s")?;
    require_finite(l, "l")?;
    if !(0.0..=1.0).contains(&s) {
        return Err(format!(
            "s must be between 0 and 1: {}",
            js::number_to_string(s)
        ));
    }
    if !(0.0..=1.0).contains(&l) {
        return Err(format!(
            "l must be between 0 and 1: {}",
            js::number_to_string(l)
        ));
    }
    let [r, g, b] = okhsl_to_rgb(h, s, l);
    rgb_color(r, g, b)
}

/// Port of `colorToOkhsl` (`packages/tui/src/colors.ts:117`).
pub fn color_to_okhsl(color: Value) -> Result<Value, String> {
    Ok(rgb_to_okhsl(destructure(&rgb_of(&color)?)?))
}

/// JS `String(value)` for a non-number argument.
fn js_string(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Array(items) => items
            .iter()
            .map(|v| match v {
                Value::Null => String::new(),
                v if js::is_undefined(v) => String::new(),
                v => js_string(v),
            })
            .collect::<Vec<_>>()
            .join(","),
        v if js::is_undefined(v) => "undefined".into(),
        v => js::as_number(v).map_or_else(|| "[object Object]".into(), js::number_to_string),
    }
}

/// JS `Number.parseFloat` of text the patterns matched (always a valid decimal).
fn parse_float(text: &str) -> f64 {
    text.parse().unwrap_or(f64::NAN)
}

/// Port of `parseColor` (`packages/tui/src/colors.ts:121`).
pub fn parse_color(value: Value) -> Result<Value, String> {
    if let Some(index) = js::as_number(&value) {
        return indexed_color(index);
    }
    let text = js_string(&value);
    if let Some(digits) = text.strip_prefix('#')
        && matches!(digits.len(), 3 | 6)
        && digits.bytes().all(|b| b.is_ascii_hexdigit())
    {
        let digits: String = if digits.len() == 3 {
            digits.chars().flat_map(|d| [d, d]).collect()
        } else {
            digits.into()
        };
        let channel = |i: usize| f64::from(u8::from_str_radix(&digits[i..i + 2], 16).unwrap_or(0));
        return rgb_color(channel(0), channel(2), channel(4));
    }
    let percent = |m: Option<regex::Match>| if m.is_some() { 100.0 } else { 1.0 };
    if let Some(m) = OKLCH_PATTERN.captures(&text) {
        let lightness = parse_float(&m[1]) / percent(m.get(2));
        return oklch_color(lightness, parse_float(&m[3]), parse_float(&m[4]));
    }
    if let Some(m) = OKHSL_PATTERN.captures(&text) {
        let saturation = parse_float(&m[2]) / percent(m.get(3));
        let lightness = parse_float(&m[4]) / percent(m.get(5));
        return okhsl_color(parse_float(&m[1]), saturation, lightness);
    }
    Err(format!("Invalid color value: {text}"))
}

const BASIC_COLORS: [Vector; 16] = [
    [0.0, 0.0, 0.0],
    [128.0, 0.0, 0.0],
    [0.0, 128.0, 0.0],
    [128.0, 128.0, 0.0],
    [0.0, 0.0, 128.0],
    [128.0, 0.0, 128.0],
    [0.0, 128.0, 128.0],
    [192.0, 192.0, 192.0],
    [128.0, 128.0, 128.0],
    [255.0, 0.0, 0.0],
    [0.0, 255.0, 0.0],
    [255.0, 255.0, 0.0],
    [0.0, 0.0, 255.0],
    [255.0, 0.0, 255.0],
    [0.0, 255.0, 255.0],
    [255.0, 255.0, 255.0],
];
const CUBE_VALUES: [f64; 6] = [0.0, 95.0, 135.0, 175.0, 215.0, 255.0];

/// `values[index]` for a JS number index: `undefined` unless it is an integer in range.
fn lookup<T: Copy>(values: &[T], index: f64) -> Option<T> {
    (index.trunc() == index && index >= 0.0)
        .then(|| values.get(index as usize).copied())
        .flatten()
}

fn indexed_to_rgb(index: f64) -> Value {
    if index < 16.0 {
        // `{ ...BASIC_COLORS[index] }`: no keys at all for an index outside the table.
        return lookup(&BASIC_COLORS, index).map_or_else(|| json!({}), rgb_value);
    }
    if index < 232.0 {
        let cube = index - 16.0;
        let at = |i: f64| lookup(&CUBE_VALUES, i).map_or_else(js::undefined, js::number);
        return json!({
            "r": at((cube / 36.0).floor()),
            "g": at(((cube % 36.0) / 6.0).floor()),
            "b": at(cube % 6.0),
        });
    }
    let gray = 8.0 + (index - 232.0) * 10.0;
    rgb_value([gray; 3])
}

fn is_in_srgb_gamut(linear: Vector) -> bool {
    let epsilon = 1e-7;
    linear.iter().all(|&c| c >= -epsilon && c <= 1.0 + epsilon)
}

fn oklch_to_rgb([l, c, h]: Vector) -> Vector {
    // Gamut mapping keeps the hue fixed, so its direction is computed once and scaled by chroma.
    let radians = (h * std::f64::consts::PI) / 180.0;
    let (cos, sin) = (radians.cos(), radians.sin());
    let at_chroma = |chroma: f64| to_linear_srgb([l, chroma * cos, chroma * sin]);

    let direct = at_chroma(c);
    if is_in_srgb_gamut(direct) {
        return direct.map(to_channel);
    }
    // Reduce chroma until the color fits; the achromatic color is the fallback.
    let mut linear = at_chroma(0.0);
    let (mut low, mut high) = (0.0, c);
    for _ in 0..20 {
        let chroma = (low + high) / 2.0;
        let candidate = at_chroma(chroma);
        if is_in_srgb_gamut(candidate) {
            low = chroma;
            linear = candidate;
        } else {
            high = chroma;
        }
    }
    linear.map(to_channel)
}

/// `color.kind`, with JS's error for `null` and `undefined`.
fn kind(color: &Value) -> Result<Option<&str>, String> {
    if color.is_null() || js::is_undefined(color) {
        let what = if color.is_null() { "null" } else { "undefined" };
        return Err(format!(
            "TypeError: Cannot read properties of {what} (reading 'kind')"
        ));
    }
    Ok(color.get("kind").and_then(Value::as_str))
}

/// `color[key]` as a JS number (`undefined` reads as NaN).
fn field(color: &Value, key: &str) -> f64 {
    color.get(key).map_or(f64::NAN, to_number)
}

fn channels(color: &Value, keys: [&str; 3]) -> Vector {
    keys.map(|key| field(color, key))
}

/// `colorToRgb(color)`; `None` is the `undefined` an unknown kind falls through to.
fn rgb_of(color: &Value) -> Result<Option<Value>, String> {
    let copy = |key: &str| color.get(key).cloned().unwrap_or_else(js::undefined);
    Ok(match kind(color)? {
        Some("indexed") => Some(indexed_to_rgb(field(color, "index"))),
        Some("rgb") => Some(json!({ "r": copy("r"), "g": copy("g"), "b": copy("b") })),
        Some("oklch") => Some(rgb_value(oklch_to_rgb(channels(color, ["l", "c", "h"])))),
        _ => None,
    })
}

/// `const { r, g, b } = rgb` on what `colorToRgb` returned.
fn destructure(rgb: &Option<Value>) -> Result<Vector, String> {
    let rgb = rgb
        .as_ref()
        .ok_or("TypeError: Cannot destructure property 'r' of 'undefined' as it is undefined.")?;
    Ok(channels(rgb, ["r", "g", "b"]))
}

/// `rgb.r` and friends on what `colorToRgb` returned.
fn read_rgb(rgb: &Option<Value>) -> Result<Vector, String> {
    destructure(rgb)
        .map_err(|_| "TypeError: Cannot read properties of undefined (reading 'r')".into())
}

/// Port of `colorToRgb` (`packages/tui/src/colors.ts:218`).
pub fn color_to_rgb(color: Value) -> Result<Value, String> {
    Ok(rgb_of(&color)?.unwrap_or_else(js::undefined))
}

fn oklch_channels(color: &Value) -> Result<Vector, String> {
    if kind(color)? == Some("oklch") {
        return Ok(channels(color, ["l", "c", "h"]));
    }
    let [l, a, b] = rgb_to_oklab_vector(destructure(&rgb_of(color)?)?);
    let hue = ((js_atan2(b, a) * 180.0) / std::f64::consts::PI + 360.0) % 360.0;
    Ok([l, js_hypot(a, b), hue])
}

/// Port of `colorToOklch` (`packages/tui/src/colors.ts:229`).
pub fn color_to_oklch(color: Value) -> Result<Value, String> {
    if kind(&color)? == Some("oklch") {
        let copy = |key: &str| color.get(key).cloned().unwrap_or_else(js::undefined);
        return Ok(json!({ "l": copy("l"), "c": copy("c"), "h": copy("h") }));
    }
    let [l, c, h] = oklch_channels(&color)?;
    Ok(json!({ "l": js::number(l), "c": js::number(c), "h": js::number(h) }))
}

/// JS `Math.round(value).toString(16)`.
fn hex_channel(value: f64) -> String {
    let n = js::math_round(value);
    if !n.is_finite() {
        return js::number_to_string(n);
    }
    let sign = if n < 0.0 { "-" } else { "" };
    let n = n.abs();
    let digits = if n < 18_446_744_073_709_551_616.0 {
        format!("{:x}", n as u64)
    } else {
        // An integer this large is mantissa * 2^exp: shift the remainder of exp / 4 into the
        // mantissa, then each 4 bits of exp is one trailing hex zero.
        let bits = n.to_bits();
        let mantissa = (bits & ((1 << 52) - 1)) | (1 << 52);
        let exp = ((bits >> 52) & 0x7ff) as usize - 1075;
        format!("{:x}{}", mantissa << (exp % 4), "0".repeat(exp / 4))
    };
    format!("{:0>2}", format!("{sign}{digits}"))
}

/// Port of `colorToHex` (`packages/tui/src/colors.ts:235`).
pub fn color_to_hex(color: Value) -> Result<String, String> {
    let [r, g, b] = destructure(&rgb_of(&color)?)?;
    Ok(format!(
        "#{}{}{}",
        hex_channel(r),
        hex_channel(g),
        hex_channel(b)
    ))
}

/// Port of `mixColors` (`packages/tui/src/colors.ts:241`).
pub fn mix_colors(
    first: Value,
    second: Value,
    amount: f64,
    space: Option<String>,
) -> Result<Value, String> {
    require_finite(amount, "amount")?;
    if !(0.0..=1.0).contains(&amount) {
        return Err(format!(
            "amount must be between 0 and 1: {}",
            js::number_to_string(amount)
        ));
    }
    let lerp = |a: f64, b: f64| a + (b - a) * amount;
    if space.as_deref() == Some("srgb") {
        let a = read_rgb(&rgb_of(&first)?)?;
        let b = read_rgb(&rgb_of(&second)?)?;
        return rgb_color(lerp(a[0], b[0]), lerp(a[1], b[1]), lerp(a[2], b[2]));
    }
    let a = oklch_channels(&first)?;
    let b = oklch_channels(&second)?;
    let first_hue = if a[1] < 1e-7 { b[2] } else { a[2] };
    let second_hue = if b[1] < 1e-7 { first_hue } else { b[2] };
    let hue_delta = ((second_hue - first_hue + 540.0) % 360.0) - 180.0;
    oklch_color(
        lerp(a[0], b[0]),
        lerp(a[1], b[1]),
        first_hue + hue_delta * amount,
    )
}

fn find_closest(values: impl Iterator<Item = f64>, target: f64) -> usize {
    let (mut closest_index, mut closest_distance) = (0, f64::INFINITY);
    for (index, value) in values.enumerate() {
        let distance = (target - value).abs();
        if distance < closest_distance {
            closest_index = index;
            closest_distance = distance;
        }
    }
    closest_index
}

fn color_distance(first: Vector, second: Vector) -> f64 {
    let [dr, dg, db] = std::array::from_fn(|i| first[i] - second[i]);
    dr * dr * 0.299 + dg * dg * 0.587 + db * db * 0.114
}

fn gray_value(offset: usize) -> f64 {
    8.0 + offset as f64 * 10.0
}

fn rgb_to_ansi256(color: Vector) -> usize {
    let [r, g, b] = color.map(|c| find_closest(CUBE_VALUES.into_iter(), c));
    let cube_color = [CUBE_VALUES[r], CUBE_VALUES[g], CUBE_VALUES[b]];
    let cube_index = 16 + 36 * r + 6 * g + b;

    let gray = js::math_round(0.299 * color[0] + 0.587 * color[1] + 0.114 * color[2]);
    let gray_offset = find_closest((0..24).map(gray_value), gray);
    let spread =
        js_max(js_max(color[0], color[1]), color[2]) - js_min(js_min(color[0], color[1]), color[2]);
    if spread < 10.0
        && color_distance(color, [gray_value(gray_offset); 3]) < color_distance(color, cube_color)
    {
        return 232 + gray_offset;
    }
    cube_index
}

fn color_ansi(color: &Value, mode: &str, background: bool) -> Result<String, String> {
    let layer = if background { 48 } else { 38 };
    if kind(color)? == Some("indexed") {
        let index = color
            .get("index")
            .filter(|v| !js::is_undefined(v))
            .map_or_else(
                || "undefined".into(),
                |v| js::number_to_string(to_number(v)),
            );
        return Ok(format!("\x1b[{layer};5;{index}m"));
    }
    let rgb = read_rgb(&rgb_of(color)?)?;
    if mode == "truecolor" {
        let [r, g, b] = rgb.map(|c| js::number_to_string(js::math_round(c)));
        return Ok(format!("\x1b[{layer};2;{r};{g};{b}m"));
    }
    Ok(format!("\x1b[{layer};5;{}m", rgb_to_ansi256(rgb)))
}

/// Port of `foregroundAnsi` (`packages/tui/src/colors.ts:309`).
pub fn foreground_ansi(color: Value, mode: String) -> Result<String, String> {
    color_ansi(&color, &mode, false)
}

/// Port of `backgroundAnsi` (`packages/tui/src/colors.ts:313`).
pub fn background_ansi(color: Value, mode: String) -> Result<String, String> {
    color_ansi(&color, &mode, true)
}

/// JS truthiness.
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|n| n != 0.0),
        Value::String(s) => !s.is_empty(),
        v if js::is_undefined(v) => false,
        v => js::as_number(v).is_none_or(|n| n != 0.0 && !n.is_nan()),
    }
}

/// `options[key]`, with JS's error for `null` and `undefined` options.
fn option<'a>(options: &'a Value, key: &str) -> Result<Option<&'a Value>, String> {
    if options.is_null() || js::is_undefined(options) {
        let what = if options.is_null() {
            "null"
        } else {
            "undefined"
        };
        return Err(format!(
            "TypeError: Cannot read properties of {what} (reading '{key}')"
        ));
    }
    // A string's `bold` is the method `String.prototype.bold`, which is truthy.
    if options.is_string() && key == "bold" {
        return Ok(Some(options));
    }
    Ok(options
        .as_object()
        .and_then(|o| o.get(key))
        .filter(|v| truthy(v)))
}

/// Port of `styleText` (`packages/tui/src/colors.ts:317`).
pub fn style_text(text: String, options: Value, mode: String) -> Result<String, String> {
    let fg = option(&options, "fg")?
        .map(|fg| color_ansi(fg, &mode, false))
        .transpose()?;
    let bg = option(&options, "bg")?
        .map(|bg| color_ansi(bg, &mode, true))
        .transpose()?;
    style_text_with_ansi(text, fg, bg, options)
}

/// Port of `styleTextWithAnsi` (`packages/tui/src/colors.ts:330`).
pub fn style_text_with_ansi(
    text: String,
    fg_ansi: Option<String>,
    bg_ansi: Option<String>,
    options: Value,
) -> Result<String, String> {
    // Resets are prepended so they close in reverse order of the opening sequences.
    let mut prefix = String::new();
    let mut suffix = String::new();
    if let Some(fg) = fg_ansi.filter(|s| !s.is_empty()) {
        prefix += &fg;
        suffix = "\x1b[39m".into();
    }
    if let Some(bg) = bg_ansi.filter(|s| !s.is_empty()) {
        prefix += &bg;
        suffix.insert_str(0, "\x1b[49m");
    }
    let bold = option(&options, "bold")?.is_some();
    let dim = option(&options, "dim")?.is_some();
    if bold {
        prefix += "\x1b[1m";
    }
    if dim {
        prefix += "\x1b[2m";
    }
    if bold || dim {
        suffix.insert_str(0, "\x1b[22m");
    }
    for (key, code) in [
        ("italic", 3),
        ("underline", 4),
        ("inverse", 7),
        ("strikethrough", 9),
    ] {
        if option(&options, key)?.is_some() {
            prefix += &format!("\x1b[{code}m");
            suffix.insert_str(0, &format!("\x1b[2{code}m"));
        }
    }
    Ok(format!("{prefix}{text}{suffix}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hex_oklch_and_okhsl() {
        assert_eq!(
            parse_color(json!("#abc")).unwrap(),
            json!({"kind": "rgb", "r": 170, "g": 187, "b": 204})
        );
        assert_eq!(
            parse_color(json!("oklch(62% 0.1 200)")).unwrap(),
            json!({"kind": "oklch", "l": 0.62, "c": 0.1, "h": 200})
        );
        assert_eq!(
            parse_color(json!("OKHSL(29.23deg 100% 56.8%)")).unwrap(),
            json!({"kind": "rgb", "r": 255, "g": 0, "b": 0})
        );
        assert!(parse_color(json!("ok\u{17f}l(30 50% 50%)")).is_err());
        assert!(parse_color(json!("oklch(50%\u{85}0.1 20)")).is_err());
        assert!(parse_color(json!("oklch(50%\u{feff}0.1 20)")).is_ok());
        assert_eq!(parse_float("+.5"), 0.5);
        assert_eq!(parse_float("5."), 5.0);
    }

    #[test]
    fn hex_of_large_and_odd_values() {
        assert_eq!(hex_channel(-0.4), "00");
        assert_eq!(hex_channel(-1.0), "-1");
        assert_eq!(hex_channel(f64::NAN), "NaN");
        assert_eq!(hex_channel(9007199254740992.0), "20000000000000");
        assert_eq!(hex_channel(1e21), "3635c9adc5dea00000");
    }

    #[test]
    fn styles_and_maps_to_256_colors() {
        let styled = style_text(
            "Ready".into(),
            json!({"fg": {"kind": "rgb", "r": 18, "g": 52, "b": 86}, "bg": {"kind": "indexed", "index": 9}, "bold": true, "italic": true}),
            "truecolor".into(),
        )
        .unwrap();
        assert_eq!(
            styled,
            "\x1b[38;2;18;52;86m\x1b[48;5;9m\x1b[1m\x1b[3mReady\x1b[23m\x1b[22m\x1b[49m\x1b[39m"
        );
        assert_eq!(rgb_to_ansi256([128.0, 128.0, 128.0]), 244);
        assert_eq!(rgb_to_ansi256([f64::NAN, 0.0, 0.0]), 16);
        assert_eq!(indexed_to_rgb(1.5), json!({}));
        assert!(color_to_hex(json!({"kind": "bogus"})).is_err());
    }
}
