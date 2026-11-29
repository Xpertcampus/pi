use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
#[cfg(not(unix))]
use std::process::ExitStatus;
use std::process::{Command, ExitCode};

const ROOT: &str = match option_env!("RUST_ANYTHING_REPO") {
    Some(root) => root,
    None => concat!(env!("CARGO_MANIFEST_DIR"), "/../.."),
};
const RUN: &[&str] = &["node", "packages/coding-agent/dist/cli.js"];
const FALLBACK_LOG: &str = "RUST_ANYTHING_FALLBACK_LOG";
const ORIGINAL_BASE: &str = "RUST_ANYTHING_ORIGINAL_BASE";

/// Where an installed package finds `node_modules/...`: the folder its launcher resolved the
/// original from, else the nearest one above this binary while it sits inside `node_modules`.
fn installed(word: &str) -> Option<OsString> {
    if !word.starts_with("node_modules/") {
        return None;
    }
    if let Some(base) = std::env::var_os(ORIGINAL_BASE) {
        let path = Path::new(&base).join(word);
        if path.exists() {
            return Some(path.into_os_string());
        }
    }
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    if !exe.components().any(|c| c.as_os_str() == "node_modules") {
        return None;
    }
    exe.ancestors()
        .skip(1)
        .map(|dir| dir.join(word))
        .find(|path| path.exists())
        .map(PathBuf::into_os_string)
}

fn resolve(word: &str) -> OsString {
    if word.starts_with('-') {
        return word.into();
    }
    if let Some(path) = installed(word) {
        return path;
    }
    let path = Path::new(ROOT).join(word);
    let looks_like_path = word.contains('/') || word.contains('\\') || path.is_file();
    if looks_like_path && path.exists() {
        return std::path::absolute(&path).unwrap_or(path).into_os_string();
    }
    word.into()
}

fn log() -> Option<std::fs::File> {
    let path = std::env::var_os(FALLBACK_LOG)?;
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .ok()
}

/// Tells `rust-anything app replay` this build counts its fallbacks, even when it makes none.
pub fn report_fallbacks() {
    let _ = log();
}

/// Runs the original with the same arguments, stdin and environment, and passes its output and
/// exit code through. Each call is one fallback.
pub fn run(args: &[OsString]) -> ExitCode {
    run_with(args, None)
}

/// For glue that read stdin and then declines the case: runs the original with `input` as its
/// stdin. Each call is one fallback.
#[allow(dead_code)]
pub fn run_with_stdin(args: &[OsString], input: &[u8]) -> ExitCode {
    run_with(args, Some(input))
}

fn run_with(args: &[OsString], input: Option<&[u8]>) -> ExitCode {
    if let Some(mut file) = log() {
        let line: Vec<String> = args
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let _ = writeln!(file, "{}", line.join(" "));
    }
    let Some((program, rest)) = RUN.split_first() else {
        return ExitCode::from(127);
    };
    let mut command = Command::new(resolve(program));
    command.args(rest.iter().map(|w| resolve(w))).args(args);
    #[cfg(windows)]
    if Path::new(program)
        .file_stem()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            ["python", "python3", "py"]
                .iter()
                .any(|candidate| name.eq_ignore_ascii_case(candidate))
        })
        && std::env::var_os("PYTHONIOENCODING").is_none()
    {
        command.env("PYTHONIOENCODING", "utf-8");
    }
    // Unix: become the original (exec), so signals, the exit code and the process tree are its
    // own; a parent waiting on it would die on SIGTERM and leave it orphaned on the tty.
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        if let Some(input) = input {
            match stdin_file(input) {
                Ok(file) => {
                    command.stdin(file);
                }
                Err(e) => {
                    eprintln!("front door: cannot pass stdin to the original: {e}");
                    return ExitCode::from(127);
                }
            }
        }
        let e = command.exec();
        eprintln!(
            "front door: cannot run the original `{}`: {e}",
            RUN.join(" ")
        );
        ExitCode::from(127)
    }
    #[cfg(not(unix))]
    run_child(command, input)
}

/// `input` in an unlinked temp file, read from the start: the stdin of the exec'd original.
#[cfg(unix)]
fn stdin_file(input: &[u8]) -> std::io::Result<std::fs::File> {
    use std::io::{Seek, SeekFrom};
    let path = std::env::temp_dir().join(format!(
        "pi-front-door-stdin-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&path)?;
    let _ = std::fs::remove_file(&path);
    file.write_all(input)?;
    file.seek(SeekFrom::Start(0))?;
    Ok(file)
}

/// Windows has no exec: run the original as a child and pass its exit code through.
#[cfg(not(unix))]
fn run_child(mut command: Command, input: Option<&[u8]>) -> ExitCode {
    let status = match input {
        None => command.status(),
        Some(input) => command
            .stdin(std::process::Stdio::piped())
            .spawn()
            .and_then(|mut child| {
                if let Some(mut pipe) = child.stdin.take() {
                    let _ = pipe.write_all(input);
                }
                child.wait()
            }),
    };
    match status {
        Ok(status) => ExitCode::from(exit_code(status)),
        Err(e) => {
            eprintln!(
                "front door: cannot run the original `{}`: {e}",
                RUN.join(" ")
            );
            ExitCode::from(127)
        }
    }
}

#[cfg(not(unix))]
fn exit_code(status: ExitStatus) -> u8 {
    if let Some(code) = status.code() {
        return (code & 0xff) as u8;
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            return (128 + signal) as u8;
        }
    }
    1
}
