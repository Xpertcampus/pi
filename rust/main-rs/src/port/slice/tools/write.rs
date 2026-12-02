//! Port of `core/tools/write.ts`.

use super::path_utils::{fs_error, resolve_to_cwd};
use super::{ToolContext, ToolOutcome};
use serde_json::Value;

pub fn execute(params: &Value, ctx: &ToolContext) -> Result<ToolOutcome, String> {
    let path = params["path"].as_str().unwrap_or_default();
    let content = params["content"].as_str().unwrap_or_default();
    let absolute = resolve_to_cwd(path, &ctx.cwd, &ctx.home())?;
    let dir = match absolute.rfind('/') {
        Some(0) => "/".to_string(),
        Some(i) => absolute[..i].to_string(),
        None => ".".to_string(),
    };
    mkdir_recursive(&dir)?;
    std::fs::write(&absolute, content).map_err(|e| fs_error(&e, "open", Some(&absolute)))?;
    Ok(ToolOutcome::text(
        format!("Successfully wrote to {path}"),
        None,
    ))
}

/// `fs.mkdir(dir, {recursive: true})`: Node reports the error at the path it was creating,
/// and `EEXIST` when an ancestor is a file.
fn mkdir_recursive(dir: &str) -> Result<(), String> {
    match std::fs::metadata(dir) {
        Ok(m) if m.is_dir() => return Ok(()),
        Ok(_) => {
            return Err(format!("EEXIST: file already exists, mkdir '{dir}'"));
        }
        Err(_) => {}
    }
    std::fs::create_dir_all(dir).map_err(|e| fs_error(&e, "mkdir", Some(dir)))
}
