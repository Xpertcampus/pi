//! Port of `packages/coding-agent/src/core/model-resolver.ts`: `--model` / `--provider` lookup
//! (`resolveCliModel`, `resolveModelReference`) and `findInitialModel` without settings.

use std::cmp::Ordering;

use super::Decline;
use super::collate::locale_compare;
use super::json::js_trim;
use super::models::{Model, Registry};

pub const THINKING_LEVELS: [&str; 7] = ["off", "minimal", "low", "medium", "high", "xhigh", "max"];

pub fn is_valid_thinking_level(level: &str) -> bool {
    THINKING_LEVELS.contains(&level)
}

/// `defaultModelPerProvider`, in its key order.
pub const DEFAULT_MODEL_PER_PROVIDER: &[(&str, &str)] = &[
    ("amazon-bedrock", "us.anthropic.claude-opus-5-5"),
    ("ant-ling", "Ling-3.1-flash"),
    ("anthropic", "claude-opus-5-5"),
    ("openai", "gpt-6.2-sol"),
    ("azure", "gpt-6.2-sol"),
    ("openai-codex", "gpt-6.2-sol"),
    ("radius", "balanced"),
    ("nvidia", "nvidia/nemotron-3.5-super-vl-120b-a12b"),
    ("deepseek", "deepseek-v4-pro"),
    ("google", "gemini-4-argon"),
    ("google-vertex", "gemini-4-argon"),
    ("github-copilot", "gpt-6.1-sol"),
    ("openrouter", "moonshotai/kimi-k2.7-code"),
    ("vercel-ai-gateway", "zai/glm-5.3"),
    ("xai", "grok-4.7"),
    ("groq", "openai/gpt-oss-120b"),
    ("cerebras", "gpt-oss-120b"),
    ("zai", "glm-5.3"),
    ("zai-coding-cn", "glm-5.3"),
    ("mistral", "mistral-medium-latest"),
    ("minimax", "MiniMax-M3"),
    ("minimax-cn", "MiniMax-M3"),
    ("moonshotai", "kimi-k2.7-code"),
    ("moonshotai-cn", "kimi-k2.7-code"),
    ("huggingface", "moonshotai/Kimi-K2.7-Code"),
    ("fireworks", "accounts/fireworks/models/kimi-k3"),
    ("together", "moonshotai/Kimi-K3"),
    ("baseten", "zai-org/GLM-5.3"),
    ("opencode", "kimi-k2.7-code"),
    ("opencode-go", "kimi-k3.1-pro"),
    ("kimi-coding", "kimi-for-coding"),
    ("meta", "muse-spark-1.3"),
    ("cloudflare-workers-ai", "@cf/zai-org/glm-5.3"),
    ("cloudflare-ai-gateway", "workers-ai/@cf/zai-org/glm-5.3"),
    ("qwen-token-plan", "qwen3.8-max"),
    ("qwen-token-plan-cn", "qwen3.8-max"),
    ("qwen-token-plan-individual", "qwen3.8-max"),
    ("qwen-token-plan-individual-cn", "qwen3.8-max"),
    ("xiaomi", "mimo-v2.6-pro"),
    ("xiaomi-token-plan-cn", "mimo-v2.6-pro"),
    ("xiaomi-token-plan-ams", "mimo-v2.6-pro"),
    ("xiaomi-token-plan-sgp", "mimo-v2.6-pro"),
];

#[derive(Clone, Copy, PartialEq)]
pub enum ThinkingSuffix {
    None,
    Strict,
    Lenient,
}

pub struct ReferenceRequest<'a> {
    pub text: &'a str,
    pub provider: Option<&'a str>,
    pub thinking_suffix: ThinkingSuffix,
    pub fuzzy: bool,
}

#[derive(Debug)]
pub struct Target<'m> {
    pub provider: String,
    pub provider_models: Vec<&'m Model>,
    pub model_text: String,
    pub model_id: String,
    pub thinking_level: Option<String>,
}

#[derive(Debug)]
pub enum ReferenceResult<'m> {
    Resolved {
        model: &'m Model,
        thinking_level: Option<String>,
        warning: Option<String>,
    },
    Ambiguous {
        candidates: Vec<&'m Model>,
        usable_count: usize,
    },
    NotFound(Option<Target<'m>>),
}

fn lower(s: &str) -> String {
    s.to_lowercase()
}

fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn split_thinking_suffix(text: &str) -> Option<(&str, &str)> {
    let colon = text.rfind(':')?;
    let suffix = &text[colon + 1..];
    is_valid_thinking_level(suffix).then_some((&text[..colon], suffix))
}

/// `splitProviderPrefix`: the longest known provider id before a `/`.
fn split_provider_prefix(text: &str, models: &[&Model]) -> Option<(String, String)> {
    let lower_text = units(&lower(text));
    let text_units = units(text);
    let mut best: Option<(String, String)> = None;
    let mut seen: Vec<&str> = Vec::new();
    for model in models {
        let provider = model.provider.as_str();
        // Later models of a provider already tried repeat its result.
        if seen.contains(&provider) {
            continue;
        }
        seen.push(provider);
        let prefix = lower(js_trim(provider));
        let provider_len = provider.encode_utf16().count();
        if prefix.is_empty()
            || best
                .as_ref()
                .is_some_and(|(p, _)| p.encode_utf16().count() >= provider_len)
        {
            continue;
        }
        let from = prefix.encode_utf16().count().min(lower_text.len());
        let Some(slash) = lower_text[from..]
            .iter()
            .position(|&u| u == u16::from(b'/'))
            .map(|i| i + from)
        else {
            continue;
        };
        if js_trim(&String::from_utf16_lossy(&lower_text[..slash])) != prefix {
            continue;
        }
        let model_text = js_trim(&String::from_utf16_lossy(
            &text_units[(slash + 1).min(text_units.len())..],
        ))
        .to_string();
        if !model_text.is_empty() {
            best = Some((provider.to_string(), model_text));
        }
    }
    best
}

fn fuzzy_matches<'m>(text: &str, models: &[&'m Model]) -> Vec<&'m Model> {
    let l = lower(text);
    models
        .iter()
        .copied()
        .filter(|m| {
            lower(&m.id).contains(&l) || m.name.as_deref().is_some_and(|n| lower(n).contains(&l))
        })
        .collect()
}

fn is_alias(id: &str) -> bool {
    let b = id.as_bytes();
    let dated =
        b.len() >= 9 && b[b.len() - 9] == b'-' && b[b.len() - 8..].iter().all(u8::is_ascii_digit);
    id.ends_with("-latest") || !dated
}

/// `bestFuzzyMatch`: prefer aliases, then the id that sorts last (`b.id.localeCompare(a.id)`).
fn best_fuzzy_match<'m>(matches: &[&'m Model]) -> Result<Option<&'m Model>, Decline> {
    let aliases: Vec<&Model> = matches
        .iter()
        .copied()
        .filter(|m| is_alias(&m.id))
        .collect();
    let list = if aliases.is_empty() {
        matches
    } else {
        &aliases[..]
    };
    let mut best: Option<&Model> = None;
    for &m in list {
        // A stable sort keeps the first of equal ids in front.
        let greater = match best {
            None => true,
            Some(b) => {
                locale_compare(&m.id, &b.id).ok_or(Decline("collation"))? == Ordering::Greater
            }
        };
        if greater {
            best = Some(m);
        }
    }
    Ok(best)
}

fn provider_count(models: &[&Model]) -> usize {
    let mut providers: Vec<&str> = models.iter().map(|m| m.provider.as_str()).collect();
    providers.sort_unstable();
    providers.dedup();
    providers.len()
}

fn select_reference<'m>(
    text: &str,
    pool: &[&'m Model],
    fuzzy: bool,
    usable: &dyn Fn(&str) -> bool,
) -> Result<Option<ReferenceResult<'m>>, Decline> {
    let lower_text = lower(text);
    let raw: Vec<&Model> = pool
        .iter()
        .copied()
        .filter(|m| lower(&m.id) == lower_text)
        .collect();
    let mut named: Option<&Model> = None;
    if let Some((provider, model_text)) = split_provider_prefix(text, pool) {
        let provider_models: Vec<&Model> = pool
            .iter()
            .copied()
            .filter(|m| m.provider == provider)
            .collect();
        let lower_model_text = lower(&model_text);
        named = provider_models
            .iter()
            .copied()
            .find(|m| lower(&m.id) == lower_model_text);
        named = named.or_else(|| raw.iter().copied().find(|m| m.provider == provider));
        if named.is_none() && fuzzy {
            named = best_fuzzy_match(&fuzzy_matches(&model_text, &provider_models))?;
        }
    }
    let others: Vec<&Model> = raw
        .iter()
        .copied()
        .filter(|m| !named.is_some_and(|n| std::ptr::eq(*m, n)))
        .collect();
    let candidates: Vec<&Model> = named.into_iter().chain(others.iter().copied()).collect();
    if candidates.is_empty() {
        return Ok(None);
    }
    let resolved = |model| {
        Ok(Some(ReferenceResult::Resolved {
            model,
            thinking_level: None,
            warning: None,
        }))
    };
    if provider_count(&candidates) == 1 {
        return resolved(candidates[0]);
    }
    if let Some(n) = named.filter(|n| usable(&n.provider)) {
        return resolved(n);
    }
    let usable_others: Vec<&Model> = others
        .iter()
        .copied()
        .filter(|m| usable(&m.provider))
        .collect();
    if usable_others.len() == 1 {
        return resolved(usable_others[0]);
    }
    if let (0, Some(n)) = (usable_others.len(), named) {
        return resolved(n);
    }
    Ok(Some(ReferenceResult::Ambiguous {
        candidates,
        usable_count: usable_others.len(),
    }))
}

fn select_fuzzy<'m>(
    matches: Vec<&'m Model>,
    usable: &dyn Fn(&str) -> bool,
) -> Result<Option<ReferenceResult<'m>>, Decline> {
    if matches.is_empty() {
        return Ok(None);
    }
    let usable_matches: Vec<&Model> = if provider_count(&matches) > 1 {
        matches
            .iter()
            .copied()
            .filter(|m| usable(&m.provider))
            .collect()
    } else {
        Vec::new()
    };
    let pool = if usable_matches.is_empty() {
        &matches
    } else {
        &usable_matches
    };
    let Some(best) = best_fuzzy_match(pool)? else {
        return Ok(None);
    };
    let tied: Vec<&Model> = pool.iter().copied().filter(|m| m.id == best.id).collect();
    if provider_count(&tied) == 1 {
        return Ok(Some(ReferenceResult::Resolved {
            model: best,
            thinking_level: None,
            warning: None,
        }));
    }
    let usable_count = if usable_matches.is_empty() {
        0
    } else {
        tied.len()
    };
    Ok(Some(ReferenceResult::Ambiguous {
        candidates: tied,
        usable_count,
    }))
}

fn with_thinking(
    result: ReferenceResult<'_>,
    level: Option<String>,
    new_warning: Option<String>,
) -> ReferenceResult<'_> {
    match result {
        ReferenceResult::Resolved { model, warning, .. } => ReferenceResult::Resolved {
            model,
            thinking_level: level,
            warning: new_warning.or(warning),
        },
        other => other,
    }
}

fn resolve_text<'m>(
    text: &str,
    request: &ReferenceRequest<'_>,
    pool: &[&'m Model],
    usable: &dyn Fn(&str) -> bool,
) -> Result<ReferenceResult<'m>, Decline> {
    if let Some(found) = select_reference(text, pool, request.fuzzy, usable)? {
        return Ok(found);
    }
    if request.fuzzy
        && let Some(found) = select_fuzzy(fuzzy_matches(text, pool), usable)?
    {
        return Ok(found);
    }
    if request.thinking_suffix == ThinkingSuffix::None {
        return Ok(ReferenceResult::NotFound(None));
    }
    if let Some((base, level)) = split_thinking_suffix(text) {
        let inner = resolve_text(base, request, pool, usable)?;
        if let ReferenceResult::Resolved {
            warning: Some(_), ..
        } = inner
        {
            return Ok(with_thinking(inner, None, None));
        }
        if let ReferenceResult::Ambiguous { .. } = inner {
            // The original copies the thinking level onto the ambiguous result; callers ignore it.
            return Ok(inner);
        }
        return Ok(with_thinking(inner, Some(level.to_string()), None));
    }
    if request.thinking_suffix == ThinkingSuffix::Strict {
        return Ok(ReferenceResult::NotFound(None));
    }
    let Some(colon) = text.rfind(':') else {
        return Ok(ReferenceResult::NotFound(None));
    };
    let inner = resolve_text(&text[..colon], request, pool, usable)?;
    let warning = format!(
        "Invalid thinking level \"{}\" in pattern \"{text}\". Using default instead.",
        &text[colon + 1..]
    );
    Ok(with_thinking(inner, None, Some(warning)))
}

/// `resolveModelReference`.
pub fn resolve_model_reference<'m>(
    request: &ReferenceRequest<'_>,
    models: &[&'m Model],
    usable: &dyn Fn(&str) -> bool,
) -> Result<ReferenceResult<'m>, Decline> {
    let text = js_trim(request.text);
    if text.is_empty() {
        return Ok(ReferenceResult::NotFound(None));
    }
    let constraint = request.provider.map(lower);
    let pool: Vec<&Model> = match &constraint {
        Some(c) => models
            .iter()
            .copied()
            .filter(|m| lower(&m.provider) == *c)
            .collect(),
        None => models.to_vec(),
    };
    let result = resolve_text(text, request, &pool, usable)?;
    if !matches!(result, ReferenceResult::NotFound(_)) {
        return Ok(result);
    }
    let split = split_provider_prefix(text, &pool);
    let anchor = match &constraint {
        Some(_) => pool.first().copied(),
        None => split
            .as_ref()
            .and_then(|(p, _)| pool.iter().copied().find(|m| m.provider == *p)),
    };
    let Some(anchor) = anchor else {
        return Ok(result);
    };
    let model_text = split.map_or_else(|| text.to_string(), |(_, t)| t);
    let suffix = match request.thinking_suffix {
        ThinkingSuffix::None => None,
        _ => split_thinking_suffix(&model_text),
    };
    let provider_models = std::iter::once(anchor)
        .chain(
            pool.iter()
                .copied()
                .filter(|m| m.provider == anchor.provider && !std::ptr::eq(*m, anchor)),
        )
        .collect();
    Ok(ReferenceResult::NotFound(Some(Target {
        provider: anchor.provider.clone(),
        provider_models,
        model_id: suffix.map_or_else(|| model_text.clone(), |(base, _)| base.to_string()),
        thinking_level: suffix.map(|(_, level)| level.to_string()),
        model_text,
    })))
}

/// Result of `resolveCliModel`.
#[derive(Debug, Default)]
pub struct CliModel {
    pub model: Option<Model>,
    pub thinking_level: Option<String>,
    pub warning: Option<String>,
    pub error: Option<String>,
}

fn error(message: String) -> CliModel {
    CliModel {
        error: Some(message),
        ..Default::default()
    }
}

/// `buildFallbackModel`: the provider's default (or first) model under another id.
fn build_fallback_model(provider_models: &[&Model], model_id: &str) -> Model {
    let first = provider_models[0];
    let default_id = DEFAULT_MODEL_PER_PROVIDER
        .iter()
        .find(|(p, _)| *p == first.provider)
        .map(|(_, id)| *id);
    let base = default_id
        .and_then(|id| provider_models.iter().copied().find(|m| m.id == id))
        .unwrap_or(first);
    let mut model = base.clone();
    model.id = model_id.into();
    model.name = Some(model_id.into());
    if let Some(raw) = model.raw.as_object_mut() {
        raw.insert("id".into(), model_id.into());
        raw.insert("name".into(), model_id.into());
    }
    model
}

/// `resolveCliModel`: `--provider`, `--model` and `--thinking` to a model, a warning or an error.
pub fn resolve_cli_model(
    cli_provider: Option<&str>,
    cli_model: Option<&str>,
    cli_thinking: Option<&str>,
    inline_api_key: bool,
    registry: &Registry,
) -> Result<CliModel, Decline> {
    let Some(cli_model) = cli_model.filter(|m| !m.is_empty()) else {
        return Ok(CliModel::default());
    };
    let models: Vec<&Model> = registry.models.iter().collect();
    if models.is_empty() {
        return Ok(error(
            "No models available. Check your installation or add models to models.json.".into(),
        ));
    }
    let cli_provider = cli_provider.filter(|p| !p.is_empty());
    let provider = cli_provider.and_then(|cp| {
        let l = lower(cp);
        models
            .iter()
            .find(|m| lower(&m.provider) == l)
            .map(|m| m.provider.clone())
    });
    if let (Some(cp), None) = (cli_provider, &provider) {
        return Ok(error(format!(
            "Unknown provider \"{cp}\". Use --list-models to see available providers/models."
        )));
    }
    let usable = |p: &str| !inline_api_key && registry.has_configured_auth(p);
    let request = ReferenceRequest {
        text: cli_model,
        provider: provider.as_deref(),
        thinking_suffix: ThinkingSuffix::Strict,
        fuzzy: true,
    };
    let target = match resolve_model_reference(&request, &models, &usable)? {
        ReferenceResult::Resolved {
            model,
            thinking_level,
            warning,
        } => {
            return Ok(CliModel {
                model: Some(model.clone()),
                thinking_level,
                warning,
                error: None,
            });
        }
        ReferenceResult::Ambiguous {
            candidates,
            usable_count,
        } => {
            let mut matches: Vec<String> = candidates
                .iter()
                .map(|m| format!("{}/{}", m.provider, m.id))
                .collect();
            if matches.iter().any(|m| locale_compare(m, m).is_none()) {
                return Err(Decline("collation"));
            }
            matches.sort_by(|a, b| locale_compare(a, b).unwrap_or(Ordering::Equal));
            let hint = if inline_api_key {
                "--api-key does not choose a provider."
            } else if usable_count == 0 {
                "No matching provider is authenticated."
            } else {
                "More than one matching provider is authenticated."
            };
            return Ok(error(format!(
                "Model \"{cli_model}\" is ambiguous across providers: {}. {hint} Use --provider or provider/model.",
                matches.join(", ")
            )));
        }
        ReferenceResult::NotFound(None) => {
            return Ok(error(format!(
                "Model \"{cli_model}\" not found. Use --list-models to see available models."
            )));
        }
        ReferenceResult::NotFound(Some(target)) => target,
    };
    let model_id = if cli_thinking.is_some() {
        &target.model_text
    } else {
        &target.model_id
    };
    let fallback_thinking = if cli_thinking.is_some() {
        None
    } else {
        target.thinking_level.clone()
    };
    let mut model = build_fallback_model(&target.provider_models, model_id);
    if cli_thinking
        .or(fallback_thinking.as_deref())
        .is_some_and(|t| t != "off")
    {
        model.reasoning = true;
        if let Some(raw) = model.raw.as_object_mut() {
            raw.insert("reasoning".into(), true.into());
        }
    }
    Ok(CliModel {
        model: Some(model),
        thinking_level: fallback_thinking,
        warning: Some(format!(
            "Model \"{model_id}\" not found for provider \"{}\". Using custom model id.",
            target.provider
        )),
        error: None,
    })
}

/// `findInitialModel` with no scoped models: the saved default (`defaultProvider` /
/// `defaultModel`) when its provider has auth, else a known provider's default model among the
/// available ones, else the first available model.
pub fn find_initial_model<'r>(
    registry: &'r Registry,
    saved: Option<(&str, &str)>,
) -> Option<&'r Model> {
    if let Some((provider, id)) = saved
        && let Some(found) = registry
            .models
            .iter()
            .find(|m| m.provider == provider && m.id == id)
        && registry.has_configured_auth(&found.provider)
    {
        return Some(found);
    }
    let available = registry.available();
    DEFAULT_MODEL_PER_PROVIDER
        .iter()
        .find_map(|(p, id)| {
            available
                .iter()
                .copied()
                .find(|m| m.provider == *p && m.id == *id)
        })
        .or_else(|| available.first().copied())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port::slice::config::models::{CustomProvider, builtin_models};
    use serde_json::json;

    fn model(provider: &str, id: &str, name: &str) -> Model {
        Model {
            provider: provider.into(),
            id: id.into(),
            name: Some(name.into()),
            api: "openai-completions".into(),
            base_url: "http://x".into(),
            reasoning: false,
            input: vec!["text".into()],
            context_window: 128000.0,
            max_tokens: 16384.0,
            raw: json!({"id": id, "name": name, "provider": provider}),
        }
    }

    fn fake_registry() -> Registry {
        let custom = CustomProvider {
            id: "fake".into(),
            name: "fake".into(),
            base_url: "http://x".into(),
            api_key: "test-key".into(),
            models: vec![
                model("fake", "fake-1", "Fake 1"),
                model("fake", "fake-2", "Fake Two"),
            ],
        };
        Registry::new(builtin_models(), &[custom], &Default::default()).unwrap()
    }

    fn resolve(
        registry: &Registry,
        provider: Option<&str>,
        m: &str,
        thinking: Option<&str>,
    ) -> CliModel {
        resolve_cli_model(provider, Some(m), thinking, false, registry).unwrap()
    }

    #[test]
    fn exact_and_fuzzy_matches() {
        let r = fake_registry();
        let got = resolve(&r, None, "fake/fake-1", None);
        assert_eq!(got.model.unwrap().id, "fake-1");
        let got = resolve(&r, None, "fake-2:high", None);
        assert_eq!(
            (
                got.model.unwrap().id.as_str(),
                got.thinking_level.as_deref()
            ),
            ("fake-2", Some("high"))
        );
        // "Fake Two" matches by name.
        assert_eq!(resolve(&r, None, "two", None).model.unwrap().id, "fake-2");
        assert_eq!(
            resolve(&r, Some("FAKE"), "1", None).model.unwrap().id,
            "fake-1"
        );
    }

    #[test]
    fn errors() {
        let r = fake_registry();
        assert_eq!(
            resolve(&r, None, "nope/none", None).error.unwrap(),
            "Model \"nope/none\" not found. Use --list-models to see available models."
        );
        assert_eq!(
            resolve(&r, None, "héllo wörld", None).error.unwrap(),
            "Model \"héllo wörld\" not found. Use --list-models to see available models."
        );
        assert_eq!(
            resolve(&r, Some("nope"), "x", None).error.unwrap(),
            "Unknown provider \"nope\". Use --list-models to see available providers/models."
        );
        // A strict suffix that is no thinking level stays part of the id.
        assert!(resolve(&r, None, "zzzz-nothing:huge", None).error.is_some());
        assert!(
            resolve_cli_model(None, Some(""), None, false, &r)
                .unwrap()
                .model
                .is_none()
        );
    }

    #[test]
    fn custom_id_on_a_known_provider() {
        let r = fake_registry();
        let got = resolve(&r, None, "fake/custom-x:high", None);
        let m = got.model.unwrap();
        assert_eq!(
            (m.id.as_str(), m.provider.as_str(), m.reasoning),
            ("custom-x", "fake", true)
        );
        assert_eq!(got.thinking_level.as_deref(), Some("high"));
        assert_eq!(
            got.warning.unwrap(),
            "Model \"custom-x\" not found for provider \"fake\". Using custom model id."
        );
        // With --thinking, the suffix stays in the id.
        let got = resolve(&r, None, "fake/custom-x:high", Some("low"));
        assert_eq!(got.model.unwrap().id, "custom-x:high");
    }

    #[test]
    fn ambiguity_across_providers() {
        let models = [model("a", "m-1", "M"), model("b", "m-1", "M")];
        let refs: Vec<&Model> = models.iter().collect();
        let request = ReferenceRequest {
            text: "m-1",
            provider: None,
            thinking_suffix: ThinkingSuffix::Strict,
            fuzzy: true,
        };
        let got = resolve_model_reference(&request, &refs, &|_| false).unwrap();
        assert!(matches!(
            got,
            ReferenceResult::Ambiguous {
                usable_count: 0,
                ..
            }
        ));
        let got = resolve_model_reference(&request, &refs, &|p| p == "b").unwrap();
        assert!(matches!(got, ReferenceResult::Resolved { model, .. } if model.provider == "b"));
    }

    #[test]
    fn initial_model_and_aliases() {
        let r = fake_registry();
        assert_eq!(find_initial_model(&r, None).unwrap().id, "fake-1");
        assert!(
            is_alias("claude-x-latest") && is_alias("gpt-4o") && !is_alias("claude-3-20240229")
        );
    }
}
