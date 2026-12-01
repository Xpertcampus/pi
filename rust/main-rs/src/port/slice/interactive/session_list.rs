//! What `/resume` lists: `SessionManager.list`/`listAll` (`core/session-manager.ts`, `buildSessionInfo`), the
//! picker's search (`components/session-selector-search.ts`), its threads (`buildSessionTree`, `flattenSessionTree`)
//! and dates (`formatSessionDate`).
//! shortcut: files are read synchronously, so a large session folder holds the UI while it loads (the original
//! streams them with a progress count); list them on a thread when that matters.

use std::path::Path;

use serde_json::Value;

/// `SessionInfo`.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionInfo {
    pub path: String,
    pub id: String,
    pub cwd: String,
    pub name: Option<String>,
    pub parent_session_path: Option<String>,
    /// Milliseconds since the epoch: the last user or assistant message, else the header's time.
    pub modified: f64,
    pub message_count: usize,
    pub first_message: String,
    pub all_messages_text: String,
}

/// `new Date(iso).getTime()` for the `YYYY-MM-DDTHH:MM:SS(.sss)Z` timestamps pi writes.
/// shortcut: other `Date.parse` formats give `None` (the original then falls back as for an invalid date).
pub(super) fn parse_iso_ms(text: &str) -> Option<f64> {
    let b = text.as_bytes();
    let num = |r: std::ops::Range<usize>| -> Option<i64> { text.get(r)?.parse().ok() };
    if b.len() < 20 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || !text.ends_with('Z') {
        return None;
    }
    let (y, m, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (h, min, s) = (num(11..13)?, num(14..16)?, num(17..19)?);
    let ms = match &text[19..text.len() - 1] {
        "" => 0,
        frac => frac.strip_prefix('.')?.get(..3)?.parse().ok()?,
    };
    // Howard Hinnant's days_from_civil.
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    Some((((days * 24 + h) * 60 + min) * 60 + s) as f64 * 1000.0 + ms as f64)
}

/// `extractTextContent(message)`: a string, or the text blocks joined with spaces.
fn text_content(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => (blocks.iter())
            .filter(|b| b["type"] == "text")
            .map(|b| b["text"].as_str().unwrap_or(""))
            .collect::<Vec<_>>()
            .join(" "),
        _ => String::new(),
    }
}

/// `buildSessionInfo(filePath)`: none for a file that does not start with a session header.
pub fn session_info(path: &Path) -> Option<SessionInfo> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut lines = text
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok());
    let header = lines.next().filter(|h| h["type"] == "session")?;
    let (mut name, mut count, mut last_activity) = (None, 0, None::<f64>);
    let (mut first, mut all) = (String::new(), Vec::new());
    for entry in lines {
        if entry["type"] == "session_info" {
            let trimmed = entry["name"]
                .as_str()
                .map(|n| n.trim_matches(tui_rs::utils::is_js_space));
            name = trimmed.filter(|n| !n.is_empty()).map(String::from);
        }
        if entry["type"] != "message" {
            continue;
        }
        count += 1;
        let message = &entry["message"];
        let role = message["role"].as_str();
        let with_content = role.is_some() && message.get("content").is_some();
        if !with_content || !matches!(role, Some("user" | "assistant")) {
            continue;
        }
        let time = (message["timestamp"].as_f64())
            .or_else(|| entry["timestamp"].as_str().and_then(parse_iso_ms));
        if let Some(t) = time {
            last_activity = Some(last_activity.unwrap_or(0.0).max(t));
        }
        let text = text_content(&message["content"]);
        if text.is_empty() {
            continue;
        }
        if first.is_empty() && role == Some("user") {
            first = text.clone();
        }
        all.push(text);
    }
    let header_time = header["timestamp"].as_str().and_then(parse_iso_ms);
    let mtime = || {
        let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok()?;
        Some(
            modified
                .duration_since(std::time::UNIX_EPOCH)
                .ok()?
                .as_millis() as f64,
        )
    };
    let modified = (last_activity.filter(|t| *t > 0.0))
        .or(header_time)
        .or_else(mtime)?;
    Some(SessionInfo {
        path: path.to_string_lossy().into_owned(),
        id: header["id"].as_str().unwrap_or("").to_string(),
        cwd: header["cwd"].as_str().unwrap_or("").to_string(),
        name,
        parent_session_path: header["parentSession"].as_str().map(String::from),
        modified,
        message_count: count,
        first_message: if first.is_empty() {
            "(no messages)".into()
        } else {
            first
        },
        all_messages_text: all.join(" "),
    })
}

/// `sortSessionInfos`: newest first (a stable sort).
fn sorted(mut sessions: Vec<SessionInfo>) -> Vec<SessionInfo> {
    sessions.sort_by(|a, b| b.modified.total_cmp(&a.modified));
    sessions
}

/// `listSessionsFromDir(dir)`: its `.jsonl` files by name, last first.
fn list_dir(dir: &Path) -> Vec<SessionInfo> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<String> = (entries.flatten())
        .filter_map(|e| e.file_name().to_str().map(String::from))
        .filter(|f| f.ends_with(".jsonl"))
        .collect();
    files.sort_by(|a, b| super::super::config::collate::locale_compare(b, a).unwrap_or(b.cmp(a)));
    files
        .iter()
        .filter_map(|f| session_info(&dir.join(f)))
        .collect()
}

/// `SessionManager.list(cwd, sessionDir)` for the default session dir of the cwd (no cwd filter).
pub fn list(dir: &Path) -> Vec<SessionInfo> {
    sorted(list_dir(dir))
}

/// `SessionManager.listAll()`: every folder of the agent dir's `sessions`.
pub fn list_all(sessions_dir: &Path) -> Vec<SessionInfo> {
    let Ok(entries) = std::fs::read_dir(sessions_dir) else {
        return Vec::new();
    };
    let mut files: Vec<(Option<std::time::SystemTime>, std::path::PathBuf)> = Vec::new();
    for dir in entries.flatten().filter(|e| e.path().is_dir()) {
        for file in std::fs::read_dir(dir.path())
            .into_iter()
            .flatten()
            .flatten()
        {
            if file.file_name().to_string_lossy().ends_with(".jsonl") {
                files.push((file.metadata().and_then(|m| m.modified()).ok(), file.path()));
            }
        }
    }
    // Newest file first, then by name, last first.
    files.sort_by(|(at, a), (bt, b)| {
        let name = |p: &std::path::PathBuf| {
            p.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        };
        bt.cmp(at).then_with(|| {
            super::super::config::collate::locale_compare(&name(b), &name(a))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
    });
    sorted(files.iter().filter_map(|(_, p)| session_info(p)).collect())
}

/// `formatSessionDate(date)`: the age in the largest whole unit.
pub fn format_session_date(modified: f64, now: f64) -> String {
    let diff = now - modified;
    let (mins, hours, days) = (
        (diff / 60_000.0).floor(),
        (diff / 3_600_000.0).floor(),
        (diff / 86_400_000.0).floor(),
    );
    if mins < 1.0 {
        "now".into()
    } else if mins < 60.0 {
        format!("{mins}m")
    } else if hours < 24.0 {
        format!("{hours}h")
    } else if days < 7.0 {
        format!("{days}d")
    } else if days < 30.0 {
        format!("{}w", (days / 7.0).floor())
    } else if days < 365.0 {
        format!("{}mo", (days / 30.0).floor())
    } else {
        format!("{}y", (days / 365.0).floor())
    }
}

/// `SortMode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortMode {
    Threaded,
    Recent,
    Relevance,
}

enum Token {
    Fuzzy(String),
    Phrase(String),
}

/// `parseSearchQuery(query)`: `re:<pattern>`, or words and quoted phrases. `Err` for a regex that does not parse.
fn parse_query(query: &str) -> Result<Result<regex::Regex, Vec<Token>>, ()> {
    let trimmed = query.trim_matches(tui_rs::utils::is_js_space);
    if let Some(pattern) = trimmed.strip_prefix("re:") {
        let pattern = pattern.trim_matches(tui_rs::utils::is_js_space);
        if pattern.is_empty() {
            return Err(());
        }
        // shortcut: the `regex` crate's syntax, so lookaround and backreferences match nothing here.
        return regex::RegexBuilder::new(pattern)
            .case_insensitive(true)
            .build()
            .map(Ok)
            .map_err(|_| ());
    }
    let mut tokens = Vec::new();
    let (mut buf, mut in_quote) = (String::new(), false);
    let flush = |buf: &mut String, tokens: &mut Vec<Token>, phrase: bool| {
        let v = buf.trim_matches(tui_rs::utils::is_js_space).to_string();
        buf.clear();
        if !v.is_empty() {
            tokens.push(if phrase {
                Token::Phrase(v)
            } else {
                Token::Fuzzy(v)
            });
        }
    };
    for ch in trimmed.chars() {
        if ch == '"' {
            flush(&mut buf, &mut tokens, in_quote);
            in_quote = !in_quote;
        } else if !in_quote && tui_rs::utils::is_js_space(ch) {
            flush(&mut buf, &mut tokens, false);
        } else {
            buf.push(ch);
        }
    }
    if in_quote {
        // Unbalanced quotes: plain words.
        let words = trimmed
            .split(tui_rs::utils::is_js_space)
            .filter(|t| !t.is_empty());
        return Ok(Err(words.map(|t| Token::Fuzzy(t.to_string())).collect()));
    }
    flush(&mut buf, &mut tokens, false);
    Ok(Err(tokens))
}

const TIER_WEIGHT: f64 = 1_000_000.0;

fn normalize_ws_lower(text: &str) -> String {
    let lower = text.to_lowercase();
    let words: Vec<&str> = lower
        .split(tui_rs::utils::is_js_space)
        .filter(|w| !w.is_empty())
        .collect();
    words.join(" ")
}

fn fuzzy_score(query: &str, text: &str) -> Option<f64> {
    tui_rs::autocomplete::fuzzy_match(query, text)
}

/// `matchLiteralToken`, or with `normalize` `matchPhraseToken`: the name (tier 0), else the id, messages or cwd.
fn match_text(s: &SessionInfo, value: &str, normalize: bool) -> Option<f64> {
    let prep = |t: &str| {
        if normalize {
            normalize_ws_lower(t)
        } else {
            t.to_lowercase()
        }
    };
    let name = prep(s.name.as_deref().unwrap_or(""));
    if name.contains(value) {
        return Some(fuzzy_score(value, &name).unwrap_or(0.0));
    }
    let text_hit = s.id.to_lowercase().contains(value)
        || prep(&s.all_messages_text).contains(value)
        || prep(&s.cwd).contains(value);
    text_hit.then_some(TIER_WEIGHT)
}

/// `matchSession(session, parsed)`: the summed score of every token, none when one misses.
fn match_session(s: &SessionInfo, query: &Result<regex::Regex, Vec<Token>>) -> Option<f64> {
    let tokens = match query {
        Ok(re) => {
            if s.name
                .as_deref()
                .is_some_and(|n| !n.is_empty() && re.is_match(n))
            {
                return Some(0.0);
            }
            let hit =
                re.is_match(&s.id) || re.is_match(&s.all_messages_text) || re.is_match(&s.cwd);
            return hit.then_some(TIER_WEIGHT);
        }
        Err(tokens) => tokens,
    };
    let mut total = 0.0;
    for token in tokens {
        total += match token {
            Token::Phrase(p) => {
                let phrase = normalize_ws_lower(p);
                if phrase.is_empty() {
                    continue;
                }
                match_text(s, &phrase, true)?
            }
            Token::Fuzzy(v) => match_text(s, &v.to_lowercase(), false).or_else(|| {
                let fields = [s.name.as_deref().unwrap_or(""), s.cwd.as_str()];
                let best = fields
                    .iter()
                    .filter_map(|f| fuzzy_score(v, f))
                    .reduce(f64::min)?;
                Some(2.0 * TIER_WEIGHT + best)
            })?,
        };
    }
    Some(total)
}

/// `filterAndSortSessions(sessions, query, sortMode)`: recent keeps the order, relevance sorts by score then age.
pub fn filter_and_sort(sessions: &[SessionInfo], query: &str, mode: SortMode) -> Vec<SessionInfo> {
    if query.trim_matches(tui_rs::utils::is_js_space).is_empty() {
        return sessions.to_vec();
    }
    let Ok(parsed) = parse_query(query) else {
        return Vec::new();
    };
    let mut scored: Vec<(f64, &SessionInfo)> = sessions
        .iter()
        .filter_map(|s| match_session(s, &parsed).map(|score| (score, s)))
        .collect();
    if mode != SortMode::Recent {
        scored.sort_by(|a, b| {
            a.0.total_cmp(&b.0)
                .then(b.1.modified.total_cmp(&a.1.modified))
        });
    }
    scored.into_iter().map(|(_, s)| s.clone()).collect()
}

/// `FlatSessionNode`: a row of the threaded list.
#[derive(Clone, Debug)]
pub struct FlatSession {
    pub session: SessionInfo,
    pub depth: usize,
    pub is_last: bool,
    pub ancestor_continues: Vec<bool>,
}

/// `getSessionPathKey(path)`: the real path.
fn path_key(path: &str) -> String {
    std::fs::canonicalize(path).map_or(path.to_string(), |p| p.to_string_lossy().into_owned())
}

/// `flattenSessionTree(buildSessionTree(sessions))`: forks under their parent session, each level newest subtree
/// first.
pub fn threaded(sessions: &[SessionInfo]) -> Vec<FlatSession> {
    let keys: Vec<String> = sessions.iter().map(|s| path_key(&s.path)).collect();
    let parent = |i: usize| -> Option<usize> {
        let key = path_key(sessions[i].parent_session_path.as_deref()?);
        keys.iter().position(|k| *k == key)
    };
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); sessions.len()];
    let mut roots = Vec::new();
    for i in 0..sessions.len() {
        match parent(i) {
            Some(p) => children[p].push(i),
            None => roots.push(i),
        }
    }
    fn latest(i: usize, sessions: &[SessionInfo], children: &[Vec<usize>]) -> f64 {
        (children[i].iter()).fold(sessions[i].modified, |m, &c| {
            m.max(latest(c, sessions, children))
        })
    }
    let activity: Vec<f64> = (0..sessions.len())
        .map(|i| latest(i, sessions, &children))
        .collect();
    let by_activity =
        |nodes: &mut Vec<usize>| nodes.sort_by(|&a, &b| activity[b].total_cmp(&activity[a]));
    by_activity(&mut roots);
    for list in &mut children {
        by_activity(list);
    }
    fn walk(
        i: usize,
        depth: usize,
        continues: Vec<bool>,
        is_last: bool,
        sessions: &[SessionInfo],
        children: &[Vec<usize>],
        out: &mut Vec<FlatSession>,
    ) {
        out.push(FlatSession {
            session: sessions[i].clone(),
            depth,
            is_last,
            ancestor_continues: continues.clone(),
        });
        let n = children[i].len();
        for (k, &c) in children[i].iter().enumerate() {
            let next = [continues.clone(), vec![depth > 0 && !is_last]].concat();
            walk(c, depth + 1, next, k == n - 1, sessions, children, out);
        }
    }
    let mut out = Vec::new();
    let n = roots.len();
    for (k, &r) in roots.iter().enumerate() {
        walk(r, 0, Vec::new(), k == n - 1, sessions, &children, &mut out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(name: Option<&str>, text: &str, modified: f64) -> SessionInfo {
        SessionInfo {
            path: format!("/x/{modified}.jsonl"),
            id: format!("id{modified}"),
            cwd: "/home/proj".into(),
            name: name.map(String::from),
            parent_session_path: None,
            modified,
            message_count: 1,
            first_message: text.into(),
            all_messages_text: text.into(),
        }
    }

    #[test]
    fn iso_dates_and_ages() {
        assert_eq!(
            parse_iso_ms("2026-11-30T10:00:00.250Z"),
            Some(1_796_032_800_250.0)
        );
        assert_eq!(parse_iso_ms("1970-01-02T00:00:00Z"), Some(86_400_000.0));
        assert_eq!(parse_iso_ms("yesterday"), None);
        let now = 1_000_000_000_000.0;
        let ago = |ms: f64| format_session_date(now - ms, now);
        assert_eq!(
            [ago(30_000.0), ago(120_000.0), ago(7_200_000.0)],
            ["now", "2m", "2h"]
        );
        assert_eq!(
            [ago(2.0 * 86_400_000.0), ago(15.0 * 86_400_000.0)],
            ["2d", "2w"]
        );
        assert_eq!(
            [ago(60.0 * 86_400_000.0), ago(800.0 * 86_400_000.0)],
            ["2mo", "2y"]
        );
    }

    #[test]
    fn search_ranks_names_then_text_and_handles_phrases_and_regex() {
        let sessions = [
            session(None, "fix the parser bug", 3.0),
            session(Some("parser work"), "hello", 2.0),
            session(None, "unrelated", 1.0),
        ];
        let ids = |q: &str, mode| -> Vec<String> {
            filter_and_sort(&sessions, q, mode)
                .into_iter()
                .map(|s| s.id)
                .collect()
        };
        assert_eq!(ids("parser", SortMode::Relevance), ["id2", "id3"]);
        assert_eq!(ids("parser", SortMode::Recent), ["id3", "id2"]);
        assert_eq!(ids("\"the  parser\"", SortMode::Relevance), ["id3"]);
        assert_eq!(ids("re:^unrel", SortMode::Relevance), ["id1"]);
        assert_eq!(ids("re:(", SortMode::Relevance), Vec::<String>::new());
        assert_eq!(ids("", SortMode::Relevance).len(), 3);
    }

    #[test]
    fn threads_put_forks_under_their_parent() {
        let mut parent = session(None, "a", 1.0);
        parent.path = "/nonexistent/a.jsonl".into();
        let mut fork = session(None, "b", 5.0);
        fork.parent_session_path = Some(parent.path.clone());
        let other = session(None, "c", 3.0);
        let rows = threaded(&[other, fork, parent]);
        let shown: Vec<(&str, usize)> = rows
            .iter()
            .map(|r| (r.session.first_message.as_str(), r.depth))
            .collect();
        assert_eq!(shown, [("a", 0), ("b", 1), ("c", 0)]);
    }

    #[test]
    fn session_files_give_name_counts_and_first_message() {
        let dir = std::env::temp_dir().join(format!("pi-session-list-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.jsonl");
        let lines = [
            r#"{"type":"session","id":"s1","cwd":"/p","timestamp":"2026-01-01T00:00:00.000Z"}"#,
            r#"{"type":"message","message":{"role":"user","content":"hi there","timestamp":5000}}"#,
            r#"{"type":"message","message":{"role":"assistant","content":[{"type":"text","text":"yo"}],"timestamp":9000}}"#,
            r#"{"type":"session_info","name":"  named  "}"#,
        ];
        std::fs::write(&file, lines.join("\n") + "\n").unwrap();
        std::fs::write(dir.join("b.jsonl"), "not json\n").unwrap();
        let listed = list(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(listed.len(), 1);
        let s = &listed[0];
        assert_eq!(
            (s.name.as_deref(), s.message_count, s.modified),
            (Some("named"), 2, 9000.0)
        );
        assert_eq!(
            (s.first_message.as_str(), s.all_messages_text.as_str()),
            ("hi there", "hi there yo")
        );
    }
}
