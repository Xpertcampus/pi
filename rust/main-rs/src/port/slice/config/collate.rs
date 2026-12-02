//! JS `String.prototype.localeCompare` and `Number.prototype.toFixed`, as far as the CLI needs them.

use std::cmp::Ordering;

/// Printable ASCII in ICU root collation order (`en-US`, what node uses for `C`, `POSIX` and
/// `en_*` locales). Letters share a primary weight across case.
const ROOT_ORDER: &str = " _-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$0123456789abcdefghijklmnopqrstuvwxyz";

fn primary(c: char) -> Option<usize> {
    ROOT_ORDER.find(c.to_ascii_lowercase())
}

/// `a.localeCompare(b)` under ICU root collation, for printable ASCII only: `None` for any other
/// character, whose weights this port does not carry.
pub fn locale_compare(a: &str, b: &str) -> Option<Ordering> {
    let pa: Vec<usize> = a.chars().map(primary).collect::<Option<_>>()?;
    let pb: Vec<usize> = b.chars().map(primary).collect::<Option<_>>()?;
    // Primary level first, then the tertiary level, where lowercase sorts before uppercase.
    Some(pa.cmp(&pb).then_with(|| {
        let case = |s: &str| {
            s.chars()
                .map(|c| c.is_ascii_uppercase())
                .collect::<Vec<_>>()
        };
        case(a).cmp(&case(b))
    }))
}

/// `x.toFixed(digits)` for finite `x` below 1e21: the exact binary value rounded, ties away from zero.
pub fn to_fixed(x: f64, digits: usize) -> String {
    // Rust rounds exact ties to even; JS picks the larger magnitude. 80 digits show any tie of a
    // double this size exactly.
    let exact = format!("{:.80}", x.abs());
    let frac = exact.split_once('.').map_or("", |(_, f)| f);
    let tie =
        frac.as_bytes().get(digits) == Some(&b'5') && frac[digits + 1..].bytes().all(|b| b == b'0');
    if tie {
        let up = x.abs() + 0.5 * 10f64.powi(-(digits as i32));
        return format!("{}{up:.digits$}", if x < 0.0 { "-" } else { "" });
    }
    format!("{x:.digits$}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_node_locale_compare() {
        // Pairs and results recorded with `a.localeCompare(b)` in node 26 (locale en-US).
        let cases: Vec<(String, String, i32)> =
            serde_json::from_str(include_str!("testdata/locale-compare.json")).unwrap();
        for (a, b, want) in cases {
            let got = locale_compare(&a, &b).unwrap() as i32;
            assert_eq!(got, want, "{a:?} vs {b:?}");
        }
        assert_eq!(locale_compare("é", "e"), None);
    }

    #[test]
    fn to_fixed_rounds_like_js() {
        assert_eq!(to_fixed(16.384, 1), "16.4");
        assert_eq!(to_fixed(1.25, 1), "1.3");
        assert_eq!(to_fixed(1.35, 1), "1.4");
        assert_eq!(to_fixed(2.45, 1), "2.5");
        assert_eq!(to_fixed(0.05, 1), "0.1");
        assert_eq!(to_fixed(1.15, 1), "1.1");
        assert_eq!(to_fixed(0.25, 1), "0.3");
        assert_eq!(to_fixed(128.0, 1), "128.0");
    }
}
