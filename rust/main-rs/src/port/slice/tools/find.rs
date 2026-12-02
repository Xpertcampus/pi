//! Port of `core/tools/find.ts` on POSIX: runs fd with a glob and relativizes its results.
//! (The Windows minimatch path is not ported.)

use super::grep::{ensure_tool, relative, spawn_message};
use super::path_utils::{path_exists, resolve_to_cwd};
use super::truncate::{DEFAULT_MAX_BYTES, MAX_SAFE_INTEGER, format_size, truncate_head};
use super::{ToolContext, ToolOutcome, Unsupported};
use crate::js::number_to_string as num;
use serde_json::{Map, Value};
use std::io::{BufRead, BufReader, Read};
use std::process::{Command, Stdio};

const DEFAULT_LIMIT: f64 = 1000.0;

/// `relativizeFindResultPath`.
fn relativize(result: &str, search_path: &str) -> String {
    let had_trailing = result.ends_with('/');
    let rel = if result.starts_with('/') {
        relative(search_path, result)
    } else {
        result.to_string()
    };
    if had_trailing && !rel.ends_with('/') {
        format!("{rel}/")
    } else {
        rel
    }
}

fn dirname(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    match trimmed.rfind('/') {
        Some(0) | None if path.starts_with('/') => "/".into(),
        Some(i) => trimmed[..i].to_string(),
        None => ".".into(),
    }
}

pub fn execute(
    params: &Value,
    ctx: &ToolContext,
) -> Result<Result<ToolOutcome, String>, Unsupported> {
    let pattern = params["pattern"].as_str().unwrap_or_default();
    let search_dir = params
        .get("path")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let search_path = match resolve_to_cwd(search_dir.unwrap_or("."), &ctx.cwd, &ctx.home()) {
        Ok(p) => p,
        Err(e) => return Ok(Err(e)),
    };
    let limit = params
        .get("limit")
        .and_then(Value::as_f64)
        .unwrap_or(DEFAULT_LIMIT);
    let effective_limit = limit.floor().max(1.0);
    let Some(fd) = ensure_tool(ctx, "fd")? else {
        return Ok(Err("fd is not available and could not be downloaded".into()));
    };
    let mut args: Vec<String> = vec!["--color=never".into(), "--hidden".into()];
    let mut inside_git_repo = false;
    let mut current = search_path.clone();
    loop {
        if path_exists(&format!("{}/.git", current.trim_end_matches('/'))) {
            inside_git_repo = true;
            break;
        }
        let parent = dirname(&current);
        if parent == current {
            break;
        }
        current = parent;
    }
    if !inside_git_repo {
        args.push("--no-require-git".into());
    }
    let mut effective = pattern;
    while let Some(rest) = effective.strip_prefix("./") {
        effective = rest;
    }
    let mut effective = effective.to_string();
    let is_path_pattern = effective.contains('/');
    let ignore_case = effective == effective.to_lowercase();
    let is_relative_path_pattern = is_path_pattern && !effective.starts_with('/');
    args.extend([
        "--glob".into(),
        "--max-results".into(),
        num(effective_limit + 1.0),
    ]);
    if is_path_pattern {
        args.push("--full-path".into());
    }
    if is_relative_path_pattern {
        let mut escaped = String::new();
        for c in search_path.trim_end_matches('/').chars() {
            if matches!(c, '\\' | '*' | '?' | '[' | ']' | '{' | '}') {
                escaped.push('\\');
            }
            escaped.push(c);
        }
        effective = format!("{escaped}/{effective}");
        if ignore_case {
            args.push("--ignore-case".into());
        }
    }
    args.extend(["--".into(), effective, search_path.clone()]);

    let mut child = match Command::new(&fd)
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => return Ok(Err(format!("Failed to run fd: {}", spawn_message(&e, &fd)))),
    };
    let stderr = child.stderr.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = pipe.read_to_end(&mut buf);
            String::from_utf8_lossy(&buf).into_owned()
        })
    });
    let stdout = BufReader::new(child.stdout.take().expect("piped stdout"));
    let mut stored: Vec<String> = Vec::new();
    let mut result_count = 0f64;
    let mut output_bytes: u64 = 0;
    let mut result_limit_reached = false;
    for raw in stdout.split(b'\n') {
        let Ok(raw) = raw else { break };
        let raw = String::from_utf8_lossy(&raw);
        let line = super::schema::js_trim(raw.strip_suffix('\r').unwrap_or(&raw));
        if line.is_empty() {
            continue;
        }
        let result = relativize(line, &search_path);
        if result_count == effective_limit {
            result_limit_reached = true;
            continue;
        }
        result_count += 1.0;
        if output_bytes <= DEFAULT_MAX_BYTES + 1 {
            output_bytes += result.len() as u64 + 1;
            stored.push(result);
        } else {
            output_bytes += result.len() as u64 + 1;
        }
    }
    let code = child.wait().ok().and_then(|s| s.code());
    let stderr = stderr.and_then(|h| h.join().ok()).unwrap_or_default();
    if code != Some(0) && result_count == 0.0 {
        let trimmed = super::schema::js_trim(&stderr);
        let message = if trimmed.is_empty() {
            format!(
                "fd exited with code {}",
                code.map_or("null".into(), |c| c.to_string())
            )
        } else {
            trimmed.to_string()
        };
        return Ok(Err(message));
    }
    if result_count == 0.0 {
        return Ok(Ok(ToolOutcome::text(
            "No files found matching pattern",
            None,
        )));
    }
    let mut truncation = truncate_head(&stored.join("\n"), MAX_SAFE_INTEGER, DEFAULT_MAX_BYTES);
    truncation.total_lines = result_count as u64;
    truncation.total_bytes = output_bytes - 1;
    let mut output = truncation.content.clone();
    let mut details = Map::new();
    let mut notices = Vec::new();
    if result_limit_reached {
        notices.push(format!(
            "{} results limit reached. Use limit={} for more, or refine pattern",
            num(effective_limit),
            num(effective_limit * 2.0)
        ));
        details.insert(
            "resultLimitReached".into(),
            crate::js::number(effective_limit),
        );
    }
    if truncation.truncated {
        notices.push(format!("{} limit reached", format_size(DEFAULT_MAX_BYTES)));
        details.insert("truncation".into(), truncation.to_json());
    }
    if !notices.is_empty() {
        output.push_str(&format!("\n\n[{}]", notices.join(". ")));
    }
    let details = (!details.is_empty()).then_some(Value::Object(details));
    Ok(Ok(ToolOutcome::text(output, details)))
}
