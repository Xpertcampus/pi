//! Port of `core/tools/ls.ts`.

use super::path_utils::{fs_error, path_exists, resolve_to_cwd};
use super::truncate::{DEFAULT_MAX_BYTES, MAX_SAFE_INTEGER, format_size, truncate_head};
use super::{ToolContext, ToolOutcome};
use crate::js::number_to_string as num;
use serde_json::{Map, Value};

const DEFAULT_LIMIT: f64 = 500.0;

pub fn execute(params: &Value, ctx: &ToolContext) -> Result<ToolOutcome, String> {
    let path = params
        .get("path")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let dir = resolve_to_cwd(path.unwrap_or("."), &ctx.cwd, &ctx.home())?;
    let limit = params
        .get("limit")
        .and_then(Value::as_f64)
        .unwrap_or(DEFAULT_LIMIT);
    let effective_limit = limit.floor().max(1.0);
    if !path_exists(&dir) {
        return Err(format!("Path not found: {dir}"));
    }
    let stat = std::fs::metadata(&dir).map_err(|e| fs_error(&e, "stat", Some(&dir)))?;
    if !stat.is_dir() {
        return Err(format!("Not a directory: {dir}"));
    }
    let mut entries: Vec<String> = match std::fs::read_dir(&dir) {
        Ok(read) => read
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect(),
        Err(e) => {
            return Err(format!(
                "Cannot read directory: {}",
                fs_error(&e, "scandir", Some(&dir))
            ));
        }
    };
    crate::js::sort(&mut entries, |a, b| {
        super::collate::compare(&a.to_lowercase(), &b.to_lowercase()) as i8 as f64
    });
    let mut results: Vec<String> = Vec::new();
    let mut entry_limit_reached = false;
    for entry in entries {
        if results.len() as f64 >= effective_limit {
            entry_limit_reached = true;
            break;
        }
        let full = format!("{}/{entry}", dir.trim_end_matches('/'));
        let Ok(meta) = std::fs::metadata(&full) else {
            continue;
        };
        let suffix = if meta.is_dir() { "/" } else { "" };
        results.push(format!("{entry}{suffix}"));
    }
    if results.is_empty() {
        return Ok(ToolOutcome::text("(empty directory)", None));
    }
    let truncation = truncate_head(&results.join("\n"), MAX_SAFE_INTEGER, DEFAULT_MAX_BYTES);
    let mut output = truncation.content.clone();
    let mut details = Map::new();
    let mut notices = Vec::new();
    if entry_limit_reached {
        notices.push(format!(
            "{} entries limit reached. Use limit={} for more",
            num(effective_limit),
            num(effective_limit * 2.0)
        ));
        details.insert(
            "entryLimitReached".into(),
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
    Ok(ToolOutcome::text(output, details))
}
