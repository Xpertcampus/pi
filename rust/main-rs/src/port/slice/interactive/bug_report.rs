//! `/bug`'s report (`core/bug-report.ts`): the metadata with credentials redacted, the failed turns, and the zip
//! archive Export as Zip writes (`utils/zip.ts`).
//! shortcut: the upload is not ported; the flow says so instead.

use std::collections::HashMap;
use std::io::Write;
use std::path::Path;
use std::sync::LazyLock;

use serde_json::{Map, Value, json};

use super::super::config::models::Model;

pub const CUSTOM_ENTRY_TYPE: &str = "pi.bug-report";
const SCHEMA_VERSION: u32 = 1;
const REDACTED: &str = "<redacted>";

pub const DISCLAIMER: &str = "This report goes to the Pi developers (Earendil) and is not shared publicly. It includes your pi version, operating system, the current model and provider configuration (without API keys), loaded extensions, settings, and provider error diagnostics from this session.";
pub const TRANSCRIPT_NOTE: &str = "The transcript contains your messages, model output, tool calls and their results, including file contents and command output read during this session.";

/// `isSensitiveKey(key)`: camelCase words split with `_`, then the non-unicode `i` regex, which folds ASCII only.
fn is_sensitive_key(key: &str) -> bool {
    static SENSITIVE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
            "(?:^|[-_])(?:api[-_]?key|secret|token|password|passwd|credential|authorization|cookie)(?:$|[-_])",
        )
        .expect("valid pattern")
    });
    let mut split = String::with_capacity(key.len() + 4);
    let mut after_lower = false;
    for c in key.chars() {
        if after_lower && c.is_ascii_uppercase() {
            split.push('_');
        }
        after_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
        split.push(c.to_ascii_lowercase());
    }
    SENSITIVE.is_match(&split)
}

/// The length of a `[a-z][a-z0-9+.-]*:` prefix (any case).
fn scheme_len(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    if !b.first()?.is_ascii_alphabetic() {
        return None;
    }
    let n = b
        .iter()
        .position(|c| !(c.is_ascii_alphanumeric() || b"+.-".contains(c)))?;
    (b[n] == b':').then_some(n + 1)
}

/// `redactUrl(value)`: credentials and secret-looking query parameters removed from a URL, through a nested
/// `scheme:` prefix; anything else as it is.
pub fn redact_url(value: &str) -> String {
    // /^([a-z][a-z0-9+.-]*:)([a-z][a-z0-9+.-]*:\/\/.*)$/i: `.` stops at line terminators.
    if let Some(n) = scheme_len(value) {
        let rest = &value[n..];
        let nested = scheme_len(rest).is_some_and(|m| rest[m..].starts_with("//"))
            && !rest.contains(['\n', '\r', '\u{2028}', '\u{2029}']);
        if nested {
            return format!("{}{}", &value[..n], redact_url(rest));
        }
    }
    let Ok(mut url) = url::Url::parse(value) else {
        return value.to_string();
    };
    let mut changed = false;
    if !url.username().is_empty() || url.password().is_some_and(|p| !p.is_empty()) {
        let _ = url.set_username("");
        let _ = url.set_password(None);
        changed = true;
    }
    // `for (const key of searchParams.keys()) searchParams.set(key, REDACTED)`: the iterator is live, and `set`
    // drops the later pairs of that name.
    let mut pairs: Vec<(String, String)> = url.query_pairs().into_owned().collect();
    let mut i = 0;
    let mut query_changed = false;
    while i < pairs.len() {
        let name = pairs[i].0.clone();
        if is_sensitive_key(&name) {
            let first = pairs.iter().position(|(k, _)| *k == name).unwrap_or(i);
            pairs[first].1 = REDACTED.into();
            let mut seen = 0;
            pairs.retain(|(k, _)| {
                seen += usize::from(*k == name);
                *k != name || seen == 1
            });
            query_changed = true;
        }
        i += 1;
    }
    if query_changed {
        url.query_pairs_mut().clear().extend_pairs(&pairs);
        changed = true;
    }
    if changed {
        url.to_string()
    } else {
        value.to_string()
    }
}

/// `redactJsonValue(value)`: values under sensitive keys replaced, URLs in strings redacted.
pub fn redact_json(value: &Value) -> Value {
    fn walk(key: &str, value: &Value) -> Value {
        match value {
            Value::Null => Value::Null,
            _ if is_sensitive_key(key) => json!(REDACTED),
            Value::String(s) => json!(redact_url(s)),
            Value::Array(items) => items
                .iter()
                .enumerate()
                .map(|(i, v)| walk(&i.to_string(), v))
                .collect(),
            Value::Object(map) => {
                Value::Object(map.iter().map(|(k, v)| (k.clone(), walk(k, v))).collect())
            }
            other => other.clone(),
        }
    }
    walk("", value)
}

/// `redactSettings(settings)`: without the tracking and device ids.
pub fn redact_settings(settings: &Value) -> Value {
    let mut settings = settings.clone();
    if let Some(map) = settings.as_object_mut() {
        map.remove("trackingId");
        map.remove("deviceId");
    }
    redact_json(&settings)
}

/// `uname` field `flag` (`os.release()`, `os.version()`), empty where there is no `uname`.
fn uname(flag: &str) -> String {
    std::process::Command::new("uname")
        .arg(flag)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim_end().to_string())
        .unwrap_or_default()
}

/// `collectEnvironment()`. `process.env` holds `PI_CODING_AGENT`, which the original's setup sets.
fn environment(env: &HashMap<String, String>, version: &str) -> Value {
    use super::super::ai;
    let get = |name: &str| env.get(name).filter(|v| !v.is_empty());
    let mut pi_names: Vec<&str> = env
        .keys()
        .map(String::as_str)
        .chain(["PI_CODING_AGENT"])
        .filter(|k| k.starts_with("PI_"))
        .collect();
    pi_names.sort_unstable();
    pi_names.dedup();
    let shell = get("SHELL")
        .and_then(|s| s.split(['/', '\\']).next_back())
        .filter(|s| !s.is_empty());
    let ssh = ["SSH_CONNECTION", "SSH_CLIENT", "SSH_TTY"]
        .iter()
        .any(|n| get(n).is_some());
    json!({
        "version": version,
        "userAgent": ai::user_agent_for(version),
        "runtime": ai::runtime(),
        "platform": ai::node_platform(),
        "arch": ai::node_arch(),
        "osRelease": uname("-r"),
        "osVersion": uname("-v"),
        "shell": shell,
        "terminal": {
            "term": get("TERM"),
            "program": get("TERM_PROGRAM"),
            "programVersion": get("TERM_PROGRAM_VERSION"),
            "colorterm": get("COLORTERM"),
            "tmux": get("TMUX").is_some(),
            "ssh": ssh,
            "ci": get("CI").is_some(),
        },
        "piEnvironmentVariables": pi_names,
    })
}

/// `describeModel(model)`: absent fields stay absent, as `JSON.stringify` drops `undefined`.
fn describe_model(model: &Model) -> Value {
    let raw = &model.raw;
    let mut out = Map::new();
    for key in ["provider", "id", "name", "api"] {
        if let Some(v) = raw.get(key) {
            out.insert(key.into(), v.clone());
        }
    }
    out.insert("baseUrl".into(), json!(redact_url(&model.base_url)));
    for key in ["reasoning", "input", "contextWindow", "maxTokens"] {
        if let Some(v) = raw.get(key) {
            out.insert(key.into(), v.clone());
        }
    }
    let truthy = |key: &str| {
        raw.get(key)
            .filter(|v| !matches!(v, Value::Null | Value::Bool(false)))
    };
    out.insert(
        "samplingParams".into(),
        truthy("samplingParams").map_or(Value::Null, redact_json),
    );
    out.insert(
        "compat".into(),
        truthy("compat").map_or(Value::Null, redact_json),
    );
    out.insert(
        "thinkingLevelMap".into(),
        raw.get("thinkingLevelMap").cloned().unwrap_or(Value::Null),
    );
    let mut headers: Vec<&String> = raw["headers"]
        .as_object()
        .map(|h| h.keys().collect())
        .unwrap_or_default();
    headers.sort_unstable();
    out.insert("headerNames".into(), json!(headers));
    Value::Object(out)
}

/// The built-in extensions `builtInExtensions` loads, each hidden.
/// shortcut: other extensions make the Rust TUI decline at startup, so these are always the whole list.
const BUILTIN_EXTENSIONS: [&str; 4] = ["llama.cpp", "codemode", "tool-search", "mcp"];

/// What `collectBugReportMetadata(options)` reads besides the environment.
pub struct Metadata<'a> {
    pub id: String,
    pub created_at: String,
    pub hint: Option<String>,
    /// `{id, included, summaryIncluded, messageCount, cwd?}`.
    pub session: Value,
    pub model: &'a Model,
    /// `describeProvider`, its base URL not yet redacted.
    pub provider: Option<Value>,
    pub thinking_level: &'a str,
    pub global_settings: Value,
}

impl Metadata<'_> {
    /// `collectBugReportMetadata(options)`. Project settings are always `{}`: the Rust TUI declines a project
    /// settings file.
    pub fn to_json(&self, env: &HashMap<String, String>, version: &str) -> Value {
        let hint = self
            .hint
            .as_deref()
            .map(|h| h.trim_matches(tui_rs::utils::is_js_space))
            .filter(|h| !h.is_empty());
        let provider = self.provider.clone().map(|mut p| {
            p["baseUrl"] = json!(redact_url(p["baseUrl"].as_str().unwrap_or_default()));
            p
        });
        let extensions: Vec<Value> = BUILTIN_EXTENSIONS
            .iter()
            .map(|name| {
                json!({"path": format!("builtin:{name}"), "source": "builtin", "scope": "temporary",
                "origin": "top-level", "hidden": true})
            })
            .collect();
        json!({
            "schemaVersion": SCHEMA_VERSION,
            "id": self.id,
            "createdAt": self.created_at,
            "hint": hint,
            "environment": environment(env, version),
            "session": self.session,
            "model": describe_model(self.model),
            "provider": provider,
            "thinkingLevel": self.thinking_level,
            "extensions": extensions,
            "extensionErrors": [],
            "settings": {"global": redact_settings(&self.global_settings), "project": {}},
        })
    }
}

/// `collectBugReportDiagnostics(sessionManager, crashes)`: the failed assistant turns, without their content.
pub fn diagnostics(entries: &[Value], session_id: &str, crashes: Vec<Value>) -> Value {
    let mut assistant = Vec::new();
    let mut assistant_count = 0;
    for entry in entries {
        let message = &entry["message"];
        if entry["type"] != "message" || message["role"] != "assistant" {
            continue;
        }
        assistant_count += 1;
        let diagnostics = message
            .get("diagnostics")
            .filter(|d| !d.is_null())
            .cloned()
            .unwrap_or(json!([]));
        let error_message = message
            .get("errorMessage")
            .filter(|e| !matches!(e, Value::Null | Value::Bool(false)) && *e != "");
        if diagnostics.as_array().is_some_and(Vec::is_empty)
            && !matches!(message["stopReason"].as_str(), Some("error" | "aborted"))
            && error_message.is_none()
        {
            continue;
        }
        let mut turn = Map::new();
        turn.insert("entryId".into(), entry["id"].clone());
        turn.insert("timestamp".into(), entry["timestamp"].clone());
        for key in [
            "provider",
            "model",
            "api",
            "stopReason",
            "rawStopReason",
            "errorMessage",
        ] {
            if let Some(v) = message.get(key) {
                turn.insert(key.into(), v.clone());
            }
        }
        turn.insert("diagnostics".into(), diagnostics);
        assistant.push(Value::Object(turn));
    }
    json!({
        "schemaVersion": SCHEMA_VERSION,
        "sessionId": session_id,
        "entryCount": entries.len(),
        "assistantMessageCount": assistant_count,
        "assistant": assistant,
        "crashes": crashes,
    })
}

/// `readCrashLog()` of `<agent dir>/crashes.json`, each record without `notified`.
pub fn read_crash_log(agent_dir: &Path) -> Vec<Value> {
    let text = std::fs::read_to_string(agent_dir.join("crashes.json")).unwrap_or_default();
    let records: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    let records = records.as_array().cloned().unwrap_or_default();
    records
        .into_iter()
        .filter(|r| r["timestamp"].is_string() && r["message"].is_string())
        .map(|mut r| {
            if let Some(map) = r.as_object_mut() {
                map.remove("notified");
            }
            r
        })
        .collect()
}

/// `clearCrashLog()`: a failed removal keeps the records for the next report.
pub fn clear_crash_log(agent_dir: &Path) {
    let _ = std::fs::remove_file(agent_dir.join("crashes.json"));
}

/// `JSON.stringify(value, null, 2)` and a newline.
fn pretty(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_default() + "\n"
}

/// `bugReportFiles(bundle)`: the files the archive holds, in order; the summary ends with a newline.
pub fn files(
    metadata: &Value,
    diagnostics: &Value,
    session_jsonl: Option<String>,
    summary: Option<String>,
) -> Vec<(&'static str, String)> {
    let mut files = vec![
        ("report.json", pretty(metadata)),
        ("diagnostics.json", pretty(diagnostics)),
    ];
    files.extend(session_jsonl.map(|s| ("session.jsonl", s)));
    files.extend(summary.map(|s| match s.ends_with('\n') {
        true => ("summary.md", s),
        false => ("summary.md", s + "\n"),
    }));
    files
}

/// `bugReportArchiveFileName(id)`.
pub fn archive_file_name(id: &str) -> String {
    format!("pi-bug-report-{id}.zip")
}

/// `createZipArchive(entries)`: deflated entries with UTF-8 names, dated `now`.
/// shortcut: the DOS date is UTC, where the original uses local time; upgrade with a time zone source.
pub fn zip(entries: &[(&str, String)], now_ms: u64) -> Vec<u8> {
    let secs = now_ms / 1000;
    let (days, rem) = (secs / 86_400, secs % 86_400);
    let date = super::super::session::iso_timestamp(days * 86_400_000);
    let part = |range: std::ops::Range<usize>| date[range].parse::<u16>().unwrap_or(0);
    let (year, month, day) = (part(0..4), part(5..7), part(8..10));
    let time = ((rem / 3600) << 11 | (rem / 60 % 60) << 5 | (rem % 60) >> 1) as u16;
    let day = (year.max(1980) - 1980) << 9 | month << 5 | day;
    let (mut files, mut directory) = (Vec::new(), Vec::new());
    let mut offset = 0u32;
    for (name, data) in entries {
        let data = data.as_bytes();
        let mut encoder =
            flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        let compressed = encoder
            .write_all(data)
            .and_then(|()| encoder.finish())
            .unwrap_or_default();
        let mut crc = flate2::Crc::new();
        crc.update(data);
        let fields = |out: &mut Vec<u8>| {
            out.extend(0x0800u16.to_le_bytes());
            out.extend(8u16.to_le_bytes());
            out.extend(time.to_le_bytes());
            out.extend(day.to_le_bytes());
            out.extend(crc.sum().to_le_bytes());
            out.extend((compressed.len() as u32).to_le_bytes());
            out.extend((data.len() as u32).to_le_bytes());
            out.extend((name.len() as u16).to_le_bytes());
        };
        let mut local = 0x04034b50u32.to_le_bytes().to_vec();
        local.extend(20u16.to_le_bytes());
        fields(&mut local);
        local.extend(0u16.to_le_bytes());
        let mut central = 0x02014b50u32.to_le_bytes().to_vec();
        central.extend(20u16.to_le_bytes());
        central.extend(20u16.to_le_bytes());
        fields(&mut central);
        central.extend([0u8; 12]);
        central.extend(offset.to_le_bytes());
        offset += (local.len() + name.len() + compressed.len()) as u32;
        files.extend(local);
        files.extend(name.as_bytes());
        files.extend(compressed);
        directory.extend(central);
        directory.extend(name.as_bytes());
    }
    let mut end = 0x06054b50u32.to_le_bytes().to_vec();
    end.extend([0u8; 4]);
    end.extend((entries.len() as u16).to_le_bytes());
    end.extend((entries.len() as u16).to_le_bytes());
    end.extend((directory.len() as u32).to_le_bytes());
    end.extend(offset.to_le_bytes());
    end.extend(0u16.to_le_bytes());
    files.extend(directory);
    files.extend(end);
    files
}

/// The host Upload sends the report to: `new URL(getRadiusGatewayUrl()).host`.
/// shortcut: a `PI_RADIUS_GATEWAY` value is cut at `://` and the next `/`, without `new URL`'s normalization.
pub fn upload_host(env: &HashMap<String, String>) -> String {
    let Some(gateway) = env.get("PI_RADIUS_GATEWAY") else {
        return "radius.pi.dev".into();
    };
    let rest = gateway
        .split_once("://")
        .map_or(gateway.as_str(), |(_, r)| r);
    rest.split(['/', '?', '#'])
        .next()
        .unwrap_or_default()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sensitive_keys_split_camel_case_and_fold_ascii_only() {
        assert!(is_sensitive_key("apiKey"));
        assert!(is_sensitive_key("API_KEY"));
        assert!(is_sensitive_key("x-auth-token"));
        assert!(is_sensitive_key("githubToken"));
        assert!(!is_sensitive_key("tokens"));
        assert!(!is_sensitive_key("lastChangelogVersion"));
        // The long s folds to `S` only under unicode case folding.
        assert!(!is_sensitive_key("ſecret"));
    }

    #[test]
    fn urls_lose_credentials_and_secret_parameters() {
        assert_eq!(redact_url("https://u:p@h.dev/x"), "https://h.dev/x");
        assert_eq!(
            redact_url("https://h.dev/?api_key=1&a=b+c&api_key=2"),
            "https://h.dev/?api_key=%3Credacted%3E&a=b+c"
        );
        assert_eq!(redact_url("git+https://u@h.dev/r"), "git+https://h.dev/r");
        // Unchanged URLs keep their spelling; other strings stay as they are.
        assert_eq!(redact_url("HTTPS://H.dev/a b"), "HTTPS://H.dev/a b");
        assert_eq!(redact_url("not a url"), "not a url");
        assert_eq!(
            redact_json(&json!({"a": {"password": {"x": 1}}, "b": [null, "https://u@h/"]})),
            json!({"a": {"password": "<redacted>"}, "b": [null, "https://h/"]})
        );
        assert_eq!(
            redact_settings(&json!({"trackingId": "t", "deviceId": "d", "k": 1})),
            json!({"k": 1})
        );
    }

    #[test]
    fn diagnostics_list_failed_turns_only() {
        let entries = [
            json!({"type": "message", "id": "a", "timestamp": "t", "message": {"role": "assistant", "stopReason": "stop", "diagnostics": []}}),
            json!({"type": "message", "id": "b", "timestamp": "t", "message": {"role": "assistant", "provider": "p", "stopReason": "error", "errorMessage": "boom"}}),
            json!({"type": "model_change", "id": "c"}),
        ];
        let d = diagnostics(&entries, "s", Vec::new());
        assert_eq!(d["entryCount"], 3);
        assert_eq!(d["assistantMessageCount"], 2);
        assert_eq!(
            d["assistant"],
            json!([{"entryId": "b", "timestamp": "t", "provider": "p", "stopReason": "error", "errorMessage": "boom",
                "diagnostics": []}])
        );
    }

    #[test]
    fn the_summary_is_the_last_file_and_ends_with_a_newline() {
        let names = |summary: &str| {
            let files = files(
                &json!({}),
                &json!({}),
                Some("s".into()),
                Some(summary.into()),
            );
            files
                .into_iter()
                .map(|(n, d)| format!("{n}:{d}"))
                .collect::<Vec<_>>()
        };
        assert_eq!(names("x")[2..], ["session.jsonl:s", "summary.md:x\n"]);
        assert_eq!(names("x\n")[3], "summary.md:x\n");
    }

    #[test]
    fn archive_lists_its_entries_in_the_central_directory() {
        let zip = zip(
            &[
                ("a.txt", "hello hello hello".into()),
                ("b.json", "{}\n".into()),
            ],
            1_796_137_212_000,
        );
        // The end record: two entries, then the directory's size and offset.
        let end = &zip[zip.len() - 22..];
        assert_eq!(&end[..4], &0x06054b50u32.to_le_bytes());
        assert_eq!(u16::from_le_bytes([end[8], end[9]]), 2);
        let dir_size = u32::from_le_bytes(end[12..16].try_into().unwrap()) as usize;
        let dir_offset = u32::from_le_bytes(end[16..20].try_into().unwrap()) as usize;
        assert_eq!(dir_offset + dir_size, zip.len() - 22);
        assert_eq!(&zip[dir_offset + 46..dir_offset + 51], b"a.txt");
        assert_eq!(upload_host(&HashMap::new()), "radius.pi.dev");
    }
}
