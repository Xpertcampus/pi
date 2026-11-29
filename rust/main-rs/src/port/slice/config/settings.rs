//! The global `settings.json` of the agent dir, as far as print mode reads it.
//!
//! Ports `core/settings-manager.ts` (`SettingsManager.create`, `migrateSettings`, the getters
//! print mode calls: `getDefaultProvider`, `getDefaultModel`, `getDefaultThinkingLevel`,
//! `getModelThinkingLevel`, `getRetrySettings`, `getProviderRetrySettings`) and the defaults of
//! `core/settings-defaults.ts`.
//!
//! A run is claimed only when every key is one of these, with a value of the type pi writes:
//! - read: `defaultProvider`, `defaultModel` (`findInitialModel`), `defaultThinkingLevel`,
//!   `modelThinkingLevels` (the session's thinking level), `retry.enabled`, `retry.maxRetries`,
//!   `retry.baseDelayMs`, `retry.maxAgentDelayMs` (the agent's retries);
//! - without effect in print mode: `lastChangelogVersion` (interactive changelog), `theme`
//!   (`initTheme` falls back silently and print mode draws nothing), `retry.maxDelayMs` and
//!   `retry.provider.maxRetryDelayMs` (they only bound provider-level retries), and
//!   `retry.provider.maxRetries` when it is 0 (the default: no provider-level retries).
//!
//! Anything else declines: other keys, other value types, a file that does not parse, and the
//! project `.pi/settings.json` (it needs the project trust flow; `config::load` declines a
//! project `.pi` folder).

use std::path::Path;

use serde_json::{Map, Value};

use super::Decline;
use super::json::strip_bom;
use super::resolve::is_valid_thinking_level;

/// `getRetrySettings()`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RetrySettings {
    pub enabled: bool,
    pub max_retries: u64,
    pub base_delay_ms: u64,
    pub max_agent_delay_ms: u64,
}

impl Default for RetrySettings {
    fn default() -> Self {
        RetrySettings {
            enabled: true,
            max_retries: 3,
            base_delay_ms: 2000,
            max_agent_delay_ms: 60_000,
        }
    }
}

impl RetrySettings {
    /// `retryDelayMs(policy, attempt)`.
    pub fn delay_ms(&self, attempt: u32) -> u64 {
        let factor = 1u64
            .checked_shl(attempt.saturating_sub(1))
            .unwrap_or(u64::MAX);
        const MAX_SAFE: u64 = (1 << 53) - 1;
        let delay = self.base_delay_ms.saturating_mul(factor).min(MAX_SAFE);
        delay.min(self.max_agent_delay_ms)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    pub default_provider: Option<String>,
    pub default_model: Option<String>,
    pub default_thinking_level: Option<String>,
    pub model_thinking_levels: Map<String, Value>,
    pub retry: RetrySettings,
}

impl Settings {
    /// The saved default model, when both halves are set (`defaultProvider && defaultModelId`).
    pub fn default_model(&self) -> Option<(&str, &str)> {
        match (&self.default_provider, &self.default_model) {
            (Some(p), Some(m)) if !p.is_empty() && !m.is_empty() => Some((p, m)),
            _ => None,
        }
    }

    /// `options.thinkingLevel ?? getModelThinkingLevel(model) ?? getDefaultThinkingLevel() ??
    /// "medium"` (`createAgentSession`), before clamping.
    pub fn thinking_level(&self, cli: Option<&str>, provider: &str, model_id: &str) -> String {
        let per_model = self
            .model_thinking_levels
            .get(&format!("{provider}/{model_id}"))
            .and_then(Value::as_str)
            .filter(|l| !l.is_empty());
        cli.or(per_model)
            .or(self.default_thinking_level.as_deref())
            .unwrap_or("medium")
            .to_string()
    }
}

/// A non-negative safe integer.
fn count(v: &Value) -> Option<u64> {
    v.as_u64().filter(|n| *n < (1 << 53))
}

fn level(v: &Value) -> Option<String> {
    v.as_str()
        .filter(|l| is_valid_thinking_level(l))
        .map(String::from)
}

fn retry(v: &Value, out: &mut RetrySettings) -> Option<()> {
    for (key, value) in v.as_object()? {
        match key.as_str() {
            "enabled" => out.enabled = value.as_bool()?,
            "maxRetries" => out.max_retries = count(value)?,
            "baseDelayMs" => out.base_delay_ms = count(value)?,
            "maxAgentDelayMs" => out.max_agent_delay_ms = count(value)?,
            "maxDelayMs" => {
                value.as_f64()?;
            }
            "provider" => {
                for (key, value) in value.as_object()? {
                    match key.as_str() {
                        "maxRetryDelayMs" => {
                            value.as_f64()?;
                        }
                        "maxRetries" if value.as_u64() == Some(0) => {}
                        _ => return None,
                    }
                }
            }
            _ => return None,
        }
    }
    Some(())
}

fn parse(text: &str) -> Option<Settings> {
    let parsed: Value = serde_json::from_str(strip_bom(text)).ok()?;
    let mut settings = Settings::default();
    for (key, value) in parsed.as_object()? {
        match key.as_str() {
            "lastChangelogVersion" | "theme" => {
                value.as_str()?;
            }
            "defaultProvider" => settings.default_provider = Some(value.as_str()?.into()),
            "defaultModel" => settings.default_model = Some(value.as_str()?.into()),
            "defaultThinkingLevel" => settings.default_thinking_level = Some(level(value)?),
            "modelThinkingLevels" => {
                let levels = value.as_object()?;
                if levels.values().any(|v| level(v).is_none()) {
                    return None;
                }
                settings.model_thinking_levels = levels.clone();
            }
            "retry" => retry(value, &mut settings.retry)?,
            _ => return None,
        }
    }
    Some(settings)
}

/// Reads `<agent dir>/settings.json` (absent or empty: the defaults).
pub fn load(path: &Path) -> Result<Settings, Decline> {
    match std::fs::read_to_string(path) {
        Ok(text) if text.is_empty() => Ok(Settings::default()),
        Ok(text) => parse(&text).ok_or(Decline("settings.json outside the ported keys")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Settings::default()),
        Err(_) => Err(Decline("settings.json unreadable")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_ported_keys() {
        let s = parse(
            r#"{"lastChangelogVersion": "1.7.0", "theme": "dark", "defaultProvider": "anthropic",
            "defaultModel": "claude-sonnet-4-5", "defaultThinkingLevel": "high",
            "modelThinkingLevels": {"anthropic/claude-opus-4-6": "low"},
            "retry": {"baseDelayMs": 1, "maxRetries": 2, "provider": {"maxRetries": 0, "maxRetryDelayMs": 5}}}"#,
        )
        .unwrap();
        assert_eq!(s.default_model(), Some(("anthropic", "claude-sonnet-4-5")));
        assert_eq!(
            s.thinking_level(None, "anthropic", "claude-opus-4-6"),
            "low"
        );
        assert_eq!(s.thinking_level(None, "x", "y"), "high");
        assert_eq!(s.thinking_level(Some("off"), "x", "y"), "off");
        assert_eq!((s.retry.base_delay_ms, s.retry.max_retries), (1, 2));
        assert_eq!(
            [1, 2, 3].map(|a| RetrySettings::default().delay_ms(a)),
            [2000, 4000, 8000]
        );
        assert_eq!(RetrySettings::default().delay_ms(9), 60_000);
        assert_eq!(Settings::default().thinking_level(None, "x", "y"), "medium");
    }

    #[test]
    fn declines_the_rest() {
        for text in [
            "{",
            "[]",
            r#"{"packages": []}"#,
            r#"{"defaultThinkingLevel": "huge"}"#,
            r#"{"retry": {"baseDelayMs": 1.5}}"#,
            r#"{"retry": {"provider": {"maxRetries": 1}}}"#,
            r#"{"retry": {"provider": {"timeoutMs": 1}}}"#,
            r#"{"theme": 1}"#,
        ] {
            assert!(parse(text).is_none(), "{text}");
        }
        assert_eq!(parse("{}"), Some(Settings::default()));
    }
}
