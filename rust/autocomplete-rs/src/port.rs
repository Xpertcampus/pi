//! The Rust port of pi-tui's `CombinedAutocompleteProvider` (`packages/tui/src/autocomplete.ts`, in `port/provider.rs`),
//! recorded through `rust/autocomplete-wrap/wrap.ts` (ADR-015). `autocomplete` is that wrapper's scaffold, done the
//! same way: a real temporary tree, `HOME` injected as the provider's home, the fake fd from the wrapper's folder, and
//! the abort signal fired once a given fd run has started.

#![forbid(unsafe_code)]

mod fuzzy;
pub mod provider;
mod text;

use std::cell::RefCell;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use provider::{CombinedAutocompleteProvider, Signal, SlashCommand};
use text::{join, len16, slice};

const FAKE_FD: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../autocomplete-wrap/fake-fd");
const ROOT: &str = "{ROOT}";

/// Removes the temporary tree, after giving back the modes the case took away.
struct Cleanup {
    tmp: String,
    modes: Vec<String>,
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        for p in self.modes.iter().rev() {
            let _ = fs::set_permissions(p, fs::Permissions::from_mode(0o755));
        }
        let _ = fs::remove_dir_all(&self.tmp);
    }
}

/// `mkdtemp(<tmpdir>/pi-autocomplete-XXXXXX)`.
fn make_temp_dir() -> Result<String, String> {
    let base = std::env::temp_dir();
    let seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    for attempt in 0..100u128 {
        let dir = base.join(format!(
            "pi-autocomplete-{}-{:x}",
            std::process::id(),
            seed + attempt
        ));
        if fs::create_dir(&dir).is_ok() {
            return Ok(dir.to_string_lossy().into_owned());
        }
    }
    Err("Error: cannot create a temporary directory".into())
}

/// Fires once fd run `n` has written its arguments (or before the call).
struct Abort {
    before: bool,
    at: Option<String>,
}

impl Signal for Abort {
    fn aborted(&self) -> bool {
        self.before || self.at.as_ref().is_some_and(|p| Path::new(p).exists())
    }
}

fn io(e: std::io::Error) -> String {
    format!("Error: {e}")
}

fn unsub(v: &Value, root: &str) -> Value {
    match v {
        Value::String(s) => Value::String(s.replace(root, ROOT)),
        Value::Array(a) => Value::Array(a.iter().map(|x| unsub(x, root)).collect()),
        Value::Object(o) => {
            Value::Object(o.iter().map(|(k, x)| (k.clone(), unsub(x, root))).collect())
        }
        _ => v.clone(),
    }
}

/// Pushes `["fd", argv]` for each fd run since `runs`; returns the new count.
fn fd_runs(state: &str, runs: usize, events: &RefCell<Vec<Value>>, root: &str) -> usize {
    let mut n = runs;
    while let Ok(bytes) = fs::read(format!("{state}/args.{n}")) {
        let text = String::from_utf8_lossy(&bytes);
        let argv: Vec<&str> = text.split('\0').collect();
        let argv = &argv[..argv.len().saturating_sub(1)];
        events
            .borrow_mut()
            .push(json!(["fd", unsub(&json!(argv), root)]));
        n += 1;
    }
    n
}

fn str_field(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(String::from)
}

fn int(v: &Value) -> i64 {
    v.as_f64().map_or(0, |f| f as i64)
}

/// The cursor column in the real line: the written prefix expanded, plus any overshoot.
fn expand_col(written: &str, col: i64, sub: &dyn Fn(&str) -> String) -> i64 {
    if col < 0 {
        return col;
    }
    len16(&sub(&slice(written, 0, Some(col)))) + (col - len16(written)).max(0)
}

/// Port of `autocomplete` (`rust/autocomplete-wrap/wrap.ts:79`).
pub async fn autocomplete(setup: Value, ops: Vec<Value>) -> Result<Vec<Vec<Value>>, String> {
    let tmp = make_temp_dir()?;
    let mut cleanup = Cleanup {
        tmp: tmp.clone(),
        modes: Vec::new(),
    };
    let root = join(&tmp, "root");
    let sub = |s: &str| s.replace(ROOT, &root);
    let state = join(&tmp, "fd.d");
    let events: RefCell<Vec<Value>> = RefCell::new(Vec::new());

    fs::create_dir(&root).map_err(io)?;
    let tree = setup
        .get("tree")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for e in &tree {
        let name = e
            .as_str()
            .map(String::from)
            .or_else(|| str_field(e, "path"))
            .unwrap_or_default();
        let path = join(&root, &name);
        if !path.starts_with(&format!("{root}/")) {
            return Err(format!("Error: tree entry outside the tree: {name}"));
        }
        let link = str_field(e, "link");
        if !e.is_string() && link.is_none() {
            continue;
        }
        let parent = text::dirname(&path);
        if let Some(target) = link {
            fs::create_dir_all(&parent).map_err(io)?;
            symlink(sub(&target), &path).map_err(io)?;
        } else if name.ends_with('/') {
            fs::create_dir_all(&path).map_err(io)?;
        } else {
            fs::create_dir_all(&parent).map_err(io)?;
            fs::write(&path, "").map_err(io)?;
        }
    }
    for e in &tree {
        if let (Some(p), Some(mode)) = (str_field(e, "path"), e.get("mode").and_then(Value::as_u64))
        {
            let path = join(&root, &p);
            fs::set_permissions(&path, fs::Permissions::from_mode(mode as u32)).map_err(io)?;
            cleanup.modes.push(path);
        }
    }

    let fd = setup.get("fd").unwrap_or(&Value::Null);
    let fd_path = join(&tmp, "fd");
    fs::create_dir(&state).map_err(io)?;
    match fd {
        Value::String(s) if s == "noexec" => {
            fs::write(&fd_path, "#!/bin/sh\n").map_err(io)?;
            fs::set_permissions(&fd_path, fs::Permissions::from_mode(0o644)).map_err(io)?;
        }
        Value::Array(replies) => {
            symlink(FAKE_FD, &fd_path).map_err(io)?;
            for (i, r) in replies.iter().enumerate() {
                if let Some(out) = str_field(r, "out") {
                    fs::write(format!("{state}/out.{i}"), out).map_err(io)?;
                }
                if let Some(code) = r.get("code").and_then(Value::as_f64) {
                    fs::write(format!("{state}/code.{i}"), (code as i64).to_string())
                        .map_err(io)?;
                }
            }
        }
        _ => {}
    }

    let commands: Vec<SlashCommand> = setup
        .get("commands")
        .and_then(Value::as_array)
        .map(|a| a.as_slice())
        .unwrap_or_default()
        .iter()
        .map(|c| {
            let name = str_field(c, "name");
            let value = str_field(c, "value");
            let shown = name.clone().or_else(|| value.clone());
            let get_argument_completions =
                c.get("args").filter(|a| !a.is_null()).cloned().map(|args| {
                    let events = &events;
                    let shown = shown.clone();
                    Box::new(move |prefix: &str| {
                        events.borrow_mut().push(json!(["args", shown, prefix]));
                        if let Some(message) = str_field(&args, "throws") {
                            return Err(message);
                        }
                        let items = args.get("items").cloned().unwrap_or(Value::Null);
                        Ok(match items {
                            Value::Array(a) if args.get("filter") == Some(&Value::Bool(true)) => {
                                Value::Array(
                                    a.into_iter()
                                        .filter(|i| {
                                            i.get("value")
                                                .and_then(Value::as_str)
                                                .is_some_and(|v| v.starts_with(prefix))
                                        })
                                        .collect(),
                                )
                            }
                            other => other,
                        })
                    }) as provider::ArgumentCompletions
                });
            SlashCommand {
                name,
                value,
                description: str_field(c, "description"),
                argument_hint: str_field(c, "argumentHint"),
                get_argument_completions,
            }
        })
        .collect();
    let provider = CombinedAutocompleteProvider {
        commands,
        base_path: join(
            &root,
            setup.get("cwd").and_then(Value::as_str).unwrap_or(""),
        ),
        fd_path: (!fd.is_null()).then(|| fd_path.clone()),
        home: join(
            &root,
            setup.get("home").and_then(Value::as_str).unwrap_or("home"),
        ),
    };

    let mut runs = 0;
    for o in &ops {
        let written_lines: Vec<String> = o
            .get("lines")
            .and_then(Value::as_array)
            .map(|a| a.as_slice())
            .unwrap_or_default()
            .iter()
            .map(|l| l.as_str().unwrap_or("").to_string())
            .collect();
        let lines: Vec<String> = written_lines.iter().map(|l| sub(l)).collect();
        let line = int(&o["line"]);
        let written = usize::try_from(line)
            .ok()
            .and_then(|i| written_lines.get(i))
            .map_or("", String::as_str);
        let col = expand_col(written, int(&o["col"]), &sub);
        let op = o["op"].as_str().unwrap_or("");
        let event = match op {
            "getSuggestions" => {
                let abort = o.get("abort");
                let at = abort.and_then(Value::as_u64);
                if let Some(n) = at {
                    fs::write(format!("{state}/hang.{n}"), "").map_err(io)?;
                }
                let signal = Abort {
                    before: abort.and_then(Value::as_str) == Some("before"),
                    at: at.map(|n| format!("{state}/args.{n}")),
                };
                let force = o.get("force").and_then(Value::as_bool).unwrap_or(false);
                let result = provider.get_suggestions(&lines, line, col, &signal, force);
                runs = fd_runs(&state, runs, &events, &root);
                match result {
                    Ok(r) => json!([op, unsub(&r, &root)]),
                    Err(message) => json!(["error", message]),
                }
            }
            "applyCompletion" => {
                let item = &o["item"];
                let value = sub(item["value"].as_str().unwrap_or(""));
                let label = sub(item["label"].as_str().unwrap_or(""));
                let prefix = sub(o["prefix"].as_str().unwrap_or(""));
                let r = provider.apply_completion(&lines, line, col, &value, &label, &prefix);
                let out = &r.line;
                let back = if r.cursor_col >= 0 {
                    len16(&slice(out, 0, Some(r.cursor_col)).replace(&root, ROOT))
                        + (r.cursor_col - len16(out)).max(0)
                } else {
                    r.cursor_col
                };
                json!([op, { "lines": unsub(&json!(r.lines), &root), "cursorLine": r.cursor_line, "cursorCol": back }])
            }
            _ => json!([
                op,
                provider.should_trigger_file_completion(&lines, line, col)
            ]),
        };
        events.borrow_mut().push(event);
    }
    drop(provider);
    let events = events.into_inner();
    drop(cleanup);
    Ok(events
        .into_iter()
        .map(|e| e.as_array().cloned().unwrap_or_default())
        .collect())
}
