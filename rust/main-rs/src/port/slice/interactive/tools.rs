//! The tool call rows: `ToolExecutionComponent` (`modes/interactive/components/tool-execution.ts`) with the
//! built-in renderers of read, bash, ls, grep, find, write and edit (`core/tools/renderers/*.ts`), the helpers of
//! `core/tools/render-utils.ts` they use and `VisualLinePreview` (`components/visual-truncate.ts`).
//!
//! shortcut: extension tools' renderers and the generic fallback are not ported:
//! [`has_renderer`] says which tools get a row, the session shows a warning for the rest.
//! Ctrl+O expands every row (`set_expanded`); a click on a row does not, and images are off.

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::{Rc, Weak};
use std::sync::LazyLock;
use std::time::Instant;

use serde_json::{Value, json};
use tui_rs::components::{BgBox, BgFn, Spacer, Text};
use tui_rs::runtime::{self, Interval};
use tui_rs::tui::{Component, ComponentRef, Container, TuiRef};
use tui_rs::utils;

use super::super::config::collate::to_fixed;
use super::super::tools::path_utils;
use super::super::tools::truncate::{DEFAULT_MAX_BYTES, DEFAULT_MAX_LINES, format_size};
use super::components::key_hint;
use super::theme;

/// Which renderer draws a tool's row.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Renderer {
    Read,
    Bash,
    Ls,
    Grep,
    Find,
    Write,
    Edit,
}

fn renderer_of(tool_name: &str) -> Option<Renderer> {
    match tool_name {
        "read" => Some(Renderer::Read),
        "bash" => Some(Renderer::Bash),
        "ls" => Some(Renderer::Ls),
        "grep" => Some(Renderer::Grep),
        "find" => Some(Renderer::Find),
        "write" => Some(Renderer::Write),
        "edit" => Some(Renderer::Edit),
        _ => None,
    }
}

/// Whether the tool's row is ported (see the module docs).
pub fn has_renderer(tool_name: &str) -> bool {
    renderer_of(tool_name).is_some()
}

/// Where the rows' paths are shown from.
#[derive(Clone)]
pub struct Paths {
    pub cwd: String,
    /// `os.homedir()`.
    pub home: String,
    /// `getPackageDir()`: the README and docs of pi itself.
    pub package_dir: String,
    /// `getCapabilities().hyperlinks`.
    pub hyperlinks: bool,
}

/// A tool result as the row holds it.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolResult {
    pub content: Value,
    pub details: Value,
    pub is_error: bool,
    pub duration_ms: Option<f64>,
}

impl ToolResult {
    /// `{ ...result, isError, durationMs }` of a `tool_execution_*` event.
    pub fn from_event(result: &Value, is_error: bool, duration_ms: Option<f64>) -> ToolResult {
        ToolResult {
            content: result["content"].clone(),
            details: result["details"].clone(),
            is_error,
            duration_ms,
        }
    }

    /// `{ content: [{ type: "text", text }], isError: true }`.
    pub fn error(text: &str) -> ToolResult {
        ToolResult {
            content: json!([{"type": "text", "text": text}]),
            details: Value::Null,
            is_error: true,
            duration_ms: None,
        }
    }
}

/// `ToolTimerState`: the bash row's clock.
#[derive(Default)]
struct TimerState {
    started_at: Option<Instant>,
    ended_at: Option<Instant>,
    interval: Option<Interval>,
}

/// `ToolExecutionComponent`.
pub struct ToolExecution {
    this: Weak<ToolExecution>,
    renderer: Renderer,
    args: RefCell<Value>,
    expanded: Cell<bool>,
    output_pad: f64,
    is_partial: Cell<bool>,
    execution_started: Cell<bool>,
    args_complete: Cell<bool>,
    args_pending: Cell<bool>,
    result: RefCell<Option<ToolResult>>,
    hide_component: Cell<bool>,
    timer: RefCell<TimerState>,
    container: Rc<Container>,
    content_box: Rc<BgBox>,
    /// `selfRenderContainer`: edit draws its own background (`renderShell: "self"`).
    self_render: Rc<Container>,
    edit: RefCell<EditState>,
    ui: TuiRef,
    paths: Rc<Paths>,
}

fn bg(token: &'static str) -> BgFn {
    Rc::new(move |text| theme::theme().bg(token, text))
}

impl ToolExecution {
    /// `new ToolExecutionComponent(toolName, toolCallId, args, { outputPad }, renderers, ui, cwd)`; `None` for a
    /// tool whose renderer is not ported.
    pub fn new(
        tool_name: &str,
        args: &Value,
        ui: TuiRef,
        paths: Rc<Paths>,
    ) -> Option<Rc<ToolExecution>> {
        let renderer = renderer_of(tool_name)?;
        let component = Rc::new_cyclic(|this| ToolExecution {
            this: this.clone(),
            renderer,
            args: RefCell::new(args.clone()),
            expanded: Cell::new(false),
            output_pad: super::messages::OUTPUT_PAD,
            is_partial: Cell::new(true),
            execution_started: Cell::new(false),
            args_complete: Cell::new(false),
            args_pending: Cell::new(false),
            result: RefCell::new(None),
            hide_component: Cell::new(false),
            timer: RefCell::default(),
            container: Container::new(),
            content_box: Rc::new(BgBox::new(1.0, 1.0, Some(bg("toolPendingBg")))),
            self_render: Container::new(),
            edit: RefCell::default(),
            ui,
            paths,
        });
        component.container.add_child(Rc::new(Spacer::new(1.0)));
        let content: ComponentRef = if renderer == Renderer::Edit {
            component.self_render.clone()
        } else {
            component.content_box.clone()
        };
        component.container.add_child(content);
        component.update_display();
        Some(component)
    }

    /// `updateArgs(args)`: applied at the next render.
    pub fn update_args(&self, args: &Value) {
        *self.args.borrow_mut() = args.clone();
        self.args_pending.set(true);
        self.ui.get().request_render(false);
    }

    pub fn mark_execution_started(&self) {
        self.execution_started.set(true);
        self.update_display();
        self.ui.get().request_render(false);
    }

    /// `setExpanded(expanded)`.
    pub fn set_expanded(&self, expanded: bool) {
        self.expanded.set(expanded);
        self.update_display();
    }

    pub fn set_args_complete(&self) {
        self.args_complete.set(true);
        self.update_display();
        self.ui.get().request_render(false);
    }

    pub fn update_result(&self, result: ToolResult, is_partial: bool) {
        *self.result.borrow_mut() = Some(result);
        self.is_partial.set(is_partial);
        self.update_display();
    }

    /// The render context's `isError`.
    fn is_error(&self) -> bool {
        self.result.borrow().as_ref().is_some_and(|r| r.is_error)
    }

    fn update_display(&self) {
        self.args_pending.set(false);
        if self.renderer == Renderer::Edit {
            self.update_edit_display();
            return;
        }
        let token = if self.is_partial.get() {
            "toolPendingBg"
        } else if self.is_error() {
            "toolErrorBg"
        } else {
            "toolSuccessBg"
        };
        self.content_box.set_bg_fn(Some(bg(token)));
        self.content_box.set_padding_x(self.output_pad);
        self.content_box.clear();
        self.content_box.add_child(self.render_call());
        let result = self.result.borrow().clone();
        if let Some(result) = result {
            self.content_box.add_child(self.render_result(&result));
        }
        // Every ported renderer draws a call line, so the row is never hidden.
        self.hide_component.set(false);
    }

    fn render_call(&self) -> ComponentRef {
        let args = self.args.borrow().clone();
        let text = match self.renderer {
            Renderer::Read => {
                let classification = if self.expanded.get() {
                    None
                } else {
                    compact_read_classification(&args, &self.paths)
                };
                match classification {
                    Some(c) => format_compact_read_call(&c, &args),
                    None => format_read_call(&args, &self.paths),
                }
            }
            Renderer::Bash => {
                self.start_tool_timer();
                format_shell_call(&args, "$")
            }
            Renderer::Ls => format_ls_call(&args, &self.paths),
            Renderer::Grep => format_search_call("grep", &args, &self.paths),
            Renderer::Find => format_search_call("find", &args, &self.paths),
            Renderer::Write => format_write_call(&args, self.expanded.get(), &self.paths),
            // Edit draws its own box (`update_edit_display`).
            Renderer::Edit => String::new(),
        };
        Rc::new(Text::new(&text, 0.0, 0.0))
    }

    fn render_result(&self, result: &ToolResult) -> ComponentRef {
        let is_partial = self.is_partial.get();
        match self.renderer {
            Renderer::Read => {
                let args = self.args.borrow().clone();
                let text = format_read_result(&args, result, self.expanded.get(), self.is_error());
                Rc::new(Text::new(&text, 0.0, 0.0))
            }
            Renderer::Ls => Rc::new(Text::new(
                &format_listing_result(
                    result,
                    self.expanded.get(),
                    20,
                    ("entryLimitReached", "entries"),
                ),
                0.0,
                0.0,
            )),
            Renderer::Grep => Rc::new(Text::new(
                &format_listing_result(
                    result,
                    self.expanded.get(),
                    15,
                    ("matchLimitReached", "matches"),
                ),
                0.0,
                0.0,
            )),
            Renderer::Find => Rc::new(Text::new(
                &format_listing_result(
                    result,
                    self.expanded.get(),
                    20,
                    ("resultLimitReached", "results"),
                ),
                0.0,
                0.0,
            )),
            // formatWriteResult: only an error's text; otherwise an empty container.
            Renderer::Edit => Container::new(),
            Renderer::Write => match format_write_result(result, self.is_error()) {
                Some(text) => Rc::new(Text::new(&text, 0.0, 0.0)),
                None => Container::new(),
            },
            Renderer::Bash => {
                let timer_text = self.tool_timer_text(is_partial);
                let component = Container::new();
                rebuild_bash_result(
                    &component,
                    result,
                    self.expanded.get(),
                    is_partial,
                    timer_text,
                );
                component
            }
        }
    }

    /// `updateDisplay()` for edit: its `renderCall` and `renderResult` with the state they share. The state the
    /// result sets (its diff replaces the preview, a settled error) is applied before the call box is built, as the
    /// original rebuilds the box in `renderResult`.
    /// shortcut: the preview (`computeEditsDiff`) is computed when the arguments complete, synchronously; the
    /// original awaits it, so its first frame with the preview can come later. The tool runs on the worker, so a
    /// preview read after the write fails, and the result's diff then replaces it, as there.
    fn update_edit_display(&self) {
        let args = self.args.borrow().clone();
        let input = renderable_preview_input(&args);
        let key = input.as_ref().map(|i| json!(i).to_string());
        let result = self.result.borrow().clone();
        {
            let mut st = self.edit.borrow_mut();
            if st.key != key {
                *st = EditState {
                    key,
                    ..EditState::default()
                };
            }
            if self.args_complete.get()
                && st.preview.is_none()
                && let Some((path, edits)) = &input
            {
                let cwd = Path::new(&self.paths.cwd);
                let preview = super::super::tools::edit::compute_edits_diff(
                    path,
                    edits,
                    cwd,
                    &self.paths.home,
                );
                st.preview = Some(preview.map(|v| v["diff"].as_str().unwrap_or("").to_string()));
            }
            if let Some(result) = &result {
                if let Some(diff) = result.details["diff"].as_str().filter(|_| !result.is_error) {
                    st.preview = Some(Ok(diff.to_string()));
                }
                st.settled_error = result.is_error;
            }
        }
        self.self_render.clear();
        self.self_render.add_child(self.build_edit_call(&args));
        if let Some(result) = result {
            let component = Container::new();
            if let Some(output) = self.format_edit_result(&result) {
                component.add_child(Rc::new(Spacer::new(1.0)));
                component.add_child(Rc::new(Text::new(&output, self.output_pad, 0.0)));
            }
            self.self_render.add_child(component);
        }
        self.hide_component.set(false);
    }

    /// `buildEditCallComponent`: the header on the preview's background, then the preview's diff or error.
    fn build_edit_call(&self, args: &Value) -> ComponentRef {
        let t = theme::theme();
        let st = self.edit.borrow();
        let token = match &st.preview {
            Some(Err(_)) => "toolErrorBg",
            Some(Ok(_)) => "toolSuccessBg",
            None if st.settled_error => "toolErrorBg",
            None => "toolPendingBg",
        };
        let component = Rc::new(BgBox::new(1.0, 1.0, Some(bg(token))));
        component.set_padding_x(self.output_pad);
        let raw_path = str_arg(arg(args, "file_path").or_else(|| arg(args, "path")));
        let call = format!(
            "{} {}",
            t.fg("toolTitle", &t.bold("edit")),
            render_tool_path(raw_path, &self.paths, None)
        );
        component.add_child(Rc::new(Text::new(&call, 0.0, 0.0)));
        if let Some(preview) = &st.preview {
            let body = match preview {
                Err(e) => t.fg("error", e),
                Ok(diff) => super::diff::render_diff(diff),
            };
            component.add_child(Rc::new(Spacer::new(1.0)));
            component.add_child(Rc::new(Text::new(&body, 0.0, 0.0)));
        }
        component
    }

    /// `formatEditResult`: an error the preview did not already show, or a result diff other than the preview's.
    fn format_edit_result(&self, result: &ToolResult) -> Option<String> {
        let st = self.edit.borrow();
        if result.is_error {
            let content = result.content.as_array().into_iter().flatten();
            let texts: Vec<&str> = content
                .filter(|c| c["type"] == "text")
                .map(|c| c["text"].as_str().unwrap_or(""))
                .collect();
            let text = texts.join("\n");
            let shown = matches!(&st.preview, Some(Err(e)) if *e == text);
            return (!text.is_empty() && !shown).then(|| theme::theme().fg("error", &text));
        }
        let diff = result.details["diff"].as_str()?;
        let same = matches!(&st.preview, Some(Ok(d)) if d == diff);
        (!same).then(|| super::diff::render_diff(diff))
    }

    /// `startToolTimer(context)`.
    fn start_tool_timer(&self) {
        let mut state = self.timer.borrow_mut();
        if self.execution_started.get() && state.started_at.is_none() {
            state.started_at = Some(Instant::now());
            state.ended_at = None;
        }
    }

    /// `toolTimerText(context, isPartial)`: `Elapsed` redrawn every second while partial, `Took` once final.
    fn tool_timer_text(&self, is_partial: bool) -> Option<String> {
        let mut state = self.timer.borrow_mut();
        if state.started_at.is_some() && is_partial && state.interval.is_none() {
            let this = self.this.clone();
            state.interval = Some(runtime::set_interval(1000.0, move || {
                // The render context's `invalidate()`.
                if let Some(row) = this.upgrade() {
                    row.invalidate();
                    row.ui.get().request_render(false);
                }
            }));
        }
        if !is_partial || self.is_error() {
            state.ended_at.get_or_insert_with(Instant::now);
            if let Some(interval) = state.interval.take() {
                runtime::clear_interval(&interval);
            }
        }
        let duration = if is_partial {
            None
        } else {
            self.result.borrow().as_ref().and_then(|r| r.duration_ms)
        };
        if let Some(ms) = duration {
            return Some(format!("Took {}", format_tool_duration(ms)));
        }
        let started = state.started_at?;
        let end = state.ended_at.unwrap_or_else(Instant::now);
        let label = if is_partial { "Elapsed" } else { "Took" };
        Some(format!(
            "{label} {}",
            format_tool_duration(end.duration_since(started).as_millis() as f64)
        ))
    }
}

impl Component for ToolExecution {
    fn render(&self, width: f64) -> Vec<String> {
        if self.args_pending.get() {
            self.update_display();
        }
        if self.hide_component.get() {
            return Vec::new();
        }
        self.container.render(width)
    }

    fn invalidate(&self) {
        self.container.invalidate();
        self.update_display();
    }
}

// ---- render-utils.ts ----

/// `str(value)`: a string, `""` for null and undefined, `None` otherwise.
fn str_arg(value: Option<&Value>) -> Option<String> {
    match value {
        None | Some(Value::Null) => Some(String::new()),
        Some(Value::String(s)) => Some(s.clone()),
        Some(_) => None,
    }
}

/// `args?.[key]`, with JS's `??` over null.
fn arg<'a>(args: &'a Value, key: &str) -> Option<&'a Value> {
    args.get(key).filter(|v| !v.is_null())
}

/// `shortenPath(path)`: the home dir as `~`.
fn shorten_path(path: &str, home: &str) -> String {
    if home.is_empty() || !path.starts_with('/') {
        return path.to_string();
    }
    match Path::new(path).strip_prefix(home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", rest.to_string_lossy()),
        Err(_) => path.to_string(),
    }
}

/// `pathToFileURL(path).href`: the bytes the WHATWG path percent-encode set and Node's own list encode.
fn file_url(path: &str) -> String {
    let mut out = String::from("file://");
    for b in path.bytes() {
        if b <= 0x20 || b >= 0x7f || b"\"#%<>?`{}\\".contains(&b) {
            out.push_str(&format!("%{b:02X}"));
        } else {
            out.push(b as char);
        }
    }
    out
}

/// `linkPath(styledText, rawPath, cwd)`: an OSC 8 link to the file when the terminal shows links.
fn link_path(styled: &str, raw_path: &str, paths: &Paths) -> String {
    if !paths.hyperlinks {
        return styled.to_string();
    }
    // shortcut: resolved as the tools resolve paths (`resolveToCwd`), which adds `@` and Unicode-space handling to
    // `resolvePath`; only links to such names differ.
    let absolute = path_utils::resolve_to_cwd(raw_path, Path::new(&paths.cwd), &paths.home)
        .unwrap_or_else(|_| raw_path.to_string());
    format!("\x1b]8;;{}\x07{styled}\x1b]8;;\x07", file_url(&absolute))
}

/// `renderToolPath(rawPath, theme, cwd, { emptyFallback })`.
fn render_tool_path(raw: Option<String>, paths: &Paths, empty_fallback: Option<&str>) -> String {
    let t = theme::theme();
    let Some(raw) = raw else {
        return t.fg("error", "[invalid arg]");
    };
    let value = if raw.is_empty() {
        empty_fallback.unwrap_or("")
    } else {
        raw.as_str()
    };
    if value.is_empty() {
        return t.fg("toolOutput", "...");
    }
    link_path(
        &t.fg("accent", &shorten_path(value, &paths.home)),
        value,
        paths,
    )
}

/// `parseLineNumber(value)`: a finite number, or a non-blank string that is one.
fn parse_line_number(value: &Value) -> Option<f64> {
    let n = match value {
        Value::String(s) if !s.trim_matches(utils::is_js_space).is_empty() => js_number(s),
        Value::Number(n) => n.as_f64()?,
        _ => return None,
    };
    n.is_finite().then_some(n)
}

/// `Number(text)` of a non-blank string.
/// shortcut: decimal and `Infinity` only; hex, octal and binary literals give NaN.
fn js_number(text: &str) -> f64 {
    let t = text.trim_matches(utils::is_js_space);
    let body = t.strip_prefix(['+', '-']).unwrap_or(t);
    if body == "Infinity" {
        return if t.starts_with('-') {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        };
    }
    if !body.starts_with(|c: char| c.is_ascii_digit() || c == '.')
        || !body
            .chars()
            .all(|c| c.is_ascii_digit() || ".eE+-".contains(c))
    {
        return f64::NAN;
    }
    t.parse::<f64>().unwrap_or(f64::NAN)
}

/// `formatReadLineRange(offset, limit)`.
fn format_read_line_range(offset: Option<&Value>, limit: Option<&Value>) -> String {
    if offset.is_none() && limit.is_none() {
        return String::new();
    }
    let start = match offset {
        None => 1.0,
        Some(v) => match parse_line_number(v) {
            Some(n) => n,
            None => return String::new(),
        },
    };
    let n = tui_rs::js::number_to_string;
    let Some(limit) = limit else {
        return format!(":{}", n(start));
    };
    let Some(count) = parse_line_number(limit) else {
        return String::new();
    };
    let end = start + count - 1.0;
    if end != 0.0 && !end.is_nan() {
        format!(":{}-{}", n(start), n(end))
    } else {
        format!(":{}", n(start))
    }
}

fn replace_tabs(text: &str) -> String {
    text.replace('\t', "   ")
}

/// ansi-regex as `utils/ansi.ts` builds it: OSC to its first ST, or a CSI-like sequence.
static ANSI: LazyLock<regex::Regex> = LazyLock::new(|| {
    let st = r"(?:\x07|\x1B\x5C|\x{9C})";
    let csi_start =
        r"(?:(?:\x1B\[|\x{9B})[<=>]|[\x1B\x{9B}][\[\]()#;?]*)(?:[0-9]{1,4}(?:[;:][0-9]{0,4})*)?";
    let csi_final = r"[0-9A-PR-TZcf-nq-uy=><~]";
    regex::Regex::new(&format!(r"(?:\x1B\](?s:.)*?{st})|{csi_start}{csi_final}"))
        .expect("valid pattern")
});

/// `stripAnsi(value)`.
fn strip_ansi(value: &str) -> String {
    if !value.contains(['\x1b', '\u{9b}']) {
        return value.to_string();
    }
    ANSI.replace_all(value, "").into_owned()
}

/// `sanitizeBinaryOutput(str)`.
fn sanitize_binary_output(s: &str) -> String {
    s.chars()
        .filter(|&c| {
            !(matches!(c, '\x00'..='\x08' | '\x0b' | '\x0c' | '\x0e'..='\x1f')
                || ('\u{fff9}'..='\u{fffb}').contains(&c))
        })
        .collect()
}

/// `getTextOutput(result, showImages)` with images off.
/// shortcut: image blocks (`imageFallback` indicators) are left out; no ported row shows a result with images.
fn get_text_output(result: &ToolResult) -> String {
    result
        .content
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["type"] == "text")
        .map(|c| {
            sanitize_binary_output(&strip_ansi(c["text"].as_str().unwrap_or(""))).replace('\r', "")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// `formatToolDuration(ms)`.
fn format_tool_duration(ms: f64) -> String {
    let seconds = ms / 1000.0;
    if seconds < 60.0 {
        return format!("{}s", to_fixed(seconds, 1));
    }
    let total = seconds.floor() as u64;
    let (minutes, remainder) = (total / 60, total % 60);
    if minutes < 60 {
        return format!("{minutes}m {remainder}s");
    }
    format!("{}h {}m {remainder}s", minutes / 60, minutes % 60)
}

/// `\n... (N more lines, <key> to expand)`.
fn more_lines_hint(remaining: usize) -> String {
    let t = theme::theme();
    format!(
        "{} {}{}",
        t.fg("muted", &format!("\n... ({remaining} more lines,")),
        key_hint("app.tools.expand", "to expand"),
        t.fg("muted", ")")
    )
}

/// `truncation.maxBytes ?? DEFAULT_MAX_BYTES`, as `formatSize` shows it.
fn max_bytes_size(truncation: &Value) -> String {
    format_size(truncation["maxBytes"].as_u64().unwrap_or(DEFAULT_MAX_BYTES))
}

// ---- renderers/read.ts ----

/// `CompactReadClassification`.
struct Compact {
    kind: &'static str,
    label: String,
}

const COMPACT_RESOURCE_FILE_NAMES: [&str; 5] = [
    "AGENTS.override.md",
    "AGENTS.md",
    "AGENTS.MD",
    "CLAUDE.md",
    "CLAUDE.MD",
];

fn read_path_arg(args: &Value) -> Option<String> {
    str_arg(arg(args, "file_path").or_else(|| arg(args, "path")))
}

fn styled_read_line_range(args: &Value) -> String {
    let range = format_read_line_range(arg(args, "offset"), arg(args, "limit"));
    if range.is_empty() {
        range
    } else {
        theme::theme().fg("warning", &range)
    }
}

fn format_read_call(args: &Value, paths: &Paths) -> String {
    let t = theme::theme();
    let path = render_tool_path(read_path_arg(args), paths, None);
    format!(
        "{} {path}{}",
        t.fg("toolTitle", &t.bold("read")),
        styled_read_line_range(args)
    )
}

/// `path.relative(from, to)` of two absolute, normalized paths.
fn relative(from: &str, to: &str) -> String {
    let from: Vec<&str> = from.split('/').filter(|s| !s.is_empty()).collect();
    let to: Vec<&str> = to.split('/').filter(|s| !s.is_empty()).collect();
    let common = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let mut parts = vec![".."; from.len() - common];
    parts.extend(&to[common..]);
    parts.join("/")
}

fn compact_read_classification(args: &Value, paths: &Paths) -> Option<Compact> {
    let raw = read_path_arg(args).filter(|p| !p.is_empty())?;
    let absolute = path_utils::resolve_to_cwd(&raw, Path::new(&paths.cwd), &paths.home).ok()?;
    let file = Path::new(&absolute);
    let file_name = file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if file_name == "SKILL.md" {
        let dir = file
            .parent()
            .and_then(Path::file_name)
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|n| !n.is_empty())
            .unwrap_or(file_name);
        return Some(Compact {
            kind: "skill",
            label: dir,
        });
    }
    // getPiDocsClassification: README.md, docs/ and examples/ of pi's own package.
    let package = path_utils::resolve("/", &paths.package_dir);
    let rel = relative(&package, &absolute);
    let inside = !(rel.is_empty() || rel == ".." || rel.starts_with("../"));
    if inside && (rel == "README.md" || rel.starts_with("docs/") || rel.starts_with("examples/")) {
        return Some(Compact {
            kind: "docs",
            label: rel,
        });
    }
    if COMPACT_RESOURCE_FILE_NAMES.contains(&file_name.as_str()) {
        // formatPathRelativeToCwdOrAbsolute
        let cwd = path_utils::resolve("/", &paths.cwd);
        let from_cwd = relative(&cwd, &absolute);
        let label = if from_cwd.starts_with("..") || from_cwd.is_empty() {
            absolute
        } else {
            from_cwd
        };
        return Some(Compact {
            kind: "resource",
            label,
        });
    }
    None
}

fn format_compact_read_call(c: &Compact, args: &Value) -> String {
    let t = theme::theme();
    let expand_hint = t.fg(
        "dim",
        &format!(
            " ({} to expand)",
            super::components::key_text("app.tools.expand")
        ),
    );
    if c.kind == "skill" {
        return t.fg("customMessageLabel", "\x1b[1m[skill]\x1b[22m ")
            + &t.fg("customMessageText", &c.label)
            + &styled_read_line_range(args)
            + &expand_hint;
    }
    t.fg("toolTitle", &t.bold(&format!("read {}", c.kind)))
        + " "
        + &t.fg("accent", &c.label)
        + &styled_read_line_range(args)
        + &expand_hint
}

/// `formatReadResult(...)`: nothing while collapsed (unless an error), else the output, highlighted by the file's
/// language unless the call failed.
fn format_read_result(args: &Value, result: &ToolResult, expanded: bool, is_error: bool) -> String {
    let t = theme::theme();
    let image_warning = match result.details["imageUnsupportedByModel"].as_str() {
        Some(by) if !by.is_empty() => format!(
            "\n{}",
            t.fg(
                "warning",
                &format!("[{by} does not support images; it saw a placeholder instead]")
            )
        ),
        _ => String::new(),
    };
    if !expanded && !is_error {
        return image_warning;
    }
    let output = get_text_output(result);
    let raw_path = str_arg(arg(args, "file_path").or_else(|| arg(args, "path")));
    let lang = raw_path
        .filter(|p| !is_error && !p.is_empty())
        .and_then(|p| get_language_from_path(&p));
    let rendered: Vec<String> = match &lang {
        Some(lang) => super::messages::highlight_code(&replace_tabs(&output), Some(lang)),
        None => output.split('\n').map(str::to_string).collect(),
    };
    // trimTrailingEmptyLines
    let end = rendered
        .iter()
        .rposition(|l| !l.is_empty())
        .map_or(0, |i| i + 1);
    let lines = &rendered[..end];
    let max_lines = if expanded { lines.len() } else { 10 };
    let shown: Vec<String> = lines
        .iter()
        .take(max_lines)
        .map(|l| match lang {
            Some(_) => replace_tabs(l),
            None => t.fg("toolOutput", &replace_tabs(l)),
        })
        .collect();
    let mut text = format!("\n{}", shown.join("\n"));
    if lines.len() > max_lines {
        text += &more_lines_hint(lines.len() - max_lines);
    }
    let truncation = &result.details["truncation"];
    if truncation["truncated"] == true {
        let warning = if truncation["firstLineExceedsLimit"] == true {
            format!("[First line exceeds {} limit]", max_bytes_size(truncation))
        } else if truncation["truncatedBy"] == "lines" {
            let n =
                |k: &str| tui_rs::js::number_to_string(truncation[k].as_f64().unwrap_or(f64::NAN));
            let max = truncation["maxLines"]
                .as_f64()
                .unwrap_or(DEFAULT_MAX_LINES as f64);
            format!(
                "[Truncated: showing {} of {} lines ({} line limit)]",
                n("outputLines"),
                n("totalLines"),
                tui_rs::js::number_to_string(max)
            )
        } else {
            let lines = tui_rs::js::number_to_string(
                truncation["outputLines"].as_f64().unwrap_or(f64::NAN),
            );
            format!(
                "[Truncated: {lines} lines shown ({} limit)]",
                max_bytes_size(truncation)
            )
        };
        text += &format!("\n{}", t.fg("warning", &warning));
    }
    text + &image_warning
}

// ---- renderers/ls.ts ----

/// JS `${value}` of a JSON value.
fn js_string(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Number(n) => tui_rs::js::number_to_string(n.as_f64().unwrap_or(f64::NAN)),
        Value::Bool(b) => b.to_string(),
        Value::Null => "null".into(),
        Value::Array(a) => a
            .iter()
            .map(|v| {
                if v.is_null() {
                    String::new()
                } else {
                    js_string(v)
                }
            })
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => "[object Object]".into(),
    }
}

fn format_ls_call(args: &Value, paths: &Paths) -> String {
    let t = theme::theme();
    let path = render_tool_path(str_arg(args.get("path")), paths, Some("."));
    let mut text = format!("{} {path}", t.fg("toolTitle", &t.bold("ls")));
    // `limit !== undefined`: a JSON null counts.
    if let Some(limit) = args.get("limit") {
        text += &t.fg("toolOutput", &format!(" (limit {})", js_string(limit)));
    }
    text
}

/// `formatGrepCall` and `formatFindCall`: the pattern, the path as typed (shortened, no link), and grep's glob.
fn format_search_call(tool: &str, args: &Value, paths: &Paths) -> String {
    let t = theme::theme();
    let invalid = t.fg("error", "[invalid arg]");
    let pattern = str_arg(args.get("pattern"));
    let path = str_arg(args.get("path"))
        .map(|p| shorten_path(if p.is_empty() { "." } else { &p }, &paths.home));
    let pattern = match pattern {
        None => invalid.clone(),
        Some(p) if tool == "grep" => t.fg("accent", &format!("/{p}/")),
        Some(p) => t.fg("accent", &p),
    };
    let mut text = format!(
        "{} {pattern}{}",
        t.fg("toolTitle", &t.bold(tool)),
        t.fg("toolOutput", &format!(" in {}", path.unwrap_or(invalid)))
    );
    if tool == "grep"
        && let Some(glob) = str_arg(args.get("glob")).filter(|g| !g.is_empty())
    {
        text += &t.fg("toolOutput", &format!(" ({glob})"));
    }
    // `limit !== undefined`: a JSON null counts.
    if let Some(limit) = args.get("limit") {
        let limit = js_string(limit);
        let shown = if tool == "grep" {
            format!(" limit {limit}")
        } else {
            format!(" (limit {limit})")
        };
        text += &t.fg("toolOutput", &shown);
    }
    text
}

/// `formatLsResult`, `formatGrepResult` and `formatFindResult`: the first `max_lines` lines, then the warnings for
/// the tool's limit detail (key, noun), a byte truncation and (grep) truncated lines.
fn format_listing_result(
    result: &ToolResult,
    expanded: bool,
    max_lines: usize,
    (limit_key, limit_noun): (&str, &str),
) -> String {
    let t = theme::theme();
    let output = get_text_output(result);
    let output = output.trim_matches(utils::is_js_space);
    let mut text = String::new();
    if !output.is_empty() {
        let lines: Vec<&str> = output.split('\n').collect();
        let max_lines = if expanded { lines.len() } else { max_lines };
        let shown: Vec<String> = lines
            .iter()
            .take(max_lines)
            .map(|l| t.fg("toolOutput", l))
            .collect();
        text += &format!("\n{}", shown.join("\n"));
        if lines.len() > max_lines {
            text += &more_lines_hint(lines.len() - max_lines);
        }
    }
    let details = &result.details;
    let limit = &details[limit_key];
    let truncation = &details["truncation"];
    let limited = super::super::ai::is_truthy(limit);
    let lines_truncated = super::super::ai::is_truthy(&details["linesTruncated"]);
    if limited || truncation["truncated"] == true || lines_truncated {
        let mut warnings = Vec::new();
        if limited {
            warnings.push(format!("{} {limit_noun} limit", js_string(limit)));
        }
        if truncation["truncated"] == true {
            warnings.push(format!("{} limit", max_bytes_size(truncation)));
        }
        if lines_truncated {
            warnings.push("some lines truncated".to_string());
        }
        text += &format!(
            "\n{}",
            t.fg("warning", &format!("[Truncated: {}]", warnings.join(", ")))
        );
    }
    text
}

// ---- renderers/edit.ts ----

/// `EditRenderState` with the call component's fields: the preview (the diff, or the error the edit would fail
/// with), the arguments it was computed for, and whether the call ended in an error.
#[derive(Default)]
struct EditState {
    preview: Option<Result<String, String>>,
    key: Option<String>,
    settled_error: bool,
}

/// `getRenderablePreviewInput(args)`: the path and the edits, from `edits` or the legacy `oldText`/`newText`.
fn renderable_preview_input(args: &Value) -> Option<(String, Vec<(String, String)>)> {
    let path = args["path"]
        .as_str()
        .or_else(|| args["file_path"].as_str())?;
    if path.is_empty() {
        return None;
    }
    let pair = |e: &Value| {
        Some((
            e["oldText"].as_str()?.to_string(),
            e["newText"].as_str()?.to_string(),
        ))
    };
    if let Some(edits) = args["edits"].as_array().filter(|e| !e.is_empty()) {
        let pairs: Option<Vec<_>> = edits.iter().map(pair).collect();
        if let Some(pairs) = pairs {
            return Some((path.to_string(), pairs));
        }
    }
    Some((path.to_string(), vec![pair(args)?]))
}

// ---- renderers/write.ts ----

/// `getLanguageFromPath(filePath)`: the text after the last `.` (the whole name without one), lowercased, looked up
/// in the extension table. The original looks it up in a plain object, so `Object.prototype`'s member names find a
/// function: a truthy "language" that highlighting rejects (plain code block colour).
fn get_language_from_path(file_path: &str) -> Option<String> {
    let ext = file_path.rsplit('.').next().unwrap_or("").to_lowercase();
    let lang = match ext.as_str() {
        "" => return None,
        "ts" | "tsx" => "typescript",
        "js" | "jsx" | "mjs" | "cjs" => "javascript",
        "py" => "python",
        "rb" => "ruby",
        "rs" => "rust",
        "go" => "go",
        "java" => "java",
        "kt" => "kotlin",
        "swift" => "swift",
        "dart" => "dart",
        "groovy" | "gradle" => "groovy",
        "nix" => "nix",
        "c" | "h" => "c",
        "cpp" | "cc" | "cxx" | "hpp" => "cpp",
        "cs" => "csharp",
        "php" => "php",
        "sh" | "bash" | "zsh" => "bash",
        "fish" => "fish",
        "ps1" => "powershell",
        "sql" => "sql",
        "html" | "htm" => "html",
        "css" => "css",
        "scss" => "scss",
        "sass" => "sass",
        "less" => "less",
        "json" => "json",
        "yaml" | "yml" => "yaml",
        "toml" => "toml",
        "xml" => "xml",
        "md" | "markdown" => "markdown",
        "dockerfile" => "dockerfile",
        "makefile" => "makefile",
        "cmake" => "cmake",
        "lua" => "lua",
        "perl" => "perl",
        "r" => "r",
        "scala" => "scala",
        "clj" => "clojure",
        "ex" | "exs" => "elixir",
        "erl" => "erlang",
        "hs" => "haskell",
        "ml" => "ocaml",
        "vim" => "vim",
        "graphql" => "graphql",
        "proto" => "protobuf",
        "tf" | "hcl" => "hcl",
        "constructor"
        | "hasownproperty"
        | "isprototypeof"
        | "propertyisenumerable"
        | "tolocalestring"
        | "tostring"
        | "valueof"
        | "__proto__"
        | "__definegetter__"
        | "__definesetter__"
        | "__lookupgetter__"
        | "__lookupsetter__" => "\0object-member",
        _ => return None,
    };
    Some(lang.to_string())
}

/// `formatWriteCall(args, options, theme, cache, highlighter, cwd)` for a complete call.
/// shortcut: while the content streams, the original highlights new lines one by one (re-highlighting the first 50
/// together); this highlights the whole content each time. Only frames before the call completes can differ.
fn format_write_call(args: &Value, expanded: bool, paths: &Paths) -> String {
    let t = theme::theme();
    let raw_path = str_arg(arg(args, "file_path").or_else(|| arg(args, "path")));
    let mut text = format!(
        "{} {}",
        t.fg("toolTitle", &t.bold("write")),
        render_tool_path(raw_path.clone(), paths, None)
    );
    let Some(content) = str_arg(args.get("content")) else {
        return text
            + &format!(
                "\n\n{}",
                t.fg("error", "[invalid content arg - expected string]")
            );
    };
    if content.is_empty() {
        return text;
    }
    let lang = raw_path
        .as_deref()
        .filter(|p| !p.is_empty())
        .and_then(get_language_from_path);
    let display = content.replace('\r', "");
    let rendered: Vec<String> = match &lang {
        Some(lang) => super::messages::highlight_code(&replace_tabs(&display), Some(lang)),
        None => display.split('\n').map(str::to_string).collect(),
    };
    // trimTrailingEmptyLines
    let end = rendered
        .iter()
        .rposition(|l| !l.is_empty())
        .map_or(0, |i| i + 1);
    let lines = &rendered[..end];
    let max_lines = if expanded { lines.len() } else { 10 };
    let shown: Vec<String> = lines
        .iter()
        .take(max_lines)
        .map(|l| match lang {
            Some(_) => l.clone(),
            None => t.fg("toolOutput", &replace_tabs(l)),
        })
        .collect();
    text += &format!("\n\n{}", shown.join("\n"));
    if lines.len() > max_lines {
        let remaining = lines.len() - max_lines;
        text += &format!(
            "{} {}{}",
            t.fg(
                "muted",
                &format!("\n... ({remaining} more lines, {} total,", lines.len())
            ),
            key_hint("app.tools.expand", "to expand"),
            t.fg("muted", ")")
        );
    }
    text
}

/// `formatWriteResult(result, theme)`: an error's text blocks, else nothing.
fn format_write_result(result: &ToolResult, is_error: bool) -> Option<String> {
    if !is_error {
        return None;
    }
    let content = result.content.as_array().into_iter().flatten();
    let texts: Vec<&str> = content
        .filter(|c| c["type"] == "text")
        .map(|c| c["text"].as_str().unwrap_or(""))
        .collect();
    let output = texts.join("\n");
    (!output.is_empty()).then(|| format!("\n{}", theme::theme().fg("error", &output)))
}

// ---- renderers/bash.ts ----

const BASH_PREVIEW_LINES: f64 = 5.0;

fn format_shell_call(args: &Value, prompt: &str) -> String {
    let t = theme::theme();
    let command = str_arg(args.get("command"));
    let timeout_suffix = match args.get("timeout") {
        Some(v) if super::super::ai::is_truthy(v) => {
            t.fg("muted", &format!(" (timeout {}s)", js_string(v)))
        }
        _ => String::new(),
    };
    let command_display = match command {
        None => t.fg("error", "[invalid arg]"),
        Some(c) if c.is_empty() => t.fg("toolOutput", "..."),
        Some(c) => c,
    };
    t.fg("toolTitle", &t.bold(&format!("{prompt} {command_display}"))) + &timeout_suffix
}

fn rebuild_bash_result(
    component: &Container,
    result: &ToolResult,
    expanded: bool,
    is_partial: bool,
    timer_text: Option<String>,
) {
    let t = theme::theme();
    component.clear();
    let mut output = get_text_output(result)
        .trim_matches(utils::is_js_space)
        .to_string();
    let details = &result.details;
    let truncation = &details["truncation"];
    let full_output_path = details["fullOutputPath"].as_str().filter(|s| !s.is_empty());
    let full_output_error = details["fullOutputError"]
        .as_str()
        .filter(|s| !s.is_empty());
    // The model's footer names the file or why it could not be saved; the warning below says the same.
    let footer_marker = full_output_path.or(full_output_error);
    if !is_partial
        && truncation["truncated"] == true
        && let Some(marker) = footer_marker
        && output.ends_with(']')
        && let Some(start) = output.rfind("\n\n[")
        && output[start..].contains(marker)
    {
        output = output[..start]
            .trim_end_matches(utils::is_js_space)
            .to_string();
    }
    if !output.is_empty() {
        let styled: Vec<String> = output.split('\n').map(|l| t.fg("toolOutput", l)).collect();
        let styled = styled.join("\n");
        if expanded {
            component.add_child(Rc::new(Text::new(&format!("\n{styled}"), 0.0, 0.0)));
        } else {
            component.add_child(Rc::new(Spacer::new(1.0)));
            component.add_child(Rc::new(VisualLinePreview::new(styled, BASH_PREVIEW_LINES)));
        }
    }
    if truncation["truncated"] == true || footer_marker.is_some() {
        let mut warnings = Vec::new();
        if let Some(path) = full_output_path {
            warnings.push(format!("Full output: {path}"));
        } else if let Some(error) = full_output_error {
            warnings.push(format!("Could not save the full output: {error}"));
        }
        if truncation["truncated"] == true {
            let n =
                |k: &str| tui_rs::js::number_to_string(truncation[k].as_f64().unwrap_or(f64::NAN));
            if truncation["truncatedBy"] == "lines" {
                warnings.push(format!(
                    "Truncated: showing {} of {} lines",
                    n("outputLines"),
                    n("totalLines")
                ));
            } else {
                warnings.push(format!(
                    "Truncated: {} lines shown ({} limit)",
                    n("outputLines"),
                    max_bytes_size(truncation)
                ));
            }
        }
        let text = format!(
            "\n{}",
            t.fg("warning", &format!("[{}]", warnings.join(". ")))
        );
        component.add_child(Rc::new(Text::new(&text, 0.0, 0.0)));
    }
    if let Some(timer) = timer_text {
        component.add_child(Rc::new(Text::new(
            &format!("\n{}", t.fg("muted", &timer)),
            0.0,
            0.0,
        )));
    }
}

/// `VisualLinePreview` keeping the end, with the bash hint before the kept lines.
struct VisualLinePreview {
    text: String,
    max_visual_lines: f64,
    cache: RefCell<Option<(f64, Vec<String>)>>,
}

impl VisualLinePreview {
    fn new(text: String, max_visual_lines: f64) -> VisualLinePreview {
        VisualLinePreview {
            text,
            max_visual_lines,
            cache: RefCell::new(None),
        }
    }
}

impl Component for VisualLinePreview {
    fn render(&self, width: f64) -> Vec<String> {
        if let Some((w, lines)) = &*self.cache.borrow()
            && *w == width
        {
            return lines.clone();
        }
        // truncateToVisualLines(text, max, width, 0, "end")
        let all = if self.text.is_empty() {
            Vec::new()
        } else {
            Text::new(&self.text, 0.0, 0.0).render(width)
        };
        let max = self.max_visual_lines as usize;
        let lines = if all.len() <= max {
            all
        } else {
            let skipped = all.len() - max;
            let t = theme::theme();
            let hint = t.fg("muted", &format!("... ({skipped} earlier lines,"))
                + &format!(
                    " {}{}",
                    key_hint("app.tools.expand", "to expand"),
                    t.fg("muted", ")")
                );
            let hint =
                utils::truncate_to_width(hint, width, Some("...".into()), None).unwrap_or_default();
            std::iter::once(hint)
                .chain(all[skipped..].iter().cloned())
                .collect()
        };
        *self.cache.borrow_mut() = Some((width, lines.clone()));
        lines
    }

    fn invalidate(&self) {
        *self.cache.borrow_mut() = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str, args: Value) -> Rc<ToolExecution> {
        theme::init_state(theme::ColorMode::Color256, None);
        let terminal = tui_rs::terminal::ProcessTerminal::new(|_| None);
        let tui = tui_rs::tui::Tui::main_screen(terminal, Some(false), None, Rc::new(|_| None));
        let paths = Rc::new(Paths {
            cwd: "/home/u/proj".into(),
            home: "/home/u".into(),
            package_dir: "/pkg".into(),
            hyperlinks: false,
        });
        let row = ToolExecution::new(name, &args, TuiRef::new(tui), paths);
        row.unwrap_or_else(|| panic!("no row for {name}"))
    }

    fn plain(lines: &[String]) -> Vec<String> {
        lines
            .iter()
            .map(|l| strip_ansi(l).trim_end().to_string())
            .collect()
    }

    /// The SGR that opens a background token.
    fn bg_open(token: &str) -> String {
        theme::theme()
            .bg(token, "\0")
            .split('\0')
            .next()
            .unwrap_or("")
            .to_string()
    }

    #[test]
    fn languages_from_paths() {
        let lang = |p: &str| get_language_from_path(p);
        assert_eq!(lang("src/main.RS").as_deref(), Some("rust"));
        assert_eq!(lang("Makefile").as_deref(), Some("makefile"));
        assert_eq!(lang("notes.txt"), None);
        assert_eq!(lang("dir.v2/"), None);
        // Object.prototype members are found too: truthy, and no highlighter knows them.
        let member = lang("x.toString");
        assert!(member.is_some());
        assert_eq!(
            super::super::messages::highlight_code("a", member.as_deref()).len(),
            1
        );
    }

    #[test]
    fn search_rows_cut_at_their_own_line_limits() {
        let output: Vec<String> = (1..=25).map(|i| format!("m{i}")).collect();
        let result = |details: Value| ToolResult {
            content: json!([{"type": "text", "text": output.join("\n")}]),
            details,
            is_error: false,
            duration_ms: None,
        };
        let grep = row(
            "grep",
            json!({"pattern": "m", "path": "/home/u/src", "glob": "*.rs", "limit": 9}),
        );
        grep.update_result(
            result(json!({"matchLimitReached": 9, "truncation": {"truncated": true}, "linesTruncated": true})),
            false,
        );
        let lines: Vec<String> = plain(&grep.render(80.0))
            .iter()
            .map(|l| l.trim().to_string())
            .collect();
        let shown: Vec<&String> = lines.iter().filter(|l| l.starts_with("m")).collect();
        assert_eq!(shown.len(), 15);
        assert!(
            lines
                .iter()
                .any(|l| l == "grep /m/ in ~/src (*.rs) limit 9")
        );
        assert!(lines.iter().any(|l| l.starts_with("... (10 more lines,")));
        assert!(
            lines
                .iter()
                .any(|l| l == "[Truncated: 9 matches limit, 50.0KB limit, some lines truncated]")
        );

        let find = row("find", json!({"pattern": "*.rs", "limit": 4}));
        find.update_result(result(json!({"resultLimitReached": 4})), false);
        let lines: Vec<String> = plain(&find.render(80.0))
            .iter()
            .map(|l| l.trim().to_string())
            .collect();
        assert_eq!(lines.iter().filter(|l| l.starts_with("m")).count(), 20);
        assert!(lines.iter().any(|l| l == "find *.rs in . (limit 4)"));
        assert!(lines.iter().any(|l| l == "[Truncated: 4 results limit]"));
    }

    #[test]
    fn rows_go_from_pending_to_success_or_error() {
        let read = row(
            "read",
            json!({"path": "/home/u/proj/a.txt", "offset": 2, "limit": 3}),
        );
        // Pending, then started: the call line on the pending background, no result.
        read.mark_execution_started();
        let lines = read.render(40.0);
        assert_eq!(plain(&lines), ["", "", " read ~/proj/a.txt:2-4", ""]);
        assert!(lines[1].starts_with(&bg_open("toolPendingBg")));
        // A collapsed success shows only the call.
        read.update_result(
            ToolResult::from_event(
                &json!({"content": [{"type": "text", "text": "x"}]}),
                false,
                Some(3.0),
            ),
            false,
        );
        let lines = read.render(40.0);
        assert_eq!(plain(&lines).len(), 4);
        assert!(lines[2].starts_with(&bg_open("toolSuccessBg")));
        // An aborted message turns a pending row into an error with its text.
        let pending = row("read", json!({"path": "b.txt"}));
        pending.update_result(ToolResult::error("Operation aborted"), false);
        let lines = pending.render(40.0);
        assert_eq!(
            plain(&lines)[2..5],
            [" read b.txt", "", " Operation aborted"]
        );
        assert!(lines[2].starts_with(&bg_open("toolErrorBg")));
        // Arguments that stream in apply at the next render.
        let streaming = row("ls", json!({}));
        streaming.update_args(&json!({"path": "src", "limit": 5}));
        assert_eq!(plain(&streaming.render(40.0))[2], " ls src (limit 5)");
    }

    #[test]
    fn bash_rows_keep_the_last_lines_and_the_duration() {
        let bash = row("bash", json!({"command": "seq 7"}));
        bash.mark_execution_started();
        let output = json!({"content": [{"type": "text", "text": "1\n2\n3\n4\n5\n6\n7\n"}]});
        bash.update_result(ToolResult::from_event(&output, false, None), true);
        assert!(
            bash.timer.borrow().interval.is_some(),
            "a partial result ticks every second"
        );
        bash.update_result(ToolResult::from_event(&output, false, Some(1250.0)), false);
        assert!(bash.timer.borrow().interval.is_none());
        let lines = plain(&bash.render(60.0));
        assert_eq!(lines[2], " $ seq 7");
        assert!(lines[4].starts_with(" ... (2 earlier lines,"), "{lines:?}");
        assert_eq!(lines[5..10], [" 3", " 4", " 5", " 6", " 7"]);
        assert_eq!(lines[11], " Took 1.3s");
    }

    #[test]
    fn line_ranges_and_durations() {
        assert_eq!(format_read_line_range(None, None), "");
        assert_eq!(format_read_line_range(Some(&json!(5)), None), ":5");
        assert_eq!(
            format_read_line_range(Some(&json!("3")), Some(&json!(2))),
            ":3-4"
        );
        assert_eq!(format_read_line_range(None, Some(&json!(10))), ":1-10");
        assert_eq!(
            format_read_line_range(Some(&json!(1)), Some(&json!(0))),
            ":1"
        );
        assert_eq!(format_read_line_range(Some(&json!("x")), None), "");
        assert_eq!(format_tool_duration(12.0), "0.0s");
        assert_eq!(format_tool_duration(1050.0), "1.1s");
        assert_eq!(format_tool_duration(90_000.0), "1m 30s");
        assert_eq!(format_tool_duration(7_384_000.0), "2h 3m 4s");
    }

    #[test]
    fn output_is_stripped_and_sanitized() {
        let result = ToolResult {
            content: json!([{"type": "text", "text": "a\x1b[31mb\x1b[0m\r\n\x07c"}, {"type": "image"}]),
            details: Value::Null,
            is_error: false,
            duration_ms: None,
        };
        assert_eq!(get_text_output(&result), "ab\nc");
        assert_eq!(strip_ansi("\x1b]8;;http://x\x07link\x1b]8;;\x07"), "link");
    }

    #[test]
    fn paths_are_shortened_and_linked() {
        assert_eq!(
            shorten_path("/home/u/proj/a.txt", "/home/u"),
            "~/proj/a.txt"
        );
        assert_eq!(shorten_path("/home/u", "/home/u"), "~");
        assert_eq!(shorten_path("/home/user2/a", "/home/u"), "/home/user2/a");
        assert_eq!(shorten_path("a.txt", "/home/u"), "a.txt");
        assert_eq!(file_url("/a b/#?%é"), "file:///a%20b/%23%3F%25%C3%A9");
        assert_eq!(relative("/a/b", "/a/b/docs/x.md"), "docs/x.md");
        assert_eq!(relative("/a/b", "/a/c"), "../c");
        // Extension tools have no ported row; every built-in one does.
        assert!(!has_renderer("my_extension_tool"));
        let builtin = ["read", "bash", "ls", "grep", "find", "write", "edit"];
        assert!(builtin.iter().all(|t| has_renderer(t)));
    }
}
