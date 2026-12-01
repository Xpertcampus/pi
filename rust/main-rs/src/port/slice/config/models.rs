//! The model catalog: built-in providers (`packages/ai/src/providers/data/*.json`, embedded),
//! `models.json` (`core/model-config.ts`), how they compose (`core/provider-composer.ts`) and which
//! providers have auth (`core/model-runtime.ts`, `core/resolve-config-value.ts`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;

use serde_json::{Map, Value, json};

use super::Decline;
use super::auth::{Credentials, Env, ProviderAuth, RequestAuth, is_command};
use super::json::{self, ParseError};

/// One chat model, as `ModelRuntime.getModels()` returns it.
#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    pub provider: String,
    pub id: String,
    pub name: Option<String>,
    pub api: String,
    pub base_url: String,
    pub reasoning: bool,
    pub input: Vec<String>,
    pub context_window: f64,
    pub max_tokens: f64,
    /// The whole JS model object, keys in the original's order.
    pub raw: Value,
}

impl Model {
    fn from_raw(raw: Value) -> Option<Model> {
        let s = |k: &str| raw.get(k).and_then(Value::as_str).map(String::from);
        Some(Model {
            provider: s("provider")?,
            id: s("id")?,
            name: s("name"),
            api: s("api")?,
            base_url: s("baseUrl")?,
            reasoning: raw.get("reasoning").and_then(Value::as_bool)?,
            input: raw
                .get("input")?
                .as_array()?
                .iter()
                .map(|v| v.as_str().map(String::from))
                .collect::<Option<_>>()?,
            context_window: raw.get("contextWindow")?.as_f64()?,
            max_tokens: raw.get("maxTokens")?.as_f64()?,
            raw,
        })
    }
}

/// The built-in provider catalogs, sorted by provider id as `builtinProviderCatalog` lists them.
/// A unit test checks this list against the data folder.
const BUILTIN_DATA: &[(&str, &str)] = &[
    (
        "amazon-bedrock",
        include_str!("../../../../../../packages/ai/src/providers/data/amazon-bedrock.json"),
    ),
    (
        "ant-ling",
        include_str!("../../../../../../packages/ai/src/providers/data/ant-ling.json"),
    ),
    (
        "anthropic",
        include_str!("../../../../../../packages/ai/src/providers/data/anthropic.json"),
    ),
    (
        "azure",
        include_str!("../../../../../../packages/ai/src/providers/data/azure.json"),
    ),
    (
        "baseten",
        include_str!("../../../../../../packages/ai/src/providers/data/baseten.json"),
    ),
    (
        "cerebras",
        include_str!("../../../../../../packages/ai/src/providers/data/cerebras.json"),
    ),
    (
        "cloudflare-ai-gateway",
        include_str!("../../../../../../packages/ai/src/providers/data/cloudflare-ai-gateway.json"),
    ),
    (
        "cloudflare-workers-ai",
        include_str!("../../../../../../packages/ai/src/providers/data/cloudflare-workers-ai.json"),
    ),
    (
        "deepseek",
        include_str!("../../../../../../packages/ai/src/providers/data/deepseek.json"),
    ),
    (
        "fireworks",
        include_str!("../../../../../../packages/ai/src/providers/data/fireworks.json"),
    ),
    (
        "github-copilot",
        include_str!("../../../../../../packages/ai/src/providers/data/github-copilot.json"),
    ),
    (
        "google",
        include_str!("../../../../../../packages/ai/src/providers/data/google.json"),
    ),
    (
        "google-vertex",
        include_str!("../../../../../../packages/ai/src/providers/data/google-vertex.json"),
    ),
    (
        "groq",
        include_str!("../../../../../../packages/ai/src/providers/data/groq.json"),
    ),
    (
        "huggingface",
        include_str!("../../../../../../packages/ai/src/providers/data/huggingface.json"),
    ),
    (
        "kimi-coding",
        include_str!("../../../../../../packages/ai/src/providers/data/kimi-coding.json"),
    ),
    (
        "meta",
        include_str!("../../../../../../packages/ai/src/providers/data/meta.json"),
    ),
    (
        "minimax",
        include_str!("../../../../../../packages/ai/src/providers/data/minimax.json"),
    ),
    (
        "minimax-cn",
        include_str!("../../../../../../packages/ai/src/providers/data/minimax-cn.json"),
    ),
    (
        "mistral",
        include_str!("../../../../../../packages/ai/src/providers/data/mistral.json"),
    ),
    (
        "moonshotai",
        include_str!("../../../../../../packages/ai/src/providers/data/moonshotai.json"),
    ),
    (
        "moonshotai-cn",
        include_str!("../../../../../../packages/ai/src/providers/data/moonshotai-cn.json"),
    ),
    (
        "nvidia",
        include_str!("../../../../../../packages/ai/src/providers/data/nvidia.json"),
    ),
    (
        "openai",
        include_str!("../../../../../../packages/ai/src/providers/data/openai.json"),
    ),
    (
        "openai-codex",
        include_str!("../../../../../../packages/ai/src/providers/data/openai-codex.json"),
    ),
    (
        "opencode",
        include_str!("../../../../../../packages/ai/src/providers/data/opencode.json"),
    ),
    (
        "opencode-go",
        include_str!("../../../../../../packages/ai/src/providers/data/opencode-go.json"),
    ),
    (
        "openrouter",
        include_str!("../../../../../../packages/ai/src/providers/data/openrouter.json"),
    ),
    (
        "qwen-token-plan",
        include_str!("../../../../../../packages/ai/src/providers/data/qwen-token-plan.json"),
    ),
    (
        "qwen-token-plan-cn",
        include_str!("../../../../../../packages/ai/src/providers/data/qwen-token-plan-cn.json"),
    ),
    (
        "qwen-token-plan-individual",
        include_str!(
            "../../../../../../packages/ai/src/providers/data/qwen-token-plan-individual.json"
        ),
    ),
    (
        "qwen-token-plan-individual-cn",
        include_str!(
            "../../../../../../packages/ai/src/providers/data/qwen-token-plan-individual-cn.json"
        ),
    ),
    (
        "radius",
        include_str!("../../../../../../packages/ai/src/providers/data/radius.json"),
    ),
    (
        "together",
        include_str!("../../../../../../packages/ai/src/providers/data/together.json"),
    ),
    (
        "typesafe",
        include_str!("../../../../../../packages/ai/src/providers/data/typesafe.json"),
    ),
    (
        "vercel-ai-gateway",
        include_str!("../../../../../../packages/ai/src/providers/data/vercel-ai-gateway.json"),
    ),
    (
        "xai",
        include_str!("../../../../../../packages/ai/src/providers/data/xai.json"),
    ),
    (
        "xiaomi",
        include_str!("../../../../../../packages/ai/src/providers/data/xiaomi.json"),
    ),
    (
        "xiaomi-token-plan-ams",
        include_str!("../../../../../../packages/ai/src/providers/data/xiaomi-token-plan-ams.json"),
    ),
    (
        "xiaomi-token-plan-cn",
        include_str!("../../../../../../packages/ai/src/providers/data/xiaomi-token-plan-cn.json"),
    ),
    (
        "xiaomi-token-plan-sgp",
        include_str!("../../../../../../packages/ai/src/providers/data/xiaomi-token-plan-sgp.json"),
    ),
    (
        "zai",
        include_str!("../../../../../../packages/ai/src/providers/data/zai.json"),
    ),
    (
        "zai-coding-cn",
        include_str!("../../../../../../packages/ai/src/providers/data/zai-coding-cn.json"),
    ),
];

/// Ids that are taken by built-in providers, including the llama.cpp extension's.
pub fn is_builtin_provider(id: &str) -> bool {
    id == "llama.cpp" || BUILTIN_DATA.iter().any(|(p, _)| *p == id)
}

/// The built-in chat models (`flattenChatModelCatalog` of each provider), in catalog order.
pub fn builtin_models() -> Vec<Model> {
    let mut models = Vec::new();
    for (_, data) in BUILTIN_DATA {
        let groups: Map<String, Value> = serde_json::from_str(data).expect("embedded catalog");
        // Object.fromEntries keyed by id: the last duplicate wins at the first one's place.
        let mut by_id = Map::new();
        for group in groups.values() {
            for model in group.as_object().into_iter().flat_map(|g| g.values()) {
                if model.get("type").and_then(Value::as_str) == Some("chat")
                    && let Some(id) = model.get("id").and_then(Value::as_str)
                {
                    by_id.insert(id.to_string(), model.clone());
                }
            }
        }
        models.extend(
            by_id
                .into_iter()
                .filter_map(|(_, raw)| Model::from_raw(raw)),
        );
    }
    models
}

/// A `models.json` provider, in the subset of the schema this port reads.
#[derive(Clone, Debug)]
pub struct CustomProvider {
    pub id: String,
    /// `name`, else the id.
    pub name: String,
    pub base_url: String,
    pub api_key: String,
    pub models: Vec<Model>,
}

/// `ModelConfig.load`: the custom providers, or the error the original reports as a warning.
#[derive(Debug, Default)]
pub struct ModelsJson {
    pub providers: Vec<CustomProvider>,
    pub overrides: Vec<BuiltinOverride>,
    pub error: Option<String>,
}

/// `ModelConfig.load(path)` plus the composition checks of `composeModelProvider`. Declines for
/// schema errors (typebox messages), comments around invalid JSON, and every key it does not port.
pub fn load_models_json(path: &Path) -> Result<ModelsJson, Decline> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(ModelsJson::default()),
        Err(_) => return Err(Decline("models.json unreadable")),
    };
    let content = String::from_utf8_lossy(&bytes);
    let stripped = json::strip_json_comments(json::strip_bom(&content));
    let parsed = match json::parse(&stripped) {
        Ok(v) => v,
        Err(ParseError::Message(m)) => {
            return Ok(ModelsJson {
                providers: Vec::new(),
                overrides: Vec::new(),
                error: Some(format!(
                    "Failed to parse models.json: {m}\n\nFile: {}",
                    path.display()
                )),
            });
        }
        Err(ParseError::Unsupported) => return Err(Decline("models.json parse error")),
    };
    let (providers, overrides) =
        custom_providers(&parsed).ok_or(Decline("models.json outside the ported schema"))?;
    Ok(ModelsJson {
        providers,
        overrides,
        error: None,
    })
}

fn non_empty_str(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| !s.is_empty())
}

/// `anthropic` with only `baseUrl` and `apiKey`: the models keep their catalog fields, with
/// the base URL replaced (`applyModelsJson`).
fn builtin_override(id: &str, p: &Map<String, Value>) -> Option<BuiltinOverride> {
    if id != "anthropic"
        || p.is_empty()
        || p.keys()
            .any(|k| !matches!(k.as_str(), "baseUrl" | "apiKey" | "compat"))
    {
        return None;
    }
    let get = |k: &str| match p.get(k) {
        None => Some(None),
        Some(v) => non_empty_str(v).map(|s| Some(s.to_string())),
    };
    let compat = match p.get("compat") {
        None => None,
        Some(c) => Some(
            c.as_object()
                .filter(|c| c.values().all(Value::is_boolean))?
                .clone(),
        ),
    };
    Some(BuiltinOverride {
        id: id.into(),
        base_url: get("baseUrl")?,
        api_key: get("apiKey")?,
        compat,
    })
}

type ProvidersJson = (Vec<CustomProvider>, Vec<BuiltinOverride>);

fn custom_providers(parsed: &Value) -> Option<ProvidersJson> {
    let top = parsed.as_object()?;
    if top.keys().any(|k| k != "$schema" && k != "providers")
        || top.get("$schema").is_some_and(|s| !s.is_string())
    {
        return None;
    }
    let mut out = Vec::new();
    let mut overrides = Vec::new();
    for (id, provider) in top.get("providers")?.as_object()? {
        // JS would order index-like ids first.
        if json::is_array_index(id) {
            return None;
        }
        let p = provider.as_object()?;
        if is_builtin_provider(id) {
            overrides.push(builtin_override(id, p)?);
            continue;
        }
        if p.keys()
            .any(|k| !matches!(k.as_str(), "name" | "baseUrl" | "apiKey" | "api" | "models"))
        {
            return None;
        }
        for k in ["name", "baseUrl", "apiKey", "api"] {
            if p.get(k).is_some_and(|v| non_empty_str(v).is_none()) {
                return None;
            }
        }
        // Without a key, composition fails with "no authentication method configured".
        let api_key = non_empty_str(p.get("apiKey")?)?.to_string();
        let base_url = p.get("baseUrl").and_then(non_empty_str);
        let api = p.get("api").and_then(non_empty_str);
        let none = Vec::new();
        let definitions = match p.get("models") {
            None => &none,
            Some(v) => v.as_array()?,
        };
        let mut models: Vec<Model> = Vec::new();
        for definition in definitions {
            let model = model_from_json(id, definition, api, base_url)?;
            // `models.findIndex(... id)`: a repeated id replaces the earlier entry in place.
            match models.iter().position(|m| m.id == model.id) {
                Some(i) => models[i] = model,
                None => models.push(model),
            }
        }
        out.push(CustomProvider {
            id: id.clone(),
            name: p
                .get("name")
                .and_then(non_empty_str)
                .unwrap_or(id)
                .to_string(),
            base_url: base_url.unwrap_or_default().to_string(),
            api_key,
            models,
        });
    }
    Some((out, overrides))
}

/// `modelFromJson` for a provider without a built-in base.
fn model_from_json(
    provider: &str,
    def: &Value,
    api: Option<&str>,
    base_url: Option<&str>,
) -> Option<Model> {
    let d = def.as_object()?;
    let allowed = [
        "id",
        "name",
        "api",
        "baseUrl",
        "reasoning",
        "input",
        "contextWindow",
        "maxTokens",
    ];
    if d.keys().any(|k| !allowed.contains(&k.as_str())) {
        return None;
    }
    let id = non_empty_str(d.get("id")?)?;
    for k in ["name", "api", "baseUrl"] {
        if d.get(k).is_some_and(|v| non_empty_str(v).is_none()) {
            return None;
        }
    }
    let positive = |k: &str| match d.get(k) {
        None => Some(None),
        Some(v) => v.as_f64().filter(|n| *n > 0.0).map(Some),
    };
    let context_window = positive("contextWindow")?.unwrap_or(128000.0);
    let max_tokens = positive("maxTokens")?.unwrap_or(16384.0);
    let reasoning = match d.get("reasoning") {
        None => false,
        Some(v) => v.as_bool()?,
    };
    let input: Vec<String> = match d.get("input") {
        None => vec!["text".into()],
        Some(v) => v
            .as_array()?
            .iter()
            .map(|m| {
                m.as_str()
                    .filter(|m| *m == "text" || *m == "image")
                    .map(String::from)
            })
            .collect::<Option<_>>()?,
    };
    let name = d.get("name").and_then(Value::as_str).unwrap_or(id);
    let api = d.get("api").and_then(Value::as_str).or(api)?;
    let base_url = d.get("baseUrl").and_then(Value::as_str).or(base_url)?;
    // Key order of the object literal in `modelFromJson`; undefined fields are left out.
    let raw = json!({
        "id": id,
        "name": name,
        "api": api,
        "provider": provider,
        "baseUrl": base_url,
        "reasoning": reasoning,
        "input": input,
        "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0 },
        "contextWindow": d.get("contextWindow").cloned().unwrap_or(json!(128000)),
        "maxTokens": d.get("maxTokens").cloned().unwrap_or(json!(16384)),
    });
    Some(Model {
        provider: provider.into(),
        id: id.into(),
        name: Some(name.into()),
        api: api.into(),
        base_url: base_url.into(),
        reasoning,
        input,
        context_window,
        max_tokens,
        raw,
    })
}

/// A `models.json` entry for a built-in provider: the ported subset (`baseUrl`, `apiKey`).
#[derive(Clone, Debug, Default)]
pub struct BuiltinOverride {
    pub id: String,
    pub base_url: Option<String>,
    pub api_key: Option<String>,
    /// `compat`, merged over each model's own (`mergeCompat`); boolean flags only.
    pub compat: Option<Map<String, Value>>,
}

/// Every model `ModelRuntime.getModels()` lists, and which providers have auth.
#[derive(Debug)]
pub struct Registry {
    pub models: Vec<Model>,
    configured: RefCell<Vec<String>>,
    /// The providers whose auth is ported: id, built-in anthropic, `models.json` `apiKey`.
    providers: Vec<(String, bool, Option<String>)>,
    /// Each of `providers`' display name (`Provider.name`) and `baseUrl`.
    names: Vec<String>,
    base_urls: Vec<String>,
    credentials: Credentials,
    /// `Availability refresh: <error>` of `ModelRuntime.getError()`: a stored credential threw
    /// when read, so the availability snapshot stayed empty.
    pub availability_error: Option<String>,
}

impl Registry {
    /// Built-in providers first, then `models.json` providers in file order, without stored
    /// credentials.
    pub fn new(
        builtins: Vec<Model>,
        custom: &[CustomProvider],
        env: &HashMap<String, String>,
    ) -> Result<Registry, Decline> {
        Registry::with_auth(builtins, custom, &[], Credentials::default(), env)
    }

    /// [`Registry::new`] with `models.json` overrides of built-in providers and the stored and
    /// runtime credentials. Built-in providers other than `anthropic` count as unauthenticated:
    /// the caller declines whenever they have credentials (see `env_is_clean`, `Credentials`).
    pub fn with_auth(
        builtins: Vec<Model>,
        custom: &[CustomProvider],
        overrides: &[BuiltinOverride],
        credentials: Credentials,
        env: &HashMap<String, String>,
    ) -> Result<Registry, Decline> {
        let mut models = builtins;
        for o in overrides {
            for m in models.iter_mut().filter(|m| m.provider == o.id) {
                if let Some(base_url) = &o.base_url {
                    m.base_url = base_url.clone();
                    m.raw["baseUrl"] = json!(base_url);
                }
                if let Some(compat) = &o.compat {
                    let mut merged = m.raw["compat"].as_object().cloned().unwrap_or_default();
                    merged.extend(compat.clone());
                    m.raw["compat"] = Value::Object(merged);
                }
            }
        }
        let anthropic_key = overrides
            .iter()
            .find(|o| o.id == "anthropic")
            .and_then(|o| o.api_key.clone());
        let mut providers = vec![("anthropic".to_string(), true, anthropic_key)];
        let mut names = vec!["Anthropic".to_string()];
        let anthropic_url = overrides
            .iter()
            .find(|o| o.id == "anthropic")
            .and_then(|o| o.base_url.clone());
        let mut base_urls =
            vec![anthropic_url.unwrap_or_else(|| "https://api.anthropic.com".into())];
        for provider in custom {
            names.push(provider.name.clone());
            base_urls.push(provider.base_url.clone());
            models.extend(provider.models.iter().cloned());
            providers.push((provider.id.clone(), false, Some(provider.api_key.clone())));
        }
        let mut registry = Registry {
            models,
            configured: RefCell::default(),
            providers,
            names,
            base_urls,
            credentials,
            availability_error: None,
        };
        let env = Env(env);
        // shortcut: `!command` values run through `/bin/sh -c`; Windows (`getShellConfig`) falls back.
        let command_key = registry.credentials.has_command()
            || registry
                .providers
                .iter()
                .any(|(_, _, k)| k.as_deref().is_some_and(is_command));
        if cfg!(not(unix)) && command_key {
            return Err(Decline("!command keys off unix"));
        }
        let crashing = registry.credentials.crashing();
        if crashing.len() > 1 {
            return Err(Decline("several unreadable auth.json credentials"));
        }
        for (id, ..) in &registry.providers {
            match registry
                .auth_of(id)
                .expect("listed")
                .check(&registry.credentials, &env)
            {
                Ok(true) => registry.configured.get_mut().push(id.clone()),
                Ok(false) => {}
                Err(e) => registry.availability_error = Some(e),
            }
        }
        if registry.availability_error.is_some() {
            registry.configured.get_mut().clear();
        }
        Ok(registry)
    }

    fn auth_of(&self, provider: &str) -> Option<ProviderAuth<'_>> {
        self.providers
            .iter()
            .find(|(id, ..)| id == provider)
            .map(|(id, anthropic, key)| ProviderAuth {
                id,
                anthropic: *anthropic,
                configured_key: key.as_deref(),
            })
    }

    /// `setRuntimeApiKey(provider, key)` (`--api-key`): the key shadows auth.json, and the
    /// provider's availability is checked again.
    pub fn set_runtime_api_key(
        &mut self,
        provider: &str,
        key: &str,
        env: &HashMap<String, String>,
    ) {
        self.credentials.set_runtime_api_key(provider, key);
        let configured = self
            .auth_of(provider)
            .is_some_and(|a| a.check(&self.credentials, &Env(env)) == Ok(true));
        self.set_configured(provider, configured);
    }

    fn set_configured(&self, provider: &str, configured: bool) {
        let mut list = self.configured.borrow_mut();
        list.retain(|p| p != provider);
        if configured {
            list.push(provider.into());
        }
    }

    /// `logout(provider)`: `delete` (the file's part) under the stored credential dropped, then the provider's
    /// availability checked again. `Ok(false)`, with nothing deleted, when `current` (the session's provider) would
    /// lose its auth: its next prompt shows an error this port does not. A failed `delete` keeps the credential.
    pub fn remove_stored(
        &self,
        provider: &str,
        current: &str,
        env: &HashMap<String, String>,
        delete: impl FnOnce() -> Result<(), String>,
    ) -> Result<bool, String> {
        let Some(stored) = self.credentials.remove(provider) else {
            return delete().map(|()| true);
        };
        let configured = self.check_auth(provider, env) == Ok(true);
        if provider == current && !configured {
            self.credentials.restore(provider, stored);
            return Ok(false);
        }
        if let Err(e) = delete() {
            self.credentials.restore(provider, stored);
            return Err(e);
        }
        self.set_configured(provider, configured);
        Ok(true)
    }

    /// `getProvider(id)?.name ?? id`.
    /// shortcut: built-in providers other than anthropic show their id; their stored credentials make startup fall
    /// back, so only a credential saved by another process mid-session shows one.
    pub fn provider_name<'a>(&'a self, id: &'a str) -> &'a str {
        let index = self.providers.iter().position(|(p, ..)| p == id);
        index.map_or(id, |i| &self.names[i])
    }

    /// `describeProvider(modelRuntime, provider)` of the bug report, its `baseUrl` not yet redacted: `None` for a
    /// provider whose auth is not ported.
    /// shortcut: provider headers, OAuth credentials and extension providers are declined at startup, so their
    /// names are empty and their flags false.
    pub fn describe_provider(&self, id: &str, env: &HashMap<String, String>) -> Option<Value> {
        let index = self.providers.iter().position(|(p, ..)| p == id)?;
        let (_, anthropic, key) = &self.providers[index];
        let env = Env(env);
        // `getProviderAuthStatus(id)`.
        let status = if self.credentials.has_runtime(id) {
            json!({"configured": true, "source": "runtime"})
        } else if self.credentials.has_stored(id) {
            json!({"configured": self.has_configured_auth(id), "source": "stored"})
        } else if let Some(key) = key {
            let names = super::auth::env_names(key);
            if is_command(key) {
                json!({"configured": true, "source": "models_json_command"})
            } else if names.is_empty() {
                json!({"configured": true, "source": "models_json_key"})
            } else if names.iter().all(|n| env.ctx(n).is_some()) {
                json!({"configured": true, "source": "environment", "label": names.join(", ")})
            } else {
                json!({"configured": false})
            }
        } else {
            match anthropic
                .then(|| super::auth::anthropic_ambient_source(&env))
                .flatten()
            {
                Some(label) => json!({"configured": true, "source": "environment", "label": label}),
                None => json!({"configured": false}),
            }
        };
        let auth_types: &[&str] = if *anthropic {
            &["api_key", "oauth"]
        } else {
            &["api_key"]
        };
        Some(json!({"id": id, "name": self.names[index],
            "baseUrl": self.base_urls[index],
            "headerNames": [], "authTypes": auth_types, "authStatus": status, "usingOAuth": false,
            "registeredByExtension": false}))
    }

    /// Whether the port computes auth for `provider` (others must have none).
    pub fn auth_is_ported(&self, provider: &str) -> bool {
        self.auth_of(provider).is_some()
    }

    /// `hasConfiguredAuth(provider)`.
    pub fn has_configured_auth(&self, provider: &str) -> bool {
        self.configured.borrow().iter().any(|p| p == provider)
    }

    /// `checkAuth(provider)`, done again for one provider (the prompt's auth check).
    pub fn check_auth(
        &self,
        provider: &str,
        env: &HashMap<String, String>,
    ) -> Result<bool, String> {
        self.auth_of(provider)
            .map_or(Ok(false), |a| a.check(&self.credentials, &Env(env)))
    }

    /// `getAuth(provider)` for a request.
    pub fn request_auth(
        &self,
        provider: &str,
        env: &HashMap<String, String>,
    ) -> Result<Option<RequestAuth>, String> {
        self.auth_of(provider)
            .map_or(Ok(None), |a| a.resolve(&self.credentials, &Env(env)))
    }

    /// `getAvailable()`: the models of providers with auth, in `getModels()` order.
    pub fn available(&self) -> Vec<&Model> {
        self.models
            .iter()
            .filter(|m| self.has_configured_auth(&m.provider))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_list_matches_the_data_folder() {
        let dir = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../packages/ai/src/providers/data"
        );
        let mut ids: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| e.unwrap().file_name().into_string().ok())
            .filter(|f| f.ends_with(".json") && !f.starts_with('.'))
            .map(|f| f.trim_end_matches(".json").to_string())
            .collect();
        ids.sort();
        let listed: Vec<String> = BUILTIN_DATA.iter().map(|(id, _)| id.to_string()).collect();
        assert_eq!(listed, ids);
    }

    #[test]
    fn builtin_models_load() {
        // 1701 chat models, as `ModelRuntime.getModels()` listed them offline when this was written.
        let models = builtin_models();
        assert!(models.len() > 1000);
        assert_eq!(models[0].provider, "amazon-bedrock");
        assert!(
            models
                .iter()
                .any(|m| m.provider == "anthropic" && m.id == "claude-opus-5-5")
        );
    }

    fn custom(text: &str) -> Option<Vec<CustomProvider>> {
        custom_providers(&json::parse(text).unwrap()).map(|(c, _)| c)
    }

    #[test]
    fn reads_models_json_providers() {
        let p = custom(r#"{"providers": {"fake": {"baseUrl": "http://x/v1", "api": "openai-completions", "apiKey": "k",
            "models": [{"id": "a", "name": "A"}, {"id": "b", "reasoning": true, "contextWindow": 200000, "input": ["text", "image"]}, {"id": "a", "maxTokens": 5}]}}}"#)
        .unwrap();
        let m = &p[0].models;
        assert_eq!(m.len(), 2);
        assert_eq!(
            (m[0].id.as_str(), m[0].name.as_deref(), m[0].max_tokens),
            ("a", Some("a"), 5.0)
        );
        assert_eq!(
            (m[1].reasoning, m[1].context_window, m[1].input.len()),
            (true, 200000.0, 2)
        );
        assert_eq!(
            m[1].raw.to_string(),
            r#"{"id":"b","name":"b","api":"openai-completions","provider":"fake","baseUrl":"http://x/v1","reasoning":true,"input":["text","image"],"cost":{"input":0,"output":0,"cacheRead":0,"cacheWrite":0},"contextWindow":200000,"maxTokens":16384}"#
        );
    }

    #[test]
    fn declines_unported_models_json() {
        assert!(custom(r#"{"providers": {"fake": {"baseUrl": "u", "api": "a"}}}"#).is_none());
        assert!(custom(r#"{"providers": {"openai": {"apiKey": "k"}}}"#).is_none());
        assert!(custom(r#"{"providers": {"anthropic": {}}}"#).is_none());
        assert!(custom(r#"{"providers": {"anthropic": {"headers": {}}}}"#).is_none());
        let (_, o) = custom_providers(
            &json::parse(
                r#"{"providers": {"anthropic": {"baseUrl": "http://x", "apiKey": "$K"}}}"#,
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(
            (o[0].base_url.as_deref(), o[0].api_key.as_deref()),
            (Some("http://x"), Some("$K"))
        );
        assert!(custom(r#"{"providers": {"x": {"apiKey": "k", "headers": {}}}}"#).is_none());
        assert!(
            custom(r#"{"providers": {"x": {"apiKey": "k", "models": [{"id": "m"}]}}}"#).is_none()
        );
        assert!(custom(r#"{"other": 1, "providers": {}}"#).is_none());
        assert!(custom(r#"{}"#).is_none());
        assert_eq!(custom(r#"{"providers": {}}"#).unwrap().len(), 0);
    }

    #[test]
    fn auth_follows_the_api_key() {
        let p = |key: &str| CustomProvider {
            id: "x".into(),
            name: "x".into(),
            base_url: String::new(),
            api_key: key.into(),
            models: vec![],
        };
        let env: HashMap<String, String> = [
            ("SET".to_string(), "v".to_string()),
            ("BLANK".to_string(), " ".to_string()),
        ]
        .into();
        let auth = |key: &str| {
            Registry::new(vec![], &[p(key)], &env)
                .unwrap()
                .has_configured_auth("x")
        };
        assert!(
            auth("literal") && auth("!cmd") && auth("$SET") && auth("a${SET}b") && auth("$$UNSET")
        );
        assert!(!auth("$UNSET") && !auth("${UNSET}") && !auth("$BLANK"));
    }

    #[test]
    fn removing_a_stored_key_keeps_the_current_providers_auth() {
        let dir = std::env::temp_dir().join(format!("pi-logout-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("auth.json");
        std::fs::write(&path, r#"{"anthropic": {"type": "api_key", "key": "k"}, "x": {"type": "api_key", "key": "s"}}"#)
            .unwrap();
        let credentials = Credentials::load(&path, &|_| true, &|_| true).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        let x = CustomProvider {
            id: "x".into(),
            name: "Ex".into(),
            base_url: String::new(),
            api_key: "models-key".into(),
            models: vec![],
        };
        let env = HashMap::new();
        let registry = Registry::with_auth(vec![], &[x], &[], credentials, &env).unwrap();
        assert_eq!(
            (registry.provider_name("x"), registry.provider_name("y")),
            ("Ex", "y")
        );
        // anthropic's only key: kept while it is the session's provider, and when the file write fails.
        assert_eq!(
            registry.remove_stored("anthropic", "anthropic", &env, || Ok(())),
            Ok(false)
        );
        let failed = registry.remove_stored("anthropic", "x", &env, || Err("no".into()));
        assert_eq!(failed, Err("no".into()));
        assert!(registry.has_configured_auth("anthropic"));
        assert_eq!(
            registry.remove_stored("anthropic", "x", &env, || Ok(())),
            Ok(true)
        );
        assert!(!registry.has_configured_auth("anthropic"));
        // x falls back to its models.json key.
        assert_eq!(registry.remove_stored("x", "x", &env, || Ok(())), Ok(true));
        let auth = registry.request_auth("x", &env).unwrap().unwrap();
        assert_eq!(auth.api_key.as_deref(), Some("models-key"));
    }
}
