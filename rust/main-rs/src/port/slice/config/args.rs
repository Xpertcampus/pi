//! Port of `parseArgs` (`packages/coding-agent/src/cli/args.ts`) and `takeAgentDirArg`
//! (`cli/agent-dir-arg.ts`).

use super::resolve::{THINKING_LEVELS, is_valid_thinking_level};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiagnosticKind {
    Info,
    Warning,
    Error,
}

/// A startup diagnostic, printed as `Error: ...`, `Warning: ...` or a plain (dim) line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub kind: DiagnosticKind,
    pub message: String,
}

impl Diagnostic {
    pub fn error(message: impl Into<String>) -> Diagnostic {
        Diagnostic {
            kind: DiagnosticKind::Error,
            message: message.into(),
        }
    }

    pub fn warning(message: impl Into<String>) -> Diagnostic {
        Diagnostic {
            kind: DiagnosticKind::Warning,
            message: message.into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Text,
    Json,
    Rpc,
}

/// The value of an unknown `--flag` (a possible extension flag).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FlagValue {
    Bool,
    Str(String),
}

/// `--list-models` alone, or with a search pattern.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ListModels {
    All,
    Search(String),
}

/// `Args` from `cli/args.ts`; `None` / `false` where the original leaves a field undefined.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ParsedArgs {
    pub provider: Option<String>,
    pub model: Option<String>,
    pub api_key: Option<String>,
    pub system_prompt: Option<String>,
    pub append_system_prompt: Option<Vec<String>>,
    pub thinking: Option<String>,
    pub continue_session: bool,
    pub resume: bool,
    pub help: bool,
    pub version: bool,
    pub mode: Option<Mode>,
    pub name: Option<String>,
    pub no_session: bool,
    pub session: Option<String>,
    pub session_id: Option<String>,
    pub fork: Option<String>,
    pub session_dir: Option<String>,
    pub models: Option<Vec<String>>,
    pub tools: Option<Vec<String>>,
    pub exclude_tools: Option<Vec<String>>,
    pub no_tools: bool,
    pub no_builtin_tools: bool,
    pub extensions: Option<Vec<String>>,
    pub no_extensions: bool,
    pub no_mcp: bool,
    pub print: bool,
    pub export: Option<String>,
    pub no_skills: bool,
    pub skills: Option<Vec<String>>,
    pub prompt_templates: Option<Vec<String>>,
    pub no_prompt_templates: bool,
    pub themes: Option<Vec<String>>,
    pub use_theme: Option<String>,
    pub no_themes: bool,
    pub no_context_files: bool,
    pub list_models: Option<ListModels>,
    pub offline: bool,
    /// `regular` or `fullscreen`.
    pub tui_mode: Option<String>,
    pub verbose: bool,
    pub project_trust_override: Option<bool>,
    pub messages: Vec<String>,
    pub file_args: Vec<String>,
    /// In first-seen order; a repeated flag keeps its place and takes the last value (JS `Map`).
    pub unknown_flags: Vec<(String, FlagValue)>,
    pub resume_flags: Vec<String>,
    pub diagnostics: Vec<Diagnostic>,
}

impl ParsedArgs {
    fn set_unknown(&mut self, name: &str, value: FlagValue) {
        match self.unknown_flags.iter_mut().find(|(n, _)| n == name) {
            Some(entry) => entry.1 = value,
            None => self.unknown_flags.push((name.to_string(), value)),
        }
    }
}

const RESUME_FLAGS: &[&str] = &[
    "--tools",
    "-t",
    "--exclude-tools",
    "-xt",
    "--no-tools",
    "-nt",
    "--no-builtin-tools",
    "-nbt",
    "--extension",
    "-e",
    "--no-extensions",
    "-ne",
    "--no-mcp",
    "--skill",
    "--no-skills",
    "-ns",
    "--prompt-template",
    "--no-prompt-templates",
    "-np",
    "--theme",
    "--no-themes",
    "--no-context-files",
    "-nc",
    "--system-prompt",
    "--append-system-prompt",
    "--approve",
    "-a",
    "--no-approve",
    "-na",
    "--models",
];

/// `isToolModifier`: `+name` or `-name`.
fn is_tool_modifier(entry: &str) -> bool {
    entry.starts_with('+') || entry.starts_with('-')
}

/// `getToolListError` (`core/settings-manager.ts`).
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

fn comma_list(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(|s| super::json::js_trim(s).to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// `parseArgs(args)`.
pub fn parse_args(args: &[String]) -> ParsedArgs {
    let mut r = ParsedArgs::default();
    let n = args.len();
    let mut i = 0;
    while i < n {
        let arg = args[i].as_str();
        let flag_start = i;
        let has_next = i + 1 < n;
        match arg {
            "--" => {
                for positional in &args[i + 1..] {
                    match positional.strip_prefix('@') {
                        Some(file) => r.file_args.push(file.to_string()),
                        None => r.messages.push(positional.clone()),
                    }
                }
                break;
            }
            "--help" | "-h" => r.help = true,
            "--version" | "-v" => r.version = true,
            "--mode" => match args.get(i + 1) {
                None => r
                    .diagnostics
                    .push(Diagnostic::error("--mode requires text, json, or rpc")),
                Some(m) if m.starts_with('-') => r
                    .diagnostics
                    .push(Diagnostic::error("--mode requires text, json, or rpc")),
                Some(m) => {
                    i += 1;
                    match m.as_str() {
                        "text" => r.mode = Some(Mode::Text),
                        "json" => r.mode = Some(Mode::Json),
                        "rpc" => r.mode = Some(Mode::Rpc),
                        _ => r.diagnostics.push(Diagnostic::error(format!(
                            "Invalid mode \"{m}\". Valid values: text, json, rpc"
                        ))),
                    }
                }
            },
            "--continue" | "-c" => r.continue_session = true,
            "--resume" | "-r" => r.resume = true,
            "--provider" if has_next => {
                i += 1;
                r.provider = Some(args[i].clone());
            }
            "--model" if has_next => {
                i += 1;
                r.model = Some(args[i].clone());
            }
            "--api-key" if has_next => {
                i += 1;
                r.api_key = Some(args[i].clone());
            }
            "--system-prompt" if has_next => {
                i += 1;
                r.system_prompt = Some(args[i].clone());
            }
            "--append-system-prompt" if has_next => {
                i += 1;
                r.append_system_prompt
                    .get_or_insert_default()
                    .push(args[i].clone());
            }
            "--name" | "-n" => {
                if has_next {
                    i += 1;
                    r.name = Some(args[i].clone());
                } else {
                    r.diagnostics
                        .push(Diagnostic::error("--name requires a value"));
                }
            }
            "--no-session" => r.no_session = true,
            "--session" if has_next => {
                i += 1;
                r.session = Some(args[i].clone());
            }
            "--session-id" if has_next => {
                i += 1;
                r.session_id = Some(args[i].clone());
            }
            "--fork" if has_next => {
                i += 1;
                r.fork = Some(args[i].clone());
            }
            "--session-dir" if has_next => {
                i += 1;
                r.session_dir = Some(args[i].clone());
            }
            "--models" if has_next => {
                i += 1;
                r.models = Some(comma_list(&args[i]));
            }
            "--no-tools" | "-nt" => r.no_tools = true,
            "--no-builtin-tools" | "-nbt" => r.no_builtin_tools = true,
            "--tools" | "-t" if has_next => {
                i += 1;
                let tools = comma_list(&args[i]);
                match tool_list_error(&tools) {
                    Some(error) => r
                        .diagnostics
                        .push(Diagnostic::error(format!("{arg}: {error}"))),
                    None => r.tools = Some(tools),
                }
            }
            "--exclude-tools" | "-xt" if has_next => {
                i += 1;
                r.exclude_tools = Some(comma_list(&args[i]));
            }
            "--thinking" if has_next => {
                i += 1;
                let level = &args[i];
                if is_valid_thinking_level(level) {
                    r.thinking = Some(level.clone());
                } else {
                    r.diagnostics.push(Diagnostic::warning(format!(
                        "Invalid thinking level \"{level}\". Valid values: {}",
                        THINKING_LEVELS.join(", ")
                    )));
                }
            }
            "--print" | "-p" => {
                r.print = true;
                if let Some(next) = args.get(i + 1)
                    && !next.starts_with('@')
                    && (!next.starts_with('-') || next.starts_with("---"))
                {
                    r.messages.push(next.clone());
                    i += 1;
                }
            }
            "--export" if has_next => {
                i += 1;
                r.export = Some(args[i].clone());
            }
            "--extension" | "-e" if has_next => {
                i += 1;
                r.extensions.get_or_insert_default().push(args[i].clone());
            }
            "--no-extensions" | "-ne" => r.no_extensions = true,
            "--no-mcp" => r.no_mcp = true,
            "--skill" if has_next => {
                i += 1;
                r.skills.get_or_insert_default().push(args[i].clone());
            }
            "--prompt-template" if has_next => {
                i += 1;
                r.prompt_templates
                    .get_or_insert_default()
                    .push(args[i].clone());
            }
            "--theme" if has_next => {
                i += 1;
                r.themes.get_or_insert_default().push(args[i].clone());
            }
            "--use-theme" => match args.get(i + 1) {
                Some(name) if !name.starts_with('-') => {
                    r.use_theme = Some(name.clone());
                    i += 1;
                }
                _ => r
                    .diagnostics
                    .push(Diagnostic::error("--use-theme requires a theme name")),
            },
            "--no-skills" | "-ns" => r.no_skills = true,
            "--no-prompt-templates" | "-np" => r.no_prompt_templates = true,
            "--no-themes" => r.no_themes = true,
            "--no-context-files" | "-nc" => r.no_context_files = true,
            "--list-models" => match args.get(i + 1) {
                Some(next) if !next.starts_with('-') && !next.starts_with('@') => {
                    r.list_models = Some(ListModels::Search(next.clone()));
                    i += 1;
                }
                _ => r.list_models = Some(ListModels::All),
            },
            "--tui-mode" => match args.get(i + 1).map(String::as_str) {
                Some(mode @ ("regular" | "fullscreen")) => {
                    r.tui_mode = Some(mode.into());
                    i += 1;
                }
                None => r.diagnostics.push(Diagnostic::error(
                    "--tui-mode requires regular or fullscreen",
                )),
                Some(mode) if mode.starts_with('-') => r.diagnostics.push(Diagnostic::error(
                    "--tui-mode requires regular or fullscreen",
                )),
                Some(mode) => {
                    i += 1;
                    r.diagnostics.push(Diagnostic::error(format!(
                        "Invalid TUI mode \"{mode}\". Valid values: regular, fullscreen"
                    )));
                }
            },
            "--verbose" => r.verbose = true,
            "--approve" | "-a" => r.project_trust_override = Some(true),
            "--no-approve" | "-na" => r.project_trust_override = Some(false),
            "--offline" => r.offline = true,
            _ if arg.starts_with('@') => r.file_args.push(arg[1..].to_string()),
            _ if arg.starts_with("--") => match arg.find('=') {
                Some(eq) => r.set_unknown(&arg[2..eq], FlagValue::Str(arg[eq + 1..].to_string())),
                None => {
                    let name = &arg[2..];
                    match args.get(i + 1) {
                        Some(next) if !next.starts_with('-') && !next.starts_with('@') => {
                            r.set_unknown(name, FlagValue::Str(next.clone()));
                            i += 1;
                        }
                        _ => r.set_unknown(name, FlagValue::Bool),
                    }
                }
            },
            _ if arg.starts_with('-') => r
                .diagnostics
                .push(Diagnostic::error(format!("Unknown option: {arg}"))),
            _ => r.messages.push(arg.to_string()),
        }
        if RESUME_FLAGS.contains(&arg) {
            r.resume_flags.extend(args[flag_start..=i].iter().cloned());
        }
        i += 1;
    }
    r
}

/// `takeAgentDirArg`: the arguments without `--agent-dir <dir>`, and the last directory named.
pub fn take_agent_dir_arg(args: &[String]) -> Result<(Vec<String>, Option<String>), String> {
    let mut rest = Vec::new();
    let mut agent_dir = None;
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--" {
            rest.extend(args[i..].iter().cloned());
            break;
        }
        if arg != "--agent-dir" {
            rest.push(arg.clone());
            i += 1;
            continue;
        }
        i += 1;
        match args.get(i).filter(|d| !d.is_empty()) {
            Some(dir) => agent_dir = Some(dir.clone()),
            None => return Err("--agent-dir requires a directory".into()),
        }
        i += 1;
    }
    Ok((rest, agent_dir))
}

/// `normalizeSessionName`: the trimmed name, or `None` when blank.
pub fn normalize_session_name(value: &str) -> Option<String> {
    let name = super::json::js_trim(value);
    (!name.is_empty()).then(|| name.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> ParsedArgs {
        parse_args(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    fn errors(p: &ParsedArgs) -> Vec<&str> {
        p.diagnostics.iter().map(|d| d.message.as_str()).collect()
    }

    #[test]
    fn print_and_messages() {
        let p = parse(&[
            "-p",
            "--no-session",
            "--model",
            "fake/fake-1",
            "hi",
            "@a.txt",
            "--",
            "@b",
            "-x",
        ]);
        assert!(p.print && p.no_session);
        assert_eq!(p.model.as_deref(), Some("fake/fake-1"));
        assert_eq!(p.messages, ["hi", "-x"]);
        assert_eq!(p.file_args, ["a.txt", "b"]);
        // -p takes the next argument as a message unless it looks like a flag or a file.
        assert_eq!(parse(&["-p", "hi"]).messages, ["hi"]);
        assert_eq!(parse(&["-p", "---x"]).messages, ["---x"]);
        assert!(parse(&["-p", "--name"]).messages.is_empty());
    }

    #[test]
    fn mode_and_name_errors() {
        assert_eq!(
            errors(&parse(&["--mode", "xml"])),
            ["Invalid mode \"xml\". Valid values: text, json, rpc"]
        );
        assert_eq!(
            errors(&parse(&["--mode"])),
            ["--mode requires text, json, or rpc"]
        );
        assert_eq!(
            errors(&parse(&["--mode", "-p"])),
            ["--mode requires text, json, or rpc"]
        );
        assert_eq!(parse(&["--mode", "json"]).mode, Some(Mode::Json));
        assert_eq!(
            errors(&parse(&["-p", "--name"])),
            ["--name requires a value"]
        );
        assert_eq!(errors(&parse(&["-x"])), ["Unknown option: -x"]);
    }

    #[test]
    fn thinking_warning() {
        let p = parse(&["--thinking", "huge"]);
        assert_eq!(p.diagnostics[0].kind, DiagnosticKind::Warning);
        assert_eq!(
            p.diagnostics[0].message,
            "Invalid thinking level \"huge\". Valid values: off, minimal, low, medium, high, xhigh, max"
        );
        assert_eq!(
            parse(&["--thinking", "high"]).thinking.as_deref(),
            Some("high")
        );
    }

    #[test]
    fn list_models_and_unknown_flags() {
        assert_eq!(parse(&["--list-models"]).list_models, Some(ListModels::All));
        assert_eq!(
            parse(&["--list-models", "two"]).list_models,
            Some(ListModels::Search("two".into()))
        );
        assert_eq!(
            parse(&["--list-models", ""]).list_models,
            Some(ListModels::Search(String::new()))
        );
        assert_eq!(
            parse(&["--list-models", "-p"]).list_models,
            Some(ListModels::All)
        );
        let p = parse(&["--frobnicate", "hi", "--x=1", "--frobnicate"]);
        assert_eq!(
            p.unknown_flags,
            [
                ("frobnicate".to_string(), FlagValue::Bool),
                ("x".to_string(), FlagValue::Str("1".into()))
            ]
        );
        assert!(p.messages.is_empty());
        // A flag that needs a value and has none falls through to the unknown flags.
        assert_eq!(
            parse(&["--model"]).unknown_flags,
            [("model".to_string(), FlagValue::Bool)]
        );
    }

    #[test]
    fn tools_and_resume_flags() {
        let p = parse(&["-t", "read, grep,", "--models", "a,b", "-nc"]);
        assert_eq!(
            p.tools.as_deref(),
            Some(&["read".to_string(), "grep".to_string()][..])
        );
        assert_eq!(
            p.resume_flags,
            ["-t", "read, grep,", "--models", "a,b", "-nc"]
        );
        assert_eq!(
            errors(&parse(&["--tools", "+a,b"])),
            ["--tools: tool names cannot be mixed with +name or -name entries"]
        );
    }

    #[test]
    fn agent_dir_arg() {
        let a =
            |v: &[&str]| take_agent_dir_arg(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(
            a(&["--agent-dir", "x", "-p", "--", "--agent-dir"]).unwrap(),
            (
                vec!["-p".to_string(), "--".into(), "--agent-dir".into()],
                Some("x".into())
            )
        );
        assert_eq!(
            a(&["--agent-dir"]).unwrap_err(),
            "--agent-dir requires a directory"
        );
        assert_eq!(normalize_session_name("  "), None);
        assert_eq!(normalize_session_name(" a ").as_deref(), Some("a"));
    }
}
