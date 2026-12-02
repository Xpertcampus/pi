//! Runs the Rust tools (`main_rs::port::slice::tools`) on the cases of
//! `tests/golden/tools.golden.json`, which `tests/golden/gen.mjs` recorded from the TS tools, and
//! compares the results byte for byte after normalizing temp paths.
//! Regenerate the goldens with `node rust/main-rs/tests/golden/gen.mjs`.

use base64::Engine;
use main_rs::port::slice::tools::{self, SessionEnv, ToolContext};
use serde_json::{Map, Value, json};
use std::cell::RefCell;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;

fn find_rg() -> Option<String> {
    if let Ok(rg) = std::env::var("PI_GOLDEN_RG") {
        return Some(rg);
    }
    let path = std::env::var("PATH").unwrap_or_default();
    for dir in path.split(':').filter(|d| !d.is_empty()) {
        let candidate = Path::new(dir).join("rg");
        if candidate.is_file() {
            return Some(candidate.to_string_lossy().into_owned());
        }
    }
    std::env::var("CLAUDE_CODE_EXECPATH").ok()
}

fn fill(text: &str, root: &Path, rg: &str) -> String {
    text.replace("{{ROOT}}", &root.to_string_lossy())
        .replace("{{RG}}", rg)
}

fn build(entries: &[Value], root: &Path, rg: &str) {
    fs::create_dir_all(root).unwrap();
    let mut chmods = Vec::new();
    for entry in entries {
        let file = root.join(entry["path"].as_str().unwrap());
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        if entry["dir"] == true {
            fs::create_dir_all(&file).unwrap();
        } else if let Some(target) = entry["symlink"].as_str() {
            std::os::unix::fs::symlink(target, &file).unwrap();
        } else if let Some(b64) = entry["base64"].as_str() {
            fs::write(
                &file,
                base64::engine::general_purpose::STANDARD
                    .decode(b64)
                    .unwrap(),
            )
            .unwrap();
        } else if let Some(repeat) = entry["repeat"].as_str() {
            fs::write(
                &file,
                repeat.repeat(entry["count"].as_u64().unwrap() as usize),
            )
            .unwrap();
        } else {
            fs::write(&file, fill(entry["text"].as_str().unwrap(), root, rg)).unwrap();
        }
        if let Some(mode) = entry["mode"].as_u64() {
            chmods.push((file, mode));
        }
    }
    for (file, mode) in chmods {
        fs::set_permissions(file, fs::Permissions::from_mode(mode as u32)).unwrap();
    }
}

/// Node's `os.tmpdir()`.
fn tmpdir() -> String {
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

/// `normalize` of gen.mjs.
fn normalize(json: &str, root: &Path, agent: &Path) -> String {
    let real_root = fs::canonicalize(root).unwrap();
    let mut out = json.to_string();
    for (from, to) in [
        (agent.to_string_lossy().into_owned(), "<AGENT>"),
        (real_root.to_string_lossy().into_owned(), "<ROOT>"),
        (root.to_string_lossy().into_owned(), "<ROOT>"),
        (tmpdir(), "<TMP>"),
        (std::env::var("HOME").unwrap_or_default(), "<HOME>"),
    ] {
        if !from.is_empty() {
            out = out.replace(&from, to);
        }
    }
    let mut result = String::new();
    let mut rest = out.as_str();
    while let Some(i) = rest.find("pi-bash-") {
        result.push_str(&rest[..i]);
        let after = &rest[i + 8..];
        let hex = after
            .bytes()
            .take_while(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            .count();
        if hex == 16 && after[16..].starts_with(".log") {
            result.push_str("pi-bash-<HEX>.log");
            rest = &after[20..];
        } else {
            result.push_str("pi-bash-");
            rest = after;
        }
    }
    result.push_str(rest);
    let key = "\"wall_time_seconds\":";
    let mut out = String::new();
    let mut rest = result.as_str();
    while let Some(i) = rest.find(key) {
        out.push_str(&rest[..i + key.len()]);
        let after = &rest[i + key.len()..];
        let n = after
            .bytes()
            .take_while(|b| b.is_ascii_digit() || b"-+.e".contains(b))
            .count();
        out.push('0');
        rest = &after[n..];
    }
    out.push_str(rest);
    out
}

#[test]
fn tools_match_typescript_goldens() {
    let golden: Value = serde_json::from_str(
        &fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/tools.golden.json"),
        )
        .unwrap(),
    )
    .unwrap();
    let rg = find_rg();
    let base = std::env::temp_dir().join(format!("pi-tools-golden-rs-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let only = std::env::var("GOLDEN_CASE").ok();
    let (mut passed, mut skipped) = (0, 0);
    let mut failures = Vec::new();
    for (index, case) in golden["cases"].as_array().unwrap().iter().enumerate() {
        let name = case["name"].as_str().unwrap();
        if only.as_deref().is_some_and(|o| o != name) {
            continue;
        }
        let options = &case["options"];
        let needs_rg = options["bin"].get("rg").is_some();
        if needs_rg && rg.is_none() {
            skipped += 1;
            continue;
        }
        let rg = rg.clone().unwrap_or_default();
        let case_dir: PathBuf = base.join(index.to_string());
        let root = case_dir.join("root");
        let agent = case_dir.join("agent");
        build(
            golden["fixtures"][case["fixture"].as_str().unwrap()]
                .as_array()
                .unwrap(),
            &root,
            &rg,
        );
        fs::create_dir_all(agent.join("bin")).unwrap();
        if let Some(bin) = options["bin"].as_object() {
            for (tool, script) in bin {
                let file = agent.join("bin").join(tool);
                fs::write(&file, fill(script.as_str().unwrap(), &root, &rg)).unwrap();
                fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
            }
        }
        let chmods: Vec<(String, u32)> = options["chmod"]
            .as_object()
            .map(|m| {
                m.iter()
                    .map(|(k, v)| (k.clone(), v.as_u64().unwrap() as u32))
                    .collect()
            })
            .unwrap_or_default();
        for (file, mode) in &chmods {
            fs::set_permissions(root.join(file), fs::Permissions::from_mode(*mode)).unwrap();
        }
        let cwd = root.join(options["cwd"].as_str().unwrap_or(""));
        let args: Value =
            serde_json::from_str(&fill(&case["args"].to_string(), &root, &rg)).unwrap();

        let updates: Rc<RefCell<Vec<Value>>> = Rc::default();
        let mut ctx = ToolContext::new(&cwd);
        ctx.agent_dir = agent.clone();
        ctx.offline = options["offline"] == true;
        ctx.env
            .retain(|(k, _)| k != "PI_OFFLINE" && k != "PI_CODING_AGENT_DIR");
        ctx.env.push((
            "PI_CODING_AGENT_DIR".into(),
            agent.to_string_lossy().into_owned(),
        ));
        if let Some(path) = options["path"].as_str() {
            ctx.env.retain(|(k, _)| k != "PATH");
            ctx.env.push(("PATH".into(), path.into()));
        }
        ctx.auto_resize_images = options["autoResize"] != false;
        ctx.model_without_images = options["modelWithoutImages"].as_str().map(String::from);
        ctx.shell_command_prefix = options["commandPrefix"].as_str().map(String::from);
        ctx.shell_path = options["shellPath"].as_str().map(String::from);
        if let Some(s) = options["session"].as_object() {
            ctx.session_env = Some(SessionEnv {
                session_id: s["sessionId"].as_str().unwrap().into(),
                session_file: s["sessionFile"].as_str().map(String::from),
                model: Some((
                    s["provider"].as_str().unwrap().into(),
                    s["model"].as_str().unwrap().into(),
                )),
                thinking_level: s["thinkingLevel"].as_str().map(String::from),
            });
        }
        if options["updates"] == true {
            let sink = updates.clone();
            ctx.on_update = Some(Box::new(move |u| sink.borrow_mut().push(u)));
        }
        let outcome = tools::execute(case["tool"].as_str().unwrap(), &args, &mut ctx);
        drop(ctx);
        for (file, _) in &chmods {
            fs::set_permissions(root.join(file), fs::Permissions::from_mode(0o755)).unwrap();
        }
        let expected = &case["expected"];
        let outcome = match (outcome, expected.is_null()) {
            (Err(_), true) => {
                passed += 1;
                continue;
            }
            (Err(e), false) => {
                failures.push(format!("{name}: unsupported in Rust: {}", e.0));
                continue;
            }
            (Ok(o), true) => {
                failures.push(format!("{name}: expected Unsupported, got {}", o.result));
                continue;
            }
            (Ok(o), false) => o,
        };
        let mut files = Map::new();
        for file in options["after"].as_array().into_iter().flatten() {
            let file = file.as_str().unwrap();
            let content = fs::read(root.join(file))
                .map(|b| Value::String(base64::engine::general_purpose::STANDARD.encode(b)))
                .unwrap_or(Value::Null);
            files.insert(file.into(), content);
        }
        let mut actual =
            json!({"result": outcome.result, "isError": outcome.is_error, "files": files});
        if options["updates"] == true {
            actual["updates"] = Value::Array(updates.borrow().clone());
        }
        let actual = normalize(&serde_json::to_string(&actual).unwrap(), &root, &agent);
        let expected = serde_json::to_string(expected).unwrap();
        if actual == expected {
            passed += 1;
        } else {
            let at = actual
                .bytes()
                .zip(expected.bytes())
                .take_while(|(a, b)| a == b)
                .count();
            let from = actual[..at]
                .char_indices()
                .rev()
                .nth(80)
                .map_or(0, |(i, _)| i);
            failures.push(format!(
                "{name}: differs at byte {at}\n  rust: {}\n  ts:   {}",
                actual[from..].chars().take(300).collect::<String>(),
                expected[from.min(expected.len())..]
                    .chars()
                    .take(300)
                    .collect::<String>()
            ));
        }
    }
    let _ = fs::remove_dir_all(&base);
    eprintln!(
        "tools golden: {passed} passed, {} failed, {skipped} skipped (no ripgrep)",
        failures.len()
    );
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

#[test]
fn definitions_match_typescript() {
    let golden: Value = serde_json::from_str(
        &fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/tools.golden.json"),
        )
        .unwrap(),
    )
    .unwrap();
    let names = [
        "read",
        "bash",
        "edit",
        "write",
        "grep",
        "find",
        "ls",
        "powershell",
    ];
    let defs = tools::definitions(Path::new("/"), &names);
    assert_eq!(
        serde_json::to_string(&defs).unwrap(),
        serde_json::to_string(&golden["definitions"]).unwrap()
    );
}
