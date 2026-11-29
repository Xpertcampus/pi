//! Port of `core/tools/truncate.ts`: head and tail truncation by lines and bytes.

use serde_json::{Value, json};

pub const DEFAULT_MAX_LINES: u64 = 2000;
pub const DEFAULT_MAX_BYTES: u64 = 50 * 1024;
pub const GREP_MAX_LINE_LENGTH: usize = 500;
/// `Number.MAX_SAFE_INTEGER`, the line limit of grep, find and ls.
pub const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TruncatedBy {
    Lines,
    Bytes,
}

#[derive(Debug, Clone)]
pub struct TruncationResult {
    pub content: String,
    pub truncated: bool,
    pub truncated_by: Option<TruncatedBy>,
    pub total_lines: u64,
    pub total_bytes: u64,
    pub output_lines: u64,
    pub output_bytes: u64,
    pub last_line_partial: bool,
    pub first_line_exceeds_limit: bool,
    pub max_lines: u64,
    pub max_bytes: u64,
}

impl TruncationResult {
    pub fn to_json(&self) -> Value {
        json!({
            "content": self.content,
            "truncated": self.truncated,
            "truncatedBy": match self.truncated_by {
                Some(TruncatedBy::Lines) => json!("lines"),
                Some(TruncatedBy::Bytes) => json!("bytes"),
                None => Value::Null,
            },
            "totalLines": self.total_lines,
            "totalBytes": self.total_bytes,
            "outputLines": self.output_lines,
            "outputBytes": self.output_bytes,
            "lastLinePartial": self.last_line_partial,
            "firstLineExceedsLimit": self.first_line_exceeds_limit,
            "maxLines": self.max_lines,
            "maxBytes": self.max_bytes,
        })
    }

    fn untouched(content: &str, total_lines: u64, max_lines: u64, max_bytes: u64) -> Self {
        let total_bytes = content.len() as u64;
        TruncationResult {
            content: content.to_string(),
            truncated: false,
            truncated_by: None,
            total_lines,
            total_bytes,
            output_lines: total_lines,
            output_bytes: total_bytes,
            last_line_partial: false,
            first_line_exceeds_limit: false,
            max_lines,
            max_bytes,
        }
    }
}

fn split_lines_for_counting(content: &str) -> Vec<&str> {
    if content.is_empty() {
        return Vec::new();
    }
    let mut lines: Vec<&str> = content.split('\n').collect();
    if content.ends_with('\n') {
        lines.pop();
    }
    lines
}

/// `formatSize`.
pub fn format_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes}B")
    } else if bytes < 1024 * 1024 {
        format!("{}KB", to_fixed_1(bytes as f64 / 1024.0))
    } else {
        format!("{}MB", to_fixed_1(bytes as f64 / (1024.0 * 1024.0)))
    }
}

/// `Number.prototype.toFixed(1)`: an exact tie rounds up, where Rust rounds to even.
pub fn to_fixed_1(x: f64) -> String {
    let scaled = x * 10.0;
    if scaled.fract() == 0.5 {
        return format!("{:.1}", (scaled.floor() + 1.0) / 10.0);
    }
    format!("{x:.1}")
}

/// `truncateHead`.
pub fn truncate_head(content: &str, max_lines: u64, max_bytes: u64) -> TruncationResult {
    let total_bytes = content.len() as u64;
    let lines = split_lines_for_counting(content);
    let total_lines = lines.len() as u64;
    if total_lines <= max_lines && total_bytes <= max_bytes {
        return TruncationResult::untouched(content, total_lines, max_lines, max_bytes);
    }
    // `lines[0]` of an empty content is undefined in TS, and Buffer.byteLength throws; it never
    // gets here because an empty content is within any limits.
    if lines[0].len() as u64 > max_bytes {
        return TruncationResult {
            content: String::new(),
            truncated: true,
            truncated_by: Some(TruncatedBy::Bytes),
            total_lines,
            total_bytes,
            output_lines: 0,
            output_bytes: 0,
            last_line_partial: false,
            first_line_exceeds_limit: true,
            max_lines,
            max_bytes,
        };
    }
    let mut output: Vec<&str> = Vec::new();
    let mut output_bytes = 0u64;
    let mut truncated_by = TruncatedBy::Lines;
    for (i, line) in lines.iter().enumerate() {
        if i as u64 >= max_lines {
            break;
        }
        let line_bytes = line.len() as u64 + u64::from(i > 0);
        if output_bytes + line_bytes > max_bytes {
            truncated_by = TruncatedBy::Bytes;
            break;
        }
        output.push(line);
        output_bytes += line_bytes;
    }
    if output.len() as u64 >= max_lines && output_bytes <= max_bytes {
        truncated_by = TruncatedBy::Lines;
    }
    let content = output.join("\n");
    TruncationResult {
        output_bytes: content.len() as u64,
        content,
        truncated: true,
        truncated_by: Some(truncated_by),
        total_lines,
        total_bytes,
        output_lines: output.len() as u64,
        last_line_partial: false,
        first_line_exceeds_limit: false,
        max_lines,
        max_bytes,
    }
}

/// `truncateTail`.
pub fn truncate_tail(content: &str, max_lines: u64, max_bytes: u64) -> TruncationResult {
    let total_bytes = content.len() as u64;
    let lines = split_lines_for_counting(content);
    let total_lines = lines.len() as u64;
    if total_lines <= max_lines && total_bytes <= max_bytes {
        return TruncationResult::untouched(content, total_lines, max_lines, max_bytes);
    }
    let mut output: Vec<String> = Vec::new();
    let mut output_bytes = 0u64;
    let mut truncated_by = TruncatedBy::Lines;
    let mut last_line_partial = false;
    for line in lines.iter().rev() {
        if output.len() as u64 >= max_lines {
            break;
        }
        let newline = u64::from(!output.is_empty());
        let line_bytes = line.len() as u64 + newline;
        if output_bytes + line_bytes > max_bytes {
            truncated_by = TruncatedBy::Bytes;
            let remaining = max_bytes as i64 - output_bytes as i64 - newline as i64;
            if output.is_empty()
                || (!is_blank(line) && output.iter().all(|l| is_blank(l)) && remaining > 0)
            {
                let truncated_line =
                    truncate_string_to_bytes_from_end(line, remaining.max(0) as usize);
                output_bytes += line_bytes - line.len() as u64 + truncated_line.len() as u64;
                output.insert(0, truncated_line);
                last_line_partial = true;
            }
            break;
        }
        output.insert(0, line.to_string());
        output_bytes += line_bytes;
    }
    if output.len() as u64 >= max_lines && output_bytes <= max_bytes {
        truncated_by = TruncatedBy::Lines;
    }
    let content = output.join("\n");
    TruncationResult {
        output_bytes: content.len() as u64,
        content,
        truncated: true,
        truncated_by: Some(truncated_by),
        total_lines,
        total_bytes,
        output_lines: output.len() as u64,
        last_line_partial,
        first_line_exceeds_limit: false,
        max_lines,
        max_bytes,
    }
}

fn is_blank(line: &str) -> bool {
    super::schema::js_trim(line).is_empty()
}

/// The end of `s` within `max_bytes`, starting at a character boundary.
pub fn truncate_string_to_bytes_from_end(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let mut start = s.len() - max_bytes;
    while !s.is_char_boundary(start) {
        start += 1;
    }
    s[start..].to_string()
}

/// `truncateLine`: at most `max_chars` UTF-16 units, then `... [truncated]`.
pub fn truncate_line(line: &str, max_chars: usize) -> (String, bool) {
    let units = line.encode_utf16().count();
    if units <= max_chars {
        return (line.to_string(), false);
    }
    // sliceHead: whole characters only, so a surrogate pair is never split.
    let mut end = 0;
    let mut seen = 0;
    for (i, c) in line.char_indices() {
        if seen + c.len_utf16() > max_chars {
            end = i;
            break;
        }
        seen += c.len_utf16();
    }
    (format!("{}... [truncated]", &line[..end]), true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_sizes_as_to_fixed() {
        assert_eq!(format_size(1280), "1.3KB");
        assert_eq!(format_size(51200), "50.0KB");
        assert_eq!(format_size(10), "10B");
        let t = truncate_tail("a\nb\nc\n", 2, 100);
        assert_eq!(t.content, "b\nc");
        assert_eq!(truncate_line("a👍b", 2), ("a... [truncated]".into(), true));
    }
}
