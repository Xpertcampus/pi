//! The agent session of an interactive run, on its own thread: `AgentSession.prompt` and `session.subscribe` as
//! `interactive-mode.ts` drives them (`run()`'s input loop, `handleEvent`).
//!
//! The session (`session::Session`, print mode's agent loop) blocks on each request and tool, so it runs on a worker
//! thread. Its events reach the UI thread's loop as one [`runtime::Io::Message`] per batch: everything emitted
//! between two waits (the network, a tool, a retry delay, the end of the run), which is what the original's handlers
//! see before its event loop gets to render. Each batch carries the footer's stats as they were at its end.
//!
//! Messages, as JSON: `{"type": "batch", "events": [{"event", "partial"}], "stats": {...}}`, then once a prompt is
//! done `{"type": "done"}`; a prompt the port declines before sending anything is `{"type": "declined", "text",
//! "why"}`; something it does not have after a request was sent is `{"type": "stopped", "why"}`, after which the
//! session takes no more prompts.
//!
//! Escape sets the session's [`Abort`] from the UI thread. The worker sees it at its next wait (a connect, send or
//! read), ends the response as aborted and sends the rest of the run as usual. Batches already queued before the
//! abort are still shown first, as the original had handled those events before its Escape.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use tui_rs::runtime::{self, Io};

use super::super::ai;
use super::super::config::auth::RequestAuth;
use super::super::config::{Context, Prepared, SessionTarget};
use super::super::http::Abort;
use super::super::session::{self, FooterStats, Observer, Queue, Unsupported, UserBashContext};

/// What the UI asks of the session, in order.
pub enum Request {
    /// `session.prompt(text)`.
    Prompt(String),
    /// `session.setSessionName(name)`: only the entry; the UI shows the name itself.
    Name(String),
    /// `getSessionStats()` and what `/session` shows besides: answered with a `session_stats` message.
    Stats,
    /// `runtimeHost.newSession()`: answered with a `new_session` message.
    New,
    /// `session.setThinkingLevel(level)` with a level the model supports: the agent's level and, when it changes,
    /// a `thinking_level_change` entry.
    ThinkingLevel(String),
    /// `recordBashResult` of a `!` command that ended while the agent was idle: answered with a `stats` message.
    RecordBash(Value),
    /// `/debug`'s log at `path`: the UI's part, then `agent.state.messages` as JSON lines. Answered with a
    /// `debug_written` message; a failed write answers nothing, as the original throws before it shows anything.
    Debug { path: String, head: String },
    /// `exportToJsonl(path)` with a resolved path: answered with `exported` or `export_failed`.
    ExportJsonl(String),
    /// `exportToHtml(path)` with the path as typed (`~` expanded) and the theme's resolved colours: answered with
    /// `exported` or `export_failed`.
    ExportHtml {
        path: Option<String>,
        colors: Vec<(String, String)>,
    },
    /// `/bug`'s Export as Zip (`summarizeForBugReport` when asked, `buildBundle`, `exportZip`): answered with
    /// `bug_exported` (the archive's path and the report id), `bug_failed` (the message the original shows),
    /// `bug_cancelled` (the summary was aborted) or `bug_declined` (a summary request that is not ported).
    BugReport {
        hint: Option<String>,
        include_session: bool,
        include_summary: bool,
        version: String,
    },
    /// `runtimeHost.fork(leafId, { position: "at" })` (`/clone`, `None`) or `fork(entryId)` (`/fork`: the new session
    /// ends before that user message). Answered with `forked` (the new session, its transcript and the message's
    /// text), `nothing_to_clone`, `fork_failed` (the original's error), or `fork_declined` (not ported; the session
    /// stays as it was).
    Fork(Option<String>),
    /// `getUserMessagesForForking()`: answered with `fork_messages`.
    ForkMessages,
    /// The branch's messages as `rebuildChatFromMessages` draws them: answered with `reloaded`.
    Reload,
    /// `compact(customInstructions)`: `compaction_start`, then `compaction_end` (the result with the kept transcript, an
    /// `error`, or `aborted`) or `compaction_declined` (not ported; nothing was sent).
    Compact(Option<String>),
    /// `getTree()`'s entries and `getLeafId()`: answered with `tree`.
    Tree,
    /// `navigateTree(id)` without a summary: answered with `navigated` (the branch's transcript, and a user message's
    /// text for the editor) or `navigate_failed`.
    Navigate(String),
    /// `appendLabelChange(id, label)`; nothing is answered.
    Label { id: String, label: Option<String> },
    /// `runtimeHost.importFromJsonl(path)` of a resolved path (`shown` as typed, for the status): answered with
    /// `forked` (`import` set), `import_failed` (the original's error), or `import_declined` (not ported).
    Import { path: String, shown: String },
    /// `runtimeHost.switchSession(path)` (`/resume`): answered with `forked` (`resume` set) or `resume_declined` (not
    /// ported; the session stays as it was).
    Resume(String),
    /// `session.setModel(model)` with the thinking level the UI chose for it (`_getThinkingLevelForModelSwitch`, clamped):
    /// answered with `model_set`, `model_failed` (the original's error), or `model_declined` (not ported; the session
    /// keeps its model).
    SetModel {
        provider: String,
        id: String,
        thinking: String,
    },
    /// `getLogoutProviderOptions()`: answered with `credentials` or `credentials_failed`.
    Credentials,
    /// `modelRuntime.logout(id)` of a listed credential (its name and type come back for the message): answered with
    /// `logged_out`, `logout_failed`, or `logout_declined`.
    Logout {
        id: String,
        name: String,
        kind: String,
    },
}

/// The UI's side of the worker.
pub struct Handle {
    pub requests: Sender<Request>,
    /// The session's `abort()`: the UI resets it before it sends a prompt and sets it to stop the run.
    pub abort: Arc<Abort>,
    /// `abortBash()`.
    pub bash_abort: Arc<Abort>,
    /// The agent's queues, filled while a run is active (`steer`, `followUp`).
    pub queue: Arc<Mutex<Queue>>,
    /// `session.executeBash(command, onChunk, { excludeFromContext })` on its own thread, so it runs while the agent
    /// works: `bash_chunk` messages while it runs, then `bash_done` or `bash_failed`.
    pub bash: Sender<(String, bool)>,
}

/// The session's subscriber on the worker: events are held until the run waits.
struct Forward {
    io: Sender<Io>,
    batch: Vec<Value>,
}

impl Observer for Forward {
    fn event(&mut self, event: &Value, partial: Option<&Value>) {
        self.batch
            .push(json!({"event": event, "partial": partial.cloned()}));
    }

    fn flush(&mut self, stats: FooterStats) {
        if self.batch.is_empty() {
            return;
        }
        let events = std::mem::take(&mut self.batch);
        let _ = self.io.send(Io::Message(json!({
            "type": "batch",
            "events": events,
            "stats": stats_json(&stats),
        })));
    }
}

pub fn stats_json(s: &FooterStats) -> Value {
    json!({"input": s.input, "output": s.output, "cacheRead": s.cache_read, "cacheWrite": s.cache_write,
        "cost": s.cost, "latestCacheHitRate": s.latest_cache_hit_rate, "contextTokens": s.context_tokens})
}

pub fn stats_from_json(v: &Value) -> FooterStats {
    let n = |k: &str| v[k].as_f64().unwrap_or(0.0);
    FooterStats {
        input: n("input"),
        output: n("output"),
        cache_read: n("cacheRead"),
        cache_write: n("cacheWrite"),
        cost: n("cost"),
        latest_cache_hit_rate: v["latestCacheHitRate"].as_f64(),
        // NaN (unknown, after a compaction) arrives as null.
        context_tokens: v["contextTokens"].as_f64().unwrap_or(f64::NAN),
    }
}

/// `getSessionStats()` over the session's entries, plus whether a request was sent (the cache warmer's state).
fn session_stats(session: &session::Session) -> Value {
    let (mut user, mut assistant, mut tool_results, mut total, mut tool_calls) = (0, 0, 0, 0, 0);
    let (mut input, mut output, mut cache_read, mut cache_write, mut cost) =
        (0.0, 0.0, 0.0, 0.0, 0.0);
    let mut add = |usage: &Value| {
        let n = |k: &str| usage[k].as_f64().unwrap_or(0.0);
        input += n("input");
        output += n("output");
        cache_read += n("cacheRead");
        cache_write += n("cacheWrite");
        cost += usage["cost"]["total"].as_f64().unwrap_or(0.0);
    };
    for entry in session
        .log
        .entries()
        .iter()
        .filter(|e| e["type"] == "message")
    {
        total += 1;
        let message = &entry["message"];
        match message["role"].as_str() {
            Some("user") => user += 1,
            Some("toolResult") => {
                tool_results += 1;
                if message["usage"].is_object() {
                    add(&message["usage"]);
                }
            }
            Some("assistant") => {
                assistant += 1;
                let content = message["content"].as_array().into_iter().flatten();
                tool_calls += content.filter(|c| c["type"] == "toolCall").count();
                add(&message["usage"]);
            }
            _ => {}
        }
    }
    json!({
        "type": "session_stats",
        "file": session.log.file.as_ref().map(|f| f.to_string_lossy()),
        "id": session.log.session_id(),
        "totalMessages": total, "userMessages": user, "assistantMessages": assistant,
        "toolCalls": tool_calls, "toolResults": tool_results,
        "tokens": {"input": input, "output": output, "cacheRead": cache_read, "cacheWrite": cache_write,
            "total": input + output + cache_read + cache_write},
        "cost": cost,
        "requested": session.requested,
    })
}

/// `runtimeHost.fork(entryId, { position })` up to the next runtime: its session, and for `/fork` the chosen
/// message's text. `Err` is the reply that says why not.
fn fork<'a>(
    prepared: &'a Prepared,
    ctx: &'a Context,
    auth: &RequestAuth,
    session: &session::Session<'a>,
    entry_id: Option<&str>,
) -> Result<(session::Session<'a>, Option<String>), Value> {
    let failed = |error: &str| json!({"type": "fork_failed", "error": error});
    let log = &session.log;
    // position "at" forks at the leaf; "before" at the parent of a user message, whose text goes back to the editor.
    let (target, selected_text) = match entry_id {
        None => match log.leaf_id() {
            Some(leaf) => (Some(leaf.to_string()), None),
            None => return Err(json!({"type": "nothing_to_clone"})),
        },
        Some(id) => {
            let entry = log.entries().iter().find(|e| e["id"] == id);
            let Some(entry) =
                entry.filter(|e| e["type"] == "message" && e["message"]["role"] == "user")
            else {
                return Err(failed("Invalid entry ID for forking"));
            };
            let text = session::user_message_text(&entry["message"]);
            (entry["parentId"].as_str().map(String::from), Some(text))
        }
    };
    let dir = prepared.session.session_dir();
    let next = match target {
        // From the start: a new session (a new file in the session dir) that names this one as its parent.
        None => {
            let target = dir.map_or(SessionTarget::InMemory, SessionTarget::NewIn);
            let mut next =
                session::SessionLog::new(log.header["cwd"].as_str().unwrap_or(""), &target);
            if let Some(file) = &log.file {
                next.header["parentSession"] = json!(file.to_string_lossy());
            }
            next
        }
        // A saved session forks from its file, which exists once it holds a conversation.
        Some(_) if log.file.as_ref().is_some_and(|f| !f.exists()) => {
            return Err(failed(
                "This session has not been saved yet. Send a message before cloning or forking it.",
            ));
        }
        Some(leaf) => log.branched(&leaf, dir.as_deref()),
    };
    let mut next = session::build_session_with(prepared, ctx, |_| Ok(next))
        .and_then(|s| start(prepared, ctx, Some(auth.clone()), s, false))
        .map_err(|Unsupported(why)| json!({"type": "fork_declined", "clone": entry_id.is_none(), "why": why}))?;
    if let Err(e) = next.log.write_if_conversation() {
        let file = next
            .log
            .file
            .as_ref()
            .map(|f| f.to_string_lossy().into_owned());
        let error = super::super::tools::path_utils::fs_error(&e, "open", file.as_deref());
        return Err(failed(&error));
    }
    Ok((next, selected_text))
}

/// `runtimeHost.importFromJsonl(path)` up to the next runtime: the file copied into the session dir (as
/// `name-N.jsonl` when the name is taken; a file already there opens in place), then opened. `Err` is the reply that
/// says why not; a declined import leaves no copy.
fn import<'a>(
    prepared: &'a Prepared,
    ctx: &'a Context,
    auth: &RequestAuth,
    path: &Path,
) -> Result<session::Session<'a>, Value> {
    let declined = |why: &str| json!({"type": "import_declined", "why": why});
    if !path.exists() {
        let error = format!("File not found: {}", path.display());
        return Err(json!({"type": "import_failed", "error": error}));
    }
    // In memory the original fails on `mkdir('')` and reports a crash.
    let Some(dir) = prepared.session.session_dir() else {
        return Err(declined("import into an in-memory session"));
    };
    std::fs::create_dir_all(&dir).map_err(|e| declined(&e.to_string()))?;
    let name = path.file_name().unwrap_or_default();
    let mut destination = dir.join(name);
    let canonical = |p: &Path| std::fs::canonicalize(p).ok();
    let stored = canonical(path) == canonical(&dir).map(|d| d.join(name));
    if !stored {
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        let ext = path
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy()))
            .unwrap_or_default();
        let mut suffix = 1;
        while destination.exists() {
            destination = dir.join(format!("{stem}-{suffix}{ext}"));
            suffix += 1;
        }
        std::fs::copy(path, &destination).map_err(|e| declined(&e.to_string()))?;
    }
    open_in_cwd(prepared, ctx, auth, &destination, dir).map_err(|Unsupported(why)| {
        if !stored {
            let _ = std::fs::remove_file(&destination);
        }
        declined(&why)
    })
}

/// A session file opened as the next runtime's session, which runs in the session's cwd: the original asks for
/// another one when that is gone, which is not ported, so a session from another cwd is declined.
fn open_in_cwd<'a>(
    prepared: &'a Prepared,
    ctx: &'a Context,
    auth: &RequestAuth,
    file: &Path,
    dir: PathBuf,
) -> Result<session::Session<'a>, Unsupported> {
    let cwd = super::super::config::resolve_path(&ctx.cwd, Path::new("."));
    let target = SessionTarget::Open {
        file: file.to_path_buf(),
        dir,
    };
    let s = session::build_session_for(prepared, ctx, &target)?;
    if s.log.header["cwd"].as_str() != cwd.to_str() {
        return Err(Unsupported("session from another cwd".into()));
    }
    start(prepared, ctx, Some(auth.clone()), s, false)
}

/// What the UI redraws after a session switch (`forked`): the new session, its transcript and footer state.
fn switched(session: &session::Session) -> Value {
    let transcript = session.resumed.as_ref().map(|c| c.shown.clone());
    json!({"type": "forked", "id": session.log.session_id(),
    "file": session.log.file.as_ref().map(|f| f.to_string_lossy()),
    "transcript": transcript.unwrap_or_default(), "sessionName": session.log.session_name(),
    "thinkingLevel": session.thinking_level, "stats": stats_json(&session.footer_stats())})
}

/// The new runtime's session takes the worker's abort signal, queues and subscriber from the one it replaces.
fn adopt<'a>(
    next: &mut session::Session<'a>,
    previous: &mut session::Session<'a>,
    abort: &Arc<Abort>,
    queue: &Arc<Mutex<Queue>>,
) {
    next.set_abort(abort.clone());
    next.queue = Some(queue.clone());
    next.observer = previous.observer.take();
}

/// `exportSessionToHtml(sessionManager, agent.state, { outputPath })`: the written path, relative to the cwd when
/// given so (`pi-session-<file>.html` by default).
fn export_html(
    session: &session::Session,
    ctx: &Context,
    path: Option<String>,
    colors: &[(String, String)],
) -> Result<String, String> {
    let file = (session.log.file.as_ref()).ok_or("Cannot export in-memory session to HTML")?;
    if !file.exists() {
        return Err("Nothing to export yet - start a conversation first".into());
    }
    let (system_prompt, tools) = system_prompt_and_tools(session);
    let data = json!({"header": session.log.header, "entries": session.log.entries(),
        "leafId": session.log.leaf_id(), "systemPrompt": system_prompt, "tools": tools});
    let package_dir = ctx.docs_dir.parent().unwrap_or(Path::new("."));
    let html = super::export_html::generate_html(
        &super::export_html::template_dir(package_dir),
        colors,
        &data,
    )?;
    let path = path.unwrap_or_else(|| {
        let stem = file.file_stem().unwrap_or_default().to_string_lossy();
        format!("{}-session-{stem}.html", super::APP_NAME)
    });
    let target = ctx.cwd.join(&path);
    std::fs::write(&target, html)
        .map_err(|e| super::super::tools::path_utils::fs_error(&e, "open", target.to_str()))?;
    Ok(path)
}

/// `pi.share`'s data: `state.systemPrompt` and each active tool's name, description and parameters.
fn system_prompt_and_tools(session: &session::Session) -> (String, Vec<Value>) {
    let system = ai::current_system_message(&session.messages);
    let tools = (session.tools.iter())
        .map(|t| json!({"name": t["name"], "description": t["description"], "parameters": t["parameters"]}))
        .collect();
    (
        system.map_or(String::new(), |m| ai::system_message_text(&m)),
        tools,
    )
}

/// `buildBundle` and `exportZip` of `/bug`: the archive written to the cwd, then the report recorded in the session
/// (and the crash log cleared once attached). `Ok` holds the path and the report id.
fn bug_report(
    session: &mut session::Session,
    prepared: &Prepared,
    ctx: &Context,
    (hint, include_session, version): (Option<&str>, bool, &str),
    summary: Option<String>,
) -> Result<(String, String), String> {
    use super::bug_report as report;
    let now = ai::now_ms();
    let (id, created_at) = (session::uuid_v7(now), session::iso_timestamp(now));
    let mut session_info = json!({"id": session.log.session_id(), "included": include_session,
        "summaryIncluded": summary.is_some(), "messageCount": session.messages.len()});
    if include_session {
        session_info["cwd"] = session.log.header["cwd"].clone();
    }
    // shortcut: `getGlobalSettings()` read back from the file, which the Rust TUI writes on every change.
    let settings_path = prepared.config.agent_dir.join("settings.json");
    let global_settings = std::fs::read_to_string(&settings_path)
        .ok()
        .and_then(|t| serde_json::from_str(super::super::config::json::strip_bom(&t)).ok())
        .unwrap_or(json!({}));
    let metadata = report::Metadata {
        id: id.clone(),
        created_at: created_at.clone(),
        hint: hint.map(String::from),
        session: session_info,
        model: session.model,
        provider: (prepared.config.registry).describe_provider(&session.model.provider, &ctx.env),
        thinking_level: &session.thinking_level,
        global_settings,
    }
    .to_json(&ctx.env, version);
    let crashes = report::read_crash_log(&prepared.config.agent_dir);
    let crashed = !crashes.is_empty();
    let diagnostics = report::diagnostics(session.log.entries(), session.log.session_id(), crashes);
    let session_jsonl = include_session.then(|| {
        let (system_prompt, tools) = system_prompt_and_tools(session);
        session.log.serialize_branch(&|parent_id, timestamp| {
            vec![
                json!({"type": "custom", "customType": "pi.share", "id": session::short_random_id(),
                "parentId": parent_id, "timestamp": timestamp,
                "data": {"systemPrompt": system_prompt, "tools": tools}}),
            ]
        })
    });
    let summary_included = summary.is_some();
    let files = report::files(&metadata, &diagnostics, session_jsonl, summary);
    let path = ctx.cwd.join(report::archive_file_name(&id));
    std::fs::write(&path, report::zip(&files, now)).map_err(|e| {
        let error = super::super::tools::path_utils::fs_error(&e, "open", path.to_str());
        format!("Failed to write bug report: {error}")
    })?;
    let path = path.to_string_lossy().into_owned();
    let data = json!({"id": id, "createdAt": created_at, "hint": metadata["hint"],
        "sessionIncluded": include_session, "summaryIncluded": summary_included, "delivery": "zip", "path": path});
    // shortcut: a failed session write shows as a failed report, where the original throws out of the command.
    session
        .log
        .append_custom(report::CUSTOM_ENTRY_TYPE, data)
        .map_err(|e| format!("Failed to write bug report: {e}"))?;
    if crashed {
        report::clear_crash_log(&prepared.config.agent_dir);
    }
    Ok((path, id))
}

/// `exportSessionToJsonl(sessionManager, path)`: Node's message for a directory or file that cannot be written.
fn export_jsonl(session: &session::Session, path: &str) -> Result<(), String> {
    use super::super::tools::path_utils::fs_error;
    let dir = Path::new(path).parent().unwrap_or(Path::new("/"));
    if !dir.exists() {
        std::fs::create_dir_all(dir).map_err(|e| fs_error(&e, "mkdir", dir.to_str()))?;
    }
    std::fs::write(path, session.log.serialize_branch(&|_, _| Vec::new()))
        .map_err(|e| fs_error(&e, "open", Some(path)))
}

/// `auth.json`'s entries: absent when there is no file.
fn read_auth_file(prepared: &Prepared) -> Result<serde_json::Map<String, Value>, String> {
    let path = prepared.config.agent_dir.join("auth.json");
    let text = match std::fs::read_to_string(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Default::default()),
        r => r.map_err(|e| e.to_string())?,
    };
    match serde_json::from_str(super::super::config::json::strip_bom(&text)) {
        Ok(Value::Object(data)) => Ok(data),
        // shortcut: serde's message for a file another process broke mid-session (startup declines it).
        Ok(_) => Err("auth.json is not an object".into()),
        Err(e) => Err(e.to_string()),
    }
}

/// `getLogoutProviderOptions()`: each stored credential's id, name and type, partner providers first, then by name.
fn stored_credentials(prepared: &Prepared) -> Result<Vec<Value>, String> {
    let registry = &prepared.config.registry;
    let rank = |id: &str| {
        ["radius", "openrouter"]
            .iter()
            .position(|p| *p == id)
            .unwrap_or(2)
    };
    let mut providers: Vec<(&str, &str, &str)> = Vec::new();
    let data = read_auth_file(prepared)?;
    for (id, credential) in &data {
        let kind = credential["type"].as_str().unwrap_or("");
        providers.push((id, registry.provider_name(id), kind));
    }
    // shortcut: a name with non-ASCII characters compares by code point, not by ICU collation.
    providers.sort_by(|a, b| {
        let by_name = super::super::config::collate::locale_compare(a.1, b.1);
        rank(a.0)
            .cmp(&rank(b.0))
            .then(by_name.unwrap_or(a.1.cmp(b.1)))
    });
    Ok(providers
        .into_iter()
        .map(|(id, name, kind)| json!({"id": id, "name": name, "type": kind}))
        .collect())
}

/// `AuthStorage.delete(id)`: the file written back without the entry, as `JSON.stringify(data, null, 2)`.
fn delete_credential(prepared: &Prepared, id: &str) -> Result<(), String> {
    let failed = || format!("Credential store delete failed for {id}");
    let mut data = read_auth_file(prepared).map_err(|_| failed())?;
    data.remove(id);
    let text = serde_json::to_string_pretty(&data).map_err(|_| failed())?;
    std::fs::write(prepared.config.agent_dir.join("auth.json"), text).map_err(|_| failed())
}

/// `updateAvailableProviderCount()`: the providers with available models.
pub fn available_provider_count(prepared: &Prepared) -> usize {
    let mut providers: Vec<&str> = (prepared.config.registry.available().iter())
        .map(|m| m.provider.as_str())
        .collect();
    providers.sort_unstable();
    providers.dedup();
    providers.len()
}

/// What the UI shows of the session before any prompt, from [`check`].
pub struct Checked {
    /// The request auth, so a `!command` key runs once for the first request, as there.
    pub auth: RequestAuth,
    /// The session header and file the worker writes (a new session's random id is drawn once, here).
    pub header: Value,
    pub file: Option<std::path::PathBuf>,
    /// The resumed session's transcript (`renderInitialMessages`), empty for a new one.
    pub transcript: Vec<Value>,
    pub session_name: Option<String>,
    pub stats: FooterStats,
    pub bash: UserBashContext,
}

/// What `interactive::prepare` checks before the terminal is touched: the session builds and its first request has
/// auth, as on the worker. Its initial entries stay in memory: the worker writes them.
pub fn check(prepared: &Prepared, ctx: &Context) -> Result<Checked, Unsupported> {
    let mut session = session::build_session(prepared, ctx)?;
    let file = session.log.file.take();
    let session = start(prepared, ctx, None, session, true)?;
    Ok(Checked {
        auth: session.auth.clone(),
        header: session.log.header.clone(),
        file,
        transcript: session
            .resumed
            .as_ref()
            .map(|c| c.shown.clone())
            .unwrap_or_default(),
        session_name: session.log.session_name(),
        stats: session.footer_stats(),
        bash: session.user_bash_context(),
    })
}

/// `createAgentSession`'s initial entries and the request auth, on a built session.
fn start<'a>(
    prepared: &'a Prepared,
    ctx: &'a Context,
    auth: Option<RequestAuth>,
    mut session: session::Session<'a>,
    initial: bool,
) -> Result<session::Session<'a>, Unsupported> {
    if session.needs_download() {
        return Err(Unsupported("interactive: tool download".into()));
    }
    let registry = &prepared.config.registry;
    let provider = prepared.model.provider.as_str();
    // `prompt()`'s auth check, which the original shows as an error: only a resolved key is in scope.
    let configured = registry.has_configured_auth(provider)
        || registry.check_auth(provider, &ctx.env).unwrap_or(false);
    match auth
        .map(|a| Ok(Some(a)))
        .unwrap_or_else(|| registry.request_auth(provider, &ctx.env))
    {
        Ok(Some(auth)) if configured => session.auth = auth,
        _ => return Err(Unsupported("interactive: request auth".into())),
    }
    let thinking = session.thinking_level.clone();
    let model = &prepared.model;
    // createSessionManager's `--name` (the first session only), then createAgentSession's entries: a new session
    // records its model and thinking level, an existing one only a missing thinking level.
    let resumed = session.resumed.as_ref().map(|c| c.has_thinking_entry);
    let log = &mut session.log;
    let name = prepared.parsed.name.as_deref().filter(|_| initial);
    name.map_or(Ok(()), |name| log.append_session_info(name))
        .and_then(|()| match resumed {
            Some(true) => Ok(()),
            Some(false) => log.append_thinking_level_change(&thinking),
            None => log
                .append_model_change(&model.provider, &model.id)
                .and_then(|()| log.append_thinking_level_change(&thinking)),
        })
        .map_err(|e| Unsupported(format!("interactive: session ({e})")))?;
    Ok(session)
}

/// Starts the worker, whose requests run one after another, and the thread of `!` commands.
pub fn spawn(
    prepared: Prepared,
    ctx: Context,
    auth: RequestAuth,
    (header, file): (Value, Option<std::path::PathBuf>),
    bash: UserBashContext,
) -> Handle {
    let (tx, rx) = channel::<Request>();
    let (bash_tx, bash_rx) = channel::<(String, bool)>();
    let io = runtime::io_sender();
    let handle = Handle {
        requests: tx,
        abort: Arc::new(Abort::default()),
        bash_abort: Arc::new(Abort::default()),
        queue: Arc::default(),
        bash: bash_tx,
    };
    let (worker_io, abort, queue) = (io.clone(), handle.abort.clone(), handle.queue.clone());
    std::thread::spawn(move || {
        work(
            &prepared,
            &ctx,
            auth,
            (header, file),
            &rx,
            worker_io,
            (abort, queue),
        )
    });
    let (requests, bash_abort, queue) = (
        handle.requests.clone(),
        handle.bash_abort.clone(),
        handle.queue.clone(),
    );
    std::thread::spawn(move || run_bash(&bash, &bash_rx, &io, &bash_abort, &queue, &requests));
    handle
}

/// `handleBashCommand`'s `session.executeBash`: one command at a time, its result recorded at once while the agent
/// is idle, else held until the run ends (`recordBashResult`).
fn run_bash(
    bash: &UserBashContext,
    commands: &Receiver<(String, bool)>,
    io: &Sender<Io>,
    abort: &Abort,
    queue: &Mutex<Queue>,
    requests: &Sender<Request>,
) {
    let send = |message: Value| {
        let _ = io.send(Io::Message(message));
    };
    for (command, exclude) in commands {
        let ctx = bash.context();
        let mut on_chunk = |delta: &str| send(json!({"type": "bash_chunk", "delta": delta}));
        let aborted = || abort.is_aborted();
        match super::super::bash_executor::execute_bash(&command, &ctx, &aborted, &mut on_chunk) {
            Ok(r) => {
                // recordBashResult: undefined fields are left out, as JSON.stringify does.
                let mut message = serde_json::Map::new();
                message.insert("role".into(), json!("bashExecution"));
                message.insert("command".into(), json!(command));
                message.insert("output".into(), json!(r.output));
                if let Some(code) = r.exit_code {
                    message.insert("exitCode".into(), json!(code));
                }
                message.insert("cancelled".into(), json!(r.cancelled));
                message.insert("truncated".into(), json!(r.truncated));
                if let Some(path) = &r.full_output_path {
                    message.insert("fullOutputPath".into(), json!(path));
                }
                if let Some(error) = &r.full_output_error {
                    message.insert("fullOutputError".into(), json!(error));
                }
                message.insert("timestamp".into(), json!(super::super::ai::now_ms()));
                message.insert("excludeFromContext".into(), json!(exclude));
                let message = Value::Object(message);
                {
                    let mut queue = queue.lock().unwrap_or_else(|e| e.into_inner());
                    if queue.streaming {
                        queue.pending_bash.push(message.clone());
                    } else {
                        let _ = requests.send(Request::RecordBash(message.clone()));
                    }
                }
                send(json!({"type": "bash_done", "message": message}));
            }
            Err(error) => send(json!({"type": "bash_failed", "error": error})),
        }
    }
}

fn work(
    prepared: &Prepared,
    ctx: &Context,
    mut auth: RequestAuth,
    (header, file): (Value, Option<std::path::PathBuf>),
    prompts: &Receiver<Request>,
    io: Sender<Io>,
    (abort, queue): (Arc<Abort>, Arc<Mutex<Queue>>),
) {
    let send = |message: Value| {
        let _ = io.send(Io::Message(message));
    };
    // The session `check` built, with its header and file: a new session's id is the one the UI shows.
    let built = session::build_session(prepared, ctx).and_then(|mut s| {
        s.log.header = header;
        s.log.file = file;
        start(prepared, ctx, Some(auth.clone()), s, true)
    });
    let mut session = match built {
        Ok(s) => s,
        Err(Unsupported(why)) => {
            // `check` built the same session before the terminal was touched.
            send(json!({"type": "stopped", "why": why}));
            return;
        }
    };
    session.set_abort(abort.clone());
    session.queue = Some(queue.clone());
    session.observer = Some(Box::new(Forward {
        io: io.clone(),
        batch: Vec::new(),
    }));
    let mut stopped: Option<String> = None;
    for request in prompts {
        let text = match request {
            Request::Prompt(text) => text,
            Request::Name(name) => {
                if let Err(e) = session.log.append_session_info(&name) {
                    let why = format!("session file ({e})");
                    send(json!({"type": "stopped", "why": why}));
                    stopped = Some(why);
                }
                continue;
            }
            Request::ThinkingLevel(level) => {
                if session.thinking_level != level {
                    session.thinking_level = level.clone();
                    if let Err(e) = session.log.append_thinking_level_change(&level) {
                        let why = format!("session file ({e})");
                        send(json!({"type": "stopped", "why": why}));
                        stopped = Some(why);
                    }
                }
                continue;
            }
            Request::RecordBash(message) => {
                record_bash(&mut session, vec![message], &mut stopped, &send);
                continue;
            }
            Request::Stats => {
                send(session_stats(&session));
                continue;
            }
            Request::Debug { path, head } => {
                let messages = session.messages.iter().map(|m| ai::stringify(m) + "\n");
                let data: String = std::iter::once(head).chain(messages).collect();
                if let Some(dir) = Path::new(&path).parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                if std::fs::write(&path, data).is_ok() {
                    send(json!({"type": "debug_written", "path": path}));
                }
                continue;
            }
            Request::Reload => {
                send(json!({"type": "reloaded", "transcript": session.log.context().shown}));
                continue;
            }
            Request::Resume(path) => {
                let path = PathBuf::from(path);
                let dir = (prepared.session.session_dir())
                    .or_else(|| path.parent().map(Path::to_path_buf))
                    .unwrap_or_default();
                send(match open_in_cwd(prepared, ctx, &auth, &path, dir) {
                    Ok(mut next) => {
                        adopt(&mut next, &mut session, &abort, &queue);
                        session = next;
                        stopped = None;
                        let mut reply = switched(&session);
                        reply["resume"] = json!(true);
                        reply
                    }
                    Err(Unsupported(why)) => json!({"type": "resume_declined", "why": why}),
                });
                continue;
            }
            Request::Compact(custom) => {
                send(json!({"type": "compaction_start"}));
                send(match session.compact(custom.as_deref()) {
                    Ok(done) => {
                        // The context entries after the compaction entry, as the UI draws them above the summary.
                        let shown = session.log.context().shown;
                        let at = shown
                            .iter()
                            .position(|m| m["role"] == "compactionSummary")
                            .map_or(0, |i| i + 1);
                        json!({"type": "compaction_end", "summary": done.summary, "tokensBefore": done.tokens_before,
                            "transcript": shown[at..], "stats": stats_json(&session.footer_stats())})
                    }
                    Err(session::CompactError::Cancelled) => {
                        json!({"type": "compaction_end", "aborted": true})
                    }
                    Err(session::CompactError::Failed(e)) => {
                        json!({"type": "compaction_end", "error": format!("Compaction failed: {e}")})
                    }
                    Err(session::CompactError::Unsupported(Unsupported(why))) => {
                        json!({"type": "compaction_declined", "why": why})
                    }
                });
                continue;
            }
            Request::Tree => {
                let leaf = session.log.leaf_id().map(String::from);
                send(json!({"type": "tree", "entries": session.log.entries(), "leaf": leaf}));
                continue;
            }
            Request::Navigate(target) => {
                let entry = (session.log.entries().iter())
                    .find(|e| e["id"] == target.as_str())
                    .cloned();
                let Some(entry) = entry else {
                    send(
                        json!({"type": "navigate_failed", "error": format!("Entry {target} not found")}),
                    );
                    continue;
                };
                // A user message is edited again: the leaf goes to its parent and its text to the editor.
                let user = entry["type"] == "message" && entry["message"]["role"] == "user";
                let (leaf, editor_text) = if user {
                    let text = session::user_message_text(&entry["message"]);
                    (entry["parentId"].as_str().map(String::from), Some(text))
                } else {
                    (Some(target), None)
                };
                session.navigate(leaf);
                send(
                    json!({"type": "navigated", "transcript": session.log.context().shown,
                    "editorText": editor_text}),
                );
                continue;
            }
            Request::Label { id, label } => {
                let _ = session.log.append_label(&id, label.as_deref());
                continue;
            }
            Request::ForkMessages => {
                let messages: Vec<Value> = (session.log.entries().iter())
                    .filter(|e| e["type"] == "message" && e["message"]["role"] == "user")
                    .map(|e| (e["id"].clone(), session::user_message_text(&e["message"])))
                    .filter(|(_, text)| !text.is_empty())
                    .map(|(id, text)| json!({"id": id, "text": text}))
                    .collect();
                send(json!({"type": "fork_messages", "messages": messages}));
                continue;
            }
            Request::Fork(entry_id) => {
                send(
                    match fork(prepared, ctx, &auth, &session, entry_id.as_deref()) {
                        Ok((mut next, selected_text)) => {
                            adopt(&mut next, &mut session, &abort, &queue);
                            session = next;
                            stopped = None;
                            let mut reply = switched(&session);
                            reply["clone"] = json!(entry_id.is_none());
                            reply["selectedText"] = json!(selected_text);
                            reply
                        }
                        Err(reply) => reply,
                    },
                );
                continue;
            }
            Request::Import { path, shown } => {
                send(match import(prepared, ctx, &auth, Path::new(&path)) {
                    Ok(mut next) => {
                        adopt(&mut next, &mut session, &abort, &queue);
                        session = next;
                        stopped = None;
                        let mut reply = switched(&session);
                        reply["import"] = json!(shown);
                        reply
                    }
                    Err(mut reply) => {
                        reply["shown"] = json!(shown);
                        reply
                    }
                });
                continue;
            }
            Request::SetModel {
                provider,
                id,
                thinking,
            } => {
                let registry = &prepared.config.registry;
                let model = registry
                    .models
                    .iter()
                    .find(|m| m.provider == provider && m.id == id);
                let declined = |why: String| json!({"type": "model_declined", "why": why});
                send(match model {
                    // The API and its cache warming status are decided once, for the startup model.
                    Some(m) if m.api != prepared.model.api => {
                        declined("a model with another API".into())
                    }
                    Some(m) => {
                        match super::unsupported_model(m, registry, &ctx.env).and_then(|()| {
                            match registry.check_auth(&provider, &ctx.env) {
                                Ok(true) => session.set_model(m, registry, ctx).map(|()| true),
                                _ => Ok(false),
                            }
                        }) {
                            Ok(true) => {
                                if session.thinking_level != thinking {
                                    session.thinking_level = thinking.clone();
                                    if let Err(e) =
                                        session.log.append_thinking_level_change(&thinking)
                                    {
                                        let why = format!("session file ({e})");
                                        send(json!({"type": "stopped", "why": why}));
                                        stopped = Some(why);
                                    }
                                }
                                json!({"type": "model_set"})
                            }
                            Ok(false) => {
                                json!({"type": "model_failed", "error": format!("No API key for {provider}/{id}")})
                            }
                            Err(Unsupported(why)) => declined(why),
                        }
                    }
                    None => declined("a model the worker does not list".into()),
                });
                continue;
            }
            Request::Credentials => {
                send(match stored_credentials(prepared) {
                    Ok(providers) => json!({"type": "credentials", "providers": providers}),
                    Err(error) => json!({"type": "credentials_failed", "error": error}),
                });
                continue;
            }
            Request::Logout { id, name, kind } => {
                let registry = &prepared.config.registry;
                let provider = prepared.model.provider.as_str();
                let delete = || delete_credential(prepared, &id);
                send(
                    match registry.remove_stored(&id, provider, &ctx.env, delete) {
                        Ok(true) => {
                            // The session's provider may have used the removed key: its requests take the new auth.
                            if let Ok(Some(next)) = registry.request_auth(provider, &ctx.env) {
                                session.auth = next.clone();
                                auth = next;
                            }
                            json!({"type": "logged_out", "name": name, "kind": kind,
                        "providerCount": available_provider_count(prepared)})
                        }
                        Ok(false) => json!({"type": "logout_declined"}),
                        Err(error) => json!({"type": "logout_failed", "error": error}),
                    },
                );
                continue;
            }
            Request::ExportHtml { path, colors } => {
                send(match export_html(&session, ctx, path, &colors) {
                    Ok(path) => json!({"type": "exported", "path": path}),
                    Err(error) => json!({"type": "export_failed", "error": error}),
                });
                continue;
            }
            Request::BugReport {
                hint,
                include_session,
                include_summary,
                version,
            } => {
                let summary = if include_summary {
                    match session.summarize_for_bug_report(hint.as_deref()) {
                        Ok(summary) => Some(summary),
                        Err(session::CompactError::Cancelled) => {
                            send(json!({"type": "bug_cancelled"}));
                            continue;
                        }
                        Err(session::CompactError::Failed(e)) => {
                            let error = format!("Failed to write bug report summary: {e}");
                            send(json!({"type": "bug_failed", "error": error}));
                            continue;
                        }
                        Err(session::CompactError::Unsupported(_)) => {
                            send(json!({"type": "bug_declined"}));
                            continue;
                        }
                    }
                } else {
                    None
                };
                let report = (hint.as_deref(), include_session, version.as_str());
                send(
                    match bug_report(&mut session, prepared, ctx, report, summary) {
                        Ok((path, id)) => json!({"type": "bug_exported", "path": path, "id": id}),
                        Err(error) => json!({"type": "bug_failed", "error": error}),
                    },
                );
                continue;
            }
            Request::ExportJsonl(path) => {
                send(match export_jsonl(&session, &path) {
                    Ok(()) => json!({"type": "exported", "path": path}),
                    Err(error) => json!({"type": "export_failed", "error": error}),
                });
                continue;
            }
            Request::New => {
                // `SessionManager.create(cwd, sessionDir)` for a persisted session, else in memory; the new
                // runtime takes the CLI's model and thinking level again, without `--name`.
                let target = prepared
                    .session
                    .session_dir()
                    .map_or(SessionTarget::InMemory, SessionTarget::NewIn);
                let next = session::build_session_for(prepared, ctx, &target)
                    .and_then(|s| start(prepared, ctx, Some(auth.clone()), s, false));
                match next {
                    Ok(mut next) => {
                        adopt(&mut next, &mut session, &abort, &queue);
                        session = next;
                        stopped = None;
                        send(
                            json!({"type": "new_session", "id": session.log.session_id(),
                            "file": session.log.file.as_ref().map(|f| f.to_string_lossy())}),
                        );
                    }
                    Err(Unsupported(why)) => {
                        send(json!({"type": "stopped", "why": why}));
                        stopped = Some(why);
                    }
                }
                continue;
            }
        };
        if let Some(why) = &stopped {
            send(json!({"type": "declined", "text": text, "why": why}));
            continue;
        }
        let requested = session.requested;
        if let Err(Unsupported(why)) = session.check_prompt(&text, !requested) {
            send(json!({"type": "declined", "text": text, "why": why}));
            continue;
        }
        // The UI keeps what it shows; the session's own copy of the events is not needed here.
        session.events.clear();
        queue.lock().unwrap_or_else(|e| e.into_inner()).streaming = true;
        let result = session.prompt(&text);
        session.flush_events();
        // _flushPendingBashMessages(), once the run is over.
        let held = {
            let mut queue = queue.lock().unwrap_or_else(|e| e.into_inner());
            queue.streaming = false;
            std::mem::take(&mut queue.pending_bash)
        };
        if !held.is_empty() {
            record_bash(&mut session, held, &mut stopped, &send);
        }
        if let Err(Unsupported(why)) = result {
            if session.events.is_empty() {
                send(json!({"type": "declined", "text": text, "why": why}));
                continue;
            }
            send(json!({"type": "stopped", "why": why}));
            stopped = Some(why);
        }
        send(json!({"type": "done"}));
    }
}

/// `recordBashResult` (or `_flushPendingBashMessages`): the messages in the session, then the footer's stats.
fn record_bash(
    session: &mut session::Session,
    messages: Vec<Value>,
    stopped: &mut Option<String>,
    send: &dyn Fn(Value),
) {
    for message in messages {
        if let Err(e) = session.record_bash_result(message) {
            let why = format!("session file ({e})");
            send(json!({"type": "stopped", "why": why}));
            *stopped = Some(why);
        }
    }
    send(json!({"type": "stats", "stats": stats_json(&session.footer_stats())}));
}
