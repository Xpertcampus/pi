// shared with autocomplete-rs: copied from rust/autocomplete-rs/src/port/provider.rs.
//! The Rust port of `CombinedAutocompleteProvider` (`packages/tui/src/autocomplete.ts`): slash commands and their
//! arguments, file paths from the filesystem (`std::fs`), and `@` fuzzy search through `fd` (`std::process`).
//! Filesystem and spawn errors (ENOENT, EACCES, ENOTDIR, ...) end in no suggestions, as in the original.

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::{Map, Value, json};

mod fuzzy;
pub use fuzzy::{fuzzy_filter, fuzzy_score as fuzzy_match};
mod text;

use self::text::{
    basename, dirname, has_separator, is_separator, is_token_start, join, len16, locale_compare,
    slice, trim, trim_start,
};

const PATH_DELIMITERS: [char; 5] = [' ', '\t', '"', '\'', '='];

/// `PATH_WRAPPERS`: an opening wrapper's closer.
fn closer(c: u8) -> Option<char> {
    match c {
        b'(' => Some(')'),
        b'[' => Some(']'),
        b'{' => Some('}'),
        b'<' => Some('>'),
        b'`' => Some('`'),
        _ => None,
    }
}

/// `getArgumentCompletions`: the items (any value; only an array of items counts), or the error it throws.
pub type ArgumentCompletions<'a> = Box<dyn Fn(&str) -> Result<Value, String> + 'a>;

/// A `SlashCommand` (`name`) or an `AutocompleteItem` (`value`) in the command list.
pub struct SlashCommand<'a> {
    /// `"name" in cmd`: the name, else the item's `value`.
    pub name: Option<String>,
    pub value: Option<String>,
    pub description: Option<String>,
    pub argument_hint: Option<String>,
    pub get_argument_completions: Option<ArgumentCompletions<'a>>,
}

impl SlashCommand<'_> {
    fn name(&self) -> &str {
        self.name.as_deref().or(self.value.as_deref()).unwrap_or("")
    }
}

/// `AbortSignal.aborted`.
pub trait Signal {
    fn aborted(&self) -> bool;
}

/// The result of `applyCompletion`; a line set past the end leaves holes (`None`). `line` is the new line, also when
/// `cursor_line` is negative (JS sets it as a property, outside the array).
pub struct Applied {
    pub lines: Vec<Option<String>>,
    pub line: String,
    pub cursor_line: i64,
    pub cursor_col: i64,
}

fn to_display_path(value: &str) -> String {
    value.replace('\\', "/")
}

fn escape_regex(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        if ".*+?^${}()|[]\\".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn build_fd_path_query(query: &str) -> String {
    let normalized = to_display_path(query);
    if !normalized.contains('/') {
        return escape_regex(&normalized);
    }
    let trimmed = normalized.trim_matches('/');
    if trimmed.is_empty() {
        return normalized;
    }
    const SEPARATOR: &str = "[\\\\/]";
    let mut pattern = trimmed
        .split('/')
        .filter(|s| !s.is_empty())
        .map(escape_regex)
        .collect::<Vec<_>>()
        .join(SEPARATOR);
    if normalized.ends_with('/') {
        pattern.push_str(SEPARATOR);
    }
    pattern
}

/// `text.slice(findLastDelimiter(text) + 1)`.
fn after_last_delimiter(text: &str) -> &str {
    let mut start = 0;
    for (i, c) in text.char_indices() {
        if PATH_DELIMITERS.contains(&c) || is_separator(c) {
            start = i + c.len_utf8();
        }
    }
    &text[start..]
}

fn strip_leading_wrappers(token: &str) -> &str {
    let mut result = token;
    while let Some(close) = result.bytes().next().and_then(closer) {
        if result[1..].contains(close) {
            break;
        }
        result = &result[1..];
    }
    result
}

/// `findUnclosedQuoteStart`, as a byte offset.
fn find_unclosed_quote_start(text: &str) -> Option<usize> {
    let mut start = None;
    for (i, _) in text.match_indices('"') {
        start = if start.is_some() { None } else { Some(i) };
    }
    start
}

fn is_token_start_at(text: &str, index: usize) -> bool {
    let bytes = text.as_bytes();
    let mut start = index;
    while start > 0 && closer(bytes[start - 1]).is_some() {
        start -= 1;
    }
    (start > 0 && PATH_DELIMITERS.iter().any(|&d| d as u8 == bytes[start - 1]))
        || is_token_start(&text[..start])
}

fn extract_quoted_prefix(text: &str) -> Option<&str> {
    let quote = find_unclosed_quote_start(text)?;
    if quote > 0 && text.as_bytes()[quote - 1] == b'@' {
        return is_token_start_at(text, quote - 1).then(|| &text[quote - 1..]);
    }
    is_token_start_at(text, quote).then(|| &text[quote..])
}

/// `parsePathPrefix`: `(rawPrefix, isAtPrefix, isQuotedPrefix)`.
fn parse_path_prefix(prefix: &str) -> (&str, bool, bool) {
    if let Some(rest) = prefix.strip_prefix("@\"") {
        (rest, true, true)
    } else if let Some(rest) = prefix.strip_prefix('"') {
        (rest, false, true)
    } else if let Some(rest) = prefix.strip_prefix('@') {
        (rest, true, false)
    } else {
        (prefix, false, false)
    }
}

fn build_completion_value(path: &str, is_at_prefix: bool, is_quoted_prefix: bool) -> String {
    let prefix = if is_at_prefix { "@" } else { "" };
    if is_quoted_prefix || has_separator(path) {
        format!("{prefix}\"{path}\"")
    } else {
        format!("{prefix}{path}")
    }
}

/// An fd result: the path as printed (directories end in `/`).
struct Found {
    path: String,
    is_directory: bool,
}

/// `walkDirectoryWithFd`: runs fd and waits for it, killing it when the signal aborts.
fn walk_directory_with_fd(
    base_dir: &str,
    fd_path: &str,
    query: &str,
    max_results: u32,
    signal: &dyn Signal,
    max_depth: Option<u32>,
) -> Vec<Found> {
    let mut args: Vec<String> = [
        "--base-directory",
        base_dir,
        "--max-results",
        &max_results.to_string(),
    ]
    .into_iter()
    .chain(["--type", "f", "--type", "d", "--follow", "--hidden"])
    .chain([
        "--exclude",
        ".git",
        "--exclude",
        ".git/*",
        "--exclude",
        ".git/**",
    ])
    .map(String::from)
    .collect();
    if let Some(depth) = max_depth {
        args.extend(["--max-depth".into(), depth.to_string()]);
    }
    if to_display_path(query).contains('/') {
        args.push("--full-path".into());
    }
    if !query.is_empty() {
        args.push(build_fd_path_query(query));
    }
    if signal.aborted() {
        return Vec::new();
    }
    // stderr is piped and never read by the original; nothing reads it here either.
    let Ok(mut child) = Command::new(fd_path)
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return Vec::new();
    };
    let reader = child.stdout.take().map(|mut out| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = out.read_to_end(&mut bytes);
            bytes
        })
    });
    let mut killed = false;
    let code = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.code(),
            Ok(None) => {}
            Err(_) => break None,
        }
        if !killed && signal.aborted() {
            let _ = child.kill();
            killed = true;
        }
        std::thread::sleep(Duration::from_millis(1));
    };
    let stdout = reader.and_then(|r| r.join().ok()).unwrap_or_default();
    let stdout = String::from_utf8_lossy(&stdout);
    if signal.aborted() || code != Some(0) || stdout.is_empty() {
        return Vec::new();
    }
    let mut results = Vec::new();
    for line in trim(&stdout).split('\n').filter(|l| !l.is_empty()) {
        let display = to_display_path(line);
        let is_directory = display.ends_with('/');
        let normalized = display.strip_suffix('/').unwrap_or(&display);
        if normalized == ".git" || normalized.starts_with(".git/") || normalized.contains("/.git/")
        {
            continue;
        }
        results.push(Found {
            path: display,
            is_directory,
        });
    }
    results
}

fn item(value: String, label: String, description: Option<String>) -> Value {
    let mut o = Map::new();
    o.insert("value".into(), Value::String(value));
    o.insert("label".into(), Value::String(label));
    if let Some(d) = description {
        o.insert("description".into(), Value::String(d));
    }
    Value::Object(o)
}

fn label_of(item: &Value) -> &str {
    item["label"].as_str().unwrap_or("")
}

/// `CombinedAutocompleteProvider`.
pub struct CombinedAutocompleteProvider<'a> {
    pub commands: Vec<SlashCommand<'a>>,
    pub base_path: String,
    pub fd_path: Option<String>,
    /// `os.homedir()`.
    pub home: String,
}

impl CombinedAutocompleteProvider<'_> {
    /// `getSuggestions`: `{ items, prefix }` or `null`; `Err` when an argument callback throws.
    pub fn get_suggestions(
        &self,
        lines: &[String],
        cursor_line: i64,
        cursor_col: i64,
        signal: &dyn Signal,
        force: bool,
    ) -> Result<Value, String> {
        let current = line_at(lines, cursor_line);
        let text = slice(current, 0, Some(cursor_col));

        if let Some(at) = self.extract_at_prefix(&text) {
            let (raw, _, quoted) = parse_path_prefix(at);
            let items = self.get_fuzzy_file_suggestions(raw, quoted, signal);
            return Ok(if items.is_empty() {
                Value::Null
            } else {
                json!({ "items": items, "prefix": at })
            });
        }

        let command_text = trim_start(&text);
        if !force && command_text.starts_with('/') {
            let Some(space) = command_text.find(' ') else {
                return Ok(self.command_suggestions(command_text));
            };
            let name = &command_text[1..space];
            let argument = &command_text[space + 1..];
            let Some(callback) = self
                .commands
                .iter()
                .find(|c| c.name() == name)
                .and_then(|c| c.get_argument_completions.as_ref())
            else {
                return Ok(Value::Null);
            };
            let items = callback(argument)?;
            return Ok(match items {
                Value::Array(a) if !a.is_empty() => json!({ "items": a, "prefix": argument }),
                _ => Value::Null,
            });
        }

        let Some(path) = extract_path_prefix(&text, force) else {
            return Ok(Value::Null);
        };
        let items = self.get_file_suggestions(path);
        Ok(if items.is_empty() {
            Value::Null
        } else {
            json!({ "items": items, "prefix": path })
        })
    }

    fn command_suggestions(&self, command_text: &str) -> Value {
        let prefix = &command_text[1..];
        let items: Vec<(&str, Option<String>)> = self
            .commands
            .iter()
            .map(|c| {
                let desc = c.description.clone().unwrap_or_default();
                let full = match c.argument_hint.as_deref().filter(|h| !h.is_empty()) {
                    Some(hint) if !desc.is_empty() => format!("{hint} — {desc}"),
                    Some(hint) => hint.to_string(),
                    None => desc,
                };
                (c.name(), Some(full).filter(|d| !d.is_empty()))
            })
            .collect();
        let bare: Vec<&str> = items
            .iter()
            .map(|(n, _)| n.strip_prefix("skill:").unwrap_or(n))
            .collect();
        let mut order = fuzzy_filter(&bare, prefix);
        let skills: Vec<usize> = (0..items.len())
            .filter(|i| items[*i].0.starts_with("skill:") && !order.contains(i))
            .collect();
        let skill_names: Vec<&str> = skills.iter().map(|&i| items[i].0).collect();
        order.extend(
            fuzzy_filter(&skill_names, prefix)
                .into_iter()
                .map(|k| skills[k]),
        );
        if order.is_empty() {
            return Value::Null;
        }
        let out: Vec<Value> = order
            .iter()
            .map(|&i| item(items[i].0.into(), items[i].0.into(), items[i].1.clone()))
            .collect();
        json!({ "items": out, "prefix": command_text })
    }

    /// `applyCompletion`.
    pub fn apply_completion(
        &self,
        lines: &[String],
        cursor_line: i64,
        cursor_col: i64,
        value: &str,
        label: &str,
        prefix: &str,
    ) -> Applied {
        let current = line_at(lines, cursor_line);
        let before = slice(current, 0, Some(cursor_col - len16(prefix)));
        let after = slice(current, cursor_col, None);
        let quoted = prefix.starts_with('"') || prefix.starts_with("@\"");
        let after = if quoted && value.ends_with('"') && after.starts_with('"') {
            &after[1..]
        } else {
            &after[..]
        };
        let before_len = len16(&before);
        let value_len = len16(value);
        let is_directory = label.ends_with('/');
        let offset = if is_directory && value.ends_with('"') {
            value_len - 1
        } else {
            value_len
        };

        let (new_line, col) =
            if prefix.starts_with('/') && trim(&before).is_empty() && !prefix[1..].contains('/') {
                (
                    format!("{before}/{value} {after}"),
                    before_len + value_len + 2,
                )
            } else if prefix.starts_with('@') {
                let suffix = if is_directory { "" } else { " " };
                (
                    format!("{before}{value}{suffix}{after}"),
                    before_len + offset + len16(suffix),
                )
            } else {
                // Command arguments and file paths complete alike.
                (format!("{before}{value}{after}"), before_len + offset)
            };
        let mut new_lines: Vec<Option<String>> = lines.iter().cloned().map(Some).collect();
        if let Ok(i) = usize::try_from(cursor_line) {
            if i >= new_lines.len() {
                new_lines.resize(i + 1, None);
            }
            new_lines[i] = Some(new_line.clone());
        }
        Applied {
            lines: new_lines,
            line: new_line,
            cursor_line,
            cursor_col: col,
        }
    }

    fn extract_at_prefix<'t>(&self, text: &'t str) -> Option<&'t str> {
        if let Some(quoted) = extract_quoted_prefix(text).filter(|q| q.starts_with("@\"")) {
            return Some(quoted);
        }
        Some(strip_leading_wrappers(after_last_delimiter(text))).filter(|t| t.starts_with('@'))
    }

    fn expand_home_path(&self, path: &str) -> String {
        if let Some(rest) = path.strip_prefix("~/") {
            let expanded = join(&self.home, rest);
            if path.ends_with('/') && !expanded.ends_with('/') {
                format!("{expanded}/")
            } else {
                expanded
            }
        } else if path == "~" {
            self.home.clone()
        } else {
            path.to_string()
        }
    }

    /// `resolveScopedFuzzyQuery`: `(baseDir, query, displayBase)`.
    fn resolve_scoped_fuzzy_query(&self, raw_query: &str) -> Option<(String, String, String)> {
        let normalized = to_display_path(raw_query);
        let slash = normalized.rfind('/')?;
        let display_base = &normalized[..=slash];
        let query = &normalized[slash + 1..];
        let base_dir = if display_base.starts_with("~/") {
            self.expand_home_path(display_base)
        } else if display_base.starts_with('/') {
            display_base.to_string()
        } else {
            join(&self.base_path, display_base)
        };
        if !std::fs::metadata(&base_dir).is_ok_and(|m| m.is_dir()) {
            return None;
        }
        Some((base_dir, query.into(), display_base.into()))
    }

    fn get_file_suggestions(&self, prefix: &str) -> Vec<Value> {
        let (raw, is_at, is_quoted) = parse_path_prefix(prefix);
        let expanded = if raw.starts_with('~') {
            self.expand_home_path(raw)
        } else {
            raw.to_string()
        };
        let is_root =
            matches!(raw, "" | "./" | "../" | "~" | "~/" | "/") || (is_at && raw.is_empty());
        let absolute = raw.starts_with('~') || expanded.starts_with('/');
        let (search_dir, search_prefix) = if is_root || raw.ends_with('/') {
            (
                if absolute {
                    expanded.clone()
                } else {
                    join(&self.base_path, &expanded)
                },
                String::new(),
            )
        } else {
            let dir = dirname(&expanded);
            (
                if absolute {
                    dir
                } else {
                    join(&self.base_path, &dir)
                },
                basename(&expanded).to_string(),
            )
        };

        let Ok(read) = std::fs::read_dir(&search_dir) else {
            return Vec::new();
        };
        // libuv lists a directory sorted by byte order.
        let mut entries: Vec<(String, std::fs::FileType)> = Vec::new();
        for entry in read {
            let Ok(entry) = entry else { return Vec::new() };
            let Ok(file_type) = entry.file_type() else {
                return Vec::new();
            };
            entries.push((entry.file_name().to_string_lossy().into_owned(), file_type));
        }
        entries.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));

        let search_lower = search_prefix.to_lowercase();
        let mut suggestions = Vec::new();
        for (name, file_type) in entries {
            if !name.to_lowercase().starts_with(&search_lower) {
                continue;
            }
            let is_directory = file_type.is_dir()
                || (file_type.is_symlink()
                    && std::fs::metadata(join(&search_dir, &name)).is_ok_and(|m| m.is_dir()));
            let relative = if raw.ends_with('/') {
                format!("{raw}{name}")
            } else if raw.contains('/') || raw.contains('\\') {
                if let Some(home_relative) = raw.strip_prefix("~/") {
                    let dir = dirname(home_relative);
                    format!(
                        "~/{}",
                        if dir == "." {
                            name.clone()
                        } else {
                            join(&dir, &name)
                        }
                    )
                } else if raw.starts_with('/') {
                    let dir = dirname(raw);
                    if dir == "/" {
                        format!("/{name}")
                    } else {
                        format!("{dir}/{name}")
                    }
                } else {
                    let joined = join(&dirname(raw), &name);
                    if raw.starts_with("./") && !joined.starts_with("./") {
                        format!("./{joined}")
                    } else {
                        joined
                    }
                }
            } else if raw.starts_with('~') {
                format!("~/{name}")
            } else {
                name.clone()
            };
            let relative = to_display_path(&relative);
            let path_value = if is_directory {
                format!("{relative}/")
            } else {
                relative
            };
            let label = if is_directory {
                format!("{name}/")
            } else {
                name
            };
            suggestions.push(item(
                build_completion_value(&path_value, is_at, is_quoted),
                label,
                None,
            ));
        }
        suggestions.sort_by(|a, b| {
            let (a, b) = (label_of(a), label_of(b));
            b.ends_with('/')
                .cmp(&a.ends_with('/'))
                .then_with(|| locale_compare(a, b))
        });
        suggestions
    }

    fn get_fuzzy_file_suggestions(
        &self,
        query: &str,
        is_quoted: bool,
        signal: &dyn Signal,
    ) -> Vec<Value> {
        let Some(fd_path) = self.fd_path.as_deref().filter(|_| !signal.aborted()) else {
            return Vec::new();
        };
        let scoped = self.resolve_scoped_fuzzy_query(query);
        let (base_dir, fd_query) = match &scoped {
            Some((dir, q, _)) => (dir.as_str(), q.as_str()),
            None => (self.base_path.as_str(), query),
        };
        // `getBaseDirSuggestions` checks the signal before running fd; so does the walk.
        let mut entries = walk_directory_with_fd(base_dir, fd_path, fd_query, 100, signal, Some(1));
        let recursive = walk_directory_with_fd(base_dir, fd_path, fd_query, 100, signal, None);
        let mut seen: std::collections::HashSet<String> =
            entries.iter().map(|e| e.path.clone()).collect();
        entries.extend(
            recursive
                .into_iter()
                .filter(|e| seen.insert(e.path.clone())),
        );
        if signal.aborted() {
            return Vec::new();
        }

        let mut scored: Vec<(Found, i32)> = entries
            .into_iter()
            .map(|e| {
                let score = if fd_query.is_empty() {
                    1
                } else {
                    score_entry(&e.path, fd_query, e.is_directory)
                };
                (e, score)
            })
            .filter(|(_, s)| *s > 0)
            .collect();
        let depth = |p: &str| {
            to_display_path(p)
                .split('/')
                .filter(|s| !s.is_empty())
                .count()
        };
        scored.sort_by(|(a, sa), (b, sb)| {
            sb.cmp(sa)
                .then_with(|| depth(&a.path).cmp(&depth(&b.path)))
                .then_with(|| len16(&a.path).cmp(&len16(&b.path)))
                .then_with(|| locale_compare(&a.path, &b.path))
        });

        scored
            .into_iter()
            .take(20)
            .map(|(Found { path, is_directory }, _)| {
                let without_slash = if is_directory {
                    slice(&path, 0, Some(-1))
                } else {
                    path
                };
                let display = match &scoped {
                    Some((_, _, base)) if base == "/" => {
                        format!("/{}", to_display_path(&without_slash))
                    }
                    Some((_, _, base)) => format!(
                        "{}{}",
                        to_display_path(base),
                        to_display_path(&without_slash)
                    ),
                    None => without_slash.clone(),
                };
                let name = basename(&without_slash);
                let completion = if is_directory {
                    format!("{display}/")
                } else {
                    display.clone()
                };
                let label = if is_directory {
                    format!("{name}/")
                } else {
                    name.to_string()
                };
                item(
                    build_completion_value(&completion, true, is_quoted),
                    label,
                    Some(display),
                )
            })
            .collect()
    }

    /// `shouldTriggerFileCompletion`.
    pub fn should_trigger_file_completion(
        &self,
        lines: &[String],
        cursor_line: i64,
        cursor_col: i64,
    ) -> bool {
        let text = slice(line_at(lines, cursor_line), 0, Some(cursor_col));
        let t = trim(&text);
        !(t.starts_with('/') && !t.contains(' '))
    }
}

/// `lines[cursorLine] || ""`.
fn line_at(lines: &[String], cursor_line: i64) -> &str {
    usize::try_from(cursor_line)
        .ok()
        .and_then(|i| lines.get(i))
        .map_or("", String::as_str)
}

fn extract_path_prefix(text: &str, force: bool) -> Option<&str> {
    if let Some(quoted) = extract_quoted_prefix(text) {
        return Some(quoted);
    }
    let prefix = strip_leading_wrappers(after_last_delimiter(text));
    if force || prefix.contains('/') || prefix.starts_with('.') || prefix.starts_with("~/") {
        return Some(prefix);
    }
    (prefix.is_empty() && !text.is_empty() && is_token_start(text)).then_some(prefix)
}

fn score_entry(file_path: &str, query: &str, is_directory: bool) -> i32 {
    let file_name = basename(file_path).to_lowercase();
    let query = query.to_lowercase();
    let score = if file_name == query {
        100
    } else if file_name.starts_with(&query) {
        80
    } else if file_name.contains(&query) {
        50
    } else if file_path.to_lowercase().contains(&query) {
        30
    } else {
        0
    };
    if is_directory && score > 0 {
        score + 10
    } else {
        score
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefixes() {
        assert_eq!(build_fd_path_query("src/ma"), "src[\\\\/]ma");
        assert_eq!(build_fd_path_query("a.b/"), "a\\.b[\\\\/]");
        assert_eq!(strip_leading_wrappers("(~/Dev"), "~/Dev");
        assert_eq!(strip_leading_wrappers("(group)/pa"), "(group)/pa");
        assert_eq!(extract_quoted_prefix("see @\"my fo"), Some("@\"my fo"));
        assert_eq!(extract_quoted_prefix("x\"my"), None);
        assert_eq!(extract_path_prefix("hello ", false), Some(""));
        assert_eq!(extract_path_prefix("hello", false), None);
        assert_eq!(after_last_delimiter("看，src/"), "src/");
        assert_eq!(score_entry("src/", "src", true), 110);
    }
}

#[cfg(test)]
mod argument_tests {
    use super::*;

    #[test]
    fn argument_completions_answer_after_the_space() {
        let levels = ["off".to_string(), "high".to_string()];
        let p = CombinedAutocompleteProvider {
            commands: vec![SlashCommand {
                name: Some("thinking".into()),
                value: None,
                description: None,
                argument_hint: None,
                get_argument_completions: Some(Box::new(move |prefix: &str| {
                    let texts: Vec<&str> = levels.iter().map(String::as_str).collect();
                    Ok(fuzzy_filter(&texts, prefix)
                        .into_iter()
                        .map(|i| json!({"value": levels[i]}))
                        .collect())
                })),
            }],
            base_path: ".".into(),
            fd_path: None,
            home: String::new(),
        };
        struct No;
        impl Signal for No {
            fn aborted(&self) -> bool {
                false
            }
        }
        let r = p
            .get_suggestions(&["/thinking HI".into()], 0, 12, &No, false)
            .unwrap();
        assert_eq!(r["items"][0]["value"], "high");
    }
}
