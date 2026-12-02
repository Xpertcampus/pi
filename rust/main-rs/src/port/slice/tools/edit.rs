//! Port of `core/tools/edit.ts` and `core/tools/edit-diff.ts`. Offsets are UTF-8 bytes where
//! the TS uses UTF-16 units; every offset and length is measured the same way, so the results
//! agree.

use super::jsdiff::{diff_lines, format_patch, structured_patch_hunks};
use super::path_utils::{access, error_code, fs_error, resolve_to_cwd};
use super::schema::is_js_whitespace;
use super::{ToolContext, ToolOutcome};
use serde_json::{Map, Value, json};
use unicode_normalization::UnicodeNormalization;

fn is_single_edit(value: &Value) -> bool {
    value.is_object() && value["oldText"].is_string() && value["newText"].is_string()
}

/// `prepareEditArguments`: `edits` as a JSON string or a single object, and the legacy
/// top-level `oldText`/`newText`. Rewrites `args.edits` in place, as the TS does.
pub fn prepare_arguments(args: &mut Value) -> Value {
    let Value::Object(map) = args else {
        return args.clone();
    };
    match map.get("edits") {
        Some(Value::String(s)) => {
            if let Ok(parsed) = serde_json::from_str::<Value>(s) {
                if parsed.is_array() {
                    map.insert("edits".into(), parsed);
                } else if is_single_edit(&parsed) {
                    map.insert("edits".into(), Value::Array(vec![parsed]));
                }
            }
        }
        Some(edit) if is_single_edit(edit) => {
            let edit = edit.clone();
            map.insert("edits".into(), Value::Array(vec![edit]));
        }
        _ => {}
    }
    let (Some(Value::String(old_text)), Some(Value::String(new_text))) =
        (map.get("oldText"), map.get("newText"))
    else {
        return args.clone();
    };
    let mut edits = match map.get("edits") {
        Some(Value::Array(e)) => e.clone(),
        _ => Vec::new(),
    };
    edits.push(json!({"oldText": old_text, "newText": new_text}));
    let mut rest: Map<String, Value> = map
        .iter()
        .filter(|(k, _)| *k != "oldText" && *k != "newText")
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    rest.insert("edits".into(), Value::Array(edits));
    Value::Object(rest)
}

struct Edit {
    old_text: String,
    new_text: String,
}

pub fn execute(params: &Value, ctx: &ToolContext) -> Result<ToolOutcome, String> {
    let edits: Vec<Edit> = match params.get("edits") {
        Some(Value::Array(e)) if !e.is_empty() => e
            .iter()
            .map(|e| Edit {
                old_text: e["oldText"].as_str().unwrap_or_default().to_string(),
                new_text: e["newText"].as_str().unwrap_or_default().to_string(),
            })
            .collect(),
        _ => {
            return Err(
                "Edit tool input is invalid. edits must contain at least one replacement.".into(),
            );
        }
    };
    let path = params["path"].as_str().unwrap_or_default();
    let absolute = resolve_to_cwd(path, &ctx.cwd, &ctx.home())?;
    if let Err(e) = access(&absolute, true) {
        return Err(format!(
            "Could not edit file: {path}. Error code: {}.",
            error_code(&e).0
        ));
    }
    let buffer = std::fs::read(&absolute).map_err(|e| fs_error(&e, "read", Some(&absolute)))?;
    let raw = String::from_utf8_lossy(&buffer);
    let (bom, content) = match raw.strip_prefix('\u{feff}') {
        Some(rest) => ("\u{feff}", rest),
        None => ("", &*raw),
    };
    let normalized = normalize_to_lf(content);
    let applied = apply_edits_to_normalized_content(&normalized, &edits, path)?;
    let diff = generate_edit_diff(
        path,
        &normalized,
        &applied.new_content,
        &applied.replacements,
    );
    let final_content = if content == normalized {
        format!("{bom}{}", applied.new_content)
    } else {
        format!(
            "{bom}{}",
            apply_replacements_to_original(content, &applied.replacements)
        )
    };
    std::fs::write(&absolute, final_content).map_err(|e| fs_error(&e, "open", Some(&absolute)))?;
    Ok(ToolOutcome::text(
        format!("Successfully replaced {} block(s) in {path}.", edits.len()),
        Some(diff),
    ))
}

/// `computeEditsDiff(path, edits, cwd)`: the diff the edit would make, without writing it (the edit row's preview).
/// Errors carry the tool's own messages, so a failed call shows its error once.
pub fn compute_edits_diff(
    path: &str,
    edits: &[(String, String)],
    cwd: &std::path::Path,
    home: &str,
) -> Result<Value, String> {
    let absolute = resolve_to_cwd(path, cwd, home)?;
    if let Err(e) = access(&absolute, true) {
        return Err(format!(
            "Could not edit file: {path}. Error code: {}.",
            error_code(&e).0
        ));
    }
    let buffer = std::fs::read(&absolute).map_err(|e| fs_error(&e, "read", Some(&absolute)))?;
    let raw = String::from_utf8_lossy(&buffer);
    let content = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    let normalized = normalize_to_lf(content);
    let edits: Vec<Edit> = edits
        .iter()
        .map(|(old_text, new_text)| Edit {
            old_text: old_text.clone(),
            new_text: new_text.clone(),
        })
        .collect();
    let applied = apply_edits_to_normalized_content(&normalized, &edits, path)?;
    Ok(generate_edit_diff(
        path,
        &normalized,
        &applied.new_content,
        &applied.replacements,
    ))
}

pub fn normalize_to_lf(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

#[derive(Clone)]
struct Replacement {
    match_index: usize,
    match_length: usize,
    new_text: String,
}

fn apply_replacements_to_original(original: &str, replacements: &[Replacement]) -> String {
    let mut crlf_before = 0;
    let mut next_crlf = original.find("\r\n");
    let mut to_original = |offset: usize| -> usize {
        while let Some(n) = next_crlf {
            if n - crlf_before >= offset {
                break;
            }
            crlf_before += 1;
            next_crlf = original[n + 2..].find("\r\n").map(|i| i + n + 2);
        }
        offset + crlf_before
    };
    let mut out = String::with_capacity(original.len());
    let mut ends_with_cr = false;
    let mut push = |out: &mut String, part: &str| {
        if part.is_empty() {
            return;
        }
        if ends_with_cr && part.starts_with('\n') {
            out.push('\n');
        }
        out.push_str(part);
        ends_with_cr = part.ends_with('\r');
    };
    let mut position = 0;
    for r in replacements {
        let start = to_original(r.match_index);
        push(&mut out, &original[position..start]);
        let ending = line_ending_at(original, start);
        if ending == "\n" {
            push(&mut out, &r.new_text);
        } else {
            push(&mut out, &r.new_text.replace('\n', ending));
        }
        position = to_original(r.match_index + r.match_length);
    }
    push(&mut out, &original[position..]);
    out
}

fn line_ending_at(content: &str, offset: usize) -> &'static str {
    let line_feed = content[offset..]
        .find('\n')
        .map(|i| i + offset)
        .or_else(|| content[..offset].rfind('\n'));
    match line_feed {
        None if content.contains('\r') => "\r",
        None => "\n",
        Some(lf) if lf > 0 && content.as_bytes()[lf - 1] == b'\r' => "\r\n",
        Some(_) => "\n",
    }
}

/// `normalizeForFuzzyMatch`.
fn normalize_for_fuzzy_match(text: &str) -> String {
    let nfkc: String = text.nfkc().collect();
    nfkc.split('\n')
        .map(|line| line.trim_end_matches(is_js_whitespace))
        .collect::<Vec<_>>()
        .join("\n")
        .chars()
        .map(|c| match c {
            '\u{2018}' | '\u{2019}' | '\u{201a}' | '\u{201b}' => '\'',
            '\u{201c}' | '\u{201d}' | '\u{201e}' | '\u{201f}' => '"',
            '\u{2010}'..='\u{2015}' | '\u{2212}' => '-',
            '\u{a0}' | '\u{2002}'..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}' => ' ',
            c => c,
        })
        .collect()
}

/// `content.match(/[^\n]*\n|[^\n]+/g)` as `(start, end)` spans.
fn line_spans(content: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut start = 0;
    for (i, b) in content.bytes().enumerate() {
        if b == b'\n' {
            spans.push((start, i + 1));
            start = i + 1;
        }
    }
    if start < content.len() {
        spans.push((start, content.len()));
    }
    spans
}

fn replacement_line_range(
    lines: &[(usize, usize)],
    r: &Replacement,
) -> Result<(usize, usize), String> {
    let start = r.match_index;
    let end = r.match_index + r.match_length;
    let outside = || "Replacement range is outside the base content.".to_string();
    let start_line = lines
        .iter()
        .position(|(s, e)| start >= *s && start < *e)
        .ok_or_else(outside)?;
    let mut end_line = start_line;
    while end_line < lines.len() && lines[end_line].1 < end {
        end_line += 1;
    }
    if end_line >= lines.len() {
        return Err(outside());
    }
    Ok((start_line, end_line + 1))
}

fn apply_replacements(content: &str, replacements: &[Replacement], offset: usize) -> String {
    let mut result = content.to_string();
    for r in replacements.iter().rev() {
        let i = r.match_index - offset;
        result = format!(
            "{}{}{}",
            &result[..i],
            r.new_text,
            &result[i + r.match_length..]
        );
    }
    result
}

fn widen_replacements_to_lines(
    original: &str,
    base: &str,
    replacements: &[Replacement],
) -> Result<Vec<Replacement>, String> {
    let original_lines = line_spans(original);
    let base_lines = line_spans(base);
    if original_lines.len() != base_lines.len() {
        return Err(
            "Cannot preserve unchanged lines because the base content has a different line count."
                .into(),
        );
    }
    let mut sorted = replacements.to_vec();
    sorted.sort_by_key(|r| r.match_index);
    let mut groups: Vec<(usize, usize, Vec<Replacement>)> = Vec::new();
    for r in sorted {
        let (start, end) = replacement_line_range(&base_lines, &r)?;
        if let Some(current) = groups.last_mut()
            && start < current.1
        {
            current.1 = current.1.max(end);
            current.2.push(r);
            continue;
        }
        groups.push((start, end, vec![r]));
    }
    Ok(groups
        .into_iter()
        .map(|(start, end, group)| {
            let group_start = base_lines[start].0;
            let group_end = base_lines[end - 1].1;
            let original_start = original_lines[start].0;
            Replacement {
                match_index: original_start,
                match_length: original_lines[end - 1].1 - original_start,
                new_text: apply_replacements(&base[group_start..group_end], &group, group_start),
            }
        })
        .collect())
}

/// `fuzzyFindText`: `(index, length, used fuzzy match)`.
fn fuzzy_find_text(content: &str, old_text: &str) -> Option<(usize, usize, bool)> {
    if let Some(i) = content.find(old_text) {
        return Some((i, old_text.len(), false));
    }
    let fuzzy_content = normalize_for_fuzzy_match(content);
    let fuzzy_old = normalize_for_fuzzy_match(old_text);
    fuzzy_content
        .find(&fuzzy_old)
        .map(|i| (i, fuzzy_old.len(), true))
}

fn count_occurrences(content: &str, old_text: &str) -> usize {
    let fuzzy_content = normalize_for_fuzzy_match(content);
    let fuzzy_old = normalize_for_fuzzy_match(old_text);
    if fuzzy_old.is_empty() {
        // `"abc".split("")` has one item per UTF-16 unit.
        return fuzzy_content.encode_utf16().count().saturating_sub(1);
    }
    fuzzy_content.matches(&fuzzy_old).count()
}

struct Applied {
    new_content: String,
    replacements: Vec<Replacement>,
}

fn apply_edits_to_normalized_content(
    normalized: &str,
    edits: &[Edit],
    path: &str,
) -> Result<Applied, String> {
    let edits: Vec<Edit> = edits
        .iter()
        .map(|e| Edit {
            old_text: normalize_to_lf(&e.old_text),
            new_text: normalize_to_lf(&e.new_text),
        })
        .collect();
    let total = edits.len();
    for (i, e) in edits.iter().enumerate() {
        if e.old_text.is_empty() {
            return Err(if total == 1 {
                format!("oldText must not be empty in {path}.")
            } else {
                format!("edits[{i}].oldText must not be empty in {path}.")
            });
        }
    }
    let used_fuzzy = edits
        .iter()
        .any(|e| fuzzy_find_text(normalized, &e.old_text).is_some_and(|m| m.2));
    let base = if used_fuzzy {
        normalize_for_fuzzy_match(normalized)
    } else {
        normalized.to_string()
    };
    let mut matched: Vec<(usize, Replacement)> = Vec::new();
    for (i, e) in edits.iter().enumerate() {
        let Some((index, length, _)) = fuzzy_find_text(&base, &e.old_text) else {
            return Err(if total == 1 {
                format!(
                    "Could not find the exact text in {path}. The old text must match exactly including all whitespace and newlines."
                )
            } else {
                format!(
                    "Could not find edits[{i}] in {path}. The oldText must match exactly including all whitespace and newlines."
                )
            });
        };
        let occurrences = count_occurrences(&base, &e.old_text);
        if occurrences > 1 {
            return Err(if total == 1 {
                format!(
                    "Found {occurrences} occurrences of the text in {path}. The text must be unique. Please provide more context to make it unique."
                )
            } else {
                format!(
                    "Found {occurrences} occurrences of edits[{i}] in {path}. Each oldText must be unique. Please provide more context to make it unique."
                )
            });
        }
        matched.push((
            i,
            Replacement {
                match_index: index,
                match_length: length,
                new_text: e.new_text.clone(),
            },
        ));
    }
    matched.sort_by_key(|(_, r)| r.match_index);
    for pair in matched.windows(2) {
        let (prev, cur) = (&pair[0], &pair[1]);
        if prev.1.match_index + prev.1.match_length > cur.1.match_index {
            return Err(format!(
                "edits[{}] and edits[{}] overlap in {path}. Merge them into one edit or target disjoint regions.",
                prev.0, cur.0
            ));
        }
    }
    let matched: Vec<Replacement> = matched.into_iter().map(|(_, r)| r).collect();
    let replacements = if used_fuzzy {
        widen_replacements_to_lines(normalized, &base, &matched)?
    } else {
        matched
    };
    let new_content = apply_replacements(normalized, &replacements, 0);
    if new_content == normalized {
        return Err(if total == 1 {
            format!(
                "No changes made to {path}. The replacement produced identical content. This might indicate an issue with special characters or the text not existing as expected."
            )
        } else {
            format!("No changes made to {path}. The replacements produced identical content.")
        });
    }
    Ok(Applied {
        new_content,
        replacements,
    })
}

fn count_line_feeds(text: &str) -> usize {
    text.bytes().filter(|b| *b == b'\n').count()
}

/// `formatDisplayDiff`.
fn format_display_diff(
    old: &str,
    new: &str,
    old_start: usize,
    new_start: usize,
    width: usize,
    context: usize,
) -> (Vec<String>, Option<usize>) {
    let parts = diff_lines(old, new);
    let mut output = Vec::new();
    let (mut old_num, mut new_num) = (old_start, new_start);
    let mut last_was_change = false;
    let mut first_changed = None;
    let pad = |n: usize| format!("{n:>width$}");
    let skip = format!(" {} ...", " ".repeat(width));
    for (i, part) in parts.iter().enumerate() {
        let mut raw: Vec<&str> = part.value.split('\n').collect();
        if raw.last() == Some(&"") {
            raw.pop();
        }
        if part.added || part.removed {
            first_changed.get_or_insert(new_num);
            for line in &raw {
                if part.added {
                    output.push(format!("+{} {line}", pad(new_num)));
                    new_num += 1;
                } else {
                    output.push(format!("-{} {line}", pad(old_num)));
                    old_num += 1;
                }
            }
            last_was_change = true;
            continue;
        }
        let next_is_change = parts.get(i + 1).is_some_and(|p| p.added || p.removed);
        let show =
            |lines: &[&str], output: &mut Vec<String>, old_num: &mut usize, new_num: &mut usize| {
                for line in lines {
                    output.push(format!(" {} {line}", pad(*old_num)));
                    *old_num += 1;
                    *new_num += 1;
                }
            };
        if last_was_change && next_is_change {
            if raw.len() <= context * 2 {
                show(&raw, &mut output, &mut old_num, &mut new_num);
            } else {
                let skipped = raw.len() - 2 * context;
                show(&raw[..context], &mut output, &mut old_num, &mut new_num);
                output.push(skip.clone());
                old_num += skipped;
                new_num += skipped;
                show(
                    &raw[raw.len() - context..],
                    &mut output,
                    &mut old_num,
                    &mut new_num,
                );
            }
        } else if last_was_change {
            let shown = raw.len().min(context);
            show(&raw[..shown], &mut output, &mut old_num, &mut new_num);
            let skipped = raw.len() - shown;
            if skipped > 0 {
                output.push(skip.clone());
                old_num += skipped;
                new_num += skipped;
            }
        } else if next_is_change {
            let skipped = raw.len().saturating_sub(context);
            if skipped > 0 {
                output.push(skip.clone());
                old_num += skipped;
                new_num += skipped;
            }
            show(&raw[skipped..], &mut output, &mut old_num, &mut new_num);
        } else {
            old_num += raw.len();
            new_num += raw.len();
        }
        last_was_change = false;
    }
    (output, first_changed)
}

const DIFF_WINDOW_MARGIN_LINES: usize = 32;

struct DiffWindow {
    old_start: usize,
    old_end: usize,
    old_line: usize,
    new_start: usize,
    new_end: usize,
    new_line: usize,
}

fn line_start_before(text: &str, offset: usize) -> usize {
    if offset == 0 {
        return 0;
    }
    text[..offset].rfind('\n').map_or(0, |i| i + 1)
}

fn diff_windows(base: &str, replacements: &[Replacement]) -> Vec<DiffWindow> {
    let mut windows: Vec<DiffWindow> = Vec::new();
    let (mut offset_delta, mut line_delta) = (0isize, 0isize);
    let (mut cursor_offset, mut cursor_line) = (0usize, 0usize);
    for r in replacements {
        let match_end = r.match_index + r.match_length;
        let mut start = line_start_before(base, r.match_index);
        for _ in 0..DIFF_WINDOW_MARGIN_LINES {
            if start == 0 {
                break;
            }
            start = line_start_before(base, start - 1);
        }
        let mut end = match_end;
        for i in 0..=DIFF_WINDOW_MARGIN_LINES {
            if end >= base.len() {
                break;
            }
            let mut from = if i == 0 {
                match_end.saturating_sub(1).max(r.match_index)
            } else {
                end
            };
            while !base.is_char_boundary(from) {
                from -= 1;
            }
            end = base[from..]
                .find('\n')
                .map_or(base.len(), |lf| from + lf + 1);
        }
        let r_offset_delta = r.new_text.len() as isize - r.match_length as isize;
        let r_line_delta = count_line_feeds(&r.new_text) as isize
            - count_line_feeds(&base[r.match_index..match_end]) as isize;
        match windows.last_mut() {
            Some(previous) if start <= previous.old_end => {
                previous.old_end = previous.old_end.max(end);
                previous.new_end =
                    (previous.old_end as isize + offset_delta + r_offset_delta) as usize;
            }
            _ => {
                cursor_line += count_line_feeds(&base[cursor_offset..start]);
                cursor_offset = start;
                windows.push(DiffWindow {
                    old_start: start,
                    old_end: end,
                    old_line: cursor_line,
                    new_start: (start as isize + offset_delta) as usize,
                    new_end: (end as isize + offset_delta + r_offset_delta) as usize,
                    new_line: (cursor_line as isize + line_delta) as usize,
                });
            }
        }
        offset_delta += r_offset_delta;
        line_delta += r_line_delta;
    }
    windows
}

/// `generateEditDiff`: `{diff, patch, firstChangedLine?}`.
fn generate_edit_diff(path: &str, base: &str, new: &str, replacements: &[Replacement]) -> Value {
    let context = 4;
    let width = (count_line_feeds(base) + 1)
        .max(count_line_feeds(new) + 1)
        .to_string()
        .len();
    let skip = format!(" {} ...", " ".repeat(width));
    let mut output: Vec<String> = Vec::new();
    let mut hunks = Vec::new();
    let mut first_changed = None;
    for w in diff_windows(base, replacements) {
        let old_text = &base[w.old_start..w.old_end];
        let new_text = &new[w.new_start..w.new_end];
        let (mut shown, first) = format_display_diff(
            old_text,
            new_text,
            w.old_line + 1,
            w.new_line + 1,
            width,
            context,
        );
        if first_changed.is_none() {
            first_changed = first;
        }
        if output.last() == Some(&skip) && shown.first() == Some(&skip) {
            shown.remove(0);
        }
        output.extend(shown);
        for mut hunk in structured_patch_hunks(old_text, new_text, context) {
            hunk.old_start += w.old_line as i64;
            hunk.new_start += w.new_line as i64;
            hunks.push(hunk);
        }
    }
    let patch = format_patch(path, &mut hunks);
    let mut details = Map::new();
    details.insert("diff".into(), Value::String(output.join("\n")));
    details.insert("patch".into(), Value::String(patch));
    if let Some(line) = first_changed {
        details.insert("firstChangedLine".into(), json!(line));
    }
    Value::Object(details)
}
