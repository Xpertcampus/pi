//! One model request: the openai-completions request body, the SSE stream parsed into the
//! assistant message, its usage and stop reason, and the transcript helpers the request needs.
//!
//! Ports `packages/ai/src/api/openai-completions.ts` (`streamSimple`, `stream`, `buildParams`,
//! `convertMessages`, `convertTools`, `parseChunkUsage`, `mapStopReason`, `detectCompat`),
//! `api/simple-options.ts` (`clampMaxTokensToContext`), `api/transform-messages.ts`,
//! `utils/transcript.ts`, `utils/text.ts`, `utils/estimate.ts`, `utils/json-parse.ts`
//! (`parseToolCallArguments`), `utils/event-stream.ts` (`durationMs`), `models.ts`
//! (`calculateCost`, `clampThinkingLevel`) and the SSE reading of the `openai` SDK.
//!
//! API (messages, events and bodies are `serde_json::Value` in the TS key order):
//! - [`check_provider`]`(&Model) -> Result<Provider, Failure>`: [`check_model`] for
//!   openai-completions models, `anthropic::check_model` for Anthropic Messages ones.
//! - [`check_model`]`(&Model) -> Result<Compat, Failure>`: the compat settings of a model, or why
//!   the port does not talk to it.
//! - [`build_request`]`(&Model, &Compat, transcript, thinking_level) -> Result<Value, Failure>`:
//!   `streamSimple` up to the body the SDK posts (the transcript is the agent's messages after
//!   `convertToLlm`).
//! - [`check_transport`]`(&Model, env) -> Result<http::Route, Failure>`: how [`stream`] reaches
//!   the model (`http::route`: http or https, direct or through the proxy); checked before the
//!   first request.
//! - [`stream`]`(&Model, api_key, &body, &Route, on_step) -> Response` (async): connects, posts
//!   the body and reads the SSE stream. `on_step` gets [`Step::Sending`] once the connection is
//!   open, then a [`Step::Read`] ([`Progress`]: `message_start`'s message once, the assistant
//!   message events in their json-mode shape, the usage) after every network read. Every
//!   failure is a final message with `stopReason: "error"` and the original's `errorMessage`
//!   (HTTP status errors as the `openai` SDK and `formatProviderError` word them, `Connection
//!   error.: <cause>` with `http`'s causes, SSE error events, error finish reasons, a stream
//!   without finish reason). [`Response::unsent`] marks a connection failure the port cannot word
//!   (`http::Error::Unworded`): nothing was sent, so a first request can fall back.
//! - [`StreamState`]: the chunk parser behind `stream`, for tests and other transports.
//! - [`is_retryable_error`], [`is_context_overflow`]: `utils/retry.ts` and `utils/overflow.ts`.
//! - [`stringify`]: `JSON.stringify` with JS number formatting.
//! - Transcript helpers: [`system_message_text`], [`current_tools`], [`current_system_message`],
//!   [`tool_state_changes`], [`estimate_context_tokens`], [`context_tokens`],
//!   [`parse_tool_call_arguments`].
//!
//! Not ported ([`check_model`] or [`check_transport`] return [`Failure`] before any request):
//! `models.json` compat overrides, headers and thinking maps (the config slice declines them),
//! the non-OpenAI thinking formats (zai, qwen, deepseek, openrouter, together, ...), OpenRouter
//! cost and finish-reason extras, Anthropic cache control, prompt cache keys (api.openai.com),
//! and what `http::route` declines. Mid-stream data this port cannot read (`reasoning_details` /
//! `reasoning_opaque` replay data, grammar tool calls, tool arguments it cannot parse) ends the
//! response as an error message saying so, since the request cannot be taken back. Connection
//! failures after the connection opened get the SDK's bare `Connection error.`. Partial tool-call arguments (`StreamingJsonParser` snapshots) are not
//! built: json and text output only ever show the final arguments, which
//! `parse_tool_call_arguments` computes once the call ends.

use serde_json::{Map, Value, json};

use super::config::Model;
use super::config::json as js_json;
use super::http;
use crate::js;

/// The request cannot be made or read the way the original would; the caller falls back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure(pub String);

pub(super) fn fail<T>(why: impl Into<String>) -> Result<T, Failure> {
    Err(Failure(why.into()))
}

// ---------------------------------------------------------------------------------------------
// JSON and text helpers
// ---------------------------------------------------------------------------------------------

/// `JSON.stringify(value)`: compact, numbers as JS prints them.
pub fn stringify(value: &Value) -> String {
    let mut out = String::new();
    write_json(value, &mut out);
    out
}

fn write_json(value: &Value, out: &mut String) {
    match value {
        Value::Number(n) => out.push_str(&js::number_to_string(n.as_f64().unwrap_or(0.0))),
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_json(item, out);
            }
            out.push(']');
        }
        Value::Object(o) => {
            out.push('{');
            for (i, (k, item)) in o.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(k).unwrap_or_default());
                out.push(':');
                write_json(item, out);
            }
            out.push('}');
        }
        other => out.push_str(&serde_json::to_string(other).unwrap_or_default()),
    }
}

/// JS `text.length`.
pub(super) fn js_len(text: &str) -> f64 {
    text.encode_utf16().count() as f64
}

pub(super) fn str_of<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

pub(super) fn array_of<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

pub(super) fn role(v: &Value) -> &str {
    str_of(v, "role")
}

/// `contentText(content, separator)`.
fn content_text(content: &Value, separator: &str) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter(|b| str_of(b, "type") == "text")
            .map(|b| str_of(b, "text"))
            .collect::<Vec<_>>()
            .join(separator),
        _ => String::new(),
    }
}

/// `getSystemMessageText`: the content followed by the sections, empty parts left out.
pub fn system_message_text(message: &Value) -> String {
    let mut parts = vec![content_text(&message["content"], "\n")];
    if let Some(sections) = message.get("sections").and_then(Value::as_object) {
        parts.extend(
            sections
                .values()
                .filter_map(|v| v.as_str().map(String::from)),
        );
    }
    parts.retain(|p| !p.is_empty());
    parts.join("\n\n")
}

/// `renderSystemMessageUpdate`: a later system message, its section changes framed by name.
pub fn render_system_message_update(message: &Value) -> String {
    let mut parts = Vec::new();
    let text = content_text(&message["content"], "\n");
    if !text.is_empty() {
        parts.push(text);
    }
    for (name, value) in message
        .get("sections")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        parts.push(match value.as_str() {
            Some(text) => format!("Updated system prompt section \"{name}\":\n\n{text}"),
            None => format!("Removed system prompt section \"{name}\"."),
        });
    }
    parts.join("\n\n")
}

// ---------------------------------------------------------------------------------------------
// Transcript (utils/transcript.ts)
// ---------------------------------------------------------------------------------------------

/// `getCurrentTools`: the tools after every system message's changes, in insertion order.
pub fn current_tools(messages: &[Value]) -> Vec<Value> {
    let mut tools: Vec<Value> = Vec::new();
    for message in messages.iter().filter(|m| role(m) == "system") {
        for removed in array_of(message, "toolsRemoved") {
            tools.retain(|t| t["name"] != removed["name"]);
        }
        for added in array_of(message, "toolsAdded") {
            match tools.iter_mut().find(|t| t["name"] == added["name"]) {
                Some(slot) => *slot = added.clone(),
                None => tools.push(added.clone()),
            }
        }
    }
    tools
}

/// `getCurrentSystemMessage`: every system message replayed into one.
pub fn current_system_message(messages: &[Value]) -> Option<Value> {
    let mut content: Vec<String> = Vec::new();
    let mut sections = Map::new();
    let mut timestamp: Option<Value> = None;
    for message in messages.iter().filter(|m| role(m) == "system") {
        if timestamp.is_none() {
            timestamp = Some(message["timestamp"].clone());
        }
        let text = content_text(&message["content"], "\n");
        if !text.is_empty() {
            content.push(text);
        }
        if let Some(patch) = message.get("sections").and_then(Value::as_object) {
            for (name, value) in patch {
                if value.is_null() {
                    sections.shift_remove(name);
                } else {
                    sections.insert(name.clone(), value.clone());
                }
            }
        }
    }
    let tools = current_tools(messages);
    if timestamp.is_none() && tools.is_empty() {
        return None;
    }
    let mut head = Map::new();
    head.insert("role".into(), json!("system"));
    head.insert("content".into(), json!(content.join("\n\n")));
    if !sections.is_empty() {
        head.insert("sections".into(), Value::Object(sections));
    }
    if !tools.is_empty() {
        head.insert("toolsAdded".into(), Value::Array(tools));
    }
    head.insert("timestamp".into(), timestamp.unwrap_or(json!(0)));
    Some(Value::Object(head))
}

/// `collapseSystemMessages`: the replayed system message leads, later ones are dropped.
pub(super) fn collapse_system_messages(messages: &[Value]) -> Vec<Value> {
    current_system_message(messages)
        .into_iter()
        .chain(messages.iter().filter(|m| role(m) != "system").cloned())
        .collect()
}

/// `getToolStateChanges(previous, current)`: `(toolsAdded, toolsRemoved)`. Declarations are
/// compared serialized, as `declarationsEqual` does.
pub fn tool_state_changes(previous: &[Value], current: &[Value]) -> (Vec<Value>, Vec<Value>) {
    let same = |a: &Value, b: &Value| stringify(a) == stringify(b);
    let find = |list: &[Value], name: &Value| list.iter().find(|t| &t["name"] == name).cloned();
    let added = current
        .iter()
        .filter(|t| find(previous, &t["name"]).is_none_or(|p| !same(&p, t)))
        .cloned()
        .collect();
    let removed = previous
        .iter()
        .filter(|t| find(current, &t["name"]).is_none_or(|c| !same(t, &c)))
        .map(|t| json!({"name": t["name"]}))
        .collect();
    (added, removed)
}

// ---------------------------------------------------------------------------------------------
// Token estimate (utils/estimate.ts)
// ---------------------------------------------------------------------------------------------

const CHARS_PER_TOKEN: f64 = 3.5;
const ESTIMATED_IMAGE_CHARS: f64 = 4800.0;

fn usage_num(usage: &Value, key: &str) -> f64 {
    usage.get(key).and_then(Value::as_f64).unwrap_or(0.0)
}

/// `calculateContextTokens`.
/// `calculateContextTokens`.
pub fn context_tokens(usage: &Value) -> f64 {
    let total = usage_num(usage, "totalTokens");
    if total != 0.0 {
        return total;
    }
    ["input", "output", "cacheRead", "cacheWrite"]
        .iter()
        .map(|k| usage_num(usage, k))
        .sum()
}

fn estimate_text_tokens(text: &str) -> f64 {
    (js_len(text) / CHARS_PER_TOKEN).ceil()
}

fn estimate_content_tokens(content: &Value) -> f64 {
    let chars = match content {
        Value::String(s) => js_len(s),
        Value::Array(blocks) => blocks
            .iter()
            .map(|b| match str_of(b, "type") {
                "text" => js_len(str_of(b, "text")),
                _ => ESTIMATED_IMAGE_CHARS,
            })
            .sum(),
        _ => 0.0,
    };
    (chars / CHARS_PER_TOKEN).ceil()
}

fn estimate_tools_tokens(tools: &[Value]) -> f64 {
    if tools.is_empty() {
        return 0.0;
    }
    estimate_text_tokens(&stringify(&Value::Array(tools.to_vec())))
}

/// `estimateMessageTokens`.
fn estimate_message_tokens(message: &Value) -> f64 {
    match role(message) {
        "system" => {
            estimate_text_tokens(&system_message_text(message))
                + estimate_tools_tokens(array_of(message, "toolsAdded"))
                + estimate_tools_tokens(array_of(message, "toolsRemoved"))
        }
        "user" | "toolResult" => estimate_content_tokens(&message["content"]),
        _ => {
            let chars: f64 = array_of(message, "content")
                .iter()
                .map(|b| match str_of(b, "type") {
                    "text" => js_len(str_of(b, "text")),
                    "thinking" => js_len(str_of(b, "thinking")),
                    _ => js_len(str_of(b, "name")) + js_len(&stringify(&b["arguments"])),
                })
                .sum();
            (chars / CHARS_PER_TOKEN).ceil()
        }
    }
}

/// `estimateContextTokens(messages).tokens`.
pub fn estimate_context_tokens(messages: &[Value]) -> f64 {
    let mut latest_prefix = f64::NEG_INFINITY;
    let mut usage_info: Option<(f64, usize)> = None;
    for (i, message) in messages.iter().enumerate() {
        let timestamp = message["timestamp"].as_f64().unwrap_or(f64::NAN);
        if role(message) == "assistant" {
            let stop = str_of(message, "stopReason");
            let tokens = context_tokens(&message["usage"]);
            if timestamp >= latest_prefix && stop != "aborted" && stop != "error" && tokens > 0.0 {
                usage_info = Some((tokens, i));
            }
        }
        latest_prefix = latest_prefix.max(timestamp);
    }
    match usage_info {
        Some((tokens, index)) => {
            tokens
                + messages[index + 1..]
                    .iter()
                    .map(estimate_message_tokens)
                    .sum::<f64>()
        }
        None => messages.iter().map(estimate_message_tokens).sum(),
    }
}

/// `clampMaxTokensToContext`.
pub(super) fn clamp_max_tokens_to_context(
    model: &Model,
    messages: &[Value],
    max_tokens: f64,
) -> f64 {
    if model.context_window <= 0.0 {
        return max_tokens.max(1.0);
    }
    let input = estimate_context_tokens(messages);
    let margin = 4096f64.max((input * 0.15).ceil());
    let mut room = model.context_window - input - margin;
    if room < 32768.0 {
        room = 32768f64.min(model.context_window - input - 4096.0);
    }
    max_tokens.min(room.max(1.0))
}

// ---------------------------------------------------------------------------------------------
// Models (models.ts)
// ---------------------------------------------------------------------------------------------

const THINKING_LEVELS: [&str; 7] = ["off", "minimal", "low", "medium", "high", "xhigh", "max"];

/// `getSupportedThinkingLevels`: a `null` in `thinkingLevelMap` hides a level, and `xhigh` /
/// `max` need a mapping.
pub fn supported_thinking_levels(model: &Model) -> Vec<&'static str> {
    if !model.reasoning {
        return vec!["off"];
    }
    let map = &model.raw["thinkingLevelMap"];
    THINKING_LEVELS
        .into_iter()
        .filter(|level| match map.get(*level) {
            Some(Value::Null) => false,
            mapped if matches!(*level, "xhigh" | "max") => mapped.is_some(),
            _ => true,
        })
        .collect()
}

/// `clampThinkingLevel`.
pub fn clamp_thinking_level(model: &Model, level: &str) -> String {
    let available = supported_thinking_levels(model);
    if available.contains(&level) {
        return level.into();
    }
    let first = available.first().copied().unwrap_or("off");
    let Some(requested) = THINKING_LEVELS.iter().position(|l| *l == level) else {
        return first.into();
    };
    THINKING_LEVELS[requested..]
        .iter()
        .chain(THINKING_LEVELS[..requested].iter().rev())
        .find(|l| available.contains(l))
        .copied()
        .unwrap_or(first)
        .to_string()
}

/// `parseChunkUsage` with `calculateCost`.
fn parse_chunk_usage(raw: &Value, model: &Model) -> Value {
    let n = |v: Option<&Value>| v.and_then(Value::as_f64);
    let truthy = |v: Option<f64>| v.filter(|x| *x != 0.0 && !x.is_nan());
    let prompt = truthy(n(raw.get("prompt_tokens"))).unwrap_or(0.0);
    let details = raw.get("prompt_tokens_details");
    let cache_read = n(details.and_then(|d| d.get("cached_tokens")))
        .or(n(raw.get("prompt_cache_hit_tokens")))
        .or(n(raw.get("cached_tokens")))
        .unwrap_or(0.0);
    let cache_write = truthy(n(details.and_then(|d| d.get("cache_write_tokens")))).unwrap_or(0.0);
    let input = (prompt - cache_read - cache_write).max(0.0);
    let output = truthy(n(raw.get("completion_tokens"))).unwrap_or(0.0);
    let reasoning = truthy(n(raw
        .get("completion_tokens_details")
        .and_then(|d| d.get("reasoning_tokens"))))
    .or(truthy(n(raw.get("reasoning_tokens"))))
    .unwrap_or(0.0);
    let rate = |k: &str| model.raw["cost"][k].as_f64().unwrap_or(0.0);
    let cost_input = (rate("input") / 1_000_000.0) * input;
    let cost_output = rate("output") * output / 1_000_000.0;
    let cost_cache_read = (rate("cacheRead") / 1_000_000.0) * cache_read;
    let cost_cache_write = rate("cacheWrite") * cache_write / 1_000_000.0;
    json!({
        "input": js::number(input),
        "output": js::number(output),
        "cacheRead": js::number(cache_read),
        "cacheWrite": js::number(cache_write),
        "reasoning": js::number(reasoning),
        "totalTokens": js::number(input + output + cache_read + cache_write),
        "cost": {
            "input": js::number(cost_input),
            "output": js::number(cost_output),
            "cacheRead": js::number(cost_cache_read),
            "cacheWrite": js::number(cost_cache_write),
            "total": js::number(cost_input + cost_output + cost_cache_read + cost_cache_write),
            "totalFromProvider": false,
        },
    })
}

/// `mapStopReason`: `(stopReason, errorMessage)`.
fn map_stop_reason(reason: &str) -> (&'static str, Option<String>) {
    match reason {
        "stop" | "end" => ("stop", None),
        "length" => ("length", None),
        "function_call" | "tool_calls" => ("toolUse", None),
        other => ("error", Some(format!("Provider finish_reason: {other}"))),
    }
}

// ---------------------------------------------------------------------------------------------
// Compat (detectCompat / getCompat)
// ---------------------------------------------------------------------------------------------

/// The compat settings this port reads; the rest have their detected default for every model
/// [`check_model`] accepts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Compat {
    pub supports_store: bool,
    pub supports_developer_role: bool,
    pub supports_reasoning_effort: bool,
    /// `maxTokensField === "max_tokens"`.
    pub max_tokens_field: &'static str,
}

/// The API a session talks: openai-completions or Anthropic Messages (`super::anthropic`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Provider {
    OpenAi(Compat),
    Anthropic(super::anthropic::Compat),
}

/// [`check_model`] or `anthropic::check_model`, by the model's api.
pub fn check_provider(model: &Model) -> Result<Provider, Failure> {
    if model.api == "anthropic-messages" {
        super::anthropic::check_model(model).map(Provider::Anthropic)
    } else {
        check_model(model).map(Provider::OpenAi)
    }
}

/// `getCompat` for a model without `compat`, or why the port does not take the model.
pub fn check_model(model: &Model) -> Result<Compat, Failure> {
    if model.api != "openai-completions" {
        return fail(format!("api {}", model.api));
    }
    let raw = model
        .raw
        .as_object()
        .map(|o| o.keys().cloned().collect::<Vec<_>>());
    let ported = [
        "id",
        "name",
        "api",
        "provider",
        "baseUrl",
        "reasoning",
        "input",
        "cost",
        "contextWindow",
        "maxTokens",
    ];
    if raw.is_none_or(|keys| keys.iter().any(|k| !ported.contains(&k.as_str()))) {
        return fail("model fields");
    }
    if model.raw["cost"].get("tiers").is_some() || model.raw["cost"].get("imageOutput").is_some() {
        return fail("cost tiers");
    }
    let provider = model.provider.as_str();
    let base_url = model.base_url.as_str();
    let has = |s: &str| base_url.contains(s);
    let is_zai =
        matches!(provider, "zai" | "zai-coding-cn") || has("api.z.ai") || has("open.bigmodel.cn");
    let is_together = provider == "together" || has("api.together.ai") || has("api.together.xyz");
    let is_moonshot = matches!(provider, "moonshotai" | "moonshotai-cn") || has("api.moonshot.");
    let is_openrouter = provider == "openrouter" || has("openrouter.ai");
    let is_cf_workers = provider == "cloudflare-workers-ai" || has("api.cloudflare.com");
    let is_cf_gateway = provider == "cloudflare-ai-gateway" || has("gateway.ai.cloudflare.com");
    let is_nvidia = provider == "nvidia" || has("integrate.api.nvidia.com");
    let is_ant_ling = provider == "ant-ling" || has("api.ant-ling.com");
    let is_cerebras = provider == "cerebras" || has("cerebras.ai");
    let is_deepseek = provider == "deepseek" || base_url.to_lowercase().contains("deepseek.com");
    let is_grok = provider == "xai" || has("api.x.ai");
    let is_openai = provider == "openai" || has("api.openai.com");
    // Thinking formats, cost reporting, affinity headers and prompt cache keys not ported.
    if is_zai || is_together || is_openrouter || is_deepseek || is_ant_ling || has("api.openai.com")
    {
        return fail("provider-specific compat");
    }
    let non_standard = is_nvidia
        || is_cerebras
        || is_grok
        || has("chutes.ai")
        || is_moonshot
        || provider == "opencode"
        || has("opencode.ai")
        || is_cf_workers
        || is_cf_gateway;
    let max_tokens = has("chutes.ai") || is_moonshot || is_cf_gateway || is_nvidia;
    Ok(Compat {
        supports_store: !non_standard,
        supports_developer_role: is_openai,
        supports_reasoning_effort: !is_grok && !is_moonshot && !is_cf_gateway && !is_nvidia,
        max_tokens_field: if max_tokens {
            "max_tokens"
        } else {
            "max_completion_tokens"
        },
    })
}

// ---------------------------------------------------------------------------------------------
// Failed responses (utils/retry.ts, utils/overflow.ts)
// ---------------------------------------------------------------------------------------------

// The JS patterns, case-insensitive; lookarounds (unsupported by `regex`) are spelled as
// character classes or input edges, which tests the same.
const NON_RETRYABLE: [&str; 11] = [
    r#"GoUsageLimitError"#,
    r#"FreeUsageLimitError"#,
    r#"Monthly usage limit reached"#,
    r#"available balance"#,
    r#"insufficient_quota"#,
    r#"out of budget"#,
    r#"quota exceeded"#,
    r#"billing"#,
    r#"subscription_sharing_usage_limit_exceeded"#,
    r#"subscription_sharing_workplace_individual_usage_limit_exceeded"#,
    r#""code"\s*:\s*"?1308(?:[^0-9]|$)"#,
];

const RETRYABLE: [&str; 67] = [
    r#"overloaded"#,
    r#"server_busy"#,
    r#"servers are currently busy"#,
    r#"currently experiencing high demand"#,
    r#"model is at capacity"#,
    r#"admission ceiling"#,
    r#"rate.?limit"#,
    r#"too many requests"#,
    r#"rate increased too quickly"#,
    r#"(?:^|[^a-z0-9])(?:429|500|502|503|504|520|524|525)(?:[^a-z0-9]|$)"#,
    r#"service.?(?:is.?)?(?:temporarily.?)?unavailable"#,
    r#"provider.?(?:is.?)?temporarily.?unavailable"#,
    r#"server.?error"#,
    r#"internal.?error"#,
    r#"provider.?returned.?(?:an.?)?error"#,
    r#""type"\s*:\s*"api_error""#,
    r#"exceeded request buffer limit while retrying upstream"#,
    r#"unable to forward upstream"#,
    r#"upstream.?request.?failed"#,
    r#"upstream_stream_read_error"#,
    r#"stream was interrupted"#,
    r#"http/?2 stream failed"#,
    r#"network.?error"#,
    r#"connection.?error"#,
    r#"connection.?refused"#,
    r#"connection.?lost"#,
    r#"connection.?closed"#,
    r#"other side closed"#,
    r#"fetch failed"#,
    r#"request to \S+ failed, reason:"#,
    r#"getaddrinfo"#,
    r#"(?:^|[^a-z0-9_])(?:ECONNRESET|ECONNABORTED|ECONNREFUSED|ETIMEDOUT|EPIPE)(?:[^a-z0-9_]|$)"#,
    r#"connection reset by peer"#,
    r#"ENOTFOUND"#,
    r#"EAI_AGAIN"#,
    r#"upstream.?connect"#,
    r#"reset before headers"#,
    r#"socket hang up"#,
    r#"socket connection was closed"#,
    r#"timed? out"#,
    r#"timeout"#,
    r#"terminated"#,
    r#"websocket.?closed"#,
    r#"websocket.?error"#,
    r#"websocket.?connection.?limit.?reached"#,
    r#"ended without"#,
    r#"stream ended before message_stop"#,
    r#"stream ended before a terminal response event"#,
    r#"http2 request did not get a response"#,
    r#"provider finish_reason: error"#,
    r#"provider stopped with: error"#,
    r#"returned an empty response"#,
    r#"stopped before completing the response"#,
    r#"stream disconnected before completion"#,
    r#"cut short after the reply had begun"#,
    r#"ended the response before it was complete"#,
    r#"connection to the provider was reset"#,
    r#"reported a failure while generating the response"#,
    r#"pending stream has been canceled"#,
    r#"retry delay"#,
    r#"you can retry your request"#,
    r#"try your request again"#,
    r#"please retry your request"#,
    r#"repeat the request later"#,
    r#"ResourceExhausted"#,
    r#"subscription_sharing_usage_unavailable"#,
    r#"subscription_sharing_user_unavailable"#,
];

const OVERFLOW: [&str; 29] = [
    r#"prompt (?:is )?too long"#,
    r#"prompt exceeds max length"#,
    r#"(?:^|[^a-z0-9_])request_too_large(?:[^a-z0-9_]|$)"#,
    r#"input is too long for requested model"#,
    r#"exceeds the context window"#,
    r#"exceeds (?:the )?(?:model'?s )?maximum context length(?: of [\d,]+ tokens?|\s*\([\d,]+\))"#,
    r#"context window exceeded"#,
    r#"input token count.*exceeds the maximum"#,
    r#"maximum prompt length is \d+"#,
    r#"reduce the length of the messages"#,
    r#"maximum context length is \d+ tokens"#,
    r#"exceeds (?:the )?maximum allowed input length of [\d,]+ tokens?"#,
    r#"input \(\d+ tokens\) is longer than the model'?s context length \(\d+ tokens\)"#,
    r#"exceeds the limit of \d+"#,
    r#"exceeds the available context size"#,
    r#"greater than the context length"#,
    r#"context window exceeds limit"#,
    r#"exceeded model token limit"#,
    r#"too large for model with \d+ maximum context length"#,
    r#"prompt has [\d,]+ tokens?, but the configured context size is [\d,]+ tokens?"#,
    r#"model_context_window_exceeded"#,
    r#"prompt too long; exceeded (?:max )?context length"#,
    r#"range of input length should be"#,
    r#"context[_ ]length[_ ]exceeded"#,
    r#"too many tokens"#,
    r#"token limit exceeded"#,
    r#"^(?:[\w -]+ API error \(413\):|413(?:\s|:|$))"#,
    // Not overflows, checked first.
    r#"^(Throttling error|Service unavailable):|rate limit|too many requests"#,
    // Cerebras' bodyless overflow.
    r#"^4(?:00|13)\s*(?:status code)?\s*\(no body\)"#,
];

fn any_of(patterns: &[&str]) -> regex::Regex {
    regex::Regex::new(&format!("(?i){}", patterns.join("|"))).expect("valid pattern")
}

/// `isRetryableAssistantError`.
pub fn is_retryable_error(message: &Value) -> bool {
    static NON: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| any_of(&NON_RETRYABLE));
    static YES: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| any_of(&RETRYABLE));
    let error = str_of(message, "errorMessage");
    str_of(message, "stopReason") == "error"
        && !error.is_empty()
        && !NON.is_match(error)
        && YES.is_match(error)
}

/// `isContextOverflow(message, contextWindow)`.
pub fn is_context_overflow(message: &Value, context_window: f64) -> bool {
    static PATTERNS: std::sync::LazyLock<[regex::Regex; 3]> = std::sync::LazyLock::new(|| {
        [
            any_of(&OVERFLOW[..27]),
            any_of(&OVERFLOW[27..28]),
            any_of(&OVERFLOW[28..]),
        ]
    });
    let [overflow, not_overflow, cerebras] = &*PATTERNS;
    let stop = str_of(message, "stopReason");
    let error = str_of(message, "errorMessage");
    if stop == "error"
        && !error.is_empty()
        && !not_overflow.is_match(error)
        && (overflow.is_match(error)
            || (str_of(message, "provider") == "cerebras" && cerebras.is_match(error)))
    {
        return true;
    }
    let usage = &message["usage"];
    let number = |k: &str| usage[k].as_f64().unwrap_or(0.0);
    let input = number("input") + number("cacheRead");
    context_window > 0.0
        && ((stop == "stop" && input > context_window)
            || (stop == "length" && number("output") == 0.0 && input >= context_window * 0.99))
}

// ---------------------------------------------------------------------------------------------
// Request (streamSimple, buildParams, convertMessages, convertTools)
// ---------------------------------------------------------------------------------------------

/// `transformMessages` for a transcript whose assistant messages all come from `model` (the slice
/// runs one model per session): failed responses dropped, unanswered tool calls answered with
/// "No result provided", images replaced for models without image input.
pub(super) fn transform_messages(messages: &[Value], model: &Model) -> Result<Vec<Value>, Failure> {
    let images = model.input.iter().any(|i| i == "image");
    let mut out: Vec<Value> = Vec::new();
    let mut pending: Vec<Value> = Vec::new();
    let mut answered: Vec<Value> = Vec::new();
    let mut held: Vec<Value> = Vec::new();
    let close = |out: &mut Vec<Value>,
                 pending: &mut Vec<Value>,
                 answered: &mut Vec<Value>,
                 held: &mut Vec<Value>| {
        for call in pending.drain(..) {
            if !answered.contains(&call["id"]) {
                let now = now_ms();
                out.push(json!({
                    "role": "toolResult",
                    "toolCallId": call["id"],
                    "toolName": call["name"],
                    "content": [{"type": "text", "text": "No result provided"}],
                    "isError": true,
                    "timestamp": now,
                }));
            }
        }
        answered.clear();
        out.append(held);
    };
    for message in messages {
        let has_image = array_of(message, "content")
            .iter()
            .any(|b| str_of(b, "type") == "image");
        if has_image && !images {
            return fail("image placeholders");
        }
        match role(message) {
            "assistant" => {
                close(&mut out, &mut pending, &mut answered, &mut held);
                let same = str_of(message, "provider") == model.provider
                    && str_of(message, "api") == model.api
                    && str_of(message, "model") == model.id;
                if !same {
                    return fail("assistant message of another model");
                }
                let stop = str_of(message, "stopReason");
                if stop == "error" || stop == "aborted" {
                    continue;
                }
                let mut message = message.clone();
                // Thinking blocks without text or a signature are dropped.
                if let Some(content) = message.get_mut("content").and_then(Value::as_array_mut) {
                    content.retain(|b| {
                        str_of(b, "type") != "thinking"
                            || b.get("redacted").is_some_and(is_truthy)
                            || !str_of(b, "thinkingSignature").is_empty()
                            || !js_json::js_trim(str_of(b, "thinking")).is_empty()
                    });
                }
                pending = array_of(&message, "content")
                    .iter()
                    .filter(|b| str_of(b, "type") == "toolCall")
                    .cloned()
                    .collect();
                out.push(message);
            }
            "toolResult" => {
                answered.push(message["toolCallId"].clone());
                out.push(message.clone());
            }
            "system" if !pending.is_empty() => held.push(message.clone()),
            "user" => {
                close(&mut out, &mut pending, &mut answered, &mut held);
                out.push(message.clone());
            }
            _ => out.push(message.clone()),
        }
    }
    close(&mut out, &mut pending, &mut answered, &mut held);
    Ok(out)
}

fn text_part(text: &str) -> Value {
    json!({"type": "text", "text": text})
}

fn image_part(block: &Value) -> Value {
    json!({"type": "image_url", "image_url": {"url": format!("data:{};base64,{}", str_of(block, "mimeType"), str_of(block, "data"))}})
}

/// `convertMessages` (system messages already collapsed into the head).
fn convert_messages(
    model: &Model,
    compat: &Compat,
    messages: &[Value],
) -> Result<Vec<Value>, Failure> {
    let transformed = transform_messages(messages, model)?;
    let instruction_role = if model.reasoning && compat.supports_developer_role {
        "developer"
    } else {
        "system"
    };
    let mut params: Vec<Value> = Vec::new();
    let mut i = 0;
    while i < transformed.len() {
        let msg = &transformed[i];
        match role(msg) {
            "system" => {
                let text = system_message_text(msg);
                if !text.is_empty() {
                    params.push(json!({"role": instruction_role, "content": text}));
                }
            }
            "user" => match &msg["content"] {
                Value::String(s) => params.push(json!({"role": "user", "content": s})),
                content => {
                    let parts: Vec<Value> = content
                        .as_array()
                        .map_or(&[][..], Vec::as_slice)
                        .iter()
                        .filter(|b| str_of(b, "type") != "text" || !str_of(b, "text").is_empty())
                        .map(|b| match str_of(b, "type") {
                            "text" => text_part(str_of(b, "text")),
                            _ => image_part(b),
                        })
                        .collect();
                    if !parts.is_empty() {
                        params.push(json!({"role": "user", "content": parts}));
                    }
                }
            },
            "assistant" => {
                let content = array_of(msg, "content");
                let text: String = content
                    .iter()
                    .filter(|b| str_of(b, "type") == "text")
                    .map(|b| str_of(b, "text"))
                    .filter(|t| !js_json::js_trim(t).is_empty())
                    .collect();
                let mut out = Map::new();
                out.insert("role".into(), json!("assistant"));
                out.insert("content".into(), Value::Null);
                if !text.is_empty() {
                    out.insert("content".into(), json!(text));
                }
                let thinking: Vec<&Value> = content
                    .iter()
                    .filter(|b| str_of(b, "type") == "thinking")
                    .collect();
                let with_text: Vec<&&Value> = thinking
                    .iter()
                    .filter(|b| !js_json::js_trim(str_of(b, "thinking")).is_empty())
                    .collect();
                if let Some(first) = with_text.first() {
                    // `resolveReasoningReplay`: the reasoning field of the first thinking block with text.
                    let field = str_of(first, "thinkingSignature");
                    if !matches!(field, "reasoning_content" | "reasoning" | "reasoning_text") {
                        return fail("thinking replay data");
                    }
                    let joined: Vec<&str> =
                        with_text.iter().map(|b| str_of(b, "thinking")).collect();
                    out.insert(field.into(), json!(joined.join("\n")));
                }
                let calls: Vec<Value> = content
                    .iter()
                    .filter(|b| str_of(b, "type") == "toolCall")
                    .map(|tc| {
                        json!({
                            "id": tc["id"],
                            "type": "function",
                            "function": {"name": tc["name"], "arguments": stringify(&tc["arguments"])},
                        })
                    })
                    .collect();
                let has_calls = !calls.is_empty();
                if has_calls {
                    out.insert("tool_calls".into(), Value::Array(calls));
                }
                if out["content"].as_str().is_some_and(|c| !c.is_empty()) || has_calls {
                    params.push(Value::Object(out));
                }
            }
            "toolResult" => {
                let mut images: Vec<Value> = Vec::new();
                while i < transformed.len() && role(&transformed[i]) == "toolResult" {
                    let tool = &transformed[i];
                    let blocks = array_of(tool, "content");
                    let text = blocks
                        .iter()
                        .filter(|b| str_of(b, "type") == "text")
                        .map(|b| str_of(b, "text"))
                        .collect::<Vec<_>>()
                        .join("\n");
                    let has_images = blocks.iter().any(|b| str_of(b, "type") == "image");
                    let text = if !js_json::js_trim(&text).is_empty() {
                        text
                    } else if has_images {
                        "(see attached image)".into()
                    } else {
                        "(no tool output)".into()
                    };
                    params.push(json!({"role": "tool", "content": text, "tool_call_id": tool["toolCallId"]}));
                    if has_images && model.input.iter().any(|m| m == "image") {
                        images.extend(
                            blocks
                                .iter()
                                .filter(|b| str_of(b, "type") == "image")
                                .map(image_part),
                        );
                    }
                    i += 1;
                }
                if !images.is_empty() {
                    let mut content = vec![text_part("Attached image(s) from tool result:")];
                    content.extend(images);
                    params.push(json!({"role": "user", "content": content}));
                }
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    Ok(params)
}

/// `convertTools` without strict mode or grammar tools (`supportsStrictMode` is false).
fn convert_tools(tools: &[Value]) -> Result<Vec<Value>, Failure> {
    tools
        .iter()
        .map(|tool| {
            if tool
                .get("constrainedSampling")
                .is_some_and(|c| str_of(c, "type") != "json_schema" || str_of(c, "strict") == "require")
            {
                return fail("grammar tool");
            }
            Ok(json!({
                "type": "function",
                "function": {"name": tool["name"], "description": tool["description"], "parameters": tool["parameters"]},
            }))
        })
        .collect()
}

/// `streamSimple` up to the request body: `transcript` is the agent's messages after
/// `convertToLlm`; `thinking_level` is the agent's level (`"off"` sends no reasoning effort).
pub fn build_request(
    model: &Model,
    compat: &Compat,
    transcript: &[Value],
    thinking_level: &str,
) -> Result<Value, Failure> {
    let reasoning = (thinking_level != "off").then(|| clamp_thinking_level(model, thinking_level));
    let reasoning_effort = reasoning.filter(|r| r != "off");
    let max_tokens = clamp_max_tokens_to_context(model, transcript, model.max_tokens);
    let collapsed = collapse_system_messages(transcript);
    let tools = current_tools(&collapsed);
    let mut params = Map::new();
    params.insert("model".into(), json!(model.id));
    params.insert(
        "messages".into(),
        Value::Array(convert_messages(model, compat, &collapsed)?),
    );
    params.insert("stream".into(), json!(true));
    params.insert("stream_options".into(), json!({"include_usage": true}));
    if compat.supports_store {
        params.insert("store".into(), json!(false));
    }
    if max_tokens != 0.0 {
        params.insert(compat.max_tokens_field.into(), js::number(max_tokens));
    }
    if !tools.is_empty() {
        params.insert("tools".into(), Value::Array(convert_tools(&tools)?));
    }
    if let (Some(effort), true, true) = (
        reasoning_effort,
        model.reasoning,
        compat.supports_reasoning_effort,
    ) {
        params.insert("reasoning_effort".into(), json!(effort));
    }
    Ok(Value::Object(params))
}

// ---------------------------------------------------------------------------------------------
// Response (stream)
// ---------------------------------------------------------------------------------------------

/// `Date.now()`.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// One model response.
#[derive(Debug, Clone, PartialEq)]
pub struct Response {
    /// The final message, `durationMs` included (`thinkingLevel` is the agent's to add).
    pub message: Value,
    /// Whether the response started (a `start` event, so a [`Progress::start`] was given).
    pub started: bool,
    /// A connection failure the port cannot word as the original does: nothing was sent.
    pub unsent: Option<String>,
}

/// What [`stream`] tells its caller as it goes.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    /// The connection is open and the request goes out next.
    Sending,
    /// What one network read added.
    Read(Progress),
}

/// The events of one network read as json mode prints them then: the original's consumer
/// serializes each event after the read that produced it was processed, so the shared
/// snapshots show the state at the end of the read.
#[derive(Debug, Clone, PartialEq)]
pub struct Progress {
    /// `{...partial}` at the `start` event, on the first read only: usage and stop reason as
    /// they were then, the content as it is now (the copy shares the content array).
    pub start: Option<Value>,
    /// The assistant message events (`toJsonEvent`, without `partial`; `toolcall_start` with
    /// the id and name its block has now).
    pub events: Vec<Value>,
    /// The usage now (`message_update`'s `usage`).
    pub usage: Value,
    /// The partial message now (`message_update`'s `message`, which json mode leaves out).
    pub partial: Box<Value>,
}

/// The tool call being streamed: its content index, stream index and argument text.
struct ToolCallState {
    content_index: usize,
    stream_index: Option<i64>,
    id: String,
    text: String,
}

/// The chunk loop of `stream()`: content blocks, usage, stop reason and events.
pub struct StreamState<'a> {
    model: &'a Model,
    message: Map<String, Value>,
    events: Vec<Value>,
    text_block: Option<usize>,
    thinking_block: Option<usize>,
    tool_calls: Vec<ToolCallState>,
    has_finish_reason: bool,
    /// The message at `start`, until [`StreamState::progress`] reports it.
    at_start: Option<Value>,
    started: bool,
}

impl<'a> StreamState<'a> {
    /// The `output` message at `start`.
    pub fn new(model: &'a Model, timestamp: u64) -> Self {
        let message = json!({
            "role": "assistant",
            "content": [],
            "api": model.api,
            "provider": model.provider,
            "model": model.id,
            "usage": {
                "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "totalTokens": 0,
                "cost": {"input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "total": 0},
            },
            "stopReason": "pending",
            "timestamp": timestamp,
        });
        StreamState {
            model,
            message: message.as_object().cloned().unwrap_or_default(),
            events: Vec::new(),
            text_block: None,
            thinking_block: None,
            tool_calls: Vec::new(),
            has_finish_reason: false,
            at_start: None,
            started: false,
        }
    }

    /// The `start` event: the response headers arrived.
    pub fn start(&mut self) {
        self.at_start = Some(Value::Object(self.message.clone()));
        self.started = true;
    }

    /// The events since the last call, with the snapshots they show now.
    pub fn progress(&mut self) -> Progress {
        let content = self.message["content"].clone();
        let mut events = std::mem::take(&mut self.events);
        for event in &mut events {
            if event["type"] == "toolcall_start" {
                let block = &content[event["contentIndex"].as_u64().unwrap_or(0) as usize];
                event["id"] = block["id"].clone();
                event["toolName"] = block["name"].clone();
            }
        }
        Progress {
            start: self.at_start.take().map(|mut start| {
                start["content"] = content;
                start
            }),
            events,
            usage: self.message["usage"].clone(),
            partial: Box::new(Value::Object(self.message.clone())),
        }
    }

    fn blocks(&mut self) -> &mut Vec<Value> {
        self.message
            .get_mut("content")
            .and_then(Value::as_array_mut)
            .expect("content is an array")
    }

    fn push_block(&mut self, block: Value) -> usize {
        let blocks = self.blocks();
        blocks.push(block);
        blocks.len() - 1
    }

    fn event(&mut self, event: Value) {
        self.events.push(event);
    }

    /// One parsed chunk of the SSE stream.
    pub fn chunk(&mut self, chunk: &Value) -> Result<(), Failure> {
        if !chunk.is_object() {
            return Ok(());
        }
        let id_set = self
            .message
            .get("responseId")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty());
        if !id_set && chunk.get("id").is_some() {
            self.message
                .insert("responseId".into(), chunk["id"].clone());
        }
        if let Some(m) = chunk.get("model").and_then(Value::as_str)
            && !m.is_empty()
            && m != self.model.id
            && self
                .message
                .get("responseModel")
                .and_then(Value::as_str)
                .is_none_or(str::is_empty)
        {
            self.message.insert("responseModel".into(), json!(m));
        }
        let usage = chunk.get("usage").filter(|u| is_truthy(u));
        if let Some(usage) = usage {
            self.message
                .insert("usage".into(), parse_chunk_usage(usage, self.model));
        }
        let Some(choice) = chunk
            .get("choices")
            .and_then(Value::as_array)
            .and_then(|c| c.first())
        else {
            return Ok(());
        };
        if usage.is_none()
            && let Some(u) = choice.get("usage").filter(|u| is_truthy(u))
        {
            self.message
                .insert("usage".into(), parse_chunk_usage(u, self.model));
        }
        if let Some(reason) = choice
            .get("finish_reason")
            .and_then(Value::as_str)
            .filter(|r| !r.is_empty())
        {
            self.message.insert("rawStopReason".into(), json!(reason));
            let (stop, error) = map_stop_reason(reason);
            self.message.insert("stopReason".into(), json!(stop));
            if let Some(error) = error {
                self.message.insert("errorMessage".into(), json!(error));
            }
            self.has_finish_reason = true;
        }
        let Some(delta) = choice.get("delta").filter(|d| is_truthy(d)) else {
            return Ok(());
        };
        if delta
            .get("reasoning_opaque")
            .is_some_and(|v| v.as_str().is_some_and(|s| !s.is_empty()))
            || delta
                .get("reasoning_details")
                .and_then(Value::as_array)
                .is_some_and(|d| !d.is_empty())
        {
            return fail("reasoning replay data");
        }
        let reasoning = ["reasoning_content", "reasoning", "reasoning_text"]
            .into_iter()
            .find_map(|f| {
                delta
                    .get(f)
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(|s| (f, s))
            });
        if let Some((field, text)) = reasoning {
            let index = match self.thinking_block {
                Some(i) => i,
                None => {
                    let i = self.push_block(
                        json!({"type": "thinking", "thinking": "", "thinkingSignature": field}),
                    );
                    self.thinking_block = Some(i);
                    self.event(json!({"type": "thinking_start", "contentIndex": i}));
                    i
                }
            };
            append_str(&mut self.blocks()[index], "thinking", text);
            self.event(json!({"type": "thinking_delta", "contentIndex": index, "delta": text}));
        }
        if let Some(text) = delta
            .get("content")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            let index = match self.text_block {
                Some(i) => i,
                None => {
                    let i = self.push_block(json!({"type": "text", "text": ""}));
                    self.text_block = Some(i);
                    self.event(json!({"type": "text_start", "contentIndex": i}));
                    i
                }
            };
            append_str(&mut self.blocks()[index], "text", text);
            self.event(json!({"type": "text_delta", "contentIndex": index, "delta": text}));
        }
        if let Some(calls) = delta.get("tool_calls").and_then(Value::as_array) {
            for call in calls {
                self.tool_call_delta(call)?;
            }
        }
        Ok(())
    }

    /// `ensureToolCallBlock` and the argument append of one `tool_calls` delta.
    fn tool_call_delta(&mut self, call: &Value) -> Result<(), Failure> {
        if call.get("custom").is_some() {
            return fail("grammar tool call");
        }
        let stream_index = call.get("index").and_then(Value::as_i64);
        let id = call
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty());
        let name = call
            .get("function")
            .and_then(|f| f.get("name"))
            .and_then(Value::as_str);
        let found = stream_index
            .and_then(|si| {
                self.tool_calls
                    .iter()
                    .position(|t| t.stream_index == Some(si))
            })
            .or_else(|| id.and_then(|id| self.tool_calls.iter().position(|t| t.id == id)));
        let state = match found {
            Some(s) => s,
            None => {
                let index = self.push_block(json!({
                    "type": "toolCall",
                    "id": id.unwrap_or(""),
                    "name": name.unwrap_or(""),
                    "arguments": {},
                }));
                self.tool_calls.push(ToolCallState {
                    content_index: index,
                    stream_index,
                    id: id.unwrap_or("").into(),
                    text: String::new(),
                });
                self.event(json!({"type": "toolcall_start", "contentIndex": index}));
                self.tool_calls.len() - 1
            }
        };
        let t = &mut self.tool_calls[state];
        if t.stream_index.is_none() {
            t.stream_index = stream_index;
        }
        let index = t.content_index;
        let arguments = call
            .get("function")
            .and_then(|f| f.get("arguments"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty());
        if let Some(text) = arguments {
            t.text.push_str(text);
        }
        let block = &mut self.blocks()[index];
        if str_of(block, "id").is_empty()
            && let Some(id) = id
        {
            block["id"] = json!(id);
            self.tool_calls[state].id = id.into();
        }
        let block = &mut self.blocks()[index];
        if str_of(block, "name").is_empty()
            && let Some(name) = name.filter(|n| !n.is_empty())
        {
            block["name"] = json!(name);
        }
        self.event(json!({"type": "toolcall_delta", "contentIndex": index, "delta": arguments.unwrap_or("")}));
        Ok(())
    }

    /// The end of the stream: `finishBlock` for every block and the stop reason checks; returns
    /// the final message.
    pub fn finish(&mut self, duration_ms: u64) -> Value {
        let count = self.blocks().len();
        for index in 0..count {
            let block = self.blocks()[index].clone();
            match str_of(&block, "type") {
                "text" => self.event(json!({"type": "text_end", "contentIndex": index, "content": block["text"]})),
                "thinking" => {
                    self.event(json!({"type": "thinking_end", "contentIndex": index, "content": block["thinking"]}))
                }
                _ => {
                    let state = self.tool_calls.iter().find(|t| t.content_index == index);
                    let parsed = match parse_tool_call_arguments(state.map_or("", |t| t.text.as_str())) {
                        Ok(parsed) => parsed,
                        Err(Failure(why)) => {
                            return self.failed(duration_ms, unported(&why));
                        }
                    };
                    let target = self.blocks()[index].as_object_mut().expect("tool call block");
                    for (k, v) in parsed {
                        target.insert(k, v);
                    }
                    let call = self.blocks()[index].clone();
                    self.event(json!({"type": "toolcall_end", "contentIndex": index, "toolCall": call}));
                }
            }
        }
        let stop = str_of(&Value::Object(self.message.clone()), "stopReason").to_string();
        let error = match stop.as_str() {
            "aborted" => Some("Request was aborted".to_string()),
            "error" => Some(
                self.message
                    .get("errorMessage")
                    .and_then(Value::as_str)
                    .filter(|m| !m.is_empty())
                    .unwrap_or("Provider returned an error stop reason")
                    .to_string(),
            ),
            _ if !self.has_finish_reason || stop == "pending" => {
                Some("Stream ended without finish_reason".to_string())
            }
            _ => None,
        };
        if let Some(error) = error {
            return self.failed(duration_ms, error);
        }
        self.done(duration_ms)
    }

    /// The `catch` of `stream()`: `stopReason: "error"` with the original's `errorMessage`, the
    /// content as far as it was streamed; returns the final message.
    pub fn failed(&mut self, duration_ms: u64, error: String) -> Value {
        self.message.insert("stopReason".into(), json!("error"));
        self.message.insert("errorMessage".into(), json!(error));
        self.done(duration_ms)
    }

    fn done(&mut self, duration_ms: u64) -> Value {
        self.message.insert("durationMs".into(), json!(duration_ms));
        Value::Object(self.message.clone())
    }
}

fn append_str(block: &mut Value, key: &str, text: &str) {
    let mut s = str_of(block, key).to_string();
    s.push_str(text);
    block[key] = json!(s);
}

/// JS truthiness of a parsed JSON value.
pub(super) fn is_truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

/// `repairJson`: raw control characters in strings escaped, invalid escapes doubled.
pub(super) fn repair_json(json: &str) -> String {
    let chars: Vec<char> = json.chars().collect();
    let mut out = String::with_capacity(json.len());
    let mut in_string = false;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if !in_string {
            out.push(c);
            in_string = c == '"';
        } else if c == '"' {
            out.push(c);
            in_string = false;
        } else if c == '\\' {
            match chars.get(i + 1) {
                None => out.push_str("\\\\"),
                Some('u')
                    if chars.len() >= i + 6
                        && chars[i + 2..i + 6].iter().all(char::is_ascii_hexdigit) =>
                {
                    out.extend(&chars[i..i + 6]);
                    i += 5;
                }
                Some(&n) if "\"\\/bfnrt".contains(n) => {
                    out.push('\\');
                    out.push(n);
                    i += 1;
                }
                Some(_) => out.push_str("\\\\"),
            }
        } else if (c as u32) < 0x20 {
            match c {
                '\u{8}' => out.push_str("\\b"),
                '\u{c}' => out.push_str("\\f"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                _ => out.push_str(&format!("\\u{:04x}", c as u32)),
            }
        } else {
            out.push(c);
        }
        i += 1;
    }
    out
}

/// `parseToolCallArguments`: `{arguments}` or `{arguments: {}, argumentsError}` in key order.
pub fn parse_tool_call_arguments(text: &str) -> Result<Map<String, Value>, Failure> {
    let mut out = Map::new();
    if js_json::js_trim(text).is_empty() {
        out.insert("arguments".into(), json!({}));
        return Ok(out);
    }
    let parsed = match js_json::parse(text) {
        Err(first) => {
            let repaired = repair_json(text);
            if repaired == text {
                Err(first)
            } else {
                js_json::parse(&repaired)
            }
        }
        ok => ok,
    };
    let error = match parsed {
        Ok(Value::Object(o)) => {
            // JSON.parse puts array-index keys first; not reproduced.
            if o.keys().any(|k| js_json::is_array_index(k)) {
                return fail("array-index argument keys");
            }
            out.insert("arguments".into(), Value::Object(o));
            return Ok(out);
        }
        Ok(_) => "Tool arguments must be a JSON object".to_string(),
        Err(js_json::ParseError::Message(m)) => m,
        Err(js_json::ParseError::Unsupported) => return fail("tool arguments parse error"),
    };
    out.insert("arguments".into(), json!({}));
    out.insert(
        "argumentsError".into(),
        json!(format!("{error}\n\nReceived arguments:\n{text}")),
    );
    Ok(out)
}

/// Server-sent events as the `openai` SDK reads them: `(event, data)` per blank-line-terminated
/// block, comments skipped, `data` lines joined with `\n`.
#[derive(Default)]
pub struct SseDecoder {
    event: Option<String>,
    data: Vec<String>,
}

impl SseDecoder {
    /// One line without its terminator; returns a finished event.
    pub fn line(&mut self, line: &str) -> Option<(Option<String>, String)> {
        if line.is_empty() {
            if self.event.is_none() && self.data.is_empty() {
                return None;
            }
            let event = (self.event.take(), self.data.join("\n"));
            self.data.clear();
            return Some(event);
        }
        if line.starts_with(':') {
            return None;
        }
        let (field, value) = match line.split_once(':') {
            Some((f, v)) => (f, v.strip_prefix(' ').unwrap_or(v)),
            None => (line, ""),
        };
        match field {
            "event" => self.event = Some(value.into()),
            "data" => self.data.push(value.into()),
            _ => {}
        }
        None
    }
}

/// How [`stream`] reaches the model; the caller checks this before the first request, so a
/// declined run never reaches the provider.
pub fn check_transport(
    model: &Model,
    env: &dyn Fn(&str) -> Option<String>,
) -> Result<http::Route, Failure> {
    http::route(&model.base_url, env).map_err(Failure)
}

/// `formatUserAgent()` in its default "detailed" mode, `pi/<version> (<platform>; <runtime>; <arch>)`,
/// with Node's platform and arch names and this binary as the runtime (ADR-011).
pub(super) fn user_agent() -> String {
    // PI_AI_VERSION, compiled in as the TS compiles it in.
    const VERSION_TS: &str = include_str!("../../../../../packages/ai/src/utils/version.ts");
    user_agent_for(VERSION_TS.split('"').nth(1).unwrap_or_default())
}

/// [`user_agent`] for another version (`getPiUserAgent(VERSION)`).
pub(super) fn user_agent_for(version: &str) -> String {
    format!(
        "pi/{version} ({}; {}; {})",
        node_platform(),
        runtime(),
        node_arch()
    )
}

/// The runtime slot: this binary, not a Node version (ADR-011).
pub(super) fn runtime() -> String {
    format!("rust/{}", env!("CARGO_PKG_VERSION"))
}

/// `process.platform`.
pub(super) fn node_platform() -> &'static str {
    match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "win32",
        os => os,
    }
}

/// `process.arch`.
pub(super) fn node_arch() -> &'static str {
    match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        "x86" => "ia32",
        arch => arch,
    }
}

/// `APIError.makeMessage(status, error, message)` of the `openai` SDK.
pub(super) fn make_message(
    status: Option<u16>,
    error: Option<&Value>,
    message: Option<&str>,
) -> String {
    let msg = match error {
        Some(e) if e.get("message").is_some_and(is_truthy) => match &e["message"] {
            Value::String(m) => Some(m.clone()),
            m => Some(stringify(m)),
        },
        Some(e) if is_truthy(e) => Some(stringify(e)),
        _ => message.map(String::from),
    };
    match (status, msg.filter(|m| !m.is_empty())) {
        (Some(s), Some(m)) => format!("{s} {m}"),
        (Some(s), None) => format!("{s} status code (no body)"),
        (None, Some(m)) => m,
        (None, None) => "(no status code or body)".into(),
    }
}

/// `formatProviderError(normalizeProviderError(apiError))` for an `APIError(status, error)`:
/// the SDK message, or `<status>: <body>` when the message does not carry the body.
fn api_error_message(status: Option<u16>, error: Option<&Value>, message: Option<&str>) -> String {
    let text = make_message(status, error, message);
    let body = error
        .filter(|e| e.as_object().is_some_and(|o| !o.is_empty()))
        .map(|e| truncate_error_text(js_json::js_trim(&stringify(e)), 4000))
        .filter(|b| !b.is_empty());
    match (status, body) {
        (Some(status), Some(body)) if !text.contains(&body) => format!("{status}: {body}"),
        _ => text,
    }
}

/// `truncateErrorText`, lengths in UTF-16 units.
fn truncate_error_text(text: &str, max: usize) -> String {
    let len = text.encode_utf16().count();
    if len <= max {
        return text.to_string();
    }
    let mut units = 0;
    let head: String = text
        .chars()
        .take_while(|c| {
            units += c.len_utf16();
            units <= max
        })
        .collect();
    format!("{head}... [truncated {} chars]", len - max)
}

/// The error of a non-2xx response: `makeStatusError` of the `openai` SDK over the body text.
pub fn status_error_message(status: u16, text: &str) -> String {
    let json: Option<Value> = serde_json::from_str(text).ok().filter(is_truthy);
    let message = json.is_none().then_some(text);
    let normalized = match json {
        Some(v) if (v.is_object() || v.is_array()) && v.get("error").is_none_or(Value::is_null) => {
            Some(json!({ "error": v }))
        }
        other => other,
    };
    let error = normalized.as_ref().and_then(|n| n.get("error"));
    api_error_message(Some(status), error, message)
}

/// The error of a failed connection: the SDK's `Connection error.` with the deepest cause.
pub(super) fn connection_error_message(error: &http::Error) -> String {
    match error {
        http::Error::Cause(cause) => format!("Connection error.: {cause}"),
        // shortcut: unworded causes get the SDK's bare message; map more as they show up.
        http::Error::Unworded(_) => "Connection error.".into(),
    }
}

/// Connects, posts `body` to `<baseUrl>/chat/completions` and reads the response stream into
/// the assistant message (see the module docs for `on_step`). Every failure becomes the
/// message the original builds in its `catch`: `stopReason: "error"` with its `errorMessage`.
pub async fn stream(
    model: &Model,
    api_key: &str,
    body: &Value,
    route: &http::Route,
    on_step: &mut dyn FnMut(Step),
) -> Response {
    let started = std::time::Instant::now();
    let elapsed = || started.elapsed().as_millis() as u64;
    let mut state = StreamState::new(model, now_ms());
    let mut unsent = None;
    let message = match route.connect().await {
        Err(error) => {
            if let http::Error::Unworded(why) = &error {
                unsent = Some(format!("connecting ({why})"));
            }
            state.failed(elapsed(), connection_error_message(&error))
        }
        Ok(conn) => {
            on_step(Step::Sending);
            let user_agent = user_agent();
            let authorization = format!("Bearer {api_key}");
            let headers = [
                ("authorization", authorization.as_str()),
                ("content-type", "application/json"),
                ("accept", "application/json"),
                ("user-agent", user_agent.as_str()),
            ];
            match conn
                .post("/chat/completions", &headers, stringify(body))
                .await
            {
                Err(_) => state.failed(elapsed(), "Connection error.".into()),
                Ok(response) => read_stream(&mut state, response, on_step, &elapsed).await,
            }
        }
    };
    on_step(Step::Read(state.progress()));
    Response {
        message,
        started: state.started,
        unsent,
    }
}

/// The response of `stream()` once its head arrived: a status error, or the SSE loop.
async fn read_stream(
    state: &mut StreamState<'_>,
    mut response: http::Response,
    on_step: &mut dyn FnMut(Step),
    elapsed: &dyn Fn() -> u64,
) -> Value {
    if !(200..300).contains(&response.status) {
        let text = response.text().await.unwrap_or_default();
        return state.failed(elapsed(), status_error_message(response.status, &text));
    }
    state.start();
    let mut decoder = SseDecoder::default();
    // The read that carried the head may carry body bytes too: they come before `start` shows.
    let mut wait = false;
    loop {
        let Ok(read) = response.lines(wait).await else {
            return state.failed(elapsed(), "terminated: other side closed".into());
        };
        for line in &read.lines {
            match sse_line(state, &mut decoder, line) {
                Ok(false) => {}
                Ok(true) => return state.finish(elapsed()),
                Err(message) => return state.failed(elapsed(), message),
            }
        }
        if read.ended {
            return state.finish(elapsed());
        }
        on_step(Step::Read(state.progress()));
        wait = true;
    }
}

/// One line of the SSE stream: `Ok(true)` at `[DONE]`, `Err` the message that ends the response.
fn sse_line(state: &mut StreamState, decoder: &mut SseDecoder, line: &str) -> Result<bool, String> {
    let Some((event, data)) = decoder.line(line) else {
        return Ok(false);
    };
    if data.starts_with("[DONE]") {
        return Ok(true);
    }
    let Ok(data) = serde_json::from_str::<Value>(&data) else {
        return Err("Error reading response: malformed server-sent event JSON.".into());
    };
    // Named `thread.*` events are yielded as `{event, data}`, which carry no choices.
    if event.as_deref().is_some_and(|e| e.starts_with("thread.")) {
        return Ok(false);
    }
    let error = if event.as_deref() == Some("error") {
        Some(data.get("error").filter(|e| !e.is_null()).unwrap_or(&data))
    } else {
        data.get("error").filter(|e| is_truthy(e))
    };
    if let Some(error) = error {
        return Err(api_error_message(None, Some(error), None));
    }
    state.chunk(&data).map_err(|Failure(why)| unported(&why))?;
    Ok(false)
}

/// The `errorMessage` of a response this port cannot read the way the original does.
pub(super) fn unported(why: &str) -> String {
    format!("The Rust port of pi cannot read this response yet ({why})")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(reasoning: bool) -> Model {
        let raw = json!({
            "id": "fake-1", "name": "Fake 1", "api": "openai-completions", "provider": "fake",
            "baseUrl": "http://127.0.0.1:47811/v1", "reasoning": reasoning, "input": ["text"],
            "cost": {"input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0},
            "contextWindow": 128000, "maxTokens": 16384,
        });
        Model {
            provider: "fake".into(),
            id: "fake-1".into(),
            name: Some("Fake 1".into()),
            api: "openai-completions".into(),
            base_url: "http://127.0.0.1:47811/v1".into(),
            reasoning,
            input: vec!["text".into()],
            context_window: 128000.0,
            max_tokens: 16384.0,
            raw,
        }
    }

    fn sse(text: &str) -> Vec<(Option<String>, String)> {
        let mut d = SseDecoder::default();
        text.split('\n').filter_map(|l| d.line(l)).collect()
    }

    #[test]
    fn decodes_sse_blocks() {
        let events =
            sse(": comment\ndata: {\"a\":1}\n\nevent: x\ndata:one\ndata: two\n\ndata: [DONE]\n\n");
        assert_eq!(
            events,
            vec![
                (None, "{\"a\":1}".to_string()),
                (Some("x".into()), "one\ntwo".into()),
                (None, "[DONE]".into())
            ]
        );
    }

    fn fake_chunks(state: &mut StreamState) {
        let chunk = |delta: Value, finish: Value, usage: Option<Value>| {
            let mut c = json!({"id": "fake", "object": "chat.completion.chunk", "created": 0, "model": "fake-1",
                "choices": [{"index": 0, "delta": delta, "finish_reason": finish}]});
            if let Some(u) = usage {
                c["usage"] = u;
            }
            c
        };
        state
            .chunk(&chunk(
                json!({"role": "assistant", "content": "fake reply"}),
                Value::Null,
                None,
            ))
            .unwrap();
        let usage = json!({"prompt_tokens": 100, "completion_tokens": 5, "total_tokens": 105});
        state
            .chunk(&chunk(json!({}), json!("stop"), Some(usage)))
            .unwrap();
    }

    #[test]
    fn parses_text_stream_into_message_and_events() {
        let m = model(false);
        let mut state = StreamState::new(&m, 7);
        state.start();
        fake_chunks(&mut state);
        let message = state.finish(3);
        let p = state.progress();
        assert_eq!(
            stringify(&message),
            r#"{"role":"assistant","content":[{"type":"text","text":"fake reply"}],"api":"openai-completions","provider":"fake","model":"fake-1","usage":{"input":100,"output":5,"cacheRead":0,"cacheWrite":0,"reasoning":0,"totalTokens":105,"cost":{"input":0,"output":0,"cacheRead":0,"cacheWrite":0,"total":0,"totalFromProvider":false}},"stopReason":"stop","timestamp":7,"responseId":"fake","rawStopReason":"stop","durationMs":3}"#
        );
        let start = p.start.unwrap();
        assert_eq!(start["stopReason"], "pending");
        assert_eq!(start["content"][0]["text"], "fake reply");
        assert_eq!(start["usage"]["totalTokens"], 0);
        assert_eq!(p.usage["totalTokens"], 105);
        let types: Vec<&str> = p
            .events
            .iter()
            .map(|e| e["type"].as_str().unwrap())
            .collect();
        assert_eq!(types, ["text_start", "text_delta", "text_end"]);
    }

    #[test]
    fn parses_tool_calls_and_thinking() {
        let m = model(true);
        let mut state = StreamState::new(&m, 0);
        state.start();
        state.chunk(&json!({"id": "r", "model": "other", "choices": [{"delta": {"reasoning_content": "hmm"}}]})).unwrap();
        state
            .chunk(&json!({"choices": [{"delta": {"tool_calls": [{"index": 0, "id": "call_1", "type": "function",
                "function": {"name": "read", "arguments": "{\"path\": "}}]}}]}))
            .unwrap();
        state
            .chunk(&json!({"choices": [{"delta": {"tool_calls": [{"index": 0, "function": {"arguments": "\"a.txt\"}"}}]},
                "finish_reason": "tool_calls"}]}))
            .unwrap();
        let message = state.finish(0);
        assert_eq!(message["responseModel"], "other");
        assert_eq!(message["stopReason"], "toolUse");
        assert_eq!(
            message["content"][0],
            json!({"type": "thinking", "thinking": "hmm", "thinkingSignature": "reasoning_content"})
        );
        assert_eq!(
            message["content"][1],
            json!({"type": "toolCall", "id": "call_1", "name": "read", "arguments": {"path": "a.txt"}})
        );
        let events = state.progress().events;
        let start = events
            .iter()
            .find(|e| e["type"] == "toolcall_start")
            .unwrap();
        assert_eq!(
            stringify(start),
            r#"{"type":"toolcall_start","contentIndex":1,"id":"call_1","toolName":"read"}"#
        );
    }

    #[test]
    fn user_agent_is_detailed() {
        let ua = user_agent();
        assert!(
            ua.starts_with("pi/") && !ua.starts_with("pi/ ") && ua.contains("; rust/"),
            "{ua}"
        );
    }

    #[test]
    fn stream_without_finish_reason_fails() {
        let m = model(false);
        let mut state = StreamState::new(&m, 0);
        state
            .chunk(&json!({"choices": [{"delta": {"content": "x"}}]}))
            .unwrap();
        let message = state.finish(4);
        assert_eq!(message["stopReason"], "error");
        assert_eq!(
            message["errorMessage"],
            "Stream ended without finish_reason"
        );
        assert_eq!(message["content"][0]["text"], "x");
        let keys: Vec<&str> = message
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys[keys.len() - 2..], ["errorMessage", "durationMs"]);
    }

    #[test]
    fn provider_error_messages() {
        assert_eq!(
            status_error_message(404, r#"{"error":{"message":"not found: /x"}}"#),
            r#"404: {"message":"not found: /x"}"#
        );
        assert_eq!(
            status_error_message(400, r#"{"detail":"bad"}"#),
            r#"400 {"detail":"bad"}"#
        );
        assert_eq!(status_error_message(502, "Bad Gateway"), "502 Bad Gateway");
        assert_eq!(status_error_message(503, ""), "503 status code (no body)");
        assert_eq!(status_error_message(500, "null"), "500 null");
        assert_eq!(
            status_error_message(500, r#""x""#),
            "500 status code (no body)"
        );
        assert_eq!(status_error_message(500, "[1]"), "500 [1]");
        assert_eq!(
            api_error_message(None, Some(&json!({"message": "boom", "code": 1})), None),
            "boom"
        );
        assert_eq!(
            api_error_message(None, Some(&json!({"code": 1})), None),
            r#"{"code":1}"#
        );
        assert_eq!(
            truncate_error_text("abcdef", 4),
            "abcd... [truncated 2 chars]"
        );
    }

    #[test]
    fn failed_requests_become_error_messages() {
        let m = model(false);
        let mut state = StreamState::new(&m, 5);
        let message = state.failed(9, "Connection error.".into());
        assert!(state.progress().start.is_none());
        assert_eq!(
            stringify(&message),
            r#"{"role":"assistant","content":[],"api":"openai-completions","provider":"fake","model":"fake-1","usage":{"input":0,"output":0,"cacheRead":0,"cacheWrite":0,"totalTokens":0,"cost":{"input":0,"output":0,"cacheRead":0,"cacheWrite":0,"total":0}},"stopReason":"error","timestamp":5,"errorMessage":"Connection error.","durationMs":9}"#
        );
        let sse = "data: {\"choices\":[{\"delta\":{\"content\":\"hi\"}}]}\n\ndata: {\"error\":{\"message\":\"overloaded\"}}\n\n";
        let mut state = StreamState::new(&m, 0);
        state.start();
        let mut decoder = SseDecoder::default();
        let ended = sse
            .split('\n')
            .find_map(|l| sse_line(&mut state, &mut decoder, l).err());
        assert_eq!(ended.as_deref(), Some("overloaded"));
        assert_eq!(state.progress().start.unwrap()["content"][0]["text"], "hi");
    }

    #[test]
    fn tool_call_arguments() {
        assert_eq!(
            parse_tool_call_arguments("  ").unwrap()["arguments"],
            json!({})
        );
        assert_eq!(
            parse_tool_call_arguments("{\"a\": \"x\ty\"}").unwrap()["arguments"],
            json!({"a": "x\ty"})
        );
        let bad = parse_tool_call_arguments("[1]").unwrap();
        assert_eq!(
            bad["argumentsError"],
            "Tool arguments must be a JSON object\n\nReceived arguments:\n[1]"
        );
        assert_eq!(repair_json(r#""a\d""#), r#""a\\d""#);
    }

    #[test]
    fn builds_request_body() {
        let m = model(true);
        let compat = check_model(&m).unwrap();
        let tool = json!({"name": "read", "description": "Read", "parameters": {"type": "object"},
            "constrainedSampling": {"type": "json_schema", "strict": "prefer"}});
        let transcript = vec![
            json!({"role": "system", "content": "", "sections": {"preamble": "P", "cwd": "<cwd>\n/x\n</cwd>"},
                "timestamp": 1, "toolsAdded": [tool]}),
            json!({"role": "user", "content": [{"type": "text", "text": "hi"}], "timestamp": 1}),
            json!({"role": "assistant", "content": [{"type": "text", "text": "yo"}], "api": "openai-completions",
                "provider": "fake", "model": "fake-1", "usage": {"totalTokens": 10}, "stopReason": "stop", "timestamp": 2}),
            json!({"role": "user", "content": [{"type": "text", "text": "again"}], "timestamp": 3}),
        ];
        let body = build_request(&m, &compat, &transcript, "high").unwrap();
        assert_eq!(
            stringify(&body),
            r#"{"model":"fake-1","messages":[{"role":"system","content":"P\n\n<cwd>\n/x\n</cwd>"},{"role":"user","content":[{"type":"text","text":"hi"}]},{"role":"assistant","content":"yo"},{"role":"user","content":[{"type":"text","text":"again"}]}],"stream":true,"stream_options":{"include_usage":true},"store":false,"max_completion_tokens":16384,"tools":[{"type":"function","function":{"name":"read","description":"Read","parameters":{"type":"object"}}}],"reasoning_effort":"high"}"#
        );
        assert!(
            !stringify(&build_request(&m, &compat, &transcript, "off").unwrap())
                .contains("reasoning_effort")
        );
    }

    #[test]
    fn clamps_thinking_and_max_tokens() {
        assert_eq!(clamp_thinking_level(&model(true), "xhigh"), "high");
        assert_eq!(clamp_thinking_level(&model(false), "high"), "off");
        let big = json!({"role": "user", "content": "x".repeat(350_000), "timestamp": 0});
        // 100000 input tokens: room = min(32768, 128000 - 100000 - 4096) = 23904.
        assert_eq!(
            clamp_max_tokens_to_context(&model(false), &[big], 16384.0),
            16384.0
        );
        let bigger = json!({"role": "user", "content": "x".repeat(400_000), "timestamp": 0});
        assert_eq!(
            clamp_max_tokens_to_context(&model(false), &[bigger], 16384.0),
            9618.0
        );
    }
}
