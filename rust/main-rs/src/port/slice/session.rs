//! Print mode from a prepared startup to its output: the system prompt with context files, the
//! prompts (stdin and `@file` text included), the agent loop, the session events, and what text
//! and json mode print.
//!
//! Ports `packages/coding-agent/src/core/system-prompt.ts`, `core/resource-loader.ts`
//! (`loadProjectContextFiles`, `resolvePromptInput`), `cli/file-processor.ts` and
//! `cli/initial-message.ts`, `packages/agent/src/agent-loop.ts` and `agent.ts` (`prompt`,
//! `runAgentLoop`, `declareToolChanges`, `streamAssistantResponse`), the prompt path of
//! `core/agent-session.ts` (`prompt`, `_prepareRun`, `_preparePromptAndToolLoadout`, the
//! `agent_end`/`agent_settled` events), the in-memory session header of `core/session-manager.ts`,
//! `modes/print-mode.ts` and `modes/json-event.ts`.
//!
//! Also ports the tool execution of `agent-loop.ts` (`executeToolCallsParallel`,
//! `prepareToolCall`, `failToolCallsFromTruncatedMessage`, the `tool_execution_*` events and
//! tool result messages), the retry and post-run checks of `agent-session.ts`
//! (`_handlePostAgentRun`, `_prepareRetry`, `_omitRecoveryAttempt`, `_willRetryAfterAgentEnd`,
//! the compaction triggers of `_checkCompaction`), and the writing side of
//! `core/session-manager.ts` (`newSession`, `_persist`, `append*`).
//!
//! API:
//! - [`run_print_mode`]`(&Prepared, &Context, write) -> Result<exit code, `[`Unsupported`]`>`: the
//!   whole print-mode run of `main()` after startup, the startup outcome's output included. The
//!   caller applies the startup effects first; `write(`[`Stream`]`, text)` gets the output as the
//!   original writes it, and the session file is written while the run goes. `Err` (run the
//!   original) only ever comes before the first model request, and then nothing was written.
//! - [`build_system_prompt_sections`]`(&SystemPromptOptions)`, [`load_context_files`],
//!   [`resolve_prompt_input`]: the system prompt pieces.
//! - [`Session`]: the agent session (`prompt`, its events and transcript, tool calls, retries
//!   with `settings.retry`), on openai-completions (`ai`) or Anthropic Messages (`anthropic`).
//!   The request auth comes from `config`'s `Registry::request_auth`, again for each request.
//! - [`SessionLog`]: the session header, entries and file.
//!
//! # Decided before the first request
//! Once a request was sent the run must not fall back: the original would send it again (a
//! duplicate paid call). [`run_print_mode`] therefore declines, before any request: modes other
//! than print and json, `--verbose`, powershell, `read` with a model whose
//! `inputLimits.images.resize` differs from read's defaults, prompts that are empty or start
//! with `/` (all of them, not just the first), image `@file`s, linked git worktrees, request
//! auth that does not resolve (a failing `!command`, a missing variable; `prompt()`'s own check
//! `No API key found for <provider>.` and the auth.json read error are ported), models
//! [`ai::check_provider`] rejects, non-http base URLs and proxies
//! ([`ai::check_transport`]), connection failures on the first request that the port cannot
//! word (`ai::Response::unsent`: TLS and the like, nothing sent yet), a first context within twice the compaction reserve of the
//! threshold, and grep/find when rg/fd would be downloaded. Startup (`config`) declines
//! existing `--session` files, session ids other than "no session exists at all",
//! `--continue`, `--resume` and `--session-dir`.
//!
//! # After the first request
//! Provider errors (HTTP status, connection failures, error events, error finish reasons) are
//! assistant messages with `stopReason: "error"`, retried as the original does (three times,
//! 2s/4s/8s, `auto_retry_*` and `context_edit` entries), then reported (text mode: the error on
//! stderr, exit 1). `length` stops fail their tool calls and print the truncation notice. What
//! is still not ported ends the run with [`stopped`]'s message and exit code 1, json events and
//! session entries kept as far as they got: compaction (context overflow, recoverable `length`,
//! the threshold; between turns and after the last estimate with twice the reserve as margin),
//! tool calls that return `Unsupported` (images that need resizing), follow-up requests
//! `ai::build_request` cannot build, and session file write errors. Responses `ai` cannot read
//! become error messages (see `ai::stream`).
//!
//! # Output
//! [`Printer`] holds everything back until the first request goes out (or fails to connect in
//! a way the port words), so a declined run has written nothing; from then on json events are
//! written as they happen, each line flushed, as `writeRawStdout` does per event. The original
//! serializes the events of a response after the network read that produced them (see
//! `ai::Progress`), so for a response that arrives in one read `message_start` shows the final
//! content and every `message_update` the final usage. Text mode writes the last message's
//! text when the run ends, as `runPrintMode` does.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use super::ai::{self, Provider};
use super::anthropic;
use super::config::auth::RequestAuth;
use super::config::settings::RetrySettings;
use super::config::{self, AppMode, Context, Model, Prepared, SessionTarget};
use super::http;
use super::tools;

mod compaction;
pub use compaction::{CompactError, Compacted};

/// The run needs behavior this port does not have; run the original instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unsupported(pub String);

impl From<ai::Failure> for Unsupported {
    fn from(f: ai::Failure) -> Self {
        Unsupported(f.0)
    }
}

fn unsupported<T>(why: impl Into<String>) -> Result<T, Unsupported> {
    Err(Unsupported(why.into()))
}

/// Which stream a piece of output goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stream {
    Stdout,
    Stderr,
}

/// Writes one piece of output.
pub type Sink<'a> = &'a mut dyn FnMut(Stream, &str);

/// Where a run prints: held back while the run may still fall back to the original, then
/// written as it comes. Without a writer (tests) nothing is written.
#[derive(Default)]
pub struct Printer<'a> {
    write: Option<Sink<'a>>,
    held: Vec<(Stream, String)>,
    live: bool,
}

impl<'a> Printer<'a> {
    pub fn new(write: Sink<'a>) -> Self {
        Printer {
            write: Some(write),
            ..Printer::default()
        }
    }

    pub fn print(&mut self, to: Stream, text: &str) {
        match &mut self.write {
            _ if text.is_empty() => {}
            Some(write) if self.live => write(to, text),
            _ => self.held.push((to, text.to_string())),
        }
    }

    /// From now on the run cannot fall back: write what was held, and the rest as it comes.
    pub fn commit(&mut self) {
        self.live = true;
        for (to, text) in std::mem::take(&mut self.held) {
            self.print(to, &text);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// System prompt (core/system-prompt.ts)
// ---------------------------------------------------------------------------------------------

/// `BuildSystemPromptOptions` as the session fills them (no skills, hidden tools or extension
/// sections).
#[derive(Debug, Clone, Default)]
pub struct SystemPromptOptions {
    pub custom_prompt: Option<String>,
    pub selected_tools: Vec<String>,
    pub append_system_prompt: String,
    pub cwd: String,
    /// `(path, content)`.
    pub context_files: Vec<(String, String)>,
    /// The coding-agent package folder (`getPackageDir()`).
    pub package_dir: PathBuf,
}

/// `buildRules`.
fn build_rules(selected: &[String]) -> String {
    let mut rules: Vec<String> = Vec::new();
    let mut add = |rule: &str| {
        let rule = config::json::js_trim(rule);
        if !rule.is_empty() && !rules.iter().any(|r| r == rule) {
            rules.push(rule.to_string());
        }
    };
    let has = |name: &str| selected.iter().any(|s| s == name);
    let (bash, powershell) = (has("bash"), has("powershell"));
    if (bash || powershell) && !has("grep") && !has("find") && !has("ls") {
        add(match (bash, powershell) {
            (true, true) => {
                "Use bash or PowerShell for file operations like listing, searching, and finding files"
            }
            (false, true) => {
                "Use PowerShell for file operations like listing, searching, and finding files"
            }
            _ => "Use bash for file operations like ls, rg, find",
        });
    }
    for name in selected {
        for rule in tools::prompt_guidelines(name) {
            add(rule);
        }
    }
    add("Be concise in your responses");
    add("Show file paths clearly when working with files");
    rules
        .iter()
        .map(|r| format!("- {r}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// `buildSystemPromptSections`: `preamble` untagged, every other section wrapped in its tag.
pub fn build_system_prompt_sections(options: &SystemPromptOptions) -> Map<String, Value> {
    let mut raw: Vec<(&str, String)> = Vec::new();
    match options.custom_prompt.as_deref().filter(|p| !p.is_empty()) {
        Some(custom) => raw.push(("preamble", custom.to_string())),
        None => {
            raw.push((
                "preamble",
                "You are a coding assistant running inside pi, a coding agent harness. Help users inspect files, run commands, and modify code.".into(),
            ));
            let visible: Vec<String> = options
                .selected_tools
                .iter()
                .filter_map(|name| tools::prompt_snippet(name).map(|s| format!("- {name}: {s}")))
                .collect();
            let list = if visible.is_empty() {
                "(none)".to_string()
            } else {
                visible.join("\n")
            };
            raw.push((
                "tools",
                format!("{list}\n\nAdditional tools may be available."),
            ));
            raw.push(("rules", build_rules(&options.selected_tools)));
            let p = |name: &str| options.package_dir.join(name).display().to_string();
            raw.push(("docs", format!("Pi documentation (read only when the user asks about the harness itself, its SDK, extensions, themes, skills, or TUI):
- Main documentation: {}
- Additional docs: {}
- Examples: {} (extensions, custom tools, SDK)
- When reading pi docs or examples, resolve docs/... under Additional docs and examples/... under Examples, not the current working directory
- When asked about: extensions (docs/extensions.md, examples/extensions/), themes (docs/themes.md), skills (docs/skills.md), prompt templates (docs/prompt-templates.md), TUI components (docs/tui.md), keybindings (docs/keybindings.md), SDK integrations (docs/sdk.md), custom providers (docs/custom-provider.md), adding models (docs/models.md), packages (docs/packages.md), environment variables (docs/environment-variables.md), MCP servers (docs/mcp.md), codemode scripts and non-LLM models such as classifiers and image models (docs/codemode.md)
- Before implementing harness changes, read the relevant docs and examples in full, following related cross-references.", p("README.md"), p("docs"), p("examples"))));
        }
    }
    if !options.append_system_prompt.is_empty() {
        raw.push(("addendum", options.append_system_prompt.clone()));
    }
    if !options.context_files.is_empty() {
        let mut parts = vec!["Project-specific instructions and guidelines:".to_string()];
        parts.extend(options.context_files.iter().map(|(path, content)| {
            format!("<project_instructions path=\"{path}\">\n{content}\n</project_instructions>")
        }));
        raw.push(("project_context", parts.join("\n\n")));
    }
    raw.push(("cwd", options.cwd.replace('\\', "/")));
    let mut sections = Map::new();
    for (name, content) in raw {
        let text = if name == "preamble" {
            content
        } else {
            format!("<{name}>\n{content}\n</{name}>")
        };
        sections.insert(name.into(), json!(text));
    }
    sections
}

/// `diffSystemPromptSections`.
fn diff_sections(
    previous: &Map<String, Value>,
    current: &Map<String, Value>,
) -> Option<Map<String, Value>> {
    let mut patch = Map::new();
    for (name, text) in current {
        if previous.get(name) != Some(text) {
            patch.insert(name.clone(), text.clone());
        }
    }
    for name in previous.keys() {
        if !current.contains_key(name) {
            patch.insert(name.clone(), Value::Null);
        }
    }
    (!patch.is_empty()).then_some(patch)
}

/// `loadContextFileFromDir`.
fn context_file_in(dir: &Path) -> Result<Option<(String, String)>, Unsupported> {
    for name in [
        "AGENTS.override.md",
        "AGENTS.md",
        "AGENTS.MD",
        "CLAUDE.md",
        "CLAUDE.MD",
    ] {
        let path = dir.join(name);
        if !path.exists() || !path.metadata().is_ok_and(|m| m.is_file()) {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            return unsupported("unreadable context file");
        };
        let text = String::from_utf8_lossy(&bytes);
        return Ok(Some((
            path.display().to_string(),
            config::json::strip_bom(&text).to_string(),
        )));
    }
    Ok(None)
}

/// `loadProjectContextFiles`: the agent dir's file, then the ancestors' from the root down.
pub fn load_context_files(
    cwd: &Path,
    agent_dir: &Path,
) -> Result<Vec<(String, String)>, Unsupported> {
    let mut files: Vec<(String, String)> = context_file_in(agent_dir)?.into_iter().collect();
    let mut ancestors: Vec<(String, String)> = Vec::new();
    for dir in cwd.ancestors() {
        // A `.git` file marks a linked worktree, whose context file may shadow the main repo's.
        if dir.join(".git").is_file() {
            return unsupported("linked git worktree");
        }
        if let Some(file) = context_file_in(dir)?
            && !files.iter().chain(&ancestors).any(|(p, _)| *p == file.0)
        {
            ancestors.insert(0, file);
        }
    }
    files.extend(ancestors);
    Ok(files)
}

/// `resolvePromptInput`: the contents of the file `input` names, else `input` itself.
pub fn resolve_prompt_input(input: &str) -> Result<String, Unsupported> {
    if input.is_empty() || !Path::new(input).exists() {
        return Ok(input.to_string());
    }
    match std::fs::read(input) {
        Ok(bytes) => Ok(config::json::strip_bom(&String::from_utf8_lossy(&bytes)).to_string()),
        Err(_) => unsupported("unreadable prompt file"),
    }
}

// ---------------------------------------------------------------------------------------------
// Session file (core/session-manager.ts)
// ---------------------------------------------------------------------------------------------

/// `n` random bytes (`crypto.randomUUID` and `uuidv7` randomness).
fn random_bytes<const N: usize>() -> [u8; N] {
    use std::hash::{BuildHasher, RandomState};
    let mut bytes = [0u8; N];
    let read = std::fs::File::open("/dev/urandom")
        .and_then(|mut f| std::io::Read::read_exact(&mut f, &mut bytes));
    if read.is_err() {
        for chunk in bytes.chunks_mut(8) {
            let hash = RandomState::new().hash_one(ai::now_ms()).to_le_bytes();
            chunk.copy_from_slice(&hash[..chunk.len()]);
        }
    }
    bytes
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// `SessionManager` as print mode writes it: the header, entries with 8-hex ids chained by
/// `parentId`, and the file, created (`wx`) with every entry so far once the session holds a
/// user or assistant message, then appended to entry by entry.
pub struct SessionLog {
    pub header: Value,
    /// `fileEntries` after the header.
    entries: Vec<Value>,
    /// The session file, `None` for an in-memory session (`--no-session`).
    pub file: Option<PathBuf>,
    flushed: bool,
    leaf: Option<String>,
}

impl SessionLog {
    /// `newSession()` for `target`: a new uuidv7 id, and for a new file in a folder the
    /// `<timestamp>_<id>.jsonl` name.
    pub fn new(cwd: &str, target: &SessionTarget) -> Self {
        let mut header = session_header(cwd);
        if let SessionTarget::NewWithId { id, .. } = target {
            header["id"] = json!(id);
        }
        let file = match target {
            SessionTarget::InMemory => None,
            SessionTarget::File(path) | SessionTarget::Open { file: path, .. } => {
                Some(path.clone())
            }
            SessionTarget::NewIn(dir) | SessionTarget::NewWithId { dir, .. } => {
                let stamp = header["timestamp"]
                    .as_str()
                    .unwrap_or("")
                    .replace([':', '.'], "-");
                Some(dir.join(format!(
                    "{stamp}_{}.jsonl",
                    header["id"].as_str().unwrap_or("")
                )))
            }
        };
        SessionLog {
            header,
            entries: Vec::new(),
            file,
            flushed: false,
            leaf: None,
        }
    }

    /// `getEntries()`.
    pub fn entries(&self) -> &[Value] {
        &self.entries
    }

    pub fn session_id(&self) -> &str {
        self.header["id"].as_str().unwrap_or("")
    }

    /// `SessionManager.open(file)` of an existing file: its header and entries, the leaf at the last entry, and
    /// later entries appended to it. Declines what the port does not read: malformed lines, other versions
    /// (migrations), a file without a final line break (the original repairs it), and entries, message roles or
    /// content beyond plain conversations (compaction, branches, labels, custom and bash messages, images, edits
    /// that replace content).
    pub fn open(file: &Path) -> Result<SessionLog, Unsupported> {
        let bytes = std::fs::read(file).map_err(|e| Unsupported(format!("session file ({e})")))?;
        let text = String::from_utf8_lossy(&bytes);
        if !text.ends_with('\n') {
            return unsupported("session file without a final line break");
        }
        let mut lines = Vec::new();
        for line in text.split('\n') {
            if config::json::js_trim(line).is_empty() {
                continue;
            }
            let entry: Value = serde_json::from_str(line)
                .map_err(|_| Unsupported("session file with malformed lines".into()))?;
            lines.push(entry);
        }
        let header = lines.first().cloned().unwrap_or(Value::Null);
        if header["type"] != "session" || !header["id"].is_string() {
            return unsupported("not a session file");
        }
        if header["version"] != 3 {
            return unsupported("session file version");
        }
        let entries = lines.split_off(1);
        for entry in &entries {
            let ok = match entry["type"].as_str() {
                Some("model_change" | "thinking_level_change" | "session_info") => true,
                Some("context_edit") => entry["replacement"].is_null(),
                Some("message") => {
                    let m = &entry["message"];
                    let images = m["content"]
                        .as_array()
                        .is_some_and(|c| c.iter().any(|b| b["type"] == "image"));
                    matches!(
                        m["role"].as_str(),
                        Some("user" | "assistant" | "toolResult" | "system" | "bashExecution")
                    ) && !images
                }
                _ => false,
            };
            if !ok || !entry["id"].is_string() {
                return unsupported("session entries beyond a plain conversation");
            }
        }
        let leaf = entries
            .last()
            .and_then(|e| e["id"].as_str())
            .map(String::from);
        Ok(SessionLog {
            header,
            entries,
            file: Some(file.to_path_buf()),
            flushed: true,
            leaf,
        })
    }

    /// `getBranch()`: the entries from the root to the leaf.
    pub fn branch(&self) -> Vec<&Value> {
        self.branch_to(self.leaf.as_deref())
    }

    /// `getLeafId()`.
    pub fn leaf_id(&self) -> Option<&str> {
        self.leaf.as_deref()
    }

    /// `getBranch(leafId)`.
    fn branch_to(&self, leaf: Option<&str>) -> Vec<&Value> {
        let mut path = Vec::new();
        let mut current = leaf;
        while let Some(id) = current {
            let Some(entry) = self.entries.iter().find(|e| e["id"] == id) else {
                break;
            };
            path.push(entry);
            current = entry["parentId"].as_str();
        }
        path.reverse();
        path
    }

    /// `createBranchedSession(leafId)` without writing (`write_if_conversation` does; `open` declines labels and
    /// compaction, so neither is handled): a new id, the path to `leaf_id` chained by `parentId`, and for a saved
    /// session a new file in `dir` whose header names this one as its parent.
    pub fn branched(&self, leaf_id: &str, dir: Option<&Path>) -> SessionLog {
        let mut header = session_header(self.header["cwd"].as_str().unwrap_or(""));
        let mut parent_id = Value::Null;
        let entries = (self.branch_to(Some(leaf_id)).into_iter())
            .map(|entry| {
                let mut entry = entry.clone();
                entry["parentId"] = std::mem::replace(&mut parent_id, entry["id"].clone());
                entry
            })
            .collect();
        let file = self.file.as_ref().map(|previous| {
            header["parentSession"] = json!(previous.to_string_lossy());
            let stamp = header["timestamp"]
                .as_str()
                .unwrap_or("")
                .replace([':', '.'], "-");
            let name = format!("{stamp}_{}.jsonl", header["id"].as_str().unwrap_or(""));
            dir.or(previous.parent())
                .unwrap_or(Path::new("."))
                .join(name)
        });
        SessionLog {
            header,
            entries,
            file,
            flushed: false,
            leaf: Some(leaf_id.to_string()),
        }
    }

    /// `serializeSessionBranch(sessionManager, createTrailingEntries)`: a fresh header, then the branch linked as a
    /// chain and the trailing entries (given the last id and the header's time), as JSON lines.
    pub fn serialize_branch(&self, trailing: &dyn Fn(&Value, &str) -> Vec<Value>) -> String {
        let timestamp = iso_timestamp(ai::now_ms());
        let header = json!({"type": "session", "version": 3, "id": self.session_id(),
            "timestamp": timestamp, "cwd": self.header["cwd"]});
        let mut out = ai::stringify(&header) + "\n";
        let mut parent_id = Value::Null;
        for entry in self.branch() {
            let mut entry = entry.clone();
            entry["parentId"] = std::mem::replace(&mut parent_id, entry["id"].clone());
            out += &(ai::stringify(&entry) + "\n");
        }
        for entry in trailing(&parent_id, &timestamp) {
            out += &(ai::stringify(&entry) + "\n");
        }
        out
    }

    /// `buildContextEntries()`: the branch, or from its latest compaction that entry, the kept entries from
    /// `firstKeptEntryId` (system messages left out) and every entry after the compaction.
    pub fn context_entries(&self) -> Vec<&Value> {
        let path = self.branch();
        let Some(c) = path.iter().rposition(|e| e["type"] == "compaction") else {
            return path;
        };
        let first_kept = &path[c]["firstKeptEntryId"];
        let mut entries = vec![path[c]];
        let mut found = false;
        for e in &path[..c] {
            found |= e["id"] == *first_kept;
            if found && !(e["type"] == "message" && e["message"]["role"] == "system") {
                entries.push(e);
            }
        }
        entries.extend(&path[c + 1..]);
        entries
    }

    /// `buildSessionProjection()`: each context entry with the messages the model gets from it (none from an older
    /// compaction, or from an entry a context edit omits).
    pub fn projection(&self) -> Vec<(&Value, Vec<Value>)> {
        let entries = self.context_entries();
        let removed: Vec<&str> = (entries.iter())
            .filter(|e| e["type"] == "context_edit")
            .filter_map(|e| e["targetId"].as_str())
            .collect();
        (entries.iter().enumerate())
            .map(|(i, e)| {
                let omitted = (e["type"] == "compaction" && i > 0)
                    || e["id"].as_str().is_some_and(|id| removed.contains(&id));
                (
                    *e,
                    if omitted {
                        Vec::new()
                    } else {
                        entry_messages(e)
                    },
                )
            })
            .collect()
    }

    /// `buildSessionContext()`: the model-visible messages after compaction and context edits, the thinking level
    /// and model the branch ends with, and whether it has a thinking level entry.
    pub fn context(&self) -> SessionContext {
        let mut context = SessionContext {
            thinking_level: "off".into(),
            ..SessionContext::default()
        };
        for entry in self.branch() {
            match entry["type"].as_str() {
                Some("thinking_level_change") => {
                    context.thinking_level = entry["thinkingLevel"].as_str().unwrap_or("").into();
                    context.has_thinking_entry = true;
                }
                Some("model_change") => {
                    context.model = Some((
                        entry["provider"].as_str().unwrap_or("").into(),
                        entry["modelId"].as_str().unwrap_or("").into(),
                    ));
                }
                Some("message") if entry["message"]["role"] == "assistant" => {
                    let m = &entry["message"];
                    context.model = Some((
                        m["provider"].as_str().unwrap_or("").into(),
                        m["model"].as_str().unwrap_or("").into(),
                    ));
                }
                _ => {}
            }
        }
        context.shown = self
            .context_entries()
            .into_iter()
            .flat_map(entry_messages)
            .collect();
        context.messages = self.projection().into_iter().flat_map(|(_, m)| m).collect();
        context
    }

    /// `getSessionName()`: the latest `session_info` entry's name, unless empty.
    pub fn session_name(&self) -> Option<String> {
        let entry = self
            .entries
            .iter()
            .rev()
            .find(|e| e["type"] == "session_info")?;
        let name = config::json::js_trim(entry["name"].as_str().unwrap_or(""));
        (!name.is_empty()).then(|| name.to_string())
    }

    /// `generateId`: 8 hex characters not used by another entry.
    fn new_id(&self) -> String {
        for _ in 0..100 {
            let id = hex(&random_bytes::<4>());
            if !self.entries.iter().any(|e| e["id"] == id.as_str()) {
                return id;
            }
        }
        uuid_v7(ai::now_ms())
    }

    /// `_appendEntry` of a `{type, id, parentId, timestamp, ...fields}` entry; a failed write
    /// leaves the log as it was.
    fn append(&mut self, kind: &str, fields: Value) -> std::io::Result<Value> {
        self.append_at(kind, fields, ai::now_ms())
    }

    /// [`SessionLog::append`] with the entry's time given.
    fn append_at(&mut self, kind: &str, fields: Value, now: u64) -> std::io::Result<Value> {
        let id = self.new_id();
        let mut entry = Map::new();
        entry.insert("type".into(), json!(kind));
        entry.insert("id".into(), json!(id));
        entry.insert("parentId".into(), json!(self.leaf));
        entry.insert("timestamp".into(), json!(iso_timestamp(now)));
        entry.extend(fields.as_object().cloned().unwrap_or_default());
        self.push_entry(Value::Object(entry))
    }

    /// `appendCustomEntry(customType, data)`, keys in the original's order.
    pub fn append_custom(&mut self, custom_type: &str, data: Value) -> std::io::Result<Value> {
        let entry = json!({"type": "custom", "customType": custom_type, "data": data, "id": self.new_id(),
            "parentId": self.leaf, "timestamp": iso_timestamp(ai::now_ms())});
        self.push_entry(entry)
    }

    /// `_appendEntry(entry)`: a failed write leaves the log as it was.
    fn push_entry(&mut self, entry: Value) -> std::io::Result<Value> {
        let id = entry["id"].as_str().unwrap_or_default().to_string();
        self.entries.push(entry.clone());
        let previous = self.leaf.replace(id);
        if let Err(e) = self.persist(&entry) {
            self.entries.pop();
            self.leaf = previous;
            return Err(e);
        }
        Ok(entry)
    }

    /// `_persist`.
    fn persist(&mut self, entry: &Value) -> std::io::Result<()> {
        use std::io::Write;
        let Some(file) = &self.file else {
            return Ok(());
        };
        if self.flushed {
            let mut f = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(file)?;
            return f.write_all(format!("{}\n", ai::stringify(entry)).as_bytes());
        }
        self.write_if_conversation()
    }

    /// The whole file, once the entries hold a user or assistant message (`_persist`, `_rewriteFile`).
    pub fn write_if_conversation(&mut self) -> std::io::Result<()> {
        use std::io::Write;
        let Some(file) = &self.file else {
            return Ok(());
        };
        let conversation = self.entries.iter().any(|e| {
            e["type"] == "message"
                && matches!(e["message"]["role"].as_str(), Some("user" | "assistant"))
        });
        if !conversation {
            return Ok(());
        }
        let mut text = String::new();
        for e in std::iter::once(&self.header).chain(&self.entries) {
            text.push_str(&ai::stringify(e));
            text.push('\n');
        }
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(file)?
            .write_all(text.as_bytes())?;
        self.flushed = true;
        Ok(())
    }

    /// `appendMessage`; returns the entry id.
    pub fn append_message(&mut self, message: &Value) -> std::io::Result<String> {
        let entry = self.append("message", json!({ "message": message }))?;
        Ok(entry["id"].as_str().unwrap_or("").to_string())
    }

    pub fn append_model_change(&mut self, provider: &str, model_id: &str) -> std::io::Result<()> {
        self.append(
            "model_change",
            json!({"provider": provider, "modelId": model_id}),
        )
        .map(drop)
    }

    pub fn append_thinking_level_change(&mut self, level: &str) -> std::io::Result<()> {
        self.append("thinking_level_change", json!({ "thinkingLevel": level }))
            .map(drop)
    }

    /// `appendLabelChange(targetId, label)`: `None` clears the label.
    pub fn append_label(&mut self, target_id: &str, label: Option<&str>) -> std::io::Result<()> {
        let mut fields = json!({ "targetId": target_id });
        if let Some(label) = label {
            fields["label"] = json!(label);
        }
        self.append("label", fields).map(drop)
    }

    /// `branch(id)`, or `resetLeaf()` for `None`: the next entry continues from there.
    pub fn set_leaf(&mut self, leaf: Option<String>) {
        self.leaf = leaf;
    }

    /// `appendSessionInfo`: line breaks become spaces.
    pub fn append_session_info(&mut self, name: &str) -> std::io::Result<()> {
        self.append(
            "session_info",
            json!({ "name": sanitize_session_name(name) }),
        )
        .map(drop)
    }

    /// `appendContextEdit(targetId, null)`; returns the entry.
    pub fn append_context_edit(&mut self, target_id: &str) -> std::io::Result<Value> {
        self.append(
            "context_edit",
            json!({"targetId": target_id, "replacement": null}),
        )
    }
}

// ---------------------------------------------------------------------------------------------
// Agent session
// ---------------------------------------------------------------------------------------------

/// `sessionEntryToContextMessages(entry)` of the entries `SessionLog::open` takes: a message entry's message, with
/// missing content as the original fills it in.
fn entry_messages(entry: &Value) -> Vec<Value> {
    if entry["type"] == "compaction" {
        let timestamp = entry["timestamp"].as_str().and_then(parse_iso_ms);
        let summary = json!({"role": "compactionSummary", "summary": entry["summary"],
            "tokensBefore": entry["tokensBefore"], "timestamp": timestamp});
        return entry
            .get("systemMessage")
            .cloned()
            .into_iter()
            .chain([summary])
            .collect();
    }
    if entry["type"] != "message" {
        return Vec::new();
    }
    let mut message = entry["message"].clone();
    if message["content"].is_null() {
        message["content"] = if message["role"] == "system" {
            json!("")
        } else {
            json!([])
        };
    }
    vec![message]
}

/// `appendSessionInfo`'s `name.replace(/[\r\n]+/g, " ").trim()`.
pub fn sanitize_session_name(name: &str) -> String {
    let mut sanitized = String::new();
    let mut in_break = false;
    for c in name.chars() {
        let is_break = c == '\r' || c == '\n';
        if is_break && !in_break {
            sanitized.push(' ');
        } else if !is_break {
            sanitized.push(c);
        }
        in_break = is_break;
    }
    config::json::js_trim(&sanitized).to_string()
}

/// What a session file brings to a resumed session ([`SessionLog::context`]).
#[derive(Debug, Default, Clone, PartialEq)]
pub struct SessionContext {
    /// The agent's messages (`buildSessionContext().messages`).
    pub messages: Vec<Value>,
    /// The transcript as `renderInitialMessages` shows it: every message of the branch, context edits ignored.
    pub shown: Vec<Value>,
    pub thinking_level: String,
    pub has_thinking_entry: bool,
    /// The branch's last model (`model_change` or an assistant message), as provider and id.
    pub model: Option<(String, String)>,
}

/// `settings.compaction.reserveTokens` default.
const RESERVE_TOKENS: f64 = 16384.0;

/// `getUserMessageText(message)`: a string, or the text blocks joined.
pub fn user_message_text(message: &serde_json::Value) -> String {
    match &message["content"] {
        serde_json::Value::String(s) => s.clone(),
        content => content
            .as_array()
            .into_iter()
            .flatten()
            .filter(|c| c["type"] == "text")
            .map(|c| c["text"].as_str().unwrap_or(""))
            .collect(),
    }
}

/// `bashExecutionToText(msg)`: how a `!` command reaches the model.
pub fn bash_execution_to_text(msg: &Value) -> String {
    let mut text = format!("Ran `{}`\n", msg["command"].as_str().unwrap_or(""));
    match msg["output"].as_str().filter(|o| !o.is_empty()) {
        Some(output) => text += &format!("```\n{output}\n```"),
        None => text += "(no output)",
    }
    if msg["cancelled"] == true {
        text += "\n\n(command cancelled)";
    } else if let Some(code) = msg["exitCode"].as_f64().filter(|c| *c != 0.0) {
        text += &format!(
            "\n\nCommand exited with code {}",
            crate::js::number_to_string(code)
        );
    }
    if msg["truncated"] == true {
        text += &format!("\n\n[{}]", bash_truncation_note(msg));
    }
    text
}

/// `bashTruncationNote(msg)`.
pub fn bash_truncation_note(msg: &Value) -> String {
    let field = |k: &str| msg[k].as_str().filter(|v| !v.is_empty());
    match (field("fullOutputPath"), field("fullOutputError")) {
        (Some(path), _) => format!("Output truncated. Full output: {path}"),
        (None, Some(error)) => format!("Output truncated. Could not save the full output: {error}"),
        _ => "Output truncated".into(),
    }
}

/// `convertToLlm` for the roles the provider code does not take as they are: a `bashExecution` becomes a user
/// message, or nothing for `!!`. Every other message passes unchanged.
fn convert_to_llm(messages: &[Value]) -> std::borrow::Cow<'_, [Value]> {
    if !messages.iter().any(|m| {
        matches!(
            m["role"].as_str(),
            Some("bashExecution" | "compactionSummary")
        )
    }) {
        return std::borrow::Cow::Borrowed(messages);
    }
    let converted = messages.iter().filter_map(|m| {
        if m["role"] == "compactionSummary" {
            let text = format!("{COMPACTION_SUMMARY_PREFIX}{}{COMPACTION_SUMMARY_SUFFIX}", m["summary"].as_str().unwrap_or(""));
            return Some(json!({"role": "user", "content": [{"type": "text", "text": text}], "timestamp": m["timestamp"]}));
        }
        if m["role"] != "bashExecution" {
            return Some(m.clone());
        }
        (m["excludeFromContext"] != true).then(|| {
            json!({"role": "user", "content": [{"type": "text", "text": bash_execution_to_text(m)}],
                "timestamp": m["timestamp"]})
        })
    });
    std::borrow::Cow::Owned(converted.collect())
}

/// `COMPACTION_SUMMARY_PREFIX` and `COMPACTION_SUMMARY_SUFFIX` of `core/messages.ts`.
const COMPACTION_SUMMARY_PREFIX: &str = "The conversation history before this point was compacted into the following summary:\n\n<summary>\n";
const COMPACTION_SUMMARY_SUFFIX: &str = "\n</summary>";

/// `estimateTokens` of `core/compaction/compaction.ts`: characters (UTF-16 units) / 4.
fn estimate_tokens(message: &Value) -> f64 {
    let len = |v: &Value| v.as_str().map_or(0, |s| s.encode_utf16().count()) as f64;
    let content = |c: &Value| match c {
        Value::String(s) => s.encode_utf16().count() as f64,
        Value::Array(blocks) => blocks
            .iter()
            .map(|b| match b["type"].as_str() {
                Some("text") => len(&b["text"]),
                Some("image") => 4800.0,
                _ => 0.0,
            })
            .sum(),
        _ => 0.0,
    };
    let chars = match message["role"].as_str() {
        Some("system") => {
            let sections: f64 = message["sections"]
                .as_object()
                .map_or(0.0, |s| s.values().map(len).sum());
            let tools = message
                .get("toolsAdded")
                .map_or(0.0, |t| ai::stringify(t).encode_utf16().count() as f64);
            content(&message["content"]) + sections + tools
        }
        Some("user" | "toolResult" | "custom") => content(&message["content"]),
        // `!!` output is excluded from the model context.
        Some("bashExecution") if message["excludeFromContext"] == true => 0.0,
        Some("bashExecution") => len(&message["command"]) + len(&message["output"]),
        Some("branchSummary" | "compactionSummary") => len(&message["summary"]),
        Some("assistant") => message["content"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|b| match b["type"].as_str() {
                Some("text") => len(&b["text"]),
                Some("thinking") => len(&b["thinking"]),
                Some("toolCall") => {
                    len(&b["name"]) + ai::stringify(&b["arguments"]).encode_utf16().count() as f64
                }
                _ => 0.0,
            })
            .sum(),
        _ => 0.0,
    };
    (chars / 4.0).ceil()
}

/// The usage tokens and index of the last assistant message with usable usage
/// (`getLastAssistantUsageInfo` of compaction.ts).
fn last_usage(messages: &[Value]) -> Option<(f64, usize)> {
    messages.iter().enumerate().rev().find_map(|(i, m)| {
        let usable = m["role"] == "assistant"
            && !matches!(m["stopReason"].as_str(), Some("aborted" | "error"));
        let tokens = ai::context_tokens(&m["usage"]);
        (usable && tokens > 0.0).then_some((tokens, i))
    })
}

/// `estimateContextTokens(messages).tokens` of compaction.ts.
fn estimate_context_tokens(messages: &[Value]) -> f64 {
    match last_usage(messages) {
        Some((tokens, index)) => {
            tokens
                + messages[index + 1..]
                    .iter()
                    .map(estimate_tokens)
                    .sum::<f64>()
        }
        None => messages.iter().map(estimate_tokens).sum(),
    }
}

/// What an interactive session sees of a run (`session.subscribe`): each event as it is emitted, and the stats the
/// footer reads (`flush`) wherever the original's event loop gets to render between two batches of events: the run
/// waits for the network, a tool or a retry, or settles.
pub trait Observer {
    /// `partial` is `message_update`'s `message`, which the event as json mode prints leaves out.
    fn event(&mut self, event: &Value, partial: Option<&Value>);
    fn flush(&mut self, stats: FooterStats);
}

/// What `FooterComponent.getSessionStats()` reads of the session: the usage totals of every entry, the latest cache
/// hit rate, and the projected context tokens.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FooterStats {
    pub input: f64,
    pub output: f64,
    pub cache_read: f64,
    pub cache_write: f64,
    pub cost: f64,
    pub latest_cache_hit_rate: Option<f64>,
    pub context_tokens: f64,
}

/// A tool call of an assistant message: its content index, id and name.
struct Call {
    index: usize,
    id: Value,
    name: String,
}

/// The agent session of one print-mode run.
pub struct Session<'a> {
    pub model: &'a Model,
    provider: Provider,
    /// The auth of the first request (and of every request without [`Session::auth_source`]).
    pub auth: RequestAuth,
    /// `getAuth` for the requests after the first (`!command` keys run each time); `Err` or
    /// `None` stop the run.
    #[allow(clippy::type_complexity)]
    pub auth_source: Option<Box<dyn Fn() -> Result<Option<RequestAuth>, String> + 'a>>,
    /// The agent's thinking level (`"off"` sends none).
    pub thinking_level: String,
    /// `context.tools`: the declarations of the active tools.
    pub tools: Vec<Value>,
    pub prompt_options: SystemPromptOptions,
    /// `agent.state.messages`: the session projection (omitted retry attempts left out).
    pub messages: Vec<Value>,
    /// Every session event, in order.
    pub events: Vec<Value>,
    /// Json mode: events are printed as json lines.
    pub json: bool,
    pub printer: Printer<'a>,
    /// How requests reach the model, and the runtime they run on.
    route: http::Route,
    runtime: std::rc::Rc<tokio::runtime::Runtime>,
    pub log: SessionLog,
    /// The cwd, agent dir and extra environment the tools run with.
    pub tool_cwd: PathBuf,
    pub agent_dir: PathBuf,
    pub tool_env: Vec<(String, String)>,
    /// Whether a model request was sent (or failed in a way the original words the same). From
    /// then on the run must not be handed to the original, which would send it again.
    pub requested: bool,
    /// `settings.retry`.
    pub retry: RetrySettings,
    retry_attempt: u32,
    /// The session's Anthropic message threads.
    threads: anthropic::Threads,
    /// `messages.len()` after the latest retry's context edit: earlier usage is stale.
    edit_mark: Option<usize>,
    /// `_lastAssistantMessage` and its entry id.
    last_assistant: Option<(Value, String)>,
    /// The interactive subscriber, if any.
    pub observer: Option<Box<dyn Observer + 'a>>,
    /// The session file's context, when the session was opened with messages (`hasExistingSession`).
    pub resumed: Option<SessionContext>,
    /// The agent's steering and follow-up queues, which the interactive UI fills while a run is active.
    pub queue: Option<std::sync::Arc<std::sync::Mutex<Queue>>>,
}

impl Session<'_> {
    /// The leaf moved (`navigateTree` without a summary), and the agent's messages taken from that branch
    /// (`_refreshFinalizedContext`).
    pub fn navigate(&mut self, leaf: Option<String>) {
        self.log.set_leaf(leaf);
        self.messages = self.log.context().messages;
        self.edit_mark = None;
    }
}

/// `Agent`'s `steeringQueue` and `followUpQueue` (`PendingMessageQueue`: "one-at-a-time" unless `/settings` sets a
/// mode to "all"; the settings that set it at startup decline), and the user `!` results held while a run is active
/// (`_pendingBashMessages`).
#[derive(Default)]
pub struct Queue {
    pub steering: std::collections::VecDeque<Value>,
    pub follow_up: std::collections::VecDeque<Value>,
    /// The queues' `mode === "all"`.
    pub steering_all: bool,
    pub follow_up_all: bool,
    /// `isStreaming`, as `recordBashResult` reads it.
    pub streaming: bool,
    pub pending_bash: Vec<Value>,
}

/// What a user `!` command's tool context is made of, for the thread that runs it: the tools' context without
/// the session values (`createLocalBashOperations` uses `getShellEnv()`).
#[derive(Clone)]
pub struct UserBashContext {
    cwd: PathBuf,
    agent_dir: PathBuf,
    env: Vec<(String, String)>,
    model_without_images: Option<String>,
}

impl UserBashContext {
    pub fn context(&self) -> tools::ToolContext<'static> {
        let mut ctx = tools::ToolContext::new(&self.cwd);
        ctx.agent_dir = self.agent_dir.clone();
        for (key, value) in &self.env {
            ctx.env.retain(|(k, _)| k != key);
            ctx.env.push((key.clone(), value.clone()));
            if key == "PI_OFFLINE" {
                ctx.offline = true;
            }
        }
        ctx.model_without_images = self.model_without_images.clone();
        ctx
    }
}

impl<'a> Session<'a> {
    pub fn new(
        model: &'a Model,
        api_key: String,
        thinking_level: String,
        tools: Vec<Value>,
        prompt_options: SystemPromptOptions,
        log: SessionLog,
        route: http::Route,
    ) -> Result<Self, Unsupported> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| Unsupported(format!("async runtime ({e})")))?;
        Ok(Session {
            model,
            provider: ai::check_provider(model)?,
            auth: RequestAuth {
                api_key: Some(api_key),
                headers: Vec::new(),
            },
            auth_source: None,
            thinking_level,
            tools,
            tool_cwd: PathBuf::from(&prompt_options.cwd),
            prompt_options,
            messages: Vec::new(),
            events: Vec::new(),
            json: false,
            printer: Printer::default(),
            route,
            runtime: std::rc::Rc::new(runtime),
            log,
            agent_dir: PathBuf::new(),
            tool_env: Vec::new(),
            requested: false,
            retry: RetrySettings::default(),
            retry_attempt: 0,
            threads: anthropic::Threads::default(),
            edit_mark: None,
            last_assistant: None,
            observer: None,
            resumed: None,
            queue: None,
        })
    }

    fn emit(&mut self, event: Value) {
        self.emit_with(event, None);
    }

    fn emit_with(&mut self, event: Value, partial: Option<&Value>) {
        if self.json {
            let line = format!("{}\n", ai::stringify(&event));
            self.printer.print(Stream::Stdout, &line);
        }
        if let Some(observer) = &mut self.observer {
            observer.event(&event, partial);
        }
        self.events.push(event);
    }

    /// The run is about to wait: the observer gets the batch so far, with the footer's stats.
    pub fn flush_events(&mut self) {
        if self.observer.is_some() {
            let stats = self.footer_stats();
            if let Some(observer) = &mut self.observer {
                observer.flush(stats);
            }
        }
    }

    /// `getSessionStats()` and `getContextUsage().tokens` (no compaction, so the projection's estimate).
    /// `setModel(model)` past its auth check: the agent's model, with its provider, route and request auth, then the
    /// `model_change` entry. The thinking level is set apart.
    pub fn set_model(
        &mut self,
        model: &'a Model,
        registry: &'a config::models::Registry,
        ctx: &'a Context,
    ) -> Result<(), Unsupported> {
        let provider = ai::check_provider(model)?;
        let env = |k: &str| ctx.env.get(k).cloned();
        let route = ai::check_transport(model, &env)?;
        let id = model.provider.as_str();
        let auth = registry.request_auth(id, &ctx.env).map_err(Unsupported)?;
        let auth = auth.ok_or(Unsupported("model without request auth".into()))?;
        (self.model, self.provider, self.route, self.auth) = (model, provider, route, auth);
        self.auth_source = Some(Box::new(move || registry.request_auth(id, &ctx.env)));
        (self.log.append_model_change(&model.provider, &model.id))
            .map_err(|e| Unsupported(format!("session file ({e})")))
    }

    pub fn footer_stats(&self) -> FooterStats {
        let mut stats = FooterStats {
            context_tokens: self.projected_tokens(),
            ..FooterStats::default()
        };
        // `getContextUsage()`: unknown after a compaction until a response after it.
        let branch = self.log.branch();
        if let Some(c) = branch.iter().rposition(|e| e["type"] == "compaction")
            && !branch[c + 1..].iter().any(|e| {
                e["type"] == "message" && last_usage(std::slice::from_ref(&e["message"])).is_some()
            })
        {
            stats.context_tokens = f64::NAN;
        }
        let num = |u: &Value, k: &str| u[k].as_f64().unwrap_or(0.0);
        for entry in &self.log.entries {
            if matches!(
                entry["type"].as_str(),
                Some("compaction" | "branch_summary")
            ) && entry["usage"].is_object()
            {
                let usage = &entry["usage"];
                stats.input += num(usage, "input");
                stats.output += num(usage, "output");
                stats.cache_read += num(usage, "cacheRead");
                stats.cache_write += num(usage, "cacheWrite");
                stats.cost += num(&usage["cost"], "total");
                continue;
            }
            let message = &entry["message"];
            let role = message["role"].as_str();
            let usage = &message["usage"];
            let counted = entry["type"] == "message"
                && (role == Some("assistant") || (role == Some("toolResult") && usage.is_object()));
            if !counted {
                continue;
            }
            stats.input += num(usage, "input");
            stats.output += num(usage, "output");
            stats.cache_read += num(usage, "cacheRead");
            stats.cache_write += num(usage, "cacheWrite");
            stats.cost += num(&usage["cost"], "total");
            if role == Some("assistant") {
                let prompt =
                    num(usage, "input") + num(usage, "cacheRead") + num(usage, "cacheWrite");
                stats.latest_cache_hit_rate =
                    (prompt > 0.0).then(|| num(usage, "cacheRead") / prompt * 100.0);
            }
        }
        stats
    }

    /// The run can no longer fall back: print what was held.
    fn commit(&mut self) {
        self.requested = true;
        self.printer.commit();
    }

    /// One step of a model request: `message_start` and `message_update` after each read.
    fn stream_step(&mut self, step: ai::Step) {
        match step {
            ai::Step::Sending => {
                self.commit();
                self.flush_events();
            }
            ai::Step::Read(progress) => {
                if let Some(start) = progress.start {
                    self.emit(json!({"type": "message_start", "message": start}));
                }
                for event in progress.events {
                    self.emit_with(
                        json!({"type": "message_update", "usage": progress.usage, "assistantMessageEvent": event}),
                        Some(&progress.partial),
                    );
                }
                self.flush_events();
            }
        }
    }

    /// `message_end`: the event, then the session entry (`_handleAgentEvent`).
    fn message_end(&mut self, message: &Value) -> Result<(), Unsupported> {
        self.emit(json!({"type": "message_end", "message": message}));
        let entry = self
            .log
            .append_message(message)
            .map_err(|e| Unsupported(format!("writing the session file ({e})")))?;
        if message["role"] == "assistant" {
            self.last_assistant = Some((message.clone(), entry));
            if message["stopReason"] != "error" && self.retry_attempt > 0 {
                let attempt = self.retry_attempt;
                self.emit(json!({"type": "auto_retry_end", "success": true, "attempt": attempt}));
                self.retry_attempt = 0;
            }
        }
        Ok(())
    }

    /// `message_start` and `message_end` of a message the agent already has in full.
    fn emit_whole(&mut self, message: &Value) -> Result<(), Unsupported> {
        self.emit(json!({"type": "message_start", "message": message}));
        self.message_end(message)?;
        self.messages.push(message.clone());
        Ok(())
    }

    /// `declareToolChanges(context, pending)`.
    fn declare_tool_changes(&self, pending: Vec<Value>) -> Vec<Value> {
        let system_index = pending.iter().rposition(|m| m["role"] == "system");
        let strip = |m: &Value| {
            let mut m = m.clone();
            if let Some(o) = m.as_object_mut() {
                o.shift_remove("toolsAdded");
                o.shift_remove("toolsRemoved");
            }
            m
        };
        let baseline: Vec<Value> = pending
            .iter()
            .enumerate()
            .map(|(i, m)| {
                if Some(i) == system_index {
                    strip(m)
                } else {
                    m.clone()
                }
            })
            .collect();
        let known: Vec<Value> = self.messages.iter().chain(&baseline).cloned().collect();
        let (added, removed) = ai::tool_state_changes(&ai::current_tools(&known), &self.tools);
        let with_changes = |m: &Value| {
            let mut m = strip(m);
            if !added.is_empty() {
                m["toolsAdded"] = Value::Array(added.clone());
            }
            if !removed.is_empty() {
                m["toolsRemoved"] = Value::Array(removed.clone());
            }
            m
        };
        let unchanged = added.is_empty() && removed.is_empty();
        match system_index {
            Some(index) => {
                let declares = |k: &str| {
                    pending[index]
                        .get(k)
                        .and_then(Value::as_array)
                        .is_some_and(|a| !a.is_empty())
                };
                if unchanged && !declares("toolsAdded") && !declares("toolsRemoved") {
                    return pending;
                }
                let mut out = baseline;
                out[index] = with_changes(&pending[index]);
                out
            }
            None if unchanged => pending,
            None => {
                let update = with_changes(
                    &json!({"role": "system", "content": "", "timestamp": ai::now_ms()}),
                );
                let at = pending
                    .iter()
                    .position(|m| m["role"] != "system")
                    .unwrap_or(pending.len());
                let mut out = pending;
                out.insert(at, update);
                out
            }
        }
    }

    /// `_preparePromptAndToolLoadout`: a system message with the sections that changed.
    fn system_prompt_update(&self, now: u64) -> Option<Value> {
        let previous = ai::current_system_message(&self.messages)
            .and_then(|m| m.get("sections").and_then(Value::as_object).cloned())
            .unwrap_or_default();
        let mut options = self.prompt_options.clone();
        options.selected_tools = self
            .tools
            .iter()
            .filter_map(|t| t["name"].as_str().map(String::from))
            .collect();
        diff_sections(&previous, &build_system_prompt_sections(&options)).map(
            |patch| json!({"role": "system", "content": "", "sections": patch, "timestamp": now}),
        )
    }

    /// The messages `prompt(text)` starts its run with, before `declareToolChanges`.
    fn prompt_messages(&self, text: &str) -> Vec<Value> {
        let now = ai::now_ms();
        let mut prompts: Vec<Value> = self.system_prompt_update(now).into_iter().collect();
        prompts.push(
            json!({"role": "user", "content": [{"type": "text", "text": text}], "timestamp": now}),
        );
        prompts
    }

    /// `shouldCompact` with the default settings (`_exceedsCompactionThreshold`).
    fn exceeds_threshold(&self, tokens: f64) -> bool {
        self.model.context_window > 0.0 && tokens > self.model.context_window - RESERVE_TOKENS
    }

    /// `estimateProjectedContextTokens` of the transcript: the last response's usage plus the
    /// estimate of what follows it, unless a retry's context edit came after that response.
    fn projected_tokens(&self) -> f64 {
        let usage = last_usage(&self.messages);
        if let Some((tokens, index)) = usage
            && self.edit_mark.is_none_or(|mark| index >= mark)
        {
            return tokens
                + self.messages[index + 1..]
                    .iter()
                    .map(estimate_tokens)
                    .sum::<f64>();
        }
        let system =
            ai::current_system_message(&self.messages).map_or(0.0, |m| estimate_tokens(&m));
        system
            + self
                .messages
                .iter()
                .filter(|m| m["role"] != "system")
                .map(estimate_tokens)
                .sum::<f64>()
    }

    /// Checks before the first request that `text` can be prompted without anything this port
    /// does not have (commands, templates, a context near compaction).
    pub fn check_prompt(&self, text: &str, first: bool) -> Result<(), Unsupported> {
        if text.is_empty() || text.starts_with('/') {
            return unsupported("command, template or empty prompt");
        }
        // The original never compacts before the first response; a first context this close to
        // the threshold would make the response compact afterwards, so leave it to the original.
        let initial = self.declare_tool_changes(self.prompt_messages(text));
        let tokens = initial.iter().map(estimate_tokens).sum::<f64>();
        if first && self.exceeds_threshold(tokens + RESERVE_TOKENS) {
            return unsupported("context near the compaction threshold");
        }
        Ok(())
    }

    /// `streamAssistantResponse`: one request, its events, and the final message.
    fn stream_assistant_response(&mut self) -> Result<Value, Unsupported> {
        let auth = match &self.auth_source {
            Some(source) if self.requested => source()
                .map_err(Unsupported)?
                .ok_or(Unsupported("a request without auth".into()))?,
            _ => self.auth.clone(),
        };
        let (model, route) = (self.model, self.route.clone());
        let runtime = self.runtime.clone();
        let thinking = self.thinking_level.clone();
        // shortcut: the agent loop stays sync and blocks on each request; make it async when rpc mode or the TUI needs concurrency.
        let response = match self.provider.clone() {
            Provider::OpenAi(compat) => {
                let transcript = convert_to_llm(&self.messages);
                let body = ai::build_request(model, &compat, &transcript, &thinking)?;
                let key = auth.api_key.clone().unwrap_or_default();
                runtime.block_on(ai::stream(model, &key, &body, &route, &mut |step| {
                    self.stream_step(step)
                }))
            }
            Provider::Anthropic(compat) => {
                let transcript = convert_to_llm(&self.messages);
                let request =
                    anthropic::build_request(model, &compat, &transcript, &thinking, &auth, false)?;
                let tools = ai::current_tools(&self.messages);
                let mut threads = std::mem::take(&mut self.threads);
                let response = runtime.block_on(anthropic::stream(
                    model,
                    &auth,
                    &request,
                    tools,
                    &route,
                    Some(&mut threads),
                    &mut |step| self.stream_step(step),
                ));
                self.threads = threads;
                response
            }
        };
        let aborted = self.aborted();
        if let Some(why) = response.unsent.filter(|_| !self.requested && !aborted) {
            return unsupported(why);
        }
        self.commit();
        let mut message = response.message;
        if aborted {
            // The provider's `catch`: `stopReason = signal.aborted ? "aborted" : "error"`. Its text depends on where
            // the abort landed (fetch's AbortError, "Request was aborted"); interactive mode shows its own.
            message["stopReason"] = json!("aborted");
            message["errorMessage"] = json!("Request was aborted");
        }
        message["thinkingLevel"] = json!(self.thinking_level);
        if !response.started {
            self.emit(json!({"type": "message_start", "message": message}));
        }
        self.messages.push(message.clone());
        self.message_end(&message)?;
        Ok(message)
    }

    /// The signal of the run's requests and tool calls (`agent.abort()`); print mode has none.
    pub fn set_abort(&mut self, abort: std::sync::Arc<http::Abort>) {
        self.route.abort = Some(abort);
    }

    /// `signal?.aborted`.
    fn aborted(&self) -> bool {
        self.route.abort.as_ref().is_some_and(|a| a.is_aborted())
    }

    /// The tool context of one call: the session values bash exposes (`PI_SESSION_ID`, ...).
    fn tool_context(&self) -> tools::ToolContext<'static> {
        let mut ctx = self.user_bash_context().context();
        ctx.session_env = Some(tools::SessionEnv {
            session_id: self.log.session_id().to_string(),
            session_file: self.log.file.as_ref().map(|f| f.display().to_string()),
            model: Some((self.model.provider.clone(), self.model.id.clone())),
            thinking_level: Some(self.thinking_level.clone()),
        });
        ctx
    }

    /// Whether the run may need a tool download this port does not do.
    pub fn needs_download(&self) -> bool {
        let ctx = self.tool_context();
        self.tools
            .iter()
            .any(|t| tools::needs_download(t["name"].as_str().unwrap_or(""), &ctx))
    }

    /// `recordBashResult(command, result, { excludeFromContext })` while the agent is idle: the message in the
    /// session file and the agent's context.
    pub fn record_bash_result(&mut self, message: Value) -> std::io::Result<()> {
        self.log.append_message(&message)?;
        self.messages.push(message);
        Ok(())
    }

    /// The tool context a user `!` command runs in: the tools' environment without the session variables
    /// (`createLocalBashOperations` uses `getShellEnv()`).
    pub fn user_bash_context(&self) -> UserBashContext {
        UserBashContext {
            cwd: self.tool_cwd.clone(),
            agent_dir: self.agent_dir.clone(),
            env: self.tool_env.clone(),
            model_without_images: (!self.model.input.iter().any(|i| i == "image"))
                .then(|| self.model.id.clone()),
        }
    }

    /// `createToolResultMessage`.
    fn tool_result_message(
        call: &Call,
        outcome: &tools::ToolOutcome,
        duration: Option<u64>,
    ) -> Value {
        let mut m = Map::new();
        m.insert("role".into(), json!("toolResult"));
        m.insert("toolCallId".into(), call.id.clone());
        m.insert("toolName".into(), json!(call.name));
        m.insert(
            "content".into(),
            outcome.result.get("content").cloned().unwrap_or(json!([])),
        );
        for key in ["details", "usage"] {
            if let Some(v) = outcome.result.get(key) {
                m.insert(key.into(), v.clone());
            }
        }
        m.insert("isError".into(), json!(outcome.is_error));
        if let Some(d) = duration {
            m.insert("durationMs".into(), json!(d));
        }
        m.insert("timestamp".into(), json!(ai::now_ms()));
        Value::Object(m)
    }

    /// `emitToolExecutionEnd`.
    fn tool_execution_end(
        &mut self,
        call: &Call,
        outcome: &tools::ToolOutcome,
        duration: Option<u64>,
    ) {
        let mut e = json!({"type": "tool_execution_end", "toolCallId": call.id, "toolName": call.name,
            "result": outcome.result, "isError": outcome.is_error});
        if let Some(d) = duration {
            e["durationMs"] = json!(d);
        }
        self.emit(e);
    }

    /// `executeToolCallsParallel` for the assistant message at `at`, run one call at a time:
    /// every `tool_execution_start` (and immediate result) first, then the executions in
    /// order, then the tool result messages.
    // shortcut: calls run one after another, so with several slow calls the original's
    // interleaving of `tool_execution_end` events may differ; run them on threads if it matters.
    fn execute_tool_calls(&mut self, at: usize, calls: &[Call]) -> Result<Vec<Value>, Unsupported> {
        let mut prepared: Vec<Result<Value, tools::ToolOutcome>> = Vec::new();
        for call in calls {
            let args = self.messages[at]["content"][call.index]["arguments"].clone();
            self.emit(
                json!({"type": "tool_execution_start", "toolCallId": call.id,
                "toolName": call.name, "args": args}),
            );
            let enabled = self.tools.iter().any(|t| t["name"] == call.name.as_str());
            // prepareToolCall: once aborted, preparation and the hooks are skipped.
            let preparation = if self.aborted() {
                Err(tools::ToolOutcome::error("Operation aborted"))
            } else if enabled {
                // Edit's prepareArguments rewrites the tool call's own arguments.
                let args = &mut self.messages[at]["content"][call.index]["arguments"];
                let args = tools::prepare_arguments_in_place(&call.name, args);
                // validateToolArguments: arguments that did not parse fail before the schema.
                match self.messages[at]["content"][call.index]["argumentsError"].as_str() {
                    Some(error) => Err(tools::ToolOutcome::error(format!(
                        "Invalid arguments for tool \"{}\": {error}",
                        call.name
                    ))),
                    None => tools::validate(&call.name, &args),
                }
            } else {
                Err(tools::ToolOutcome {
                    result: json!({"content": [{"type": "text", "text": format!("Tool {} not found", call.name)}], "details": {}}),
                    is_error: true,
                })
            };
            if let Err(outcome) = &preparation {
                self.tool_execution_end(call, outcome, None);
            }
            prepared.push(preparation);
        }
        let mut finalized = Vec::new();
        for (call, preparation) in calls.iter().zip(prepared) {
            let params = match preparation {
                Ok(params) => params,
                Err(outcome) => {
                    finalized.push((outcome, None));
                    continue;
                }
            };
            if self.aborted() {
                let outcome = tools::ToolOutcome::error("Operation aborted");
                self.tool_execution_end(call, &outcome, None);
                finalized.push((outcome, None));
                continue;
            }
            let updates = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
            let mut ctx = self.tool_context();
            let sink = updates.clone();
            ctx.on_update = Some(Box::new(move |partial| sink.borrow_mut().push(partial)));
            self.flush_events();
            let started = std::time::Instant::now();
            let outcome = tools::run(&call.name, &params, &mut ctx);
            let duration = (started.elapsed().as_secs_f64() * 1000.0).round() as u64;
            drop(ctx);
            let outcome = outcome.map_err(|tools::Unsupported(why)| Unsupported(why))?;
            let args = self.messages[at]["content"][call.index]["arguments"].clone();
            for partial in updates.take() {
                self.emit(
                    json!({"type": "tool_execution_update", "toolCallId": call.id,
                    "toolName": call.name, "args": args, "partialResult": partial}),
                );
            }
            self.tool_execution_end(call, &outcome, Some(duration));
            finalized.push((outcome, Some(duration)));
        }
        let mut results = Vec::new();
        for (call, (outcome, duration)) in calls.iter().zip(finalized) {
            let message = Self::tool_result_message(call, &outcome, duration);
            self.emit_whole(&message)?;
            results.push(message);
        }
        Ok(results)
    }

    /// `failToolCallsFromTruncatedMessage`.
    fn fail_truncated_tool_calls(
        &mut self,
        calls: &[Call],
        at: usize,
    ) -> Result<Vec<Value>, Unsupported> {
        let mut results = Vec::new();
        for call in calls {
            let args = self.messages[at]["content"][call.index]["arguments"].clone();
            self.emit(
                json!({"type": "tool_execution_start", "toolCallId": call.id,
                "toolName": call.name, "args": args}),
            );
            let text = format!(
                "Tool call \"{}\" was not executed: the response hit the output token limit, so its arguments may be truncated. Re-issue the tool call with complete arguments.",
                call.name
            );
            let outcome = tools::ToolOutcome {
                result: json!({"content": [{"type": "text", "text": text}], "details": {}}),
                is_error: true,
            };
            self.tool_execution_end(call, &outcome, None);
            let message = Self::tool_result_message(call, &outcome, None);
            self.emit_whole(&message)?;
            results.push(message);
        }
        Ok(results)
    }

    /// `_isRetryableError`.
    fn is_retryable(&self, message: &Value) -> bool {
        !ai::is_context_overflow(message, self.model.context_window)
            && ai::is_retryable_error(message)
    }

    /// `agent_end` with `willRetry` (`_willRetryAfterAgentEnd`).
    fn agent_end(&mut self, messages: Vec<Value>) {
        let will_retry = self.retry.enabled
            && u64::from(self.retry_attempt) < self.retry.max_retries
            && messages
                .iter()
                .rev()
                .find(|m| m["role"] == "assistant")
                .is_some_and(|m| self.is_retryable(m));
        self.emit(json!({"type": "agent_end", "messages": messages, "willRetry": will_retry}));
    }

    /// `getSteeringMessages()` or `getFollowUpMessages()`: the queue's first message ("one-at-a-time"), or all of it.
    fn poll_queue(&self, steering: bool) -> Vec<Value> {
        let Some(queue) = &self.queue else {
            return Vec::new();
        };
        let mut guard = queue.lock().unwrap_or_else(|e| e.into_inner());
        let queue = &mut *guard;
        let (messages, all) = if steering {
            (&mut queue.steering, queue.steering_all)
        } else {
            (&mut queue.follow_up, queue.follow_up_all)
        };
        let count = if all { messages.len() } else { 1 };
        messages.drain(..count.min(messages.len())).collect()
    }

    /// `runAgentLoop` with `prompts`, `runAgentLoopContinue` without, through `runLoop`; `skip_initial_poll` is
    /// `skipInitialSteeringPoll`.
    fn run_agent_loop(
        &mut self,
        prompts: Option<Vec<Value>>,
        skip_initial_poll: bool,
    ) -> Result<(), Unsupported> {
        let mut new_messages = Vec::new();
        let initial = prompts.map(|p| self.declare_tool_changes(p));
        self.emit(json!({"type": "agent_start"}));
        self.emit(json!({"type": "turn_start"}));
        for message in initial.iter().flatten() {
            self.emit_whole(message)?;
            new_messages.push(message.clone());
        }
        // Steering typed while the run started joins its first turn.
        let mut pending = if skip_initial_poll {
            Vec::new()
        } else {
            self.poll_queue(true)
        };
        let mut first = true;
        let mut more_tool_calls = true;
        loop {
            if !more_tool_calls && pending.is_empty() {
                // The agent would stop here: a follow-up starts another turn.
                pending = self.poll_queue(false);
                if pending.is_empty() {
                    break;
                }
            }
            let mut prepared = Vec::new();
            if !first {
                // prepareNextTurn: compaction, then the refreshed system prompt.
                if self.exceeds_threshold(self.projected_tokens()) {
                    return unsupported("compaction");
                }
                prepared.extend(self.system_prompt_update(ai::now_ms()));
                if pending.is_empty() {
                    pending = self.poll_queue(true);
                }
                self.emit(json!({"type": "turn_start"}));
            }
            if !first || !pending.is_empty() {
                prepared.append(&mut pending);
                for message in self.declare_tool_changes(prepared) {
                    self.emit_whole(&message)?;
                    new_messages.push(message);
                }
            }
            first = false;
            let message = self.stream_assistant_response()?;
            let at = self.messages.len() - 1;
            new_messages.push(message.clone());
            let stop = message["stopReason"].as_str().unwrap_or("");
            if stop == "error" || stop == "aborted" {
                self.emit(json!({"type": "turn_end", "message": message, "toolResults": []}));
                self.agent_end(new_messages);
                return Ok(());
            }
            let calls: Vec<Call> = message["content"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
                .filter(|(_, b)| b["type"] == "toolCall")
                .map(|(index, b)| Call {
                    index,
                    id: b["id"].clone(),
                    name: b["name"].as_str().unwrap_or("").to_string(),
                })
                .collect();
            let mut results = Vec::new();
            if !calls.is_empty() {
                results = if stop == "length" {
                    self.fail_truncated_tool_calls(&calls, at)?
                } else {
                    self.execute_tool_calls(at, &calls)?
                };
                // The transcript holds the tool call as prepareArguments left it.
                let position = new_messages.len() - 1;
                new_messages[position] = self.messages[at].clone();
                new_messages.extend(results.iter().cloned());
            }
            let message = self.messages[at].clone();
            self.emit(json!({"type": "turn_end", "message": message, "toolResults": results}));
            more_tool_calls = !calls.is_empty();
            pending = self.poll_queue(true);
        }
        self.agent_end(new_messages);
        Ok(())
    }

    /// `_prepareRetry`: the backoff, and the failed attempt omitted from the context.
    fn prepare_retry(&mut self, message: &Value, entry_id: &str) -> Result<bool, Unsupported> {
        if !self.retry.enabled {
            return Ok(false);
        }
        self.retry_attempt += 1;
        if u64::from(self.retry_attempt) > self.retry.max_retries {
            self.retry_attempt -= 1;
            return Ok(false);
        }
        let delay = self.retry.delay_ms(self.retry_attempt);
        let error = message["errorMessage"].as_str().filter(|e| !e.is_empty());
        self.emit(json!({"type": "auto_retry_start", "attempt": self.retry_attempt,
            "maxAttempts": self.retry.max_retries, "delayMs": delay, "errorMessage": error.unwrap_or("Unknown error")}));
        // _omitRecoveryAttempt: a failed response executed no tools, so only it is omitted.
        let entry = self
            .log
            .append_context_edit(entry_id)
            .map_err(|e| Unsupported(format!("writing the session file ({e})")))?;
        self.emit(json!({"type": "entry_appended", "entry": entry}));
        if let Some(at) = self.messages.iter().rposition(|m| m == message) {
            self.messages.remove(at);
        }
        self.edit_mark = Some(self.messages.len());
        self.flush_events();
        std::thread::sleep(std::time::Duration::from_millis(delay));
        Ok(true)
    }

    /// `_checkCompaction` after a run: every case that would compact is not ported.
    fn check_compaction(&self, message: &Value) -> Result<(), Unsupported> {
        // Skip if message was aborted (user cancelled)
        if message["stopReason"] == "aborted" {
            return Ok(());
        }
        let output = message["usage"]["output"].as_f64().unwrap_or(0.0);
        let recoverable_length = message["stopReason"] == "length"
            && self.model.max_tokens > 0.0
            && output < self.model.max_tokens;
        // Case 3 reads the response's own usage, or estimates for errors and empty usage.
        let direct = ai::context_tokens(&message["usage"]);
        let tokens = if message["stopReason"] == "error" || direct == 0.0 {
            estimate_context_tokens(&self.messages)
        } else {
            direct
        };
        let threshold = self.exceeds_threshold(tokens);
        if ai::is_context_overflow(message, self.model.context_window)
            || recoverable_length
            || threshold
        {
            return unsupported("compaction");
        }
        Ok(())
    }

    /// `AgentSession.prompt(text)` for a plain prompt: the run, its retries and its settling.
    pub fn prompt(&mut self, text: &str) -> Result<(), Unsupported> {
        if text.is_empty() || text.starts_with('/') {
            return unsupported("command, template or empty prompt");
        }
        let mut run = Some((self.prompt_messages(text), false));
        while let Some((prompts, skip_initial_poll)) = run.take() {
            self.run_agent_loop(Some(prompts), skip_initial_poll)?;
            // _handlePostAgentRun
            while let Some((message, entry_id)) = self.last_assistant.take() {
                if self.is_retryable(&message) && self.prepare_retry(&message, &entry_id)? {
                    self.run_agent_loop(None, false)?;
                    continue;
                }
                if message["stopReason"] == "error" && self.retry_attempt > 0 {
                    self.emit(json!({"type": "auto_retry_end", "success": false,
                        "attempt": self.retry_attempt, "finalError": message["errorMessage"]}));
                    self.retry_attempt = 0;
                }
                self.check_compaction(&message)?;
            }
            // `_runBeforeSettleBoundary()` and `agent.continue()`: messages still queued (the run ended on an error)
            // start another run, steering first.
            if !self.aborted() {
                let steering = self.poll_queue(true);
                run = if steering.is_empty() {
                    Some(self.poll_queue(false))
                        .filter(|m| !m.is_empty())
                        .map(|m| (m, false))
                } else {
                    Some((steering, true))
                };
            }
        }
        // `_agentRunAbortRequested`
        let aborted = self.aborted();
        self.emit(json!({"type": "agent_settled", "aborted": aborted}));
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------
// Print mode (main.ts after startup, modes/print-mode.ts)
// ---------------------------------------------------------------------------------------------

/// `processFileArguments` for text files: `<file name="...">` blocks.
fn file_text(files: &[String], cwd: &Path) -> Result<String, Unsupported> {
    let mut text = String::new();
    for file in files {
        let path = config::resolve_path(cwd, Path::new(file));
        let bytes = std::fs::read(&path).map_err(|_| Unsupported("unreadable @file".into()))?;
        if bytes.is_empty() {
            continue;
        }
        let image = [&b"\xff\xd8\xff"[..], b"\x89PNG", b"GIF8", b"RIFF", b"BM"];
        if image.iter().any(|sig| bytes.starts_with(sig)) {
            return unsupported("image @file");
        }
        let content = String::from_utf8_lossy(&bytes);
        text.push_str(&format!(
            "<file name=\"{}\">\n{}\n</file>\n",
            path.display(),
            config::json::strip_bom(&content)
        ));
    }
    Ok(text)
}

/// The prompts print mode sends: `buildInitialMessage` (stdin, `@file` text, first message),
/// then the other messages.
fn prompts(prepared: &Prepared, cwd: &Path) -> Result<Vec<String>, Unsupported> {
    let mut parts: Vec<String> = Vec::new();
    if let Some(stdin) = &prepared.stdin {
        let text = config::json::js_trim(&String::from_utf8_lossy(stdin)).to_string();
        if !text.is_empty() {
            parts.push(text);
        }
    }
    let files = file_text(&prepared.parsed.file_args, cwd)?;
    if !files.is_empty() {
        parts.push(files);
    }
    if let Some(first) = prepared.parsed.messages.first() {
        parts.push(first.clone());
    }
    let mut out: Vec<String> = Some(parts.concat())
        .filter(|m| !m.is_empty())
        .into_iter()
        .collect();
    out.extend(prepared.messages.iter().cloned());
    Ok(out)
}

/// `new Date(ms).toISOString()`.
/// `new Date(iso).getTime()` for the `YYYY-MM-DDTHH:MM:SS(.sss)Z` timestamps pi writes.
/// shortcut: other `Date.parse` formats give `None` (the original then gets NaN).
pub fn parse_iso_ms(text: &str) -> Option<f64> {
    let b = text.as_bytes();
    let num = |r: std::ops::Range<usize>| -> Option<i64> { text.get(r)?.parse().ok() };
    if b.len() < 20 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || !text.ends_with('Z') {
        return None;
    }
    let (y, m, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (h, min, s) = (num(11..13)?, num(14..16)?, num(17..19)?);
    let ms = match &text[19..text.len() - 1] {
        "" => 0,
        frac => frac.strip_prefix('.')?.get(..3)?.parse().ok()?,
    };
    // Howard Hinnant's days_from_civil.
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    Some((((days * 24 + h) * 60 + min) * 60 + s) as f64 * 1000.0 + ms as f64)
}

pub fn iso_timestamp(ms: u64) -> String {
    let days = (ms / 86_400_000) as i64;
    let rem = ms % 86_400_000;
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        rem / 3_600_000,
        rem / 60_000 % 60,
        rem / 1000 % 60,
        rem % 1000
    )
}

/// `crypto.randomUUID().slice(0, 8)`: eight random hex digits.
pub fn short_random_id() -> String {
    hex(&random_bytes::<4>())
}

/// `uuidv7()`: the millisecond timestamp, then random bits.
pub fn uuid_v7(ms: u64) -> String {
    let mut bytes = [0u8; 16];
    bytes[..6].copy_from_slice(&ms.to_be_bytes()[2..]);
    bytes[6..].copy_from_slice(&random_bytes::<10>());
    bytes[6] = 0x70 | (bytes[6] & 0x0f);
    bytes[8] = 0x80 | (bytes[8] & 0x3f);
    let hex = hex(&bytes);
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

/// `sessionManager.getHeader()` of a new session in `cwd`.
pub fn session_header(cwd: &str) -> Value {
    let now = ai::now_ms();
    json!({"type": "session", "version": 3, "id": uuid_v7(now), "timestamp": iso_timestamp(now), "cwd": cwd})
}

/// The agent session `createAgentSession` makes for a prepared startup: the tools, the system prompt options, the
/// thinking level, the transport, the session log, request auth and retry settings, before any prompt. `Err` for what
/// the port does not have; nothing was written then.
pub fn build_session<'a>(
    prepared: &'a Prepared,
    ctx: &'a Context,
) -> Result<Session<'a>, Unsupported> {
    build_session_for(prepared, ctx, &prepared.session)
}

/// [`build_session`] with another session target (interactive `/new`).
pub fn build_session_for<'a>(
    prepared: &'a Prepared,
    ctx: &'a Context,
    target: &SessionTarget,
) -> Result<Session<'a>, Unsupported> {
    build_session_with(prepared, ctx, |cwd| match target {
        SessionTarget::Open { file, .. } => SessionLog::open(file),
        target => Ok(SessionLog::new(cwd, target)),
    })
}

/// [`build_session`] on the log `log(cwd)` gives (interactive `/clone`): a log with messages is restored from.
pub fn build_session_with<'a>(
    prepared: &'a Prepared,
    ctx: &'a Context,
    log: impl FnOnce(&str) -> Result<SessionLog, Unsupported>,
) -> Result<Session<'a>, Unsupported> {
    let parsed = &prepared.parsed;
    let cwd = config::resolve_path(&ctx.cwd, Path::new("."));
    let cwd_text = cwd.to_str().ok_or(Unsupported("path".into()))?.to_string();
    let package_dir = ctx
        .docs_dir
        .parent()
        .ok_or(Unsupported("docs dir".into()))?
        .to_path_buf();

    let selection = tools::ToolSelection {
        tools: parsed.tools.clone(),
        exclude_tools: parsed.exclude_tools.clone(),
        no_tools: if parsed.no_tools {
            Some(tools::NoTools::All)
        } else if parsed.no_builtin_tools {
            Some(tools::NoTools::Builtin)
        } else {
            None
        },
        default_tools_setting: None,
    };
    let names = tools::resolve_enabled(&selection);
    if names.iter().any(|n| !tools::PORTED.contains(&n.as_str())) {
        return unsupported("powershell");
    }
    // A model's resize limits replace read's defaults; only the defaults are ported.
    let resize = &prepared.model.raw["inputLimits"]["images"]["resize"];
    let defaults = [
        ("maxWidth", 2000.0),
        ("maxHeight", 2000.0),
        ("maxBytes", 4718592.0),
        ("jpegQuality", 80.0),
    ];
    let default_resize = resize.as_object().is_none_or(|r| {
        r.iter().all(|(k, v)| {
            defaults
                .iter()
                .any(|(d, n)| d == k && v.as_f64() == Some(*n))
        })
    });
    if !default_resize && names.iter().any(|n| n == "read") {
        return unsupported("image resize limits");
    }
    let name_refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let declarations = tools::definitions(&cwd, &name_refs);

    let custom_prompt = parsed
        .system_prompt
        .as_deref()
        .map(resolve_prompt_input)
        .transpose()?;
    let append: Vec<String> = parsed
        .append_system_prompt
        .iter()
        .flatten()
        .map(|s| resolve_prompt_input(s))
        .collect::<Result<_, _>>()?;
    let context_files = if parsed.no_context_files {
        Vec::new()
    } else {
        load_context_files(&cwd, &prepared.config.agent_dir)?
    };
    let prompt_options = SystemPromptOptions {
        custom_prompt,
        selected_tools: names.clone(),
        append_system_prompt: append
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n"),
        cwd: cwd_text.clone(),
        context_files,
        package_dir,
    };
    let settings = &prepared.config.settings;
    let log = log(&cwd_text)?;
    let resumed = Some(log.context()).filter(|c| !c.messages.is_empty());
    let thinking = match &resumed {
        // An existing session restores its thinking level (`createAgentSession`); a CLI level or model would be
        // applied on top of it, which is not ported.
        Some(context) => {
            let session_model = context.model.as_ref();
            if prepared.thinking_level.is_some()
                || parsed.model.is_none()
                || session_model
                    .is_some_and(|(p, m)| *p != prepared.model.provider || *m != prepared.model.id)
            {
                return unsupported("resumed session with another model or thinking level");
            }
            if context.has_thinking_entry {
                context.thinking_level.clone()
            } else {
                settings
                    .default_thinking_level
                    .clone()
                    .unwrap_or_else(|| "medium".into())
            }
        }
        None => settings.thinking_level(
            prepared.thinking_level.as_deref(),
            &prepared.model.provider,
            &prepared.model.id,
        ),
    };
    let thinking = ai::clamp_thinking_level(&prepared.model, &thinking);
    let env = |k: &str| ctx.env.get(k).cloned();
    let route = ai::check_transport(&prepared.model, &env)?;
    let mut session = Session::new(
        &prepared.model,
        String::new(),
        thinking.clone(),
        declarations,
        prompt_options,
        log,
        route,
    )?;
    let registry = &prepared.config.registry;
    let provider = prepared.model.provider.as_str();
    session.auth_source = Some(Box::new(move || registry.request_auth(provider, &ctx.env)));
    session.retry = settings.retry.clone();
    session.agent_dir = prepared.config.agent_dir.clone();
    session.resumed = resumed.inspect(|c| session.messages = c.messages.clone());
    if parsed.offline {
        session.tool_env = vec![
            ("PI_OFFLINE".into(), "1".into()),
            ("PI_SKIP_VERSION_CHECK".into(), "1".into()),
        ];
    }
    Ok(session)
}

/// `main()` from the start of print mode to its exit code.
///
/// `Err` only before the first model request: from then on every situation this port does not
/// have ends the run with an error (see [`stopped`]) instead of handing it to the original,
/// which would send the request again.
pub fn run_print_mode(
    prepared: &Prepared,
    ctx: &Context,
    write: &mut dyn FnMut(Stream, &str),
) -> Result<u8, Unsupported> {
    let parsed = &prepared.parsed;
    let json_mode = match prepared.app_mode {
        AppMode::Print => parsed.mode == Some(config::Mode::Json),
        AppMode::Json => true,
        _ => return unsupported("mode"),
    };
    if parsed.verbose {
        return unsupported("verbose");
    }
    let cwd = config::resolve_path(&ctx.cwd, Path::new("."));
    let mut session = build_session(prepared, ctx)?;
    let prompts = prompts(prepared, &cwd)?;
    let thinking = session.thinking_level.clone();
    let registry = &prepared.config.registry;
    let provider = prepared.model.provider.as_str();
    session.json = json_mode;
    session.printer = Printer::new(write);
    session
        .printer
        .print(Stream::Stdout, &prepared.outcome.stdout);
    session
        .printer
        .print(Stream::Stderr, &prepared.outcome.stderr);
    if json_mode {
        let header = format!("{}\n", ai::stringify(&session.log.header));
        session.printer.print(Stream::Stdout, &header);
    }
    for (i, prompt) in prompts.iter().enumerate() {
        session.check_prompt(prompt, i == 0)?;
    }
    if session.needs_download() {
        return unsupported("tool download");
    }
    // `prompt()`'s auth check (`hasConfiguredAuth || checkAuth`) throws before the first run.
    let auth_error = match registry.has_configured_auth(provider) {
        _ if prompts.is_empty() => None,
        true => None,
        false => match registry.check_auth(provider, &ctx.env) {
            Ok(true) => None,
            Ok(false) => Some(format!(
                "No API key found for {provider}.\n\n{}",
                config::login_help(&ctx.docs_dir)
            )),
            Err(e) => Some(e),
        },
    };
    if auth_error.is_none() {
        // The first request needs auth; one that does not resolve is left to the original.
        match registry.request_auth(provider, &ctx.env) {
            Ok(Some(auth)) => session.auth = auth,
            Ok(None) | Err(_) if prompts.is_empty() => {}
            Ok(None) => return unsupported("a configured provider without request auth"),
            Err(e) => return unsupported(format!("auth resolution ({e})")),
        }
    }
    // createSessionManager (--name), then createAgentSession's initial entries.
    let started = (|| {
        if let Some(name) = parsed.name.as_deref() {
            session.log.append_session_info(name)?;
        }
        session
            .log
            .append_model_change(&prepared.model.provider, &prepared.model.id)?;
        session.log.append_thinking_level_change(&thinking)
    })();
    started.map_err(|e| Unsupported(format!("session file ({e})")))?;

    if let Some(error) = auth_error {
        session.commit();
        session.printer.print(Stream::Stderr, &format!("{error}\n"));
        return Ok(1);
    }
    let mut stop = None;
    for prompt in &prompts {
        if let Err(Unsupported(why)) = session.prompt(prompt) {
            if !session.requested {
                return unsupported(why);
            }
            stop = Some(why);
            break;
        }
    }

    session.commit();
    let out = &mut session.printer;
    if let Some(why) = stop {
        out.print(Stream::Stderr, &stopped(&why));
        return Ok(1);
    }
    let mut code = 0;
    if !json_mode && let Some(last) = session.messages.last().filter(|m| m["role"] == "assistant") {
        let stop = last["stopReason"].as_str().unwrap_or("");
        if stop == "error" || stop == "aborted" {
            let message = last["errorMessage"].as_str().filter(|m| !m.is_empty());
            let message = message.map_or(format!("Request {stop}"), String::from);
            out.print(Stream::Stderr, &format!("{message}\n"));
            return Ok(1);
        }
        for block in last["content"].as_array().into_iter().flatten() {
            if block["type"] == "text" {
                out.print(
                    Stream::Stdout,
                    &format!("{}\n", block["text"].as_str().unwrap_or("")),
                );
            }
        }
        if stop == "length" {
            let notice = "Response was truncated: the model reached its output token limit.\n";
            out.print(Stream::Stderr, notice);
            code = 1;
        }
    }
    Ok(code)
}

/// What a run prints when it reaches, after a model request, something this port does not
/// have: it stops there (exit code 1) rather than running the original, which would repeat the
/// request.
pub fn stopped(why: &str) -> String {
    format!("Error: pi stopped: {why} is not supported by the Rust port yet\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bash_executions_reach_the_model_as_user_text() {
        // Expected values from the original's bashExecutionToText and convertToLlm.
        let messages = vec![
            json!({"role": "bashExecution", "command": "ls", "output": "a\nb", "exitCode": 2, "cancelled": false,
                "truncated": true, "fullOutputPath": "/tmp/x.log", "timestamp": 5, "excludeFromContext": false}),
            json!({"role": "bashExecution", "command": "q", "output": "", "cancelled": true, "truncated": false,
                "timestamp": 6, "excludeFromContext": true}),
        ];
        let first = "Ran `ls`\n```\na\nb\n```\n\nCommand exited with code 2\n\n[Output truncated. Full output: /tmp/x.log]";
        assert_eq!(bash_execution_to_text(&messages[0]), first);
        assert_eq!(
            bash_execution_to_text(&messages[1]),
            "Ran `q`\n(no output)\n\n(command cancelled)"
        );
        let converted = convert_to_llm(&messages);
        assert_eq!(
            converted.as_ref(),
            [json!({"role": "user", "content": [{"type": "text", "text": first}], "timestamp": 5})]
        );
    }

    fn options(tools: &[&str]) -> SystemPromptOptions {
        SystemPromptOptions {
            selected_tools: tools.iter().map(|s| s.to_string()).collect(),
            cwd: "/w".into(),
            package_dir: "/pkg".into(),
            ..Default::default()
        }
    }

    #[test]
    fn system_prompt_sections() {
        let s = build_system_prompt_sections(&options(&["read", "grep", "find", "ls"]));
        let keys: Vec<&str> = s.keys().map(String::as_str).collect();
        assert_eq!(keys, ["preamble", "tools", "rules", "docs", "cwd"]);
        assert_eq!(
            s["rules"],
            "<rules>\n- Use read to examine files instead of cat or sed.\n- Be concise in your responses\n- Show file paths clearly when working with files\n</rules>"
        );
        assert_eq!(s["cwd"], "<cwd>\n/w\n</cwd>");
        let none = build_system_prompt_sections(&options(&[]));
        assert_eq!(
            none["tools"],
            "<tools>\n(none)\n\nAdditional tools may be available.\n</tools>"
        );
        let mut custom = options(&["read"]);
        custom.custom_prompt = Some("Terse.".into());
        custom.append_system_prompt = "Kind.".into();
        custom.context_files = vec![("/w/AGENTS.md".into(), "A\n".into())];
        let s = build_system_prompt_sections(&custom);
        assert_eq!(
            ai::system_message_text(&json!({"content": "", "sections": s})),
            "Terse.\n\n<addendum>\nKind.\n</addendum>\n\n<project_context>\nProject-specific instructions and guidelines:\n\n<project_instructions path=\"/w/AGENTS.md\">\nA\n\n</project_instructions>\n</project_context>\n\n<cwd>\n/w\n</cwd>"
        );
    }

    #[test]
    fn section_diff() {
        let a = build_system_prompt_sections(&options(&["read"]));
        assert_eq!(diff_sections(&a, &a), None);
        let patch = diff_sections(&Map::new(), &a).unwrap();
        assert_eq!(patch.len(), a.len());
        let mut b = a.clone();
        b.shift_remove("docs");
        assert_eq!(diff_sections(&a, &b).unwrap()["docs"], Value::Null);
    }

    #[test]
    fn context_files_walk_ancestors() {
        let root = std::env::temp_dir().join(format!("pi-session-ctx-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("a/b")).unwrap();
        std::fs::write(root.join("AGENTS.md"), "\u{feff}top").unwrap();
        std::fs::write(root.join("a/b/CLAUDE.md"), "inner").unwrap();
        let files = load_context_files(&root.join("a/b"), &root.join("agent")).unwrap();
        let found: Vec<(String, String)> = files
            .into_iter()
            .filter(|(p, _)| p.starts_with(root.to_str().unwrap()))
            .collect();
        assert_eq!(
            found,
            vec![
                (
                    root.join("AGENTS.md").display().to_string(),
                    "top".to_string()
                ),
                (
                    root.join("a/b/CLAUDE.md").display().to_string(),
                    "inner".to_string()
                ),
            ]
        );
        std::fs::write(root.join("a/.git"), "gitdir: x").unwrap();
        assert!(load_context_files(&root.join("a/b"), &root.join("agent")).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pi-session-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn branched_log_is_written_beside_with_its_parent_named() {
        let dir = temp_dir("branched");
        let file = dir.join("s.jsonl");
        let mut log = SessionLog::new("/w", &SessionTarget::File(file.clone()));
        log.append_model_change("fake", "fake-1").unwrap();
        let user = log
            .append_message(&json!({"role": "user", "content": "hi"}))
            .unwrap();
        log.append_message(&json!({"role": "assistant", "content": []}))
            .unwrap();
        let mut branched = log.branched(&user, None);
        assert_ne!(branched.session_id(), log.session_id());
        assert_eq!(
            branched.header["parentSession"],
            file.to_string_lossy().as_ref()
        );
        assert_eq!(
            branched.file.as_ref().unwrap().parent(),
            Some(dir.as_path())
        );
        assert_eq!(branched.entries().len(), 2);
        assert_eq!(branched.leaf_id(), Some(user.as_str()));
        branched.write_if_conversation().unwrap();
        let written = std::fs::read_to_string(branched.file.as_ref().unwrap()).unwrap();
        assert_eq!(written.lines().count(), 3);
        // In memory: no file and no parent.
        let mut memory = SessionLog::new("/w", &SessionTarget::InMemory);
        memory.append_model_change("fake", "fake-1").unwrap();
        let leaf = memory.leaf_id().unwrap().to_string();
        let copy = memory.branched(&leaf, None);
        assert!(copy.file.is_none() && copy.header.get("parentSession").is_none());
    }

    #[test]
    fn serialized_branch_has_a_fresh_header_and_chained_parents() {
        let mut log = SessionLog::new("/w", &SessionTarget::InMemory);
        log.append_model_change("fake", "fake-1").unwrap();
        log.append_message(&json!({"role": "user", "content": "hi"}))
            .unwrap();
        let trailing =
            |parent: &Value, time: &str| vec![json!({"parentId": parent, "timestamp": time})];
        let lines: Vec<Value> = log
            .serialize_branch(&trailing)
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines.len(), 4);
        // Trailing entries follow the last entry, at the header's time.
        assert_eq!(lines[3]["parentId"], lines[2]["id"]);
        assert_eq!(lines[3]["timestamp"], lines[0]["timestamp"]);
        assert_eq!(lines[0]["type"], "session");
        assert_eq!(lines[0]["id"], log.session_id());
        assert_eq!(lines[0]["cwd"], "/w");
        assert_eq!(lines[1]["parentId"], Value::Null);
        assert_eq!(lines[2]["parentId"], lines[1]["id"]);
        // `{...entry, parentId}` keeps the key where the entry has it.
        let keys: Vec<&String> = lines[2].as_object().unwrap().keys().collect();
        let stored: Vec<&String> = log.entries()[1].as_object().unwrap().keys().collect();
        assert_eq!(keys, stored);
    }

    #[test]
    fn session_file_is_created_with_the_first_conversation_message() {
        let dir = temp_dir("log");
        let file = dir.join("s.jsonl");
        let mut log = SessionLog::new("/w", &SessionTarget::File(file.clone()));
        log.append_session_info("a\r\n\nb ").unwrap();
        log.append_model_change("fake", "fake-1").unwrap();
        log.append_message(&json!({"role": "system", "content": ""}))
            .unwrap();
        assert!(!file.exists());
        let user = log
            .append_message(&json!({"role": "user", "content": "hi"}))
            .unwrap();
        let edit = log.append_context_edit(&user).unwrap();
        let lines: Vec<Value> = std::fs::read_to_string(&file)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines.len(), 6);
        assert_eq!(lines[0]["type"], "session");
        assert_eq!(lines[1]["name"], "a b");
        assert_eq!(lines[1]["parentId"], Value::Null);
        for pair in lines[1..].windows(2) {
            assert_eq!(pair[1]["parentId"], pair[0]["id"]);
        }
        let id = lines[4]["id"].as_str().unwrap();
        assert!(id.len() == 8 && id.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(lines[5], edit);
        let keys: Vec<&str> = edit
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            [
                "type",
                "id",
                "parentId",
                "timestamp",
                "targetId",
                "replacement"
            ]
        );

        let named = SessionLog::new("/w", &SessionTarget::NewIn(dir.clone()));
        let name = named
            .file
            .unwrap()
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        assert!(name.ends_with(&format!("_{}.jsonl", named.header["id"].as_str().unwrap())));
        assert!(!name.contains(':') && name.len() == "2026-11-28T00-12-05-714Z_".len() + 36 + 6);
        assert!(
            SessionLog::new("/w", &SessionTarget::InMemory)
                .file
                .is_none()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn compaction_estimates() {
        let system = json!({"role": "system", "content": "ab", "sections": {"x": "abcd", "y": null},
            "toolsAdded": [{"name": "r"}]});
        // 2 + 4 + 12 chars.
        assert_eq!(estimate_tokens(&system), 5.0);
        let call = json!({"role": "assistant", "stopReason": "toolUse",
            "content": [{"type": "toolCall", "name": "read", "arguments": {"p": 1}}],
            "usage": {"totalTokens": 100}});
        let result = json!({"role": "toolResult", "content": [{"type": "text", "text": "12345"}, {"type": "image"}]});
        assert_eq!(estimate_tokens(&result), (4805.0f64 / 4.0).ceil());
        let messages = [system.clone(), call.clone(), result.clone()];
        assert_eq!(estimate_context_tokens(&messages), 100.0 + 1202.0);
        let failed = json!({"role": "assistant", "stopReason": "error", "content": [], "usage": {"totalTokens": 7}});
        assert_eq!(last_usage(&[call, failed]), Some((100.0, 0)));
    }

    /// A model server for one test: answers each request with the next SSE body.
    fn serve(replies: Vec<String>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        use std::io::{BufRead, BufReader, Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let mut bodies = Vec::new();
            for reply in replies {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = v.trim().parse().unwrap();
                    }
                    if line == "\r\n" {
                        break;
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                bodies.push(String::from_utf8(body).unwrap());
                let head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n";
                stream
                    .write_all(format!("{head}{reply}").as_bytes())
                    .unwrap();
            }
            bodies
        });
        (url, handle)
    }

    fn chunk(delta: Value, finish: Value) -> String {
        let usage = json!({"prompt_tokens": 10, "completion_tokens": 1, "total_tokens": 11});
        format!(
            "data: {}\n\n",
            json!({"id": "r", "choices": [{"index": 0, "delta": delta, "finish_reason": finish}], "usage": usage})
        )
    }

    fn test_model(url: &str) -> Model {
        let raw = json!({"id": "fake-1", "name": "Fake 1", "api": "openai-completions", "provider": "fake",
            "baseUrl": url, "reasoning": false, "input": ["text"],
            "cost": {"input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0},
            "contextWindow": 128000, "maxTokens": 16384});
        Model {
            provider: "fake".into(),
            id: "fake-1".into(),
            name: Some("Fake 1".into()),
            api: "openai-completions".into(),
            base_url: url.into(),
            reasoning: false,
            input: vec!["text".into()],
            context_window: 128000.0,
            max_tokens: 16384.0,
            raw,
        }
    }

    fn session<'a>(model: &'a Model, dir: &Path, tools: &[&str]) -> Session<'a> {
        let mut options = options(tools);
        options.cwd = dir.display().to_string();
        let log = SessionLog::new(&options.cwd, &SessionTarget::InMemory);
        let declarations = tools::definitions(dir, tools);
        let route = ai::check_transport(model, &|_| None).unwrap();
        let mut s = Session::new(
            model,
            "k".into(),
            "off".into(),
            declarations,
            options,
            log,
            route,
        )
        .unwrap();
        s.agent_dir = dir.join("agent");
        s.retry.base_delay_ms = 0;
        s
    }

    fn types(events: &[Value]) -> Vec<String> {
        events
            .iter()
            .map(|e| e["type"].as_str().unwrap().to_string())
            .collect()
    }

    #[test]
    fn queued_messages_join_the_run() {
        let dir = temp_dir("queue");
        std::fs::write(dir.join("a.txt"), "hello\n").unwrap();
        let call = json!({"role": "assistant", "tool_calls": [
            {"index": 0, "id": "c1", "type": "function", "function": {"name": "read", "arguments": "{\"path\":\"a.txt\"}"}}]});
        let reply =
            |text: &str| chunk(json!({"content": text}), json!("stop")) + "data: [DONE]\n\n";
        let (url, server) = serve(vec![
            chunk(call, json!("tool_calls")) + "data: [DONE]\n\n",
            reply("read it"),
            reply("one"),
            reply("two"),
        ]);
        let model = test_model(&url);
        let mut s = session(&model, &dir, &["read"]);
        let user = |text: &str| json!({"role": "user", "content": [{"type": "text", "text": text}], "timestamp": 1});
        let queue = Queue {
            steering: [user("steer")].into(),
            follow_up: [user("first"), user("second")].into(),
            ..Queue::default()
        };
        s.queue = Some(std::sync::Arc::new(std::sync::Mutex::new(queue)));
        s.prompt("go").unwrap();
        let bodies = server.join().unwrap();
        // Steering queued while the run started joins its first request; each follow-up gets a turn of its own
        // once the agent would stop, one at a time, in the same run.
        assert_eq!(bodies.len(), 4);
        assert!(bodies[0].contains("go") && bodies[0].contains("steer"));
        assert!(bodies[2].contains("first"));
        assert!(!bodies[2].contains("second") && bodies[3].contains("second"));
        let kinds = types(&s.events);
        assert_eq!(kinds.iter().filter(|t| *t == "turn_start").count(), 4);
        assert_eq!(kinds.iter().filter(|t| *t == "agent_end").count(), 1);
        let queue = s.queue.as_ref().unwrap().lock().unwrap();
        assert!(queue.steering.is_empty() && queue.follow_up.is_empty());
    }

    #[test]
    fn a_queue_in_all_mode_sends_every_message_in_one_turn() {
        let dir = temp_dir("queue-all");
        let reply =
            |text: &str| chunk(json!({"content": text}), json!("stop")) + "data: [DONE]\n\n";
        let (url, server) = serve(vec![reply("done"), reply("both")]);
        let model = test_model(&url);
        let mut s = session(&model, &dir, &[]);
        let user = |text: &str| json!({"role": "user", "content": [{"type": "text", "text": text}], "timestamp": 1});
        let queue = Queue {
            follow_up: [user("first"), user("second")].into(),
            follow_up_all: true,
            ..Queue::default()
        };
        s.queue = Some(std::sync::Arc::new(std::sync::Mutex::new(queue)));
        s.prompt("go").unwrap();
        let bodies = server.join().unwrap();
        assert_eq!(bodies.len(), 2);
        assert!(bodies[1].contains("first") && bodies[1].contains("second"));
    }

    #[test]
    fn runs_tool_calls_between_requests() {
        let dir = temp_dir("tools");
        std::fs::write(dir.join("a.txt"), "hello\n").unwrap();
        let calls = json!({"role": "assistant", "tool_calls": [
            {"index": 0, "id": "c1", "type": "function", "function": {"name": "read", "arguments": "{\"path\":\"a.txt\"}"}},
            {"index": 1, "id": "c2", "type": "function", "function": {"name": "nosuch", "arguments": "{}"}},
            {"index": 2, "id": "c3", "type": "function", "function": {"name": "edit", "arguments": r#"{"path":"a.txt","edits":"[{\"oldText\":\"hello\",\"newText\":\"bye\"}]"}"#}}]});
        let (url, server) = serve(vec![
            chunk(calls, json!("tool_calls")) + "data: [DONE]\n\n",
            chunk(json!({"content": "done"}), json!("stop")) + "data: [DONE]\n\n",
        ]);
        let model = test_model(&url);
        let mut s = session(&model, &dir, &["read", "edit"]);
        s.prompt("go").unwrap();
        let bodies = server.join().unwrap();
        assert_eq!(bodies.len(), 2);
        let kinds = types(&s.events);
        let tool_events: Vec<&str> = kinds
            .iter()
            .map(String::as_str)
            .filter(|t| t.starts_with("tool_"))
            .collect();
        assert_eq!(
            tool_events,
            [
                "tool_execution_start",
                "tool_execution_start",
                "tool_execution_end",
                "tool_execution_start",
                "tool_execution_end",
                "tool_execution_end"
            ]
        );
        let results: Vec<&Value> = s
            .messages
            .iter()
            .filter(|m| m["role"] == "toolResult")
            .collect();
        assert_eq!(results.len(), 3);
        assert_eq!(results[0]["content"][0]["text"], "hello\n");
        assert!(results[0].get("durationMs").is_some());
        assert_eq!(results[1]["content"][0]["text"], "Tool nosuch not found");
        assert!(results[1].get("durationMs").is_none());
        assert_eq!(results[2]["isError"], false);
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "bye\n");
        // The edit call's `edits` string was parsed in place: the transcript and the next request
        // carry the array.
        assert_eq!(
            s.messages[2]["content"][2]["arguments"]["edits"][0]["oldText"],
            "hello"
        );
        assert!(bodies[1].contains(r#"\"edits\":[{\"oldText\":\"hello\""#));
        assert_eq!(kinds.last().unwrap(), "agent_settled");
        assert_eq!(kinds.iter().filter(|t| *t == "turn_start").count(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The events since the last flush, and each flushed batch with its stats.
    type Seen = (Vec<String>, Vec<(Vec<String>, FooterStats)>);

    /// Records the observer's batches as event type lists, with the stats at each flush.
    struct Batches(std::rc::Rc<std::cell::RefCell<Seen>>);

    impl Observer for Batches {
        fn event(&mut self, event: &Value, partial: Option<&Value>) {
            let mut kind = event["type"].as_str().unwrap().to_string();
            if let Some(p) = partial {
                kind += &format!("({})", p["content"][0]["text"].as_str().unwrap_or(""));
            }
            self.0.borrow_mut().0.push(kind);
        }

        fn flush(&mut self, stats: FooterStats) {
            let mut state = self.0.borrow_mut();
            let batch = std::mem::take(&mut state.0);
            state.1.push((batch, stats));
        }
    }

    #[test]
    fn observer_gets_one_batch_per_wait_with_the_stats_then() {
        let dir = temp_dir("observer");
        let (url, server) = serve(vec![
            chunk(json!({"role": "assistant", "content": "hi"}), Value::Null)
                + &chunk(json!({}), json!("stop"))
                + "data: [DONE]\n\n",
        ]);
        let model = test_model(&url);
        let mut s = session(&model, &dir, &[]);
        let seen = std::rc::Rc::new(std::cell::RefCell::new((Vec::new(), Vec::new())));
        s.observer = Some(Box::new(Batches(seen.clone())));
        s.prompt("go").unwrap();
        s.flush_events();
        server.join().unwrap();
        let (pending, batches) = &*seen.borrow();
        assert!(pending.is_empty());
        let kinds: Vec<Vec<&str>> = batches
            .iter()
            .map(|(b, _)| b.iter().map(String::as_str).collect())
            .collect();
        // The prompt's messages go out with the request; then each read; then the run's end.
        assert_eq!(kinds[0][..2], ["agent_start", "turn_start"]);
        assert_eq!(kinds[0].last(), Some(&"message_end"));
        assert!(kinds[0].contains(&"message_start"));
        assert!(
            kinds[1..kinds.len() - 1]
                .iter()
                .flatten()
                .any(|k| *k == "message_update(hi)")
        );
        let last = kinds.last().unwrap();
        assert_eq!(last.last(), Some(&"agent_settled"));
        assert!(last.contains(&"message_end") && last.contains(&"agent_end"));
        // Before the reply the context is the estimate of the system prompt and the prompt; after it, the usage.
        let (_, before) = &batches[0];
        assert_eq!((before.input, before.output), (0.0, 0.0));
        assert!(before.context_tokens > 0.0);
        let (_, after) = batches.last().unwrap();
        assert_eq!(
            (after.input, after.output, after.context_tokens),
            (10.0, 1.0, 11.0)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An observer that aborts the run once a batch with the streamed text was flushed, as the UI does when Escape
    /// comes in while that batch still waits in its queue.
    struct AbortAfterText(
        std::rc::Rc<std::cell::RefCell<Seen>>,
        std::sync::Arc<http::Abort>,
    );

    impl Observer for AbortAfterText {
        fn event(&mut self, event: &Value, partial: Option<&Value>) {
            Batches(self.0.clone()).event(event, partial);
        }

        fn flush(&mut self, stats: FooterStats) {
            Batches(self.0.clone()).flush(stats);
            let seen = self.0.borrow();
            if seen
                .1
                .iter()
                .flat_map(|(b, _)| b)
                .any(|k| k == "message_update(hi)")
            {
                self.1.abort();
            }
        }
    }

    #[test]
    fn abort_while_waiting_for_the_stream_ends_the_run_as_aborted() {
        use std::io::{BufRead, BufReader, Write};
        let dir = temp_dir("abort");
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let (closed_tx, closed_rx) = std::sync::mpsc::channel();
        // One request: the head and the first text, then the stream stays open until the client goes away.
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" {
                    break;
                }
            }
            let head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\n\r\n";
            let text = chunk(json!({"role": "assistant", "content": "hi"}), Value::Null);
            stream
                .write_all(format!("{head}{text}").as_bytes())
                .unwrap();
            let mut rest = Vec::new();
            let _ = std::io::Read::read_to_end(&mut reader, &mut rest);
            closed_tx.send(()).unwrap();
            listener.set_nonblocking(true).unwrap();
            listener.accept().is_ok()
        });
        let model = test_model(&url);
        let mut s = session(&model, &dir, &[]);
        let abort = std::sync::Arc::new(http::Abort::default());
        s.set_abort(abort.clone());
        let seen = std::rc::Rc::new(std::cell::RefCell::new((Vec::new(), Vec::new())));
        s.observer = Some(Box::new(AbortAfterText(seen.clone(), abort.clone())));
        s.prompt("go").unwrap();
        s.flush_events();
        closed_rx.recv().unwrap();
        assert!(!server.join().unwrap(), "no request after the abort");
        let message = s.messages.last().unwrap();
        assert_eq!(message["stopReason"], "aborted");
        assert_eq!(message["content"][0]["text"], "hi");
        let (_, batches) = &*seen.borrow();
        let kinds: Vec<&str> = batches
            .iter()
            .flat_map(|(b, _)| b)
            .map(String::as_str)
            .collect();
        let at = |k: &str| kinds.iter().rposition(|x| *x == k).unwrap();
        // The batch with the text came first; the aborted message ends the run after it.
        assert!(at("message_update(hi)") < at("message_end"));
        assert!(at("message_end") < at("turn_end") && at("turn_end") < at("agent_end"));
        assert_eq!(kinds.last(), Some(&"agent_settled"));
        assert_eq!(s.events.last().unwrap()["aborted"], true);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_aborted_signal_sends_nothing_and_a_reset_one_runs_again() {
        let dir = temp_dir("abort-first");
        let (url, server) = serve(vec![
            chunk(json!({"role": "assistant", "content": "ok"}), json!("stop"))
                + "data: [DONE]\n\n",
        ]);
        let model = test_model(&url);
        let mut s = session(&model, &dir, &["read"]);
        let abort = std::sync::Arc::new(http::Abort::default());
        s.set_abort(abort.clone());
        abort.abort();
        s.prompt("first").unwrap();
        let first = s.messages.last().unwrap().clone();
        assert_eq!(first["stopReason"], "aborted");
        assert_eq!(first["content"], json!([]));
        // The next run's controller is new: the wake-up the abort left behind does not end it.
        abort.reset();
        s.prompt("second").unwrap();
        assert_eq!(s.messages.last().unwrap()["stopReason"], "stop");
        let bodies = server.join().unwrap();
        assert_eq!(bodies.len(), 1);
        // The aborted reply is left out of the next request.
        assert!(bodies[0].contains("second") && !bodies[0].contains("Request was aborted"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn json_lines_are_written_once_the_request_goes_out() {
        let dir = temp_dir("printing");
        let (url, server) = serve(vec![chunk(
            json!({"role": "assistant", "content": "yo"}),
            json!("stop"),
        )]);
        let model = test_model(&url);
        let mut written: Vec<(Stream, String)> = Vec::new();
        let mut write = |to: Stream, text: &str| written.push((to, text.to_string()));
        let mut s = session(&model, &dir, &[]);
        s.json = true;
        s.printer = Printer::new(&mut write);
        s.printer.print(Stream::Stderr, "startup warning\n");
        s.prompt("hi").unwrap();
        let events = s.events.clone();
        drop(s);
        server.join().unwrap();
        assert_eq!(
            written[0],
            (Stream::Stderr, "startup warning\n".to_string())
        );
        let lines: Vec<Value> = written[1..]
            .iter()
            .map(|(to, line)| {
                assert_eq!(*to, Stream::Stdout);
                serde_json::from_str(line.strip_suffix('\n').unwrap()).unwrap()
            })
            .collect();
        assert_eq!(lines, events);
        // One read: `message_start` already shows the reply.
        let start = events
            .iter()
            .filter(|e| e["type"] == "message_start")
            .nth(2)
            .unwrap();
        assert_eq!(start["message"]["content"][0]["text"], "yo");
    }

    #[test]
    fn declines_unworded_connection_failures_before_writing_anything() {
        use std::io::Write;
        // An https base URL at a plain HTTP server: the TLS handshake fails before anything is sent.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("https://{}/v1", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = stream.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n");
        });
        let dir = temp_dir("unworded");
        let model = test_model(&url);
        let mut written = Vec::new();
        let mut write = |_: Stream, text: &str| written.push(text.to_string());
        let mut s = session(&model, &dir, &[]);
        s.json = true;
        s.printer = Printer::new(&mut write);
        let result = s.prompt("hi");
        assert!(
            matches!(&result, Err(Unsupported(why)) if why.starts_with("connecting (TLS: ")),
            "{result:?}"
        );
        assert!(!s.requested);
        drop(s);
        assert!(written.is_empty());
    }

    #[test]
    fn retries_provider_errors_then_reports_them() {
        let dir = temp_dir("retry");
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let model = test_model(&format!("http://127.0.0.1:{port}/v1"));
        let mut s = session(&model, &dir, &[]);
        s.prompt("hi").unwrap();
        assert!(s.requested);
        let kinds = types(&s.events);
        assert_eq!(kinds.iter().filter(|t| *t == "auto_retry_start").count(), 3);
        assert_eq!(kinds.iter().filter(|t| *t == "entry_appended").count(), 3);
        let end = s
            .events
            .iter()
            .find(|e| e["type"] == "auto_retry_end")
            .unwrap();
        let error = format!("Connection error.: connect ECONNREFUSED 127.0.0.1:{port}");
        assert_eq!(
            end,
            &json!({"type": "auto_retry_end", "success": false, "attempt": 3, "finalError": error})
        );
        let ends: Vec<&Value> = s
            .events
            .iter()
            .filter(|e| e["type"] == "agent_end")
            .collect();
        assert_eq!(
            ends.iter()
                .map(|e| e["willRetry"].as_bool().unwrap())
                .collect::<Vec<_>>(),
            [true, true, true, false]
        );
        // Failed attempts are omitted from the context; the last one stays.
        let failed = s
            .messages
            .iter()
            .filter(|m| m["stopReason"] == "error")
            .count();
        assert_eq!(failed, 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn timestamps_and_ids() {
        assert_eq!(iso_timestamp(1_795_824_725_714), "2026-11-28T00:12:05.714Z");
        assert_eq!(iso_timestamp(0), "1970-01-01T00:00:00.000Z");
        let id = uuid_v7(1_795_824_725_714);
        assert_eq!(id.len(), 36);
        assert!(id.starts_with("01a21f7e-aed2-7"));
    }
}
