//! Interactive mode, slice 1 (ADR-017): `modes/interactive/interactive-mode.ts` from `init()` to the idle editor,
//! with `tui-renderer.ts`, `chat-viewport.ts` and `theme/theme-controller.ts`: the startup header, the managed-tool
//! warnings, the editor, the footer, the title, the double Ctrl+C exit (500 ms), SIGTERM/SIGHUP shutdown, resize,
//! and the fullscreen transcript printed on exit. Both renderers (`--tui-mode regular|fullscreen`).
//!
//! [`prepare`] decides, before the terminal is touched, whether a run is within the slice; anything else goes back
//! to the original. [`run`] then owns the process until it exits.
//!
//! Slice 2: a submitted prompt runs on the agent session (`agent`, print mode's agent loop on a worker thread), and
//! its events show as in `handleEvent`: the user message, the streamed assistant reply as Markdown, the working
//! indicator in the editor's top border, the retry countdown, and the footer's token, cost and context numbers.
//!
//! Slice 3: the tool call rows (`tools`, `ToolExecutionComponent` with the read, bash and ls renderers), the slash
//! command autocomplete (the editor's `CombinedAutocompleteProvider` with the built-in commands and `/llama`,
//! `/mcp`), and Escape aborting a running prompt (the worker's `http::Abort`).
//!
//! shortcut: slash commands themselves (all of them show the warning and keep the text), `!` bash commands,
//! prompts while the agent works (steering and follow-ups), the rows of edit, write, grep, find and extension tools
//! (a warning stands in for each call), expanding rows, Escape during a retry delay (`abortRetry`), the app actions
//! other than Ctrl+C/Ctrl+D/Escape, suspend (Ctrl+Z, SIGTSTP), extensions and sessions are later slices. Their keys
//! are consumed as the original consumes them; a prompt the slice cannot send shows a warning and stays in the
//! editor.

mod agent;
mod bash;
mod bug_report;
mod changelog;
pub mod components;
mod diff;
mod export_html;
mod git;
pub mod messages;
mod selectors;
mod session_list;
mod session_selector;
pub mod theme;
pub mod tools;
mod tree_selector;
mod trust;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::time::Instant;

use tui_rs::capabilities;
use tui_rs::components::{Spacer, TruncatedText};
use tui_rs::layout::{Basis, ScrollView, ScrollViewOptions, Scrollbar, StackEntry, VStack};
use tui_rs::markdown::Markdown;
use tui_rs::runtime::{self, Deferred};
use tui_rs::terminal::{Env, ProcessTerminal};
use tui_rs::tui::{
    Component, ComponentRef, Container, StopOptions, TerminalColors, Tui, TuiMode, TuiRef,
};

use self::components::{
    CustomEditor, DynamicBorder, ExpandableText, Footer, FooterData, ThemedText, key_display_text,
    key_hint, key_text, pi_logo_lines, raw_key_hint,
};
use self::messages::{AssistantMessage, StatusIndicator, StatusKind, UserMessage};
use self::theme::ColorMode;
use self::tools::{Paths, ToolExecution, ToolResult};
use super::config::models::Model;
use super::config::{self, AppMode, Context, Prepared};
use super::session::{Unsupported, user_message_text as user_text};

/// `APP_TITLE` and `APP_NAME` of the unbranded package.
const APP_TITLE: &str = "π";
const APP_NAME: &str = "pi";
/// What a command or prompt the Rust TUI cannot take yet shows.
const NOT_PORTED: &str =
    "Sending prompts is not ported to the Rust TUI yet (unset PI_RUST_TUI to use pi).";
/// `TERMINAL_QUERY_TIMEOUT_MS` (theme-controller.ts:25).
const TERMINAL_QUERY_TIMEOUT_MS: f64 = 100.0;

fn unsupported<T>(why: &str) -> Result<T, Unsupported> {
    Err(Unsupported(format!("interactive: {why}")))
}

/// `BUILTIN_SLASH_COMMANDS` (`core/slash-commands.ts`): name, description, argument hint.
const BUILTIN_SLASH_COMMANDS: [(&str, &str, Option<&str>); 24] = [
    ("settings", "Open settings menu", None),
    (
        "model",
        "Select model (opens selector UI)",
        Some("<provider/model>"),
    ),
    ("tree", "Navigate session tree (switch branches)", None),
    ("thinking", "Set thinking level", Some("<level>")),
    (
        "scoped-models",
        "Enable/disable models for Ctrl+P cycling",
        None,
    ),
    (
        "export",
        "Export session (HTML default, or specify path: .html/.jsonl)",
        None,
    ),
    (
        "import",
        "Import a JSONL session, preserving its ID and working directory",
        None,
    ),
    (
        "share",
        "Share session via a Radius artifact or a GitHub gist",
        None,
    ),
    (
        "bug",
        "Report a bug to the Pi developers",
        Some("<description>"),
    ),
    ("copy", "Copy last agent message to clipboard", None),
    ("name", "Set session display name", None),
    ("session", "Show session info and stats", None),
    ("changelog", "Show changelog entries", None),
    ("hotkeys", "Show all keyboard shortcuts", None),
    (
        "fork",
        "Create a new fork from a previous user message",
        None,
    ),
    (
        "clone",
        "Duplicate the current session at the current position",
        None,
    ),
    (
        "trust",
        "Save project trust decision for future sessions",
        None,
    ),
    (
        "login",
        "Configure provider authentication",
        Some("<provider>"),
    ),
    ("logout", "Remove provider authentication", None),
    ("new", "Start a new session", None),
    ("compact", "Manually compact the session context", None),
    ("resume", "Resume another session", None),
    (
        "reload",
        "Reload keybindings, extensions, skills, prompts, themes, and context files",
        None,
    ),
    ("quit", "Quit pi", None),
];

/// Everything the slice needs, decided before the terminal is touched.
pub struct Plan {
    tui_mode: TuiMode,
    version: String,
    cwd: String,
    agent_dir: PathBuf,
    env: HashMap<String, String>,
    footer: FooterData,
    /// The managed-tool statuses `ensureTool` reports, in order (`fd`, then `rg`).
    tool_warnings: Vec<String>,
    /// `ensureTool("fd")`'s path, for the autocomplete provider.
    fd_path: Option<String>,
    /// `setLastChangelogVersion(VERSION)` on a fresh install: the settings file and what it then holds.
    changelog_write: Option<(PathBuf, String)>,
    /// The settings and `models.json` files as this run read (or wrote) them: `/reload` declines other content.
    settings_text: Option<String>,
    models_text: Option<String>,
    /// `getCapabilities().hyperlinks`, for Markdown links.
    hyperlinks: bool,
    /// `getTerminalColorMode()`.
    color_mode: ColorMode,
    /// `getAvailableThinkingLevels()` of the model, for Shift+Tab, `/thinking` and its completions.
    thinking_levels: Rc<RefCell<Vec<String>>>,
    /// `getAvailableSnapshot()` at startup, for `/model`'s picker, completions and exact match.
    models: Vec<Model>,
    /// The CLI's model: `/new`, and a session that the worker opens, start with it again.
    initial_model: Model,
    /// The session's model (`/model` changes it).
    model: RefCell<Model>,
    /// `settings.modelThinkingLevels`, for the level a model switch takes.
    model_thinking_levels: serde_json::Map<String, serde_json::Value>,
    /// `getDefaultProvider()` and `getDefaultModel()`, which Ctrl+S in the model picker changes.
    default_model: RefCell<Option<(String, String)>>,
    /// `settingsManager.getDefaultThinkingLevel()` at startup (only the global settings file is read).
    default_thinking_level: Option<String>,
    /// `getPackageDir()`, for the read rows of pi's own docs.
    package_dir: String,
    /// The session as checked: the first request's auth, its header and file, and what a resumed one shows.
    session: agent::Checked,
    /// `formatResumeCommand()`'s session, printed on exit once its file exists; `/new` moves it to the new one.
    resume: RefCell<Option<Resume>>,
    /// Whether `/session`'s cache warming status is ported for the model: a model with a prompt cache lifetime is
    /// declined in `prepare`, and on anthropic-messages a reasoning request gives another reason.
    warming_inactive: bool,
    /// `FooterDataProvider`'s git paths, found once at startup.
    git: Option<git::GitPaths>,
}

/// What the slice does not run a model with, at startup and for `/model`.
pub fn unsupported_model(
    model: &Model,
    registry: &config::models::Registry,
    env: &HashMap<String, String>,
) -> Result<(), Unsupported> {
    if model.provider == "anthropic" {
        // The subscription warning needs the auth type; only plain API keys are in scope.
        let auth = registry
            .request_auth("anthropic", env)
            .map_err(Unsupported)?;
        let plain_key = auth.as_ref().is_some_and(|a| {
            a.headers.is_empty()
                && a.api_key
                    .as_deref()
                    .is_some_and(|k| !k.starts_with("sk-ant-oat"))
        });
        if !plain_key {
            return unsupported("anthropic subscription auth");
        }
    }
    // Cache warming (`core/cache-warmer.ts`) is not ported: with a prompt cache lifetime the original sends refresh
    // requests while idle, which a Rust session would silently skip.
    if model.raw.get("promptCache").is_some() {
        return unsupported("cache warming (model with a prompt cache lifetime)");
    }
    if model.provider == "kimi-coding" {
        return unsupported("subscription provider");
    }
    Ok(())
}

/// `getNextCycleIndex(currentIndex, length, direction)`: none when there is nothing else to go to.
fn next_cycle_index(current: Option<usize>, len: usize, forward: bool) -> Option<usize> {
    match (current, len) {
        (_, 0) => None,
        (None, n) => Some(if forward { 0 } else { n - 1 }),
        (Some(_), 1) => None,
        (Some(i), n) => Some(if forward {
            (i + 1) % n
        } else {
            (i + n - 1) % n
        }),
    }
}

/// `getAvailableThinkingLevels()` of a model.
fn thinking_levels(model: &Model) -> Vec<String> {
    (super::ai::supported_thinking_levels(model).into_iter())
        .map(String::from)
        .collect()
}

/// A settings field by its dotted key, making the objects on the way; `null` removes it (as `undefined` is dropped).
fn set_field(
    target: &mut serde_json::Map<String, serde_json::Value>,
    key: &str,
    value: serde_json::Value,
) {
    match key.split_once('.') {
        None if value.is_null() => {
            target.remove(key);
        }
        None => {
            target.insert(key.to_string(), value);
        }
        Some((head, rest)) => {
            let next = target.entry(head).or_insert_with(|| serde_json::json!({}));
            if !next.is_object() {
                *next = serde_json::json!({});
            }
            if let serde_json::Value::Object(map) = next {
                set_field(map, rest, value);
            }
        }
    }
}

/// A model switch the worker has yet to answer: the picker it closes (0 for none) and the command that asked (none
/// for Ctrl+P).
struct PendingModel {
    model: Model,
    thinking: String,
    persist: bool,
    token: u64,
    text: Option<String>,
}

/// Whether `name` runs from `PATH` (`spawnSync(name, ["--version"])` without ENOENT).
fn command_exists(name: &str, path: Option<&str>) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.unwrap_or_default().split(':').any(|dir| {
        let dir = if dir.is_empty() { "." } else { dir };
        std::fs::metadata(Path::new(dir).join(name))
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    })
}

/// `getToolPath(tool)`: the agent dir's `bin`, then the first system name on `PATH` (as a bare command name).
fn tool_path(
    agent_dir: &Path,
    binary: &str,
    system_names: &[&str],
    path: Option<&str>,
) -> Option<String> {
    let local = agent_dir.join("bin").join(binary);
    if local.exists() {
        return Some(local.to_string_lossy().into_owned());
    }
    system_names
        .iter()
        .find(|n| command_exists(n, path))
        .map(|n| n.to_string())
}

fn tool_path_exists(
    agent_dir: &Path,
    binary: &str,
    system_names: &[&str],
    path: Option<&str>,
) -> bool {
    tool_path(agent_dir, binary, system_names, path).is_some()
}

/// `isOfflineModeEnabled()`.
fn offline(env: &HashMap<String, String>) -> bool {
    env.get("PI_OFFLINE").is_some_and(|v| {
        v == "1" || v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("yes")
    })
}

/// Decides whether an interactive run is within slice 1, and gathers what it shows. Declines (with a reason)
/// for everything the slice does not port.
pub fn prepare(prepared: &Prepared, ctx: &Context) -> Result<Plan, Unsupported> {
    if prepared.app_mode != AppMode::Interactive {
        return unsupported("not interactive");
    }
    if !cfg!(unix) {
        return unsupported("not unix");
    }
    if !(ctx.stdin_is_tty && ctx.stdout_is_tty) {
        return unsupported("no tty");
    }
    let p = &prepared.parsed;
    let flags_in_scope = p.api_key.is_none()
        && p.system_prompt.is_none()
        && p.append_system_prompt.is_none()
        && p.models.is_none()
        && p.tools.is_none()
        && p.exclude_tools.is_none()
        && !p.no_tools
        && !p.no_builtin_tools
        && p.extensions.is_none()
        && !p.no_extensions
        && !p.no_mcp
        && !p.no_skills
        && p.skills.is_none()
        && p.prompt_templates.is_none()
        && !p.no_prompt_templates
        && p.themes.is_none()
        && p.use_theme.is_none()
        && !p.no_themes
        && !p.no_context_files
        && !p.offline
        && !p.verbose
        && p.project_trust_override.is_none()
        && p.file_args.is_empty()
        && p.unknown_flags.is_empty()
        && p.diagnostics.is_empty();
    if !flags_in_scope {
        return unsupported("flags outside the slice");
    }
    if prepared.initial_message.is_some() || !prepared.messages.is_empty() {
        return unsupported("initial prompt");
    }
    if prepared.config.runtime_error().is_some() {
        return unsupported("startup diagnostics");
    }
    let env = &ctx.env;
    let get = |k: &str| env.get(k).cloned();
    // Online startup checks (catalog refresh, version check, package updates, tool downloads) are not ported.
    if !offline(env) || get("PI_SKIP_VERSION_CHECK").is_none_or(|v| v.is_empty()) {
        return unsupported("online startup checks");
    }
    let caps = capabilities::detect(&get);
    if caps.images.is_some() {
        return unsupported("terminal with images");
    }
    // Bold, italic and the other modifiers go through chalk, which draws nothing at level 0.
    if !theme::chalk_enabled(env) {
        return unsupported("chalk colour level");
    }
    // tmux needs the hyperlink probe and the keyboard check; Apple Terminal the wordmark and the Shift+Enter fix.
    for name in ["TMUX", "STY", "ZELLIJ", "OSC7577_TOKEN"] {
        if env.contains_key(name) {
            return unsupported("multiplexer or resume token");
        }
    }
    if get("TERM_PROGRAM").as_deref() == Some("Apple_Terminal") {
        return unsupported("Apple Terminal");
    }
    let model = &prepared.model;
    unsupported_model(model, &prepared.config.registry, env)?;

    let cwd = config::resolve_path(&ctx.cwd, Path::new("."));
    // The user's skills become `/skill:<name>` commands in the autocomplete; none are loaded here.
    if get("HOME").is_some_and(|h| Path::new(&h).join(".agents/skills").exists()) {
        return unsupported("user skills (skill commands)");
    }
    let context_files = super::session::load_context_files(&cwd, &prepared.config.agent_dir)?;
    if !context_files.is_empty() {
        return unsupported("context files (loaded resources listing)");
    }

    // Settings the interactive startup reads that print mode does not: the theme and the changelog version.
    let version = config::help::package_info(&ctx.docs_dir).map_err(|d| Unsupported(d.0.into()))?;
    let settings_path = prepared.config.agent_dir.join("settings.json");
    let mut changelog_write = None;
    let read = std::fs::read_to_string(&settings_path);
    let mut settings_text = read.as_ref().ok().cloned();
    let settings: serde_json::Map<String, serde_json::Value> = match read {
        Ok(text) => serde_json::from_str(config::json::strip_bom(&text))
            .map_err(|_| Unsupported("interactive: settings.json".into()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => serde_json::Map::new(),
        Err(_) => return unsupported("settings.json unreadable"),
    };
    if settings.contains_key("theme") {
        return unsupported("theme setting");
    }
    // Settings the chat components read; only their defaults are ported.
    for key in [
        "hideThinkingBlock",
        "outputPad",
        "markdown",
        "showTerminalProgress",
    ] {
        if settings.contains_key(key) {
            return unsupported("chat display settings");
        }
    }
    match settings.get("lastChangelogVersion") {
        None => {
            // A fresh install records the version and shows no changelog.
            let mut next = settings.clone();
            next.insert(
                "lastChangelogVersion".into(),
                serde_json::Value::String(version.clone()),
            );
            let text = serde_json::to_string_pretty(&serde_json::Value::Object(next))
                .map_err(|e| Unsupported(e.to_string()))?;
            settings_text = Some(text.clone());
            changelog_write = Some((settings_path, text));
        }
        Some(serde_json::Value::String(v)) if *v == version => {}
        Some(_) => return unsupported("changelog to show"),
    }

    let tui_mode = match p.tui_mode.as_deref() {
        Some("regular") => TuiMode::Regular,
        _ => TuiMode::Fullscreen,
    };
    let path = get("PATH");
    let mut tool_warnings = Vec::new();
    let fd_path = tool_path(
        &prepared.config.agent_dir,
        "fd",
        &["fd", "fdfind"],
        path.as_deref(),
    );
    for (name, binary, system) in [
        ("fd", "fd", &["fd", "fdfind"][..]),
        ("ripgrep", "rg", &["rg"][..]),
    ] {
        if !tool_path_exists(&prepared.config.agent_dir, binary, system, path.as_deref()) {
            tool_warnings.push(format!(
                "{name} not found. Offline mode enabled, skipping download."
            ));
        }
    }
    let thinking = prepared.config.settings.thinking_level(
        prepared.thinking_level.as_deref(),
        &model.provider,
        &model.id,
    );
    let thinking = super::ai::clamp_thinking_level(model, &thinking);
    let cwd_text = cwd
        .to_str()
        .ok_or(Unsupported("interactive: path".into()))?
        .to_string();
    // The worker builds the same session; anything it would decline is declined here, before the terminal.
    let session = agent::check(prepared, ctx)?;
    for message in &session.transcript {
        let content = message["content"].as_array().into_iter().flatten();
        match message["role"].as_str() {
            Some("user") if user_text(message).starts_with("<skill name=\"") => {
                return unsupported("resumed skill invocation");
            }
            Some("assistant") => {
                for c in content.filter(|c| c["type"] == "toolCall") {
                    if !tools::has_renderer(c["name"].as_str().unwrap_or("")) {
                        return unsupported("resumed tool row");
                    }
                }
            }
            _ => {}
        }
    }
    Ok(Plan {
        tui_mode,
        version,
        cwd: cwd_text.clone(),
        agent_dir: prepared.config.agent_dir.clone(),
        env: env.clone(),
        footer: FooterData {
            cwd: cwd_text,
            home: get("HOME")
                .or_else(|| get("USERPROFILE"))
                .filter(|h| !h.is_empty()),
            model_id: RefCell::new(model.id.clone()),
            provider: RefCell::new(model.provider.clone()),
            reasoning: Cell::new(model.reasoning),
            thinking_level: RefCell::new(thinking),
            context_window: Cell::new(model.context_window),
            auto_compact: Cell::new(true),
            available_provider_count: Cell::new(agent::available_provider_count(prepared)),
            branch: RefCell::new(None),
            session_name: RefCell::new(session.session_name.clone()),
        },
        tool_warnings,
        fd_path,
        changelog_write,
        settings_text,
        models_text: std::fs::read_to_string(prepared.config.agent_dir.join("models.json")).ok(),
        hyperlinks: caps.hyperlinks,
        thinking_levels: Rc::new(RefCell::new(thinking_levels(model))),
        models: (prepared.config.registry.available().into_iter().cloned()).collect(),
        initial_model: model.clone(),
        model: RefCell::new(model.clone()),
        model_thinking_levels: prepared.config.settings.model_thinking_levels.clone(),
        default_model: RefCell::new(
            (prepared.config.settings.default_model()).map(|(p, m)| (p.to_string(), m.to_string())),
        ),
        default_thinking_level: prepared.config.settings.default_thinking_level.clone(),
        color_mode: if caps.true_color {
            ColorMode::TrueColor
        } else {
            ColorMode::Color256
        },
        package_dir: ctx
            .docs_dir
            .parent()
            .map(|d| d.to_string_lossy().into_owned())
            .unwrap_or_default(),
        resume: RefCell::new(resume_command(prepared, &session, &cwd, get("HOME"))),
        warming_inactive: model.api != "anthropic-messages",
        session,
        git: git::find_git_paths(&cwd),
    })
}

/// `InteractiveMode` with its `InteractiveThemeController`.
struct Mode {
    this: Weak<Mode>,
    plan: Plan,
    env: Rc<Env>,
    terminal: Rc<ProcessTerminal>,
    /// `this.ui`: follows `this.renderer` across `switchTuiMode`.
    ui: TuiRef,
    header_container: Rc<Container>,
    loaded_resources_container: Rc<Container>,
    chat_container: Rc<Container>,
    document_container: Rc<Container>,
    pending_messages_container: Rc<Container>,
    status_container: Rc<Container>,
    widget_container_above: Rc<Container>,
    widget_container_below: Rc<Container>,
    editor_container: Rc<Container>,
    footer_container: Rc<Container>,
    editor: Rc<CustomEditor>,
    footer: Rc<Footer>,
    fullscreen_layout_root: RefCell<Option<ComponentRef>>,
    is_initialized: Cell<bool>,
    is_shutting_down: Cell<bool>,
    last_sigint: Cell<Option<Instant>>,
    managed_tool_status_started: Cell<bool>,
    is_bash_mode: Cell<bool>,
    last_status: RefCell<Option<(ComponentRef, ComponentRef)>>,
    last_status_message: Rc<RefCell<String>>,
    signal_ids: RefCell<Vec<u64>>,
    theme_change_callback: Cell<bool>,
    // InteractiveThemeController
    auto_sync: Cell<bool>,
    terminal_colors: RefCell<Option<TerminalColors>>,
    color_query: RefCell<Deferred<()>>,
    scheme_listener: Cell<Option<u64>>,
    // The agent session (slice 2)
    /// The worker: its requests, abort signals, queues and `!` commands.
    agent: RefCell<Option<agent::Handle>>,
    /// `session.getSteeringMessages()` and `getFollowUpMessages()`: the queued texts, until their `message_start`.
    queued_messages: RefCell<(Vec<String>, Vec<String>)>,
    /// `pendingBashComponents`: the rows of `!` commands run while the agent worked, in the pending area until the
    /// next prompt.
    pending_bash_components: RefCell<Vec<Rc<bash::BashExecution>>>,
    /// `bashComponent`: the `!` command that is running.
    bash_component: RefCell<Option<Rc<bash::BashExecution>>>,
    /// Every `!` command's row in the chat, for `setToolsExpanded`.
    bash_rows: RefCell<Vec<Rc<bash::BashExecution>>>,
    /// A prompt runs on the worker (`session.isStreaming`, as the submit handler reads it).
    is_streaming: Cell<bool>,
    /// `activeSelectorToken`: the picker in place of the editor (0 for none), and the last token handed out.
    active_selector: Cell<u64>,
    selector_tokens: Cell<u64>,
    /// `getDefaultThinkingLevel()`, which Ctrl+S in the thinking picker changes.
    default_thinking_level: RefCell<Option<String>>,
    pending_model: RefCell<Option<PendingModel>>,
    /// `session.scopedModels` (`/scoped-models`), which Ctrl+P cycles through and `/model` opens on.
    scoped_models: RefCell<Vec<Model>>,
    /// `settings.enabledModels` as this run saved it (startup declines the setting).
    saved_enabled_models: RefCell<Option<Vec<String>>>,
    /// The reload box's selector token while `/reload` waits for the session's messages (0 for none).
    pending_reload: Cell<u64>,
    /// A `/compact` runs on the worker; Escape aborts it.
    is_compacting: Cell<bool>,
    /// The compaction summary rows in the chat, for `setToolsExpanded`.
    compaction_rows: RefCell<Vec<Rc<messages::CompactionSummary>>>,
    /// The entry `/tree` selects when it opens again after a cancelled summary prompt.
    tree_reselect: RefCell<Option<String>>,
    /// `/bug`'s summary loader in place of the editor, with its selector token.
    bug_loader: RefCell<Option<(u64, Rc<selectors::BorderedLoader>)>>,
    /// The settings file as this run last read or wrote it.
    settings_text: RefCell<Option<String>>,
    /// `mainScreenRenderState`: the regular renderer's state when it was left, for a switch back.
    main_screen_render_state: RefCell<Option<tui_rs::main_screen::MainScreen>>,
    active_status_indicator: RefCell<Option<Rc<StatusIndicator>>>,
    streaming_component: RefCell<Option<Rc<AssistantMessage>>>,
    /// `pendingTools`: the rows of calls without a final result, in insertion order.
    pending_tools: RefCell<Vec<(String, Rc<ToolExecution>)>>,
    /// Every tool row in the chat, for `setToolsExpanded`.
    tool_rows: RefCell<Vec<Rc<ToolExecution>>>,
    /// `toolOutputExpanded`.
    tool_output_expanded: Cell<bool>,
    /// `builtInHeader`, which Ctrl+O expands.
    header: RefCell<Option<Rc<ExpandableText>>>,
    tool_paths: Rc<Paths>,
}

fn as_component<T: Component + 'static>(c: &Rc<T>) -> ComponentRef {
    c.clone()
}

impl Mode {
    fn new(plan: Plan) -> Rc<Mode> {
        let env_map = plan.env.clone();
        let env: Rc<Env> = Rc::new(move |k| env_map.get(k).cloned());
        let term_env = env.clone();
        let terminal = ProcessTerminal::new(move |k| term_env(k));
        let renderer = create_interactive_tui(plan.tui_mode, &terminal, &plan.agent_dir, &env);
        let ui = TuiRef::new(renderer);
        ui.get().set_clear_on_shrink(false);
        let editor = CustomEditor::new(ui.clone(), 0.0, 5.0);
        let settings_text = plan.settings_text.clone();
        let footer = Rc::new(Footer {
            stats: RefCell::new(plan.session.stats.clone()),
            data: FooterData {
                cwd: plan.footer.cwd.clone(),
                home: plan.footer.home.clone(),
                model_id: plan.footer.model_id.clone(),
                provider: plan.footer.provider.clone(),
                reasoning: plan.footer.reasoning.clone(),
                thinking_level: RefCell::new(plan.footer.thinking_level.borrow().clone()),
                context_window: plan.footer.context_window.clone(),
                auto_compact: Cell::new(plan.footer.auto_compact.get()),
                available_provider_count: Cell::new(plan.footer.available_provider_count.get()),
                // getGitBranch() on the first render.
                branch: RefCell::new(git::resolve_branch(plan.git.as_ref())),
                session_name: plan.footer.session_name.clone(),
            },
        });
        let tool_paths = Rc::new(Paths {
            cwd: plan.cwd.clone(),
            home: plan.env.get("HOME").cloned().unwrap_or_default(),
            package_dir: plan.package_dir.clone(),
            hyperlinks: plan.hyperlinks,
        });
        let default_thinking_level = RefCell::new(plan.default_thinking_level.clone());
        let mode = Rc::new_cyclic(|this| Mode {
            this: this.clone(),
            plan,
            env,
            terminal,
            ui,
            header_container: Container::new(),
            loaded_resources_container: Container::new(),
            chat_container: Container::new(),
            document_container: Container::new(),
            pending_messages_container: Container::new(),
            status_container: Container::new(),
            widget_container_above: Container::new(),
            widget_container_below: Container::new(),
            editor_container: Container::new(),
            footer_container: Container::new(),
            editor,
            footer,
            fullscreen_layout_root: RefCell::new(None),
            is_initialized: Cell::new(false),
            is_shutting_down: Cell::new(false),
            last_sigint: Cell::new(None),
            managed_tool_status_started: Cell::new(false),
            is_bash_mode: Cell::new(false),
            last_status: RefCell::new(None),
            last_status_message: Rc::new(RefCell::new(String::new())),
            signal_ids: RefCell::new(Vec::new()),
            theme_change_callback: Cell::new(false),
            auto_sync: Cell::new(false),
            terminal_colors: RefCell::new(None),
            color_query: RefCell::new(Deferred::resolved(())),
            scheme_listener: Cell::new(None),
            agent: RefCell::new(None),
            queued_messages: RefCell::new((Vec::new(), Vec::new())),
            pending_bash_components: RefCell::new(Vec::new()),
            bash_component: RefCell::new(None),
            bash_rows: RefCell::new(Vec::new()),
            is_streaming: Cell::new(false),
            active_selector: Cell::new(0),
            selector_tokens: Cell::new(0),
            default_thinking_level,
            pending_model: RefCell::new(None),
            scoped_models: RefCell::new(Vec::new()),
            saved_enabled_models: RefCell::new(None),
            pending_reload: Cell::new(0),
            is_compacting: Cell::new(false),
            compaction_rows: RefCell::new(Vec::new()),
            tree_reselect: RefCell::new(None),
            bug_loader: RefCell::new(None),
            settings_text: RefCell::new(settings_text),
            main_screen_render_state: RefCell::new(None),
            active_status_indicator: RefCell::new(None),
            streaming_component: RefCell::new(None),
            pending_tools: RefCell::new(Vec::new()),
            tool_rows: RefCell::new(Vec::new()),
            tool_output_expanded: Cell::new(false),
            header: RefCell::new(None),
            tool_paths,
        });
        mode.document_container
            .add_child(as_component(&mode.header_container));
        mode.document_container
            .add_child(as_component(&mode.loaded_resources_container));
        mode.document_container
            .add_child(as_component(&mode.chat_container));
        mode.editor_container.add_child(as_component(&mode.editor));
        mode.footer_container.add_child(as_component(&mode.footer));
        let weak = mode.this.clone();
        *mode.editor.on_error.borrow_mut() = Some(Rc::new(move |e: String| {
            if let Some(m) = weak.upgrade() {
                m.uncaught_crash(&e);
            }
        }));
        // InteractiveThemeController's constructor: the system theme starts in grayscale.
        theme::mark_terminal_colors_pending();
        mode.set_theme();
        mode.bind_terminal_color_scheme_listener();
        mode
    }

    fn ui(&self) -> Rc<Tui> {
        self.ui.get()
    }

    fn weak(&self) -> Weak<Mode> {
        self.this.clone()
    }

    // ---- the theme controller ----

    /// `setTheme("system")`; a theme that cannot be built ends the run as an uncaught error would.
    fn set_theme(&self) {
        if let Err(e) = theme::set_system_theme() {
            self.uncaught_crash(&e);
        }
    }

    fn bind_terminal_color_scheme_listener(&self) {
        let weak = self.weak();
        let id = self.ui().on_terminal_color_scheme_change(move |scheme| {
            if let Some(m) = weak.upgrade() {
                m.apply_terminal_color_scheme_change(scheme);
            }
        });
        self.scheme_listener.set(Some(id));
    }

    fn set_auto_sync(&self, enabled: bool) {
        if self.auto_sync.get() == enabled {
            return;
        }
        self.auto_sync.set(enabled);
        self.ui().set_terminal_color_scheme_notifications(enabled);
    }

    fn disable_auto_sync(&self) {
        self.set_auto_sync(false);
    }

    /// `applyThemeName("system")`: the theme, then `notifyChanged()`.
    fn apply_theme_name(&self) {
        self.set_theme();
        if self.theme_change_callback.get() {
            // `onThemeChange` callback of init().
            self.ui().invalidate();
            self.update_editor_border_color();
            self.ui().request_render(false);
        }
        self.notify_changed();
    }

    fn notify_changed(&self) {
        self.ui().invalidate();
        self.update_editor_border_color();
    }

    /// `applyFromSettings()`: no theme setting, so the system theme, following the terminal.
    fn apply_from_settings(&self) {
        self.set_auto_sync(true);
        self.apply_theme_name();
        self.query_terminal_colors();
    }

    /// `queryTerminalColors()` with `requestTerminalColors`: apply on completion or timeout, and late replies.
    fn query_terminal_colors(&self) {
        let weak = self.weak();
        let late: Rc<dyn Fn(TerminalColors)> = Rc::new(move |colors| {
            if let Some(m) = weak.upgrade() {
                m.apply_terminal_colors(colors);
            }
        });
        let query = self
            .ui()
            .query_terminal_colors(TERMINAL_QUERY_TIMEOUT_MS, Some(late));
        let settled = Deferred::default();
        *self.color_query.borrow_mut() = settled.clone();
        let weak = self.weak();
        runtime::spawn(async move {
            let colors = query.await;
            if let Some(m) = weak.upgrade() {
                m.apply_terminal_colors(colors);
            }
            settled.resolve(());
        });
    }

    /// `applyTerminalColors(reported)`: re-renders only when they changed.
    fn apply_terminal_colors(&self, reported: TerminalColors) {
        let previous = self.terminal_colors.borrow().clone();
        let next = TerminalColors {
            foreground: reported
                .foreground
                .or(previous.as_ref().and_then(|p| p.foreground)),
            background: reported
                .background
                .or(previous.as_ref().and_then(|p| p.background)),
            palette: reported
                .palette
                .or(previous.as_ref().and_then(|p| p.palette.clone())),
        };
        if previous.as_ref() == Some(&next) {
            return;
        }
        *self.terminal_colors.borrow_mut() = Some(next.clone());
        theme::set_terminal_colors(next);
        // reapplyForTerminal: the system theme is regenerated.
        self.apply_theme_name();
        self.ui().invalidate();
        self.ui().request_render(false);
    }

    /// `applyTerminalColorSchemeChange(scheme)`.
    fn apply_terminal_color_scheme_change(&self, scheme: &str) {
        if !self.auto_sync.get() {
            return;
        }
        let previous = theme::get_terminal_theme().ok();
        theme::set_terminal_color_scheme(Some(scheme.to_string()));
        if theme::get_terminal_theme().ok() != previous {
            self.apply_theme_name();
        }
        self.query_terminal_colors();
    }

    fn rebind_tui(&self) {
        if let Some(id) = self.scheme_listener.take() {
            self.ui().off_terminal_color_scheme_change(id);
        }
        self.bind_terminal_color_scheme_listener();
        self.ui()
            .set_terminal_color_scheme_notifications(self.auto_sync.get());
    }

    // ---- interactive-mode.ts ----

    fn update_editor_border_color(&self) {
        if self.is_bash_mode.get() {
            self.editor.set_border_token("bashMode");
        } else {
            let level = self.footer.data.thinking_level.borrow().clone();
            self.editor
                .set_border_token(theme::Theme::thinking_border_token(&level));
        }
        self.ui().request_render(false);
    }

    /// `updateTerminalTitle()`.
    fn update_terminal_title(&self) {
        let base = Path::new(&self.plan.cwd)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let title = match self.footer.data.session_name.borrow().as_deref() {
            Some(name) if !name.is_empty() => format!("{APP_TITLE} - {name} - {base}"),
            _ => format!("{APP_TITLE} - {base}"),
        };
        self.ui().terminal.set_title(&title);
    }

    /// `renderWidgets()`: no extension widgets, so a spacer above the editor.
    fn render_widgets(&self) {
        self.widget_container_above.clear();
        self.widget_container_above
            .add_child(Rc::new(Spacer::new(1.0)));
        self.widget_container_below.clear();
        self.ui().request_render(false);
    }

    fn roots(&self) -> Vec<ComponentRef> {
        vec![
            as_component(&self.document_container),
            as_component(&self.pending_messages_container),
            as_component(&self.status_container),
            as_component(&self.widget_container_above),
            as_component(&self.editor_container),
            as_component(&self.widget_container_below),
            as_component(&self.footer_container),
        ]
    }

    /// `mountInteractiveTui(tui, components)`.
    fn mount(&self, tui: &Tui, components: Vec<ComponentRef>) {
        for c in components {
            tui.add_child(c);
        }
        if tui.mode() == TuiMode::Fullscreen {
            tui.set_layout_root(self.fullscreen_layout_root.borrow().clone());
        }
    }

    /// `createChatViewport(...)`: the transcript scroll view over the document, and the input dock.
    fn create_chat_viewport(&self) -> ComponentRef {
        let style = |token: &'static str| -> Rc<dyn Fn(&str) -> String> {
            Rc::new(move |text| theme::theme().fg(token, text))
        };
        let transcript = ScrollView::new(
            as_component(&self.document_container),
            ScrollViewOptions {
                follow_end: true,
                primary: true,
                scrollbar: Scrollbar::Auto,
                track_style: Some(style("scrollbarTrack")),
                thumb_style: Some(style("scrollbarThumb")),
            },
        );
        let shrinkable = |c: ComponentRef, min_size: f64| StackEntry {
            shrink: Some(1.0),
            min_size: Some(min_size),
            ..StackEntry::plain(c)
        };
        let dock = VStack::new(
            vec![
                shrinkable(as_component(&self.pending_messages_container), 0.0),
                shrinkable(as_component(&self.status_container), 0.0),
                shrinkable(as_component(&self.widget_container_above), 0.0),
                shrinkable(as_component(&self.editor_container), 3.0),
                shrinkable(as_component(&self.widget_container_below), 0.0),
                shrinkable(as_component(&self.footer_container), 0.0),
            ],
            None,
        );
        VStack::new(
            vec![
                StackEntry {
                    basis: Some(Basis::Size(0.0)),
                    grow: Some(1.0),
                    shrink: Some(1.0),
                    min_size: Some(1.0),
                    ..StackEntry::plain(transcript)
                },
                StackEntry {
                    basis: Some(Basis::Auto),
                    grow: Some(0.0),
                    shrink: Some(1.0),
                    min_size: Some(1.0),
                    ..StackEntry::plain(dock)
                },
            ],
            None,
        )
    }

    fn register_signal_handlers(&self) {
        self.unregister_signal_handlers();
        for sig in [runtime::SIGTERM, runtime::SIGHUP] {
            let weak = self.weak();
            let id = runtime::on_signal(sig, true, move || {
                if let Some(m) = weak.upgrade() {
                    let m = m.clone();
                    runtime::spawn(async move { m.shutdown(true).await });
                }
            });
            self.signal_ids.borrow_mut().push(id);
        }
    }

    fn unregister_signal_handlers(&self) {
        for id in self.signal_ids.borrow_mut().drain(..) {
            runtime::off_signal(id);
        }
    }

    /// `getChangelogForDisplay()` on a fresh install: the version is recorded, nothing is shown.
    fn record_changelog_version(&self) {
        if let Some((path, text)) = &self.plan.changelog_write
            && std::fs::write(path, text).is_err()
        {
            // shortcut: the original records the write error in the settings manager and shows it later.
        }
    }

    /// `init()`.
    async fn init(self: Rc<Self>) {
        if self.is_initialized.get() {
            return;
        }
        self.register_signal_handlers();
        self.record_changelog_version();
        self.render_widgets();
        *self.fullscreen_layout_root.borrow_mut() = Some(self.create_chat_viewport());
        self.mount(&self.ui(), self.roots());
        let weak = self.weak();
        self.editor.on_action("app.clear", move || {
            if let Some(m) = weak.upgrade() {
                m.handle_ctrl_c();
            }
        });
        let weak = self.weak();
        *self.editor.on_ctrl_d.borrow_mut() = Some(Rc::new(move || {
            if let Some(m) = weak.upgrade() {
                m.handle_ctrl_d();
            }
        }));
        let weak = self.weak();
        *self.editor.on_submit.borrow_mut() = Some(Rc::new(move |text: String| {
            if let Some(m) = weak.upgrade() {
                m.handle_startup_submit(&text);
            }
        }));
        let weak = self.weak();
        runtime::on_message(move |message| {
            if let Some(m) = weak.upgrade() {
                m.handle_agent_message(message);
            }
        });
        self.ui().set_focus(Some(as_component(&self.editor)));
        self.ui().start();
        self.is_initialized.set(true);
        // programStatus.report(): idle, sent only to terminals that answered the OSC 7501 query.
        self.ui()
            .terminal
            .set_program_status(serde_json::json!({ "state": "idle", "app": APP_NAME }));
        self.apply_from_settings();
        // The header bakes theme colours into its text: wait for the terminal's colours (DA1, or 100 ms).
        let colors = self.color_query.borrow().clone();
        colors.await;

        let version = self.plan.version.clone();
        let collapsed = move || {
            let t = theme::theme();
            let compact = [
                key_hint("app.interrupt", "interrupt"),
                raw_key_hint(
                    &format!("{}/{}", key_text("app.clear"), key_text("app.exit")),
                    "clear/exit",
                ),
                raw_key_hint("/", "commands"),
                raw_key_hint("!", "bash"),
                key_hint("app.tools.expand", "more"),
            ]
            .join(&t.fg("muted", " · "));
            let (top, bottom) = pi_logo_lines();
            let with_logo = format!(
                "{top} {}\n{bottom} {compact}",
                t.fg("dim", &format!("v{version}"))
            );
            let onboarding_compact = t.fg(
                "dim",
                &format!(
                    "Press {} to show full startup help and loaded resources.",
                    key_text("app.tools.expand")
                ),
            );
            let onboarding = t.fg(
                "dim",
                "Pi can explain its own features and look up its docs. Ask it how to use or extend Pi.",
            );
            format!("{with_logo}\n{onboarding_compact}\n\n{onboarding}")
        };
        let version = self.plan.version.clone();
        let expanded = move || {
            let t = theme::theme();
            let cycle_models = format!(
                "{}/{}",
                key_text("app.model.cycleForward"),
                key_text("app.model.cycleBackward")
            );
            let instructions = [
                key_hint("app.interrupt", "to interrupt"),
                key_hint("app.clear", "to clear"),
                raw_key_hint(&format!("{} twice", key_text("app.clear")), "to exit"),
                key_hint("app.exit", "to exit (empty)"),
                key_hint("app.suspend", "to suspend"),
                key_hint("tui.editor.deleteToLineEnd", "to delete to end"),
                key_hint("app.thinking.cycle", "to cycle thinking level"),
                raw_key_hint(&cycle_models, "to cycle models"),
                key_hint("app.model.select", "to select model"),
                key_hint("app.tools.expand", "to expand tools"),
                key_hint("app.thinking.toggle", "to expand thinking"),
                key_hint("app.editor.external", "for external editor"),
                raw_key_hint("/", "for commands"),
                raw_key_hint("!", "to run bash"),
                raw_key_hint("!!", "to run bash (no context)"),
                key_hint("app.message.followUp", "to queue follow-up"),
                key_hint("app.message.dequeue", "to edit all queued messages"),
                key_hint(
                    "app.clipboard.pasteImage",
                    "to paste files on macOS, images, or text",
                ),
                raw_key_hint("drop files", "to attach"),
            ]
            .join("\n");
            let (top, bottom) = pi_logo_lines();
            let onboarding = t.fg(
                "dim",
                "Pi can explain its own features and look up its docs. Ask it how to use or extend Pi.",
            );
            let version = t.fg("dim", &format!("v{version}"));
            format!("{top} {version}\n{bottom} {instructions}\n\n{onboarding}")
        };
        let expanded_now = self.tool_output_expanded.get();
        let header = Rc::new(ExpandableText::new(
            collapsed,
            expanded,
            expanded_now,
            1.0,
            0.0,
        ));
        *self.header.borrow_mut() = Some(header.clone());
        self.header_container.add_child(Rc::new(Spacer::new(1.0)));
        self.header_container.add_child(header);
        self.header_container.add_child(Rc::new(Spacer::new(1.0)));
        self.ui().request_render(false);

        // ensureTool("fd") and ensureTool("rg"): offline, so a missing tool is a warning.
        for warning in self.plan.tool_warnings.clone() {
            self.show_managed_tool_warning(&warning);
        }
        runtime::yield_now().await;

        self.setup_key_handlers();
        self.ui().request_render(false);
        self.rebind_current_session().await;
        self.render_initial_messages(&self.plan.session.transcript, true);
        // onThemeChange(...): theme file changes re-render (no watched theme here, but late colour replies do).
        self.theme_change_callback.set(true);
        self.watch_git_branch();
        runtime::yield_now().await;
        self.ui().render_now(false);
        // loadAllHighlightLanguages() resolves later, then the UI is invalidated and rendered once more.
        let weak = self.weak();
        runtime::set_timeout(1.0, move || {
            // A grammar that fails to load leaves the eager ones, as the original's rejected import resolves too.
            let _ = super::highlight::load_all_highlight_languages();
            if let Some(m) = weak.upgrade()
                && m.is_initialized.get()
            {
                m.ui().invalidate();
                m.ui().request_render(false);
            }
        });
    }

    /// `footerDataProvider.onBranchChange(() => ui.requestRender())`, with the provider's HEAD watcher.
    fn watch_git_branch(&self) {
        let Some(paths) = &self.plan.git else {
            return;
        };
        let stamp = Cell::new(git::head_stamp(paths));
        let weak = self.weak();
        runtime::set_interval(500.0, move || {
            let Some(m) = weak.upgrade() else { return };
            let Some(paths) = &m.plan.git else { return };
            let now = git::head_stamp(paths);
            if stamp.replace(now) == now {
                return;
            }
            let next = git::resolve_branch(Some(paths));
            if *m.footer.data.branch.borrow() != next {
                *m.footer.data.branch.borrow_mut() = next;
                m.ui().request_render(false);
            }
        });
    }

    /// `rebindCurrentSession()` with no extensions: runtime settings, the footer's provider count and the title.
    async fn rebind_current_session(&self) {
        // applyRuntimeSettings(): the defaults; the status container is cleared with clearOnShrink off.
        self.status_container.clear();
        // bindCurrentSessionExtensions(): only the built-in extensions load, and nothing to list.
        runtime::yield_now().await;
        self.setup_autocomplete_provider();
        self.loaded_resources_container.clear();
        runtime::yield_now().await;
        self.update_editor_border_color();
        self.update_terminal_title();
    }

    /// `setupAutocompleteProvider()` with `createBaseAutocompleteProvider()`: the built-in commands, then the
    /// built-in extensions' (`/llama`, `/mcp`); no prompt templates, extensions or skills are loaded.
    /// `/thinking` completes the model's levels, `/model` the available models.
    /// shortcut: the other argument completions (`/login`, `/mcp` arguments) are not ported; those prefixes show no
    /// list. `/model` completes the models available at startup.
    fn setup_autocomplete_provider(&self) {
        use tui_rs::autocomplete::{CombinedAutocompleteProvider, SlashCommand};
        let command = |name: &str, description: &str, hint: Option<&str>| SlashCommand {
            name: Some(name.into()),
            value: None,
            description: Some(description.into()),
            argument_hint: hint.map(String::from),
            get_argument_completions: None,
        };
        let mut commands: Vec<SlashCommand<'static>> = BUILTIN_SLASH_COMMANDS
            .iter()
            .map(|(name, description, hint)| command(name, description, *hint))
            .collect();
        if let Some(thinking) = commands
            .iter_mut()
            .find(|c| c.name.as_deref() == Some("thinking"))
        {
            let levels = self.plan.thinking_levels.clone();
            // createFuzzyAutocompleteItems(levels, prefix, level => level, level => ({ value: level, label: level }))
            thinking.get_argument_completions = Some(Box::new(move |prefix: &str| {
                let levels = levels.borrow();
                let texts: Vec<&str> = levels.iter().map(String::as_str).collect();
                let items: Vec<serde_json::Value> =
                    tui_rs::autocomplete::fuzzy_filter(&texts, prefix)
                        .into_iter()
                        .map(|i| serde_json::json!({"value": levels[i], "label": levels[i]}))
                        .collect();
                Ok(if items.is_empty() {
                    serde_json::Value::Null
                } else {
                    items.into()
                })
            }));
        }
        if let Some(model) = commands
            .iter_mut()
            .find(|c| c.name.as_deref() == Some("model"))
        {
            let models = self.plan.models.clone();
            // createFuzzyAutocompleteItems(models, prefix, getModelSearchText, ...): `provider/id`, shown as the id.
            model.get_argument_completions = Some(Box::new(move |prefix: &str| {
                let texts: Vec<String> = models.iter().map(selectors::model_search_text).collect();
                let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
                let items: Vec<serde_json::Value> = (tui_rs::autocomplete::fuzzy_filter(
                    &texts, prefix,
                )
                .into_iter())
                .map(|i| &models[i])
                .map(|m| {
                    let value = format!("{}/{}", m.provider, m.id);
                    serde_json::json!({"value": value, "label": m.id, "description": m.provider})
                })
                .collect();
                Ok(if items.is_empty() {
                    serde_json::Value::Null
                } else {
                    items.into()
                })
            }));
        }
        commands.push(command("llama", "Manage llama.cpp router models", None));
        commands.push(command(
            "mcp",
            "Manage MCP servers: sign in, reconnect, enable or disable, and change exposure",
            None,
        ));
        let home = self.plan.env.get("HOME").cloned().unwrap_or_default();
        self.editor
            .set_autocomplete_provider(Box::new(CombinedAutocompleteProvider {
                commands,
                base_path: self.plan.cwd.clone(),
                fd_path: self.plan.fd_path.clone(),
                home,
            }));
    }

    fn setup_key_handlers(&self) {
        let weak = self.weak();
        *self.editor.on_escape.borrow_mut() = Some(Rc::new(move || {
            let Some(m) = weak.upgrade() else { return };
            if m.is_compacting.get() {
                // session.abortCompaction()
                if let Some(agent) = m.agent.borrow().as_ref() {
                    agent.abort.abort();
                }
            } else if m.is_streaming.get() {
                m.restore_queued_messages_to_editor_and_abort();
            } else if m.bash_component.borrow().is_some() {
                // session.abortBash()
                if let Some(agent) = m.agent.borrow().as_ref() {
                    agent.bash_abort.abort();
                }
            } else if m.is_bash_mode.get() {
                m.editor.set_text("");
                m.is_bash_mode.set(false);
                m.update_editor_border_color();
            }
            // shortcut: double Escape on an empty editor opens the session tree in the original; not ported.
        }));
        let weak = self.weak();
        self.editor.on_action("app.clear", move || {
            if let Some(m) = weak.upgrade() {
                m.handle_ctrl_c();
            }
        });
        // Global debug handler on TUI (works regardless of focus)
        let weak = self.weak();
        *self.ui().on_debug.borrow_mut() = Some(Rc::new(move || {
            let Some(m) = weak.upgrade() else { return };
            // shortcut: the worker holds the messages and is busy while the agent works; say so instead.
            if m.is_streaming.get() || m.bash_component.borrow().is_some() {
                m.show_warning(NOT_PORTED);
            } else {
                m.handle_debug_command();
            }
        }));
        let weak = self.weak();
        self.editor.on_action("app.thinking.cycle", move || {
            if let Some(m) = weak.upgrade() {
                m.cycle_thinking_level();
            }
        });
        let weak = self.weak();
        self.editor.on_action("app.tools.expand", move || {
            if let Some(m) = weak.upgrade() {
                m.set_tools_expanded(!m.tool_output_expanded.get());
            }
        });
        let weak = self.weak();
        self.editor.on_action("app.message.followUp", move || {
            if let Some(m) = weak.upgrade() {
                m.handle_follow_up();
            }
        });
        let weak = self.weak();
        self.editor.on_action("app.message.dequeue", move || {
            if let Some(m) = weak.upgrade() {
                m.handle_dequeue();
            }
        });
        // shortcut: the picker needs the worker, so while it works Ctrl+L does nothing.
        let weak = self.weak();
        self.editor.on_action("app.model.select", move || {
            if let Some(m) = weak.upgrade()
                && !m.is_streaming.get()
                && m.bash_component.borrow().is_none()
            {
                m.show_model_selector("/model", None);
            }
        });
        // shortcut: the other app actions are consumed with no effect until their slices port them.
        for (action, forward) in [
            ("app.model.cycleForward", true),
            ("app.model.cycleBackward", false),
        ] {
            let weak = self.weak();
            self.editor.on_action(action, move || {
                if let Some(m) = weak.upgrade() {
                    m.cycle_model(forward);
                }
            });
        }
        for action in [
            "app.suspend",
            "app.thinking.toggle",
            "app.editor.external",
            "app.message.copy",
        ] {
            self.editor.on_action(action, || {});
        }
        *self.editor.on_paste_image.borrow_mut() = Some(Rc::new(|| {}));
        let weak = self.weak();
        *self.editor.on_change.borrow_mut() = Some(Rc::new(move |text: String| {
            let Some(m) = weak.upgrade() else { return };
            let was = m.is_bash_mode.get();
            m.is_bash_mode.set(
                text.trim_start_matches(tui_rs::utils::is_js_space)
                    .starts_with('!'),
            );
            if was != m.is_bash_mode.get() {
                m.update_editor_border_color();
            }
        }));
        self.setup_editor_submit_handler();
    }

    /// `setupEditorSubmitHandler()`: plain prompts go to the session, or to its queue while the agent works; the rest
    /// is not ported yet.
    fn setup_editor_submit_handler(&self) {
        let weak = self.weak();
        *self.editor.on_submit.borrow_mut() = Some(Rc::new(move |text: String| {
            let Some(m) = weak.upgrade() else { return };
            let text = text.trim_matches(tui_rs::utils::is_js_space).to_string();
            if text.is_empty() {
                return;
            }
            let bash = ["!!", "!"].into_iter().find_map(|p| text.strip_prefix(p));
            let is_bash =
                bash.is_some_and(|c| !c.trim_matches(tui_rs::utils::is_js_space).is_empty());
            // The built-in commands that are ported; the original takes them while the agent works too.
            if text == "/quit" {
                m.editor.set_text("");
                runtime::spawn(m.clone().shutdown(false));
                return;
            }
            if text == "/changelog" {
                m.handle_changelog_command();
                m.editor.set_text("");
                return;
            }
            if text == "/hotkeys" {
                m.handle_hotkeys_command();
                m.editor.set_text("");
                return;
            }
            if text == "/trust" {
                m.show_trust_selector();
                m.editor.set_text("");
                return;
            }
            if text == "/settings" {
                m.show_settings_selector();
                m.editor.set_text("");
                return;
            }
            if text == "/scoped-models" {
                m.editor.set_text("");
                m.show_scoped_models_selector();
                return;
            }
            if text == "/reload" {
                m.editor.set_text("");
                m.handle_reload_command();
                return;
            }
            // shortcut: these need the worker, which is busy with the run (a level or name it took would only apply
            // after the run); they warn while it works.
            if !m.is_streaming.get() && m.bash_component.borrow().is_none() {
                if text == "/thinking" || text.starts_with("/thinking ") {
                    let search = text
                        .strip_prefix("/thinking ")
                        .map(|t| t.trim_matches(tui_rs::utils::is_js_space).to_string());
                    m.editor.set_text("");
                    m.handle_thinking_command(search.as_deref());
                    return;
                }
                if text == "/model" || text.starts_with("/model ") {
                    let search = text
                        .strip_prefix("/model ")
                        .map(|t| t.trim_matches(tui_rs::utils::is_js_space).to_string());
                    m.editor.set_text("");
                    m.handle_model_command(&text, search.as_deref());
                    return;
                }
                if text == "/session" {
                    m.send_agent(agent::Request::Stats);
                    m.editor.set_text("");
                    return;
                }
                if text == "/new" {
                    m.editor.set_text("");
                    m.clear_status_indicator(None);
                    m.send_agent(agent::Request::New);
                    return;
                }
                if text == "/name" || text.starts_with("/name ") {
                    m.handle_name_command(&text);
                    m.editor.set_text("");
                    return;
                }
                if text == "/export" || text.starts_with("/export ") {
                    match get_path_command_argument(&text, "/export") {
                        Some(path) if path.ends_with(".jsonl") => m.handle_export_command(&path),
                        path => m.handle_html_export(path),
                    }
                    m.editor.set_text("");
                    return;
                }
                if text == "/bug" || text.starts_with("/bug ") {
                    let hint = text["/bug".len()..].trim_matches(tui_rs::utils::is_js_space);
                    let hint = (!hint.is_empty()).then(|| hint.to_string());
                    m.editor.set_text("");
                    m.handle_bug_command(hint);
                    return;
                }
                if text == "/fork" {
                    m.editor.set_text("");
                    m.send_agent(agent::Request::ForkMessages);
                    return;
                }
                if text == "/clone" {
                    m.editor.set_text("");
                    m.send_agent(agent::Request::Fork(None));
                    return;
                }
                if text == "/import" || text.starts_with("/import ") {
                    m.handle_import_command(&text);
                    return;
                }
                if text == "/compact" || text.starts_with("/compact ") {
                    let custom = text
                        .strip_prefix("/compact ")
                        .map(|c| c.trim_matches(tui_rs::utils::is_js_space));
                    let custom = custom.filter(|c| !c.is_empty()).map(String::from);
                    m.editor.set_text("");
                    m.clear_status_indicator(None);
                    if let Some(agent) = m.agent.borrow().as_ref() {
                        agent.abort.reset();
                    }
                    m.send_agent(agent::Request::Compact(custom));
                    return;
                }
                if text == "/tree" {
                    m.editor.set_text("");
                    m.send_agent(agent::Request::Tree);
                    return;
                }
                if text == "/resume" {
                    m.editor.set_text("");
                    m.show_session_selector();
                    return;
                }
                if text == "/logout" {
                    m.editor.set_text("");
                    m.send_agent(agent::Request::Credentials);
                    return;
                }
                if text == "/debug" {
                    m.handle_debug_command();
                    m.editor.set_text("");
                    return;
                }
            }
            // `!command` and `!!command` (excluded from the context).
            if is_bash {
                if m.bash_component.borrow().is_some() {
                    let key = key_text("app.interrupt");
                    m.show_warning(&format!(
                        "A bash command is already running. Press {key} to cancel it first."
                    ));
                    m.editor.set_text(&text);
                    return;
                }
                let excluded = text.starts_with("!!");
                let command =
                    text[if excluded { 2 } else { 1 }..].trim_matches(tui_rs::utils::is_js_space);
                m.editor.add_to_history(&text);
                m.handle_bash_command(command, excluded);
                m.is_bash_mode.set(false);
                m.update_editor_border_color();
                return;
            }
            // shortcut: the other commands (built-in, extension, templates, skills), and `/thinking`, `/session`,
            // `/new` and `/name` while the agent works or a `!` command runs, are later slices; keep the text and say
            // so.
            if text.starts_with('/') {
                m.not_ported(&text);
                return;
            }
            // If streaming, use prompt() with steer behavior
            if m.is_streaming.get() {
                m.editor.add_to_history(&text);
                m.editor.set_text("");
                m.queue_message(&text, false);
                return;
            }
            // Normal message submission: first, move any pending bash components to chat; then onInputCallback(text)
            // -> session.prompt(text). A new run gets a new AbortController, before an Escape can reach it.
            m.flush_pending_bash_components();
            if let Some(agent) = m.agent.borrow().as_ref() {
                agent.abort.reset();
            }
            let sent = m.agent.borrow().as_ref().is_some_and(|a| {
                a.requests
                    .send(agent::Request::Prompt(text.clone()))
                    .is_ok()
            });
            if !sent {
                m.not_ported(&text);
                return;
            }
            m.is_streaming.set(true);
            m.editor.add_to_history(&text);
        }));
    }

    /// A request to the session's worker; a worker that is gone has already reported why.
    fn send_agent(&self, request: agent::Request) {
        if let Some(agent) = self.agent.borrow().as_ref() {
            let _ = agent.requests.send(request);
        }
    }

    /// `handleSessionCommand()` from the worker's `session_stats`.
    /// shortcut: the cached and uncached input split, the Cost section and cache misses (sessions that report cache
    /// use or cost), a cache warming run, and grouping digits for locales other than en-US are not ported; those
    /// put `/session` back in the editor with the warning.
    fn handle_session_stats(&self, s: &serde_json::Value) {
        let n = |v: &serde_json::Value| v.as_f64().unwrap_or(0.0);
        let tokens = &s["tokens"];
        let (input, output, total) = (
            n(&tokens["input"]),
            n(&tokens["output"]),
            n(&tokens["total"]),
        );
        let (cache_read, cache_write) = (n(&tokens["cacheRead"]), n(&tokens["cacheWrite"]));
        let prompt_tokens = input + cache_read + cache_write;
        let numbers = [prompt_tokens, output, total];
        let grouped = en_us_locale(&self.plan.env) || numbers.iter().all(|x| x.abs() < 1000.0);
        let whole = numbers.iter().all(|x| x.fract() == 0.0);
        if cache_read > 0.0
            || cache_write > 0.0
            || n(&s["cost"]) > 0.0
            || !self.plan.warming_inactive
            || !grouped
            || !whole
        {
            self.not_ported("/session");
            return;
        }
        let count = |k: &str| s[k].as_u64().unwrap_or(0);
        let name = self.footer.data.session_name.borrow().clone();
        let file = s["file"].as_str().unwrap_or("In-memory").to_string();
        let id = s["id"].as_str().unwrap_or("").to_string();
        let messages = [
            count("totalMessages"),
            count("userMessages"),
            count("assistantMessages"),
        ];
        let tools = (count("toolCalls"), count("toolResults"));
        let status = if s["requested"] == true {
            "Inactive (cache lifetime unavailable)"
        } else {
            "Inactive (waiting for first request)"
        };
        let render_info = move || {
            let t = theme::theme();
            let dim = |x: &str| t.fg("dim", x);
            let mut info = format!("{}\n\n", t.bold("Session Info"));
            if let Some(name) = &name {
                info += &format!("{} {name}\n", dim("Name:"));
            }
            info += &format!("{} {file}\n", dim("File:"));
            info += &format!("{} {id}\n\n", dim("ID:"));
            info += &format!("{}\n", t.bold("Messages"));
            info += &format!("{} {}\n", dim("Total:"), messages[0]);
            info += &format!("{} {}\n", dim("User:"), messages[1]);
            info += &format!("{} {}\n", dim("Assistant:"), messages[2]);
            info += &format!(
                "{} {} calls, {} results\n\n",
                dim("Tools:"),
                tools.0,
                tools.1
            );
            info += &format!("{}\n", t.bold("Tokens"));
            info += &format!("{} {}\n", dim("Input:"), group_digits(prompt_tokens));
            info += &format!("{} {}\n", dim("Output:"), group_digits(output));
            info += &format!("{} {}\n", dim("Total:"), group_digits(total));
            info += &format!("\n{}\n", t.bold("Cache Warming"));
            // getCacheWarmingMode(): a `cacheWarming` setting is declined at startup, so the default.
            info += &format!("{} idle\n", dim("Mode:"));
            info += &format!("{} {status}\n", dim("Status:"));
            info
        };
        self.chat_container.add_child(Rc::new(Spacer::new(1.0)));
        self.chat_container
            .add_child(Rc::new(ThemedText::new(render_info, 1.0, 0.0)));
        self.ui().request_render(false);
    }

    /// `handleClearCommand()` once the worker has the new session: the old runtime's `resetExtensionUI()`, then
    /// `rebindCurrentSession({ renderBeforeBind })` with `renderCurrentSessionState()` on the empty session, the
    /// theme from settings (a new colour query), and the notice.
    fn handle_new_session(&self, message: &serde_json::Value) {
        let Some(m) = self.this.upgrade() else { return };
        let (id, file) = (
            message["id"].as_str().unwrap_or("").to_string(),
            message["file"].as_str().map(PathBuf::from),
        );
        runtime::spawn(async move {
            m.dispose_runtime();
            if let Some(resume) = m.plan.resume.borrow_mut().as_mut() {
                resume.id = id;
                resume.file = file.unwrap_or_default();
            }
            m.render_current_session_state(&[]);
            *m.footer.stats.borrow_mut() = Default::default();
            *m.footer.data.session_name.borrow_mut() = None;
            // The new runtime takes the CLI's model and (or the settings') thinking level again.
            let initial = m.plan.footer.thinking_level.borrow().clone();
            m.show_model(&m.plan.initial_model, &initial);
            m.reset_scope();
            m.ui().request_render(false);
            m.rebind_current_session().await;
            m.apply_from_settings();
            m.chat_container.add_child(Rc::new(Spacer::new(1.0)));
            m.chat_container.add_child(Rc::new(ThemedText::new(
                || theme::theme().fg("accent", "✓ New session started"),
                1.0,
                1.0,
            )));
            m.ui().request_render(false);
        });
    }

    /// `handleReloadCommand()` when nothing new is on disk: the reload box until the worker sends the session's
    /// messages back (`handle_reloaded`).
    /// shortcut: a reload that would load something new (changed settings or `models.json`, context files, skills,
    /// extensions, a project `.pi` folder) warns and keeps the session as it is; keybindings and credentials edited
    /// outside this run are not read again. Port the resource loader to reload them.
    fn handle_reload_command(&self) {
        if self.is_streaming.get() {
            self.show_warning("Wait for the current response to finish before reloading.");
            return;
        }
        // shortcut: the worker answers after the `!` command ends; the original reloads while it runs.
        if self.bash_component.borrow().is_some() || self.pending_reload.get() != 0 {
            self.not_ported("/reload");
            return;
        }
        if self.reload_loads_something_new() {
            self.show_warning(
                "Reloading changed settings or resources is not ported to the Rust TUI yet (unset PI_RUST_TUI to use pi).",
            );
            return;
        }
        self.dispose_runtime();
        let reload_box = Container::new();
        reload_box.add_child(Rc::new(DynamicBorder("border")));
        reload_box.add_child(Rc::new(Spacer::new(1.0)));
        reload_box.add_child(Rc::new(ThemedText::new(
            || {
                theme::theme().fg(
                    "muted",
                    "Reloading keybindings, extensions, skills, prompts, themes, and context files...",
                )
            },
            1.0,
            0.0,
        )));
        reload_box.add_child(Rc::new(Spacer::new(1.0)));
        reload_box.add_child(Rc::new(DynamicBorder("border")));
        let token = self.selector_tokens.get() + 1;
        self.show_selector(token, reload_box.clone(), reload_box);
        self.ui().request_render(true);
        self.pending_reload.set(token);
        self.send_agent(agent::Request::Reload);
    }

    /// Whether a reload would find what this run did not start with: the settings or `models.json` changed outside
    /// it, agent dir content besides the config files, sessions and `trust.json`, project resources, context files,
    /// or the user's skills.
    fn reload_loads_something_new(&self) -> bool {
        let agent_dir = &self.plan.agent_dir;
        let read = |name: &str| std::fs::read_to_string(agent_dir.join(name)).ok();
        let cwd = Path::new(&self.plan.cwd);
        let home = PathBuf::from(self.plan.env.get("HOME").cloned().unwrap_or_default());
        *self.settings_text.borrow() != read("settings.json")
            || self.plan.models_text != read("models.json")
            || config::check_resources(agent_dir, cwd, &home, &["trust.json"]).is_err()
            || !super::session::load_context_files(cwd, agent_dir).is_ok_and(|f| f.is_empty())
            || home.join(".agents/skills").exists()
    }

    /// The rest of `handleReloadCommand()`: the chat drawn again from the session (`rebuildChatFromMessages`), the
    /// runtime settings and theme applied again, the autocomplete rebuilt, nothing loaded to list, the notice, and
    /// the editor back.
    fn handle_reloaded(&self, message: &serde_json::Value) {
        let token = self.pending_reload.replace(0);
        let transcript = message["transcript"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        self.chat_container.clear();
        self.tool_rows.borrow_mut().clear();
        self.bash_rows.borrow_mut().clear();
        self.render_initial_messages(&transcript, false);
        // applyRuntimeSettings(): the settings are as this run left them; with clearOnShrink off the status goes.
        if !self.ui().get_clear_on_shrink() && self.active_status_indicator.borrow().is_none() {
            self.status_container.clear();
        }
        self.apply_from_settings();
        self.setup_autocomplete_provider();
        self.loaded_resources_container.clear();
        self.show_status(
            "Reloaded keybindings, extensions, skills, prompts, themes, and context files",
        );
        self.selector_done(token);
        self.ui().request_render(false);
    }

    /// `renderCurrentSessionState()`: the chat and pending rows cleared, then the session's messages.
    fn render_current_session_state(&self, transcript: &[serde_json::Value]) {
        self.loaded_resources_container.clear();
        self.chat_container.clear();
        self.tool_rows.borrow_mut().clear();
        self.bash_rows.borrow_mut().clear();
        self.pending_messages_container.clear();
        self.pending_bash_components.borrow_mut().clear();
        *self.streaming_component.borrow_mut() = None;
        self.pending_tools.borrow_mut().clear();
        self.render_initial_messages(transcript, true);
    }

    /// `handleCloneCommand()` once the worker forked (`runtimeHost.fork` and the rebind that draws the new session).
    fn handle_forked(&self, message: &serde_json::Value) {
        let Some(m) = self.this.upgrade() else { return };
        let message = message.clone();
        runtime::spawn(async move {
            m.dispose_runtime();
            if let Some(resume) = m.plan.resume.borrow_mut().as_mut() {
                resume.id = message["id"].as_str().unwrap_or("").to_string();
                resume.file = message["file"]
                    .as_str()
                    .map(PathBuf::from)
                    .unwrap_or_default();
            }
            *m.footer.stats.borrow_mut() = agent::stats_from_json(&message["stats"]);
            *m.footer.data.session_name.borrow_mut() =
                message["sessionName"].as_str().map(String::from);
            // A session the worker opens runs the CLI's model (another one is declined there).
            let level = message["thinkingLevel"].as_str().map(String::from);
            let level = level.unwrap_or_else(|| m.footer.data.thinking_level.borrow().clone());
            m.show_model(&m.plan.initial_model, &level);
            m.reset_scope();
            let transcript = message["transcript"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            m.render_current_session_state(&transcript);
            m.rebind_current_session().await;
            m.apply_from_settings();
            if let Some(path) = message["import"].as_str() {
                m.show_status(&format!("Session imported from: {path}"));
            } else if message["resume"] == true {
                m.show_status("Resumed session");
            } else if message["clone"] == true {
                m.editor.set_text("");
                m.show_status("Cloned to new session");
            } else {
                m.editor
                    .set_text(message["selectedText"].as_str().unwrap_or(""));
                m.show_status("Forked to new session");
            }
        });
    }

    /// `showUserMessageSelector()` with the worker's `getUserMessagesForForking()`.
    fn show_user_message_selector(&self, messages: &serde_json::Value) {
        let messages: Vec<(String, String)> = (messages.as_array().into_iter().flatten())
            .map(|m| {
                (
                    m["id"].as_str().unwrap_or("").into(),
                    m["text"].as_str().unwrap_or("").into(),
                )
            })
            .collect();
        if messages.is_empty() {
            self.show_status("No messages to fork from");
            return;
        }
        let token = self.selector_tokens.get() + 1;
        let (weak, weak2) = (self.weak(), self.weak());
        let selector = Rc::new(selectors::UserMessageSelector::new(
            messages,
            Rc::new(move |entry_id: String| {
                if let Some(m) = weak.upgrade() {
                    m.selector_done(token);
                    m.send_agent(agent::Request::Fork(Some(entry_id)));
                }
            }),
            Rc::new(move || {
                if let Some(m) = weak2.upgrade() {
                    m.selector_done(token);
                    m.ui().request_render(false);
                }
            }),
            None,
        ));
        let focus = selector.list.clone();
        self.show_selector(token, selector, focus);
    }

    /// `handleThinkingCommand(searchTerm)`: the picker, or the named level.
    fn handle_thinking_command(&self, search: Option<&str>) {
        let levels = self.plan.thinking_levels.borrow().clone();
        let Some(search) = search.filter(|s| !s.is_empty()) else {
            self.show_thinking_selector();
            return;
        };
        let normalized = search.to_lowercase();
        match levels.iter().find(|l| l.to_lowercase() == normalized) {
            Some(level) => self.select_thinking_level(&level.clone(), false),
            None => self.show_error(&format!(
                "Unknown thinking level \"{search}\". Available levels: {}.",
                levels.join(", ")
            )),
        }
    }

    /// `selectThinkingLevel(level, persist)`: a level the model supports, so the agent takes it as it is.
    fn select_thinking_level(&self, level: &str, persist: bool) {
        self.send_agent(agent::Request::ThinkingLevel(level.to_string()));
        if persist {
            self.set_default_thinking_level(level);
        }
        *self.footer.data.thinking_level.borrow_mut() = level.to_string();
        self.footer.invalidate();
        self.update_editor_border_color();
        let what = if persist {
            "Default thinking level"
        } else {
            "Thinking level"
        };
        self.show_status(&format!("{what}: {level}"));
    }

    /// `settingsManager.setDefaultThinkingLevel(level)`: the field set on the settings file as it is on disk.
    /// shortcut: written at once, without the original's lock and write queue; a write error is dropped (the
    /// original reports it through `drainErrors` later).
    fn set_default_thinking_level(&self, level: &str) {
        *self.default_thinking_level.borrow_mut() = Some(level.to_string());
        self.write_settings(&[("defaultThinkingLevel", level.into())]);
    }

    /// `showSettingsSelector()`: each value from the global settings file, else its default (this port runs only with
    /// the settings it reads), and from the session.
    fn show_settings_selector(&self) {
        use selectors::SettingItem;
        let text =
            std::fs::read_to_string(self.plan.agent_dir.join("settings.json")).unwrap_or_default();
        let settings: serde_json::Value =
            serde_json::from_str(config::json::strip_bom(&text)).unwrap_or_default();
        let at = |path: &str| path.split('.').fold(&settings, |v, k| &v[k]);
        let flag = |path: &str, default: bool| at(path).as_bool().unwrap_or(default).to_string();
        let one_of = |path: &str, values: &[&str], default: &str| {
            let value = at(path).as_str().filter(|v| values.contains(v));
            value.unwrap_or(default).to_string()
        };
        let env_on = |name: &str| self.plan.env.get(name).is_some_and(|v| v == "1");
        let item = |id, label, description: &str, current: String, values: &[&str]| SettingItem {
            id,
            label,
            description: description.to_string(),
            current,
            values: values.iter().map(|v| v.to_string()).collect(),
        };
        let bools = ["true", "false"];
        let modes = ["one-at-a-time", "all"];
        let wheel = at("fullscreenWheelScrollLines")
            .as_f64()
            .filter(|n| n.is_finite());
        let wheel = wheel.map(|n| n.floor().clamp(1.0, 100.0) as u64);
        let mut wheel_values: Vec<u64> = [1, 2, 3, 5, 10].into_iter().chain(wheel).collect();
        wheel_values.sort_unstable();
        wheel_values.dedup();
        let wheel_values: Vec<String> = std::iter::once("auto".to_string())
            .chain(wheel_values.iter().map(u64::to_string))
            .collect();
        let quiet = match &at("quietStartup") {
            serde_json::Value::Bool(true) => "true".to_string(),
            serde_json::Value::String(v) if v == "header" => "header".into(),
            _ => "false".into(),
        };
        let trust = match at("defaultProjectTrust").as_str() {
            Some("always") => "Always trust",
            Some("never") => "Never trust",
            _ => "Ask",
        };
        let overrides = self.plan.model_thinking_levels.len();
        let overrides = if overrides == 0 {
            "none".to_string()
        } else {
            format!("{overrides} configured")
        };
        let follow_up = key_display_text("app.message.followUp");
        let cycle = key_display_text("app.thinking.cycle");
        let copy = key_display_text("app.message.copy");
        let mut items = vec![
            item(
                "autocompact",
                "Auto-compact",
                "Automatically compact context when it gets too large",
                self.footer.data.auto_compact.get().to_string(),
                &bools,
            ),
            item(
                "auto-resize-images",
                "Auto-resize images",
                "Resize large images to 2000x2000 max for better model compatibility",
                flag("images.autoResize", true),
                &bools,
            ),
            item(
                "block-images",
                "Block images",
                "Prevent images from being sent to LLM providers",
                flag("images.blockImages", false),
                &bools,
            ),
            item(
                "skill-commands",
                "Skill commands",
                "Register skills as /skill:name commands",
                flag("enableSkillCommands", true),
                &bools,
            ),
            item(
                "show-hardware-cursor",
                "Show hardware cursor",
                "Use the terminal cursor instead of Pi's drawn cursor",
                flag("showHardwareCursor", env_on("PI_HARDWARE_CURSOR")),
                &bools,
            ),
            item(
                "editor-padding",
                "Editor padding",
                "Horizontal padding for input editor (0-3)",
                at("editorPaddingX").as_u64().unwrap_or(0).to_string(),
                &["0", "1", "2", "3"],
            ),
            item(
                "output-padding",
                "Output padding",
                "Horizontal padding for messages, tool output, and command output",
                if at("outputPad").as_u64() == Some(0) {
                    "0"
                } else {
                    "1"
                }
                .into(),
                &["0", "1"],
            ),
            item(
                "autocomplete-max-visible",
                "Autocomplete max items",
                "Max visible items in autocomplete dropdown (3-20)",
                at("autocompleteMaxVisible")
                    .as_u64()
                    .unwrap_or(5)
                    .to_string(),
                &["3", "5", "7", "10", "15", "20"],
            ),
            item(
                "clear-on-shrink",
                "Clear on shrink",
                "Clear empty rows when content shrinks (may cause flicker)",
                flag("terminal.clearOnShrink", env_on("PI_CLEAR_ON_SHRINK")),
                &bools,
            ),
            item(
                "terminal-progress",
                "Terminal progress",
                "Show OSC 9;4 progress indicators in the terminal tab bar",
                flag("terminal.showTerminalProgress", false),
                &bools,
            ),
            item(
                "steering-mode",
                "Steering mode",
                "Enter while streaming queues steering messages. 'one-at-a-time': deliver one, wait for response. 'all': deliver all at once.",
                one_of("steeringMode", &modes, "one-at-a-time"),
                &modes,
            ),
            item(
                "follow-up-mode",
                "Follow-up mode",
                &format!(
                    "{follow_up} queues follow-up messages until agent stops. 'one-at-a-time': deliver one, wait for response. 'all': deliver all at once."
                ),
                one_of("followUpMode", &modes, "one-at-a-time"),
                &modes,
            ),
            item(
                "transport",
                "Transport",
                "Preferred transport for providers that support multiple transports",
                one_of(
                    "transport",
                    &["sse", "websocket", "websocket-cached", "auto"],
                    "auto",
                ),
                &["sse", "websocket", "websocket-cached", "auto"],
            ),
            item(
                "share-destination",
                "Session share destination",
                "Where to upload sessions with /share (auto prefers Radius when authenticated, otherwise GitHub Gist)",
                one_of("sessionShareDestination", &["gist", "radius"], "auto"),
                &["auto", "gist", "radius"],
            ),
            // shortcut: shows the default; startup declines an `httpIdleTimeoutMs` setting.
            item(
                "http-idle-timeout",
                "HTTP idle timeout",
                "Maximum idle gap while waiting for HTTP headers or body chunks. Disable for local models that pause longer than five minutes.",
                "5 min".into(),
                &["30 sec", "1 min", "2 min", "5 min", "disabled"],
            ),
            item(
                "cache-warming-mode",
                "Cache warming",
                "off; streaming while the agent runs; idle also between runs while continuation stays profitable",
                one_of("cacheWarming", &["off", "streaming", "idle"], "idle"),
                &["off", "streaming", "idle"],
            ),
            item(
                "hide-thinking",
                "Hide thinking",
                "Hide thinking blocks in assistant responses",
                flag("hideThinkingBlock", false),
                &bools,
            ),
            item(
                "mermaid-rendering",
                "Mermaid diagrams",
                "Render Mermaid code blocks as Unicode diagrams",
                one_of("markdown.mermaid", &["off", "final"], "streaming"),
                &["off", "final", "streaming"],
            ),
            item(
                "collapse-changelog",
                "Collapse changelog",
                "Show condensed changelog after updates",
                flag("collapseChangelog", false),
                &bools,
            ),
            item(
                "quiet-startup",
                "Quiet startup",
                "Disable verbose printing at startup (header: keep only the startup header)",
                quiet,
                &["true", "header", "false"],
            ),
            item(
                "default-project-trust",
                "Default project trust",
                "Fallback behavior when no extension or saved trust decision decides project trust",
                trust.into(),
                &["Ask", "Always trust", "Never trust"],
            ),
            item(
                "double-escape-action",
                "Double-escape action",
                "Action when pressing Escape twice with empty editor",
                one_of("doubleEscapeAction", &["fork", "none"], "tree"),
                &["tree", "fork", "none"],
            ),
            item(
                "tree-filter-mode",
                "Tree filter mode",
                "Default filter when opening /tree",
                one_of(
                    "treeFilterMode",
                    &["no-tools", "user-only", "labeled-only", "all"],
                    "default",
                ),
                &["default", "no-tools", "user-only", "labeled-only", "all"],
            ),
            item(
                "warnings",
                "Warnings",
                "Enable or disable individual warnings",
                "configure".into(),
                &[],
            ),
            item(
                "notices",
                "Notices",
                "Notices about cache misses, cache warming, compaction costs and dropped reasoning",
                "configure".into(),
                &[],
            ),
            item(
                "model-thinking",
                "Default thinking level per model",
                &format!(
                    "Override the default thinking level for specific models. {cycle} cycles in-session."
                ),
                overrides,
                &[],
            ),
            item(
                "tui-mode",
                "TUI mode",
                "Interface layout; regular mode uses the terminal's normal scrollback",
                self.tui_mode_name().into(),
                &["regular", "fullscreen"],
            ),
            item(
                "fullscreen-exit-output",
                "Fullscreen exit output",
                "Print the transcript or only a session resume hint when exiting fullscreen mode",
                one_of("fullscreenExitOutput", &["resume-hint"], "transcript"),
                &["transcript", "resume-hint"],
            ),
            item(
                "fullscreen-scrollbar",
                "Fullscreen scrollbar",
                "Scrollbar behavior in fullscreen mode; has no effect in regular mode",
                one_of("fullscreenScrollbar", &["always", "hidden"], "auto"),
                &["auto", "always", "hidden"],
            ),
            item(
                "fullscreen-copy-on-select",
                "Fullscreen copy on select",
                &format!(
                    "Automatically copy selected text in fullscreen mode; disable to copy selections with {copy}"
                ),
                flag("fullscreenCopyOnSelect", true),
                &bools,
            ),
            item(
                "fullscreen-wheel-scroll-lines",
                "Fullscreen wheel scrolling",
                "Lines per mouse-wheel event in fullscreen mode; 'auto' speeds up fast wheel spins where the terminal does not",
                wheel.map_or("auto".into(), |n| n.to_string()),
                &[],
            ),
            item(
                "theme",
                "Theme",
                "Color theme for the interface",
                at("theme")
                    .as_str()
                    .unwrap_or(theme::SYSTEM_THEME_NAME)
                    .into(),
                &[],
            ),
        ];
        // No "Show images" or "Image width": `prepare` declines terminals with images.
        items[30].values = wheel_values;
        let token = self.selector_tokens.get() + 1;
        let (weak, weak2) = (self.weak(), self.weak());
        let view = Rc::new(selectors::SettingsView::new(
            items,
            Rc::new(move |id: &str, value: &str| {
                weak.upgrade().is_some_and(|m| m.change_setting(id, value))
            }),
            Rc::new(move || {
                if let Some(m) = weak2.upgrade() {
                    m.selector_done(token);
                    m.ui().request_render(false);
                }
            }),
        ));
        self.show_selector(token, view.clone(), view);
    }

    fn tui_mode_name(&self) -> &'static str {
        match self.ui().mode() {
            TuiMode::Regular => "regular",
            TuiMode::Fullscreen => "fullscreen",
        }
    }

    /// The settings view's `onChange(id, value)`: the setting saved and applied. A change this port does not apply
    /// keeps the old value and says so.
    fn change_setting(&self, id: &str, value: &str) -> bool {
        let on = value == "true";
        let write = |key: &str, v: serde_json::Value| self.write_settings(&[(key, v)]);
        match id {
            // Read at the next startup, or by commands this port does not run yet.
            "auto-resize-images" => write("images.autoResize", on.into()),
            "block-images" => write("images.blockImages", on.into()),
            "skill-commands" => write("enableSkillCommands", on.into()),
            "transport" => write("transport", value.into()),
            "share-destination" => write("sessionShareDestination", value.into()),
            "collapse-changelog" => write("collapseChangelog", on.into()),
            "quiet-startup" => write(
                "quietStartup",
                if value == "header" {
                    value.into()
                } else {
                    on.into()
                },
            ),
            "default-project-trust" => write(
                "defaultProjectTrust",
                match value {
                    "Always trust" => "always",
                    "Never trust" => "never",
                    _ => "ask",
                }
                .into(),
            ),
            "tree-filter-mode" => write("treeFilterMode", value.into()),
            "double-escape-action" => write("doubleEscapeAction", value.into()),
            "autocompact" => {
                // shortcut: automatic compaction is not ported, so only the setting and the footer change.
                write("compaction.enabled", on.into());
                self.footer.data.auto_compact.set(on);
            }
            "steering-mode" | "follow-up-mode" => {
                let steering = id == "steering-mode";
                write(
                    if steering {
                        "steeringMode"
                    } else {
                        "followUpMode"
                    },
                    value.into(),
                );
                if let Some(agent) = self.agent.borrow().as_ref() {
                    let mut queue = agent.queue.lock().unwrap_or_else(|e| e.into_inner());
                    *if steering {
                        &mut queue.steering_all
                    } else {
                        &mut queue.follow_up_all
                    } = value == "all";
                }
            }
            "show-hardware-cursor" => {
                write("showHardwareCursor", on.into());
                self.ui().set_show_hardware_cursor(on);
            }
            "editor-padding" => {
                let padding = value.parse::<f64>().unwrap_or(0.0);
                write("editorPaddingX", (padding as u64).into());
                self.editor.set_padding_x(padding);
            }
            "clear-on-shrink" => {
                write("terminal.clearOnShrink", on.into());
                self.ui().set_clear_on_shrink(on);
                if !on && self.active_status_indicator.borrow().is_none() {
                    self.status_container.clear();
                }
            }
            "tui-mode" => {
                let mode = if value == "regular" {
                    TuiMode::Regular
                } else {
                    TuiMode::Fullscreen
                };
                self.switch_tui_mode(mode, true);
                write("tuiMode", value.into());
                if self.active_status_indicator.borrow().is_none() {
                    self.status_container.clear();
                }
                self.show_status(&format!("TUI mode: {value}"));
            }
            // shortcut: the other settings (and the submenus) change what this port renders or sends.
            _ => {
                self.show_warning(
                    "Changing this setting is not ported to the Rust TUI yet (unset PI_RUST_TUI to use pi).",
                );
                return false;
            }
        }
        true
    }

    /// Fields set on the global settings file as it is on disk (new keys last, as on a JS object); a dotted key sets
    /// a field of a nested object.
    fn write_settings(&self, fields: &[(&str, serde_json::Value)]) {
        let path = self.plan.agent_dir.join("settings.json");
        let current = std::fs::read_to_string(&path).ok();
        let mut settings: serde_json::Map<String, serde_json::Value> = current
            .as_deref()
            .and_then(|t| serde_json::from_str(config::json::strip_bom(t)).ok())
            .unwrap_or_default();
        for (key, value) in fields {
            set_field(&mut settings, key, value.clone());
        }
        if let Ok(text) = serde_json::to_string_pretty(&serde_json::Value::Object(settings))
            && std::fs::write(&path, &text).is_ok()
        {
            *self.settings_text.borrow_mut() = Some(text);
        }
    }

    /// `showThinkingSelector()`.
    fn show_thinking_selector(&self) {
        let token = self.selector_tokens.get() + 1;
        let weak = self.weak();
        let done = move || {
            if let Some(m) = weak.upgrade() {
                m.selector_done(token);
            }
        };
        let (pick, save, cancel) = (done.clone(), done.clone(), done);
        let weak = self.weak();
        let weak2 = self.weak();
        let weak3 = self.weak();
        let current = self.footer.data.thinking_level.borrow().clone();
        let default = self.default_thinking_level.borrow().clone();
        let selector = selectors::ThinkingSelector::new(
            &current,
            &self.plan.thinking_levels.borrow(),
            Rc::new(move |level: String| {
                if let Some(m) = weak.upgrade() {
                    m.select_thinking_level(&level, false);
                }
                pick();
            }),
            Rc::new(move || {
                cancel();
                if let Some(m) = weak3.upgrade() {
                    m.ui().request_render(false);
                }
            }),
            Rc::new(move |level: String| {
                if let Some(m) = weak2.upgrade() {
                    m.select_thinking_level(&level, true);
                }
                save();
            }),
            default.as_deref().unwrap_or("medium"),
        );
        self.show_selector(token, selector.clone(), selector);
    }

    /// `showTrustSelector()`: the saved decision for the cwd, saved again in the agent dir's `trust.json`.
    /// The session is always trusted here: `prepare` declines a project with resources that need trust.
    fn show_trust_selector(&self) {
        let (cwd, agent_dir) = (self.plan.cwd.clone(), self.plan.agent_dir.clone());
        // shortcut: the original lets a read error escape; it is shown instead.
        let saved = match trust::get_entry(&agent_dir, &cwd) {
            Ok(saved) => saved,
            Err(error) => return self.show_error(&error),
        };
        let token = self.selector_tokens.get() + 1;
        let (weak, weak2) = (self.weak(), self.weak());
        let selector = Rc::new(selectors::TrustSelector::new(
            &cwd,
            trust::trust_options(&cwd),
            saved,
            true,
            Rc::new(move |option: &trust::TrustOption| {
                let Some(m) = weak.upgrade() else { return };
                let saved = trust::set_many(&m.plan.agent_dir, &option.updates);
                m.selector_done(token);
                match saved {
                    Ok(()) => m.show_status(&format!(
                        "Saved trust decision: {}. Restart {APP_NAME} for this to take effect.",
                        if option.trusted {
                            "trusted"
                        } else {
                            "untrusted"
                        }
                    )),
                    Err(error) => m.show_error(&error),
                }
            }),
            Rc::new(move || {
                if let Some(m) = weak2.upgrade() {
                    m.selector_done(token);
                    m.ui().request_render(false);
                }
            }),
        ));
        self.show_selector(token, selector.clone(), selector);
    }

    /// `handleModelCommand(searchTerm)`: an exact `provider/id` or id switches at once, anything else opens the
    /// picker searching for it.
    fn handle_model_command(&self, text: &str, search: Option<&str>) {
        use config::resolve::{
            ReferenceRequest, ReferenceResult, ThinkingSuffix, resolve_model_reference,
        };
        let Some(search) = search.filter(|s| !s.is_empty()) else {
            return self.show_model_selector(text, None);
        };
        let request = ReferenceRequest {
            text: search,
            provider: None,
            thinking_suffix: ThinkingSuffix::None,
            fuzzy: false,
        };
        let models: Vec<&Model> = self.plan.models.iter().collect();
        match resolve_model_reference(&request, &models, &|_| true) {
            Ok(ReferenceResult::Resolved { model, .. }) => {
                self.select_model(model.clone(), false, 0, Some(text))
            }
            Ok(_) => {
                // The refresh finds nothing new here (see `ModelSelector`).
                self.show_status("Refreshing model catalogs…");
                self.show_model_selector(text, Some(search));
            }
            Err(_) => self.not_ported(text),
        }
    }

    /// `showModelSelector(initialSearchInput)`.
    fn show_model_selector(&self, text: &str, search: Option<&str>) {
        let token = self.selector_tokens.get() + 1;
        let (weak, weak2, text) = (self.weak(), self.weak(), text.to_string());
        let current = self.plan.model.borrow().clone();
        let selector = selectors::ModelSelector::new(
            self.plan.models.clone(),
            self.scoped_models.borrow().clone(),
            (current.provider, current.id),
            self.plan.default_model.borrow().clone(),
            search,
            Rc::new(move |model: &Model, persist: bool| {
                if let Some(m) = weak.upgrade() {
                    m.select_model(model.clone(), persist, token, Some(&text));
                }
            }),
            Rc::new(move || {
                if let Some(m) = weak2.upgrade() {
                    m.selector_done(token);
                    m.ui().request_render(false);
                }
            }),
        );
        self.show_selector(token, selector.clone(), selector);
    }

    /// `session.setModel(model, { persist })` on the worker, with `_getThinkingLevelForModelSwitch`'s level: the
    /// model's own setting, else the default, else the current level, clamped to the model.
    fn select_model(&self, model: Model, persist: bool, token: u64, text: Option<&str>) {
        let per_model = self
            .plan
            .model_thinking_levels
            .get(&format!("{}/{}", model.provider, model.id));
        let level = (per_model
            .and_then(|l| l.as_str())
            .filter(|l| !l.is_empty())
            .map(String::from))
        .or_else(|| self.default_thinking_level.borrow().clone())
        .unwrap_or_else(|| self.footer.data.thinking_level.borrow().clone());
        let thinking = super::ai::clamp_thinking_level(&model, &level);
        let (provider, id) = (model.provider.clone(), model.id.clone());
        *self.pending_model.borrow_mut() = Some(PendingModel {
            model,
            thinking: thinking.clone(),
            persist,
            token,
            text: text.map(String::from),
        });
        self.send_agent(agent::Request::SetModel {
            provider,
            id,
            thinking,
        });
    }

    /// The worker's answer to [`Mode::select_model`]: the picker closes, then the footer, thinking levels and editor
    /// border follow the model, the default is saved with Ctrl+S, and the status says which.
    fn handle_model_reply(&self, message: &serde_json::Value) {
        let Some(pending) = self.pending_model.borrow_mut().take() else {
            return;
        };
        if pending.token != 0 {
            self.selector_done(pending.token);
        }
        match message["type"].as_str() {
            Some("model_set") => {
                let model = pending.model;
                self.show_model(&model, &pending.thinking);
                if pending.persist {
                    *self.plan.default_model.borrow_mut() =
                        Some((model.provider.clone(), model.id.clone()));
                    self.write_settings(&[
                        ("defaultProvider", model.provider.clone().into()),
                        ("defaultModel", model.id.clone().into()),
                    ]);
                    self.add_persisted_default_to_scope(&model);
                    self.show_status(&format!("Default model: {}/{}", model.provider, model.id));
                } else if pending.text.is_some() {
                    self.show_status(&format!("Model: {}", model.id));
                } else {
                    let thinking = if model.reasoning && pending.thinking != "off" {
                        format!(" (thinking: {})", pending.thinking)
                    } else {
                        String::new()
                    };
                    let name = model.name.clone().filter(|n| !n.is_empty());
                    let name = name.unwrap_or_else(|| model.id.clone());
                    self.show_status(&format!("Switched to {name}{thinking}"));
                }
            }
            Some("model_failed") => self.show_error(message["error"].as_str().unwrap_or("")),
            _ => match &pending.text {
                Some(text) => self.not_ported(text),
                None => self.show_warning(NOT_PORTED),
            },
        }
    }

    /// `cycleModel(direction)`: the next model of the session's scope, or of the available models.
    /// shortcut: while the agent works or a `!` command runs the worker is busy, and the keys do nothing.
    fn cycle_model(&self, forward: bool) {
        if self.is_streaming.get()
            || self.bash_component.borrow().is_some()
            || self.pending_model.borrow().is_some()
        {
            return;
        }
        let scoped = self.scoped_models.borrow().clone();
        let in_scope = !scoped.is_empty();
        let models = if in_scope {
            scoped
        } else {
            self.plan.models.clone()
        };
        let current = self.plan.model.borrow().clone();
        let index =
            (models.iter()).position(|m| m.provider == current.provider && m.id == current.id);
        let Some(next) = next_cycle_index(index, models.len(), forward) else {
            return self.show_status(if in_scope {
                "Only one model in scope"
            } else {
                "Only one model available"
            });
        };
        self.select_model(models[next].clone(), false, 0, None);
    }

    /// `updateAvailableProviderCount()`: the providers of the scope, or of the available models.
    /// shortcut: the available models are those at startup (after `/logout` the worker's count is replaced here).
    fn update_available_provider_count(&self) {
        let scoped = self.scoped_models.borrow();
        let models = if scoped.is_empty() {
            &self.plan.models
        } else {
            &*scoped
        };
        let mut providers: Vec<&str> = models.iter().map(|m| m.provider.as_str()).collect();
        providers.sort_unstable();
        providers.dedup();
        self.footer
            .data
            .available_provider_count
            .set(providers.len());
        self.footer.invalidate();
    }

    /// The available models of `provider/id`s, in their order.
    fn models_of(&self, ids: &[String]) -> Vec<Model> {
        let mut models: Vec<Model> = Vec::new();
        for id in ids {
            let model =
                (self.plan.models.iter()).find(|m| format!("{}/{}", m.provider, m.id) == *id);
            if let Some(model) = model.filter(|m| !models.contains(m)) {
                models.push(model.clone());
            }
        }
        models
    }

    /// A new session's scoped models: the saved `enabledModels` again (the runtime factory resolves them).
    fn reset_scope(&self) {
        let saved = self
            .saved_enabled_models
            .borrow()
            .clone()
            .unwrap_or_default();
        *self.scoped_models.borrow_mut() = self.models_of(&saved);
        self.update_available_provider_count();
    }

    /// `_addPersistedDefaultToNonEmptyScope(model)`: a saved default joins a scope, and the saved one too.
    fn add_persisted_default_to_scope(&self, model: &Model) {
        let mut scoped = self.scoped_models.borrow_mut();
        if scoped.is_empty() || scoped.contains(model) {
            return;
        }
        scoped.push(model.clone());
        drop(scoped);
        let reference = format!("{}/{}", model.provider, model.id);
        let saved = self
            .saved_enabled_models
            .borrow()
            .clone()
            .unwrap_or_default();
        if saved.is_empty()
            || saved
                .iter()
                .any(|p| p.to_lowercase() == reference.to_lowercase())
        {
            return;
        }
        let saved = [saved, vec![reference]].concat();
        self.write_settings(&[("enabledModels", saved.clone().into())]);
        *self.saved_enabled_models.borrow_mut() = Some(saved);
    }

    /// `showModelsSelector()`: the session's scope, else the saved `enabledModels` (none: all enabled). Each change
    /// sets the session's scoped models; Ctrl+S saves the selection.
    /// shortcut: saved models that are not available are left out (no `[unavailable]` rows).
    fn show_scoped_models_selector(&self) {
        let token = self.selector_tokens.get() + 1;
        let all = self.plan.models.clone();
        let ids = |models: &[Model]| -> Vec<String> {
            models
                .iter()
                .map(|m| format!("{}/{}", m.provider, m.id))
                .collect()
        };
        let available = ids(&all);
        let scoped = ids(&self.scoped_models.borrow());
        let saved = self
            .saved_enabled_models
            .borrow()
            .clone()
            .filter(|s| !s.is_empty());
        let enabled = if scoped.is_empty() {
            saved.map(|s| s.into_iter().filter(|id| available.contains(id)).collect())
        } else {
            Some(scoped)
        };
        // The refresh that follows applies a configured selection to the session.
        if let Some(enabled) = &enabled {
            self.set_scope(Some(enabled), &available);
        }
        let (weak, weak2, weak3) = (self.weak(), self.weak(), self.weak());
        let available2 = available.clone();
        let selector = selectors::ScopedModelsSelector::new(
            all,
            enabled,
            Rc::new(move |enabled: selectors::EnabledIds| {
                if let Some(m) = weak.upgrade() {
                    m.set_scope(enabled.as_deref(), &available);
                }
            }),
            Rc::new(move |enabled: selectors::EnabledIds| {
                let Some(m) = weak2.upgrade() else { return };
                let all_enabled = enabled.as_ref().is_some_and(|e| {
                    e.len() == available2.len() && e.iter().all(|id| available2.contains(id))
                });
                let patterns = enabled.filter(|_| !all_enabled);
                let value = patterns.clone().map_or(serde_json::Value::Null, Into::into);
                m.write_settings(&[("enabledModels", value)]);
                *m.saved_enabled_models.borrow_mut() = patterns;
                m.show_status("Model selection saved to settings");
            }),
            Rc::new(move || {
                if let Some(m) = weak3.upgrade() {
                    m.selector_done(token);
                    m.ui().request_render(false);
                }
            }),
        );
        self.show_selector(token, selector.clone(), selector);
    }

    /// `compaction_start`: the indicator in the editor border; Escape aborts the summary request.
    fn handle_compaction_start(&self) {
        self.is_compacting.set(true);
        let editor = Rc::downgrade(&self.editor);
        let color: Rc<dyn Fn(&str) -> String> = Rc::new(move |text| {
            editor
                .upgrade()
                .map_or_else(|| text.to_string(), |e| e.border_color(text))
        });
        self.show_status_indicator(StatusIndicator::compaction(self.ui.clone(), color));
        self.ui().request_render(false);
    }

    /// `compaction_end`: the chat drawn again from the kept entries with the summary below them, or the error.
    fn handle_compaction_end(&self, message: &serde_json::Value) {
        self.is_compacting.set(false);
        self.clear_status_indicator(Some(StatusKind::Compaction));
        if message["aborted"] == true {
            self.show_error("Compaction cancelled");
        } else if let Some(summary) = message["summary"].as_str() {
            let transcript = message["transcript"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            self.chat_container.clear();
            self.tool_rows.borrow_mut().clear();
            self.bash_rows.borrow_mut().clear();
            self.render_initial_messages(&transcript, false);
            let tokens = group_digits(message["tokensBefore"].as_f64().unwrap_or(0.0));
            let expanded = self.tool_output_expanded.get();
            let row =
                messages::CompactionSummary::new(summary, tokens, self.plan.hyperlinks, expanded);
            self.compaction_rows.borrow_mut().push(row.clone());
            self.chat_container.add_child(Rc::new(Spacer::new(1.0)));
            self.chat_container.add_child(row);
            *self.footer.stats.borrow_mut() = agent::stats_from_json(&message["stats"]);
            self.footer.invalidate();
        } else if let Some(error) = message["error"].as_str() {
            self.show_error(error);
        }
        self.ui().request_render(false);
    }

    /// `showTreeSelector(initialSelectedId)` over the worker's entries; the entry to select again comes from a
    /// summary prompt that was cancelled.
    fn show_tree_selector(&self, message: &serde_json::Value) {
        let entries = message["entries"].as_array().cloned().unwrap_or_default();
        let leaf = message["leaf"].as_str().map(String::from);
        let initial = self.tree_reselect.borrow_mut().take();
        if entries.is_empty() {
            return self.show_status("No entries in session");
        }
        let settings = std::fs::read_to_string(self.plan.agent_dir.join("settings.json")).ok();
        let settings: serde_json::Value = settings
            .and_then(|t| serde_json::from_str(config::json::strip_bom(&t)).ok())
            .unwrap_or_default();
        let mode = tree_selector::FilterMode::parse(settings["treeFilterMode"].as_str());
        let token = self.selector_tokens.get() + 1;
        let (weak, weak2, weak3, weak4) = (self.weak(), self.weak(), self.weak(), self.weak());
        let current = leaf.clone();
        let selector = tree_selector::TreeSelector::new(
            entries,
            leaf,
            self.ui().terminal.rows(),
            initial,
            mode,
            self.plan.footer.home.clone().unwrap_or_default(),
            Rc::new(move |id: String| {
                let Some(m) = weak.upgrade() else { return };
                m.selector_done(token);
                if current.as_deref() == Some(id.as_str()) {
                    return m.show_status("Already at this point");
                }
                m.ask_branch_summary(id);
            }),
            Rc::new(move || {
                if let Some(m) = weak2.upgrade() {
                    m.selector_done(token);
                    m.ui().request_render(false);
                }
            }),
            Rc::new(move |id: String, label: Option<String>| {
                if let Some(m) = weak3.upgrade() {
                    m.send_agent(agent::Request::Label { id, label });
                    m.ui().request_render(false);
                }
            }),
            // shortcut: the copy writes the system clipboard (`copyToClipboard`), which is not ported.
            Rc::new(move |text: Option<String>| {
                if let Some(m) = weak4.upgrade() {
                    match text {
                        None => m.show_error("Selected entry has no text to copy"),
                        Some(_) => m.show_warning(NOT_PORTED),
                    }
                }
            }),
        );
        self.show_selector(token, selector.clone(), selector);
    }

    /// The rest of `showTreeSelector`'s `onSelect`: whether to summarize the branch left, then the navigation.
    /// shortcut: a summary (`generateBranchSummary` and its `branch_summary` entry) is not ported and warns; the
    /// `branchSummary.skipPrompt` setting declines at startup.
    fn ask_branch_summary(&self, id: String) {
        let weak = self.weak();
        let options = ["No summary", "Summarize", "Summarize with custom prompt"]
            .map(String::from)
            .to_vec();
        self.show_extension_selector(
            "Summarize branch?",
            options,
            Rc::new(move |choice: Option<String>| {
                let Some(m) = weak.upgrade() else { return };
                match choice.as_deref() {
                    None => {
                        *m.tree_reselect.borrow_mut() = Some(id.clone());
                        m.send_agent(agent::Request::Tree);
                    }
                    Some("No summary") => m.send_agent(agent::Request::Navigate(id.clone())),
                    Some(_) => m.show_warning(
                        "Branch summaries are not ported to the Rust TUI yet (unset PI_RUST_TUI to use pi).",
                    ),
                }
            }),
        );
    }

    /// The end of a tree navigation: the chat drawn again from the new branch, a re-edited user message in an empty
    /// editor, and the notice.
    fn handle_navigated(&self, message: &serde_json::Value) {
        let transcript = message["transcript"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        self.chat_container.clear();
        self.tool_rows.borrow_mut().clear();
        self.bash_rows.borrow_mut().clear();
        self.render_initial_messages(&transcript, true);
        if let Some(text) = message["editorText"].as_str()
            && self
                .editor
                .get_text()
                .trim_matches(tui_rs::utils::is_js_space)
                .is_empty()
        {
            self.editor.set_text(text);
        }
        self.show_status("Navigated to selected point");
    }

    /// `showSessionSelector()`: the sessions of this folder's session dir (or of all folders); the chosen one is
    /// resumed (`handleResumeSession`) by the worker.
    fn show_session_selector(&self) {
        let token = self.selector_tokens.get() + 1;
        let file =
            (self.plan.resume.borrow().as_ref()).map(|r| r.file.to_string_lossy().into_owned());
        let current = config::default_session_dir(&self.plan.agent_dir, Path::new(&self.plan.cwd));
        let dirs = session_selector::SessionDirs {
            current: current.unwrap_or_default(),
            all: file.is_some().then(|| self.plan.agent_dir.join("sessions")),
        };
        let (weak, weak2, weak3) = (self.weak(), self.weak(), self.weak());
        let selector = session_selector::SessionSelector::new(
            dirs,
            self.plan.footer.home.clone().unwrap_or_default(),
            file,
            Rc::new(move |path: String| {
                if let Some(m) = weak.upgrade() {
                    m.selector_done(token);
                    m.clear_status_indicator(None);
                    m.send_agent(agent::Request::Resume(path));
                }
            }),
            Rc::new(move || {
                if let Some(m) = weak2.upgrade() {
                    m.selector_done(token);
                    m.ui().request_render(false);
                }
            }),
            Rc::new(move || {
                if let Some(m) = weak3.upgrade() {
                    m.ui().request_render(false);
                }
            }),
        );
        self.show_selector(token, selector.clone(), selector);
    }

    /// `updateSessionModels(enabledIds)`: a selection with an available model, short of all of them, is the scope.
    fn set_scope(&self, enabled: Option<&[String]>, available: &[String]) {
        let enabled = enabled.filter(|e| {
            e.iter().any(|id| available.contains(id)) && !available.iter().all(|id| e.contains(id))
        });
        *self.scoped_models.borrow_mut() = enabled.map_or(Vec::new(), |e| self.models_of(e));
        self.update_available_provider_count();
        self.ui().request_render(false);
    }

    /// The footer, thinking levels and editor border for the session's model and thinking level.
    fn show_model(&self, model: &Model, thinking_level: &str) {
        let data = &self.footer.data;
        *data.model_id.borrow_mut() = model.id.clone();
        *data.provider.borrow_mut() = model.provider.clone();
        data.reasoning.set(model.reasoning);
        data.context_window.set(model.context_window);
        *data.thinking_level.borrow_mut() = thinking_level.to_string();
        *self.plan.thinking_levels.borrow_mut() = thinking_levels(model);
        *self.plan.model.borrow_mut() = model.clone();
        self.footer.invalidate();
        self.update_editor_border_color();
    }

    /// `showOAuthSelector("logout")` with the worker's stored credentials.
    fn show_logout_selector(&self, providers: &serde_json::Value) {
        let text = |p: &serde_json::Value, k: &str| p[k].as_str().unwrap_or("").to_string();
        let providers: Vec<selectors::AuthProvider> = (providers.as_array().into_iter().flatten())
            .map(|p| selectors::AuthProvider {
                id: text(p, "id"),
                name: text(p, "name"),
                auth_type: text(p, "type"),
            })
            .collect();
        if providers.is_empty() {
            return self.show_status(
                "No stored credentials to remove. /logout only removes credentials saved by /login; environment variables and models.json config are unchanged.",
            );
        }
        let token = self.selector_tokens.get() + 1;
        let (weak, weak2) = (self.weak(), self.weak());
        let selector = selectors::AuthSelector::new(
            providers,
            Rc::new(move |provider: &selectors::AuthProvider| {
                if let Some(m) = weak.upgrade() {
                    m.selector_done(token);
                    m.send_agent(agent::Request::Logout {
                        id: provider.id.clone(),
                        name: provider.name.clone(),
                        kind: provider.auth_type.clone(),
                    });
                }
            }),
            Rc::new(move || {
                if let Some(m) = weak2.upgrade() {
                    m.selector_done(token);
                    m.ui().request_render(false);
                }
            }),
        );
        self.show_selector(token, selector.clone(), selector);
    }

    /// The end of `/logout`: the footer's provider count, then what was removed.
    fn handle_logged_out(&self, message: &serde_json::Value) {
        let count = message["providerCount"].as_u64().unwrap_or(1) as usize;
        self.footer.data.available_provider_count.set(count);
        self.footer.invalidate();
        let name = message["name"].as_str().unwrap_or("");
        self.show_status(&if message["kind"] == "oauth" {
            format!("Logged out of {name}")
        } else {
            format!(
                "Removed stored API key for {name}. Environment variables and models.json config are unchanged."
            )
        });
    }

    /// `showSelector(create)`: the picker in place of the editor, with the focus.
    fn show_selector(&self, token: u64, component: ComponentRef, focus: ComponentRef) {
        self.dispose_active_selector();
        self.selector_tokens.set(token);
        self.active_selector.set(token);
        self.editor_container.clear();
        self.editor_container.add_child(component);
        self.ui().set_focus(Some(focus));
        self.ui().request_render(false);
    }

    /// `done()` of `showSelector`: the editor back, unless another picker replaced this one.
    fn selector_done(&self, token: u64) {
        if self.active_selector.get() != token {
            return;
        }
        self.active_selector.set(0);
        self.editor_container.clear();
        self.editor_container.add_child(as_component(&self.editor));
        self.ui().set_focus(Some(as_component(&self.editor)));
    }

    /// `disposeActiveSelector()`: the thinking picker has nothing to dispose.
    fn dispose_active_selector(&self) {
        self.active_selector.set(0);
    }

    /// `handleNameCommand(text)`: shows the name, or sets it (an entry the worker appends) and refreshes the
    /// footer and title as `session_info_changed` does.
    fn handle_name_command(&self, text: &str) {
        let is_space = tui_rs::utils::is_js_space;
        let name = text["/name".len()..].trim_matches(is_space).to_string();
        if name.is_empty() {
            match self.footer.data.session_name.borrow().clone() {
                Some(current) => {
                    self.chat_container.add_child(Rc::new(Spacer::new(1.0)));
                    let text = format!("Session name: {current}");
                    self.chat_container.add_child(Rc::new(ThemedText::new(
                        move || theme::theme().fg("dim", &text),
                        1.0,
                        0.0,
                    )));
                }
                None => self.show_warning("Usage: /name <name>"),
            }
            self.ui().request_render(false);
            return;
        }
        // A trimmed name with text in it stays non-empty, so getSessionName() returns it.
        let session_name = super::session::sanitize_session_name(&name);
        self.send_agent(agent::Request::Name(name.clone()));
        *self.footer.data.session_name.borrow_mut() = Some(session_name.clone());
        self.update_terminal_title();
        self.footer.invalidate();
        self.ui().request_render(false);
        if session_name != name {
            let json = |s: &str| serde_json::to_string(s).unwrap_or_default();
            self.show_warning(&format!(
                "Session name was normalized from {} to {}",
                json(&name),
                json(&session_name)
            ));
        }
        self.chat_container.add_child(Rc::new(Spacer::new(1.0)));
        let text = format!("Session name set: {session_name}");
        self.chat_container.add_child(Rc::new(ThemedText::new(
            move || theme::theme().fg("dim", &text),
            1.0,
            0.0,
        )));
        self.ui().request_render(false);
    }

    /// `handleChangelogCommand()`: every version, oldest first. `createChangelogMarkdown` runs the `changelog`
    /// Markdown transformers: the Mermaid one changes only `mermaid` code blocks, which the changelog has none of.
    /// shortcut: a changelog with a `mermaid` block would show it as code; port the transformer with diagrams.
    fn handle_changelog_command(&self) {
        let path = Path::new(&self.plan.package_dir).join("CHANGELOG.md");
        let entries = changelog::parse_changelog(&path);
        let markdown = if entries.is_empty() {
            "No changelog entries found.".to_string()
        } else {
            let shown: Vec<String> = entries
                .iter()
                .rev()
                .map(|e| changelog::normalize_changelog_links(&e.content, &e.version))
                .collect();
            shown.join("\n\n")
        };
        self.chat_container.add_child(Rc::new(Spacer::new(1.0)));
        self.chat_container
            .add_child(Rc::new(DynamicBorder("border")));
        self.chat_container.add_child(Rc::new(ThemedText::new(
            || {
                let t = theme::theme();
                t.bold(&t.fg("accent", "What's New"))
            },
            1.0,
            0.0,
        )));
        self.chat_container.add_child(Rc::new(Spacer::new(1.0)));
        self.chat_container.add_child(Rc::new(Markdown::new(
            &markdown,
            1.0,
            1.0,
            messages::markdown_theme(),
            None,
            messages::markdown_options(false, self.plan.hyperlinks),
        )));
        self.chat_container
            .add_child(Rc::new(DynamicBorder("border")));
        self.ui().request_render(false);
    }

    /// `handleHotkeysCommand()` with no extension shortcuts.
    fn handle_hotkeys_command(&self) {
        let k = components::key_display_text;
        let new_line_note = if cfg!(windows) {
            " (Ctrl+Enter on Windows Terminal)"
        } else {
            ""
        };
        let hotkeys = format!(
            "**Navigation**
| Key | Action |
|-----|--------|
| `{}` / `{}` / `{}` / `{}` | Move cursor / browse history |
| `{}` / `{}` | Move by word |
| `{}` | Start of line |
| `{}` | End of line |
| `{}` | Jump forward to character |
| `{}` | Jump backward to character |
| `{}` / `{}` | Scroll by page |

**Editing**
| Key | Action |
|-----|--------|
| `{}` | Send message |
| `{}` | New line{new_line_note} |
| `{}` | Delete word backwards |
| `{}` | Delete word forwards |
| `{}` | Delete to start of line |
| `{}` | Delete to end of line |
| `{}` | Paste the most-recently-deleted text |
| `{}` | Cycle through the deleted text after pasting |
| `{}` | Undo |

**Other**
| Key | Action |
|-----|--------|
| `{}` | Path completion / accept autocomplete |
| `{}` | Cancel autocomplete |
| `{}` | Abort streaming or running bash command |
| `{}` | Clear editor (first) / exit (second) |
| `{}` | Exit (when editor is empty) |
| `{}` | Suspend to background |
| `{}` | Cycle thinking level |
| `{}` / `{}` | Cycle models |
| `{}` | Open model selector |
| `{}` | Toggle tool output expansion |
| `{}` | Toggle thinking block visibility |
| `{}` | Edit message in external editor |
| `{}` | Copy selection or last assistant message |
| `{}` | Queue follow-up message |
| `{}` | Restore queued messages |
| `{}` | Paste files on macOS, images, or text from clipboard |
| `/` | Slash commands |
| `!` | Run bash command |
| `!!` | Run bash command (excluded from context) |",
            k("tui.editor.cursorUp"),
            k("tui.editor.cursorDown"),
            k("tui.editor.cursorLeft"),
            k("tui.editor.cursorRight"),
            k("tui.editor.cursorWordLeft"),
            k("tui.editor.cursorWordRight"),
            k("tui.editor.cursorLineStart"),
            k("tui.editor.cursorLineEnd"),
            k("tui.editor.jumpForward"),
            k("tui.editor.jumpBackward"),
            k("tui.editor.pageUp"),
            k("tui.editor.pageDown"),
            k("tui.input.submit"),
            k("tui.input.newLine"),
            k("tui.editor.deleteWordBackward"),
            k("tui.editor.deleteWordForward"),
            k("tui.editor.deleteToLineStart"),
            k("tui.editor.deleteToLineEnd"),
            k("tui.editor.yank"),
            k("tui.editor.yankPop"),
            k("tui.editor.undo"),
            k("tui.input.tab"),
            k("tui.select.cancel"),
            k("app.interrupt"),
            k("app.clear"),
            k("app.exit"),
            k("app.suspend"),
            k("app.thinking.cycle"),
            k("app.model.cycleForward"),
            k("app.model.cycleBackward"),
            k("app.model.select"),
            k("app.tools.expand"),
            k("app.thinking.toggle"),
            k("app.editor.external"),
            k("app.message.copy"),
            k("app.message.followUp"),
            k("app.message.dequeue"),
            k("app.clipboard.pasteImage"),
        );
        self.chat_container.add_child(Rc::new(Spacer::new(1.0)));
        self.chat_container
            .add_child(Rc::new(DynamicBorder("border")));
        self.chat_container.add_child(Rc::new(ThemedText::new(
            || {
                let t = theme::theme();
                t.bold(&t.fg("accent", "Keyboard Shortcuts"))
            },
            1.0,
            0.0,
        )));
        self.chat_container.add_child(Rc::new(Spacer::new(1.0)));
        self.chat_container.add_child(Rc::new(Markdown::new(
            &hotkeys,
            1.0,
            1.0,
            messages::markdown_theme(),
            None,
            messages::markdown_options(false, self.plan.hyperlinks),
        )));
        self.chat_container
            .add_child(Rc::new(DynamicBorder("border")));
        self.ui().request_render(false);
    }

    /// Escape while the agent works: `restoreQueuedMessagesToEditor({ abort: true })`.
    fn restore_queued_messages_to_editor_and_abort(&self) {
        // shortcut: during a retry delay the original's Escape is `abortRetry()`, which is not ported; it does nothing.
        let retrying = self
            .active_status_indicator
            .borrow()
            .as_ref()
            .is_some_and(|i| i.kind == StatusKind::Retry);
        if retrying {
            return;
        }
        self.restore_queued_messages_to_editor(true);
    }

    /// `restoreQueuedMessagesToEditor({ abort })`: every queued message back in the editor, before its text.
    fn restore_queued_messages_to_editor(&self, abort: bool) -> usize {
        // clearAllQueues(): the session's texts and the agent's queues.
        let (steering, follow_up) = std::mem::take(&mut *self.queued_messages.borrow_mut());
        if let Some(agent) = self.agent.borrow().as_ref() {
            let mut queue = agent.queue.lock().unwrap_or_else(|e| e.into_inner());
            queue.steering.clear();
            queue.follow_up.clear();
        }
        let all: Vec<String> = steering.into_iter().chain(follow_up).collect();
        if !all.is_empty() {
            let current = self.editor.get_expanded_text();
            let queued = all.join("\n\n");
            let combined: Vec<&str> = [queued.as_str(), current.as_str()]
                .into_iter()
                .filter(|t| !t.trim_matches(tui_rs::utils::is_js_space).is_empty())
                .collect();
            self.editor.set_text(&combined.join("\n\n"));
        }
        self.update_pending_messages_display();
        // `void this.session.abort()`: the worker sees the signal at its next wait and ends the run as aborted.
        if abort && let Some(agent) = self.agent.borrow().as_ref() {
            agent.abort.abort();
        }
        all.len()
    }

    /// `session.prompt(text, { streamingBehavior })` while the agent works: `_queueSteer` or `_queueFollowUp`.
    fn queue_message(&self, text: &str, follow_up: bool) {
        {
            let mut queued = self.queued_messages.borrow_mut();
            let texts = if follow_up {
                &mut queued.1
            } else {
                &mut queued.0
            };
            texts.push(text.to_string());
        }
        let message = serde_json::json!({"role": "user", "content": [{"type": "text", "text": text}],
            "timestamp": super::ai::now_ms()});
        if let Some(agent) = self.agent.borrow().as_ref() {
            let mut queue = agent.queue.lock().unwrap_or_else(|e| e.into_inner());
            let messages = if follow_up {
                &mut queue.follow_up
            } else {
                &mut queue.steering
            };
            messages.push_back(message);
        }
        self.update_pending_messages_display();
        self.ui().request_render(false);
    }

    /// `handleFollowUp()` (Alt+Enter): a follow-up while the agent works, else a submit.
    fn handle_follow_up(&self) {
        let text = self.editor.get_expanded_text();
        let text = text.trim_matches(tui_rs::utils::is_js_space);
        if text.is_empty() {
            return;
        }
        if self.is_streaming.get() {
            // shortcut: extension commands and prompt templates are not ported; keep the text and say so.
            if text.starts_with('/') {
                self.not_ported(text);
                return;
            }
            self.editor.add_to_history(text);
            self.editor.set_text("");
            self.queue_message(text, true);
            return;
        }
        let submit = self.editor.on_submit.borrow().clone();
        if let Some(submit) = submit {
            self.editor.set_text("");
            submit(text.to_string());
        }
    }

    /// `handleDequeue()` (Alt+Up).
    fn handle_dequeue(&self) {
        match self.restore_queued_messages_to_editor(false) {
            0 => self.show_status("No queued messages to restore"),
            1 => self.show_status("Restored 1 queued message to editor"),
            n => self.show_status(&format!("Restored {n} queued messages to editor")),
        }
    }

    /// `updatePendingMessagesDisplay()`: the pending `!` rows, then the queued messages.
    fn update_pending_messages_display(&self) {
        let container = &self.pending_messages_container;
        container.clear();
        for row in self.pending_bash_components.borrow().iter() {
            container.add_child(row.clone());
        }
        let (steering, follow_up) = &*self.queued_messages.borrow();
        if steering.is_empty() && follow_up.is_empty() {
            return;
        }
        container.add_child(Rc::new(Spacer::new(1.0)));
        let dim = |text: &str| theme::theme().fg("dim", text);
        let lines = (steering.iter().map(|m| format!("Steering: {m}")))
            .chain(follow_up.iter().map(|m| format!("Follow-up: {m}")))
            .chain([format!(
                "↳ {} to edit all queued messages",
                key_display_text("app.message.dequeue")
            )]);
        for line in lines {
            container.add_child(Rc::new(TruncatedText::new(&dim(&line), 1.0, 0.0)));
        }
    }

    /// `flushPendingBashComponents()`: the pending `!` rows move to the chat.
    fn flush_pending_bash_components(&self) {
        for row in self.pending_bash_components.borrow_mut().drain(..) {
            let row: ComponentRef = row;
            self.pending_messages_container.remove_child(&row);
            self.chat_container.add_child(row);
        }
    }

    /// What slice 1 does with every prompt: the text goes back into the editor, with a warning.
    fn not_ported(&self, text: &str) {
        self.editor.set_text(text);
        self.show_warning(NOT_PORTED);
    }

    /// `handleDebugCommand()`: the rendered lines now; the worker adds the agent's messages and writes the log.
    fn handle_debug_command(&self) {
        let ui = self.ui();
        let (width, height) = (ui.terminal.columns(), ui.terminal.rows());
        let all_lines = ui.render(width);
        let mut head = vec![
            format!(
                "Debug output at {}",
                super::session::iso_timestamp(super::ai::now_ms())
            ),
            format!("Terminal: {width}x{height}"),
            format!("Total lines: {}", all_lines.len()),
            String::new(),
            "=== All rendered lines with visible widths ===".into(),
        ];
        head.extend(all_lines.iter().enumerate().map(|(idx, line)| {
            let vw = tui_rs::utils::width_of(line);
            format!(
                "[{idx}] (w={vw}) {}",
                super::ai::stringify(&serde_json::json!(line))
            )
        }));
        // The messages follow, each ending the line it is on.
        head.extend([
            String::new(),
            "=== Agent messages (JSONL) ===".into(),
            String::new(),
        ]);
        let path = debug_log_path(&self.plan.env);
        self.send_agent(agent::Request::Debug {
            path,
            head: head.join("\n"),
        });
    }

    /// The worker wrote the debug log.
    fn show_debug_written(&self, path: &str) {
        self.chat_container.add_child(Rc::new(Spacer::new(1.0)));
        let path = path.to_string();
        self.chat_container.add_child(Rc::new(ThemedText::new(
            move || {
                let t = theme::theme();
                format!(
                    "{}\n{}",
                    t.fg("accent", "✓ Debug log written"),
                    t.fg("muted", &path)
                )
            },
            1.0,
            1.0,
        )));
        self.ui().request_render(false);
    }

    /// `handleExportCommand(text)` for a `.jsonl` path: `exportToJsonl` resolves it against the cwd.
    /// shortcut: a `file://` path is taken as a relative path; the original converts it.
    fn handle_export_command(&self, output_path: &str) {
        self.send_agent(agent::Request::ExportJsonl(self.resolve_path(output_path)));
    }

    /// `exportToHtml(outputPath, { themeName })`: the system theme's colours go with the request.
    fn handle_html_export(&self, path: Option<String>) {
        let home = self.plan.env.get("HOME").map_or("", String::as_str);
        let path = path.map(|p| super::tools::path_utils::expand_tilde(&p, home));
        match theme::export_colors() {
            Ok(colors) => {
                let colors = colors
                    .into_iter()
                    .map(|(k, v)| (k.to_string(), v))
                    .collect();
                self.send_agent(agent::Request::ExportHtml { path, colors });
            }
            Err(e) => self.show_error(&format!("Failed to export session: {e}")),
        }
    }

    /// `resolvePath(input)`: `~` expanded, then against the cwd.
    fn resolve_path(&self, input: &str) -> String {
        let home = self.plan.env.get("HOME").map_or("", String::as_str);
        let expanded = super::tools::path_utils::expand_tilde(input, home);
        super::tools::path_utils::resolve(&self.plan.cwd, &expanded)
    }

    /// `handleImportCommand(text)`: the usage, else a confirm, then the worker's import.
    fn handle_import_command(&self, text: &str) {
        let Some(input) = get_path_command_argument(text, "/import") else {
            self.editor.set_text("");
            return self.show_error("Usage: /import <path.jsonl>");
        };
        self.editor.set_text("");
        let (path, weak) = (self.resolve_path(&input), self.weak());
        self.show_extension_confirm(
            "Import session",
            &format!("Replace current session with {input}?"),
            Rc::new(move |confirmed| {
                let Some(m) = weak.upgrade() else { return };
                if !confirmed {
                    return m.show_status("Import cancelled");
                }
                m.clear_status_indicator(None);
                let (path, shown) = (path.clone(), input.clone());
                m.send_agent(agent::Request::Import { path, shown });
            }),
        );
    }

    /// `showExtensionConfirm(title, message)`: Yes or No; a cancel is No.
    /// shortcut: no `blocked` program status while it is open; only `idle` is reported to the terminal.
    fn show_extension_confirm(&self, title: &str, message: &str, done: Rc<dyn Fn(bool)>) {
        let options = vec!["Yes".into(), "No".into()];
        let title = format!("{title}\n{message}");
        self.show_extension_selector(
            &title,
            options,
            Rc::new(move |o| done(o.as_deref() == Some("Yes"))),
        );
    }

    /// `showExtensionSelector(title, options)`: the chosen option, or none when cancelled.
    fn show_extension_selector(
        &self,
        title: &str,
        options: Vec<String>,
        done: Rc<dyn Fn(Option<String>)>,
    ) {
        self.show_choice(title, None, options, true, done);
    }

    /// An `ExtensionSelectorComponent` in place of the editor, with a description; `toggle_tools` passes
    /// `onToggleToolsExpanded` (the bug report's `choose` does not).
    fn show_choice(
        &self,
        title: &str,
        description: Option<&str>,
        options: Vec<String>,
        toggle_tools: bool,
        done: Rc<dyn Fn(Option<String>)>,
    ) {
        let token = self.selector_tokens.get() + 1;
        let (weak, weak2, weak3, done2) = (self.weak(), self.weak(), self.weak(), done.clone());
        let selector = selectors::ExtensionSelector::new(
            title,
            options,
            Rc::new(move |option: String| {
                if let Some(m) = weak.upgrade() {
                    m.selector_done(token);
                    m.ui().request_render(false);
                    done(Some(option));
                }
            }),
            Rc::new(move || {
                if let Some(m) = weak2.upgrade() {
                    m.selector_done(token);
                    m.ui().request_render(false);
                    done2(None);
                }
            }),
            Rc::new(move || {
                if let Some(m) = weak3.upgrade().filter(|_| toggle_tools) {
                    m.set_tools_expanded(!m.tool_output_expanded.get());
                }
            }),
        );
        let selector = Rc::new(match description {
            Some(description) => selector.with_description(description),
            None => selector,
        });
        self.show_selector(token, selector.clone(), selector);
    }

    /// `reportBug(context, hint)`: the description, then whether to include the transcript (else a summary), then
    /// the delivery. Export as Zip without a summary is the worker's; the summary and the upload are not ported.
    fn handle_bug_command(&self, hint: Option<String>) {
        let token = self.selector_tokens.get() + 1;
        let (weak, weak2) = (self.weak(), self.weak());
        let description = format!("{}\n\nWhat went wrong? (optional)", bug_report::DISCLAIMER);
        let editor = Rc::new(selectors::ExtensionEditor::new(
            self.ui.clone(),
            "Report a bug",
            hint.as_deref(),
            Some(&description),
            Rc::new(move |text: String| {
                let Some(m) = weak.upgrade() else { return };
                m.selector_done(token);
                m.ui().request_render(false);
                m.after_render(move |m| m.ask_bug_transcript(text));
            }),
            Rc::new(move || {
                let Some(m) = weak2.upgrade() else { return };
                m.selector_done(token);
                m.ui().request_render(false);
                m.after_render(|m| m.show_status("Bug report cancelled"));
            }),
        ));
        self.show_selector(token, editor.clone(), editor);
    }

    /// `promptForOptions`: the transcript question.
    fn ask_bug_transcript(&self, hint: String) {
        let weak = self.weak();
        let options = ["Yes, include the transcript", "No"].map(String::from);
        self.show_choice(
            "Include the session transcript?",
            Some(bug_report::TRANSCRIPT_NOTE),
            options.to_vec(),
            false,
            Rc::new(move |choice: Option<String>| {
                let Some(m) = weak.upgrade() else { return };
                let hint = hint.clone();
                m.after_render(move |m| match choice.as_deref() {
                    None => m.show_status("Bug report cancelled"),
                    Some("No") => m.ask_bug_summary(hint),
                    Some(_) => m.ask_bug_delivery(hint, true, false),
                });
            }),
        );
    }

    /// The model's name as the bug report words it (`model?.name ?? "the current model"`).
    fn bug_model_name(&self) -> String {
        let model = self.plan.model.borrow();
        model
            .name
            .clone()
            .unwrap_or_else(|| "the current model".into())
    }

    /// `promptForOptions`: without the transcript, whether to attach a summary instead.
    fn ask_bug_summary(&self, hint: String) {
        let weak = self.weak();
        let provider = self.plan.model.borrow().provider.clone();
        let options = ["Yes, generate a summary", "No"].map(String::from);
        self.show_choice(
            &format!("Attach a summary written by {} instead?", self.bug_model_name()),
            Some(&format!(
                "The transcript is sent to {provider} with your credentials and tokens. Only the generated summary is attached; the transcript stays on your machine."
            )),
            options.to_vec(),
            false,
            Rc::new(move |choice: Option<String>| {
                let Some(m) = weak.upgrade() else { return };
                let hint = hint.clone();
                m.after_render(move |m| match choice.as_deref() {
                    None => m.show_status("Bug report cancelled"),
                    Some(choice) => m.ask_bug_delivery(hint, false, choice != "No"),
                });
            }),
        );
    }

    /// `promptForOptions`: the delivery, then `reportBug`'s offline check and the export.
    fn ask_bug_delivery(&self, hint: String, include_session: bool, include_summary: bool) {
        let description = hint.trim_matches(tui_rs::utils::is_js_space).to_string();
        let summary = if include_summary {
            format!("written by {}", self.bug_model_name())
        } else {
            "none".into()
        };
        let text = format!(
            "Description: {}\nTranscript: {}\nSummary: {summary}\n\nUpload sends the report to {}. Export writes a zip archive to the current directory instead.",
            if description.is_empty() {
                "none"
            } else {
                &description
            },
            if include_session {
                "included"
            } else {
                "not included"
            },
            bug_report::upload_host(&self.plan.env),
        );
        let weak = self.weak();
        let options = ["Upload Report", "Export as Zip", "Cancel"].map(String::from);
        self.show_choice(
            "Bug report",
            Some(&text),
            options.to_vec(),
            false,
            Rc::new(move |choice: Option<String>| {
                let Some(m) = weak.upgrade() else { return };
                let description = description.clone();
                m.after_render(move |m| {
                    m.bug_delivered(choice, description, include_session, include_summary)
                });
            }),
        );
    }

    /// `reportBug` after the delivery choice: the offline check, then the worker's export.
    fn bug_delivered(
        &self,
        choice: Option<String>,
        description: String,
        include_session: bool,
        include_summary: bool,
    ) {
        let upload = match choice.as_deref() {
            None | Some("Cancel") => return self.show_status("Bug report cancelled"),
            Some(choice) => choice == "Upload Report",
        };
        if upload
            && self
                .plan
                .env
                .get("PI_OFFLINE")
                .is_some_and(|v| !v.is_empty())
        {
            return self.show_error(
                "Uploading bug reports requires online mode. Use Export as Zip instead.",
            );
        }
        if upload {
            return self.show_warning(NOT_PORTED);
        }
        if include_summary {
            // showLoader: Escape aborts the summary request.
            let token = self.selector_tokens.get() + 1;
            let weak = self.weak();
            let message = format!("Writing summary with {}...", self.bug_model_name());
            let loader = Rc::new(selectors::BorderedLoader::new(
                self.ui.clone(),
                &message,
                Rc::new(move || {
                    let Some(m) = weak.upgrade() else { return };
                    if let Some(agent) = m.agent.borrow().as_ref() {
                        agent.abort.abort();
                    }
                }),
            ));
            self.show_selector(token, loader.clone(), loader.clone());
            *self.bug_loader.borrow_mut() = Some((token, loader));
            if let Some(agent) = self.agent.borrow().as_ref() {
                agent.abort.reset();
            }
        }
        self.send_agent(agent::Request::BugReport {
            hint: Some(description).filter(|d| !d.is_empty()),
            include_session,
            include_summary,
            version: self.plan.version.clone(),
        });
    }

    /// `restoreEditor(context, loader)` after the summary request, when there was one.
    fn restore_bug_loader(&self) {
        if let Some((token, loader)) = self.bug_loader.borrow_mut().take() {
            loader.dispose();
            self.selector_done(token);
            self.ui().request_render(false);
        }
    }

    /// The rest of an awaited dialog, as a promise continuation: after the `nextTick`s queued so far, such as the
    /// render that follows input, so the restored editor is drawn first.
    fn after_render(&self, f: impl FnOnce(&Mode) + 'static) {
        let weak = self.weak();
        runtime::spawn(async move {
            runtime::yield_now().await;
            if let Some(m) = weak.upgrade() {
                f(&m);
            }
        });
    }

    // ---- the agent session's events ----

    /// A message from the worker (`agent`).
    fn handle_agent_message(&self, message: &serde_json::Value) {
        match message["type"].as_str() {
            Some("batch") => {
                *self.footer.stats.borrow_mut() = agent::stats_from_json(&message["stats"]);
                for item in message["events"].as_array().into_iter().flatten() {
                    let partial = item.get("partial").filter(|p| !p.is_null());
                    self.handle_event(&item["event"], partial);
                }
            }
            Some("session_stats") => self.handle_session_stats(message),
            Some("debug_written") => {
                self.show_debug_written(message["path"].as_str().unwrap_or(""))
            }
            Some("exported") => {
                let path = message["path"].as_str().unwrap_or("");
                self.show_status(&format!("Session exported to: {path}"));
            }
            Some("bug_exported") => {
                self.restore_bug_loader();
                let (path, id) = (message["path"].as_str(), message["id"].as_str());
                self.show_status(&format!(
                    "Bug report exported to: {}\nReport ID: {}",
                    path.unwrap_or(""),
                    id.unwrap_or("")
                ));
            }
            Some("bug_failed") => {
                self.restore_bug_loader();
                self.show_error(message["error"].as_str().unwrap_or(""));
            }
            Some("bug_cancelled") => {
                self.restore_bug_loader();
                self.show_status("Bug report cancelled");
            }
            Some("bug_declined") => {
                self.restore_bug_loader();
                self.show_warning(NOT_PORTED);
            }
            Some("export_failed") => {
                let error = message["error"].as_str().unwrap_or("Unknown error");
                self.show_error(&format!("Failed to export session: {error}"));
            }
            Some("bash_chunk") => {
                if let Some(row) = self.bash_component.borrow().as_ref() {
                    row.append_output(message["delta"].as_str().unwrap_or(""));
                }
                self.ui().request_render(false);
            }
            Some("bash_done") => {
                let m = &message["message"];
                if let Some(row) = self.bash_component.borrow_mut().take() {
                    let text = |k: &str| m[k].as_str().map(String::from);
                    let truncated = m["truncated"] == true;
                    let cancelled = m["cancelled"] == true;
                    row.set_complete(
                        m["exitCode"].as_i64(),
                        cancelled,
                        truncated,
                        text("fullOutputPath"),
                        text("fullOutputError"),
                    );
                }
                self.ui().request_render(false);
            }
            Some("stats") => {
                *self.footer.stats.borrow_mut() = agent::stats_from_json(&message["stats"]);
                self.ui().request_render(false);
            }
            Some("bash_failed") => {
                if let Some(row) = self.bash_component.borrow_mut().take() {
                    row.set_complete(None, false, false, None, None);
                }
                let error = message["error"].as_str().unwrap_or("Unknown error");
                self.show_error(&format!("Bash command failed: {error}"));
                self.ui().request_render(false);
            }
            Some("new_session") => self.handle_new_session(message),
            Some("reloaded") => self.handle_reloaded(message),
            Some("forked") => self.handle_forked(message),
            Some("nothing_to_clone") => self.show_status("Nothing to clone yet"),
            Some("fork_messages") => self.show_user_message_selector(&message["messages"]),
            Some("fork_failed") => self.show_error(message["error"].as_str().unwrap_or("")),
            Some("import_failed") => self.show_error(&format!(
                "Failed to import session: {}",
                message["error"].as_str().unwrap_or("")
            )),
            Some("resume_declined") => self.not_ported("/resume"),
            Some("tree") => self.show_tree_selector(message),
            Some("compaction_start") => self.handle_compaction_start(),
            Some("compaction_end") => self.handle_compaction_end(message),
            Some("compaction_declined") => {
                self.handle_compaction_end(&serde_json::json!({}));
                self.not_ported("/compact");
            }
            Some("navigated") => self.handle_navigated(message),
            Some("navigate_failed") => self.show_error(message["error"].as_str().unwrap_or("")),
            Some("import_declined") => self.not_ported(&format!(
                "/import {}",
                message["shown"].as_str().unwrap_or("")
            )),
            Some("model_set" | "model_failed" | "model_declined") => {
                self.handle_model_reply(message)
            }
            Some("credentials") => self.show_logout_selector(&message["providers"]),
            Some("credentials_failed") => self.show_error(&format!(
                "Could not read stored credentials: {}",
                message["error"].as_str().unwrap_or("")
            )),
            Some("logged_out") => self.handle_logged_out(message),
            Some("logout_failed") => self.show_error(&format!(
                "Logout failed: {}",
                message["error"].as_str().unwrap_or("")
            )),
            Some("logout_declined") => self.not_ported("/logout"),
            Some("fork_declined") => self.not_ported(if message["clone"] == true {
                "/clone"
            } else {
                "/fork"
            }),
            Some("declined") => {
                self.is_streaming.set(false);
                self.not_ported(message["text"].as_str().unwrap_or(""));
                // The run never started: what was queued for it goes back in the editor too.
                self.restore_queued_messages_to_editor(false);
            }
            Some("stopped") => {
                let why = message["why"].as_str().unwrap_or("");
                self.show_error(
                    super::session::stopped(why)
                        .trim_start_matches("Error: ")
                        .trim_end(),
                );
            }
            Some("done") => self.is_streaming.set(false),
            _ => {}
        }
    }

    /// `handleEvent(event)` for the events a plain prompt brings.
    fn handle_event(&self, event: &serde_json::Value, partial: Option<&serde_json::Value>) {
        let message = &event["message"];
        let role = message["role"].as_str();
        match event["type"].as_str() {
            Some("turn_start") => {
                let working = self
                    .active_status_indicator
                    .borrow()
                    .as_ref()
                    .is_some_and(|i| i.kind == StatusKind::Working);
                if !working {
                    self.show_working_status_indicator();
                }
                self.ui().request_render(false);
            }
            Some("message_start") if role == Some("user") => {
                // The session takes a delivered message off its queue display, steering first.
                let text = user_text(message);
                {
                    let (steering, follow_up) = &mut *self.queued_messages.borrow_mut();
                    if let Some(i) = steering.iter().position(|m| *m == text) {
                        steering.remove(i);
                    } else if let Some(i) = follow_up.iter().position(|m| *m == text) {
                        follow_up.remove(i);
                    }
                }
                self.add_user_message_to_chat(message);
                self.update_pending_messages_display();
                self.ui().request_render(false);
            }
            Some("message_start") if role == Some("assistant") => {
                let component = Rc::new(AssistantMessage::new(self.plan.hyperlinks));
                self.chat_container.add_child(component.clone());
                component.update_content(message, Some(true));
                *self.streaming_component.borrow_mut() = Some(component);
                self.ui().request_render(false);
            }
            Some("message_update") => {
                let streaming = self.streaming_component.borrow().clone();
                if let (Some(component), Some(partial)) = (streaming, partial)
                    && partial["role"] == "assistant"
                {
                    component.update_content(partial, Some(true));
                    for content in partial["content"].as_array().into_iter().flatten() {
                        if content["type"] != "toolCall" {
                            continue;
                        }
                        let id = content["id"].as_str().unwrap_or("");
                        match self.pending_tool(id) {
                            Some(row) => row.update_args(&content["arguments"]),
                            None => self.add_tool_row(
                                id,
                                content["name"].as_str().unwrap_or(""),
                                &content["arguments"],
                            ),
                        }
                    }
                    self.ui().request_render(false);
                }
            }
            Some("message_end") if role != Some("user") => {
                let streaming = self.streaming_component.borrow().clone();
                if let Some(component) = streaming
                    && role == Some("assistant")
                {
                    let mut message = message.clone();
                    let stop = message["stopReason"].clone();
                    let mut error_message = None;
                    if stop == "aborted" {
                        // Escape during a retry delay is not ported (see auto_retry_start), so retryAttempt is 0.
                        error_message = Some("Operation aborted".to_string());
                        message["errorMessage"] = "Operation aborted".into();
                    }
                    component.update_content(&message, Some(false));
                    let pending = std::mem::take(&mut *self.pending_tools.borrow_mut());
                    if stop == "aborted" || stop == "error" {
                        let error = error_message.unwrap_or_else(|| {
                            message["errorMessage"]
                                .as_str()
                                .filter(|e| !e.is_empty())
                                .unwrap_or("Error")
                                .to_string()
                        });
                        for (_, row) in pending {
                            row.update_result(ToolResult::error(&error), false);
                        }
                    } else {
                        // Args are now complete - trigger diff computation for edit tools
                        for (_, row) in &pending {
                            row.set_args_complete();
                        }
                        *self.pending_tools.borrow_mut() = pending;
                    }
                    // shortcut: maybeSuggestBugReport, maybeShowThinkingDropNotice and maybeShowCacheMissNotice
                    // (transcript notices after errors, dropped reasoning and cache misses) are not ported.
                    *self.streaming_component.borrow_mut() = None;
                }
                self.ui().request_render(false);
            }
            Some("tool_execution_start") => {
                // Nested calls (from codemode scripts) are shown inside their parent's row.
                if event.get("parentToolCallId").is_some_and(|p| !p.is_null()) {
                    return;
                }
                let id = event["toolCallId"].as_str().unwrap_or("");
                let name = event["toolName"].as_str().unwrap_or("");
                if self.pending_tool(id).is_none() {
                    self.add_tool_row(id, name, &event["args"]);
                }
                match self.pending_tool(id) {
                    Some(row) => row.mark_execution_started(),
                    None => self.show_warning(&format!(
                        "The {name} tool call is not shown by the Rust TUI yet (unset PI_RUST_TUI to use pi)."
                    )),
                }
                self.ui().request_render(false);
            }
            Some("tool_execution_update") => {
                if let Some(row) = self.pending_tool(event["toolCallId"].as_str().unwrap_or("")) {
                    let partial = &event["partialResult"];
                    row.update_result(ToolResult::from_event(partial, false, None), true);
                    self.ui().request_render(false);
                }
            }
            Some("tool_execution_end") => {
                // shortcut: maybeShowInstallChangeWarning (a changed install after a failed call) is not ported.
                let id = event["toolCallId"].as_str().unwrap_or("");
                if let Some(row) = self.pending_tool(id) {
                    let is_error = event["isError"] == true;
                    let duration = event["durationMs"].as_f64();
                    row.update_result(
                        ToolResult::from_event(&event["result"], is_error, duration),
                        false,
                    );
                    self.pending_tools.borrow_mut().retain(|(i, _)| i != id);
                    self.ui().request_render(false);
                }
            }
            Some("agent_end") => {
                self.clear_status_indicator(Some(StatusKind::Working));
                if let Some(component) = self.streaming_component.borrow_mut().take() {
                    let component: ComponentRef = component;
                    self.chat_container.remove_child(&component);
                }
                self.pending_tools.borrow_mut().clear();
                self.ui().request_render(false);
            }
            Some("agent_settled") => {
                // The session records deferred user bash results when the run settles; show them there too.
                self.flush_pending_bash_components();
                self.ui().request_render(false);
            }
            Some("auto_retry_start") => {
                // shortcut: Escape to cancel the retry (abortRetry) is not ported.
                let n = |k: &str| event[k].as_f64().unwrap_or(0.0);
                self.show_status_indicator(StatusIndicator::retry(
                    self.ui.clone(),
                    n("attempt"),
                    n("maxAttempts"),
                    n("delayMs"),
                ));
                self.ui().request_render(false);
            }
            Some("auto_retry_end") => {
                self.clear_status_indicator(Some(StatusKind::Retry));
                if event["success"] != true {
                    let error = event["finalError"]
                        .as_str()
                        .filter(|e| !e.is_empty())
                        .unwrap_or("Unknown error");
                    let attempt =
                        tui_rs::js::number_to_string(event["attempt"].as_f64().unwrap_or(0.0));
                    self.show_error(&format!("Retry failed after {attempt} attempts: {error}"));
                }
                self.ui().request_render(false);
            }
            _ => {}
        }
    }

    fn pending_tool(&self, id: &str) -> Option<Rc<ToolExecution>> {
        self.pending_tools
            .borrow()
            .iter()
            .find(|(i, _)| i == id)
            .map(|(_, row)| row.clone())
    }

    /// A new `ToolExecutionComponent` in the chat, for the tools whose rows are ported.
    fn add_tool_row(&self, id: &str, name: &str, args: &serde_json::Value) {
        if let Some(row) = self.new_tool_row(name, args) {
            self.chat_container.add_child(row.clone());
            self.pending_tools.borrow_mut().push((id.to_string(), row));
        }
    }

    /// `new ToolExecutionComponent(...)` with `setExpanded(this.toolOutputExpanded)`; Ctrl+O reaches it later.
    fn new_tool_row(&self, name: &str, args: &serde_json::Value) -> Option<Rc<ToolExecution>> {
        let row = ToolExecution::new(name, args, self.ui.clone(), self.tool_paths.clone())?;
        row.set_expanded(self.tool_output_expanded.get());
        self.tool_rows.borrow_mut().push(row.clone());
        Some(row)
    }

    /// `cycleThinkingLevel()`: the model's next supported level, for the agent (on the worker), the footer and the
    /// editor border.
    fn cycle_thinking_level(&self) {
        if !self.footer.data.reasoning.get() {
            self.show_status("Current model does not support thinking");
            return;
        }
        let levels = self.plan.thinking_levels.borrow().clone();
        let current = self.footer.data.thinking_level.borrow().clone();
        // indexOf: -1 for a level the list lacks, so the cycle starts at the first.
        let next = levels
            .iter()
            .position(|l| *l == current)
            .map_or(0, |i| (i + 1) % levels.len());
        let Some(level) = levels.get(next).cloned() else {
            return;
        };
        self.send_agent(agent::Request::ThinkingLevel(level.clone()));
        *self.footer.data.thinking_level.borrow_mut() = level.clone();
        self.footer.invalidate();
        self.update_editor_border_color();
        self.show_status(&format!("Thinking level: {level}"));
    }

    /// `handleBashCommand(command, excludeFromContext)`: the row in the chat, or in the pending area while the agent
    /// works, then the command on the bash thread (`bash_chunk`, `bash_done`, `bash_failed`). No extensions
    /// intercept `user_bash`.
    fn handle_bash_command(&self, command: &str, excluded: bool) {
        let row = self.new_bash_row(command, excluded);
        if self.is_streaming.get() {
            self.pending_messages_container.add_child(row.clone());
            self.pending_bash_components.borrow_mut().push(row.clone());
        } else {
            self.chat_container.add_child(row.clone());
        }
        *self.bash_component.borrow_mut() = Some(row);
        self.ui().request_render(false);
        if let Some(agent) = self.agent.borrow().as_ref() {
            agent.bash_abort.reset();
            let _ = agent.bash.send((command.to_string(), excluded));
        }
    }

    /// `new BashExecutionComponent(command, ui, excludeFromContext, outputPad)` with `setExpanded`.
    fn new_bash_row(&self, command: &str, excluded: bool) -> Rc<bash::BashExecution> {
        let row =
            bash::BashExecution::new(command, self.ui.clone(), excluded, messages::OUTPUT_PAD);
        row.set_expanded(self.tool_output_expanded.get());
        self.bash_rows.borrow_mut().push(row.clone());
        row
    }

    /// `setToolsExpanded(expanded)`: the header and every expandable chat row (only tool rows are ported).
    fn set_tools_expanded(&self, expanded: bool) {
        if expanded == self.tool_output_expanded.get() {
            return;
        }
        self.tool_output_expanded.set(expanded);
        if let Some(header) = self.header.borrow().as_ref() {
            header.set_expanded(expanded);
        }
        for row in self.tool_rows.borrow().iter() {
            row.set_expanded(expanded);
        }
        for row in self.bash_rows.borrow().iter() {
            row.set_expanded(expanded);
        }
        for row in self.compaction_rows.borrow().iter() {
            row.set_expanded(expanded);
        }
        let state = if expanded { "expanded" } else { "collapsed" };
        self.show_status(&format!("Tool output: {state}"));
    }

    /// `renderInitialMessages()`: a resumed session's branch as `renderSessionItems` adds it, with the footer
    /// updated and user messages in the editor's history. `prepare` declines what it would draw that is not
    /// ported; a session file holds no custom, usage or compaction entries (`SessionLog::open`).
    /// `populate_history` adds the user messages to the editor's history.
    fn render_initial_messages(&self, transcript: &[serde_json::Value], populate_history: bool) {
        self.pending_tools.borrow_mut().clear();
        self.footer.invalidate();
        self.update_editor_border_color();
        let mut rendered: Vec<(String, Rc<ToolExecution>)> = Vec::new();
        for message in transcript {
            match message["role"].as_str() {
                Some("assistant") => {
                    let component = Rc::new(AssistantMessage::new(self.plan.hyperlinks));
                    component.update_content(message, None);
                    self.chat_container.add_child(component);
                    let stop = &message["stopReason"];
                    let calls = message["content"].as_array().into_iter().flatten();
                    for content in calls.filter(|c| c["type"] == "toolCall") {
                        let name = content["name"].as_str().unwrap_or("");
                        let Some(row) = self.new_tool_row(name, &content["arguments"]) else {
                            continue;
                        };
                        self.chat_container.add_child(row.clone());
                        if stop == "aborted" || stop == "error" {
                            // retryAttempt is 0 on a fresh session.
                            let error = if stop == "aborted" {
                                "Operation aborted"
                            } else {
                                message["errorMessage"]
                                    .as_str()
                                    .filter(|e| !e.is_empty())
                                    .unwrap_or("Error")
                            };
                            row.update_result(ToolResult::error(error), false);
                        } else {
                            rendered.push((content["id"].as_str().unwrap_or("").to_string(), row));
                        }
                    }
                }
                Some("toolResult") => {
                    let id = message["toolCallId"].as_str().unwrap_or("");
                    if let Some(at) = rendered.iter().position(|(i, _)| i == id) {
                        let (_, row) = rendered.remove(at);
                        let is_error = message["isError"] == true;
                        row.update_result(
                            ToolResult::from_event(
                                message,
                                is_error,
                                message["durationMs"].as_f64(),
                            ),
                            false,
                        );
                    }
                }
                Some("bashExecution") => {
                    let command = message["command"].as_str().unwrap_or("");
                    let row = self.new_bash_row(command, message["excludeFromContext"] == true);
                    if let Some(output) = message["output"].as_str().filter(|o| !o.is_empty()) {
                        row.append_output(output);
                    }
                    let text = |k: &str| message[k].as_str().map(String::from);
                    row.set_complete(
                        message["exitCode"].as_i64(),
                        message["cancelled"] == true,
                        message["truncated"] == true,
                        text("fullOutputPath"),
                        text("fullOutputError"),
                    );
                    self.chat_container.add_child(row);
                }
                Some("compactionSummary") => {
                    let tokens = group_digits(message["tokensBefore"].as_f64().unwrap_or(0.0));
                    let summary = message["summary"].as_str().unwrap_or("");
                    let expanded = self.tool_output_expanded.get();
                    let row = messages::CompactionSummary::new(
                        summary,
                        tokens,
                        self.plan.hyperlinks,
                        expanded,
                    );
                    self.compaction_rows.borrow_mut().push(row.clone());
                    self.chat_container.add_child(Rc::new(Spacer::new(1.0)));
                    self.chat_container.add_child(row);
                }
                Some("user") => {
                    if let Some(text) = self.add_user_message_to_chat(message)
                        && populate_history
                    {
                        self.editor.add_to_history(&text);
                    }
                }
                _ => {}
            }
        }
        *self.pending_tools.borrow_mut() = rendered;
        self.ui().request_render(false);
    }

    /// `addMessageToChat(message)` for a user message; returns the text it shows.
    /// shortcut: skill invocation blocks (`parseSkillBlock`) are shown as plain user text.
    fn add_user_message_to_chat(&self, message: &serde_json::Value) -> Option<String> {
        let text = user_text(message);
        if text.is_empty() {
            return None;
        }
        if !self.chat_container.is_empty() {
            self.chat_container.add_child(Rc::new(Spacer::new(1.0)));
        }
        self.chat_container
            .add_child(Rc::new(UserMessage::new(&text, self.plan.hyperlinks)));
        Some(text)
    }

    /// `showStatusIndicator(indicator)`: the default editor embeds it in its border.
    fn show_status_indicator(&self, indicator: Rc<StatusIndicator>) {
        if let Some(previous) = self.active_status_indicator.borrow_mut().take() {
            previous.dispose();
        }
        *self.active_status_indicator.borrow_mut() = Some(indicator.clone());
        self.status_container.clear();
        self.editor.set_working_status_indicator(None);
        self.editor.set_working_status_indicator(Some(indicator));
    }

    /// `clearStatusIndicator(kind)`; an embedded indicator leaves no idle status behind.
    fn clear_status_indicator(&self, kind: Option<StatusKind>) {
        let active = self.active_status_indicator.borrow().clone();
        if kind.is_some() && active.as_ref().map(|i| i.kind) != kind {
            return;
        }
        if let Some(cleared) = active {
            cleared.dispose();
        }
        *self.active_status_indicator.borrow_mut() = None;
        self.status_container.clear();
        self.editor.set_working_status_indicator(None);
    }

    /// `showWorkingStatusIndicator()`: in the editor border's colour.
    fn show_working_status_indicator(&self) {
        let editor = Rc::downgrade(&self.editor);
        let color: Rc<dyn Fn(&str) -> String> = Rc::new(move |text| {
            editor
                .upgrade()
                .map_or_else(|| text.to_string(), |e| e.border_color(text))
        });
        self.show_status_indicator(StatusIndicator::working(self.ui.clone(), "Working", color));
    }

    /// `showError(message)`.
    fn show_error(&self, message: &str) {
        self.chat_container.add_child(Rc::new(Spacer::new(1.0)));
        let message = format!("Error: {message}");
        self.chat_container.add_child(Rc::new(ThemedText::new(
            move || theme::theme().fg("error", &message),
            messages::OUTPUT_PAD,
            0.0,
        )));
        self.ui().request_render(false);
    }

    /// `showManagedToolStatus({ type: "warning", message })`.
    fn show_managed_tool_warning(&self, message: &str) {
        if !self.managed_tool_status_started.replace(true) {
            self.chat_container.add_child(Rc::new(Spacer::new(1.0)));
        }
        let message = format!("Warning: {message}");
        self.chat_container.add_child(Rc::new(ThemedText::new(
            move || theme::theme().fg("warning", &message),
            1.0,
            0.0,
        )));
        *self.last_status.borrow_mut() = None;
        self.ui().request_render(false);
    }

    /// `showWarning(message)`.
    fn show_warning(&self, message: &str) {
        self.chat_container.add_child(Rc::new(Spacer::new(1.0)));
        let message = format!("Warning: {message}");
        self.chat_container.add_child(Rc::new(ThemedText::new(
            move || theme::theme().fg("warning", &message),
            1.0,
            0.0,
        )));
        self.ui().request_render(false);
    }

    /// `showStatus(message)`: consecutive statuses update one line.
    fn show_status(&self, message: &str) {
        let children = self.chat_container.child_list();
        let last_two = (children.len() >= 2)
            .then(|| (&children[children.len() - 2], &children[children.len() - 1]));
        if let (Some((second_last, last)), Some((spacer, text))) =
            (last_two, &*self.last_status.borrow())
            && tui_rs::tui::same(last, text)
            && tui_rs::tui::same(second_last, spacer)
        {
            *self.last_status_message.borrow_mut() = message.to_string();
            text.invalidate();
            self.ui().request_render(false);
            return;
        }
        let spacer: ComponentRef = Rc::new(Spacer::new(1.0));
        *self.last_status_message.borrow_mut() = message.to_string();
        let shown = self.last_status_message.clone();
        let text: ComponentRef = Rc::new(ThemedText::new(
            move || theme::theme().fg("dim", &shown.borrow()),
            1.0,
            0.0,
        ));
        self.chat_container.add_child(spacer.clone());
        self.chat_container.add_child(text.clone());
        *self.last_status.borrow_mut() = Some((spacer, text));
        self.ui().request_render(false);
    }

    /// `handleStartupSubmit(text)`.
    fn handle_startup_submit(&self, text: &str) {
        self.editor.set_text(text);
        self.show_status("Startup is still in progress");
    }

    /// `clearEditor()`.
    fn clear_editor(&self) {
        self.editor.set_text("");
        self.ui().request_render(false);
    }

    /// `handleCtrlC()`: a second Ctrl+C within 500 ms quits.
    fn handle_ctrl_c(&self) {
        let now = Instant::now();
        if self
            .last_sigint
            .get()
            .is_some_and(|last| now.duration_since(last).as_secs_f64() * 1000.0 < 500.0)
        {
            let m = self.this.upgrade();
            if let Some(m) = m {
                runtime::spawn(async move { m.shutdown(false).await });
            }
        } else {
            self.clear_editor();
            self.last_sigint.set(Some(now));
        }
    }

    fn handle_ctrl_d(&self) {
        if let Some(m) = self.this.upgrade() {
            runtime::spawn(async move { m.shutdown(false).await });
        }
    }

    /// `runtimeHost.dispose()`: `resetExtensionUI()` before the session goes.
    fn dispose_runtime(&self) {
        self.render_widgets();
        self.footer.invalidate();
        self.update_terminal_title();
    }

    /// `shutdown({ fromSignal })`.
    async fn shutdown(self: Rc<Self>, from_signal: bool) {
        if self.is_shutting_down.replace(true) {
            return;
        }
        let terminal = self.ui().terminal.clone();
        if from_signal {
            // Extension cleanup (session_shutdown) runs before the terminal is touched.
            self.dispose_runtime();
            runtime::yield_now().await;
            self.disable_auto_sync();
            terminal.drain_input(1000.0, 50.0).await;
            self.stop();
            super::tools::bash::kill_tracked_detached_children();
            runtime::exit(0);
        }
        self.disable_auto_sync();
        terminal.drain_input(1000.0, 50.0).await;
        self.stop();
        self.dispose_runtime();
        runtime::yield_now().await;
        if let Some(resume) = &*self.plan.resume.borrow()
            && resume.file.exists()
        {
            // Own line so the command can be selected with a triple-click.
            let hint = theme::chalk("\x1b[2m", "\x1b[22m", "To resume this session:");
            runtime::write_stdout(&format!("{hint}\n{}\n", resume.command()));
        }
        // dispose() only starts killing a running `!` command; after the last await, as there.
        super::tools::bash::kill_tracked_detached_children();
        runtime::exit(0);
    }

    /// `uncaughtCrash(error)`: restore the terminal, report, exit 1.
    fn uncaught_crash(&self, error: &str) {
        if self.is_shutting_down.replace(true) {
            runtime::exit(1);
        }
        self.unregister_signal_handlers();
        self.ui().stop(StopOptions::default());
        eprintln!("{APP_NAME} exiting due to uncaughtException:");
        eprintln!("{error}");
        runtime::exit(1);
    }

    /// `switchTuiMode(mode, restoreProgress, startRenderer)`.
    fn switch_tui_mode(&self, mode: TuiMode, start_renderer: bool) {
        let previous = self.ui();
        if previous.mode() == mode {
            return;
        }
        let components = previous.child_list();
        let focus = previous.get_focused_component();
        let show_hardware_cursor = previous.get_show_hardware_cursor();
        let clear_on_shrink = previous.get_clear_on_shrink();
        let on_debug = previous.on_debug.borrow().clone();
        if let Some(state) = previous.capture_render_state() {
            *self.main_screen_render_state.borrow_mut() = Some(state);
        }
        previous.stop(StopOptions {
            preserve_screen: true,
        });
        previous.set_focus(None);
        previous.clear();
        previous.set_layout_root(None);
        let next = create_interactive_tui(mode, &self.terminal, &self.plan.agent_dir, &self.env);
        next.set_show_hardware_cursor(show_hardware_cursor);
        next.set_clear_on_shrink(clear_on_shrink);
        *next.on_debug.borrow_mut() = on_debug;
        if let Some(state) = self.main_screen_render_state.borrow().as_ref() {
            next.restore_render_state(state);
        }
        self.ui.set(next.clone());
        self.mount(&next, components);
        next.invalidate();
        next.set_focus(focus);
        if !start_renderer {
            return;
        }
        next.start();
        self.rebind_tui();
    }

    /// `stopInteractiveTui(fullscreenExitOutput)` with the default `transcript`.
    fn stop_interactive_tui(&self) {
        if self.ui().mode() == TuiMode::Fullscreen {
            self.switch_tui_mode(TuiMode::Regular, false);
            self.ui().render_now(false);
        }
        let preserve_screen = self.ui().mode() == TuiMode::Fullscreen;
        self.ui().stop(StopOptions { preserve_screen });
    }

    /// `stop()`.
    fn stop(&self) {
        self.dispose_active_selector();
        self.clear_status_indicator(None);
        self.disable_auto_sync();
        if self.is_initialized.replace(false) {
            self.stop_interactive_tui();
        }
        self.unregister_signal_handlers();
    }
}

/// `quoteIfNeeded(value)`: single quotes unless the value is all safe characters.
fn quote_if_needed(value: &str) -> String {
    let safe = |c: char| c.is_ascii_alphanumeric() || "_-./~:@".contains(c);
    if !value.is_empty() && value.chars().all(safe) {
        return value.to_string();
    }
    format!("'{}'", value.replace('\'', "'\\''"))
}

/// `getResumeArgs(sessionManager)` as `formatResumeCommand` joins them: None for a session without a file.
fn resume_command(
    prepared: &Prepared,
    session: &agent::Checked,
    cwd: &Path,
    home: Option<String>,
) -> Option<Resume> {
    let file = session.file.clone()?;
    let agent_dir = &prepared.config.agent_dir;
    let session_dir = prepared.session.session_dir()?;
    let mut args = vec![APP_NAME.to_string()];
    let home_agent_dir = home.map(|h| Path::new(&h).join(".pi/agent"));
    if home_agent_dir.as_deref() != Some(agent_dir.as_path()) {
        args.extend([
            "--agent-dir".into(),
            agent_dir.to_string_lossy().into_owned(),
        ]);
    }
    if config::default_session_dir(agent_dir, cwd).as_deref() != Some(session_dir.as_path()) {
        args.extend([
            "--session-dir".into(),
            session_dir.to_string_lossy().into_owned(),
        ]);
    }
    args.push("--session".into());
    Some(Resume {
        file,
        args,
        id: session.header["id"].as_str()?.to_string(),
    })
}

/// A session file and the arguments that open it again.
struct Resume {
    file: PathBuf,
    /// Up to `--session`.
    args: Vec<String>,
    id: String,
}

impl Resume {
    fn command(&self) -> String {
        let args = self.args.iter().chain([&self.id]);
        args.map(|a| quote_if_needed(a))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// Whether `toLocaleString()` groups digits as en-US does: ICU's default locale is the first of `LC_ALL`,
/// `LC_MESSAGES` and `LANG` that is set; empty, `C` and `POSIX` mean en-US.
/// `getPathCommandArgument(text, command)`: the first argument, unquoted when it starts with a quote.
fn get_path_command_argument(text: &str, command: &str) -> Option<String> {
    let is_space = tui_rs::utils::is_js_space;
    let args = text.strip_prefix(command)?.strip_prefix(' ')?;
    let args = args.trim_start_matches(is_space);
    let first = args.chars().next()?;
    if first == '"' || first == '\'' {
        let rest = &args[1..];
        return rest.find(first).map(|end| rest[..end].to_string());
    }
    Some(args.split(is_space).next().unwrap_or(args).to_string())
}

/// `getDebugLogPath()`: `pi-debug.log` in `getAgentDir()`, the environment's directory as it is given.
fn debug_log_path(env: &HashMap<String, String>) -> String {
    use super::tools::path_utils::{expand_tilde, join};
    let home = env.get("HOME").map_or("", String::as_str);
    let dir = match env.get("PI_CODING_AGENT_DIR").filter(|d| !d.is_empty()) {
        Some(dir) => expand_tilde(dir, home),
        None => join(home, ".pi/agent"),
    };
    join(&dir, &format!("{APP_NAME}-debug.log"))
}

fn en_us_locale(env: &HashMap<String, String>) -> bool {
    let value = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .find_map(|k| env.get(*k));
    let name = value.map_or("", |v| v.split(['.', '@']).next().unwrap_or(""));
    matches!(name, "" | "C" | "POSIX" | "en" | "en_US")
}

/// `n.toLocaleString()` for a whole number in en-US: commas between groups of three.
fn group_digits(n: f64) -> String {
    let digits = tui_rs::js::number_to_string(n.abs());
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0.0 { format!("-{out}") } else { out }
}

/// `createInteractiveTui(options)`.
fn create_interactive_tui(
    mode: TuiMode,
    terminal: &Rc<ProcessTerminal>,
    agent_dir: &Path,
    env: &Rc<Env>,
) -> Rc<Tui> {
    let log = Some(agent_dir.to_path_buf());
    match mode {
        TuiMode::Fullscreen => Tui::alt_screen(terminal.clone(), Some(false), log, env.clone()),
        TuiMode::Regular => Tui::main_screen(terminal.clone(), Some(false), log, env.clone()),
    }
}

/// Runs interactive mode until it exits. The terminal is the process's; the agent session runs on a worker thread
/// that owns `prepared` and `ctx`.
pub fn run(plan: Plan, prepared: Prepared, ctx: Context) -> ! {
    theme::init_state(plan.color_mode, plan.env.get("COLORFGBG").cloned());
    // The `uncaughtException` handler's job for a Rust panic: restore the terminal, report, exit 1.
    let report = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        runtime::run_exit_hooks();
        eprintln!("{APP_NAME} exiting due to uncaughtException:");
        report(info);
        std::process::exit(1);
    }));
    if let Err(e) = runtime::start_signals() {
        eprintln!("{APP_NAME}: cannot listen for signals: {e}");
        runtime::exit(1);
    }
    let checked = &plan.session;
    let (auth, session, bash) = (
        checked.auth.clone(),
        (checked.header.clone(), checked.file.clone()),
        checked.bash.clone(),
    );
    // Held here for the life of the process: the handlers only keep weak references, as nothing else owns it.
    let mode = Mode::new(plan);
    *mode.agent.borrow_mut() = Some(agent::spawn(prepared, ctx, auth, session, bash));
    let crashed = mode.weak();
    runtime::set_uncaught_handler(move |e| {
        if let Some(m) = crashed.upgrade() {
            m.uncaught_crash(e);
        }
    });
    // `interactiveMode.run()`: init, then wait for input. The startup checks are offline no-ops here.
    let started = mode.clone();
    runtime::spawn(async move { started.init().await });
    runtime::run()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cycling_wraps_and_stops_at_one_model() {
        assert_eq!(next_cycle_index(Some(1), 2, true), Some(0));
        assert_eq!(next_cycle_index(Some(0), 3, false), Some(2));
        assert_eq!(next_cycle_index(None, 3, false), Some(2));
        assert_eq!(next_cycle_index(Some(0), 1, true), None);
        assert_eq!(next_cycle_index(None, 0, true), None);
    }

    #[test]
    fn settings_fields_keep_order_and_nest() {
        let mut settings: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(r#"{"a": 1, "terminal": 2}"#).unwrap();
        set_field(&mut settings, "quietStartup", true.into());
        set_field(&mut settings, "terminal.clearOnShrink", true.into());
        set_field(&mut settings, "images.autoResize", false.into());
        set_field(&mut settings, "a", 3.into());
        let text = serde_json::to_string(&settings).unwrap();
        assert_eq!(
            text,
            r#"{"a":3,"terminal":{"clearOnShrink":true},"quietStartup":true,"images":{"autoResize":false}}"#
        );
    }

    #[test]
    fn path_command_argument_takes_the_first_word_or_quoted_text() {
        let arg = |t: &str| get_path_command_argument(t, "/export");
        assert_eq!(arg("/export"), None);
        assert_eq!(arg("/exports x"), None);
        assert_eq!(arg("/export   out.jsonl rest"), Some("out.jsonl".into()));
        assert_eq!(arg("/export 'a b.jsonl' extra"), Some("a b.jsonl".into()));
        assert_eq!(arg("/export \"a b"), None);
        assert_eq!(arg("/export \"\""), Some(String::new()));
    }

    #[test]
    fn debug_log_path_keeps_the_agent_dir_as_given() {
        let env = |pairs: &[(&str, &str)]| -> HashMap<String, String> {
            pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect()
        };
        let path = debug_log_path(&env(&[
            ("HOME", "/h"),
            ("PI_CODING_AGENT_DIR", ".pi-agent"),
        ]));
        assert_eq!(path, ".pi-agent/pi-debug.log");
        assert_eq!(
            debug_log_path(&env(&[("HOME", "/h"), ("PI_CODING_AGENT_DIR", "~/a")])),
            "/h/a/pi-debug.log"
        );
        assert_eq!(
            debug_log_path(&env(&[("HOME", "/h")])),
            "/h/.pi/agent/pi-debug.log"
        );
    }

    #[test]
    fn session_numbers_follow_the_locale() {
        assert_eq!(group_digits(0.0), "0");
        assert_eq!(group_digits(999.0), "999");
        assert_eq!(group_digits(1234567.0), "1,234,567");
        assert_eq!(group_digits(-1000.0), "-1,000");
        let env = |pairs: &[(&str, &str)]| -> HashMap<String, String> {
            pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect()
        };
        assert!(en_us_locale(&env(&[])));
        assert!(en_us_locale(&env(&[("LANG", "C.UTF-8")])));
        assert!(!en_us_locale(&env(&[("LANG", "de_DE.UTF-8")])));
        // The first variable that is set wins, even when empty.
        assert!(en_us_locale(&env(&[
            ("LC_ALL", ""),
            ("LANG", "de_DE.UTF-8")
        ])));
        assert!(!en_us_locale(&env(&[
            ("LC_MESSAGES", "fr_FR.UTF-8"),
            ("LANG", "en_US.UTF-8")
        ])));
    }

    #[test]
    fn tool_lookup_on_path() {
        let dir = std::env::temp_dir().join(format!("pi-tools-{}", std::process::id()));
        let _ = std::fs::create_dir_all(dir.join("bin"));
        let path = dir.to_str().map(String::from);
        assert!(!command_exists("fd", path.as_deref()));
        let _ = std::fs::write(dir.join("bin/fd"), "");
        assert!(tool_path_exists(&dir, "fd", &["fd"], None));
        let _ = std::fs::remove_dir_all(&dir);
        let env: HashMap<String, String> = [("PI_OFFLINE".to_string(), "TRUE".to_string())].into();
        assert!(offline(&env));
    }
}
