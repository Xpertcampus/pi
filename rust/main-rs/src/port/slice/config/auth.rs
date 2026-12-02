//! Credentials and the request auth of each provider the port talks to.
//!
//! Ports `core/resolve-config-value.ts` (`!command`, `$NAME` / `${NAME}`, `$$`, `$!`),
//! `core/auth-storage.ts` (`AuthStorage.read`: an `api_key` key resolves as a config value),
//! `core/runtime-credentials.ts` (`--api-key` shadows auth.json), `composeApiKeyAuth` of
//! `core/provider-composer.ts` (`check` and `resolve`), `packages/ai/src/auth/resolve.ts`
//! (a stored credential owns the provider) and the anthropic resolver of
//! `packages/ai/src/providers/anthropic.ts` (`ANTHROPIC_AUTH_TOKEN`, `ANTHROPIC_OAUTH_TOKEN`,
//! `ANTHROPIC_API_KEY`). See `rust/research/providers.md`, "API key resolution".
//!
//! Only `anthropic` and `models.json` custom providers get auth here; [`Credentials::load`]
//! declines stored credentials of other built-in providers, OAuth entries (they may need a
//! refresh, which writes auth.json), unknown credential types, credential `env` maps, and
//! auth.json files that do not parse as an object.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

use serde_json::Value;

use super::Decline;
use super::json::{js_trim, strip_bom};

/// What a request carries to authenticate: `auth.apiKey` and `auth.headers` of an `AuthResult`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RequestAuth {
    pub api_key: Option<String>,
    pub headers: Vec<(String, String)>,
}

/// The process environment as the two lookups of the original see it.
pub struct Env<'a>(pub &'a HashMap<String, String>);

impl Env<'_> {
    /// `AuthContext.env`: blank values count as unset.
    pub fn ctx(&self, name: &str) -> Option<&str> {
        self.0
            .get(name)
            .map(String::as_str)
            .filter(|v| !js_trim(v).is_empty())
    }

    /// `process.env[name] || undefined`.
    pub fn process(&self, name: &str) -> Option<&str> {
        self.0
            .get(name)
            .map(String::as_str)
            .filter(|v| !v.is_empty())
    }
}

enum Part {
    Literal(String),
    Env(String),
}

fn is_name_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

fn is_name(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// `parseConfigValueTemplate`.
fn parse_template(config: &str) -> Vec<Part> {
    let s = config.as_bytes();
    let mut parts: Vec<Part> = Vec::new();
    let literal = |parts: &mut Vec<Part>, text: &str| {
        if text.is_empty() {
            return;
        }
        match parts.last_mut() {
            Some(Part::Literal(l)) => l.push_str(text),
            _ => parts.push(Part::Literal(text.into())),
        }
    };
    let mut index = 0;
    while index < s.len() {
        let Some(dollar) = config[index..].find('$').map(|i| i + index) else {
            literal(&mut parts, &config[index..]);
            break;
        };
        literal(&mut parts, &config[index..dollar]);
        match s.get(dollar + 1) {
            Some(b'$' | b'!') => {
                literal(&mut parts, &config[dollar + 1..dollar + 2]);
                index = dollar + 2;
            }
            Some(b'{') => match config[dollar + 2..].find('}').map(|i| i + dollar + 2) {
                None => {
                    literal(&mut parts, "$");
                    index = dollar + 1;
                }
                Some(end) => {
                    let name = &config[dollar + 2..end];
                    if name.bytes().next().is_some_and(is_name_start) && name.bytes().all(is_name) {
                        parts.push(Part::Env(name.into()));
                    } else {
                        literal(&mut parts, &config[dollar..=end]);
                    }
                    index = end + 1;
                }
            },
            Some(&b) if is_name_start(b) => {
                let len = s[dollar + 1..].iter().take_while(|&&b| is_name(b)).count();
                parts.push(Part::Env(config[dollar + 1..dollar + 1 + len].into()));
                index = dollar + 1 + len;
            }
            _ => {
                literal(&mut parts, "$");
                index = dollar + 1;
            }
        }
    }
    parts
}

/// `isCommandConfigValue`.
pub fn is_command(config: &str) -> bool {
    config.starts_with('!')
}

/// `getConfigValueEnvVarNames`: the env vars a template interpolates, first use order.
pub fn env_names(config: &str) -> Vec<String> {
    if is_command(config) {
        return Vec::new();
    }
    let mut names: Vec<String> = Vec::new();
    for part in parse_template(config) {
        if let Part::Env(name) = part
            && !names.contains(&name)
        {
            names.push(name);
        }
    }
    names
}

fn resolve_template(config: &str, env: &Env) -> Option<String> {
    let mut out = String::new();
    for part in parse_template(config) {
        match part {
            Part::Literal(l) => out.push_str(&l),
            Part::Env(name) => out.push_str(env.process(&name)?),
        }
    }
    Some(out)
}

/// `executeWithDefaultShell`: `execSync(command)` through `/bin/sh -c`, stdout trimmed, empty,
/// failing or over 10s: unresolved.
fn run_command(command: &str, env: &Env) -> Option<String> {
    use std::process::{Command, Stdio};
    let mut child = Command::new("/bin/sh")
        .arg("-c")
        .arg(command)
        .env_clear()
        .envs(env.0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = std::io::Read::read_to_end(&mut stdout, &mut buf);
        buf
    });
    let started = std::time::Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().ok()? {
            break status;
        }
        if started.elapsed() > std::time::Duration::from_secs(10) {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    let out = reader.join().ok()?;
    if !status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out);
    Some(js_trim(&text).to_string()).filter(|t| !t.is_empty())
}

/// `resolveConfigValue`: commands run once per process (`commandResultCache`).
pub fn resolve_cached(config: &str, env: &Env) -> Option<String> {
    static CACHE: Mutex<Vec<(String, Option<String>)>> = Mutex::new(Vec::new());
    if !is_command(config) {
        return resolve_template(config, env);
    }
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, v)) = cache.iter().find(|(k, _)| k == config) {
        return v.clone();
    }
    let value = run_command(&config[1..], env);
    cache.push((config.into(), value.clone()));
    value
}

/// `resolveConfigValueOrThrow(config, description)`: commands run every time.
pub fn resolve_or_throw(config: &str, description: &str, env: &Env) -> Result<String, String> {
    if is_command(config) {
        return run_command(&config[1..], env).ok_or_else(|| {
            format!(
                "Failed to resolve {description} from shell command: {}",
                &config[1..]
            )
        });
    }
    if let Some(v) = resolve_template(config, env) {
        return Ok(v);
    }
    let missing: Vec<String> = env_names(config)
        .into_iter()
        .filter(|n| env.process(n).is_none())
        .collect();
    Err(match missing.len() {
        1 => format!(
            "Failed to resolve {description} from environment variable: {}",
            missing[0]
        ),
        0 => format!("Failed to resolve {description}"),
        _ => format!(
            "Failed to resolve {description} from environment variables: {}",
            missing.join(", ")
        ),
    })
}

/// A stored `api_key` credential as `AuthStorage.read` returns it.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Stored {
    /// The raw `key` (a config value), absent when the entry has none.
    Key(Option<String>),
    /// A non-string `key`: `resolveConfigValue` throws this TypeError.
    Crash(String),
}

/// `auth.json` and `--api-key`, for the providers this port gives auth to.
#[derive(Debug, Default)]
pub struct Credentials {
    stored: RefCell<HashMap<String, Stored>>,
    /// `setRuntimeApiKey(provider, key)`: read back verbatim, never resolved.
    runtime: Option<(String, String)>,
}

impl Credentials {
    /// Reads `auth.json` (absent: empty). `ported(id)` says whether the port computes auth for
    /// a provider id; `known(id)` whether the id names a provider at all (other entries are
    /// never read).
    pub fn load(
        path: &Path,
        ported: &dyn Fn(&str) -> bool,
        known: &dyn Fn(&str) -> bool,
    ) -> Result<Credentials, Decline> {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Credentials::default());
            }
            Err(_) => return Err(Decline("auth.json unreadable")),
        };
        let parsed: Value =
            serde_json::from_str(strip_bom(&text)).map_err(|_| Decline("auth.json parse error"))?;
        let entries = parsed
            .as_object()
            .ok_or(Decline("auth.json is not an object"))?;
        let mut stored = HashMap::new();
        for (id, entry) in entries {
            if super::json::is_array_index(id) || !known(id) {
                continue;
            }
            if !ported(id) {
                return Err(Decline("auth.json credential of a built-in provider"));
            }
            let entry = entry
                .as_object()
                .ok_or(Decline("auth.json credential shape"))?;
            if entry.get("type").and_then(Value::as_str) != Some("api_key") {
                return Err(Decline("auth.json oauth or unknown credential"));
            }
            if entry.keys().any(|k| k != "type" && k != "key") {
                return Err(Decline("auth.json credential env or extra fields"));
            }
            let key = match entry.get("key") {
                None => Stored::Key(None),
                Some(Value::String(s)) => Stored::Key(Some(s.clone())),
                Some(Value::Null) => {
                    Stored::Crash("Cannot read properties of null (reading 'startsWith')".into())
                }
                Some(_) => Stored::Crash("config.startsWith is not a function".into()),
            };
            stored.insert(id.clone(), key);
        }
        Ok(Credentials {
            stored: RefCell::new(stored),
            runtime: None,
        })
    }

    pub fn set_runtime_api_key(&mut self, provider: &str, key: &str) {
        self.runtime = Some((provider.into(), key.into()));
    }

    /// `hasRuntimeApiKey(provider)`.
    pub fn has_runtime(&self, provider: &str) -> bool {
        self.runtime.as_ref().is_some_and(|(p, _)| p == provider)
    }

    /// Whether `auth.json` holds a credential for the provider (`storedProviders`).
    pub fn has_stored(&self, provider: &str) -> bool {
        self.stored.borrow().contains_key(provider)
    }

    /// `credentials.read(provider)`: `Ok(None)` when nothing is stored, `Ok(Some(key))` with the
    /// resolved key (`None` when it does not resolve), `Err` the read's TypeError.
    fn read(&self, provider: &str, env: &Env) -> Result<Option<Option<String>>, String> {
        if let Some((p, key)) = &self.runtime
            && p == provider
            && !key.is_empty()
        {
            return Ok(Some(Some(key.clone())));
        }
        let stored = self.stored.borrow().get(provider).cloned();
        match stored {
            None => Ok(None),
            Some(Stored::Crash(e)) => Err(e),
            Some(Stored::Key(None)) => Ok(Some(None)),
            Some(Stored::Key(Some(k))) => Ok(Some(resolve_cached(&k, env))),
        }
    }

    /// Whether a stored key is a `!command`.
    pub fn has_command(&self) -> bool {
        self.stored
            .borrow()
            .values()
            .any(|s| matches!(s, Stored::Key(Some(k)) if is_command(k)))
    }

    /// The providers whose stored credential throws when read.
    pub fn crashing(&self) -> Vec<String> {
        let mut ids: Vec<String> = self
            .stored
            .borrow()
            .iter()
            .filter(|(id, s)| {
                matches!(s, Stored::Crash(_))
                    && !self
                        .runtime
                        .as_ref()
                        .is_some_and(|(p, k)| p == *id && !k.is_empty())
            })
            .map(|(id, _)| id.clone())
            .collect();
        ids.sort();
        ids
    }

    /// `delete(provider)` in memory: the stored credential, returned so it can be put back.
    pub(super) fn remove(&self, provider: &str) -> Option<Stored> {
        self.stored.borrow_mut().remove(provider)
    }

    pub(super) fn restore(&self, provider: &str, stored: Stored) {
        self.stored.borrow_mut().insert(provider.into(), stored);
    }
}

/// One provider's auth sources.
pub struct ProviderAuth<'a> {
    pub id: &'a str,
    /// Built-in `anthropic` (its own ambient resolver) rather than a custom provider.
    pub anthropic: bool,
    /// `models.json` `apiKey`.
    pub configured_key: Option<&'a str>,
}

/// The variable the anthropic resolver takes its ambient auth from (the auth check's `source`).
pub fn anthropic_ambient_source(env: &Env) -> Option<&'static str> {
    [
        "ANTHROPIC_AUTH_TOKEN",
        "ANTHROPIC_OAUTH_TOKEN",
        "ANTHROPIC_API_KEY",
    ]
    .into_iter()
    .find(|name| env.ctx(name).is_some())
}

/// The anthropic resolver without a stored key.
fn anthropic_ambient(env: &Env) -> Option<RequestAuth> {
    if let Some(token) = env.ctx("ANTHROPIC_AUTH_TOKEN") {
        return Some(RequestAuth {
            api_key: None,
            headers: vec![("Authorization".into(), format!("Bearer {token}"))],
        });
    }
    ["ANTHROPIC_OAUTH_TOKEN", "ANTHROPIC_API_KEY"]
        .iter()
        .find_map(|name| env.ctx(name))
        .map(|key| RequestAuth {
            api_key: Some(key.into()),
            headers: Vec::new(),
        })
}

/// The inherited resolver with a credential whose key resolved to `key`.
fn with_key(p: &ProviderAuth, key: Option<String>, env: &Env) -> Option<RequestAuth> {
    match key.filter(|k| !k.is_empty()) {
        Some(k) => Some(RequestAuth {
            api_key: Some(k),
            headers: Vec::new(),
        }),
        None if p.anthropic => anthropic_ambient(env),
        None => None,
    }
}

impl ProviderAuth<'_> {
    /// `checkAuth(provider)`: whether the provider counts as configured. `Err` is the read error.
    pub fn check(&self, creds: &Credentials, env: &Env) -> Result<bool, String> {
        let stored = creds
            .read(self.id, env)
            .map_err(|e| format!("Credential store read failed for {}: {e}", self.id))?;
        Ok(match (stored, self.configured_key) {
            (Some(key), _) => with_key(self, key, env).is_some(),
            (None, Some(raw)) => {
                is_command(raw) || env_names(raw).iter().all(|n| env.ctx(n).is_some())
            }
            (None, None) => self.anthropic && anthropic_ambient(env).is_some(),
        })
    }

    /// `getAuth(provider)`: the request auth, `Ok(None)` without one, `Err` what the original
    /// throws.
    pub fn resolve(&self, creds: &Credentials, env: &Env) -> Result<Option<RequestAuth>, String> {
        let stored = creds
            .read(self.id, env)
            .map_err(|e| format!("Credential store read failed for {}: {e}", self.id))?;
        Ok(match (stored, self.configured_key) {
            (Some(key), _) => with_key(self, key, env),
            (None, Some(raw)) => {
                let description = format!("API key for provider \"{}\"", self.id);
                let key = resolve_or_throw(raw, &description, env).map_err(|cause| {
                    format!("API key auth failed for provider {}: {cause}", self.id)
                })?;
                with_key(self, Some(key), env)
            }
            (None, None) if self.anthropic => anthropic_ambient(env),
            (None, None) => None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(vars: &[(&str, &str)]) -> HashMap<String, String> {
        vars.iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn config_values() {
        let vars = env(&[("A", "1"), ("B", "two"), ("E", ""), ("W", " ")]);
        let e = Env(&vars);
        let r = |c: &str| resolve_cached(c, &e);
        assert_eq!(r("x$A-${B}"), Some("x1-two".into()));
        assert_eq!(r("$$A $!B"), Some("$A !B".into()));
        assert_eq!(r("${1x}$"), Some("${1x}$".into()));
        assert_eq!(r("${A"), Some("${A".into()));
        assert_eq!(r("$UNSET"), None);
        assert_eq!(r("$E"), None);
        assert_eq!(r("$W"), Some(" ".into()));
        assert_eq!(r("!echo ' hi '"), Some("hi".into()));
        assert_eq!(r("!printf ''"), None);
        assert_eq!(r("!exit 3"), None);
        assert_eq!(env_names("$A-${B}${1x}$A"), ["A", "B"]);
        assert!(env_names("!echo $A").is_empty());
        assert_eq!(
            resolve_or_throw("$X${Y}", "API key", &e),
            Err("Failed to resolve API key from environment variables: X, Y".into())
        );
        assert_eq!(
            resolve_or_throw("!false", "API key", &e),
            Err("Failed to resolve API key from shell command: false".into())
        );
    }

    #[test]
    fn precedence() {
        let dir = std::env::temp_dir().join(format!("pi-auth-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("auth.json");
        let load = |text: &str| {
            std::fs::write(&path, text).unwrap();
            Credentials::load(&path, &|id| id == "anthropic" || id == "fake", &|id| {
                id != "nope"
            })
        };
        let vars = env(&[
            ("ANTHROPIC_API_KEY", "env-key"),
            ("ANTHROPIC_AUTH_TOKEN", "tok"),
            ("MY", "my"),
        ]);
        let e = Env(&vars);
        let anth = |key| ProviderAuth {
            id: "anthropic",
            anthropic: true,
            configured_key: key,
        };
        let key = |k: &str| {
            Some(RequestAuth {
                api_key: Some(k.into()),
                headers: vec![],
            })
        };
        let creds = load(r#"{"anthropic": {"type": "api_key", "key": "$MY"}, "nope": 1}"#).unwrap();
        assert_eq!(anth(Some("$NONE")).resolve(&creds, &e), Ok(key("my")));
        let creds = load("{}").unwrap();
        assert_eq!(
            anth(None).resolve(&creds, &e).unwrap().unwrap().headers,
            [("Authorization".to_string(), "Bearer tok".to_string())]
        );
        assert_eq!(anth(Some("$MY")).resolve(&creds, &e), Ok(key("my")));
        assert_eq!(anth(Some("$NONE")).check(&creds, &e), Ok(false));
        let mut creds = load(r#"{"anthropic": {"type": "api_key", "key": 1}}"#).unwrap();
        assert_eq!(
            anth(None).check(&creds, &e),
            Err(
                "Credential store read failed for anthropic: config.startsWith is not a function"
                    .into()
            )
        );
        assert_eq!(creds.crashing(), ["anthropic"]);
        creds.set_runtime_api_key("anthropic", "cli");
        assert_eq!(anth(None).resolve(&creds, &e), Ok(key("cli")));
        assert!(creds.crashing().is_empty());
        // An unresolved stored key falls back to the ambient env for anthropic only.
        let creds = load(
            r#"{"anthropic": {"type": "api_key", "key": "$NONE"}, "fake": {"type": "api_key"}}"#,
        )
        .unwrap();
        assert_eq!(anth(None).check(&creds, &e), Ok(true));
        let fake = ProviderAuth {
            id: "fake",
            anthropic: false,
            configured_key: Some("k"),
        };
        assert_eq!(fake.check(&creds, &e), Ok(false));
        assert!(
            load(
                r#"{"anthropic": {"type": "oauth", "access": "a", "refresh": "r", "expires": 1}}"#
            )
            .is_err()
        );
        assert!(load(r#"{"openai": {"type": "api_key", "key": "k"}}"#).is_err());
        assert!(load(r#"[1]"#).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
