//! The Rust port of `packages/tui/src/terminal-image.ts`.
//!
//! Only the pure exports live here; the ones that read or write module state (capabilities cache,
//! cell dimensions, kitty image registry), read the environment or use `Math.random` stay in TS.

#![forbid(unsafe_code)]

use crate::{js, utf16};
use serde_json::Value;
use std::sync::LazyLock;

const KITTY_PREFIX: &str = "\x1b_G";
// recorded-literal: the original spells it "\x1b]1337;File=" (terminal-image.ts:220); gate reads `\x1b` as text
const ITERM2_PREFIX: &str = "\x1b]1337;File=";

static KITTY_SEQ: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"\x1b_G[^\x1b]*\x1b\\").expect("valid regex"));
static ITERM2_SEQ: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"(?:\x1b\[[0-9]+A)?\x1b\]1337;File=[^\x07]*\x07").expect("valid regex")
});

/// JS `obj.key`: `None` is `undefined`; reading from `null` or `undefined` throws.
fn prop<'a>(obj: &'a Value, key: &str) -> Result<Option<&'a Value>, String> {
    let of = if obj.is_null() {
        "null"
    } else if js::is_undefined(obj) {
        "undefined"
    } else {
        return Ok(obj.get(key).filter(|v| !js::is_undefined(v)));
    };
    Err(format!(
        "TypeError: Cannot read properties of {of} (reading '{key}')"
    ))
}

/// Options object with a `= {}` default: `undefined` reads as empty.
fn opt_prop<'a>(obj: &'a Value, key: &str) -> Result<Option<&'a Value>, String> {
    if js::is_undefined(obj) {
        Ok(None)
    } else {
        prop(obj, key)
    }
}

/// JS `ToNumber`. shortcut: objects and arrays read as NaN (`[5]` is 5 in JS), upgrade if callers pass them.
fn to_number(v: Option<&Value>) -> f64 {
    match v {
        None => f64::NAN,
        Some(Value::Null) => 0.0,
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        Some(Value::String(s)) => {
            let t = s.trim();
            if t.is_empty() {
                0.0
            } else {
                t.parse().unwrap_or(f64::NAN)
            }
        }
        Some(v) => js::as_number(v).unwrap_or(f64::NAN),
    }
}

fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => !s.is_empty(),
        Some(v) => js::as_number(v).is_none_or(|n| n != 0.0 && !n.is_nan()),
    }
}

/// JS template-literal `${v}`.
fn to_js_string(v: Option<&Value>) -> String {
    match v {
        None => "undefined".into(),
        Some(Value::Null) => "null".into(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a
            .iter()
            .map(|x| match x {
                Value::Null => String::new(),
                x if js::is_undefined(x) => String::new(),
                x => to_js_string(Some(x)),
            })
            .collect::<Vec<_>>()
            .join(","),
        Some(v) => js::as_number(v).map_or_else(|| "[object Object]".into(), js::number_to_string),
    }
}

fn js_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == b {
        if a.is_sign_positive() { a } else { b }
    } else {
        a.max(b)
    }
}

fn js_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == b {
        if a.is_sign_negative() { a } else { b }
    } else {
        a.min(b)
    }
}

/// Node's `Buffer.from(s, "base64")`: each UTF-16 unit is read by its low byte, `=` ends the
/// data, characters outside both base64 alphabets are skipped.
fn decode_base64(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() / 4 * 3 + 3);
    let (mut acc, mut bits) = (0u32, 0u32);
    for unit in s.encode_utf16() {
        let c = unit.to_le_bytes()[0];
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            _ => continue,
        };
        acc = (acc << 6 | u32::from(v)) & 0xffff;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    out
}

/// Node's `Buffer.byteLength(s, "base64")`.
fn base64_byte_length(s: &str) -> usize {
    let u = utf16::units(s);
    let mut n = u.len();
    for _ in 0..2 {
        if n > 0 && u[n - 1] == u16::from(b'=') {
            n -= 1;
        }
    }
    n * 3 / 4
}

fn base64_encode(data: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, b)| n | u32::from(*b) << (16 - 8 * i));
        for i in 0..4 {
            out.push(if i <= chunk.len() {
                char::from(A[(n >> (18 - 6 * i) & 63) as usize])
            } else {
                '='
            });
        }
    }
    out
}

fn dims(width: f64, height: f64) -> Value {
    serde_json::json!({ "widthPx": js::number(width), "heightPx": js::number(height) })
}

/// Port of `isImageLine` (`packages/tui/src/terminal-image.ts:222`).
pub fn is_image_line(line: String) -> Result<bool, String> {
    Ok(line.contains(KITTY_PREFIX) || line.contains(ITERM2_PREFIX))
}

/// Port of `stripImageSequences` (`packages/tui/src/terminal-image.ts:276`).
pub fn strip_image_sequences(line: String) -> Result<String, String> {
    let line = KITTY_SEQ.replace_all(&line, "");
    Ok(ITERM2_SEQ.replace_all(&line, "").into_owned())
}

/// Port of `encodeKitty` (`packages/tui/src/terminal-image.ts:291`).
pub fn encode_kitty(base64_data: String, options: Value) -> Result<Value, String> {
    const CHUNK_SIZE: usize = 4096;
    let mut params = vec!["a=T".to_string(), "f=100".into(), "q=2".into()];
    if opt_prop(&options, "moveCursor")? == Some(&Value::Bool(false)) {
        params.push("C=1".into());
    }
    for (key, name) in [("columns", "c"), ("rows", "r"), ("imageId", "i")] {
        let v = opt_prop(&options, key)?;
        if truthy(v) {
            params.push(format!("{name}={}", to_js_string(v)));
        }
    }
    let params = params.join(",");
    let data = utf16::units(&base64_data);
    if data.len() <= CHUNK_SIZE {
        return Ok(Value::String(format!("\x1b_G{params};{base64_data}\x1b\\")));
    }
    let mut out: Vec<u16> = Vec::with_capacity(data.len() + data.len() / CHUNK_SIZE * 16 + 64);
    for (i, chunk) in data.chunks(CHUNK_SIZE).enumerate() {
        let head = if i == 0 {
            format!("\x1b_G{params},m=1;")
        } else if (i + 1) * CHUNK_SIZE >= data.len() {
            "\x1b_Gm=0;".into()
        } else {
            "\x1b_Gm=1;".into()
        };
        out.extend(head.encode_utf16());
        out.extend_from_slice(chunk);
        out.extend("\x1b\\".encode_utf16());
    }
    Ok(js::utf16_string(&out))
}

/// Port of `deleteKittyImage` (`packages/tui/src/terminal-image.ts:341`).
pub fn delete_kitty_image(image_id: f64) -> Result<String, String> {
    Ok(format!(
        "\x1b_Ga=d,d=I,i={},q=2\x1b\\",
        js::number_to_string(image_id)
    ))
}

/// Port of `deleteAllKittyImages` (`packages/tui/src/terminal-image.ts:349`).
pub fn delete_all_kitty_images() -> Result<String, String> {
    Ok(format!("{KITTY_PREFIX}a=d,d=A,q=2\x1b\\"))
}

/// Port of `deleteAllKittyPlacements` (`packages/tui/src/terminal-image.ts:354`).
pub fn delete_all_kitty_placements() -> Result<String, String> {
    Ok(format!("{KITTY_PREFIX}a=d,d=a,q=2\x1b\\"))
}

/// Port of `encodeITerm2` (`packages/tui/src/terminal-image.ts:358`).
pub fn encode_i_term2(base64_data: String, options: Value) -> Result<String, String> {
    let inline = opt_prop(&options, "inline")? != Some(&Value::Bool(false));
    let mut params = vec![
        format!("inline={}", u8::from(inline)),
        format!("size={}", base64_byte_length(&base64_data)),
    ];
    for key in ["width", "height"] {
        if let Some(v) = opt_prop(&options, key)? {
            params.push(format!("{key}={}", to_js_string(Some(v))));
        }
    }
    let name = opt_prop(&options, "name")?;
    if truthy(name) {
        let Some(Value::String(name)) = name else {
            return Err("TypeError: The first argument must be of type string".into());
        };
        params.push(format!("name={}", base64_encode(name.as_bytes())));
    }
    if opt_prop(&options, "preserveAspectRatio")? == Some(&Value::Bool(false)) {
        params.push("preserveAspectRatio=0".into());
    }
    Ok(format!(
        "\x1b]1337;File={}:{base64_data}\x07",
        params.join(";")
    ))
}

fn choose_less_distorted_cell_count(upper: f64, ideal: f64) -> f64 {
    if upper <= 1.0 {
        return upper;
    }
    let lower = upper - 1.0;
    let upper_distortion = js_max(upper / ideal, ideal / upper);
    let lower_distortion = js_max(lower / ideal, ideal / lower);
    if lower_distortion < upper_distortion {
        lower
    } else {
        upper
    }
}

fn cell_size(
    image: &Value,
    max_width_cells: f64,
    max_height_cells: Option<f64>,
    cell: &Value,
    optimize: bool,
) -> Result<(f64, f64), String> {
    let max_width = js_max(1.0, max_width_cells.floor());
    let max_height = max_height_cells.map(|h| js_max(1.0, h.floor()));
    let image_width = js_max(1.0, to_number(prop(image, "widthPx")?));
    let image_height = js_max(1.0, to_number(prop(image, "heightPx")?));
    let default_cell = serde_json::json!({ "widthPx": 9, "heightPx": 18 });
    let cell = if js::is_undefined(cell) {
        &default_cell
    } else {
        cell
    };
    let cell_w = to_number(prop(cell, "widthPx")?);
    let cell_h = to_number(prop(cell, "heightPx")?);
    let width_scale = (max_width * cell_w) / image_width;
    let height_scale = max_height.map_or(width_scale, |h| (h * cell_h) / image_height);
    let scale = js_min(width_scale, height_scale);
    let mut columns = js_max(
        1.0,
        js_min(max_width, (image_width * scale / cell_w).ceil()),
    );
    let mut rows = js_max(1.0, (image_height * scale / cell_h).ceil());
    if let Some(h) = max_height {
        rows = js_min(h, rows);
    }
    if optimize {
        if width_scale <= height_scale {
            let ideal = (columns * cell_w * image_height) / (image_width * cell_h);
            rows = choose_less_distorted_cell_count(rows, ideal);
        } else {
            let ideal = (rows * cell_h * image_width) / (image_height * cell_w);
            columns = choose_less_distorted_cell_count(columns, ideal);
        }
    }
    Ok((columns, rows))
}

/// Port of `calculateImageCellSize` (`packages/tui/src/terminal-image.ts:555`).
pub fn calculate_image_cell_size(
    image_dimensions: Value,
    max_width_cells: f64,
    max_height_cells: Value,
    cell_dimensions: Value,
    optimize_aspect_ratio: Option<bool>,
) -> Result<Value, String> {
    let max_height =
        (!js::is_undefined(&max_height_cells)).then(|| to_number(Some(&max_height_cells)));
    let (columns, rows) = cell_size(
        &image_dimensions,
        max_width_cells,
        max_height,
        &cell_dimensions,
        optimize_aspect_ratio.unwrap_or(false),
    )?;
    Ok(serde_json::json!({ "columns": js::number(columns), "rows": js::number(rows) }))
}

/// Port of `calculateImageRows` (`packages/tui/src/terminal-image.ts:595`).
pub fn calculate_image_rows(
    image_dimensions: Value,
    target_width_cells: f64,
    cell_dimensions: Value,
) -> Result<f64, String> {
    Ok(cell_size(
        &image_dimensions,
        target_width_cells,
        None,
        &cell_dimensions,
        false,
    )?
    .1)
}

/// Port of `getPngDimensions` (`packages/tui/src/terminal-image.ts:603`).
pub fn get_png_dimensions(base64_data: String) -> Result<Option<Value>, String> {
    let b = decode_base64(&base64_data);
    if b.len() < 24 || b[..4] != [0x89, 0x50, 0x4e, 0x47] {
        return Ok(None);
    }
    let be32 = |i: usize| f64::from(u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]));
    Ok(Some(dims(be32(16), be32(20))))
}

/// Port of `getJpegDimensions` (`packages/tui/src/terminal-image.ts:624`).
pub fn get_jpeg_dimensions(base64_data: String) -> Result<Option<Value>, String> {
    let b = decode_base64(&base64_data);
    if b.len() < 2 || b[0] != 0xff || b[1] != 0xd8 {
        return Ok(None);
    }
    let be16 = |i: usize| usize::from(u16::from_be_bytes([b[i], b[i + 1]]));
    let mut offset = 2;
    // offset < length - 9 on JS numbers
    while offset + 9 < b.len() {
        if b[offset] != 0xff {
            offset += 1;
            continue;
        }
        if (0xc0..=0xc2).contains(&b[offset + 1]) {
            return Ok(Some(dims(be16(offset + 7) as f64, be16(offset + 5) as f64)));
        }
        let length = be16(offset + 2);
        if length < 2 {
            return Ok(None);
        }
        offset += 2 + length;
    }
    Ok(None)
}

/// Port of `getGifDimensions` (`packages/tui/src/terminal-image.ts:667`).
pub fn get_gif_dimensions(base64_data: String) -> Result<Option<Value>, String> {
    let b = decode_base64(&base64_data);
    if b.len() < 10 || (&b[..6] != b"GIF87a" && &b[..6] != b"GIF89a") {
        return Ok(None);
    }
    let le16 = |i: usize| f64::from(u16::from_le_bytes([b[i], b[i + 1]]));
    Ok(Some(dims(le16(6), le16(8))))
}

/// Port of `getWebpDimensions` (`packages/tui/src/terminal-image.ts:689`).
pub fn get_webp_dimensions(base64_data: String) -> Result<Option<Value>, String> {
    let b = decode_base64(&base64_data);
    if b.len() < 30 || &b[..4] != b"RIFF" || &b[8..12] != b"WEBP" {
        return Ok(None);
    }
    let le16 = |i: usize| u32::from(u16::from_le_bytes([b[i], b[i + 1]]));
    let le24 = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], 0]);
    let (w, h) = match &b[12..16] {
        b"VP8 " => (le16(26) & 0x3fff, le16(28) & 0x3fff),
        b"VP8L" => {
            let bits = u32::from_le_bytes([b[21], b[22], b[23], b[24]]);
            ((bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1)
        }
        b"VP8X" => (le24(24) + 1, le24(27) + 1),
        _ => return Ok(None),
    };
    Ok(Some(dims(f64::from(w), f64::from(h))))
}

/// Port of `getImageDimensions` (`packages/tui/src/terminal-image.ts:728`).
pub fn get_image_dimensions(
    base64_data: String,
    mime_type: String,
) -> Result<Option<Value>, String> {
    match mime_type.as_str() {
        "image/png" => get_png_dimensions(base64_data),
        "image/jpeg" => get_jpeg_dimensions(base64_data),
        "image/gif" => get_gif_dimensions(base64_data),
        "image/webp" => get_webp_dimensions(base64_data),
        _ => Ok(None),
    }
}

/// Port of `hyperlink` (`packages/tui/src/terminal-image.ts:812`).
pub fn hyperlink(text: String, url: String) -> Result<String, String> {
    if url.encode_utf16().count() > 8192 {
        return Ok(text);
    }
    Ok(format!("\x1b]8;;{url}\x1b\\{text}\x1b]8;;\x1b\\"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_node() {
        assert_eq!(decode_base64("QU JD"), b"ABC");
        assert_eq!(decode_base64("QU-_"), [65, 79, 191]);
        assert_eq!(decode_base64("QUJD=QUJD"), b"ABC");
        assert_eq!(decode_base64("QUJ\u{1F600}D"), b"AB");
        assert_eq!(decode_base64("QU\u{141}\u{144}"), [65, 64, 3]);
        assert_eq!(base64_byte_length("QQ==="), 2);
        assert_eq!(base64_byte_length("QUJ\u{1F600}D"), 4);
        assert_eq!(base64_encode("über".as_bytes()), "w7xiZXI=");
    }

    #[test]
    fn jpeg_skips_app_segments() {
        let jpg = [
            0xff, 0xd8, 0xff, 0xe0, 0, 4, 0, 0, 0xff, 0xc2, 0, 17, 8, 0, 23, 0, 37, 3, 0, 0,
        ];
        let got = get_jpeg_dimensions(base64_encode(&jpg)).unwrap_or_default();
        assert_eq!(got, Some(dims(37.0, 23.0)));
    }

    #[test]
    fn cell_size_defaults() {
        let d = serde_json::json!({ "widthPx": 90, "heightPx": 36 });
        assert_eq!(calculate_image_rows(d, 10.0, js::undefined()), Ok(2.0));
    }
}
