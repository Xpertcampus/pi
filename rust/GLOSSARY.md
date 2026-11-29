# Glossary

Each term from the TS original, what it means, and its name in Rust. Add terms as units bring them.

| Term (TS) | Meaning | Rust |
|---|---|---|
| `Agent` (packages/agent) | The model/tool loop: sends context to a model, runs tool calls, repeats until the model stops | `pi_agent::Agent` |
| `AgentSession` (coding-agent/core) | An `Agent` plus a session file, settings, extensions, compaction and queued input | `pi::session::AgentSession` |
| `AgentSessionEvent` | Events a session emits; json mode prints them one per line | `pi::session::Event` (serde-tagged enum, `type` field) |
| `SessionManager` | Reads and writes the session JSONL file (ADR-004) | `pi::session::SessionManager` |
| `SessionHeader`, `*Entry` | The first line and the following lines of a session file | `pi::session::{Header, Entry}` |
| `Model`, `Provider` (packages/ai) | A model definition and the provider (wire API) that serves it | `pi_ai::{Model, Provider}` |
| `models.json` | User-defined providers and models in the agent dir | `pi_ai::ModelsFile` |
| agent dir | `~/.pi/agent`, or `PI_CODING_AGENT_DIR` / `--agent-dir` | `pi::config::agent_dir()` |
| print mode | `-p`: run the prompt and exit; `--mode text` or `json` | `pi::modes::print` |
| rpc mode | `--mode rpc`: JSON commands on stdin, responses and events on stdout | `pi::modes::rpc` |
| extension | User TS module loaded at runtime (ADR-002) | Node extension host, `pi::extensions::Host` |
| codemode | Tool that runs model-written JS in QuickJS | `pi_codemode` |
| faux provider | In-process scripted provider used by the TS tests | not ported; the recordings use `rust/fake-provider.mjs` |
