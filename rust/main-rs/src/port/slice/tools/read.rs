//! Port of `core/tools/read.ts`, with `utils/mime.ts` and the pass-through part of
//! `utils/image-process.ts` / `image-resize-core.ts`.

use super::path_utils::{access, fs_error, resolve_read_path};
use super::truncate::{DEFAULT_MAX_BYTES, DEFAULT_MAX_LINES, format_size, truncate_head};
use super::{ToolContext, ToolOutcome, Unsupported};
use crate::js::number_to_string as num;
use base64::Engine;
use serde_json::{Value, json};
use std::io::Read;

pub fn execute(
    params: &Value,
    ctx: &ToolContext,
) -> Result<Result<ToolOutcome, String>, Unsupported> {
    let path = params["path"].as_str().unwrap_or_default();
    let offset = params.get("offset").and_then(Value::as_f64);
    let limit = params.get("limit").and_then(Value::as_f64);
    let absolute = match resolve_read_path(path, &ctx.cwd, &ctx.home()) {
        Ok(p) => p,
        Err(e) => return Ok(Err(e)),
    };
    if let Err(e) = access(&absolute, false) {
        return Ok(Err(fs_error(&e, "access", Some(&absolute))));
    }
    let mime = match detect_image_mime_type(&absolute) {
        Ok(m) => m,
        Err(e) => return Ok(Err(e)),
    };
    // shortcut: reads the whole file where TS streams the text and keeps only the shown lines;
    // stream it when files larger than memory must be readable.
    let bytes = match std::fs::read(&absolute) {
        Ok(b) => b,
        Err(e) => return Ok(Err(fs_error(&e, "read", None))),
    };
    match mime {
        Some(mime) => read_image(&bytes, mime, ctx).map(Ok),
        None => Ok(read_text(&bytes, path, offset, limit)),
    }
}

fn read_image(
    bytes: &[u8],
    mime: &'static str,
    ctx: &ToolContext,
) -> Result<ToolOutcome, Unsupported> {
    if mime == "image/bmp" {
        return Err(Unsupported("read: BMP images are converted to PNG".into()));
    }
    if ctx.auto_resize_images {
        let (w, h) = image_dimensions(bytes, mime)
            .ok_or_else(|| Unsupported("read: image dimensions unreadable".into()))?;
        let base64_size = bytes.len().div_ceil(3) * 4;
        if w > 2000 || h > 2000 || base64_size as f64 >= 4.5 * 1024.0 * 1024.0 {
            return Err(Unsupported("read: image needs resizing".into()));
        }
    }
    let data = base64::engine::general_purpose::STANDARD.encode(bytes);
    let note = format!("Read image file [{mime}]");
    let content = json!([
        {"type": "text", "text": note},
        {"type": "image", "data": data, "mimeType": mime},
    ]);
    let details = ctx
        .model_without_images
        .as_ref()
        .map(|id| json!({"imageUnsupportedByModel": id}));
    let structured = json!({"type": "image", "data": data, "mimeType": mime, "note": note});
    Ok(ToolOutcome::ok(content, details, Some(structured), false))
}

/// JS `Array.prototype.slice` bounds for a length and number arguments.
fn slice_bound(len: usize, x: f64) -> usize {
    let x = x.trunc();
    if x < 0.0 {
        (len as f64 + x).max(0.0) as usize
    } else {
        x.min(len as f64) as usize
    }
}

fn read_text(
    bytes: &[u8],
    path: &str,
    offset: Option<f64>,
    limit: Option<f64>,
) -> Result<ToolOutcome, String> {
    let text = String::from_utf8_lossy(bytes);
    let all_lines: Vec<&str> = text.split('\n').collect();
    let total_file_lines = all_lines.len() as f64;
    let start_line = match offset {
        Some(o) if o != 0.0 => (o - 1.0).max(0.0),
        _ => 0.0,
    };
    let start_display = start_line + 1.0;
    let end = limit.map(|l| (start_line + l).min(total_file_lines));
    let from = slice_bound(all_lines.len(), start_line);
    let to = end.map_or(all_lines.len(), |e| slice_bound(all_lines.len(), e));
    let selected = if from < to {
        all_lines[from..to].join("\n")
    } else {
        String::new()
    };
    let truncation = truncate_head(&selected, DEFAULT_MAX_LINES, DEFAULT_MAX_BYTES);
    if start_line >= total_file_lines {
        let shown = offset.map_or("undefined".to_string(), num);
        return Err(format!(
            "Offset {shown} is beyond end of file ({} lines total)",
            num(total_file_lines)
        ));
    }
    let user_limited = limit.map(|l| (start_line + l).min(total_file_lines) - start_line);
    let mut details = None;
    let output = if truncation.first_line_exceeds_limit {
        // TS measures `allLines[startLine]`, undefined for a fractional offset.
        let Some(first) = all_lines
            .get(start_line as usize)
            .filter(|_| start_line.fract() == 0.0)
        else {
            return Err("The \"string\" argument must be of type string or an instance of Buffer or ArrayBuffer. Received undefined".into());
        };
        let first_bytes = first.len() as u64;
        details = Some(json!({"truncation": truncation.to_json()}));
        format!(
            "[Line {d} is {}, exceeds {} limit. Use bash: sed -n '{d}p' {path} | head -c {DEFAULT_MAX_BYTES}]",
            format_size(first_bytes),
            format_size(DEFAULT_MAX_BYTES),
            d = num(start_display),
        )
    } else if truncation.truncated {
        let end_display = start_display + truncation.output_lines as f64 - 1.0;
        let next = end_display + 1.0;
        let notice = if truncation.truncated_by == Some(super::truncate::TruncatedBy::Lines) {
            format!(
                "\n\n[Showing lines {}-{} of {}. Use offset={} to continue.]",
                num(start_display),
                num(end_display),
                num(total_file_lines),
                num(next)
            )
        } else {
            format!(
                "\n\n[Showing lines {}-{} of {} ({} limit). Use offset={} to continue.]",
                num(start_display),
                num(end_display),
                num(total_file_lines),
                format_size(DEFAULT_MAX_BYTES),
                num(next)
            )
        };
        details = Some(json!({"truncation": truncation.to_json()}));
        format!("{}{notice}", truncation.content)
    } else if let Some(user) = user_limited.filter(|u| start_line + u < total_file_lines) {
        let remaining = total_file_lines - (start_line + user);
        let next = start_line + user + 1.0;
        format!(
            "{}\n\n[{} more lines in file. Use offset={} to continue.]",
            truncation.content,
            num(remaining),
            num(next)
        )
    } else {
        truncation.content
    };
    Ok(ToolOutcome::ok(
        super::text_content(output.clone()),
        details,
        Some(Value::String(output)),
        false,
    ))
}

const IMAGE_TYPE_SNIFF_BYTES: usize = 4100;
const PNG_SIGNATURE: [u8; 8] = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];

/// `detectSupportedImageMimeTypeFromFile`.
fn detect_image_mime_type(path: &str) -> Result<Option<&'static str>, String> {
    let mut file = std::fs::File::open(path).map_err(|e| fs_error(&e, "open", Some(path)))?;
    let mut buffer = Vec::with_capacity(IMAGE_TYPE_SNIFF_BYTES);
    (&mut file)
        .take(IMAGE_TYPE_SNIFF_BYTES as u64)
        .read_to_end(&mut buffer)
        .map_err(|e| fs_error(&e, "read", None))?;
    Ok(detect_supported_image_mime_type(&buffer))
}

fn starts_with_at(buffer: &[u8], offset: usize, bytes: &[u8]) -> bool {
    buffer.len() >= offset + bytes.len() && &buffer[offset..offset + bytes.len()] == bytes
}

fn u16le(b: &[u8], o: usize) -> u32 {
    u32::from(*b.get(o).unwrap_or(&0)) | (u32::from(*b.get(o + 1).unwrap_or(&0)) << 8)
}

fn u32le(b: &[u8], o: usize) -> u64 {
    (0..4)
        .map(|i| u64::from(*b.get(o + i).unwrap_or(&0)) << (8 * i))
        .sum()
}

fn u32be(b: &[u8], o: usize) -> u64 {
    (0..4)
        .map(|i| u64::from(*b.get(o + i).unwrap_or(&0)) << (8 * (3 - i)))
        .sum()
}

fn detect_supported_image_mime_type(buffer: &[u8]) -> Option<&'static str> {
    if starts_with_at(buffer, 0, &[0xff, 0xd8, 0xff]) {
        return if buffer.get(3) == Some(&0xf7) {
            None
        } else {
            Some("image/jpeg")
        };
    }
    if starts_with_at(buffer, 0, &PNG_SIGNATURE) {
        let is_png =
            buffer.len() >= 16 && u32be(buffer, 8) == 13 && starts_with_at(buffer, 12, b"IHDR");
        return (is_png && !is_animated_png(buffer)).then_some("image/png");
    }
    if starts_with_at(buffer, 0, b"GIF87a") || starts_with_at(buffer, 0, b"GIF89a") {
        return Some("image/gif");
    }
    if starts_with_at(buffer, 0, b"RIFF") && starts_with_at(buffer, 8, b"WEBP") {
        return Some("image/webp");
    }
    if starts_with_at(buffer, 0, b"BM") && is_bmp(buffer) {
        return Some("image/bmp");
    }
    None
}

fn is_animated_png(buffer: &[u8]) -> bool {
    let mut offset = PNG_SIGNATURE.len() as u64;
    while offset + 8 <= buffer.len() as u64 {
        let o = offset as usize;
        if starts_with_at(buffer, o + 4, b"acTL") {
            return true;
        }
        if starts_with_at(buffer, o + 4, b"IDAT") {
            return false;
        }
        let next = offset + 8 + u32be(buffer, o) + 4;
        if next <= offset || next > buffer.len() as u64 {
            return false;
        }
        offset = next;
    }
    false
}

fn is_bmp(buffer: &[u8]) -> bool {
    if buffer.len() < 26 {
        return false;
    }
    let declared = u32le(buffer, 2);
    let pixel_offset = u32le(buffer, 10);
    let dib = u32le(buffer, 14);
    if declared != 0 && declared < 26 {
        return false;
    }
    if pixel_offset < 14 + dib {
        return false;
    }
    if declared != 0 && pixel_offset >= declared {
        return false;
    }
    let (planes, bpp) = if dib == 12 {
        (u16le(buffer, 22), u16le(buffer, 24))
    } else if (40..=124).contains(&dib) {
        if buffer.len() < 30 {
            return false;
        }
        (u16le(buffer, 26), u16le(buffer, 28))
    } else {
        return false;
    };
    planes == 1 && [1, 4, 8, 16, 24, 32].contains(&bpp)
}

/// Width and height from the image header; `None` when the header does not give them.
fn image_dimensions(b: &[u8], mime: &str) -> Option<(u64, u64)> {
    match mime {
        "image/png" => Some((u32be(b, 16), u32be(b, 20))),
        "image/gif" => (b.len() >= 10).then(|| (u64::from(u16le(b, 6)), u64::from(u16le(b, 8)))),
        "image/webp" => {
            let chunk = b.get(12..16)?;
            match chunk {
                b"VP8 " if starts_with_at(b, 23, &[0x9d, 0x01, 0x2a]) && b.len() >= 30 => Some((
                    u64::from(u16le(b, 26) & 0x3fff),
                    u64::from(u16le(b, 28) & 0x3fff),
                )),
                b"VP8L" if b.get(20) == Some(&0x2f) && b.len() >= 25 => {
                    let bits = u32le(b, 21);
                    Some(((bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1))
                }
                b"VP8X" if b.len() >= 30 => {
                    let w = u64::from(b[24]) | (u64::from(b[25]) << 8) | (u64::from(b[26]) << 16);
                    let h = u64::from(b[27]) | (u64::from(b[28]) << 8) | (u64::from(b[29]) << 16);
                    Some((w + 1, h + 1))
                }
                _ => None,
            }
        }
        "image/jpeg" => {
            let mut i = 2;
            while i + 9 < b.len() {
                if b[i] != 0xff {
                    return None;
                }
                let marker = b[i + 1];
                if marker == 0xff {
                    i += 1;
                    continue;
                }
                let is_sof =
                    (0xc0..=0xcf).contains(&marker) && ![0xc4, 0xc8, 0xcc].contains(&marker);
                if is_sof {
                    let h = u64::from(b[i + 5]) << 8 | u64::from(b[i + 6]);
                    let w = u64::from(b[i + 7]) << 8 | u64::from(b[i + 8]);
                    return Some((w, h));
                }
                if marker == 0xd8 || (0xd0..=0xd7).contains(&marker) || marker == 0x01 {
                    i += 2;
                    continue;
                }
                let len = (usize::from(b[i + 2]) << 8) | usize::from(b[i + 3]);
                i += 2 + len;
            }
            None
        }
        _ => None,
    }
}
