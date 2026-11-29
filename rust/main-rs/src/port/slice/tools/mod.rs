//! The built-in tools read, bash, edit, write, grep, find and ls: their definitions as the model
//! sees them, their execution, and which of them a session enables.
//!
//! Ports `packages/coding-agent/src/core/tools/` (`index.ts`, `read.ts`, `bash.ts`, `edit.ts`,
//! `edit-diff.ts`, `write.ts`, `grep.ts`, `find.ts`, `ls.ts`, `truncate.ts`, `path-utils.ts`,
//! `output-accumulator.ts`), the argument preparation and validation that
//! `packages/agent/src/agent-loop.ts` runs before a tool (`packages/ai/src/utils/validation.ts`
//! over `packages/schema`), and the tool selection of `core/sdk.ts` / `core/agent-session.ts`.
//!
//! # API
//! - [`definitions`]`(cwd, names) -> Vec<Value>`: `{name, description, parameters,
//!   constrainedSampling?}` per name, as `toToolDeclaration` (packages/ai) writes it into the
//!   transcript and request. Names that are not ported are skipped.
//! - [`execute`]`(name, args, ctx) -> Result<ToolOutcome, Unsupported>`: one tool call as the agent
//!   loop runs it: `Tool <name> not found`, `prepareArguments`, schema validation with coercion,
//!   execution, thrown errors as `{content: [text], details: {}}`. `ToolOutcome::result` is the
//!   object the tool returned (`content`, `details`, `structuredContent`, `isError` in the TS key
//!   order, `undefined` keys left out), which json mode prints in `tool_execution_end`;
//!   `ToolOutcome::is_error` is the flag of the tool result message. `Err(Unsupported)` means the
//!   call needs something this port does not do (see below) and the glue must fall back to the
//!   original. No tool has side effects before it returns `Unsupported`.
//! - [`validate`] / [`run`]: the two halves of [`execute`], for the agent loop, which reports
//!   validation errors without a `durationMs` and times only [`run`].
//! - [`needs_download`]: whether grep/find would download rg/fd (checked before a session's
//!   first request, since a fallback after it would repeat the request).
//! - [`ToolContext`]: cwd, agent dir and the session values the TS tools read from their options
//!   and `ExtensionContext`. [`ToolContext::new`] fills the rest from the environment.
//! - [`resolve_enabled`]`(selection) -> Vec<String>`: the active built-in tools for `--tools`,
//!   `--exclude-tools`, `--no-tools`, `--no-builtin-tools` and the `defaultTools` setting, in
//!   activation order. [`tool_list_error`] / [`parse_tool_list`] are the CLI's checks of `--tools`.
//! - [`prompt_snippet`] / [`prompt_guidelines`]: what each tool adds to the system prompt.
//! - [`prepare_arguments_in_place`]: edit's `prepareArguments` mutates the tool call's own
//!   arguments object when it rewrites `edits`; the session must mirror that in its transcript.
//!
//! # Not ported (returns `Unsupported`)
//! - powershell (Windows only); images that need conversion (BMP) or resizing (over 2000px or
//!   4.5MB of base64), or whose dimensions cannot be read from the header; downloading rg/fd
//!   when they are missing and `PI_OFFLINE` is not set.
//! - Not detected, so the caller must fall back itself: image reads when the model sets
//!   `inputLimits.images.resize`, and `resolve_enabled` results that contain `powershell`.
//! - Sessions always pass `ToolContext::session_env`: the TS bash tool gets an
//!   `ExtensionContext` there, so `PI_SESSION_ID` and friends are set.
//! - Abort signals: calls run to completion. The file mutation queue is not needed because calls
//!   run one at a time.

#![forbid(unsafe_code)]

pub mod bash;
mod collate;
pub mod edit;
mod find;
mod grep;
pub mod jsdiff;
mod ls;
pub mod path_utils;
mod read;
mod schema;
pub mod truncate;
mod write;

use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

/// A tool call's result: the object the TS tool resolved with (or `createErrorToolResult` for a
/// thrown error), and whether the tool result message is an error.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolOutcome {
    pub result: Value,
    pub is_error: bool,
}

impl ToolOutcome {
    /// The `content` blocks.
    pub fn content(&self) -> &Value {
        &self.result["content"]
    }

    /// The `details`, `None` when the tool returned `undefined`.
    pub fn details(&self) -> Option<&Value> {
        self.result.get("details")
    }

    /// A thrown error: `{content: [{type: "text", text}], details: {}}`.
    pub(crate) fn error(message: impl Into<String>) -> Self {
        ToolOutcome {
            result: json!({"content": [{"type": "text", "text": message.into()}], "details": {}}),
            is_error: true,
        }
    }

    /// A resolved result: `{content, details?, structuredContent?, isError?}`.
    pub(crate) fn ok(
        content: Value,
        details: Option<Value>,
        structured: Option<Value>,
        is_error: bool,
    ) -> Self {
        let mut result = Map::new();
        result.insert("content".into(), content);
        if let Some(details) = details {
            result.insert("details".into(), details);
        }
        if let Some(structured) = structured {
            result.insert("structuredContent".into(), structured);
        }
        if is_error {
            result.insert("isError".into(), Value::Bool(true));
        }
        ToolOutcome {
            result: Value::Object(result),
            is_error,
        }
    }

    /// A one-text-block result, `details` and `structuredContent` left out.
    pub(crate) fn text(text: impl Into<String>, details: Option<Value>) -> Self {
        Self::ok(text_content(text), details, None, false)
    }
}

pub(crate) fn text_content(text: impl Into<String>) -> Value {
    json!([{"type": "text", "text": text.into()}])
}

/// The call needs behavior this port does not have; run the original instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unsupported(pub String);

/// `PI_SESSION_ID` and friends, which the bash tool exposes to commands.
#[derive(Debug, Clone, Default)]
pub struct SessionEnv {
    pub session_id: String,
    pub session_file: Option<String>,
    /// `(provider, model id)` of the current model.
    pub model: Option<(String, String)>,
    pub thinking_level: Option<String>,
}

/// What the TS tools read from their options, the `ExtensionContext` and the environment.
pub struct ToolContext<'a> {
    /// The session cwd (`ctx.cwd || cwd`).
    pub cwd: PathBuf,
    /// The agent dir (`getAgentDir()`): rg and fd are looked up in its `bin`, which bash also
    /// puts on `PATH`.
    pub agent_dir: PathBuf,
    /// `PI_OFFLINE`: a missing rg or fd is not downloaded.
    pub offline: bool,
    /// The process environment the tools pass on (bash and its `PATH`).
    pub env: Vec<(String, String)>,
    /// `settings.images.autoResize` (read).
    pub auto_resize_images: bool,
    /// The current model's id when it has no image input (read's `imageUnsupportedByModel`).
    pub model_without_images: Option<String>,
    /// `settings.shellCommandPrefix` and `settings.shellPath` (bash).
    pub shell_command_prefix: Option<String>,
    pub shell_path: Option<String>,
    /// Session values for bash, `None` without an `ExtensionContext`.
    pub session_env: Option<SessionEnv>,
    /// `onUpdate` of the agent loop: bash's partial results (`tool_execution_update`).
    pub on_update: Option<Box<dyn FnMut(Value) + 'a>>,
}

impl ToolContext<'_> {
    /// A context for `cwd` with the agent dir, offline flag and environment of this process.
    pub fn new(cwd: &Path) -> Self {
        let env: Vec<(String, String)> = std::env::vars_os()
            .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
            .collect();
        let get = |key: &str| env.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone());
        let home = get("HOME").unwrap_or_default();
        let agent_dir = match get("PI_CODING_AGENT_DIR").filter(|v| !v.is_empty()) {
            Some(dir) => PathBuf::from(path_utils::expand_tilde(&dir, &home)),
            None => Path::new(&home).join(".pi").join("agent"),
        };
        let offline = get("PI_OFFLINE").is_some_and(|v| {
            v == "1" || v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("yes")
        });
        ToolContext {
            cwd: cwd.to_path_buf(),
            agent_dir,
            offline,
            env,
            auto_resize_images: true,
            model_without_images: None,
            shell_command_prefix: None,
            shell_path: None,
            session_env: None,
            on_update: None,
        }
    }

    pub(crate) fn env_var(&self, key: &str) -> Option<&str> {
        self.env
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    pub(crate) fn home(&self) -> String {
        self.env_var("HOME").unwrap_or_default().to_string()
    }

    pub(crate) fn bin_dir(&self) -> PathBuf {
        self.agent_dir.join("bin")
    }
}

/// The tools this module ports, in `createAllToolDefinitions` order (powershell left out).
pub const PORTED: [&str; 7] = ["read", "bash", "edit", "write", "grep", "find", "ls"];

/// Every built-in tool name, in registry order (`createAllToolDefinitions`).
pub const ALL_TOOL_NAMES: [&str; 8] = [
    "read",
    "bash",
    "powershell",
    "edit",
    "write",
    "grep",
    "find",
    "ls",
];

const DEFINITIONS: &str = include_str!("definitions.jsonl");

fn definition(name: &str) -> Option<Value> {
    let index = PORTED.iter().position(|n| *n == name)?;
    let line = DEFINITIONS.lines().nth(index)?;
    serde_json::from_str(line).ok()
}

/// Tool declarations for `names`, as `toToolDeclaration` builds them.
pub fn definitions(_cwd: &Path, names: &[&str]) -> Vec<Value> {
    names.iter().filter_map(|name| definition(name)).collect()
}

/// `promptSnippet` of a tool.
pub fn prompt_snippet(name: &str) -> Option<&'static str> {
    Some(match name {
        "read" => "Read file contents",
        "bash" => "Execute bash commands (ls, grep, find, etc.)",
        "edit" => {
            "Make precise file edits with exact text replacement, including multiple disjoint edits in one call"
        }
        "write" => "Create or overwrite files",
        "grep" => "Search file contents for patterns (respects .gitignore)",
        "find" => "Find files by glob pattern (respects .gitignore)",
        "ls" => "List directory contents",
        _ => return None,
    })
}

/// `promptGuidelines` of a tool (bash's only while session values are exposed, which is the
/// default).
pub fn prompt_guidelines(name: &str) -> &'static [&'static str] {
    match name {
        "read" => &["Use read to examine files instead of cat or sed."],
        "bash" => {
            &["You can inspect PI_* environment variables for current model and session details."]
        }
        "edit" => &[
            "Use edit for targeted changes. Batch changes to one file in a single call.",
            "Each edits[].oldText must exactly and uniquely match the original file. Keep matches short and non-overlapping; merge nearby changes without including large unchanged regions.",
        ],
        "write" => &["Use write only for new files or complete rewrites."],
        _ => &[],
    }
}

/// Edit's `prepareArguments` applied to the tool call's own arguments, as the TS does when it
/// rewrites `edits` in place. Returns the arguments the agent loop validates.
pub fn prepare_arguments_in_place(name: &str, args: &mut Value) -> Value {
    if name == "edit" {
        edit::prepare_arguments(args)
    } else {
        args.clone()
    }
}

/// Runs one tool call as the agent loop does. `name` must be an enabled tool: the caller
/// reports `Tool <name> not found` for tools that are not active.
pub fn execute(
    name: &str,
    args: &Value,
    ctx: &mut ToolContext,
) -> Result<ToolOutcome, Unsupported> {
    if name == "powershell" {
        return Err(Unsupported("powershell tool".into()));
    }
    match validate(name, args) {
        Ok(params) => run(name, &params, ctx),
        Err(outcome) => Ok(outcome),
    }
}

/// The steps of [`execute`] before the tool runs (`prepareToolCall`): `prepareArguments` and
/// schema validation with coercion. `Err` is the immediate error result (unknown tool or
/// validation failure), which the agent loop reports without a `durationMs`.
pub fn validate(name: &str, args: &Value) -> Result<Value, ToolOutcome> {
    let Some(schema) = definition(name).map(|d| d["parameters"].clone()) else {
        return Err(ToolOutcome::error(format!("Tool {name} not found")));
    };
    let mut received = args.clone();
    let prepared = prepare_arguments_in_place(name, &mut received);
    schema::parse(&schema, &prepared).map_err(|errors| {
        ToolOutcome::error(format!(
            "Validation failed for tool \"{name}\":\n{errors}\n\nReceived arguments:\n{}",
            schema::stringify_pretty(&prepared)
        ))
    })
}

/// Runs a tool on the arguments [`validate`] returned; thrown errors become error results.
pub fn run(name: &str, params: &Value, ctx: &mut ToolContext) -> Result<ToolOutcome, Unsupported> {
    let outcome = match name {
        "read" => read::execute(params, ctx)?,
        "bash" => bash::execute(params, ctx)?,
        "edit" => edit::execute(params, ctx),
        "write" => write::execute(params, ctx),
        "grep" => grep::execute(params, ctx)?,
        "find" => find::execute(params, ctx)?,
        "ls" => ls::execute(params, ctx),
        _ => return Ok(ToolOutcome::error(format!("Tool {name} not found"))),
    };
    Ok(outcome.unwrap_or_else(ToolOutcome::error))
}

/// Whether running `name` may need a download this port does not do: rg (grep) or fd (find)
/// missing while not offline. The session checks this before its first request.
pub fn needs_download(name: &str, ctx: &ToolContext) -> bool {
    let binary = match name {
        "grep" => "rg",
        "find" => "fd",
        _ => return false,
    };
    grep::ensure_tool(ctx, binary).is_err()
}

// ---------------------------------------------------------------------------------------------
// Tool selection (core/sdk.ts, core/agent-session.ts, core/settings-manager.ts)
// ---------------------------------------------------------------------------------------------

/// The tool options of a session.
#[derive(Debug, Clone, Default)]
pub struct ToolSelection {
    /// `--tools` (already checked with [`tool_list_error`]).
    pub tools: Option<Vec<String>>,
    /// `--exclude-tools`.
    pub exclude_tools: Option<Vec<String>>,
    /// `--no-tools` (`"all"`) or `--no-builtin-tools` (`"builtin"`).
    pub no_tools: Option<NoTools>,
    /// The merged `defaultTools` setting, raw (`settingsManager.getDefaultTools()` resolves it).
    pub default_tools_setting: Option<Vec<String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoTools {
    All,
    Builtin,
}

/// `DEFAULT_TOOL_NAMES`.
pub const DEFAULT_TOOL_NAMES: [&str; 4] = ["read", "bash", "edit", "write"];

fn is_tool_modifier(entry: &str) -> bool {
    entry.starts_with('+') || entry.starts_with('-')
}

/// `getToolListError`.
pub fn tool_list_error(entries: &[String]) -> Option<String> {
    let modifiers: Vec<&String> = entries.iter().filter(|e| is_tool_modifier(e)).collect();
    if modifiers.is_empty() {
        return None;
    }
    if modifiers.len() < entries.len() {
        return Some("tool names cannot be mixed with +name or -name entries".into());
    }
    modifiers
        .iter()
        .find(|e| e.contains('*'))
        .map(|p| format!("+name and -name entries take exact tool names, not patterns: {p}"))
}

/// The value of `--tools`: split on commas, trimmed, empty entries dropped, then checked.
/// `Err` is the diagnostic without the `--tools: ` prefix.
pub fn parse_tool_list(value: &str) -> Result<Vec<String>, String> {
    let tools: Vec<String> = value
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    match tool_list_error(&tools) {
        Some(error) => Err(error),
        None => Ok(tools),
    }
}

/// `applyToolModifiers`.
fn apply_tool_modifiers(base: &[String], entries: &[String]) -> Vec<String> {
    let mut tools = base.to_vec();
    for entry in entries.iter().filter(|e| is_tool_modifier(e)) {
        let name = &entry[1..];
        let index = tools.iter().position(|t| t == name);
        if entry.starts_with('+') && index.is_none() && !name.is_empty() {
            tools.push(name.to_string());
        } else if let (true, Some(i)) = (entry.starts_with('-'), index) {
            tools.remove(i);
        }
    }
    tools
}

/// `resolveDefaultTools` of the merged `defaultTools` setting.
fn resolve_default_tools(entries: &[String]) -> Vec<String> {
    let plain: Vec<String> = entries
        .iter()
        .filter(|e| !is_tool_modifier(e))
        .cloned()
        .collect();
    let base = if !plain.is_empty() || entries.is_empty() {
        plain
    } else {
        DEFAULT_TOOL_NAMES.iter().map(|s| s.to_string()).collect()
    };
    apply_tool_modifiers(&base, entries)
}

/// `createToolNameMatcher`: exact names, or patterns where `*` matches anything.
fn tool_name_matches(entries: &[String], name: &str) -> bool {
    entries.iter().any(|entry| {
        if !entry.contains('*') {
            return entry == name;
        }
        let parts: Vec<&str> = entry.split('*').collect();
        let (first, last) = (parts[0], parts[parts.len() - 1]);
        if !name.starts_with(first)
            || name.len() < first.len() + last.len()
            || !name.ends_with(last)
        {
            return false;
        }
        let mut rest = &name[first.len()..name.len() - last.len()];
        for part in &parts[1..parts.len() - 1] {
            match rest.find(part) {
                Some(i) => rest = &rest[i + part.len()..],
                None => return false,
            }
        }
        true
    })
}

/// The active built-in tools at startup, in the order the session declares them. Extension,
/// custom and MCP tools are not considered (the slice runs without them).
pub fn resolve_enabled(selection: &ToolSelection) -> Vec<String> {
    let default_tool_names: Vec<String> = if selection.no_tools.is_some() {
        Vec::new()
    } else {
        match &selection.default_tools_setting {
            Some(setting) => resolve_default_tools(setting),
            None => DEFAULT_TOOL_NAMES.iter().map(|s| s.to_string()).collect(),
        }
    };
    let modifiers = selection
        .tools
        .as_ref()
        .filter(|tools| tools.iter().any(|t| is_tool_modifier(t)));
    let selected = match modifiers {
        Some(modifiers) => Some(apply_tool_modifiers(&default_tool_names, modifiers)),
        None => selection.tools.clone(),
    };
    let allowed: Option<Vec<String>> = match modifiers {
        Some(_) => {
            (selection.no_tools == Some(NoTools::All)).then(|| selected.clone().unwrap_or_default())
        }
        None => selection
            .tools
            .clone()
            .or_else(|| (selection.no_tools == Some(NoTools::All)).then(Vec::new)),
    };
    let excluded = |name: &str| {
        selection
            .exclude_tools
            .as_ref()
            .is_some_and(|e| tool_name_matches(e, name))
    };
    let is_allowed =
        |name: &str| !excluded(name) && allowed.as_ref().is_none_or(|a| tool_name_matches(a, name));
    let initial: Vec<String> = selected
        .unwrap_or(default_tool_names)
        .into_iter()
        .filter(|name| !excluded(name))
        .collect();
    // _refreshToolRegistry: the initial names still allowed, then every registered tool the
    // allowlist names or matches.
    let mut next: Vec<String> = initial.into_iter().filter(|n| is_allowed(n)).collect();
    if let Some(allowed) = &allowed {
        for name in ALL_TOOL_NAMES {
            if is_allowed(name) && tool_name_matches(allowed, name) {
                next.push(name.to_string());
            }
        }
    }
    let mut active: Vec<String> = Vec::new();
    for name in next {
        if ALL_TOOL_NAMES.contains(&name.as_str()) && is_allowed(&name) && !active.contains(&name) {
            active.push(name);
        }
    }
    active
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn resolves_tool_selection() {
        let resolve = |tools: Option<&[&str]>, exclude: Option<&[&str]>, no: Option<NoTools>| {
            resolve_enabled(&ToolSelection {
                tools: tools.map(strings),
                exclude_tools: exclude.map(strings),
                no_tools: no,
                default_tools_setting: None,
            })
        };
        assert_eq!(
            resolve(None, None, None),
            strings(&["read", "bash", "edit", "write"])
        );
        assert_eq!(
            resolve(Some(&["ls", "read", "gr*"]), None, None),
            strings(&["ls", "read", "grep"])
        );
        assert_eq!(
            resolve(None, Some(&["b*"]), None),
            strings(&["read", "edit", "write"])
        );
        assert_eq!(
            resolve(None, None, Some(NoTools::All)),
            Vec::<String>::new()
        );
        assert_eq!(
            resolve(None, None, Some(NoTools::Builtin)),
            Vec::<String>::new()
        );
        assert_eq!(
            resolve(Some(&["+grep", "-bash"]), None, None),
            strings(&["read", "edit", "write", "grep"])
        );
        assert_eq!(
            resolve(Some(&["+grep"]), None, Some(NoTools::All)),
            strings(&["grep"])
        );
        assert_eq!(resolve(Some(&["nosuch"]), None, None), Vec::<String>::new());
        assert_eq!(
            parse_tool_list(" read, ,ls ").unwrap(),
            strings(&["read", "ls"])
        );
        assert!(parse_tool_list("read,+ls").is_err());
        assert!(tool_name_matches(&strings(&["*e*"]), "read"));
        assert!(!tool_name_matches(&strings(&["r*x"]), "read"));
    }
}
