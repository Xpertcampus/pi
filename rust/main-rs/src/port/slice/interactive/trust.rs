//! `core/trust-manager.ts`: the project trust store (`trust.json` in the agent dir) and the options `/trust` offers.
//! shortcut: no file lock (`proper-lockfile`), so a concurrent pi can lose a write; add one with a second writer.

use std::path::Path;

use serde_json::{Map, Value};

/// `ProjectTrustOption`: an update is a path and its decision, `None` to remove the path.
pub struct TrustOption {
    pub label: String,
    pub trusted: bool,
    pub updates: Vec<(String, Option<bool>)>,
    pub saved_path: Option<String>,
}

/// `ProjectTrustStoreEntry`.
pub struct TrustEntry {
    pub path: String,
    pub decision: bool,
}

/// `normalizeCwd(cwd)`: the real path of an absolute `cwd`, or `cwd` itself when it has none.
fn normalize_cwd(cwd: &str) -> String {
    std::fs::canonicalize(cwd)
        .ok()
        .and_then(|p| p.to_str().map(String::from))
        .unwrap_or_else(|| cwd.to_string())
}

/// `dirname(path)` when it differs from `path`.
fn parent(path: &str) -> Option<String> {
    Path::new(path)
        .parent()
        .and_then(|p| p.to_str())
        .map(String::from)
}

/// `getProjectTrustOptions(cwd)` without the session-only options.
pub fn trust_options(cwd: &str) -> Vec<TrustOption> {
    let trust_path = normalize_cwd(cwd);
    let mut options = vec![TrustOption {
        label: "Trust".into(),
        trusted: true,
        updates: vec![(trust_path.clone(), Some(true))],
        saved_path: Some(trust_path.clone()),
    }];
    if let Some(parent) = parent(&trust_path) {
        options.push(TrustOption {
            label: format!("Trust parent folder ({parent})"),
            trusted: true,
            updates: vec![(parent.clone(), Some(true)), (trust_path.clone(), None)],
            saved_path: Some(parent),
        });
    }
    options.push(TrustOption {
        label: "Do not trust".into(),
        trusted: false,
        updates: vec![(trust_path.clone(), Some(false))],
        saved_path: Some(trust_path),
    });
    options
}

fn trust_file(agent_dir: &Path) -> std::path::PathBuf {
    agent_dir.join("trust.json")
}

/// `readTrustFile(path)`.
/// shortcut: a malformed file's message names serde's parse error where the original names `JSON.parse`'s.
fn read_trust_file(path: &Path) -> Result<Map<String, Value>, String> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Ok(Map::new());
    };
    let shown = path.display();
    let parsed: Value = serde_json::from_str(super::super::config::json::strip_bom(&text))
        .map_err(|e| format!("Failed to read trust store {shown}: {e}"))?;
    let Value::Object(data) = parsed else {
        return Err(format!("Invalid trust store {shown}: expected an object"));
    };
    if let Some((key, _)) = data.iter().find(|(_, v)| !(v.is_boolean() || v.is_null())) {
        let key = serde_json::to_string(key).unwrap_or_default();
        return Err(format!(
            "Invalid trust store {shown}: value for {key} must be true, false, or null"
        ));
    }
    Ok(data)
}

/// `ProjectTrustStore.getEntry(cwd)`: the nearest folder from `cwd` up with a decision.
pub fn get_entry(agent_dir: &Path, cwd: &str) -> Result<Option<TrustEntry>, String> {
    let data = read_trust_file(&trust_file(agent_dir))?;
    let mut current = Some(normalize_cwd(cwd));
    while let Some(dir) = current {
        if let Some(decision) = data.get(&dir).and_then(Value::as_bool) {
            return Ok(Some(TrustEntry {
                path: dir,
                decision,
            }));
        }
        current = parent(&dir);
    }
    Ok(None)
}

/// `ProjectTrustStore.setMany(updates)`: the file written back with its keys sorted.
pub fn set_many(agent_dir: &Path, updates: &[(String, Option<bool>)]) -> Result<(), String> {
    let path = trust_file(agent_dir);
    let mut data = read_trust_file(&path)?;
    for (dir, decision) in updates {
        let key = normalize_cwd(dir);
        data.remove(&key);
        if let Some(decision) = decision {
            data.insert(key, Value::Bool(*decision));
        }
    }
    let mut keys: Vec<&String> = data.keys().collect();
    keys.sort();
    let sorted: Map<String, Value> = keys
        .into_iter()
        .map(|k| (k.clone(), data[k].clone()))
        .collect();
    let text = serde_json::to_string_pretty(&Value::Object(sorted)).unwrap_or_default() + "\n";
    std::fs::create_dir_all(agent_dir)
        .and_then(|()| std::fs::write(&path, text))
        .map_err(|e| super::super::tools::path_utils::fs_error(&e, "open", path.to_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parent_trust_replaces_the_project_and_is_found_from_it() {
        let dir = std::env::temp_dir().join(format!("pi-trust-{}", std::process::id()));
        let project = dir.join("proj");
        std::fs::create_dir_all(&project).unwrap();
        let project = normalize_cwd(project.to_str().unwrap());
        let agent = dir.join("agent");
        let options = trust_options(&project);
        assert_eq!(options.len(), 3);
        set_many(&agent, &options[0].updates).unwrap();
        let entry = get_entry(&agent, &project).unwrap().unwrap();
        assert!(entry.decision && entry.path == project);
        set_many(&agent, &options[1].updates).unwrap();
        let entry = get_entry(&agent, &project).unwrap().unwrap();
        assert_eq!(Some(entry.path), options[1].saved_path);
        let text = std::fs::read_to_string(agent.join("trust.json")).unwrap();
        assert_eq!(text.matches(": true").count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
