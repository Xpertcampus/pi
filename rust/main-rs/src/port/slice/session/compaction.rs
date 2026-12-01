//! Manual compaction (`AgentSession.compact`, `core/compaction/compaction.ts` and `utils.ts`): the cut point that
//! keeps about `keepRecentTokens` of recent context, the summary request(s), and the `compaction` entry; also `/bug`'s
//! summary (`generateBugReportSummary`), which shares the summary request.
//! shortcut: the compaction settings are the defaults (startup declines `compaction` in settings), there are no
//! `session_before_compact` hooks, summary requests are not retried, and Anthropic sessions decline (their summary
//! request sets no cache retention); port those with automatic compaction.

use std::collections::BTreeSet;

use serde_json::{Value, json};

use super::{Session, Unsupported, ai, config, convert_to_llm, estimate_tokens, last_usage};

const BUG_SUMMARY_SYSTEM_PROMPT: &str = "You are helping a user file a bug report about pi, the coding agent they are talking to. You will be shown the conversation transcript. Write a report for the pi developers describing what the user was doing and what went wrong.

Do NOT continue the conversation. Do NOT respond to any questions in the conversation. ONLY output the report.";

const BUG_SUMMARY_INSTRUCTIONS: &str = "Write the bug report in Markdown with these sections:

## What the user was doing
One short paragraph.

## What went wrong
Concrete description of the failure: wrong output, errors, hangs, tool failures, unexpected behavior. Quote error messages and tool output verbatim where they exist.

## Steps to reproduce
Numbered list, as specific as the transcript allows.

## Relevant details
Tool calls involved, files touched, model behavior, anything else that helps a developer reproduce or locate the problem.

Do not include file contents, secrets, or credentials from the transcript; refer to files by path only. Keep the report factual and concise.";

/// `DEFAULT_COMPACTION_SETTINGS.keepRecentTokens`.
const KEEP_RECENT_TOKENS: f64 = 20_000.0;

const SUMMARIZATION_SYSTEM_PROMPT: &str = "You are a context summarization assistant. Your task is to read a conversation between a user and an AI assistant, then produce a structured summary following the exact format specified.

Do NOT continue the conversation. Do NOT respond to any questions in the conversation. ONLY output the structured summary.";

const SUMMARIZATION_PROMPT: &str = "The messages above are a conversation to summarize. Create a structured context checkpoint summary that another LLM will use to continue the work.

Use this EXACT format:

## Goal
[What is the user trying to accomplish? Can be multiple items if the session covers different tasks.]

## Constraints & Preferences
- [Any constraints, preferences, or requirements mentioned by user]
- [Or \"(none)\" if none were mentioned]

## Progress
### Done
- [x] [Completed tasks/changes]

### In Progress
- [ ] [Current work]

### Blocked
- [Issues preventing progress, if any]

## Key Decisions
- **[Decision]**: [Brief rationale]

## Next Steps
1. [Ordered list of what should happen next]

## Critical Context
- [Any data, examples, or references needed to continue]
- [Or \"(none)\" if not applicable]

Keep each section concise. Preserve exact file paths, function names, and error messages.";

const UPDATE_SUMMARIZATION_PROMPT: &str = "The messages above are NEW conversation messages to incorporate into the existing summary provided in <previous-summary> tags.

Update the existing structured summary with new information. RULES:
- PRESERVE all existing information from the previous summary
- ADD new progress, decisions, and context from the new messages
- UPDATE the Progress section: move items from \"In Progress\" to \"Done\" when completed
- UPDATE \"Next Steps\" based on what was accomplished
- PRESERVE exact file paths, function names, and error messages
- If something is no longer relevant, you may remove it

Use this EXACT format:

## Goal
[Preserve existing goals, add new ones if the task expanded]

## Constraints & Preferences
- [Preserve existing, add new ones discovered]

## Progress
### Done
- [x] [Include previously done items AND newly completed items]

### In Progress
- [ ] [Current work - update based on progress]

### Blocked
- [Current blockers - remove if resolved]

## Key Decisions
- **[Decision]**: [Brief rationale] (preserve all previous, add new)

## Next Steps
1. [Update based on current state]

## Critical Context
- [Preserve important context, add new if needed]

Keep each section concise. Preserve exact file paths, function names, and error messages.";

const TURN_PREFIX_SUMMARIZATION_PROMPT: &str = "The messages above are earlier context from an ongoing conversation. Later messages are stored separately and do not need to be reconstructed.

Create a concise checkpoint of the user's request and the progress shown above. This checkpoint will be placed before the later messages so the conversation can continue with the necessary context.

## Original Request
[What did the user ask for?]

## Progress So Far
- [Key decisions and work completed in these messages]

## Context Needed to Continue
- [Information from these messages needed to understand the later work]

Only summarize information explicitly present above. Do not infer or recreate later messages.";

/// Why a compaction did not happen: the original's error, or a cancel.
#[derive(Debug, PartialEq)]
pub enum CompactError {
    Failed(String),
    Cancelled,
    Unsupported(Unsupported),
}

/// What `compaction_end` reports.
pub struct Compacted {
    pub summary: String,
    pub tokens_before: f64,
}

fn role(m: &Value) -> &str {
    m["role"].as_str().unwrap_or("")
}

/// `isCutPointMessage`.
fn is_cut_point(m: &Value) -> bool {
    matches!(
        role(m),
        "user" | "assistant" | "bashExecution" | "custom" | "branchSummary" | "compactionSummary"
    )
}

/// `isTurnStartMessage`.
fn is_turn_start(m: &Value) -> bool {
    matches!(
        role(m),
        "user" | "bashExecution" | "custom" | "branchSummary" | "compactionSummary"
    )
}

type Projected<'a> = (&'a Value, Vec<Value>);

fn is_compaction(entry: &Value) -> bool {
    entry["type"] == "compaction"
}

fn projected_turn_start(p: &Projected) -> bool {
    !is_compaction(p.0) && p.1.iter().any(is_turn_start)
}

/// `findProjectedCutPoint(entries, startIndex, endIndex, keepRecentTokens)`: the first kept entry, and the turn
/// start when the cut splits a turn.
fn find_cut_point(entries: &[Projected], start: usize, end: usize) -> (usize, Option<usize>) {
    let cut_points: Vec<usize> = (start..end)
        .filter(|&i| !is_compaction(entries[i].0) && entries[i].1.iter().any(is_cut_point))
        .collect();
    let Some(&first) = cut_points.first() else {
        return (start, None);
    };
    let (mut accumulated, mut exceeded, mut cut) = (0.0, false, first);
    for i in (start..end).rev() {
        let tokens: f64 = entries[i].1.iter().map(estimate_tokens).sum();
        if tokens == 0.0 {
            continue;
        }
        accumulated += tokens;
        if accumulated >= KEEP_RECENT_TOKENS {
            exceeded = true;
            cut = cut_points
                .iter()
                .copied()
                .find(|&c| c >= i)
                .unwrap_or(cut_points[cut_points.len() - 1]);
            break;
        }
    }
    // A closed suffix of omitted recovery attempts after the last visible input moves the cut past it.
    let suffix = &entries[(cut + 1).min(end)..end];
    let visible =
        |p: &Projected| p.0["type"] != "context_edit" && !super::entry_messages(p.0).is_empty();
    let omitted = |p: &Projected| visible(p) && p.1.is_empty();
    let recovery = exceeded
        && suffix.iter().any(|p| {
            p.0["type"] == "message" && p.0["message"]["role"] == "assistant" && omitted(p)
        })
        && suffix
            .iter()
            .all(|p| !is_compaction(p.0) && (!visible(p) || omitted(p)));
    if recovery {
        cut += 1;
    }
    while cut > start {
        let previous = &entries[cut - 1];
        if is_compaction(previous.0) || !previous.1.is_empty() {
            break;
        }
        cut -= 1;
    }
    if cut >= entries.len() || projected_turn_start(&entries[cut]) {
        return (cut, None);
    }
    (
        cut,
        (start..=cut)
            .rev()
            .find(|&i| projected_turn_start(&entries[i])),
    )
}

/// `CompactionPreparation`.
struct Preparation {
    first_kept_entry_id: String,
    to_summarize: Vec<Value>,
    turn_prefix: Vec<Value>,
    split_turn: bool,
    tokens_before: f64,
    previous_summary: Option<String>,
    read: BTreeSet<String>,
    modified: BTreeSet<String>,
}

/// `extractFileOpsFromMessage`: the paths of read, write and edit calls.
fn add_file_ops(message: &Value, read: &mut BTreeSet<String>, written: &mut BTreeSet<String>) {
    let calls: Vec<(&str, &Value)> = match role(message) {
        "toolResult" => (message["nestedCalls"]["calls"]
            .as_array()
            .into_iter()
            .flatten())
        .map(|c| (c["name"].as_str().unwrap_or(""), &c["arguments"]))
        .collect(),
        "assistant" => (message["content"].as_array().into_iter().flatten())
            .filter(|b| b["type"] == "toolCall")
            .map(|b| (b["name"].as_str().unwrap_or(""), &b["arguments"]))
            .collect(),
        _ => Vec::new(),
    };
    for (name, args) in calls {
        let Some(path) = args["path"].as_str().filter(|p| !p.is_empty()) else {
            continue;
        };
        match name {
            "read" => {
                read.insert(path.to_string());
            }
            "write" | "edit" => {
                written.insert(path.to_string());
            }
            _ => {}
        }
    }
}

impl Session<'_> {
    /// `estimateProjectedContextTokens(projection, branch)`: the last usage, unless a later context edit or
    /// compaction makes it stale; then the estimate of every message.
    fn projected_context_tokens(&self, projection: &[Projected]) -> f64 {
        let messages: Vec<Value> = projection.iter().flat_map(|p| p.1.clone()).collect();
        let branch = self.log.branch();
        if let Some((tokens, index)) = last_usage(&messages) {
            let mut seen = 0;
            let usage_entry = projection.iter().find_map(|p| {
                seen += p.1.len();
                (index < seen).then_some(&p.0["id"])
            });
            let usage_at = usage_entry.and_then(|id| branch.iter().position(|e| e["id"] == *id));
            let invalidated = branch
                .iter()
                .rposition(|e| matches!(e["type"].as_str(), Some("context_edit" | "compaction")));
            if usage_at.is_some_and(|u| invalidated.is_none_or(|i| u > i)) {
                return tokens
                    + messages[index + 1..]
                        .iter()
                        .map(estimate_tokens)
                        .sum::<f64>();
            }
        }
        let system = ai::current_system_message(&messages).map_or(0.0, |m| estimate_tokens(&m));
        system
            + messages
                .iter()
                .filter(|m| role(m) != "system")
                .map(estimate_tokens)
                .sum::<f64>()
    }

    /// `prepareCompaction(branch, settings)`: none when the branch ends in a compaction or has nothing to summarize.
    fn prepare_compaction(&self) -> Option<Preparation> {
        if self.log.branch().last().is_some_and(|e| is_compaction(e)) {
            return None;
        }
        let projection = self.log.projection();
        let previous = projection
            .iter()
            .position(|p| is_compaction(p.0) && !p.1.is_empty());
        let start = previous.map_or(0, |p| p + 1);
        let tokens_before = self.projected_context_tokens(&projection);
        let (first_kept, turn_start) = find_cut_point(&projection, start, projection.len());
        let first_kept_entry_id = projection.get(first_kept)?.0["id"].as_str()?.to_string();
        let messages = |range: std::ops::Range<usize>| -> Vec<Value> {
            (projection[range].iter())
                .filter(|p| !is_compaction(p.0))
                .flat_map(|p| p.1.iter().filter(|m| role(m) != "system").cloned())
                .collect()
        };
        let to_summarize = messages(start..turn_start.unwrap_or(first_kept));
        let turn_prefix = turn_start.map_or(Vec::new(), |t| messages(t..first_kept));
        if to_summarize.is_empty() && turn_prefix.is_empty() {
            return None;
        }
        let (mut read, mut modified) = (BTreeSet::new(), BTreeSet::new());
        if let Some(p) = previous {
            let entry = projection[p].0;
            if entry["fromHook"] != true {
                let paths = |k: &str| -> Vec<String> {
                    (entry["details"][k].as_array().into_iter().flatten())
                        .filter_map(|f| f.as_str().map(String::from))
                        .collect()
                };
                read.extend(paths("readFiles"));
                modified.extend(paths("modifiedFiles"));
            }
        }
        for message in to_summarize.iter().chain(&turn_prefix) {
            add_file_ops(message, &mut read, &mut modified);
        }
        let previous_summary =
            previous.and_then(|p| projection[p].0["summary"].as_str().map(String::from));
        Some(Preparation {
            first_kept_entry_id,
            split_turn: turn_start.is_some(),
            to_summarize,
            turn_prefix,
            tokens_before,
            previous_summary,
            read,
            modified,
        })
    }

    /// One summary request (`completeSummarization`): the text and usage, or the original's failure.
    fn summarize(
        &mut self,
        (system, max_tokens): (&str, f64),
        prompt: String,
        label: &str,
    ) -> Result<(String, Value), CompactError> {
        let ai::Provider::OpenAi(compat) = self.provider.clone() else {
            return Err(CompactError::Unsupported(Unsupported(
                "compaction on Anthropic".into(),
            )));
        };
        let auth = match &self.auth_source {
            Some(source) if self.requested => source()
                .map_err(CompactError::Failed)?
                .ok_or(CompactError::Failed("No API key".into()))?,
            _ => self.auth.clone(),
        };
        let now = ai::now_ms();
        let transcript = [
            json!({"role": "system", "content": system, "timestamp": now}),
            json!({"role": "user", "content": [{"type": "text", "text": prompt}], "timestamp": now}),
        ];
        let model = config::Model {
            max_tokens,
            ..self.model.clone()
        };
        let body =
            ai::build_request(&model, &compat, &transcript, &self.thinking_level).map_err(|e| {
                CompactError::Unsupported(Unsupported(format!("summary request ({e:?})")))
            })?;
        let key = auth.api_key.clone().unwrap_or_default();
        let runtime = self.runtime.clone();
        let response = runtime.block_on(ai::stream(&model, &key, &body, &self.route, &mut |_| {}));
        if self.aborted() {
            return Err(CompactError::Cancelled);
        }
        if let Some(why) = response.unsent.filter(|_| !self.requested) {
            return Err(CompactError::Unsupported(Unsupported(why)));
        }
        self.requested = true;
        let message = response.message;
        match message["stopReason"].as_str() {
            Some("error") => {
                let error = message["errorMessage"]
                    .as_str()
                    .filter(|e| !e.is_empty())
                    .unwrap_or("Unknown error");
                return Err(CompactError::Failed(format!("{label} failed: {error}")));
            }
            Some("length") => {
                return Err(CompactError::Failed(format!(
                    "{label} failed: generation hit the token cap and the summary is incomplete"
                )));
            }
            _ => {}
        }
        let blocks = message["content"].as_array().cloned().unwrap_or_default();
        if blocks.iter().any(|b| b["type"] == "toolCall") {
            return Err(CompactError::Failed(format!(
                "{label} attempted to call a tool"
            )));
        }
        let text: Vec<&str> = blocks
            .iter()
            .filter(|b| b["type"] == "text")
            .filter_map(|b| b["text"].as_str())
            .collect();
        Ok((text.join("\n"), message["usage"].clone()))
    }

    /// `compact(customInstructions)` on an idle session: the summary appended as a `compaction` entry, and the
    /// agent's messages taken from the compacted context.
    pub fn compact(&mut self, custom: Option<&str>) -> Result<Compacted, CompactError> {
        let prep = self.prepare_compaction().ok_or_else(|| {
            let last = self.log.branch().last().is_some_and(|e| is_compaction(e));
            CompactError::Failed(
                if last {
                    "Already compacted"
                } else {
                    "Nothing to compact (session too small)"
                }
                .into(),
            )
        })?;
        let focus = custom.map_or(String::new(), |c| format!("\n\nAdditional focus: {c}"));
        let history = |s: &mut Self, messages: &[Value]| -> Result<(String, Value), CompactError> {
            let base = if prep.previous_summary.is_some() {
                UPDATE_SUMMARIZATION_PROMPT
            } else {
                SUMMARIZATION_PROMPT
            };
            let mut prompt = format!(
                "<conversation>\n{}\n</conversation>\n\n",
                serialize_conversation(messages)
            );
            if let Some(previous) = &prep.previous_summary {
                prompt += &format!("<previous-summary>\n{previous}\n</previous-summary>\n\n");
            }
            let request = (SUMMARIZATION_SYSTEM_PROMPT, s.model.max_tokens);
            s.summarize(request, prompt + base + &focus, "Summarization")
        };
        let (mut summary, usage) = if prep.split_turn && !prep.turn_prefix.is_empty() {
            let (text, usage) = if prep.to_summarize.is_empty() {
                (
                    prep.previous_summary
                        .clone()
                        .unwrap_or("No prior history.".into()),
                    None,
                )
            } else {
                let (text, usage) = history(self, &prep.to_summarize)?;
                (text, Some(usage))
            };
            let prompt = format!(
                "# Conversation\n{}\n\n# Instructions\n{TURN_PREFIX_SUMMARIZATION_PROMPT}{focus}",
                serialize_conversation(&prep.turn_prefix)
            );
            let request = (SUMMARIZATION_SYSTEM_PROMPT, self.model.max_tokens);
            let (prefix, prefix_usage) =
                self.summarize(request, prompt, "Turn prefix summarization")?;
            let usage = usage.map_or(prefix_usage.clone(), |u| combine_usage(&u, &prefix_usage));
            (
                format!("{text}\n\n---\n\n**Turn Context (split turn):**\n\n{prefix}"),
                usage,
            )
        } else {
            history(self, &prep.to_summarize)?
        };
        let read: Vec<String> = prep
            .read
            .iter()
            .filter(|f| !prep.modified.contains(*f))
            .cloned()
            .collect();
        let modified: Vec<String> = prep.modified.iter().cloned().collect();
        let mut sections = Vec::new();
        if !read.is_empty() {
            sections.push(format!("<read-files>\n{}\n</read-files>", read.join("\n")));
        }
        if !modified.is_empty() {
            sections.push(format!(
                "<modified-files>\n{}\n</modified-files>",
                modified.join("\n")
            ));
        }
        if !sections.is_empty() {
            summary += &format!("\n\n{}", sections.join("\n\n"));
        }
        let now = ai::now_ms();
        let messages: Vec<Value> = self
            .log
            .projection()
            .into_iter()
            .flat_map(|p| p.1)
            .collect();
        let mut fields = json!({"summary": summary, "firstKeptEntryId": prep.first_kept_entry_id,
            "tokensBefore": tui_rs::js::number(prep.tokens_before), "details": {"readFiles": read, "modifiedFiles": modified},
            "usage": usage, "fromHook": false});
        if let Some(mut system) = ai::current_system_message(&messages) {
            system["timestamp"] = json!(now);
            fields["systemMessage"] = system;
        }
        self.log
            .append_at("compaction", fields, now)
            .map_err(|e| CompactError::Unsupported(Unsupported(format!("session write ({e})"))))?;
        self.messages = self.log.context().messages;
        // Usage from before the compaction no longer describes the context.
        self.edit_mark = Some(self.messages.len());
        Ok(Compacted {
            summary,
            tokens_before: prep.tokens_before,
        })
    }
}

impl Session<'_> {
    /// `summarizeForBugReport({ hint })` (`generateBugReportSummary`): a report the model writes from the latest
    /// messages that fit 60% of its context window, for a bug report without the transcript.
    pub fn summarize_for_bug_report(&mut self, hint: Option<&str>) -> Result<String, CompactError> {
        let window = Some(self.model.context_window).filter(|w| *w > 0.0);
        let budget = (window.unwrap_or(128_000.0) * 0.6).floor();
        let (mut selected, mut tokens) = (0, 0.0);
        for message in self.messages.iter().rev() {
            let next = estimate_tokens(message);
            if selected > 0 && tokens + next > budget {
                break;
            }
            selected += 1;
            tokens += next;
        }
        let messages = &self.messages[self.messages.len() - selected..];
        let mut parts = Vec::new();
        if selected < self.messages.len() {
            parts.push(format!(
                "Note: only the last {selected} of {} messages are shown.",
                self.messages.len()
            ));
        }
        parts.push(format!(
            "<conversation>\n{}\n</conversation>",
            serialize_conversation(messages)
        ));
        let hint = hint.map(|h| h.trim_matches(tui_rs::utils::is_js_space));
        if let Some(hint) = hint.filter(|h| !h.is_empty()) {
            parts.push(format!("<user-report>\n{hint}\n</user-report>"));
        }
        parts.push(BUG_SUMMARY_INSTRUCTIONS.into());
        let max_tokens = Some(self.model.max_tokens).filter(|m| *m > 0.0);
        let request = (
            BUG_SUMMARY_SYSTEM_PROMPT,
            max_tokens.unwrap_or(4096.0).min(4096.0),
        );
        let (text, _) = self.summarize(request, parts.join("\n\n"), "Bug report summary")?;
        let text = text.trim_matches(tui_rs::utils::is_js_space);
        if text.is_empty() {
            return Err(CompactError::Failed("Bug report summary was empty".into()));
        }
        Ok(text.to_string())
    }
}

/// `combineUsage(a, b)`: the token counts and costs added.
fn combine_usage(a: &Value, b: &Value) -> Value {
    let mut out = a.clone();
    for key in ["input", "output", "cacheRead", "cacheWrite", "totalTokens"] {
        out[key] = json!(a[key].as_f64().unwrap_or(0.0) + b[key].as_f64().unwrap_or(0.0));
    }
    for key in ["input", "output", "cacheRead", "cacheWrite", "total"] {
        out["cost"][key] =
            json!(a["cost"][key].as_f64().unwrap_or(0.0) + b["cost"][key].as_f64().unwrap_or(0.0));
    }
    out
}

/// `contentText(content, separator)`.
fn content_text(content: &Value, separator: &str) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => (blocks.iter())
            .filter(|b| b["type"] == "text")
            .map(|b| b["text"].as_str().unwrap_or(""))
            .collect::<Vec<_>>()
            .join(separator),
        _ => String::new(),
    }
}

/// `truncateForSummary(text, 2000)`: the head, without splitting a surrogate pair, and how much was left out.
fn truncate_for_summary(text: &str) -> String {
    const MAX: usize = 2000;
    let units: Vec<u16> = text.encode_utf16().collect();
    if units.len() <= MAX {
        return text.to_string();
    }
    let high = |u: u16| (0xD800..=0xDBFF).contains(&u);
    let end = if high(units[MAX - 1]) && (0xDC00..=0xDFFF).contains(&units[MAX]) {
        MAX - 1
    } else {
        MAX
    };
    format!(
        "{}\n\n[... {} more characters truncated]",
        String::from_utf16_lossy(&units[..end]),
        units.len() - MAX
    )
}

/// `serializeConversation(convertToLlm(messages))`: the turns as text, so the model does not continue them.
fn serialize_conversation(messages: &[Value]) -> String {
    let mut parts = Vec::new();
    for m in convert_to_llm(messages).iter() {
        match role(m) {
            "user" => {
                let text = content_text(&m["content"], "");
                if !text.is_empty() {
                    parts.push(format!("[User]: {text}"));
                }
            }
            "assistant" => {
                let blocks = m["content"].as_array().cloned().unwrap_or_default();
                let calls: Vec<String> = (blocks.iter())
                    .filter(|b| b["type"] == "toolCall")
                    .map(|b| {
                        let args: Vec<String> = (b["arguments"].as_object().into_iter().flatten())
                            .map(|(k, v)| format!("{k}={}", ai::stringify(v)))
                            .collect();
                        format!("{}({})", b["name"].as_str().unwrap_or(""), args.join(", "))
                    })
                    .collect();
                if blocks.iter().any(|b| b["type"] == "text") {
                    parts.push(format!(
                        "[Assistant]: {}",
                        content_text(&m["content"], "\n")
                    ));
                }
                if !calls.is_empty() {
                    parts.push(format!("[Assistant tool calls]: {}", calls.join("; ")));
                }
            }
            "toolResult" => {
                let text = content_text(&m["content"], "");
                if !text.is_empty() {
                    parts.push(format!("[Tool result]: {}", truncate_for_summary(&text)));
                }
            }
            _ => {}
        }
    }
    parts.join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, kind: &str, message: Value) -> Value {
        json!({"type": kind, "id": id, "message": message})
    }

    #[test]
    fn the_cut_keeps_recent_tokens_and_splits_a_turn_at_its_start() {
        let big = "x".repeat(90_000);
        let user = |t: &str| json!({"role": "user", "content": t});
        let assistant =
            |t: &str| json!({"role": "assistant", "content": [{"type": "text", "text": t}]});
        let entries = [
            entry("u1", "message", user("say hi")),
            entry("a1", "message", assistant("hi")),
            entry("u2", "message", user(&big)),
            entry("a2", "message", assistant("ok")),
        ];
        let projected: Vec<Projected> = entries
            .iter()
            .map(|e| (e, vec![e["message"].clone()]))
            .collect();
        assert_eq!(find_cut_point(&projected, 0, 4), (2, None));
        // A big assistant reply puts the cut inside its turn: the turn starts at the user message before it.
        let entries = [
            entry("u1", "message", user("say hi")),
            entry("a1", "message", assistant(&big)),
            entry("a2", "message", assistant("ok")),
        ];
        let projected: Vec<Projected> = entries
            .iter()
            .map(|e| (e, vec![e["message"].clone()]))
            .collect();
        assert_eq!(find_cut_point(&projected, 0, 3), (1, Some(0)));
    }

    #[test]
    fn conversations_serialize_as_tagged_turns_and_long_results_are_cut() {
        let messages = [
            json!({"role": "user", "content": [{"type": "text", "text": "a"}, {"type": "text", "text": "b"}]}),
            json!({"role": "assistant", "content": [{"type": "text", "text": "x"},
                {"type": "toolCall", "name": "read", "arguments": {"path": "f.md", "limit": 2}}]}),
            json!({"role": "toolResult", "content": [{"type": "text", "text": "y".repeat(2003)}]}),
        ];
        let text = serialize_conversation(&messages);
        assert!(text.starts_with("[User]: ab\n\n[Assistant]: x\n\n[Assistant tool calls]: read(path=\"f.md\", limit=2)\n\n"));
        assert!(text.ends_with("\n\n[... 3 more characters truncated]"));
        let (mut read, mut written) = (BTreeSet::new(), BTreeSet::new());
        add_file_ops(&messages[1], &mut read, &mut written);
        assert_eq!(read.into_iter().collect::<Vec<_>>(), ["f.md"]);
    }
}
