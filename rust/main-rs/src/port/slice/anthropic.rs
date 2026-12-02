//! One Anthropic Messages request: the body, headers and URL the SDK sends, and the SSE stream
//! parsed into the assistant message, its usage and stop reason.
//!
//! Ports `packages/ai/src/api/anthropic-messages.ts` (`streamSimple`, `stream`, `createClient`,
//! `getBetaFeatures`, `buildParams`, `convertMessages`, `insertThinkingLevelMessages`,
//! `convertTools`, `mapStopReason`, `iterateAnthropicEvents`, and the message threads:
//! `prepareThreadRequest`, `sendThreadRequest`, `recordThreadReply`), `api/constrained-sampling.ts` (`makeStrictJsonSchema`,
//! `resolveJsonSchemaStrictSampling`), `api/simple-options.ts` (`adjustMaxTokensForThinking`),
//! `utils/sse.ts` (`SseDecoder`), `models.ts` (`calculateCost` without tiers) and the request and
//! error handling of the `@anthropic-ai/sdk` 0.129.0 client (`APIError.makeMessage`). Follows
//! `rust/research/providers.md`, "Anthropic Messages".
//!
//! API:
//! - [`check_model`]`(&Model) -> Result<Compat, Failure>`: whether the port talks to the model.
//! - [`build_request`]`(&Model, &Compat, transcript, thinking_level, &RequestAuth, strict_off)`:
//!   the [`Request`] (body in the key order of `buildParams`, the `anthropic-beta` list).
//! - [`stream`]`(&Model, &RequestAuth, &Request, tools, &Route, Option<&mut Threads>, on_step)
//!   -> ai::Response` (async): `POST <baseUrl>/v1/messages?beta=true` (in a thread when the
//!   model uses them; a rejected thread is resent once), then the SSE stream; every failure is a
//!   final message with `stopReason: "error"` and the original's `errorMessage`.
//! - [`Threads`]: one session's thread state (the original's `threadState` entry for its id).
//! - [`StreamState`]: the event parser behind `stream`, for tests.
//!
//! Not ported ([`check_model`] declines before any request): OpenRouter (session affinity
//! headers), GitHub Copilot, fallback models (`allowedFallbackModels`, so `claude-fable-5`),
//! other `compat` keys, cost tiers, `model.headers`. Mid-stream data it cannot read
//! (non-numeric usage, malformed events of the wrong shape) and the strict-tool-limit resend
//! end the response with an error message saying so, as `ai` does.

use serde_json::{Map, Value, json};

use super::ai::{
    self, Failure, Progress, Response, Step, array_of, fail, is_truthy, role, str_of, stringify,
};
use super::config::Model;
use super::config::auth::RequestAuth;
use super::config::json as js_json;
use super::http;
use crate::js;

/// The `getAnthropicCompat` fields that differ between the models [`check_model`] accepts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Compat {
    pub supports_strict_tools: bool,
    pub force_adaptive_thinking: bool,
    /// `supportsMidConvoSystemMessages`: later system messages stay in place.
    pub mid_convo_system: bool,
    /// `supportsMidConvoToolChanges`.
    pub mid_convo_tool_changes: bool,
    /// `supportsMidConvoEffort`: effort markers between messages.
    pub mid_convo_effort: bool,
    /// `supportsMessageThreads`.
    pub message_threads: bool,
}

/// `getAnthropicCompat`, or why the port does not take the model.
pub fn check_model(model: &Model) -> Result<Compat, Failure> {
    if model.api != "anthropic-messages" {
        return fail(format!("api {}", model.api));
    }
    let raw = model.raw.as_object().ok_or(Failure("model".into()))?;
    let ported = [
        "id",
        "name",
        "api",
        "provider",
        "baseUrl",
        "reasoning",
        "thinkingLevelMap",
        "input",
        "cost",
        "contextWindow",
        "maxTokens",
        "compat",
        "promptCache",
        "inputLimits",
        "type",
    ];
    if raw.keys().any(|k| !ported.contains(&k.as_str())) {
        return fail("model fields");
    }
    let compat = raw.get("compat").and_then(Value::as_object);
    let flag = |k: &str| compat.and_then(|c| c.get(k)).and_then(Value::as_bool);
    if compat.is_some_and(|c| {
        c.iter().any(|(k, v)| {
            !matches!(
                k.as_str(),
                "forceAdaptiveThinking"
                    | "supportsStrictTools"
                    | "supportsTemperature"
                    | "supportsMidConvoEffort"
                    | "supportsMidConvoSystemMessages"
                    | "supportsMidConvoToolChanges"
                    | "supportsMessageThreads"
            ) || !v.is_boolean()
        })
    }) {
        return fail("model compat");
    }
    let cost = &model.raw["cost"];
    if cost.get("tiers").is_some() || cost.get("imageOutput").is_some() {
        return fail("cost tiers");
    }
    let base = model.base_url.as_str();
    if model.provider == "openrouter" || base.contains("openrouter.ai") {
        return fail("session affinity headers");
    }
    if model.provider == "github-copilot" {
        return fail("copilot");
    }
    if base.ends_with("//") {
        return fail("base URL path");
    }
    Ok(Compat {
        supports_strict_tools: flag("supportsStrictTools").unwrap_or(false),
        force_adaptive_thinking: flag("forceAdaptiveThinking") == Some(true),
        mid_convo_system: flag("supportsMidConvoSystemMessages") == Some(true),
        mid_convo_tool_changes: flag("supportsMidConvoToolChanges") == Some(true),
        mid_convo_effort: flag("supportsMidConvoEffort") == Some(true),
        message_threads: flag("supportsMessageThreads")
            .unwrap_or_else(|| base.contains("api.anthropic.com")),
    })
}

/// `isOAuthToken`: any key that contains `sk-ant-oat`, whatever its source.
pub fn is_oauth(auth: &RequestAuth) -> bool {
    auth.api_key
        .as_deref()
        .is_some_and(|k| k.contains("sk-ant-oat"))
}

const CLAUDE_CODE_VERSION: &str = "2.1.322";
const CLAUDE_CODE_TOOLS: [&str; 17] = [
    "Read",
    "Write",
    "Edit",
    "Bash",
    "Grep",
    "Glob",
    "AskUserQuestion",
    "EnterPlanMode",
    "ExitPlanMode",
    "KillShell",
    "NotebookEdit",
    "Skill",
    "Task",
    "TaskOutput",
    "TodoWrite",
    "WebFetch",
    "WebSearch",
];

/// `toClaudeCodeName`.
fn to_claude_code_name(name: &str) -> String {
    let lower = name.to_lowercase();
    CLAUDE_CODE_TOOLS
        .iter()
        .find(|t| t.to_lowercase() == lower)
        .map_or_else(|| name.to_string(), |t| t.to_string())
}

/// `fromClaudeCodeName(name, tools)`.
fn from_claude_code_name(name: &str, tools: &[Value]) -> String {
    let lower = name.to_lowercase();
    tools
        .iter()
        .map(|t| str_of(t, "name"))
        .find(|t| t.to_lowercase() == lower)
        .unwrap_or(name)
        .to_string()
}

// ---------------------------------------------------------------------------------------------
// Strict tool schemas (constrained-sampling.ts)
// ---------------------------------------------------------------------------------------------

const UNSUPPORTED_STRICT_KEYS: [&str; 16] = [
    "$ref",
    "$defs",
    "definitions",
    "allOf",
    "oneOf",
    "patternProperties",
    "dependentSchemas",
    "dependencies",
    "unevaluatedProperties",
    "propertyNames",
    "contains",
    "prefixItems",
    "not",
    "if",
    "then",
    "else",
];

/// `isAnthropicStrictUnsupportedKeyword`.
fn anthropic_unsupported_keyword(key: &str, value: &Value) -> bool {
    const KEYWORDS: [&str; 11] = [
        "minimum",
        "maximum",
        "exclusiveMinimum",
        "exclusiveMaximum",
        "multipleOf",
        "maxItems",
        "uniqueItems",
        "minContains",
        "maxContains",
        "minProperties",
        "maxProperties",
    ];
    const FORMATS: [&str; 10] = [
        "date-time",
        "time",
        "date",
        "duration",
        "email",
        "hostname",
        "uri",
        "ipv4",
        "ipv6",
        "uuid",
    ];
    match key {
        k if KEYWORDS.contains(&k) => true,
        "minItems" => value.as_f64().is_none_or(|n| n != 0.0 && n != 1.0),
        "format" => value.as_str().is_none_or(|f| !FORMATS.contains(&f)),
        _ => false,
    }
}

fn is_structured(schema: &Value) -> bool {
    let Some(o) = schema.as_object() else {
        return false;
    };
    let has_type = |t: &str| match o.get("type") {
        Some(Value::String(s)) => s == t,
        Some(Value::Array(a)) => a.iter().any(|v| v == t),
        _ => false,
    };
    has_type("object")
        || has_type("array")
        || o.contains_key("properties")
        || o.contains_key("items")
}

fn allows_null(schema: &Value) -> bool {
    let Some(o) = schema.as_object() else {
        return false;
    };
    o.get("type")
        .is_some_and(|t| t == "null" || t.as_array().is_some_and(|a| a.iter().any(|v| v == "null")))
        || o.get("const").is_some_and(Value::is_null)
        || o.get("enum")
            .and_then(Value::as_array)
            .is_some_and(|e| e.iter().any(Value::is_null))
        || o.get("anyOf")
            .and_then(Value::as_array)
            .is_some_and(|a| a.iter().any(allows_null))
}

/// `makeJsonSchemaNodeStrict`; `Err` for a schema strict mode does not take.
fn make_node_strict(schema: &mut Value, check_keywords: bool) -> Result<(), ()> {
    let o = schema.as_object_mut().ok_or(())?;
    if UNSUPPORTED_STRICT_KEYS.iter().any(|k| o.contains_key(*k)) {
        return Err(());
    }
    if check_keywords && o.iter().any(|(k, v)| anthropic_unsupported_keyword(k, v)) {
        return Err(());
    }
    if !o.contains_key("type") && !o.contains_key("anyOf") && !o.contains_key("enum") {
        return Err(());
    }
    if let Some(any_of) = o.get_mut("anyOf") {
        let variants = any_of.as_array_mut().filter(|a| !a.is_empty()).ok_or(())?;
        for variant in variants {
            if is_structured(variant) {
                return Err(());
            }
            make_node_strict(variant, check_keywords)?;
        }
    }
    if let Some(items) = o.get_mut("items") {
        if items.is_array() {
            return Err(());
        }
        make_node_strict(items, check_keywords)?;
    }
    let is_object = o.get("type").is_some_and(|t| t == "object");
    if o.contains_key("properties") && !is_object {
        return Err(());
    }
    if !is_object {
        return Ok(());
    }
    if o.get("additionalProperties")
        .is_some_and(|a| a != &Value::Bool(false))
    {
        return Err(());
    }
    let required: Vec<String> = match o.get("required") {
        None => Vec::new(),
        Some(Value::Array(r)) => r
            .iter()
            .map(|k| k.as_str().map(String::from))
            .collect::<Option<_>>()
            .ok_or(())?,
        Some(_) => return Err(()),
    };
    let mut properties = match o.get("properties") {
        None => Map::new(),
        Some(Value::Object(p)) => p.clone(),
        Some(_) => return Err(()),
    };
    if required.iter().any(|k| !properties.contains_key(k)) {
        return Err(());
    }
    for (key, property) in properties.iter_mut() {
        make_node_strict(property, check_keywords)?;
        if !required.contains(key) && !allows_null(property) {
            *property = json!({"anyOf": [property.clone(), {"type": "null"}]});
        }
    }
    let names: Vec<Value> = properties.keys().map(|k| json!(k)).collect();
    if o.contains_key("properties") {
        o.insert("properties".into(), Value::Object(properties));
    }
    o.insert("required".into(), Value::Array(names));
    o.insert("additionalProperties".into(), json!(false));
    Ok(())
}

/// `makeStrictJsonSchema`.
fn make_strict(schema: &Value, check_keywords: bool) -> Result<Value, ()> {
    let mut cloned = schema.clone();
    make_node_strict(&mut cloned, check_keywords)?;
    if cloned["type"] != "object" {
        return Err(());
    }
    Ok(cloned)
}

/// `convertTools`: `(tools, hasPreferredStrictTools)`.
fn convert_tools(
    tools: &[Value],
    oauth: bool,
    compat: &Compat,
    cache_control: Option<&Value>,
    strict_off: bool,
) -> Result<(Vec<Value>, bool), Failure> {
    let mut preferred = false;
    let mut out = Vec::new();
    for (index, tool) in tools.iter().enumerate() {
        let config = tool.get("constrainedSampling");
        let json_schema = config.is_some_and(|c| str_of(c, "type") == "json_schema");
        let mode = config.map_or("", |c| str_of(c, "strict"));
        if config.is_some() && !json_schema {
            return fail("grammar tool");
        }
        let prefers = json_schema && mode == "prefer";
        let parameters = &tool["parameters"];
        // resolveJsonSchemaStrictSampling with the Anthropic keyword check.
        let strict = if !json_schema || (strict_off && prefers) {
            None
        } else if compat.supports_strict_tools {
            match make_strict(parameters, true) {
                Ok(_) => Some(true),
                Err(()) if mode != "require" => None,
                Err(()) => return fail("tool that requires strict sampling"),
            }
        } else if mode == "require" {
            return fail("tool that requires strict sampling");
        } else {
            None
        };
        preferred |= strict == Some(true) && prefers;
        let schema = match strict {
            Some(true) => make_strict(parameters, false).map_err(|()| Failure("schema".into()))?,
            _ => parameters.clone(),
        };
        let mut legacy = Map::new();
        legacy.insert("type".into(), json!("object"));
        legacy.insert(
            "properties".into(),
            schema.get("properties").cloned().unwrap_or(json!({})),
        );
        legacy.insert(
            "required".into(),
            schema.get("required").cloned().unwrap_or(json!([])),
        );
        for key in ["additionalProperties", "$schema", "$defs", "definitions"] {
            if let Some(v) = schema.get(key) {
                legacy.insert(key.into(), v.clone());
            }
        }
        let input_schema = if strict == Some(true) {
            let mut merged = schema.as_object().cloned().unwrap_or_default();
            merged.extend(legacy);
            merged
        } else {
            legacy
        };
        let name = str_of(tool, "name");
        let mut def = Map::new();
        def.insert(
            "name".into(),
            json!(if oauth {
                to_claude_code_name(name)
            } else {
                name.to_string()
            }),
        );
        def.insert("description".into(), tool["description"].clone());
        def.insert("eager_input_streaming".into(), json!(true));
        if strict == Some(true) {
            def.insert("strict".into(), json!(true));
        }
        def.insert("input_schema".into(), Value::Object(input_schema));
        if let Some(cache_control) = cache_control.filter(|_| index == tools.len() - 1) {
            def.insert("cache_control".into(), cache_control.clone());
        }
        out.push(Value::Object(def));
    }
    Ok((out, preferred))
}

// ---------------------------------------------------------------------------------------------
// Messages (convertMessages)
// ---------------------------------------------------------------------------------------------

fn image_block(block: &Value) -> Value {
    json!({"type": "image", "source": {"type": "base64", "media_type": block["mimeType"], "data": block["data"]}})
}

fn blank(text: &str) -> bool {
    js_json::js_trim(text).is_empty()
}

/// `convertContentBlocks` of a tool result.
fn content_blocks(content: &[Value]) -> Value {
    if !content.iter().any(|b| str_of(b, "type") == "image") {
        let texts: Vec<&str> = content.iter().map(|b| str_of(b, "text")).collect();
        return json!(texts.join("\n"));
    }
    let mut blocks: Vec<Value> = content
        .iter()
        .map(|b| match str_of(b, "type") {
            "text" => json!({"type": "text", "text": b["text"]}),
            _ => image_block(b),
        })
        .collect();
    if !blocks.iter().any(|b| b["type"] == "text") {
        blocks.insert(0, json!({"type": "text", "text": "(see attached image)"}));
    }
    Value::Array(blocks)
}

/// `convertToolDefinitions` of `buildParams`: [`convert_tools`] that remembers
/// `hasPreferredStrictTools` over every call.
struct ToolDefs<'a> {
    oauth: bool,
    compat: &'a Compat,
    strict_off: bool,
    preferred: bool,
}

impl ToolDefs<'_> {
    fn convert(
        &mut self,
        tools: &[Value],
        cache_control: Option<&Value>,
    ) -> Result<Vec<Value>, Failure> {
        let (defs, preferred) = convert_tools(
            tools,
            self.oauth,
            self.compat,
            cache_control,
            self.strict_off,
        )?;
        self.preferred |= preferred;
        Ok(defs)
    }
}

/// The effort recorded on assistant messages, by index in the converted messages.
type EffortLevels = Vec<(usize, String)>;

/// `convertMessages` of a transcript without its leading system message (which the caller sliced
/// off): the messages, and the effort of each assistant message `managed` (the provider of
/// effort markers) recorded, by message index. `tool_defs` is set when tool changes are native.
fn convert_messages(
    messages: &[Value],
    oauth: bool,
    cache_control: Option<&Value>,
    managed: Option<&str>,
    mut tool_defs: Option<&mut ToolDefs>,
) -> Result<(Vec<Value>, EffortLevels), Failure> {
    let mut params: Vec<Value> = Vec::new();
    let mut levels = Vec::new();
    // Later system messages wait for the next assistant message that is sent (or the end).
    let mut pending: Vec<Value> = Vec::new();
    let mut i = 0;
    while i < messages.len() {
        let msg = &messages[i];
        match role(msg) {
            "user" => match &msg["content"] {
                Value::String(s) => {
                    if !blank(s) {
                        params.push(json!({"role": "user", "content": s}));
                    }
                }
                content => {
                    let blocks: Vec<Value> = content
                        .as_array()
                        .map_or(&[][..], Vec::as_slice)
                        .iter()
                        .map(|b| match str_of(b, "type") {
                            "text" => json!({"type": "text", "text": b["text"]}),
                            _ => image_block(b),
                        })
                        .filter(|b| b["type"] != "text" || !blank(str_of(b, "text")))
                        .collect();
                    if !blocks.is_empty() {
                        params.push(json!({"role": "user", "content": blocks}));
                    }
                }
            },
            "assistant" => {
                let mut blocks = Vec::new();
                for block in array_of(msg, "content") {
                    match str_of(block, "type") {
                        "text" => {
                            if !blank(str_of(block, "text")) {
                                blocks.push(json!({"type": "text", "text": block["text"]}));
                            }
                        }
                        "thinking" => {
                            if block.get("redacted").is_some_and(is_truthy) {
                                blocks.push(json!({"type": "redacted_thinking", "data": block["thinkingSignature"]}));
                                continue;
                            }
                            let signature = str_of(block, "thinkingSignature");
                            let signed = !blank(signature);
                            if blank(str_of(block, "thinking")) && !signed {
                                continue;
                            }
                            blocks.push(if signed {
                                json!({"type": "thinking", "thinking": block["thinking"], "signature": signature})
                            } else {
                                json!({"type": "text", "text": block["thinking"]})
                            });
                        }
                        "toolCall" => {
                            let name = str_of(block, "name");
                            let input = match block.get("arguments") {
                                None | Some(Value::Null) => json!({}),
                                Some(a) => a.clone(),
                            };
                            blocks.push(json!({
                                "type": "tool_use",
                                "id": block["id"],
                                "name": if oauth { to_claude_code_name(name) } else { name.to_string() },
                                "input": input,
                            }));
                        }
                        _ => {}
                    }
                }
                if !blocks.is_empty() {
                    params.append(&mut pending);
                    if let Some(level) = msg
                        .get("providerThinkingLevel")
                        .and_then(Value::as_str)
                        .filter(|l| ["low", "medium", "high", "xhigh", "max"].contains(l))
                        .filter(|_| {
                            msg["api"] == "anthropic-messages"
                                && managed.is_some_and(|p| msg["provider"] == p)
                        })
                    {
                        levels.push((params.len(), level.to_string()));
                    }
                    params.push(json!({"role": "assistant", "content": blocks}));
                }
            }
            "toolResult" => {
                let mut results = Vec::new();
                while i < messages.len() && role(&messages[i]) == "toolResult" {
                    let tool = &messages[i];
                    let content = array_of(tool, "content");
                    if tool["isError"] == true
                        && content.iter().any(|b| str_of(b, "type") == "image")
                    {
                        return fail("images in an error tool result");
                    }
                    results.push(json!({
                        "type": "tool_result",
                        "tool_use_id": tool["toolCallId"],
                        "content": content_blocks(content),
                        "is_error": tool["isError"],
                    }));
                    i += 1;
                }
                params.push(json!({"role": "user", "content": results}));
                continue;
            }
            "system" => {
                let text = ai::render_system_message_update(msg);
                let mut blocks = Vec::new();
                if !text.is_empty() {
                    blocks.push(json!({"type": "text", "text": text}));
                }
                if let Some(defs) = tool_defs.as_deref_mut() {
                    let added = array_of(msg, "toolsAdded");
                    for tool in array_of(msg, "toolsRemoved") {
                        // A new definition under the same name replaces the old one.
                        if added.iter().any(|a| a["name"] == tool["name"]) {
                            continue;
                        }
                        let name = str_of(tool, "name");
                        let name = if oauth {
                            to_claude_code_name(name)
                        } else {
                            name.to_string()
                        };
                        blocks.push(json!({"type": "tool_removal", "tool": {"type": "tool_reference", "name": name}}));
                    }
                    for definition in defs.convert(added, None)? {
                        blocks.push(json!({"type": "tool_addition", "tool": {"type": "tool_definition", "definition": definition}}));
                    }
                }
                if !blocks.is_empty() {
                    pending.push(json!({"role": "system", "content": blocks}));
                }
            }
            _ => {}
        }
        i += 1;
    }
    params.append(&mut pending);
    let Some(cache_control) = cache_control else {
        return Ok((params, levels));
    };
    if let Some(last) = params
        .last_mut()
        .filter(|m| m["role"] == "user" || m["role"] == "system")
    {
        match &mut last["content"] {
            Value::Array(blocks) => {
                if let Some(block) = blocks.last_mut()
                    && matches!(
                        str_of(block, "type"),
                        "text" | "image" | "tool_result" | "tool_addition" | "tool_removal"
                    )
                {
                    block["cache_control"] = cache_control.clone();
                }
            }
            Value::String(s) => {
                let text = std::mem::take(s);
                last["content"] =
                    json!([{"type": "text", "text": text, "cache_control": cache_control}]);
            }
            _ => {}
        }
    }
    Ok((params, levels))
}

/// `insertThinkingLevelMessages`: an effort marker before each assistant message with a recorded
/// effort, and one with `active` at the end.
fn insert_effort_markers(
    messages: Vec<Value>,
    levels: &[(usize, String)],
    active: &str,
) -> Vec<Value> {
    let marker = |effort: &str| json!({"role": "system", "content": [], "output_config": {"effort": effort}});
    let mut out = Vec::with_capacity(messages.len() + levels.len() + 1);
    for (index, message) in messages.into_iter().enumerate() {
        if let Some((_, level)) = levels.iter().find(|(i, _)| *i == index) {
            out.push(marker(level));
        }
        out.push(message);
    }
    out.push(marker(active));
    out
}

// ---------------------------------------------------------------------------------------------
// Request (streamSimple, buildParams, getBetaFeatures)
// ---------------------------------------------------------------------------------------------

/// What [`stream`] posts.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub body: Value,
    /// `betas`, sent as the `anthropic-beta` header.
    pub betas: Vec<String>,
    /// `hasPreferredStrictTools`: whether a strict-tool-limit 400 would resend without them.
    pub has_preferred_strict_tools: bool,
    /// `providerThinkingLevel`: the effort of the final effort marker, set on the reply.
    pub provider_thinking_level: Option<String>,
    /// `messageThreads`: the request may be sent in a thread ([`Threads`]).
    pub threads: bool,
}

/// The `DEFERRED_TOOL_PLACEHOLDER` declared after the initial tools when tool changes are native.
fn deferred_tool_placeholder() -> Value {
    json!({
        "name": "__pi_deferred_placeholder__",
        "description": "Reserved placeholder. Never available. Never call this.",
        "input_schema": {"type": "object", "properties": {}, "required": []},
        "defer_loading": true,
    })
}

/// `DEFAULT_THINKING_BUDGETS` after `clampReasoning`.
fn thinking_budget(level: &str) -> f64 {
    match level {
        "minimal" => 1024.0,
        "low" => 2048.0,
        "medium" => 8192.0,
        _ => 16384.0,
    }
}

/// `mapThinkingLevelToEffort`.
fn effort(model: &Model, level: &str) -> Value {
    match model.raw["thinkingLevelMap"].get(level) {
        Some(Value::String(mapped)) => json!(mapped),
        _ => json!(match level {
            "minimal" | "low" => "low",
            "medium" => "medium",
            _ => "high",
        }),
    }
}

/// `streamSimple` up to the request `buildParams` makes. `thinking_level` is the agent's level
/// (already clamped; `"off"` sends no reasoning); `strict_off` is `disablePreferredStrictTools`.
pub fn build_request(
    model: &Model,
    compat: &Compat,
    transcript: &[Value],
    thinking_level: &str,
    auth: &RequestAuth,
    strict_off: bool,
) -> Result<Request, Failure> {
    let oauth = is_oauth(auth);
    let reasoning = (thinking_level != "off").then_some(thinking_level);
    let base_max = ai::clamp_max_tokens_to_context(model, transcript, model.max_tokens);
    // (maxTokens, thinkingEnabled, budget, effort)
    let (max_tokens, thinking_enabled, budget, effort) = match reasoning {
        None => (base_max, false, None, None),
        Some(level) if compat.force_adaptive_thinking => {
            (base_max, true, None, Some(effort(model, level)))
        }
        Some(level) => {
            let mut budget = thinking_budget(level);
            let adjusted = (base_max + budget).min(model.max_tokens);
            if adjusted <= budget {
                budget = budget.min((adjusted - 1024.0).max(0.0));
            }
            let max_tokens = ai::clamp_max_tokens_to_context(model, transcript, adjusted);
            (
                max_tokens,
                true,
                Some(budget.min((max_tokens - 1024.0).max(0.0))),
                None,
            )
        }
    };
    // resolveTranscript
    let resolved = if compat.mid_convo_system {
        transcript.to_vec()
    } else {
        ai::collapse_system_messages(transcript)
    };
    let tools = ai::current_tools(&resolved);
    let cache_control = json!({"type": "ephemeral"});
    let transformed = ai::transform_messages(&resolved, model)?;
    let (initial, conversation) = match transformed.first() {
        Some(head) if role(head) == "system" => (Some(head), &transformed[1..]),
        _ => (None, &transformed[..]),
    };
    let initial_text = initial.map(ai::system_message_text).unwrap_or_default();
    let initial_tools = initial.map_or(&[][..], |m| array_of(m, "toolsAdded"));
    let native_tool_changes =
        compat.mid_convo_system && compat.mid_convo_tool_changes && !initial_tools.is_empty();
    let map_off_hidden = model.raw["thinkingLevelMap"]
        .get("off")
        .is_some_and(Value::is_null);
    let thinking_disabled = model.reasoning && !thinking_enabled && !map_off_hidden;
    // Effort cannot change between messages while thinking is disabled.
    let effort_messages = compat.mid_convo_effort && !thinking_disabled;
    let mut defs = ToolDefs {
        oauth,
        compat,
        strict_off,
        preferred: false,
    };
    let (messages, levels) = convert_messages(
        conversation,
        oauth,
        Some(&cache_control),
        effort_messages.then_some(model.provider.as_str()),
        native_tool_changes.then_some(&mut defs),
    )?;
    let active_effort = effort
        .as_ref()
        .and_then(Value::as_str)
        .unwrap_or("high")
        .to_string();

    let mut betas: Vec<String> = Vec::new();
    if oauth {
        betas.extend(["claude-code-20250219".into(), "oauth-2025-04-20".into()]);
    }
    if model.reasoning && thinking_enabled && !compat.force_adaptive_thinking {
        betas.push("interleaved-thinking-2025-05-14".into());
    }
    if compat.mid_convo_effort {
        betas.push("mid-conversation-output-config-2026-07-01".into());
        betas.push("thinking-binding-controls-2026-08-01".into());
    }
    if native_tool_changes {
        betas.push("inline-tools-2026-09-15".into());
    }
    if compat.message_threads {
        betas.push("message-threads-2026-08-12".into());
    }

    let mut params = Map::new();
    params.insert("model".into(), json!(model.id));
    params.insert(
        "messages".into(),
        Value::Array(if effort_messages {
            insert_effort_markers(messages, &levels, &active_effort)
        } else {
            messages
        }),
    );
    params.insert("max_tokens".into(), js::number(max_tokens));
    params.insert("stream".into(), json!(true));
    let mut system = Vec::new();
    if oauth {
        system.push(json!({"type": "text", "text": "You are Claude Code, Anthropic's official CLI for Claude.", "cache_control": cache_control}));
    }
    if !initial_text.is_empty() {
        system.push(json!({"type": "text", "text": initial_text, "cache_control": cache_control}));
    }
    if !system.is_empty() {
        params.insert("system".into(), Value::Array(system));
    }
    if native_tool_changes {
        let mut list = defs.convert(initial_tools, Some(&cache_control))?;
        list.push(deferred_tool_placeholder());
        params.insert("tools".into(), Value::Array(list));
    } else if !tools.is_empty() {
        let list = defs.convert(&tools, Some(&cache_control))?;
        params.insert("tools".into(), Value::Array(list));
    }
    if thinking_disabled {
        params.insert("thinking".into(), json!({"type": "disabled"}));
    } else if effort_messages {
        params.insert(
            "thinking".into(),
            json!({"type": "adaptive", "display": "summarized", "block_binding": {"prefix_mismatch_behavior": "drop_block"}}),
        );
        // The top-level effort is cached and stays "low"; the markers set each reply's level.
        params.insert("output_config".into(), json!({"effort": "low"}));
    } else if model.reasoning && thinking_enabled {
        if compat.force_adaptive_thinking {
            params.insert(
                "thinking".into(),
                json!({"type": "adaptive", "display": "summarized"}),
            );
            if let Some(effort) = effort {
                params.insert("output_config".into(), json!({ "effort": effort }));
            }
        } else {
            // `options.thinkingBudgetTokens || 1024`
            let budget = budget.filter(|b| *b != 0.0).unwrap_or(1024.0);
            params.insert(
                "thinking".into(),
                json!({"type": "enabled", "budget_tokens": js::number(budget), "display": "summarized"}),
            );
        }
    }
    Ok(Request {
        body: Value::Object(params),
        betas,
        has_preferred_strict_tools: defs.preferred,
        provider_thinking_level: effort_messages.then_some(active_effort),
        threads: compat.message_threads,
    })
}

/// The request headers the contract covers (ADR-011), as `createClient` and the SDK build them:
/// the SDK defaults, the auth header, pi's `defaultHeaders`, `content-type`, `anthropic-beta`.
pub fn headers(auth: &RequestAuth, betas: &[String]) -> Vec<(String, String)> {
    let mut h: Vec<(String, String)> = Vec::new();
    let set = |h: &mut Vec<(String, String)>, name: &str, value: String| {
        h.retain(|(n, _)| !n.eq_ignore_ascii_case(name));
        h.push((name.to_lowercase(), value));
    };
    set(&mut h, "accept", "application/json".into());
    set(
        &mut h,
        "anthropic-dangerous-direct-browser-access",
        "true".into(),
    );
    set(&mut h, "anthropic-version", "2023-06-01".into());
    if is_oauth(auth) {
        let token = auth.api_key.clone().unwrap_or_default();
        set(&mut h, "authorization", format!("Bearer {token}"));
        set(
            &mut h,
            "user-agent",
            format!("claude-cli/{CLAUDE_CODE_VERSION}"),
        );
        set(&mut h, "x-app", "cli".into());
    } else {
        if let Some(key) = &auth.api_key {
            set(&mut h, "x-api-key", key.clone());
        }
        set(&mut h, "user-agent", ai::user_agent());
    }
    for (name, value) in &auth.headers {
        set(&mut h, name, value.clone());
    }
    set(&mut h, "content-type", "application/json".into());
    if !betas.is_empty() {
        set(&mut h, "anthropic-beta", betas.join(","));
    }
    h
}

// ---------------------------------------------------------------------------------------------
// Response
// ---------------------------------------------------------------------------------------------

/// `utils/sse.ts` `SseDecoder` over lines: `(event, data, raw lines)` per event.
#[derive(Default)]
pub struct SseDecoder {
    event: Option<String>,
    data: Vec<String>,
    raw: Vec<String>,
}

pub struct SseEvent {
    pub event: Option<String>,
    pub data: String,
    pub raw: Vec<String>,
}

impl SseDecoder {
    pub fn line(&mut self, line: &str) -> Option<SseEvent> {
        if line.is_empty() {
            return self.flush();
        }
        self.raw.push(line.into());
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

    pub fn flush(&mut self) -> Option<SseEvent> {
        let event = self.event.take().filter(|e| !e.is_empty());
        if event.is_none() && self.data.is_empty() {
            self.raw.clear();
            return None;
        }
        Some(SseEvent {
            event,
            data: std::mem::take(&mut self.data).join("\n"),
            raw: std::mem::take(&mut self.raw),
        })
    }
}

const MESSAGE_EVENTS: [&str; 6] = [
    "message_start",
    "message_delta",
    "message_stop",
    "content_block_start",
    "content_block_delta",
    "content_block_stop",
];

/// A block being streamed: Anthropic's index, pi's content index, the tool argument text.
struct OpenBlock {
    index: i64,
    content_index: usize,
    arguments: Option<String>,
}

/// The event loop of `stream()`: content blocks, usage, stop reason and events.
pub struct StreamState<'a> {
    model: &'a Model,
    oauth: bool,
    tools: Vec<Value>,
    message: Map<String, Value>,
    events: Vec<Value>,
    open: Vec<OpenBlock>,
    saw_start: bool,
    saw_stop: bool,
    /// The message `start` showed: the head-time copy until the first event is in.
    at_start: Option<Value>,
    start_pending: bool,
    started: bool,
}

/// A number field of usage: `Ok(None)` when absent or null.
fn usage_field(usage: &Value, key: &str) -> Result<Option<f64>, Failure> {
    match usage.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_f64()
            .map(Some)
            .ok_or(Failure("usage that is not a number".into())),
    }
}

impl<'a> StreamState<'a> {
    pub fn new(model: &'a Model, oauth: bool, tools: Vec<Value>, timestamp: u64) -> Self {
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
            oauth,
            tools,
            message: message.as_object().cloned().unwrap_or_default(),
            events: Vec::new(),
            open: Vec::new(),
            saw_start: false,
            saw_stop: false,
            at_start: None,
            start_pending: false,
            started: false,
        }
    }

    /// The `start` event: the response headers arrived.
    pub fn start(&mut self) {
        self.at_start = Some(Value::Object(self.message.clone()));
        self.start_pending = true;
        self.started = true;
    }

    /// The events since the last call. The agent serializes `message_start` once the provider
    /// handled the first event after `start` (observed: the usage and response id of
    /// `message_start`, no content yet), and the other events after the read that carried them.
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
        let pending = std::mem::take(&mut self.start_pending);
        Progress {
            start: self.at_start.take().map(|mut start| {
                if pending {
                    start["content"] = content;
                }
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

    fn push_block(&mut self, index: i64, block: Value, arguments: Option<String>, kind: &str) {
        let blocks = self.blocks();
        blocks.push(block);
        let content_index = blocks.len() - 1;
        self.open.retain(|o| o.index != index);
        self.open.push(OpenBlock {
            index,
            content_index,
            arguments,
        });
        self.events
            .push(json!({"type": format!("{kind}_start"), "contentIndex": content_index}));
    }

    /// `calculateCost` and `totalTokens` after a usage change.
    fn update_cost(&mut self) {
        let usage = &mut self.message["usage"];
        let n = |k: &str| usage[k].as_f64().unwrap_or(0.0);
        let (input, output, cache_read, cache_write) =
            (n("input"), n("output"), n("cacheRead"), n("cacheWrite"));
        let long_write = n("cacheWrite1h");
        usage["totalTokens"] = js::number(input + output + cache_read + cache_write);
        let rate = |k: &str| self.model.raw["cost"][k].as_f64().unwrap_or(0.0);
        let short_write = cache_write - long_write;
        let c_input = (rate("input") / 1_000_000.0) * input;
        let c_output = rate("output") * output / 1_000_000.0;
        let c_read = (rate("cacheRead") / 1_000_000.0) * cache_read;
        let c_write =
            (rate("cacheWrite") * short_write + rate("input") * 2.0 * long_write) / 1_000_000.0;
        let cost = &mut usage["cost"];
        cost["input"] = js::number(c_input);
        cost["output"] = js::number(c_output);
        cost["cacheRead"] = js::number(c_read);
        cost["cacheWrite"] = js::number(c_write);
        cost["total"] = js::number(c_input + c_output + c_read + c_write);
        cost["totalFromProvider"] = json!(false);
    }

    fn open_block(&self, event: &Value) -> Option<usize> {
        let index = event["index"].as_i64()?;
        self.open.iter().position(|o| o.index == index)
    }

    /// One parsed message event. `Err` ends the stream with that error message.
    pub fn event(&mut self, event: &Value) -> Result<(), String> {
        let result = self.handle(event);
        if self.start_pending && self.at_start.is_some() {
            // The first event after `start` is in: this is what `message_start` shows.
            self.at_start = Some(Value::Object(self.message.clone()));
            self.start_pending = false;
        }
        result
    }

    fn handle(&mut self, event: &Value) -> Result<(), String> {
        let unported = |Failure(why): Failure| ai::unported(&why);
        match str_of(event, "type") {
            "message_start" => {
                self.saw_start = true;
                let message = event
                    .get("message")
                    .filter(|m| m.is_object())
                    .ok_or_else(|| ai::unported("message_start without a message"))?;
                if let Some(id) = message.get("id") {
                    self.message.insert("responseId".into(), id.clone());
                }
                if let Some(m) = message
                    .get("model")
                    .filter(|m| *m != self.model.id.as_str())
                {
                    self.message.insert("responseModel".into(), m.clone());
                }
                let usage = message
                    .get("usage")
                    .filter(|u| u.is_object())
                    .ok_or_else(|| ai::unported("message_start without usage"))?;
                let field = |k: &str| usage_field(usage, k).map(|v| v.unwrap_or(0.0));
                let input = field("input_tokens").map_err(unported)?;
                let output = field("output_tokens").map_err(unported)?;
                let read = field("cache_read_input_tokens").map_err(unported)?;
                let write = field("cache_creation_input_tokens").map_err(unported)?;
                let long = usage_field(
                    usage.get("cache_creation").unwrap_or(&Value::Null),
                    "ephemeral_1h_input_tokens",
                )
                .map_err(unported)?
                .unwrap_or(0.0);
                let u = &mut self.message["usage"];
                u["input"] = js::number(input);
                u["output"] = js::number(output);
                u["cacheRead"] = js::number(read);
                u["cacheWrite"] = js::number(write);
                u["cacheWrite1h"] = js::number(long);
                self.update_cost();
            }
            "content_block_start" => {
                let block = event
                    .get("content_block")
                    .filter(|b| b.is_object())
                    .ok_or_else(|| ai::unported("content_block_start without a block"))?;
                let index = event["index"].as_i64().unwrap_or(-1);
                match str_of(block, "type") {
                    "fallback" => {
                        if !self.blocks().is_empty() {
                            return Err(
                                "Anthropic performed an unsupported mid-output model fallback"
                                    .into(),
                            );
                        }
                    }
                    "text" => {
                        let text = block
                            .get("text")
                            .filter(|t| !t.is_null())
                            .cloned()
                            .unwrap_or(json!(""));
                        self.push_block(index, json!({"type": "text", "text": text}), None, "text");
                    }
                    "thinking" => {
                        let thinking = block
                            .get("thinking")
                            .filter(|t| !t.is_null())
                            .cloned()
                            .unwrap_or(json!(""));
                        let signature = block
                            .get("signature")
                            .filter(|t| !t.is_null())
                            .cloned()
                            .unwrap_or(json!(""));
                        self.push_block(index, json!({"type": "thinking", "thinking": thinking, "thinkingSignature": signature}), None, "thinking");
                    }
                    "redacted_thinking" => {
                        let data = block
                            .get("data")
                            .cloned()
                            .ok_or_else(|| ai::unported("redacted thinking without data"))?;
                        self.push_block(index, json!({"type": "thinking", "thinking": "[Reasoning redacted]", "thinkingSignature": data, "redacted": true}), None, "thinking");
                    }
                    "tool_use" => {
                        let name = str_of(block, "name");
                        let name = if self.oauth {
                            from_claude_code_name(name, &self.tools)
                        } else {
                            name.to_string()
                        };
                        let input = match block.get("input") {
                            None | Some(Value::Null) => json!({}),
                            Some(i) => i.clone(),
                        };
                        let call = json!({"type": "toolCall", "id": block["id"], "name": name, "arguments": input});
                        self.push_block(index, call, Some(String::new()), "toolcall");
                    }
                    _ => {}
                }
            }
            "content_block_delta" => {
                let Some(at) = self.open_block(event) else {
                    return Ok(());
                };
                let content_index = self.open[at].content_index;
                let kind = str_of(&self.blocks()[content_index], "type").to_string();
                let delta = event
                    .get("delta")
                    .filter(|d| d.is_object())
                    .ok_or_else(|| ai::unported("content_block_delta without a delta"))?;
                let text_of = |k: &str| delta.get(k).and_then(Value::as_str).map(String::from);
                match (str_of(delta, "type"), kind.as_str()) {
                    ("text_delta", "text") | ("thinking_delta", "thinking") => {
                        let key = if kind == "text" { "text" } else { "thinking" };
                        let text =
                            text_of(key).ok_or_else(|| ai::unported("delta without text"))?;
                        append(&mut self.blocks()[content_index], key, &text);
                        self.events.push(json!({"type": format!("{kind}_delta"), "contentIndex": content_index, "delta": text}));
                    }
                    ("input_json_delta", "toolCall") => {
                        let part = text_of("partial_json")
                            .ok_or_else(|| ai::unported("input_json_delta without partial_json"))?;
                        if let Some(args) = self.open[at].arguments.as_mut() {
                            args.push_str(&part);
                        }
                        self.events.push(json!({"type": "toolcall_delta", "contentIndex": content_index, "delta": part}));
                    }
                    ("signature_delta", "thinking") => {
                        let signature = text_of("signature")
                            .ok_or_else(|| ai::unported("signature_delta without signature"))?;
                        append(
                            &mut self.blocks()[content_index],
                            "thinkingSignature",
                            &signature,
                        );
                    }
                    _ => {}
                }
            }
            "content_block_stop" => {
                let Some(at) = self.open_block(event) else {
                    return Ok(());
                };
                let open = self.open.remove(at);
                let index = open.content_index;
                let block = self.blocks()[index].clone();
                match str_of(&block, "type") {
                    "text" => self.events.push(json!({"type": "text_end", "contentIndex": index, "content": block["text"]})),
                    "thinking" => self.events.push(json!({"type": "thinking_end", "contentIndex": index, "content": block["thinking"]})),
                    _ => {
                        let parsed = ai::parse_tool_call_arguments(open.arguments.as_deref().unwrap_or("")).map_err(unported)?;
                        let target = self.blocks()[index].as_object_mut().expect("tool call block");
                        target.extend(parsed);
                        let call = self.blocks()[index].clone();
                        self.events.push(json!({"type": "toolcall_end", "contentIndex": index, "toolCall": call}));
                    }
                }
            }
            "message_delta" => {
                if !event["delta"].is_object() {
                    return Err(ai::unported("message_delta without a delta"));
                }
                if let Some(reason) = event["delta"].get("stop_reason").filter(|r| is_truthy(r)) {
                    let reason = reason.as_str().ok_or_else(|| ai::unported("stop reason"))?;
                    self.message.insert("rawStopReason".into(), json!(reason));
                    let (stop, error) = map_stop_reason(reason, &event["delta"]["stop_details"])?;
                    self.message.insert("stopReason".into(), json!(stop));
                    if let Some(error) = error {
                        self.message.insert("errorMessage".into(), json!(error));
                    }
                }
                if let Some(usage) = event.get("usage").filter(|u| is_truthy(u)) {
                    let pairs = [
                        ("input_tokens", "input"),
                        ("output_tokens", "output"),
                        ("cache_read_input_tokens", "cacheRead"),
                        ("cache_creation_input_tokens", "cacheWrite"),
                    ];
                    for (from, to) in pairs {
                        if let Some(v) = usage_field(usage, from).map_err(unported)? {
                            self.message["usage"][to] = js::number(v);
                        }
                    }
                    let nested = |a: &str, b: &str| {
                        usage_field(usage.get(a).unwrap_or(&Value::Null), b).map_err(unported)
                    };
                    if let Some(v) = nested("cache_creation", "ephemeral_1h_input_tokens")? {
                        self.message["usage"]["cacheWrite1h"] = js::number(v);
                    }
                    if let Some(v) = nested("output_tokens_details", "thinking_tokens")? {
                        self.message["usage"]["reasoning"] = js::number(v);
                    }
                }
                self.update_cost();
            }
            "message_stop" => self.saw_stop = true,
            _ => {}
        }
        Ok(())
    }

    /// The end of the event stream: its checks; returns the final message.
    pub fn finish(&mut self, duration_ms: u64) -> Value {
        if self.saw_start && !self.saw_stop {
            return self.failed(
                duration_ms,
                "Anthropic stream ended before message_stop".into(),
            );
        }
        let stop = self.message["stopReason"]
            .as_str()
            .unwrap_or("")
            .to_string();
        match stop.as_str() {
            "pending" => self.failed(
                duration_ms,
                "Anthropic stream ended without a stop reason".into(),
            ),
            "error" | "aborted" => {
                let error = self
                    .message
                    .get("errorMessage")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let error = if error.is_empty() {
                    "An unknown error occurred"
                } else {
                    error
                }
                .to_string();
                self.failed(duration_ms, error)
            }
            _ => self.done(duration_ms),
        }
    }

    /// The `catch` of `stream()`.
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

fn append(block: &mut Value, key: &str, text: &str) {
    let mut s = str_of(block, key).to_string();
    s.push_str(text);
    block[key] = json!(s);
}

/// `mapStopReason`: `(stopReason, errorMessage)`, `Err` for an unknown reason.
fn map_stop_reason(
    reason: &str,
    details: &Value,
) -> Result<(&'static str, Option<String>), String> {
    Ok(match reason {
        "end_turn" | "pause_turn" | "stop_sequence" => ("stop", None),
        "max_tokens" => ("length", None),
        "tool_use" => ("toolUse", None),
        "refusal" => {
            let explanation = details.get("explanation").filter(|e| is_truthy(e));
            let message = match explanation {
                Some(Value::String(s)) => s.clone(),
                Some(other) => stringify(other),
                None => "The model refused to complete the request".into(),
            };
            ("error", Some(message))
        }
        "sensitive" => ("error", Some("Provider stopped with: sensitive".into())),
        other => return Err(format!("Unhandled stop reason: {other}")),
    })
}

/// The SDK's error for a non-2xx response: `APIError.makeMessage(status, errJSON, errText)`.
pub fn status_error_message(status: u16, text: &str) -> String {
    // safeJSON; a body serde cannot read (lone surrogates) counts as text.
    match serde_json::from_str::<Value>(text) {
        Ok(json) if is_truthy(&json) || json.is_object() || json.is_array() => {
            ai::make_message(Some(status), Some(&json), None)
        }
        _ => ai::make_message(Some(status), None, Some(text)),
    }
}

/// `STRICT_TOOL_LIMIT_ERROR_MESSAGES`.
fn is_strict_tool_limit_error(message: &str) -> bool {
    [
        "The compiled grammar is too large",
        "Too many strict tools (",
        "Schemas contains too many parameters with union types (",
    ]
    .iter()
    .any(|m| message.contains(m))
}

/// One SSE event of the response: `Ok(())` to go on, `Err` the message that ends it.
fn sse_event(state: &mut StreamState, sse: SseEvent) -> Result<(), String> {
    if sse.event.as_deref() == Some("error") {
        return Err(sse.data);
    }
    let name = sse.event.unwrap_or_default();
    if !MESSAGE_EVENTS.contains(&name.as_str()) {
        return Ok(());
    }
    // parseJsonWithRepair
    let parsed = match js_json::parse(&sse.data) {
        Err(js_json::ParseError::Message(first)) => {
            let repaired = ai::repair_json(&sse.data);
            if repaired == sse.data {
                Err(js_json::ParseError::Message(first))
            } else {
                js_json::parse(&repaired)
            }
        }
        other => other,
    };
    let event = match parsed {
        Ok(v) => v,
        Err(js_json::ParseError::Message(m)) => {
            return Err(format!(
                "Could not parse Anthropic SSE event {name}: {m}; data={}; raw={}",
                sse.data,
                sse.raw.join("\\n")
            ));
        }
        Err(js_json::ParseError::Unsupported) => return Err(ai::unported("SSE event JSON")),
    };
    if !event.is_object() {
        return Err(ai::unported("SSE event that is not an object"));
    }
    state.event(&event)
}

/// Message threads of the session (`threadState` for its session id): where the next request
/// can continue, or off after the endpoint rejected threads.
#[derive(Debug, Default)]
pub struct Threads {
    entry: Option<ThreadEntry>,
    off: bool,
}

#[derive(Debug)]
struct ThreadEntry {
    /// Messages in the last full request plus the converted reply.
    prefix_count: usize,
    /// [`thread_prefix`] of those messages.
    prefix: String,
    reply_id: Value,
}

/// `NEW_THREAD_ERRORS`: rejections of a `continue` that a new thread fixes.
const NEW_THREAD_ERRORS: [&str; 4] = [
    "thread_not_found",
    "thread_already_continued",
    "thread_continue_in_flight",
    "thread_fingerprint_mismatch",
];

/// `hashThreadPrefix` before the hash: the settings a `continue` keeps and the messages, with
/// cache markers dropped and string content as one text block. Compared as text, not hashed.
fn thread_prefix(model: &Model, request: &Request, messages: &[Value]) -> String {
    fn normalize(value: &Value) -> Value {
        match value {
            Value::Array(items) => Value::Array(items.iter().map(normalize).collect()),
            Value::Object(map) => Value::Object(
                map.iter()
                    .filter(|(k, _)| *k != "cache_control")
                    .map(|(k, v)| match v {
                        Value::String(text) if k == "content" => {
                            (k.clone(), json!([{"type": "text", "text": text}]))
                        }
                        v => (k.clone(), normalize(v)),
                    })
                    .collect(),
            ),
            v => v.clone(),
        }
    }
    let field = |k: &str| request.body.get(k).cloned().unwrap_or(Value::Null);
    let settings = json!([
        model.provider,
        model.base_url,
        field("model"),
        field("system"),
        field("tools"),
        field("thinking"),
        field("output_config"),
        field("tool_choice"),
        request.betas,
        field("fallbacks"),
    ]);
    let conversation = Value::Array(messages.iter().map(normalize).collect());
    stringify(&settings) + &stringify(&conversation)
}

/// The full request as a new thread (`createThreadRequest`).
fn create_thread(body: &Value) -> Value {
    let mut body = body.clone();
    body["thread"] = json!({"type": "create"});
    body
}

impl Threads {
    /// `prepareThreadRequest`: the body to send, `None` when threads are off. A request that
    /// extends the last reply unchanged continues it with only the new messages.
    fn prepare(&mut self, model: &Model, request: &Request) -> Option<Value> {
        if self.off {
            return None;
        }
        let messages = array_of(&request.body, "messages");
        let Some(entry) = self.entry.take_if(|e| {
            messages.len() > e.prefix_count
                && thread_prefix(model, request, &messages[..e.prefix_count]) == e.prefix
        }) else {
            return Some(create_thread(&request.body));
        };
        let mut body = request.body.as_object().cloned().unwrap_or_default();
        body.shift_remove("system");
        body.shift_remove("tools");
        body.insert(
            "messages".into(),
            Value::Array(messages[entry.prefix_count..].to_vec()),
        );
        body.insert(
            "thread".into(),
            json!({"type": "continue", "previous_message_id": entry.reply_id}),
        );
        Some(Value::Object(body))
    }

    /// `recordThreadReply`: the next request can continue after `reply`, the clean answer to the
    /// thread request whose full request was `request`.
    fn record(&mut self, model: &Model, request: &Request, reply: &Value, oauth: bool) {
        let Some(id) = reply
            .get("responseId")
            .filter(|_| reply.get("responseModel").is_none())
        else {
            return;
        };
        let converted = ai::transform_messages(std::slice::from_ref(reply), model)
            .and_then(|t| convert_messages(&t, oauth, None, None, None));
        let Ok((converted, _)) = converted else {
            self.entry = None;
            return;
        };
        let mut prefix = array_of(&request.body, "messages").to_vec();
        prefix.extend(converted.into_iter().filter(|m| m["role"] == "assistant"));
        self.entry = Some(ThreadEntry {
            prefix_count: prefix.len(),
            prefix: thread_prefix(model, request, &prefix),
            reply_id: id.clone(),
        });
    }
}

/// Whether a rejected thread request is resent (`sendThreadRequest`): `Some(true)` as a new
/// thread, `Some(false)` without `thread`, with the diagnostic reason.
fn thread_rejection(status: u16, text: &str, message: &str) -> Option<(bool, String)> {
    let body = serde_json::from_str::<Value>(text).ok();
    let code = body
        .as_ref()
        .and_then(|b| b["error"]["details"]["error_code"].as_str());
    let new_thread = code.is_some_and(|c| NEW_THREAD_ERRORS.contains(&c));
    let unsupported = code == Some("thread_unsupported_request")
        || (code.is_none() && status == 400 && message.contains("thread"));
    (new_thread || unsupported).then(|| (new_thread, code.map_or(status.to_string(), String::from)))
}

/// One POST of `body`, on `conn` or a new connection: the response, or the message that ends
/// the reply.
async fn post(
    conn: Option<http::Conn>,
    route: &http::Route,
    headers: &[(&str, &str)],
    body: &Value,
) -> Result<http::Response, String> {
    let conn = match conn {
        Some(conn) => conn,
        None => route
            .connect()
            .await
            .map_err(|e| ai::connection_error_message(&e))?,
    };
    conn.post("/v1/messages?beta=true", headers, stringify(body))
        .await
        .map_err(|_| "Connection error.".into())
}

/// Connects, posts the request (in a thread when `threads` is given and the model uses them) and
/// reads the response stream into the assistant message (see `ai::stream` for `on_step`).
pub async fn stream(
    model: &Model,
    auth: &RequestAuth,
    request: &Request,
    tools: Vec<Value>,
    route: &http::Route,
    threads: Option<&mut Threads>,
    on_step: &mut dyn FnMut(Step),
) -> Response {
    let started = std::time::Instant::now();
    let elapsed = || started.elapsed().as_millis() as u64;
    let oauth = is_oauth(auth);
    let mut state = StreamState::new(model, oauth, tools, ai::now_ms());
    if let Some(level) = &request.provider_thinking_level {
        state
            .message
            .insert("providerThinkingLevel".into(), json!(level));
    }
    let mut threads = threads.filter(|_| request.threads);
    let mut unsent = None;
    let mut thread = false;
    let message = match route.connect().await {
        Err(error) => {
            if let http::Error::Unworded(why) = &error {
                unsent = Some(format!("connecting ({why})"));
            }
            state.failed(elapsed(), ai::connection_error_message(&error))
        }
        Ok(conn) => {
            on_step(Step::Sending);
            let headers = headers(auth, &request.betas);
            let refs: Vec<(&str, &str)> = headers
                .iter()
                .map(|(n, v)| (n.as_str(), v.as_str()))
                .collect();
            let prepared = threads
                .as_deref_mut()
                .and_then(|t| t.prepare(model, request));
            thread = prepared.is_some();
            let body = prepared.as_ref().unwrap_or(&request.body);
            let mut reply = post(Some(conn), route, &refs, body).await.map(Ok);
            if thread
                && let Ok(Ok(response)) = &mut reply
                && !(200..300).contains(&response.status)
            {
                let status = response.status;
                let text = response.text().await.unwrap_or_default();
                let message = status_error_message(status, &text);
                reply = Ok(Err((status, text.clone())));
                if let Some((new_thread, reason)) = thread_rejection(status, &text, &message) {
                    // Recorded before the resend, so a failed resend keeps it.
                    let diagnostics = state
                        .message
                        .entry("diagnostics")
                        .or_insert_with(|| json!([]));
                    if let Value::Array(list) = diagnostics {
                        list.push(json!({
                            "type": "anthropic_thread_fallback",
                            "timestamp": ai::now_ms(),
                            "error": {"message": message},
                            "details": {"reason": reason},
                        }));
                    }
                    thread = new_thread;
                    let body = if new_thread {
                        create_thread(&request.body)
                    } else {
                        request.body.clone()
                    };
                    reply = post(None, route, &refs, &body).await.map(Ok);
                    if !new_thread
                        && let (Ok(Ok(response)), Some(t)) = (&reply, threads.as_deref_mut())
                        && (200..300).contains(&response.status)
                    {
                        t.off = true;
                    }
                }
            }
            match reply {
                Err(message) => state.failed(elapsed(), message),
                Ok(Err((status, text))) => {
                    status_failure(&mut state, request, status, &text, &elapsed)
                }
                Ok(Ok(response)) => {
                    read_stream(&mut state, request, response, on_step, &elapsed).await
                }
            }
        }
    };
    if thread
        && !matches!(str_of(&message, "stopReason"), "error" | "aborted")
        && let Some(t) = threads
    {
        t.record(model, request, &message, oauth);
    }
    on_step(Step::Read(state.progress()));
    Response {
        message,
        started: state.started,
        unsent,
    }
}

/// The reply to an error status (`APIError`), or its strict-tool-limit resend, not ported.
fn status_failure(
    state: &mut StreamState<'_>,
    request: &Request,
    status: u16,
    text: &str,
    elapsed: &dyn Fn() -> u64,
) -> Value {
    let message = status_error_message(status, text);
    let invalid_request = js_json::parse(text)
        .ok()
        .is_some_and(|j| j["error"]["type"] == "invalid_request_error");
    if status == 400
        && request.has_preferred_strict_tools
        && invalid_request
        && is_strict_tool_limit_error(&message)
    {
        return state.failed(elapsed(), ai::unported("the strict-tool-limit resend"));
    }
    state.failed(elapsed(), message)
}

async fn read_stream(
    state: &mut StreamState<'_>,
    request: &Request,
    mut response: http::Response,
    on_step: &mut dyn FnMut(Step),
    elapsed: &dyn Fn() -> u64,
) -> Value {
    if !(200..300).contains(&response.status) {
        let text = response.text().await.unwrap_or_default();
        return status_failure(state, request, response.status, &text, elapsed);
    }
    state.start();
    let mut decoder = SseDecoder::default();
    let mut wait = false;
    loop {
        let Ok(read) = response.lines(wait).await else {
            return state.failed(elapsed(), "terminated: other side closed".into());
        };
        let mut events: Vec<SseEvent> = read.lines.iter().filter_map(|l| decoder.line(l)).collect();
        if read.ended {
            events.extend(decoder.flush());
        }
        for sse in events {
            if let Err(message) = sse_event(state, sse) {
                return state.failed(elapsed(), message);
            }
        }
        if read.ended {
            return state.finish(elapsed());
        }
        on_step(Step::Read(state.progress()));
        wait = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(id: &str) -> Model {
        let raw: Value = serde_json::from_str(include_str!(
            "../../../../../packages/ai/src/providers/data/anthropic.json"
        ))
        .unwrap();
        let raw = raw["anthropic-messages"][format!("chat:{id}")].clone();
        let mut m = super::super::config::models::builtin_models()
            .into_iter()
            .find(|m| m.provider == "anthropic" && m.id == id)
            .unwrap();
        assert_eq!(m.raw["id"], raw["id"]);
        m.base_url = "http://127.0.0.1:9".into();
        m.raw["baseUrl"] = json!("http://127.0.0.1:9");
        m
    }

    fn key(k: &str) -> RequestAuth {
        RequestAuth {
            api_key: Some(k.into()),
            headers: vec![],
        }
    }

    fn events(state: &mut StreamState, text: &str) -> Result<(), String> {
        let mut d = SseDecoder::default();
        for line in text.lines() {
            if let Some(e) = d.line(line) {
                sse_event(state, e)?;
            }
        }
        if let Some(e) = d.flush() {
            sse_event(state, e)?;
        }
        Ok(())
    }

    const START: &str = "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_1\",\"model\":\"claude-sonnet-4-5\",\"usage\":{\"input_tokens\":100,\"cache_creation_input_tokens\":10,\"cache_read_input_tokens\":20,\"output_tokens\":1}}}\n\nevent: ping\ndata: {\"type\":\"ping\"}\n\n";
    const STOP: &str = "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":5}}\n\nevent: message_stop\ndata: {\"type\":\"message_stop\"}\n\n";

    #[test]
    fn checks_models() {
        assert!(check_model(&model("claude-sonnet-4-5")).is_ok());
        assert!(
            check_model(&model("claude-opus-4-6"))
                .unwrap()
                .force_adaptive_thinking
        );
        let opus = check_model(&model("claude-opus-5-5")).unwrap();
        assert!(opus.mid_convo_effort && opus.mid_convo_system && opus.mid_convo_tool_changes);
        assert!(!opus.message_threads);
        // Fallback models are not ported.
        assert!(check_model(&model("claude-fable-5")).is_err());
        let mut m = model("claude-sonnet-4-5");
        m.base_url = "https://api.anthropic.com".into();
        assert!(check_model(&m).unwrap().message_threads);
    }

    #[test]
    fn thinking_and_betas() {
        let m = model("claude-sonnet-4-5");
        let c = check_model(&m).unwrap();
        let user = [json!({"role": "user", "content": "hi", "timestamp": 1})];
        let r = build_request(&m, &c, &user, "high", &key("k"), false).unwrap();
        assert_eq!(
            r.body["thinking"],
            json!({"type": "enabled", "budget_tokens": 16384, "display": "summarized"})
        );
        assert_eq!(r.betas, ["interleaved-thinking-2025-05-14"]);
        assert_eq!(
            r.body["messages"][0]["content"],
            json!([{"type": "text", "text": "hi", "cache_control": {"type": "ephemeral"}}])
        );
        let r = build_request(&m, &c, &user, "off", &key("k"), false).unwrap();
        assert_eq!(r.body["thinking"], json!({"type": "disabled"}));
        assert!(r.betas.is_empty());
        let m = model("claude-opus-4-6");
        let c = check_model(&m).unwrap();
        let r = build_request(&m, &c, &user, "minimal", &key("sk-ant-oat01-x"), false).unwrap();
        assert_eq!(r.body["output_config"], json!({"effort": "low"}));
        assert_eq!(r.betas, ["claude-code-20250219", "oauth-2025-04-20"]);
        assert_eq!(
            r.body["system"][0]["text"],
            "You are Claude Code, Anthropic's official CLI for Claude."
        );
        let h = headers(&key("sk-ant-oat01-x"), &r.betas);
        assert!(h.contains(&("authorization".into(), "Bearer sk-ant-oat01-x".into())));
        assert!(h.contains(&("x-app".into(), "cli".into())));
        assert!(!h.iter().any(|(n, _)| n == "x-api-key"));
        let bearer = RequestAuth {
            api_key: None,
            headers: vec![("Authorization".into(), "Bearer t".into())],
        };
        let h = headers(&bearer, &[]);
        assert!(
            h.contains(&("authorization".into(), "Bearer t".into()))
                && !h.iter().any(|(n, _)| n == "anthropic-beta")
        );
    }

    #[test]
    fn strict_schemas() {
        let s = json!({"type": "object", "required": ["path"], "properties": {"path": {"type": "string"}, "limit": {"type": "number", "description": "d"}}});
        assert_eq!(
            stringify(&make_strict(&s, true).unwrap()),
            r#"{"type":"object","required":["path","limit"],"properties":{"path":{"type":"string"},"limit":{"anyOf":[{"type":"number","description":"d"},{"type":"null"}]}},"additionalProperties":false}"#
        );
        assert!(
            make_strict(
                &json!({"type": "object", "properties": {"n": {"type": "number", "minimum": 1}}}),
                true
            )
            .is_err()
        );
        assert!(
            make_strict(
                &json!({"type": "object", "properties": {"n": {"type": "number", "minimum": 1}}}),
                false
            )
            .is_ok()
        );
        assert!(
            make_strict(
                &json!({"type": "array", "minItems": 1, "items": {"type": "string"}}),
                true
            )
            .is_err()
        );
    }

    #[test]
    fn effort_markers_and_inline_tool_changes() {
        let m = model("claude-opus-5-5");
        let c = check_model(&m).unwrap();
        let tool = |name: &str| json!({"name": name, "description": "D", "parameters": {"type": "object", "properties": {}}});
        let transcript = [
            json!({"role": "system", "content": "P", "timestamp": 0, "toolsAdded": [tool("read")]}),
            json!({"role": "user", "content": "go", "timestamp": 1}),
            json!({"role": "assistant", "api": "anthropic-messages", "provider": "anthropic", "model": "claude-opus-5-5",
                "stopReason": "toolUse", "timestamp": 2, "providerThinkingLevel": "high",
                "content": [{"type": "toolCall", "id": "t1", "name": "read", "arguments": {}}]}),
            json!({"role": "toolResult", "toolCallId": "t1", "toolName": "read", "content": [{"type": "text", "text": "x"}], "isError": false, "timestamp": 3}),
            json!({"role": "system", "content": "", "sections": {"cwd": "new", "gone": null}, "timestamp": 4,
                "toolsAdded": [tool("ls")], "toolsRemoved": [{"name": "read"}]}),
        ];
        let r = build_request(&m, &c, &transcript, "medium", &key("k"), false).unwrap();
        let roles: Vec<&str> = array_of(&r.body, "messages").iter().map(role).collect();
        assert_eq!(
            roles,
            ["user", "system", "assistant", "user", "system", "system"]
        );
        let msgs = &r.body["messages"];
        assert_eq!(
            msgs[1],
            json!({"role": "system", "content": [], "output_config": {"effort": "high"}})
        );
        assert_eq!(
            msgs[5],
            json!({"role": "system", "content": [], "output_config": {"effort": "medium"}})
        );
        // The tool result is no longer last, so the cache marker moves to the later system message.
        assert!(msgs[3]["content"][0].get("cache_control").is_none());
        assert_eq!(
            stringify(&msgs[4]["content"]),
            r#"[{"type":"text","text":"Updated system prompt section \"cwd\":\n\nnew\n\nRemoved system prompt section \"gone\"."},{"type":"tool_removal","tool":{"type":"tool_reference","name":"read"}},{"type":"tool_addition","tool":{"type":"tool_definition","definition":{"name":"ls","description":"D","eager_input_streaming":true,"input_schema":{"type":"object","properties":{},"required":[]}}},"cache_control":{"type":"ephemeral"}}]"#
        );
        let tools: Vec<&str> = array_of(&r.body, "tools")
            .iter()
            .map(|t| str_of(t, "name"))
            .collect();
        assert_eq!(tools, ["read", "__pi_deferred_placeholder__"]);
        assert_eq!(r.body["output_config"], json!({"effort": "low"}));
        assert_eq!(
            r.body["thinking"]["block_binding"],
            json!({"prefix_mismatch_behavior": "drop_block"})
        );
        assert_eq!(
            r.betas,
            [
                "mid-conversation-output-config-2026-07-01",
                "thinking-binding-controls-2026-08-01",
                "inline-tools-2026-09-15"
            ]
        );
        assert_eq!(r.provider_thinking_level.as_deref(), Some("medium"));
    }

    #[test]
    fn threads_continue_only_an_unchanged_prefix() {
        let m = model("claude-sonnet-4-5");
        let c = Compat {
            message_threads: true,
            ..check_model(&m).unwrap()
        };
        let system = |text: &str| json!({"role": "system", "content": text, "timestamp": 0});
        let user = |text: &str| json!({"role": "user", "content": text, "timestamp": 1});
        let reply = json!({"role": "assistant", "api": "anthropic-messages", "provider": "anthropic", "model": "claude-sonnet-4-5",
            "stopReason": "stop", "timestamp": 2, "responseId": "msg_1", "content": [{"type": "text", "text": "ok"}]});
        let build = |t: &[Value]| build_request(&m, &c, t, "off", &key("k"), false).unwrap();
        let mut threads = Threads::default();
        let first = build(&[system("P"), user("hi")]);
        assert_eq!(first.betas, ["message-threads-2026-08-12"]);
        let sent = threads.prepare(&m, &first).unwrap();
        assert_eq!(sent["thread"], json!({"type": "create"}));
        assert!(sent.get("system").is_some());
        threads.record(&m, &first, &reply, false);

        // "hi" went out as a block with a cache marker and comes back as a string: still the same prefix.
        let next = build(&[system("P"), user("hi"), reply.clone(), user("again")]);
        let sent = threads.prepare(&m, &next).unwrap();
        assert_eq!(
            sent["thread"],
            json!({"type": "continue", "previous_message_id": "msg_1"})
        );
        assert!(sent.get("system").is_none() && sent.get("tools").is_none());
        assert_eq!(array_of(&sent, "messages").len(), 1);
        // Each reply is continued once.
        assert_eq!(
            threads.prepare(&m, &next).unwrap()["thread"]["type"],
            "create"
        );

        threads.record(&m, &first, &reply, false);
        let changed = build(&[system("Q"), user("hi"), reply.clone(), user("again")]);
        assert_eq!(
            threads.prepare(&m, &changed).unwrap()["thread"]["type"],
            "create"
        );

        threads.off = true;
        assert!(threads.prepare(&m, &next).is_none());
    }

    #[test]
    fn thread_rejections() {
        let body = |code: &str| {
            format!(
                r#"{{"type":"error","error":{{"type":"invalid_request_error","message":"m","details":{{"error_code":"{code}"}}}}}}"#
            )
        };
        let check = |status, text: &str| {
            thread_rejection(status, text, &status_error_message(status, text))
        };
        assert_eq!(
            check(400, &body("thread_not_found")),
            Some((true, "thread_not_found".into()))
        );
        assert_eq!(
            check(400, &body("thread_unsupported_request")),
            Some((false, "thread_unsupported_request".into()))
        );
        assert_eq!(check(400, &body("prompt_too_long")), None);
        let unknown = r#"{"type":"error","error":{"type":"invalid_request_error","message":"thread: Extra inputs are not permitted"}}"#;
        assert_eq!(check(400, unknown), Some((false, "400".into())));
        assert_eq!(check(500, unknown), None);
    }

    #[test]
    fn replays_history_blocks() {
        let m = model("claude-sonnet-4-5");
        let c = check_model(&m).unwrap();
        let assistant = json!({"role": "assistant", "api": "anthropic-messages", "provider": "anthropic", "model": "claude-sonnet-4-5", "stopReason": "toolUse", "timestamp": 2,
            "content": [
                {"type": "thinking", "thinking": "[Reasoning redacted]", "thinkingSignature": "opaque", "redacted": true},
                {"type": "thinking", "thinking": "unsigned", "thinkingSignature": ""},
                {"type": "thinking", "thinking": "signed", "thinkingSignature": "sig"},
                {"type": "toolCall", "id": "t1", "name": "read", "arguments": {"path": "a"}}]});
        let result = json!({"role": "toolResult", "toolCallId": "t1", "toolName": "read", "content": [{"type": "text", "text": "x"}], "isError": false, "timestamp": 3});
        let transcript = [
            json!({"role": "user", "content": "go", "timestamp": 1}),
            assistant,
            result,
        ];
        let r = build_request(&m, &c, &transcript, "off", &key("k"), false).unwrap();
        let msgs = &r.body["messages"];
        assert_eq!(msgs[0]["content"], "go");
        assert_eq!(
            stringify(&msgs[1]["content"]),
            r#"[{"type":"redacted_thinking","data":"opaque"},{"type":"text","text":"unsigned"},{"type":"thinking","thinking":"signed","signature":"sig"},{"type":"tool_use","id":"t1","name":"read","input":{"path":"a"}}]"#
        );
        assert_eq!(
            stringify(&msgs[2]["content"]),
            r#"[{"type":"tool_result","tool_use_id":"t1","content":"x","is_error":false,"cache_control":{"type":"ephemeral"}}]"#
        );
    }

    #[test]
    fn parses_streams() {
        let m = model("claude-sonnet-4-5");
        let mut s = StreamState::new(&m, false, vec![], 0);
        s.start();
        let text = format!(
            "{START}event: content_block_start\ndata: {{\"type\":\"content_block_start\",\"index\":0,\"content_block\":{{\"type\":\"redacted_thinking\",\"data\":\"opaque\"}}}}\n\n\
             event: content_block_stop\ndata: {{\"type\":\"content_block_stop\",\"index\":0}}\n\n\
             event: content_block_start\ndata: {{\"type\":\"content_block_start\",\"index\":1,\"content_block\":{{\"type\":\"thinking\",\"thinking\":\"\"}}}}\n\n\
             event: content_block_delta\ndata: {{\"type\":\"content_block_delta\",\"index\":1,\"delta\":{{\"type\":\"thinking_delta\",\"thinking\":\"t\"}}}}\n\n\
             event: content_block_stop\ndata: {{\"type\":\"content_block_stop\",\"index\":1}}\n\n\
             event: content_block_start\ndata: {{\"type\":\"content_block_start\",\"index\":2,\"content_block\":{{\"type\":\"tool_use\",\"id\":\"t\",\"name\":\"read\",\"input\":{{}}}}}}\n\n\
             event: content_block_delta\ndata: {{\"type\":\"content_block_delta\",\"index\":2,\"delta\":{{\"type\":\"input_json_delta\",\"partial_json\":\"\"}}}}\n\n\
             event: content_block_delta\ndata: {{\"type\":\"content_block_delta\",\"index\":2,\"delta\":{{\"type\":\"input_json_delta\",\"partial_json\":\"{{\\\"pa\"}}}}\n\n\
             event: content_block_delta\ndata: {{\"type\":\"content_block_delta\",\"index\":2,\"delta\":{{\"type\":\"input_json_delta\",\"partial_json\":\"th\\\": 1}}\"}}}}\n\n\
             event: content_block_stop\ndata: {{\"type\":\"content_block_stop\",\"index\":2}}\n\n\
             event: content_block_delta\ndata: {{\"type\":\"content_block_delta\",\"index\":9,\"delta\":{{\"type\":\"text_delta\",\"text\":\"lost\"}}}}\n\n{STOP}"
        );
        events(&mut s, &text).unwrap();
        let p = s.progress();
        let start = p.start.unwrap();
        assert_eq!(
            (start["content"].clone(), start["responseId"].clone()),
            (json!([]), json!("msg_1"))
        );
        assert_eq!(start["usage"]["output"], 1);
        let done = s.finish(0);
        assert_eq!(done["stopReason"], "stop");
        assert_eq!(
            stringify(&done["content"]),
            r#"[{"type":"thinking","thinking":"[Reasoning redacted]","thinkingSignature":"opaque","redacted":true},{"type":"thinking","thinking":"t","thinkingSignature":""},{"type":"toolCall","id":"t","name":"read","arguments":{"path":1}}]"#
        );
        assert_eq!(done["usage"]["totalTokens"], 135);
        // The unsigned thinking block goes back as text.
        assert_eq!(
            p.events
                .iter()
                .filter(|e| e["type"] == "toolcall_delta")
                .count(),
            3
        );
    }

    #[test]
    fn stream_failures() {
        let m = model("claude-sonnet-4-5");
        let mut s = StreamState::new(&m, false, vec![], 0);
        s.start();
        events(&mut s, START).unwrap();
        assert_eq!(
            s.finish(0)["errorMessage"],
            "Anthropic stream ended before message_stop"
        );
        let mut s = StreamState::new(&m, false, vec![], 0);
        s.start();
        events(
            &mut s,
            "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{}}\n\n",
        )
        .unwrap();
        assert_eq!(
            s.finish(0)["errorMessage"],
            "Anthropic stream ended without a stop reason"
        );
        let mut s = StreamState::new(&m, false, vec![], 0);
        let e = events(
            &mut s,
            "event: error\ndata: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"Overloaded\"}}\n\n",
        );
        assert_eq!(
            e,
            Err(
                r#"{"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#
                    .into()
            )
        );
        let e = events(
            &mut s,
            "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"weird\"}}\n\n",
        );
        assert_eq!(e, Err("Unhandled stop reason: weird".into()));
        let mut r = StreamState::new(&m, false, vec![], 0);
        r.start();
        let refusal = format!(
            "{START}event: message_delta\ndata: {{\"type\":\"message_delta\",\"delta\":{{\"stop_reason\":\"refusal\",\"stop_details\":{{\"explanation\":\"nope\"}}}}}}\n\n{}",
            "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n"
        );
        events(&mut r, &refusal).unwrap();
        let done = r.finish(0);
        assert_eq!(
            (
                done["stopReason"].as_str(),
                done["errorMessage"].as_str(),
                done["rawStopReason"].as_str()
            ),
            (Some("error"), Some("nope"), Some("refusal"))
        );
        let e = events(&mut s, "event: content_block_start\ndata: {nope\n\n");
        assert!(
            e.unwrap_err()
                .starts_with("Could not parse Anthropic SSE event content_block_start: ")
        );
        assert_eq!(
            status_error_message(
                529,
                r#"{"type":"error","error":{"type":"overloaded_error","message":"m"},"request_id":"r"}"#
            ),
            r#"529 {"type":"error","error":{"type":"overloaded_error","message":"m"},"request_id":"r"}"#
        );
        assert_eq!(status_error_message(500, ""), "500 status code (no body)");
        assert_eq!(status_error_message(502, "bad gateway"), "502 bad gateway");
        assert_eq!(status_error_message(400, r#"{"message":"top"}"#), "400 top");
    }
}
