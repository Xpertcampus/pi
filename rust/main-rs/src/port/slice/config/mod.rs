//! Startup of `pi` up to the agent session: arguments, agent dir, `models.json`, the built-in
//! model catalog, model resolution, `--list-models`, and the startup warnings and errors.
//!
//! Ports `packages/coding-agent/src/main.ts` (`main` up to `runPrintMode`), `cli/args.ts`,
//! `cli/agent-dir-arg.ts`, `cli/list-models.ts`, `cli/file-processor.ts` (existence checks),
//! `config.ts`, `core/model-config.ts`, `core/provider-composer.ts`, `core/model-runtime.ts`,
//! `core/model-resolver.ts`, `core/auth-guidance.ts` and the catalog of `packages/ai/src/models*.ts`.
//!
//! API (later stages build on it):
//! - [`parse_args`]`(&[String]) -> `[`ParsedArgs`]: `parseArgs`, with its diagnostics.
//! - [`load`]`(cwd, env) -> Result<`[`Config`]`, `[`Decline`]`>`: agent dir, `models.json` and the
//!   model [`Registry`] (all models, which providers have auth).
//! - [`resolve_cli_model`]`(provider, model, thinking, inline_api_key, &Registry)`: `resolveCliModel`.
//! - [`list_models`]`(&Registry, search, no_models_message)`: the `--list-models` output.
//! - [`startup`]`(args, &Context, read_stdin) -> `[`Startup`]: `main()` up to the print mode. It
//!   returns [`Startup::Exit`] for the runs that end before a model is asked (errors,
//!   `--list-models`, no model available, `--session <id>` when no session exists),
//!   [`Startup::Ready`] when print mode would start (with its [`SessionTarget`]), or interactive mode
//!   when `PI_RUST_TUI=1` opts in (ADR-017; `interactive::prepare` checks the slice's scope), and
//!   [`Startup::Decline`] for anything not ported. Nothing is written: the caller applies
//!   [`Outcome::effects`] and prints [`Outcome`] itself.
//!
//! The port claims a run only in a setup it reads in full ([`env_is_clean`], [`load`]): auth
//! from `--api-key`, `auth.json`, `models.json` and the env only for `anthropic` and
//! `models.json` providers ([`auth`]), the ported `settings.json` keys ([`settings`]), and no
//! extensions or project `.pi` folder. Other built-in providers then have no auth.

pub mod args;
pub mod auth;
pub mod collate;
pub mod help;
pub mod json;
pub mod list;
pub mod models;
pub mod resolve;
pub mod settings;

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

pub use args::{Diagnostic, DiagnosticKind, ListModels, Mode, ParsedArgs, parse_args};
pub use list::list_models;
pub use models::{Model, Registry};
pub use resolve::{CliModel, find_initial_model, resolve_cli_model};

/// Why the port does not take a run: the caller hands it to the original.
#[derive(Debug, PartialEq, Eq)]
pub struct Decline(pub &'static str);

const AGENT_DIR_ENV: &str = "PI_CODING_AGENT_DIR";

/// What the run sees of its process.
pub struct Context {
    pub cwd: PathBuf,
    pub env: HashMap<String, String>,
    pub stdin_is_tty: bool,
    pub stdout_is_tty: bool,
    /// `getDocsPath()`: the `docs` folder of the coding-agent package.
    pub docs_dir: PathBuf,
}

/// A file system change the original makes before it exits.
#[derive(Debug, PartialEq, Eq)]
pub enum Effect {
    /// `mkdirSync(path, { recursive: true, mode })`, when missing.
    CreateDir { path: PathBuf, mode: Option<u32> },
    /// `writeFileSync(path, contents, { mode })`, when missing.
    CreateFile {
        path: PathBuf,
        contents: &'static str,
        mode: u32,
    },
}

/// A run's whole output and exit code.
#[derive(Debug, Default)]
pub struct Outcome {
    pub stdout: String,
    pub stderr: String,
    pub code: u8,
    pub effects: Vec<Effect>,
    /// Whether chalk would color part of the output, if colors were on.
    colored: bool,
}

impl Outcome {
    fn err(&mut self, line: &str, colored: bool) {
        self.stderr.push_str(line);
        self.stderr.push('\n');
        self.colored |= colored;
    }

    /// `writeDiagnosticsToStderr` for one diagnostic.
    fn diagnostic(&mut self, d: &Diagnostic) {
        let prefix = match d.kind {
            DiagnosticKind::Error => "Error: ",
            DiagnosticKind::Warning => "Warning: ",
            DiagnosticKind::Info => "",
        };
        self.err(&format!("{prefix}{}", d.message), true);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppMode {
    Interactive,
    Print,
    Json,
    Rpc,
}

/// `resolveAppMode`.
pub fn app_mode(parsed: &ParsedArgs, stdin_is_tty: bool, stdout_is_tty: bool) -> AppMode {
    match parsed.mode {
        Some(Mode::Rpc) => AppMode::Rpc,
        Some(Mode::Json) => AppMode::Json,
        _ if parsed.print || !stdin_is_tty || !stdout_is_tty => AppMode::Print,
        _ => AppMode::Interactive,
    }
}

/// Where print mode would start: everything resolved before the agent session exists.
#[derive(Debug)]
pub struct Prepared {
    pub parsed: ParsedArgs,
    pub config: Config,
    pub app_mode: AppMode,
    pub model: Model,
    /// The thinking level from `--thinking`, else from a `:<level>` model suffix.
    pub thinking_level: Option<String>,
    /// Startup output so far (diagnostics); the effects to apply before going on.
    pub outcome: Outcome,
    /// stdin, when it was read (not a TTY, not rpc mode).
    pub stdin: Option<Vec<u8>>,
    /// `buildInitialMessage` without the @file text: the caller still has to port
    /// `processFileArguments` for [`ParsedArgs::file_args`].
    pub initial_message: Option<String>,
    pub messages: Vec<String>,
    /// Where the session is saved.
    pub session: SessionTarget,
}

/// Where `createSessionManager` keeps the session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionTarget {
    /// `--no-session`: in memory only.
    InMemory,
    /// `--session <path>` naming a file that does not exist yet.
    File(PathBuf),
    /// A new session file in this folder (the default session dir of the cwd).
    NewIn(PathBuf),
    /// `--session-id <id>` naming no session yet: a new session file with that id in the folder. Interactive only.
    NewWithId { dir: PathBuf, id: String },
    /// An existing session file (`--session <path>`, `--continue`, `--session-id`), with the session dir it was
    /// opened with. Interactive only.
    Open { file: PathBuf, dir: PathBuf },
}

impl SessionTarget {
    /// `sessionManager.getSessionDir()`: None in memory.
    pub fn session_dir(&self) -> Option<PathBuf> {
        match self {
            SessionTarget::InMemory => None,
            SessionTarget::File(path) => path.parent().map(Path::to_path_buf),
            SessionTarget::NewIn(dir)
            | SessionTarget::NewWithId { dir, .. }
            | SessionTarget::Open { dir, .. } => Some(dir.clone()),
        }
    }
}

#[derive(Debug)]
pub enum Startup {
    Exit(Outcome),
    Ready(Box<Prepared>),
    /// Not ported; `stdin` holds what was already read from stdin.
    Decline {
        reason: &'static str,
        stdin: Option<Vec<u8>>,
    },
}

/// What [`load`] reads.
#[derive(Debug)]
pub struct Config {
    pub agent_dir: PathBuf,
    pub registry: Registry,
    /// The `models.json` part of `ModelRuntime.getError()`, reported as `models.json error: ...`.
    pub models_json_error: Option<String>,
    pub settings: settings::Settings,
}

impl Config {
    /// `ModelRuntime.getError()`: the config error, then the availability refresh's.
    pub fn runtime_error(&self) -> Option<String> {
        let availability = self
            .registry
            .availability_error
            .as_ref()
            .map(|e| format!("Availability refresh: {e}"));
        let errors: Vec<String> = self
            .models_json_error
            .iter()
            .cloned()
            .chain(availability)
            .collect();
        (!errors.is_empty()).then(|| errors.join("\n\n"))
    }
}

/// `path.resolve(base, p)`: absolute, with `.` and `..` folded.
/// `getDefaultSessionDirPath(cwd)`: the agent dir's `sessions/--<cwd with separators as dashes>--`.
pub fn default_session_dir(agent_dir: &Path, cwd: &Path) -> Option<PathBuf> {
    let cwd = cwd.to_str()?;
    let safe = cwd
        .strip_prefix(['/', '\\'])
        .unwrap_or(cwd)
        .replace(['/', '\\', ':'], "-");
    Some(agent_dir.join("sessions").join(format!("--{safe}--")))
}

pub fn resolve_path(base: &Path, p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in base.join(p).components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            c => out.push(c),
        }
    }
    out
}

/// `normalizePath`'s tilde expansion.
fn expand_tilde(p: &str, home: &str) -> PathBuf {
    match p.strip_prefix('~') {
        Some("") => home.into(),
        Some(rest) if rest.starts_with('/') => Path::new(home).join(&rest[1..]),
        _ => p.into(),
    }
}

/// Whether nothing in the environment changes what the ported paths print: no provider
/// credentials beyond anthropic's keys and tokens ([`auth`]), no pi settings beyond the ones
/// handled, a locale whose collation is ported, and proxy variables the original's startup
/// accepts (`http::proxy_env_ok`).
pub fn env_is_clean(env: &HashMap<String, String>) -> bool {
    if !super::http::proxy_env_ok(&|k| env.get(k).cloned()) {
        return false;
    }
    const PI_HANDLED: [&str; 5] = [
        AGENT_DIR_ENV,
        "PI_OFFLINE",
        "PI_SKIP_VERSION_CHECK",
        "PI_SELF_UPDATE_COMMAND",
        // The opt-in to the interactive slice (ADR-017); `startup` reads it.
        "PI_RUST_TUI",
    ];
    const PROVIDER_PREFIXES: [&str; 14] = [
        "AWS_",
        "AZURE_",
        "GOOGLE_",
        "GCLOUD_",
        "GEMINI_",
        "ANTHROPIC_",
        "OPENAI_",
        "CLOUDFLARE_",
        "COPILOT_",
        "LLAMA_",
        "HF_",
        "OLLAMA",
        "RADIUS_",
        "QWEN_",
    ];
    // shortcut: other locales may tailor collation (cs "ch"), so they fall back; port ICU when needed.
    let locale_ok = |v: &str| {
        v.is_empty() || v == "C" || v.starts_with("C.") || v == "POSIX" || v.starts_with("en")
    };
    const ANTHROPIC_AUTH: [&str; 3] = [
        "ANTHROPIC_API_KEY",
        "ANTHROPIC_AUTH_TOKEN",
        "ANTHROPIC_OAUTH_TOKEN",
    ];
    env.iter().all(|(name, value)| {
        if ANTHROPIC_AUTH.contains(&name.as_str()) {
            return true;
        }
        let provider = name.ends_with("_API_KEY")
            || name.ends_with("_TOKEN")
            || PROVIDER_PREFIXES.iter().any(|p| name.starts_with(p));
        let pi = name.starts_with("PI_") && !PI_HANDLED.contains(&name.as_str());
        let locale = matches!(
            name.as_str(),
            "LC_ALL" | "LC_COLLATE" | "LC_MESSAGES" | "LANG"
        ) && !locale_ok(value);
        !(provider || pi || locale || name == "NODE_OPTIONS" || name == "FORCE_COLOR")
    })
}

/// A JSON file that holds `{}` (or is absent): no stored catalogs.
fn is_empty_object_file(path: &Path) -> bool {
    std::fs::read_to_string(path).is_ok_and(|s| {
        serde_json::from_str::<serde_json::Value>(json::strip_bom(&s))
            .is_ok_and(|v| v.as_object().is_some_and(|o| o.is_empty()))
    })
}

/// `getAgentDir()` resolved against `cwd`, as the runtime services use it.
pub fn agent_dir(cwd: &Path, env: &HashMap<String, String>) -> Result<PathBuf, Decline> {
    let home = env
        .get("HOME")
        .filter(|h| !h.is_empty())
        .ok_or(Decline("no HOME"))?;
    Ok(match env.get(AGENT_DIR_ENV).filter(|d| !d.is_empty()) {
        Some(dir) => resolve_path(cwd, &expand_tilde(dir, home)),
        None => resolve_path(cwd, &Path::new(home).join(".pi/agent")),
    })
}

/// Declines agent dir content besides the config files, stored catalogs and sessions (and the `also` names), a
/// project `.pi` folder, and `.agents/skills` folders that ask for project trust.
pub fn check_resources(
    agent_dir: &Path,
    cwd: &Path,
    home: &Path,
    also: &[&str],
) -> Result<(), Decline> {
    if let Ok(entries) = std::fs::read_dir(agent_dir) {
        for entry in entries {
            let entry = entry.map_err(|_| Decline("agent dir unreadable"))?;
            let path = entry.path();
            let ok = match entry.file_name().to_str() {
                Some("models.json" | "auth.json" | "settings.json") => true,
                Some("models-store.json") => is_empty_object_file(&path),
                Some("sessions") => path.is_dir(),
                Some(name) => also.contains(&name),
                None => false,
            };
            if !ok {
                return Err(Decline("agent dir content"));
            }
        }
    } else if agent_dir.exists() {
        return Err(Decline("agent dir is not a folder"));
    }
    if cwd.join(".pi").exists() {
        return Err(Decline("project .pi folder"));
    }
    let user_skills = std::fs::canonicalize(home)
        .unwrap_or(home.to_path_buf())
        .join(".agents/skills");
    let real_cwd = std::fs::canonicalize(cwd).map_err(|_| Decline("cwd"))?;
    if real_cwd
        .ancestors()
        .any(|dir| dir.join(".agents/skills") != user_skills && dir.join(".agents/skills").exists())
    {
        return Err(Decline("project skills"));
    }
    Ok(())
}

/// Reads the agent dir (`models.json`, `auth.json`, `settings.json`), and declines for anything
/// else that could change the startup: settings or credentials outside the ported ones, stored
/// catalogs, extensions, sessions in the agent root, a project `.pi` folder, or `.agents/skills`
/// folders that ask for project trust.
pub fn load(cwd: &Path, env: &HashMap<String, String>) -> Result<Config, Decline> {
    let agent_dir = agent_dir(cwd, env)?;
    check_resources(&agent_dir, cwd, Path::new(&env["HOME"]), &[])?;
    let models_json = models::load_models_json(&agent_dir.join("models.json"))?;
    let custom = |id: &str| models_json.providers.iter().any(|p| p.id == id);
    let credentials = auth::Credentials::load(
        &agent_dir.join("auth.json"),
        &|id| id == "anthropic" || custom(id),
        &|id| models::is_builtin_provider(id) || custom(id),
    )?;
    let registry = Registry::with_auth(
        models::builtin_models(),
        &models_json.providers,
        &models_json.overrides,
        credentials,
        env,
    )?;
    let settings = settings::load(&agent_dir.join("settings.json"))?;
    Ok(Config {
        agent_dir,
        registry,
        models_json_error: models_json.error,
        settings,
    })
}

/// `getProviderLoginHelp()`.
pub fn login_help(docs: &Path) -> String {
    format!(
        "Use /login to log into a provider via OAuth or API key. See:\n  {}\n  {}",
        docs.join("providers.md").display(),
        docs.join("models.md").display()
    )
}

/// `formatNoModelsAvailableMessage()`.
pub fn no_models_message(docs: &Path) -> String {
    format!("No models available. {}", login_help(docs))
}

const SUBCOMMANDS: [&str; 8] = [
    "auth",
    "install",
    "remove",
    "uninstall",
    "update",
    "list",
    "config",
    "mcp",
];

/// `main(args)` up to the start of print mode. `read_stdin` reads all of stdin; it is called
/// only where the original reads it.
pub fn startup(args: &[String], ctx: &Context, read_stdin: &mut dyn FnMut() -> Vec<u8>) -> Startup {
    let mut stdin = None;
    match run(args, ctx, read_stdin, &mut stdin) {
        Ok(Startup::Ready(mut prepared)) => {
            prepared.stdin = stdin;
            Startup::Ready(prepared)
        }
        Ok(step) => step,
        Err(Decline(reason)) => Startup::Decline { reason, stdin },
    }
}

fn run(
    args: &[String],
    ctx: &Context,
    read_stdin: &mut dyn FnMut() -> Vec<u8>,
    stdin: &mut Option<Vec<u8>>,
) -> Result<Startup, Decline> {
    let mut out = Outcome::default();
    // shortcut: chalk's color detection is not ported; colored output only when it is surely off.
    let colors = ctx.env.contains_key("FORCE_COLOR")
        || (ctx.stdout_is_tty && ctx.env.get("TERM").is_none_or(|t| t != "dumb"));
    let exit = |mut out: Outcome, code: u8| {
        if out.colored && colors {
            return Err(Decline("colored output"));
        }
        out.code = code;
        Ok(Startup::Exit(out))
    };

    let mut env = ctx.env.clone();
    let args = match args::take_agent_dir_arg(args) {
        Ok((rest, dir)) => {
            if let Some(dir) = dir {
                let home = env.get("HOME").ok_or(Decline("no HOME"))?;
                let abs = resolve_path(&ctx.cwd, &expand_tilde(&dir, home));
                env.insert(
                    AGENT_DIR_ENV.into(),
                    abs.to_str().ok_or(Decline("path"))?.into(),
                );
            }
            rest
        }
        Err(message) => {
            out.err(&format!("Error: {message}"), true);
            return exit(out, 1);
        }
    };
    if let Some(text) = help::subcommand(&args) {
        if !env_is_clean(&env) {
            return Err(Decline("environment"));
        }
        help::package_info(&ctx.docs_dir)?;
        out.stdout.push_str(text);
        out.colored = true;
        return exit(out, 0);
    }
    if args
        .first()
        .is_some_and(|a| SUBCOMMANDS.contains(&a.as_str()))
    {
        return Err(Decline("subcommand"));
    }
    if !env_is_clean(&env) {
        return Err(Decline("environment"));
    }

    let parsed = parse_args(&args);
    for d in &parsed.diagnostics {
        out.diagnostic(d);
    }
    if parsed
        .diagnostics
        .iter()
        .any(|d| d.kind == DiagnosticKind::Error)
    {
        return exit(out, 1);
    }
    if parsed.version {
        out.stdout = format!("{}\n", help::package_info(&ctx.docs_dir)?);
        return exit(out, 0);
    }
    if parsed.export.is_some() {
        return Err(Decline("export"));
    }
    let mode = app_mode(&parsed, ctx.stdin_is_tty, ctx.stdout_is_tty);
    // Interactive mode is ported in slices (ADR-017) and runs in Rust only with `PI_RUST_TUI=1`; the slice
    // (`interactive::prepare`) then checks the rest of its scope.
    let interactive_run =
        mode == AppMode::Interactive && parsed.list_models.is_none() && !parsed.help;
    if interactive_run && ctx.env.get("PI_RUST_TUI").map(String::as_str) != Some("1") {
        return Err(Decline("interactive"));
    }
    if parsed.mode == Some(Mode::Rpc) && !parsed.file_args.is_empty() {
        out.err("Error: @file arguments are not supported in RPC mode", true);
        return exit(out, 1);
    }
    // Interactive runs take `--session-id` for a session of their own (`validateSessionIdFlags` passes).
    let session_id_in_scope = interactive_run
        && !parsed.no_session
        && parsed.session.is_none()
        && !parsed.continue_session
        && !parsed.resume;
    if parsed.fork.is_some() || (parsed.session_id.is_some() && !session_id_in_scope) {
        return Err(Decline("fork or session id"));
    }
    if parsed
        .session_id
        .as_deref()
        .is_some_and(|id| !is_valid_session_id(id))
    {
        return Err(Decline("invalid session id"));
    }
    // Scoped models and extra resources change the runtime in ways not ported.
    if parsed.models.is_some()
        || parsed.extensions.is_some()
        || parsed.skills.is_some()
        || parsed.prompt_templates.is_some()
        || parsed.themes.is_some()
    {
        return Err(Decline("scoped models or resources"));
    }
    let api_key = parsed.api_key.as_deref().filter(|k| !k.is_empty());
    if api_key.is_some() && parsed.list_models.is_some() {
        return Err(Decline("--api-key with --list-models"));
    }

    let mut config = load(&ctx.cwd, &env)?;
    let cwd = resolve_path(&ctx.cwd, Path::new("."));
    let mut session = SessionTarget::InMemory;
    if !(parsed.no_session || parsed.help || parsed.list_models.is_some()) {
        // `--resume` opens the session picker, which shows relative times; only interactive runs `--continue`.
        if (parsed.continue_session && !interactive_run)
            || parsed.resume
            || parsed.session_dir.is_some()
        {
            return Err(Decline("session selection"));
        }
        // `getDefaultSessionDir(cwd)`, created when used.
        let default_dir = default_session_dir(&config.agent_dir, &cwd).ok_or(Decline("path"))?;
        let sessions = config.agent_dir.join("sessions");
        match parsed.session.as_deref() {
            // `resolveSessionPath`: a path opens (here: creates) that file.
            Some(arg) if arg.contains(['/', '\\']) || arg.ends_with(".jsonl") => {
                if arg.starts_with('~') || arg.starts_with("file://") {
                    return Err(Decline("session path"));
                }
                let path = resolve_path(&cwd, Path::new(arg));
                let dir = path.parent().ok_or(Decline("session path"))?.to_path_buf();
                if path.exists() {
                    if !interactive_run {
                        return Err(Decline("existing session file"));
                    }
                    // `SessionManager.open(path)`: the session dir is the file's folder.
                    session = SessionTarget::Open { file: path, dir };
                } else {
                    out.effects.push(Effect::CreateDir {
                        path: dir,
                        mode: None,
                    });
                    session = SessionTarget::File(path);
                }
            }
            // An id or id prefix: only the case where no session exists at all is ported.
            Some(arg) => {
                if has_session_files(&sessions) {
                    return Err(Decline("session lookup"));
                }
                out.effects.push(Effect::CreateDir {
                    path: default_dir,
                    mode: None,
                });
                out.err(&format!("No session found matching '{arg}'"), true);
                return exit(out, 1);
            }
            None => {
                out.effects.push(Effect::CreateDir {
                    path: default_dir.clone(),
                    mode: None,
                });
                // `SessionManager.continueRecent`, `findById`, else `SessionManager.create`.
                let found = if parsed.continue_session {
                    find_most_recent_session(&default_dir)
                } else if let Some(id) = &parsed.session_id {
                    find_session_by_id(&default_dir, id)
                } else {
                    None
                };
                session = match (found, &parsed.session_id) {
                    (Some(file), _) => SessionTarget::Open {
                        file,
                        dir: default_dir,
                    },
                    (None, Some(id)) => {
                        // console.error(chalk.yellow(...)): interactive runs only get here with chalk's colours on.
                        out.err(&format!("\x1b[33mWarning: No project session found with id '{id}'; creating a new session with that id.\x1b[39m"), false);
                        SessionTarget::NewWithId {
                            dir: default_dir,
                            id: id.clone(),
                        }
                    }
                    (None, None) => SessionTarget::NewIn(default_dir),
                };
            }
        }
    }
    if parsed
        .name
        .as_deref()
        .is_some_and(|n| args::normalize_session_name(n).is_none())
    {
        out.err("Error: --name requires a non-empty value", true);
        return exit(out, 1);
    }

    // Runtime services: the credential and catalog stores are created on first read.
    out.effects.push(Effect::CreateDir {
        path: config.agent_dir.clone(),
        mode: Some(0o700),
    });
    for file in ["auth.json", "models-store.json"] {
        out.effects.push(Effect::CreateFile {
            path: config.agent_dir.join(file),
            contents: "{}",
            mode: 0o600,
        });
    }
    let mut diagnostics = Vec::new();
    if let Some(error) = config.runtime_error() {
        diagnostics.push(Diagnostic::warning(format!("models.json error: {error}")));
    }
    if !parsed.unknown_flags.is_empty() {
        let names: Vec<String> = parsed
            .unknown_flags
            .iter()
            .map(|(n, _)| format!("--{n}"))
            .collect();
        let plural = if names.len() == 1 { "" } else { "s" };
        diagnostics.push(Diagnostic::error(format!(
            "Unknown option{plural}: {}",
            names.join(", ")
        )));
    }
    let provider = parsed.provider.as_deref().filter(|p| !p.is_empty());
    let model_arg = parsed.model.as_deref().filter(|m| !m.is_empty());
    if let (Some(p), None) = (provider, model_arg) {
        diagnostics.push(Diagnostic::error(format!(
            "--provider requires --model (for example: --provider {p} --model <pattern>)"
        )));
    }
    let cli = resolve_cli_model(
        provider,
        model_arg,
        parsed.thinking.as_deref(),
        api_key.is_some(),
        &config.registry,
    )?;
    diagnostics.extend(cli.warning.iter().map(Diagnostic::warning));
    diagnostics.extend(cli.error.iter().map(Diagnostic::error));
    if let Some(key) = api_key {
        match &cli.model {
            None => diagnostics.push(Diagnostic::error(
                "--api-key requires a model to be specified via --model, --provider/--model, or --models"
                    .to_string(),
            )),
            Some(m) => {
                if !config.registry.auth_is_ported(&m.provider)
                    || config.registry.availability_error.is_some()
                {
                    return Err(Decline("--api-key for this provider"));
                }
                config.registry.set_runtime_api_key(&m.provider, key, &env);
            }
        }
    }
    // With an unreadable credential only a prompt to an explicit model is ported; the original
    // crashes on the availability refresh of `--list-models`, among others.
    if config.registry.availability_error.is_some()
        && ((cli.model.is_none() && cli.error.is_none())
            || parsed.list_models.is_some()
            || parsed.help)
    {
        return Err(Decline("unreadable auth.json credential"));
    }
    let model = match cli.model.clone() {
        Some(m) => Some(m),
        None => find_initial_model(&config.registry, config.settings.default_model()).cloned(),
    };
    let no_models = no_models_message(&ctx.docs_dir);
    if model.is_none() {
        diagnostics.push(Diagnostic::warning(no_models.clone()));
    }
    let mut seen = Vec::new();
    diagnostics.retain(|d| {
        let new = !seen.contains(d);
        seen.push(d.clone());
        new
    });
    // Interactive mode shows warnings in the chat and exits on runtime errors; neither is in the slice yet.
    if interactive_run && !diagnostics.is_empty() {
        return Err(Decline("interactive: startup diagnostics"));
    }

    // `takeOverStdout()` sends console.log to stderr unless this is a plain metadata command.
    let metadata_to_stderr =
        mode != AppMode::Interactive && (parsed.print || parsed.mode.is_some());
    if parsed.help {
        for d in &diagnostics {
            out.diagnostic(d);
        }
        help::package_info(&ctx.docs_dir)?;
        let target = if metadata_to_stderr {
            &mut out.stderr
        } else {
            &mut out.stdout
        };
        target.push_str(help::MAIN);
        out.colored = true;
        return exit(out, 0);
    }
    if let Some(list) = &parsed.list_models {
        for d in &diagnostics {
            out.diagnostic(d);
        }
        let search = match list {
            ListModels::All => None,
            ListModels::Search(s) => Some(s.as_str()),
        };
        let text = list_models(&config.registry, search, &no_models)?;
        if metadata_to_stderr {
            out.stderr.push_str(&text);
        } else {
            out.stdout.push_str(&text);
        }
        return exit(out, 0);
    }

    let mut stdin_content = None;
    if mode != AppMode::Rpc && !ctx.stdin_is_tty {
        let bytes = read_stdin();
        let text = json::js_trim(&String::from_utf8_lossy(&bytes)).to_string();
        *stdin = Some(bytes);
        stdin_content = (!text.is_empty()).then_some(text);
    }
    let mut has_file_text = false;
    for file in &parsed.file_args {
        // resolveReadPath's fallbacks (~, macOS screenshot names, NFD, curly quotes) are not ported.
        let plain = file
            .bytes()
            .all(|b| (0x20..0x7f).contains(&b) && b != b'\'')
            && !file.starts_with(['~', '@']);
        if !plain || file.contains(" AM") || file.contains(" PM") {
            return Err(Decline("file argument"));
        }
        let path = resolve_path(&cwd, Path::new(file));
        match std::fs::metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                out.err(&format!("Error: File not found: {}", path.display()), true);
                return exit(out, 1);
            }
            Ok(meta) if meta.is_file() && std::fs::File::open(&path).is_ok() => {
                has_file_text |= meta.len() > 0
            }
            _ => return Err(Decline("file argument")),
        }
    }
    let mut messages = parsed.messages.clone();
    let mut parts: Vec<String> = stdin_content.into_iter().collect();
    if !messages.is_empty() {
        parts.push(messages.remove(0));
    }
    // The @file text is never empty when a file is: the initial message exists either way.
    let initial_message = (!parts.is_empty() || has_file_text).then(|| parts.concat());

    if mode != AppMode::Interactive || diagnostics.iter().any(|d| d.kind == DiagnosticKind::Error) {
        for d in &diagnostics {
            out.diagnostic(d);
        }
    }
    if diagnostics.iter().any(|d| d.kind == DiagnosticKind::Error) {
        return exit(out, 1);
    }

    let Some(model) = model else {
        if interactive_run {
            return Err(Decline("interactive: no model"));
        }
        // The session holds the agent's "unknown" placeholder model; the first prompt fails on it.
        if mode == AppMode::Rpc {
            return Err(Decline("no model in rpc mode"));
        }
        // Json mode prints the session header before the first prompt fails.
        if mode == AppMode::Json {
            let cwd = cwd.to_str().ok_or(Decline("path"))?;
            out.stdout
                .push_str(&super::ai::stringify(&super::session::session_header(cwd)));
            out.stdout.push('\n');
        }
        // The @file text, extension commands and templates are not ported.
        if has_file_text {
            return Err(Decline("file text prompt"));
        }
        let Some(first) = initial_message
            .iter()
            .filter(|m| !m.is_empty())
            .chain(&messages)
            .next()
        else {
            return exit(out, 0);
        };
        if first.is_empty() || first.starts_with('/') {
            return Err(Decline("prompt"));
        }
        out.err(
            &format!(
                "No API key found for the selected model.\n\n{}",
                login_help(&ctx.docs_dir)
            ),
            false,
        );
        return exit(out, 1);
    };
    let thinking_level = parsed.thinking.clone().or(cli.thinking_level);
    Ok(Startup::Ready(Box::new(Prepared {
        parsed,
        config,
        app_mode: mode,
        model,
        thinking_level,
        outcome: out,
        stdin: None,
        initial_message,
        messages,
        session,
    })))
}

/// `assertValidSessionId`: `/^[A-Za-z0-9](?:[A-Za-z0-9._-]*[A-Za-z0-9])?$/`.
fn is_valid_session_id(id: &str) -> bool {
    let b = id.as_bytes();
    let inner = |c: &u8| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-');
    !b.is_empty()
        && b[0].is_ascii_alphanumeric()
        && b[b.len() - 1].is_ascii_alphanumeric()
        && b.iter().all(inner)
}

/// `readSessionHeaderForDiscovery`: the first line that parses, if it is a session header with a string id.
/// shortcut: reads the whole file, where the original stops after the header line (at most 1 MiB); same result.
fn read_session_header(path: &Path) -> Option<serde_json::Value> {
    let text = std::fs::read(path).ok()?;
    let text = String::from_utf8_lossy(&text);
    let entry = text
        .split('\n')
        .filter(|l| !json::js_trim(l).is_empty())
        .find_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())?;
    (entry["type"] == "session" && entry["id"].is_string()).then_some(entry)
}

/// `findMostRecentSession(dir)` without a cwd filter: the `.jsonl` file with the latest mtime that has a header.
fn find_most_recent_session(dir: &Path) -> Option<PathBuf> {
    let mut files: Vec<(PathBuf, std::time::SystemTime)> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".jsonl"))
        .map(|e| {
            let path = e.path();
            let mtime = std::fs::metadata(&path).and_then(|m| m.modified());
            mtime.map(|m| (path, m))
        })
        .collect::<Result<_, _>>()
        .ok()?;
    // A stable sort, as Array.prototype.sort is: equal mtimes keep the directory order.
    files.sort_by_key(|f| std::cmp::Reverse(f.1));
    files
        .into_iter()
        .map(|(path, _)| path)
        .find(|path| read_session_header(path).is_some())
}

/// `SessionManager.findById(cwd, id)` in the default session dir.
fn find_session_by_id(dir: &Path, id: &str) -> Option<PathBuf> {
    std::fs::read_dir(dir).ok()?.flatten().find_map(|e| {
        let path = e.path();
        let jsonl = e.file_name().to_string_lossy().ends_with(".jsonl");
        (jsonl && read_session_header(&path).is_some_and(|h| h["id"] == id)).then_some(path)
    })
}

/// Whether `sessions` (the agent dir's `sessions`) holds a `.jsonl` file in any project folder.
fn has_session_files(sessions: &Path) -> bool {
    let Ok(dirs) = std::fs::read_dir(sessions) else {
        return false;
    };
    dirs.flatten().any(|dir| {
        std::fs::read_dir(dir.path()).map_or(
            dir.path().extension().is_some_and(|e| e == "jsonl"),
            |files| {
                files
                    .flatten()
                    .any(|f| f.path().extension().is_some_and(|e| e == "jsonl"))
            },
        )
    })
}

/// Applies [`Outcome::effects`] in order.
pub fn apply_effects(effects: &[Effect]) -> std::io::Result<()> {
    #[cfg(unix)]
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    for effect in effects {
        match effect {
            Effect::CreateDir { path, mode } => {
                if !path.exists() {
                    let mut builder = std::fs::DirBuilder::new();
                    builder.recursive(true);
                    #[cfg(unix)]
                    if let Some(mode) = mode {
                        builder.mode(*mode);
                    }
                    #[cfg(not(unix))]
                    let _ = mode;
                    builder.create(path)?;
                }
            }
            Effect::CreateFile {
                path,
                contents,
                mode,
            } => {
                let mut options = std::fs::OpenOptions::new();
                options.write(true).create_new(true);
                #[cfg(unix)]
                options.mode(*mode);
                #[cfg(not(unix))]
                let _ = mode;
                match options.open(path) {
                    Ok(mut file) => std::io::Write::write_all(&mut file, contents.as_bytes())?,
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                    Err(e) => return Err(e),
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAKE: &str = r#"{"providers": {"fake": {"baseUrl": "http://127.0.0.1:47811/v1", "api": "openai-completions", "apiKey": "test-key", "models": [{"id": "fake-1", "name": "Fake 1"}, {"id": "fake-2", "name": "Fake Two", "reasoning": true}]}}}"#;

    struct Case {
        dir: PathBuf,
    }

    impl Case {
        fn new(name: &str, models_json: Option<&str>) -> Case {
            let dir = std::env::temp_dir().join(format!("pi-config-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("agent")).unwrap();
            if let Some(text) = models_json {
                std::fs::write(dir.join("agent/models.json"), text).unwrap();
            }
            Case { dir }
        }

        fn run(&self, args: &[&str], stdin: &str) -> Startup {
            let env: HashMap<String, String> = [
                (
                    "HOME".to_string(),
                    self.dir.join("home").to_string_lossy().into_owned(),
                ),
                (AGENT_DIR_ENV.to_string(), "agent".to_string()),
                ("LANG".to_string(), "C.UTF-8".to_string()),
            ]
            .into();
            let ctx = Context {
                cwd: self.dir.clone(),
                env,
                stdin_is_tty: false,
                stdout_is_tty: false,
                docs_dir: "/docs".into(),
            };
            let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
            startup(&args, &ctx, &mut || stdin.as_bytes().to_vec())
        }

        fn exit(&self, args: &[&str]) -> Outcome {
            match self.run(args, "") {
                Startup::Exit(out) => out,
                other => panic!("{args:?}: {other:?}"),
            }
        }
    }

    impl Drop for Case {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn resources_allow_only_the_named_extra_agent_dir_files() {
        let case = Case::new("resources", Some(FAKE));
        let (agent, home) = (case.dir.join("agent"), case.dir.join("home"));
        let check =
            |also: &[&str]| check_resources(&agent, &case.dir, &home, also).map_err(|d| d.0);
        assert_eq!(check(&[]), Ok(()));
        std::fs::write(agent.join("trust.json"), "{}").unwrap();
        assert_eq!(check(&[]), Err("agent dir content"));
        assert_eq!(check(&["trust.json"]), Ok(()));
        std::fs::create_dir_all(agent.join("extensions")).unwrap();
        assert_eq!(check(&["trust.json"]), Err("agent dir content"));
        std::fs::remove_dir_all(agent.join("extensions")).unwrap();
        std::fs::create_dir_all(case.dir.join(".pi")).unwrap();
        assert_eq!(check(&["trust.json"]), Err("project .pi folder"));
    }

    const NO_MODELS: &str = "Warning: No models available. Use /login to log into a provider via OAuth or API key. See:\n  /docs/providers.md\n  /docs/models.md\n";

    #[test]
    fn argument_errors() {
        let case = Case::new("args", Some(FAKE));
        let out = case.exit(&["--mode", "xml", "-p", "hi"]);
        assert_eq!(
            (out.code, out.stderr.as_str()),
            (
                1,
                "Error: Invalid mode \"xml\". Valid values: text, json, rpc\n"
            )
        );
        assert!(out.effects.is_empty());
        assert_eq!(
            case.exit(&["-p", "--name"]).stderr,
            "Error: --name requires a value\n"
        );
        assert_eq!(
            case.exit(&["--no-session", "--name", " "]).stderr,
            "Error: --name requires a non-empty value\n"
        );
    }

    #[test]
    fn model_errors() {
        let case = Case::new("models", Some(FAKE));
        let out = case.exit(&["-p", "--no-session", "--model", "nope/none", "hi"]);
        assert_eq!(out.code, 1);
        assert_eq!(
            out.stderr,
            "Error: Model \"nope/none\" not found. Use --list-models to see available models.\n"
        );
        assert_eq!(out.effects.len(), 3);
        let out = case.exit(&["-p", "--no-session", "--provider", "fake", "hi"]);
        assert_eq!(
            out.stderr,
            "Error: --provider requires --model (for example: --provider fake --model <pattern>)\n"
        );
        let out = case.exit(&[
            "-p",
            "--no-session",
            "--model",
            "x y",
            "--thinking",
            "huge",
            "--frobnicate",
            "hi",
        ]);
        assert_eq!(
            out.stderr,
            "Warning: Invalid thinking level \"huge\". Valid values: off, minimal, low, medium, high, xhigh, max\n\
             Error: Unknown option: --frobnicate\n\
             Error: Model \"x y\" not found. Use --list-models to see available models.\n"
        );
        assert!(
            matches!(case.run(&["-p", "--no-session", "--model", "fake/fake-1", "hi"], ""), Startup::Ready(p) if p.model.id == "fake-1")
        );
    }

    #[test]
    fn bad_models_json_and_no_models() {
        let case = Case::new("bad", Some("{not json"));
        let out = case.exit(&["-p", "--no-session", "--model", "fake/fake-1", "hi"]);
        let file = case.dir.join("agent/models.json");
        assert_eq!(
            out.stderr,
            format!(
                "Warning: models.json error: Failed to parse models.json: Expected property name or '}}' in JSON at position 1 (line 1 column 2)\n\nFile: {}\n\
                 Error: Model \"fake/fake-1\" not found. Use --list-models to see available models.\n{NO_MODELS}",
                file.display()
            )
        );
        let out = case.exit(&["-p", "--no-session", "hi"]);
        assert_eq!(out.code, 1);
        assert!(out.stderr.ends_with("No API key found for the selected model.\n\nUse /login to log into a provider via OAuth or API key. See:\n  /docs/providers.md\n  /docs/models.md\n"));
        // No prompt at all: print mode ends without asking.
        assert_eq!(case.exit(&["--tools", "x"]).code, 0);
        assert!(matches!(
            case.run(&["-p", "/mcp"], ""),
            Startup::Decline { stdin: Some(_), .. }
        ));
        let out = case.exit(&["--mode", "json", "hi"]);
        assert!(
            out.stdout
                .starts_with(r#"{"type":"session","version":3,"id":""#)
        );
        assert!(out.stderr.contains("No API key found"));
        assert!(matches!(
            case.run(&["--mode", "rpc"], ""),
            Startup::Decline { .. }
        ));
    }

    #[test]
    fn list_models_paths() {
        let case = Case::new("list", Some(FAKE));
        let out = case.exit(&["--list-models"]);
        assert_eq!(out.code, 0);
        assert!(out.stdout.starts_with("provider  model "));
        assert_eq!(
            case.exit(&["--list-models", "two"]).stdout,
            "No models matching \"two\"\n"
        );
        let out = case.exit(&["-p", "--list-models"]);
        assert!(out.stdout.is_empty() && out.stderr.starts_with("provider"));
        let none = Case::new("none", None);
        let out = none.exit(&["--list-models"]);
        assert_eq!(out.stderr, NO_MODELS);
        assert_eq!(out.stdout, NO_MODELS.trim_start_matches("Warning: "));
    }

    #[test]
    fn declines_unclean_setups() {
        let case = Case::new("unclean", Some(FAKE));
        std::fs::write(case.dir.join("agent/settings.json"), r#"{"packages": []}"#).unwrap();
        assert!(matches!(
            case.run(&["--list-models"], ""),
            Startup::Decline {
                reason: "settings.json outside the ported keys",
                ..
            }
        ));
        std::fs::write(case.dir.join("agent/settings.json"), "{}").unwrap();
        std::fs::create_dir(case.dir.join("agent/extensions")).unwrap();
        assert!(matches!(
            case.run(&["--list-models"], ""),
            Startup::Decline {
                reason: "agent dir content",
                ..
            }
        ));
        assert!(env_is_clean(
            &[("ANTHROPIC_API_KEY".to_string(), "k".to_string())].into()
        ));
        assert!(!env_is_clean(
            &[("ANTHROPIC_BASE_URL".to_string(), "u".to_string())].into()
        ));
        let env: HashMap<String, String> = [("OPENAI_API_KEY".to_string(), "k".to_string())].into();
        assert!(!env_is_clean(&env));
        let env: HashMap<String, String> = [("LANG".to_string(), "cs_CZ.UTF-8".to_string())].into();
        assert!(!env_is_clean(&env));
        assert!(env_is_clean(
            &[("PI_OFFLINE".to_string(), "1".to_string())].into()
        ));
    }

    #[test]
    fn interactive_runs_only_with_the_opt_in() {
        let case = Case::new("interactive", Some(FAKE));
        let run = |args: &[&str], opt_in: bool| {
            let mut env: HashMap<String, String> = [
                (
                    "HOME".to_string(),
                    case.dir.join("home").to_string_lossy().into_owned(),
                ),
                (AGENT_DIR_ENV.to_string(), "agent".to_string()),
            ]
            .into();
            if opt_in {
                env.insert("PI_RUST_TUI".into(), "1".into());
            }
            let ctx = Context {
                cwd: case.dir.clone(),
                env,
                stdin_is_tty: true,
                stdout_is_tty: true,
                docs_dir: "/docs".into(),
            };
            let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
            startup(&args, &ctx, &mut Vec::new)
        };
        let args = ["--model", "fake/fake-1", "--no-session"];
        assert!(matches!(
            run(&args, false),
            Startup::Decline {
                reason: "interactive",
                ..
            }
        ));
        assert!(
            matches!(run(&args, true), Startup::Ready(p) if p.app_mode == AppMode::Interactive && p.model.id == "fake-1")
        );
        // A session of the cwd's default dir; `interactive::prepare` checks the rest.
        assert!(matches!(
            run(&["--model", "fake/fake-1"], true),
            Startup::Ready(p) if matches!(p.session, SessionTarget::NewIn(_))
        ));
        assert!(matches!(
            run(&["--model", "nope/none", "--no-session"], true),
            Startup::Decline {
                reason: "interactive: startup diagnostics",
                ..
            }
        ));
    }

    #[test]
    fn effects_create_missing_files() {
        let case = Case::new("effects", None);
        let out = case.exit(&["-p", "hi"]);
        apply_effects(&out.effects).unwrap();
        let agent = case.dir.join("agent");
        assert_eq!(
            std::fs::read_to_string(agent.join("auth.json")).unwrap(),
            "{}"
        );
        assert_eq!(
            std::fs::read_to_string(agent.join("models-store.json")).unwrap(),
            "{}"
        );
        assert!(
            std::fs::read_dir(agent.join("sessions"))
                .unwrap()
                .next()
                .is_some()
        );
    }
}
