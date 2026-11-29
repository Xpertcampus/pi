//! Glue from the front door to `main-rs`'s print-mode slice (rust/main-rs/SLICE.md).
//! A case the slice does not cover yet goes back to the original.

use std::collections::HashMap;
use std::ffi::OsString;
use std::io::{IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::ArgMatches;
use main_rs::port::slice::config::{self, AppMode, Context, Startup};
use main_rs::port::slice::{interactive, session};

/// The repository the original runs from (same as `original.rs`).
const ROOT: &str = match option_env!("RUST_ANYTHING_REPO") {
    Some(root) => root,
    None => concat!(env!("CARGO_MANIFEST_DIR"), "/../.."),
};

/// `getDocsPath()` of the original: the docs next to its `package.json`, symlinks resolved.
fn docs_dir() -> Option<PathBuf> {
    let package = std::fs::canonicalize(Path::new(ROOT).join("packages/coding-agent")).ok()?;
    package
        .join("package.json")
        .is_file()
        .then(|| package.join("docs"))
}

fn context() -> Option<Context> {
    let env: HashMap<String, String> = std::env::vars_os()
        .map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .collect::<Option<_>>()?;
    Some(Context {
        cwd: std::env::current_dir().ok()?,
        env,
        stdin_is_tty: std::io::stdin().is_terminal(),
        stdout_is_tty: std::io::stdout().is_terminal(),
        docs_dir: docs_dir()?,
    })
}

/// Appends why a run goes back to the original to the file `RUST_ANYTHING_WHY` names, if set.
fn why(reason: &str) {
    if let Some(path) = std::env::var_os("RUST_ANYTHING_WHY")
        && let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
    {
        let _ = writeln!(file, "{reason}");
    }
}

pub fn run(_command: &str, _matches: &ArgMatches) -> ExitCode {
    let argv: Vec<OsString> = std::env::args_os().collect();
    let args: Option<Vec<String>> = argv[1..]
        .iter()
        .map(|a| a.to_str().map(String::from))
        .collect();
    let (Some(args), Some(ctx)) = (args, context()) else {
        return crate::original::run(&argv[1..]);
    };
    let mut read_stdin = || {
        let mut buf = Vec::new();
        let _ = std::io::stdin().read_to_end(&mut buf);
        buf
    };
    let stdin = match config::startup(&args, &ctx, &mut read_stdin) {
        Startup::Exit(outcome) => {
            if config::apply_effects(&outcome.effects).is_ok() {
                let _ = std::io::stdout().write_all(outcome.stdout.as_bytes());
                let _ = std::io::stderr().write_all(outcome.stderr.as_bytes());
                return ExitCode::from(outcome.code);
            }
            None
        }
        // Interactive mode in Rust is opt-in (ADR-017): `config::startup` only gets here with `PI_RUST_TUI=1`.
        Startup::Ready(prepared)
            if prepared.app_mode == AppMode::Interactive
                && ctx.env.get("PI_RUST_TUI").is_some_and(|v| v == "1") =>
        {
            match interactive::prepare(&prepared, &ctx) {
                Ok(plan) => {
                    if config::apply_effects(&prepared.outcome.effects).is_ok() {
                        // main.ts's console output before the TUI starts (the `--session-id` warning).
                        let _ = std::io::stdout().write_all(prepared.outcome.stdout.as_bytes());
                        let _ = std::io::stderr().write_all(prepared.outcome.stderr.as_bytes());
                        interactive::run(plan, *prepared, ctx);
                    }
                    why("interactive: effects");
                }
                Err(session::Unsupported(reason)) => why(&reason),
            }
            prepared.stdin
        }
        Startup::Ready(prepared) => {
            // Each piece is flushed as written, as the original writes json events one by one.
            let mut write = |to: session::Stream, text: &str| {
                let mut out: Box<dyn Write> = match to {
                    session::Stream::Stdout => Box::new(std::io::stdout().lock()),
                    session::Stream::Stderr => Box::new(std::io::stderr().lock()),
                };
                let _ = out.write_all(text.as_bytes()).and_then(|()| out.flush());
            };
            if config::apply_effects(&prepared.outcome.effects).is_ok() {
                match session::run_print_mode(&prepared, &ctx, &mut write) {
                    Ok(code) => return ExitCode::from(code),
                    Err(session::Unsupported(reason)) => why(&reason),
                }
            }
            prepared.stdin
        }
        Startup::Decline { stdin, reason } => {
            why(reason);
            stdin
        }
    };
    match stdin {
        Some(input) => crate::original::run_with_stdin(&argv[1..], &input),
        None => crate::original::run(&argv[1..]),
    }
}
