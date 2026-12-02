//! `core/bash-executor.ts`: a user `!` command run for the session (`executeBash`), its output sanitized as it
//! streams, kept to twice the byte limit, cut to the tail, and saved whole to a temp file once it is long.

use std::io::Write;

use super::ansi::{sanitize_binary_output, split_incomplete_ansi_suffix, strip_ansi};
use super::tools::ToolContext;
use super::tools::bash::{Utf8Decoder, create_output_file_path, run_user_command};
use super::tools::truncate::{DEFAULT_MAX_BYTES, DEFAULT_MAX_LINES, truncate_tail};

/// `BashResult`.
pub struct BashResult {
    pub output: String,
    /// None when cancelled.
    pub exit_code: Option<i64>,
    pub cancelled: bool,
    pub truncated: bool,
    pub full_output_path: Option<String>,
    pub full_output_error: Option<String>,
}

/// `createOutputFileStream("pi-bash", ".log")`: `Err` once opening or a write failed (a partial file is removed).
struct OutputFile {
    path: String,
    file: Result<std::fs::File, String>,
}

impl OutputFile {
    fn create() -> OutputFile {
        use std::os::unix::fs::OpenOptionsExt;
        let path = create_output_file_path("pi-bash", ".log");
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .map_err(|e| super::tools::path_utils::fs_error(&e, "open", Some(&path)));
        OutputFile { path, file }
    }

    fn write(&mut self, text: &str) {
        if let Ok(file) = &mut self.file
            && let Err(e) = file.write_all(text.as_bytes())
        {
            let _ = std::fs::remove_file(&self.path);
            self.file = Err(e.to_string());
        }
    }
}

/// `executeBashWithOperations(command, cwd, createLocalBashOperations(), { onChunk, signal })`. `Err` is the error
/// the original throws when the command could not run (it is not thrown after an abort).
pub fn execute_bash(
    command: &str,
    ctx: &ToolContext,
    aborted: &dyn Fn() -> bool,
    on_chunk: &mut dyn FnMut(&str),
) -> Result<BashResult, String> {
    let max_output_units = DEFAULT_MAX_BYTES * 2;
    let mut chunks: std::collections::VecDeque<String> = Default::default();
    // outputBytes counts `text.length`: UTF-16 units.
    let mut output_units: u64 = 0;
    let mut discarded = false;
    let mut temp: Option<OutputFile> = None;
    let mut total_bytes: u64 = 0;
    let mut decoder = Utf8Decoder::default();
    let mut pending_ansi = String::new();
    let mut append_text = |raw: &str, temp: &mut Option<OutputFile>, total_bytes: u64| {
        let text = sanitize_binary_output(&strip_ansi(raw)).replace('\r', "");
        if text.is_empty() {
            return;
        }
        if total_bytes > DEFAULT_MAX_BYTES && temp.is_none() {
            let mut file = OutputFile::create();
            for chunk in &chunks {
                file.write(chunk);
            }
            *temp = Some(file);
        }
        if let Some(file) = temp.as_mut() {
            file.write(&text);
        }
        output_units += text.encode_utf16().count() as u64;
        chunks.push_back(text.clone());
        while output_units > max_output_units && chunks.len() > 1 {
            if let Some(removed) = chunks.pop_front() {
                output_units -= removed.encode_utf16().count() as u64;
                discarded = true;
            }
        }
        on_chunk(&text);
    };
    let resolved = match ctx
        .shell_command_prefix
        .as_deref()
        .filter(|p| !p.is_empty())
    {
        Some(prefix) => format!("{prefix}\n{command}"),
        None => command.to_string(),
    };
    let exit = run_user_command(&resolved, ctx, aborted, &mut |data| {
        total_bytes += data.len() as u64;
        let text = format!("{pending_ansi}{}", decoder.decode(data, true));
        let (complete, pending) = split_incomplete_ansi_suffix(&text);
        let complete = complete.to_string();
        pending_ansi = pending.to_string();
        append_text(&complete, &mut temp, total_bytes);
    });
    let exit_code = match exit {
        Ok(code) => code,
        Err(e) if !aborted() => return Err(e),
        Err(_) => None,
    };
    let cancelled = aborted();
    let rest = format!("{pending_ansi}{}", decoder.decode(&[], false));
    append_text(&rest, &mut temp, total_bytes);
    drop(append_text);
    let full: String = chunks.iter().map(String::as_str).collect();
    let truncation = truncate_tail(&full, DEFAULT_MAX_LINES, DEFAULT_MAX_BYTES);
    if truncation.truncated && temp.is_none() {
        let mut file = OutputFile::create();
        for chunk in &chunks {
            file.write(chunk);
        }
        temp = Some(file);
    }
    let truncated = discarded || truncation.truncated;
    let (full_output_path, full_output_error) = match temp {
        Some(OutputFile { path, file: Ok(_) }) => (Some(path), None),
        Some(OutputFile { file: Err(e), .. }) if truncated => (None, Some(e)),
        _ => (None, None),
    };
    Ok(BashResult {
        output: if truncation.truncated {
            truncation.content
        } else {
            full
        },
        exit_code: if cancelled { None } else { exit_code },
        cancelled,
        truncated,
        full_output_path,
        full_output_error,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_is_sanitized_and_streamed() {
        let dir = std::env::temp_dir();
        let ctx = ToolContext::new(&dir);
        let mut chunks = String::new();
        let result = execute_bash(
            "printf 'a\\033[31mb\\r\\n'; exit 3",
            &ctx,
            &|| false,
            &mut |c| chunks.push_str(c),
        );
        let result = result.unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(result.output, "ab\n");
        assert_eq!(chunks, "ab\n");
        assert_eq!(result.exit_code, Some(3));
        assert!(!result.cancelled && !result.truncated && result.full_output_path.is_none());
        let cancelled = execute_bash("sleep 5", &ctx, &|| true, &mut |_| {});
        let cancelled = cancelled.unwrap_or_else(|e| panic!("{e}"));
        assert!(cancelled.cancelled && cancelled.exit_code.is_none());
    }
}
