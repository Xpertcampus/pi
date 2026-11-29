//! Port of `core/tools/bash.ts` with `output-accumulator.ts`, `utils/shell.ts`
//! (`getShellConfig`, `getShellEnv`, `killProcessTree`), `utils/child-process.ts`
//! (`waitForChildProcess`) and `utils/output-files.ts`.

use super::truncate::{
    DEFAULT_MAX_BYTES, DEFAULT_MAX_LINES, TruncatedBy, TruncationResult, format_size, truncate_tail,
};
use super::{ToolContext, ToolOutcome, Unsupported};
use crate::js::{math_round, number_to_string as num};
use serde_json::{Map, Value, json};
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const MAX_TIMEOUT_MS: f64 = 2_147_483_647.0;
const STRUCTURED_OUTPUT_MAX_BYTES: u64 = 1024 * 1024;
const BASH_UPDATE_THROTTLE_MS: u64 = 100;
const EXIT_STDIO_GRACE_MS: u64 = 100;

/// The command was started and ran to an end or a timeout.
struct ExecResult {
    exit_code: i64,
    /// `Some` when the deadline passed: the shell's own exit before it, if any.
    timeout: Option<Option<(i64, f64)>>,
}

pub fn execute(
    params: &Value,
    ctx: &mut ToolContext,
) -> Result<Result<ToolOutcome, String>, Unsupported> {
    let command = params["command"].as_str().unwrap_or_default();
    let timeout = params.get("timeout").and_then(Value::as_f64);
    let resolved_command = match &ctx.shell_command_prefix {
        Some(prefix) if !prefix.is_empty() => format!("{prefix}\n{command}"),
        _ => command.to_string(),
    };
    let env = spawn_env(ctx);
    let cwd = ctx.cwd.to_string_lossy().into_owned();
    let mut output = OutputAccumulator::new();
    let mut updates = Updates {
        last_at: 0,
        dirty: false,
    };
    if let Some(on_update) = ctx.on_update.as_mut() {
        on_update(json!({"content": []}));
    }
    let started = Instant::now();
    let result = exec(
        &resolved_command,
        &cwd,
        timeout,
        &env,
        ctx,
        &mut output,
        &mut updates,
    );
    let finish = |output: &mut OutputAccumulator, updates: &mut Updates, ctx: &mut ToolContext| {
        output.finish();
        updates.emit(output, ctx);
        output.close_temp_file();
        output.snapshot(true)
    };
    let result = match result {
        Ok(r) => r,
        Err(message) => {
            finish(&mut output, &mut updates, ctx);
            return Ok(Err(message));
        }
    };
    let snapshot = finish(&mut output, &mut updates, ctx);
    if let Some(shell_exit) = result.timeout {
        let (text, _) = format_output(&snapshot, &output, "");
        let mut status = format!(
            "Command timed out after {} seconds",
            num(timeout.unwrap_or(0.0))
        );
        if let Some((code, after)) = shell_exit {
            status.push_str(&format!(
                ". The shell exited with code {code} after {} seconds, but background processes it started kept writing output until the timeout.",
                num(after)
            ));
        }
        return Ok(Err(append_status(&text, &status)));
    }
    let (text, details) = format_output(&snapshot, &output, "(no output)");
    let wall_time = math_round(started.elapsed().as_secs_f64() * 1000.0 / 100.0) / 10.0;
    let (full, full_truncated) = output.read_full_output(STRUCTURED_OUTPUT_MAX_BYTES);
    let mut structured = Map::new();
    structured.insert("output".into(), Value::String(full));
    structured.insert("truncated".into(), Value::Bool(full_truncated));
    if full_truncated {
        match &snapshot.file {
            Some(OutputFile::Saved(path)) => {
                structured.insert("full_output_path".into(), Value::String(path.clone()));
            }
            Some(OutputFile::Failed(error)) => {
                structured.insert("full_output_error".into(), Value::String(error.clone()));
            }
            None => {}
        }
    }
    structured.insert("exit_code".into(), json!(result.exit_code));
    structured.insert("wall_time_seconds".into(), crate::js::number(wall_time));
    let structured = Some(Value::Object(structured));
    if result.exit_code != 0 {
        let text = append_status(
            &text,
            &format!("Command exited with code {}", result.exit_code),
        );
        return Ok(Ok(ToolOutcome::ok(
            super::text_content(text),
            details,
            structured,
            true,
        )));
    }
    Ok(Ok(ToolOutcome::ok(
        super::text_content(text),
        details,
        structured,
        false,
    )))
}

fn append_status(text: &str, status: &str) -> String {
    if text.is_empty() {
        status.to_string()
    } else {
        format!("{text}\n\n{status}")
    }
}

fn format_output(
    snapshot: &Snapshot,
    output: &OutputAccumulator,
    empty: &str,
) -> (String, Option<Value>) {
    let t = &snapshot.truncation;
    let mut text = if snapshot.truncation.content.is_empty() {
        empty.to_string()
    } else {
        t.content.clone()
    };
    if !t.truncated {
        return (text, None);
    }
    let mut details = Map::new();
    details.insert("truncation".into(), t.to_json());
    output_file_details(&snapshot.file, &mut details);
    let full = match &snapshot.file {
        Some(OutputFile::Failed(e)) => format!("Could not save the full output: {e}"),
        Some(OutputFile::Saved(p)) => format!("Full output: {p}"),
        None => "Full output: undefined".into(),
    };
    let start = t.total_lines as i64 - t.output_lines as i64 + 1;
    let end = t.total_lines;
    if t.last_line_partial {
        text.push_str(&format!(
            "\n\n[Showing last {} of line {start} (line is {}). {full}]",
            format_size(t.output_bytes),
            format_size(output.current_line_bytes)
        ));
    } else if t.truncated_by == Some(TruncatedBy::Lines) {
        text.push_str(&format!(
            "\n\n[Showing lines {start}-{end} of {}. {full}]",
            t.total_lines
        ));
    } else {
        text.push_str(&format!(
            "\n\n[Showing lines {start}-{end} of {} ({} limit). {full}]",
            t.total_lines,
            format_size(DEFAULT_MAX_BYTES)
        ));
    }
    (text, Some(Value::Object(details)))
}

fn output_file_details(file: &Option<OutputFile>, details: &mut Map<String, Value>) {
    match file {
        Some(OutputFile::Saved(p)) => {
            details.insert("fullOutputPath".into(), Value::String(p.clone()));
        }
        Some(OutputFile::Failed(e)) => {
            details.insert("fullOutputError".into(), Value::String(e.clone()));
        }
        None => {}
    }
}

/// The throttled `onUpdate` calls of the bash tool.
struct Updates {
    /// Milliseconds since the epoch of the last update, 0 before the first.
    last_at: u64,
    dirty: bool,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

impl Updates {
    fn emit(&mut self, output: &mut OutputAccumulator, ctx: &mut ToolContext) {
        let Some(on_update) = ctx.on_update.as_mut() else {
            return;
        };
        if !self.dirty {
            return;
        }
        self.dirty = false;
        self.last_at = now_ms();
        let snapshot = output.snapshot(true);
        let mut details = Map::new();
        if snapshot.truncation.truncated {
            details.insert("truncation".into(), snapshot.truncation.to_json());
        }
        output_file_details(&snapshot.file, &mut details);
        on_update(json!({
            "content": [{"type": "text", "text": snapshot.truncation.content}],
            "details": details,
        }));
    }

    /// When the pending update is due, if one is pending.
    fn due_in(&self) -> Option<Duration> {
        self.dirty.then(|| {
            let since = now_ms().saturating_sub(self.last_at);
            Duration::from_millis(BASH_UPDATE_THROTTLE_MS.saturating_sub(since))
        })
    }
}

/// `getShellEnv` plus `resolveSpawnContext`'s PI_* variables.
fn spawn_env(ctx: &ToolContext) -> Vec<(String, String)> {
    let mut env = ctx.env.clone();
    let bin_dir = ctx.bin_dir().to_string_lossy().into_owned();
    let path_key = env
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("path"))
        .map_or("PATH".to_string(), |(k, _)| k.clone());
    let current = ctx.env_var(&path_key).unwrap_or("").to_string();
    let has_bin = current
        .split(':')
        .filter(|s| !s.is_empty())
        .any(|e| e == bin_dir);
    let updated = if has_bin {
        current
    } else if current.is_empty() {
        bin_dir
    } else {
        format!("{bin_dir}:{current}")
    };
    set_env(&mut env, &path_key, updated);
    for key in [
        "PI_SESSION_ID",
        "PI_SESSION_FILE",
        "PI_PROVIDER",
        "PI_MODEL",
        "PI_REASONING_LEVEL",
    ] {
        env.retain(|(k, _)| k != key);
    }
    if let Some(session) = &ctx.session_env {
        set_env(&mut env, "PI_SESSION_ID", session.session_id.clone());
        if let Some(file) = &session.session_file {
            set_env(&mut env, "PI_SESSION_FILE", file.clone());
        }
        if let Some((provider, model)) = &session.model {
            set_env(&mut env, "PI_PROVIDER", provider.clone());
            set_env(&mut env, "PI_MODEL", model.clone());
        }
        if let Some(level) = session.thinking_level.as_ref().filter(|l| !l.is_empty()) {
            set_env(&mut env, "PI_REASONING_LEVEL", level.clone());
        }
    }
    env
}

fn set_env(env: &mut Vec<(String, String)>, key: &str, value: String) {
    match env.iter_mut().find(|(k, _)| k == key) {
        Some(entry) => entry.1 = value,
        None => env.push((key.to_string(), value)),
    }
}

/// `getShellConfig` on Unix: the shell and its arguments before the command.
fn shell_config(custom: Option<&str>, env_path: &str) -> Result<String, String> {
    if let Some(custom) = custom.filter(|c| !c.is_empty()) {
        if Path::new(custom).exists() || std::fs::symlink_metadata(custom).is_ok() {
            return Ok(custom.to_string());
        }
        return Err(format!("Custom shell path not found: {custom}"));
    }
    if Path::new("/bin/bash").exists() {
        return Ok("/bin/bash".into());
    }
    for dir in env_path.split(':').filter(|d| !d.is_empty()) {
        let candidate = Path::new(dir).join("bash");
        if candidate.is_file() {
            return Ok(candidate.to_string_lossy().into_owned());
        }
    }
    Ok("sh".into())
}

enum Msg {
    Data(Vec<u8>),
    Eof,
    Exit(i64),
}

/// Reads stdout and stderr the way Node's event loop does: one poller, each ready pipe read in
/// the order the OS reports readiness, so output written in order arrives in order. (Two
/// reader threads raced: `echo out; echo err >&2` sometimes came back as `err` first.)
/// Sends one `Eof` per pipe as it closes.
fn read_pipes(mut pipes: Vec<mio::unix::pipe::Receiver>, tx: &mpsc::Sender<Msg>) {
    use mio::{Events, Interest, Poll, Token};
    let eof_all = |n: usize| {
        for _ in 0..n {
            let _ = tx.send(Msg::Eof);
        }
    };
    let Ok(mut poll) = Poll::new() else {
        return eof_all(pipes.len());
    };
    for (i, pipe) in pipes.iter_mut().enumerate() {
        if poll
            .registry()
            .register(pipe, Token(i), Interest::READABLE)
            .is_err()
        {
            return eof_all(pipes.len());
        }
    }
    let mut open = vec![true; pipes.len()];
    let mut events = Events::with_capacity(8);
    let mut buf = vec![0u8; 65536];
    while open.iter().any(|&o| o) {
        if poll.poll(&mut events, None).is_err() {
            return eof_all(open.iter().filter(|&&o| o).count());
        }
        for event in &events {
            let i = event.token().0;
            // Like libuv: drain what this pipe has now, then move to the next ready one.
            while open[i] {
                match pipes[i].read(&mut buf) {
                    Ok(0) => open[i] = false,
                    Ok(n) => {
                        if tx.send(Msg::Data(buf[..n].to_vec())).is_err() {
                            return;
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(_) => open[i] = false,
                }
                if !open[i] {
                    let _ = poll.registry().deregister(&mut pipes[i]);
                    let _ = tx.send(Msg::Eof);
                }
            }
        }
    }
}

/// `createLocalShellOperations(...).exec` with `waitForChildProcess`. `Err` is a thrown error.
fn exec(
    command: &str,
    cwd: &str,
    timeout: Option<f64>,
    env: &[(String, String)],
    ctx: &mut ToolContext,
    output: &mut OutputAccumulator,
    updates: &mut Updates,
) -> Result<ExecResult, String> {
    let timeout_ms = match timeout {
        None => None,
        Some(t) if !t.is_finite() || t <= 0.0 => {
            return Err("Invalid timeout: must be a finite number of seconds".into());
        }
        Some(t) if t * 1000.0 > MAX_TIMEOUT_MS => {
            return Err(format!(
                "Invalid timeout: maximum is {} seconds",
                num(MAX_TIMEOUT_MS / 1000.0)
            ));
        }
        Some(t) => Some(t * 1000.0),
    };
    let (pid, rx) = spawn_shell(command, cwd, env, ctx.shell_path.as_deref())?;
    let started = Instant::now();
    let deadline = timeout_ms.map(|ms| started + Duration::from_secs_f64(ms / 1000.0));
    let mut eofs = 0;
    let mut exit: Option<i64> = None;
    let mut shell_exited_after: Option<Duration> = None;
    let mut timed_out = false;
    let mut exited_before_deadline: Option<Duration> = None;
    let mut grace: Option<Instant> = None;
    loop {
        let now = Instant::now();
        let mut wake: Option<Instant> = grace;
        if let (Some(d), false) = (deadline, timed_out) {
            wake = Some(wake.map_or(d, |w| w.min(d)));
        }
        if let Some(due) = updates.due_in().filter(|_| ctx.on_update.is_some()) {
            let at = now + due;
            wake = Some(wake.map_or(at, |w| w.min(at)));
        }
        let msg = match wake {
            Some(at) => rx.recv_timeout(at.saturating_duration_since(now)),
            None => rx.recv().map_err(|_| mpsc::RecvTimeoutError::Disconnected),
        };
        match msg {
            Ok(Msg::Data(data)) => {
                output.append(&data);
                if ctx.on_update.is_some() {
                    updates.dirty = true;
                    if updates.due_in() == Some(Duration::ZERO) {
                        updates.emit(output, ctx);
                    }
                }
                if exit.is_some() {
                    grace = Some(Instant::now() + Duration::from_millis(EXIT_STDIO_GRACE_MS));
                }
            }
            Ok(Msg::Eof) => {
                eofs += 1;
                if exit.is_some() && eofs == 2 {
                    break;
                }
            }
            Ok(Msg::Exit(code)) => {
                exit = Some(code);
                shell_exited_after = Some(started.elapsed());
                if eofs == 2 {
                    break;
                }
                grace = Some(Instant::now() + Duration::from_millis(EXIT_STDIO_GRACE_MS));
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let now = Instant::now();
                if grace.is_some_and(|g| now >= g) {
                    break;
                }
                if let (Some(d), false) = (deadline, timed_out)
                    && now >= d
                {
                    timed_out = true;
                    exited_before_deadline = shell_exited_after;
                    kill_process_tree(pid);
                }
                if updates.due_in() == Some(Duration::ZERO) {
                    updates.emit(output, ctx);
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    let exit_code = exit.unwrap_or(1);
    let timeout = timed_out.then(|| {
        exited_before_deadline.map(|after| {
            (
                exit_code,
                math_round(after.as_secs_f64() * 1000.0 / 100.0) / 10.0,
            )
        })
    });
    untrack_detached_child(pid);
    Ok(ExecResult { exit_code, timeout })
}

/// The spawning half of `createLocalShellOperations(...).exec`: the shell, the cwd check, the child in its own
/// process group, and the messages of its pipes and its exit. `Err` is a thrown error.
fn spawn_shell(
    command: &str,
    cwd: &str,
    env: &[(String, String)],
    shell_path: Option<&str>,
) -> Result<(u32, mpsc::Receiver<Msg>), String> {
    let path = env
        .iter()
        .find(|(k, _)| k == "PATH")
        .map_or("", |(_, v)| v.as_str());
    let shell = shell_config(shell_path, path)?;
    if std::fs::metadata(cwd).is_err() {
        return Err(format!(
            "Working directory does not exist: {cwd}\nCannot execute bash commands."
        ));
    }
    let mut child = {
        use std::os::unix::process::CommandExt;
        Command::new(&shell)
            .arg("-c")
            .arg(command)
            .current_dir(cwd)
            .env_clear()
            .envs(env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            // `detached: true`: its own process group, so a timeout kills the whole tree.
            .process_group(0)
            .spawn()
            .map_err(|e| {
                let (code, _) = super::path_utils::error_code(&e);
                format!("spawn {shell} {code}")
            })?
    };
    let pid = child.id();
    track_detached_child(pid);
    let (tx, rx) = mpsc::channel();
    let pipes: Vec<mio::unix::pipe::Receiver> = [
        child.stdout.take().map(mio::unix::pipe::Receiver::from),
        child.stderr.take().map(mio::unix::pipe::Receiver::from),
    ]
    .into_iter()
    .flatten()
    .collect();
    {
        let tx = tx.clone();
        std::thread::spawn(move || read_pipes(pipes, &tx));
    }
    {
        let tx = tx.clone();
        std::thread::spawn(move || {
            use std::os::unix::process::ExitStatusExt;
            let code = match child.wait() {
                Ok(status) => status
                    .code()
                    .map(i64::from)
                    .or_else(|| status.signal().map(|s| 128 + i64::from(s)))
                    .unwrap_or(1),
                Err(_) => 1,
            };
            let _ = tx.send(Msg::Exit(code));
        });
    }
    drop(tx);
    Ok((pid, rx))
}

/// `createLocalBashOperations({ shellPath }).exec` for a user `!` command (`executeBash`): no timeout, and an abort
/// (polled every 50 ms) kills the process tree, after which the wait ends as usual. The exit code is `None` once
/// aborted (the original throws `aborted`). `Err` is a thrown error.
pub fn run_user_command(
    command: &str,
    ctx: &ToolContext,
    aborted: &dyn Fn() -> bool,
    on_data: &mut dyn FnMut(&[u8]),
) -> Result<Option<i64>, String> {
    let cwd = ctx.cwd.to_string_lossy().into_owned();
    let (pid, rx) = spawn_shell(command, &cwd, &spawn_env(ctx), ctx.shell_path.as_deref())?;
    let (mut eofs, mut exit, mut grace, mut killed) = (0, None, None::<Instant>, false);
    loop {
        let poll = Duration::from_millis(50);
        let wait = grace.map_or(poll, |g| {
            g.saturating_duration_since(Instant::now()).min(poll)
        });
        match rx.recv_timeout(wait) {
            Ok(Msg::Data(data)) => {
                on_data(&data);
                if exit.is_some() {
                    grace = Some(Instant::now() + Duration::from_millis(EXIT_STDIO_GRACE_MS));
                }
            }
            Ok(Msg::Eof) => {
                eofs += 1;
                if exit.is_some() && eofs == 2 {
                    break;
                }
            }
            Ok(Msg::Exit(code)) => {
                exit = Some(code);
                if eofs == 2 {
                    break;
                }
                grace = Some(Instant::now() + Duration::from_millis(EXIT_STDIO_GRACE_MS));
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if grace.is_some_and(|g| Instant::now() >= g) {
                    break;
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        if !killed && aborted() {
            killed = true;
            kill_process_tree(pid);
        }
    }
    untrack_detached_child(pid);
    Ok(if aborted() {
        None
    } else {
        Some(exit.unwrap_or(1))
    })
}

/// `trackDetachedChildPid`: shells run in their own process group, which outlives pi unless it is killed on exit.
static DETACHED_CHILDREN: std::sync::Mutex<Vec<u32>> = std::sync::Mutex::new(Vec::new());

fn track_detached_child(pid: u32) {
    if let Ok(mut pids) = DETACHED_CHILDREN.lock() {
        pids.push(pid);
    }
}

/// `untrackDetachedChildPid` once the wait for the shell ended.
fn untrack_detached_child(pid: u32) {
    if let Ok(mut pids) = DETACHED_CHILDREN.lock() {
        pids.retain(|p| *p != pid);
    }
}

/// `killTrackedDetachedChildren()`: the process trees of shells still running, at exit.
pub fn kill_tracked_detached_children() {
    let pids = DETACHED_CHILDREN
        .lock()
        .map(|mut p| std::mem::take(&mut *p))
        .unwrap_or_default();
    for pid in pids {
        kill_process_tree(pid);
    }
}

/// `killProcessTree` on Unix: stop (macOS) and kill the process group, else the process.
fn kill_process_tree(pid: u32) {
    let kill = |signal: &str, target: String| {
        Command::new("kill")
            .args(["-s", signal, "--", &target])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    };
    if cfg!(target_os = "macos") {
        kill("STOP", format!("-{pid}"));
    }
    if !kill("KILL", format!("-{pid}")) {
        kill("KILL", pid.to_string());
    }
}

// ---------------------------------------------------------------------------------------------
// OutputAccumulator
// ---------------------------------------------------------------------------------------------

#[derive(Clone)]
enum OutputFile {
    Saved(String),
    Failed(String),
}

struct Snapshot {
    truncation: TruncationResult,
    file: Option<OutputFile>,
}

/// A streaming UTF-8 decoder as `TextDecoder` (replacement characters, a leading BOM dropped).
#[derive(Default)]
pub struct Utf8Decoder {
    pending: Vec<u8>,
    started: bool,
}

impl Utf8Decoder {
    pub fn decode(&mut self, data: &[u8], stream: bool) -> String {
        self.pending.extend_from_slice(data);
        let mut out = String::new();
        let mut rest: &[u8] = &self.pending;
        loop {
            match std::str::from_utf8(rest) {
                Ok(s) => {
                    out.push_str(s);
                    rest = &[];
                    break;
                }
                Err(e) => {
                    let valid = e.valid_up_to();
                    out.push_str(std::str::from_utf8(&rest[..valid]).unwrap_or_default());
                    match e.error_len() {
                        Some(n) => {
                            out.push('\u{fffd}');
                            rest = &rest[valid + n..];
                        }
                        None if stream => {
                            rest = &rest[valid..];
                            break;
                        }
                        None => {
                            out.push('\u{fffd}');
                            rest = &[];
                            break;
                        }
                    }
                }
            }
        }
        self.pending = rest.to_vec();
        if !self.started && !out.is_empty() {
            self.started = true;
            if let Some(stripped) = out.strip_prefix('\u{feff}') {
                out = stripped.to_string();
            }
        }
        out
    }
}

fn decode_all(data: &[u8]) -> String {
    Utf8Decoder::default().decode(data, false)
}

struct OutputAccumulator {
    max_lines: u64,
    max_bytes: u64,
    max_rolling_bytes: u64,
    decoder: Utf8Decoder,
    raw: Vec<u8>,
    tail_text: String,
    tail_bytes: u64,
    tail_starts_at_line_boundary: bool,
    total_raw_bytes: u64,
    total_decoded_bytes: u64,
    completed_lines: u64,
    total_lines: u64,
    current_line_bytes: u64,
    has_open_line: bool,
    finished: bool,
    temp_file: Option<(String, Result<std::fs::File, String>)>,
}

impl OutputAccumulator {
    fn new() -> Self {
        OutputAccumulator {
            max_lines: DEFAULT_MAX_LINES,
            max_bytes: DEFAULT_MAX_BYTES,
            max_rolling_bytes: DEFAULT_MAX_BYTES * 2,
            decoder: Utf8Decoder::default(),
            raw: Vec::new(),
            tail_text: String::new(),
            tail_bytes: 0,
            tail_starts_at_line_boundary: true,
            total_raw_bytes: 0,
            total_decoded_bytes: 0,
            completed_lines: 0,
            total_lines: 0,
            current_line_bytes: 0,
            has_open_line: false,
            finished: false,
            temp_file: None,
        }
    }

    fn append(&mut self, data: &[u8]) {
        self.total_raw_bytes += data.len() as u64;
        let text = self.decoder.decode(data, true);
        self.append_decoded_text(&text);
        if self.temp_file.is_some() || self.should_use_temp_file() {
            self.ensure_temp_file();
            self.write_temp(data);
        } else {
            self.raw.extend_from_slice(data);
        }
    }

    fn finish(&mut self) {
        if self.finished {
            return;
        }
        self.finished = true;
        let text = self.decoder.decode(&[], false);
        self.append_decoded_text(&text);
        if self.should_use_temp_file() {
            self.ensure_temp_file();
        }
    }

    fn snapshot(&mut self, persist_if_truncated: bool) -> Snapshot {
        let tail = truncate_tail(&self.retained_text(), self.max_lines, self.max_bytes);
        let truncated =
            self.total_lines > self.max_lines || self.total_decoded_bytes > self.max_bytes;
        let truncated_by = if truncated {
            tail.truncated_by
                .or(Some(if self.total_decoded_bytes > self.max_bytes {
                    TruncatedBy::Bytes
                } else {
                    TruncatedBy::Lines
                }))
        } else {
            None
        };
        let truncation = TruncationResult {
            truncated,
            truncated_by,
            total_lines: self.total_lines,
            total_bytes: self.total_decoded_bytes,
            max_lines: self.max_lines,
            max_bytes: self.max_bytes,
            ..tail
        };
        if persist_if_truncated && truncation.truncated {
            self.ensure_temp_file();
        }
        Snapshot {
            truncation,
            file: self.file_result(),
        }
    }

    fn file_result(&self) -> Option<OutputFile> {
        self.temp_file.as_ref().map(|(path, file)| match file {
            Ok(_) => OutputFile::Saved(path.clone()),
            Err(e) => OutputFile::Failed(e.clone()),
        })
    }

    fn close_temp_file(&mut self) {
        if let Some((_, Ok(file))) = &mut self.temp_file
            && let Err(e) = file.flush().and_then(|_| file.sync_all())
        {
            let message = e.to_string();
            if let Some((path, slot)) = &mut self.temp_file {
                let _ = std::fs::remove_file(&*path);
                *slot = Err(message);
            }
        }
    }

    /// `readFullOutput`: the whole output, or its head and tail around an omission marker.
    fn read_full_output(&self, max_bytes: u64) -> (String, bool) {
        match &self.temp_file {
            None => (decode_all(&self.raw), false),
            Some((_, Err(_))) => self.read_retained_output(max_bytes),
            Some((path, Ok(_))) => {
                let Ok(bytes) = std::fs::read(path) else {
                    return self.read_retained_output(max_bytes);
                };
                let size = bytes.len() as u64;
                if size <= max_bytes {
                    return (decode_all(&bytes), false);
                }
                let head_bytes = (max_bytes / 2) as usize;
                let tail_bytes = max_bytes as usize - head_bytes;
                let head_text = Utf8Decoder::default().decode(&bytes[..head_bytes], true);
                let tail = &bytes[bytes.len() - tail_bytes..];
                let start = tail.iter().take_while(|b| (*b & 0xc0) == 0x80).count();
                let tail_text = decode_all(&tail[start..]);
                let omitted = size - head_bytes as u64 - tail_bytes as u64;
                (
                    format!("{head_text}\n\n[... {omitted} bytes omitted ...]\n\n{tail_text}"),
                    true,
                )
            }
        }
    }

    fn append_decoded_text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let bytes = text.len() as u64;
        self.total_decoded_bytes += bytes;
        self.tail_text.push_str(text);
        self.tail_bytes += bytes;
        if self.tail_bytes > self.max_rolling_bytes * 2 {
            self.trim_tail();
        }
        let newlines = text.bytes().filter(|b| *b == b'\n').count() as u64;
        if newlines == 0 {
            self.current_line_bytes += bytes;
            self.has_open_line = true;
        } else {
            self.completed_lines += newlines;
            let tail = &text[text.rfind('\n').map_or(0, |i| i + 1)..];
            self.current_line_bytes = tail.len() as u64;
            self.has_open_line = !tail.is_empty();
        }
        self.total_lines = self.completed_lines + u64::from(self.has_open_line);
    }

    fn trim_tail(&mut self) {
        let len = self.tail_text.len();
        if len as u64 <= self.max_rolling_bytes {
            self.tail_bytes = len as u64;
            return;
        }
        let mut start = len - self.max_rolling_bytes as usize;
        while !self.tail_text.is_char_boundary(start) {
            start += 1;
        }
        if start != 0 {
            self.tail_starts_at_line_boundary = self.tail_text.as_bytes()[start - 1] == b'\n';
        }
        self.tail_text = self.tail_text[start..].to_string();
        self.tail_bytes = self.tail_text.len() as u64;
    }

    fn retained_text(&self) -> String {
        let clipped = self.snapshot_text();
        if super::schema::js_trim(clipped).is_empty() {
            self.tail_text.clone()
        } else {
            clipped.to_string()
        }
    }

    fn read_retained_output(&self, max_bytes: u64) -> (String, bool) {
        let retained = self.retained_text();
        let mut bytes = retained.as_bytes();
        if bytes.len() as u64 > max_bytes {
            let mut start = bytes.len() - max_bytes as usize;
            while start < bytes.len() && (bytes[start] & 0xc0) == 0x80 {
                start += 1;
            }
            bytes = &bytes[start..];
        }
        let tail = String::from_utf8_lossy(bytes).into_owned();
        let omitted = self.total_decoded_bytes - bytes.len() as u64;
        if omitted == 0 {
            return (tail, false);
        }
        (format!("[... {omitted} bytes omitted ...]\n\n{tail}"), true)
    }

    fn snapshot_text(&self) -> &str {
        if self.tail_starts_at_line_boundary {
            return &self.tail_text;
        }
        match self.tail_text.find('\n') {
            Some(i) => &self.tail_text[i + 1..],
            None => &self.tail_text,
        }
    }

    fn should_use_temp_file(&self) -> bool {
        self.total_raw_bytes > self.max_bytes
            || self.total_decoded_bytes > self.max_bytes
            || self.total_lines > self.max_lines
    }

    fn ensure_temp_file(&mut self) {
        if self.temp_file.is_some() {
            return;
        }
        let path = create_output_file_path("pi-bash", ".log");
        let file = {
            use std::os::unix::fs::OpenOptionsExt;
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&path)
                .map_err(|e| super::path_utils::fs_error(&e, "open", Some(&path)))
        };
        self.temp_file = Some((path, file));
        let raw = std::mem::take(&mut self.raw);
        self.write_temp(&raw);
    }

    fn write_temp(&mut self, data: &[u8]) {
        if let Some((path, slot)) = &mut self.temp_file
            && let Ok(file) = slot
            && let Err(e) = file.write_all(data)
        {
            let message = e.to_string();
            let _ = std::fs::remove_file(&*path);
            *slot = Err(message);
        }
    }
}

/// `<tmpdir>/<prefix>-<16 random hex digits><extension>`.
pub fn create_output_file_path(prefix: &str, extension: &str) -> String {
    let mut random = [0u8; 8];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        let _ = f.read_exact(&mut random);
    }
    let hex: String = random.iter().map(|b| format!("{b:02x}")).collect();
    format!("{}/{prefix}-{hex}{extension}", tmpdir())
}

/// Node's `os.tmpdir()` on POSIX.
pub fn tmpdir() -> String {
    let dir = ["TMPDIR", "TMP", "TEMP"]
        .iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
        .unwrap_or_else(|| "/tmp".into());
    if dir.len() > 1 && dir.ends_with('/') {
        dir[..dir.len() - 1].to_string()
    } else {
        dir
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_streamed_utf8() {
        let mut d = Utf8Decoder::default();
        let bytes = "\u{feff}é👍".as_bytes();
        let mut out = String::new();
        for b in bytes {
            out.push_str(&d.decode(&[*b], true));
        }
        out.push_str(&d.decode(&[], false));
        assert_eq!(out, "é👍");
        assert_eq!(decode_all(&[0x61, 0xff, 0xe2, 0x82]), "a\u{fffd}\u{fffd}");
    }
}
