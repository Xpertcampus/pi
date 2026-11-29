//! Port of `core/tools/grep.ts`: runs ripgrep with `--json` and formats its matches.

use super::path_utils::resolve_to_cwd;
use super::truncate::{
    DEFAULT_MAX_BYTES, GREP_MAX_LINE_LENGTH, MAX_SAFE_INTEGER, format_size, truncate_head,
    truncate_line,
};
use super::{ToolContext, ToolOutcome, Unsupported};
use base64::Engine;
use serde_json::{Map, Value, json};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const DEFAULT_LIMIT: f64 = 100.0;

/// `getToolPath` / `ensureTool` without the download: `Ok(None)` when offline.
pub fn ensure_tool(ctx: &ToolContext, binary: &str) -> Result<Option<PathBuf>, Unsupported> {
    let local = ctx.bin_dir().join(binary);
    if local.exists() {
        return Ok(Some(local));
    }
    let path = ctx.env_var("PATH").unwrap_or("");
    for dir in path.split(':').filter(|d| !d.is_empty()) {
        let candidate = Path::new(dir).join(binary);
        if candidate.is_file() {
            return Ok(Some(candidate));
        }
    }
    if ctx.offline {
        return Ok(None);
    }
    Err(Unsupported(format!(
        "{binary} is missing and would be downloaded"
    )))
}

fn decode_rg_text(data: &Value) -> String {
    if let Some(text) = data.get("text").and_then(Value::as_str) {
        return text.to_string();
    }
    if let Some(bytes) = data.get("bytes").and_then(Value::as_str) {
        let raw = base64::engine::general_purpose::STANDARD
            .decode(bytes)
            .unwrap_or_default();
        return String::from_utf8_lossy(&raw).into_owned();
    }
    String::new()
}

/// Node's `path.relative(from, to)` for absolute, normalized paths.
pub fn relative(from: &str, to: &str) -> String {
    let from: Vec<&str> = from.split('/').filter(|s| !s.is_empty()).collect();
    let to: Vec<&str> = to.split('/').filter(|s| !s.is_empty()).collect();
    let common = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let mut parts: Vec<&str> = vec![".."; from.len() - common];
    parts.extend(&to[common..]);
    parts.join("/")
}

fn basename(path: &str) -> &str {
    let trimmed = path.trim_end_matches('/');
    trimmed.rsplit('/').next().unwrap_or(trimmed)
}

pub fn execute(
    params: &Value,
    ctx: &ToolContext,
) -> Result<Result<ToolOutcome, String>, Unsupported> {
    let Some(rg) = ensure_tool(ctx, "rg")? else {
        return Ok(Err(
            "ripgrep (rg) is not available and could not be downloaded".into(),
        ));
    };
    let pattern = params["pattern"].as_str().unwrap_or_default();
    let search_dir = params
        .get("path")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let search_path = match resolve_to_cwd(search_dir.unwrap_or("."), &ctx.cwd, &ctx.home()) {
        Ok(p) => p,
        Err(e) => return Ok(Err(e)),
    };
    let is_directory = match std::fs::metadata(&search_path) {
        Ok(m) => m.is_dir(),
        Err(_) => return Ok(Err(format!("Path not found: {search_path}"))),
    };
    let context = params.get("context").and_then(Value::as_f64);
    let context_value = match context {
        Some(c) if c > 0.0 => c.floor().min(MAX_SAFE_INTEGER as f64),
        _ => 0.0,
    };
    let limit = params
        .get("limit")
        .and_then(Value::as_f64)
        .unwrap_or(DEFAULT_LIMIT);
    let effective_limit = limit.floor().max(1.0);
    let format_path = |file_path: &str| -> String {
        if is_directory {
            let resolved = super::path_utils::resolve(&search_path, file_path);
            let rel = relative(&search_path, &resolved);
            if !rel.is_empty() && !rel.starts_with("..") {
                return rel;
            }
        }
        basename(file_path).to_string()
    };

    let mut args: Vec<String> = [
        "--no-config",
        "--json",
        "--line-number",
        "--color=never",
        "--hidden",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    if params.get("ignoreCase").and_then(Value::as_bool) == Some(true) {
        args.push("--ignore-case".into());
    }
    if params.get("literal").and_then(Value::as_bool) == Some(true) {
        args.push("--fixed-strings".into());
    }
    if let Some(glob) = params
        .get("glob")
        .and_then(Value::as_str)
        .filter(|g| !g.is_empty())
    {
        let (bang, mut rest) = match glob.strip_prefix('!') {
            Some(rest) => ("!", rest),
            None => ("", glob),
        };
        let original = rest;
        while let Some(r) = rest.strip_prefix("./") {
            rest = r;
        }
        // `/^(!?)(?:\.\/)+/`: a "!" stays only when a "./" follows it.
        let glob = if rest.len() == original.len() {
            glob.to_string()
        } else {
            format!("{bang}{rest}")
        };
        args.push("--glob".into());
        args.push(glob);
    }
    if context_value > 0.0 {
        args.push("--context".into());
        args.push(crate::js::number_to_string(context_value));
    }
    args.push("--".into());
    args.push(pattern.into());
    args.push(if is_directory {
        ".".into()
    } else {
        search_path.clone()
    });

    let mut command = Command::new(&rg);
    command
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if is_directory {
        command.current_dir(&search_path);
    }
    let mut child = match command.spawn() {
        Ok(c) => c,
        Err(e) => {
            return Ok(Err(format!(
                "Failed to run ripgrep: {}",
                spawn_message(&e, &rg)
            )));
        }
    };
    let stderr = child.stderr.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = pipe.read_to_end(&mut buf);
            String::from_utf8_lossy(&buf).into_owned()
        })
    });
    let stdout = BufReader::new(child.stdout.take().expect("piped stdout"));

    let mut output_lines: Vec<String> = Vec::new();
    let mut output_bytes: u64 = 0;
    let mut output_line_count: u64 = 0;
    let mut match_count = 0f64;
    let mut match_limit_reached = false;
    let mut lines_truncated = false;
    let mut last_file: Option<String> = None;
    let mut limit_hit = false;
    let mut trailing_context_end = 0f64;
    let mut killed_due_to_limit = false;

    let mut push_line = |file_path: &str,
                         line_number: f64,
                         line_text: &str,
                         is_match: bool,
                         last_file: &mut Option<String>| {
        *last_file = Some(file_path.to_string());
        let relative_path = format_path(file_path);
        let sanitized = strip_line_terminator(line_text);
        let (text, was_truncated) = truncate_line(sanitized, GREP_MAX_LINE_LENGTH);
        if was_truncated {
            lines_truncated = true;
        }
        let n = crate::js::number_to_string(line_number);
        let line = if is_match {
            format!("{relative_path}:{n}: {text}")
        } else {
            format!("{relative_path}-{n}- {text}")
        };
        if output_bytes <= DEFAULT_MAX_BYTES + 1 {
            output_lines.push(line.clone());
        }
        output_bytes += line.len() as u64 + 1;
        output_line_count += 1;
    };

    for line in stdout.split(b'\n') {
        let Ok(line) = line else { break };
        let line = String::from_utf8_lossy(&line);
        let line = line.strip_suffix('\r').unwrap_or(&line);
        if super::schema::js_trim(line).is_empty() {
            continue;
        }
        let Ok(event) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let is_match = event["type"] == "match";
        if !is_match && event["type"] != "context" {
            continue;
        }
        let data = &event["data"];
        let file_path = decode_rg_text(&data["path"]);
        let Some(line_number) = data["line_number"].as_f64() else {
            continue;
        };
        if file_path.is_empty() {
            continue;
        }
        let line_text = decode_rg_text(&data["lines"]);
        if !limit_hit {
            push_line(
                &file_path,
                line_number,
                &line_text,
                is_match,
                &mut last_file,
            );
            if !is_match {
                continue;
            }
            match_count += 1.0;
            if match_count >= effective_limit {
                limit_hit = true;
                trailing_context_end = line_number + context_value;
            }
            continue;
        }
        let in_window =
            last_file.as_deref() == Some(file_path.as_str()) && line_number <= trailing_context_end;
        if in_window {
            push_line(&file_path, line_number, &line_text, false, &mut last_file);
        }
        if is_match {
            match_limit_reached = true;
        }
        if match_limit_reached && !(in_window && line_number < trailing_context_end) {
            killed_due_to_limit = true;
            let _ = child.kill();
            break;
        }
    }
    let status = child.wait();
    let stderr = stderr.and_then(|h| h.join().ok()).unwrap_or_default();
    let code = status.ok().and_then(|s| s.code());
    if !killed_due_to_limit && code != Some(0) && code != Some(1) {
        let trimmed = super::schema::js_trim(&stderr);
        let message = if trimmed.is_empty() {
            format!(
                "ripgrep exited with code {}",
                code.map_or("null".into(), |c| c.to_string())
            )
        } else {
            trimmed.to_string()
        };
        return Ok(Err(message));
    }
    if match_count == 0.0 {
        return Ok(Ok(ToolOutcome::text("No matches found", None)));
    }
    let raw = output_lines.join("\n");
    let mut truncation = truncate_head(&raw, MAX_SAFE_INTEGER, DEFAULT_MAX_BYTES);
    truncation.total_lines = output_line_count;
    truncation.total_bytes = output_bytes - 1;
    let mut output = truncation.content.clone();
    let mut details = Map::new();
    let mut notices = Vec::new();
    let limit_text = crate::js::number_to_string(effective_limit);
    if match_limit_reached {
        notices.push(format!(
            "{limit_text} matches limit reached. Use limit={} for more, or refine pattern",
            crate::js::number_to_string(effective_limit * 2.0)
        ));
        details.insert(
            "matchLimitReached".into(),
            crate::js::number(effective_limit),
        );
    }
    if truncation.truncated {
        notices.push(format!("{} limit reached", format_size(DEFAULT_MAX_BYTES)));
        details.insert("truncation".into(), truncation.to_json());
    }
    if lines_truncated {
        notices.push(format!(
            "Some lines truncated to {GREP_MAX_LINE_LENGTH} chars. Use read tool to see full lines"
        ));
        details.insert("linesTruncated".into(), json!(true));
    }
    if !notices.is_empty() {
        output.push_str(&format!("\n\n[{}]", notices.join(". ")));
    }
    let details = (!details.is_empty()).then_some(Value::Object(details));
    Ok(Ok(ToolOutcome::text(output, details)))
}

/// `lineText.replace(/\r?\n?$/, "")`.
fn strip_line_terminator(text: &str) -> &str {
    if let Some(t) = text.strip_suffix("\r\n") {
        t
    } else if let Some(t) = text.strip_suffix('\n') {
        t
    } else {
        text.strip_suffix('\r').unwrap_or(text)
    }
}

/// Node's spawn error message, `spawn <file> ENOENT`.
pub fn spawn_message(err: &std::io::Error, file: &Path) -> String {
    let (code, _) = super::path_utils::error_code(err);
    format!("spawn {} {code}", file.display())
}
