#!/usr/bin/env python3
"""Writes rust/inputs.jsonl: the pi CLI cases for `app record --inputs`. Rerun after editing."""
import json
from pathlib import Path

FAKE_MODELS = json.dumps({"providers": {"fake": {
    "baseUrl": "http://127.0.0.1:47811/v1", "api": "openai-completions", "apiKey": "test-key",
    "models": [{"id": "fake-1", "name": "Fake 1"}, {"id": "fake-2", "name": "Fake Two", "reasoning": True}],
}}})
PROJECT = {"a.txt": "hello world\n", "src/main.ts": "export const x = 1;\n", "notes.md": "# Notes\n\nünïcødé ✓ 🚀\n"}
CHAT = ["-p", "--no-session", "--model", "fake/fake-1"]

cases = []


def case(name, args, stdin=None, files=None, env=None, models=True):
    c = {"name": name, "args": args, "env": {"PI_CODING_AGENT_DIR": "agent", **(env or {})}}
    f = dict(files or {})
    if models:
        f["agent/models.json"] = FAKE_MODELS
    if f:
        c["files"] = f
    if stdin is not None:
        c["stdin"] = stdin
    cases.append(c)


def tool(name, args):
    return f"TOOL:{name} {json.dumps(args)}"


# Help, version and argument errors.
for a in (["--help"], ["-h"], ["--version"], ["-v"]):
    case("info" + "".join(a), a, models=False)
for sub in ("install", "remove", "uninstall", "update", "list", "config", "auth", "mcp"):
    case(f"help-{sub}", [sub, "--help"], models=False)
case("err-mode-missing", ["--mode"])
case("err-mode-bad", ["--mode", "xml", "-p", "hi"])
case("err-name-missing", ["-p", "--name"])
case("err-unknown-model", ["-p", "--no-session", "--model", "nope/none", "hi"])
case("err-provider-without-model", ["-p", "--no-session", "--provider", "fake", "hi"])
case("err-thinking-bad", CHAT + ["--thinking", "huge", "hi"])
case("err-no-models", ["-p", "--no-session", "hi"], models=False)
case("err-bad-models-json", CHAT + ["hi"], files={"agent/models.json": "{not json"}, models=False)
case("unknown-flag", CHAT + ["--frobnicate", "hi"])

# Model listing.
case("list-models", ["--list-models"])
case("list-models-search", ["--list-models", "two"])
case("list-models-none", ["--list-models"], models=False)

# Print mode, text and json.
case("print-hi", CHAT + ["say hi"])
case("print-dash", CHAT + ["--", "- a dash prompt"])
case("print-multi", CHAT + ["first", "second"])
case("print-unicode", CHAT + ["héllo 世界 🚀 ‍"])
case("print-stdin", CHAT, stdin="prompt from stdin\n")
case("print-file", CHAT + ["@a.txt", "what is this"], files=PROJECT)
case("print-file-missing", CHAT + ["@nope.txt", "hi"], files=PROJECT)
case("print-system-prompt", CHAT + ["--system-prompt", "You are terse.", "hi"])
case("print-append-system-prompt", CHAT + ["--append-system-prompt", "Be kind.", "hi"])
case("print-no-tools", CHAT + ["--no-tools", "hi"])
case("print-tools-ro", CHAT + ["--tools", "read,grep,find,ls", "hi"])
case("print-exclude-bash", CHAT + ["--exclude-tools", "bash", "hi"])
case("print-thinking", ["-p", "--no-session", "--model", "fake/fake-2:high", "hi"])
case("print-context-files", CHAT + ["hi"], files={**PROJECT, "AGENTS.md": "Always answer in French.\n"})
case("print-no-context-files", CHAT + ["--no-context-files", "hi"], files={**PROJECT, "AGENTS.md": "Always answer in French.\n"})
case("json-hi", CHAT + ["--mode", "json", "say hi"])
case("json-tool-read", CHAT + ["--mode", "json", tool("read", {"path": "a.txt"})], files=PROJECT)

# Built-in tools, one round trip each.
case("tool-read", CHAT + [tool("read", {"path": "notes.md"})], files=PROJECT)
case("tool-read-missing", CHAT + [tool("read", {"path": "missing.txt"})], files=PROJECT)
case("tool-read-range", CHAT + [tool("read", {"path": "notes.md", "offset": 2, "limit": 1})], files=PROJECT)
case("tool-bash", CHAT + [tool("bash", {"command": "echo out; echo err >&2; exit 3"})], files=PROJECT)
case("tool-write", CHAT + [tool("write", {"path": "new/dir/out.txt", "content": "written\n"})], files=PROJECT)
case("tool-edit", CHAT + [tool("edit", {"path": "a.txt", "edits": [{"oldText": "world", "newText": "there"}]})], files=PROJECT)
case("tool-edit-nomatch", CHAT + [tool("edit", {"path": "a.txt", "edits": [{"oldText": "absent", "newText": "x"}]})], files=PROJECT)
case("tool-grep", CHAT + ["--tools", "read,grep,find,ls", tool("grep", {"pattern": "hello"})], files=PROJECT)
case("tool-find", CHAT + ["--tools", "read,grep,find,ls", tool("find", {"pattern": "**/*.ts"})], files=PROJECT)
case("tool-ls", CHAT + ["--tools", "read,grep,find,ls", tool("ls", {})], files=PROJECT)
case("tool-unknown", CHAT + [tool("nosuchtool", {})], files=PROJECT)
case("tool-bad-args", CHAT + [tool("read", {"nopath": 1})], files=PROJECT)

# Sessions written to disk.
# A fixed --session path: --session-dir names files by time, which differs on every run.
SESS = ["-p", "--model", "fake/fake-1", "--session", "s/fixed.jsonl"]
case("session-new", SESS + ["--name", "my session", "hi"], files=PROJECT)
case("session-tool", SESS + [tool("write", {"path": "w.txt", "content": "x"})], files=PROJECT)

# RPC mode.
rpc = lambda *cmds: "".join(json.dumps(c) + "\n" for c in cmds)
case("rpc-state", ["--mode", "rpc", "--no-session", "--model", "fake/fake-1"],
     stdin=rpc({"id": "1", "type": "get_state"}, {"id": "2", "type": "get_available_models"},
               {"id": "3", "type": "get_available_thinking_levels"}))
case("rpc-bad", ["--mode", "rpc", "--no-session", "--model", "fake/fake-1"],
     stdin="not json\n" + rpc({"id": "1", "type": "no_such_command"}))

# Subcommands that stay offline.
case("list-empty", ["list"])
case("mcp-list", ["mcp", "list"])
case("auth-status", ["auth", "status"])
case("export-missing", ["--export", "nope.jsonl"])

# Paths the Rust slice claims that need their own cases.
# Not recordable: a default session file is named by cwd, time and UUID.
DOWN = json.dumps({"providers": {"down": {"baseUrl": "http://127.0.0.1:9/v1", "api": "openai-completions", "apiKey": "k", "models": [{"id": "m"}]}}})
case("err-provider-down", ["-p", "--no-session", "--model", "down/m", "hi"], files={"agent/models.json": DOWN}, models=False)
case("err-provider-down-json", ["-p", "--no-session", "--mode", "json", "--model", "down/m", "hi"], files={"agent/models.json": DOWN}, models=False)

# Anthropic Messages (ADR-012, research/providers.md): the built-in provider routed to the fake server.
# No /v1 in baseUrl: the SDK appends /v1/messages?beta=true to it, like to the built-in https://api.anthropic.com.
ANTH_MODELS = json.dumps({"providers": {"anthropic": {"baseUrl": "http://127.0.0.1:47811"}}})
ANTH = ["-p", "--no-session", "--model", "anthropic/claude-sonnet-4-5"]
ANTH_KEY = {"ANTHROPIC_API_KEY": "sk-ant-env-key"}
FAST_RETRY = json.dumps({"retry": {"baseDelayMs": 1}})


def anth(name, args, env=ANTH_KEY, files=None, models=ANTH_MODELS):
    case(name, args, env=env, files={**(files or {}), "agent/models.json": models}, models=False)


def auth_json(provider, key):
    return {"agent/auth.json": json.dumps({provider: {"type": "api_key", "key": key}})}


anth("anth-print-hi", ANTH + ["say hi"])
anth("anth-json-hi", ANTH + ["--mode", "json", "say hi"])
anth("anth-tool-read", ANTH + [tool("read", {"path": "notes.md"})], files=PROJECT)
anth("anth-json-tool-read", ANTH + ["--mode", "json", tool("read", {"path": "a.txt"})], files=PROJECT)
anth("anth-thinking-high", ["-p", "--no-session", "--model", "anthropic/claude-sonnet-4-5:high", "hi"])
anth("anth-thinking-off", ANTH + ["--thinking", "off", "hi"])
anth("anth-thinking-adaptive", ["-p", "--no-session", "--model", "anthropic/claude-opus-4-6:high", "hi"])
anth("anth-thinking-tool", ["-p", "--no-session", "--mode", "json", "--model", "anthropic/claude-sonnet-4-5:high",
                            tool("read", {"path": "a.txt"})], files=PROJECT)
anth("anth-err-400", ANTH + ["HTTPERR:400"])
anth("anth-json-err-400", ANTH + ["--mode", "json", "HTTPERR:400"])
# 529 is retried by the agent (retry.maxRetries 3, 2s/4s/8s backoff): about 14s.
anth("anth-err-529", ANTH + ["HTTPERR:529"])
anth("anth-json-err-529-fast", ANTH + ["--mode", "json", "HTTPERR:529"], files={"agent/settings.json": FAST_RETRY})
anth("anth-sse-error", ANTH + ["--mode", "json", "SSEERR"], files={"agent/settings.json": FAST_RETRY})
anth("anth-session", ["-p", "--model", "anthropic/claude-sonnet-4-5", "--session", "s/fixed.jsonl",
                      tool("read", {"path": "a.txt"})], files=PROJECT)
anth("anth-list-models", ["--list-models", "sonnet"])

# Where the Anthropic key comes from; the reply hash covers x-api-key / authorization, so it shows which one won.
anth("anth-key-none", ANTH + ["hi"], env={})
anth("anth-key-auth-json", ANTH + ["hi"], env={}, files=auth_json("anthropic", "sk-ant-auth-json"))
anth("anth-key-auth-json-over-env", ANTH + ["hi"], files=auth_json("anthropic", "sk-ant-auth-json"))
anth("anth-key-auth-json-env-ref", ANTH + ["hi"], env={"MY_KEY": "sk-ant-my-key"}, files=auth_json("anthropic", "$MY_KEY"))
anth("anth-key-auth-json-bad", ANTH + ["hi"], files={"agent/auth.json": json.dumps({"anthropic": {"type": "api_key", "key": 1}})})
anth("anth-key-cli", ANTH + ["--api-key", "sk-ant-cli", "hi"], env={})
anth("anth-key-cli-over-auth-json", ANTH + ["--api-key", "sk-ant-cli", "hi"], files=auth_json("anthropic", "sk-ant-auth-json"))
MY_KEY_MODELS = json.dumps({"providers": {"anthropic": {"baseUrl": "http://127.0.0.1:47811", "apiKey": "$MY_KEY"}}})
anth("anth-key-models-env", ANTH + ["hi"], env={"MY_KEY": "sk-ant-my-key"}, models=MY_KEY_MODELS)
anth("anth-key-models-over-env", ANTH + ["hi"], env={**ANTH_KEY, "MY_KEY": "sk-ant-my-key"}, models=MY_KEY_MODELS)
anth("anth-key-models-env-missing", ANTH + ["hi"], models=MY_KEY_MODELS)
anth("anth-key-auth-json-over-models", ANTH + ["hi"], env={"MY_KEY": "sk-ant-my-key"}, models=MY_KEY_MODELS,
     files=auth_json("anthropic", "sk-ant-auth-json"))
anth("anth-key-models-command", ANTH + ["hi"], env={}, models=json.dumps(
    {"providers": {"anthropic": {"baseUrl": "http://127.0.0.1:47811", "apiKey": "!echo sk-ant-from-command"}}}))
# ANTHROPIC_AUTH_TOKEN goes out as a bearer header; an sk-ant-oat token switches to the Claude Code identity.
anth("anth-key-auth-token", ANTH + ["hi"], env={"ANTHROPIC_AUTH_TOKEN": "fake-auth-token"})
anth("anth-key-auth-token-over-api-key", ANTH + ["hi"], env={**ANTH_KEY, "ANTHROPIC_AUTH_TOKEN": "fake-auth-token"})
anth("anth-key-oauth-env", ANTH + [tool("read", {"path": "a.txt"})], env={"ANTHROPIC_OAUTH_TOKEN": "sk-ant-oat01-fake"}, files=PROJECT)

# Stream and error shapes (fake-provider.mjs script words). MAXTOK is left out: a recoverable length stop
# compacts, which the Rust slice does not have yet.
SONNET_HIGH = ["-p", "--no-session", "--mode", "json", "--model", "anthropic/claude-sonnet-4-5:high"]
anth("anth-redacted-thinking", SONNET_HIGH + ["REDACTED " + tool("read", {"path": "a.txt"})], files=PROJECT)
anth("anth-empty-signature", SONNET_HIGH + ["EMPTYSIG " + tool("read", {"path": "a.txt"})], files=PROJECT)
anth("anth-no-message-stop", ANTH + ["--mode", "json", "NOSTOP hi"])
anth("anth-no-stop-reason", ANTH + ["NOSTOPREASON hi"])
anth("anth-refusal", ANTH + ["--mode", "json", "REFUSAL hi"])
anth("anth-split-tool-json", ANTH + ["--mode", "json", "SPLIT " + tool("read", {"path": "notes.md", "limit": 2})], files=PROJECT)
anth("anth-slow-stream", ANTH + ["--mode", "json", "SLOW " + tool("read", {"path": "a.txt"})], files=PROJECT)
anth("anth-err-text-body", ANTH + ["ERRTEXT"])
anth("anth-bad-tool-json", ANTH + ["--mode", "json", 'TOOL:read {"path": }'], files=PROJECT)
anth("anth-bad-tool-json-long", ANTH + ['TOOL:read {"path":"a.txt","limit":2,"offset":x}'], files=PROJECT)

# The default model (claude-opus-5-5): effort markers, inline tool changes with the deferred placeholder.
DEFAULT = ["-p", "--no-session"]
anth("anth-default-print-hi", DEFAULT + ["hi"])
anth("anth-default-json-tool", DEFAULT + ["--mode", "json", tool("read", {"path": "a.txt"})], files=PROJECT)
for level in ("off", "minimal", "xhigh", "max"):
    anth(f"anth-default-thinking-{level}", DEFAULT + ["--thinking", level, "hi"])
# Message threads, as against api.anthropic.com (research/providers.md trap 14), switched on by compat.
# "THREADERR:<create|continue|any>:<code|none>" makes the fake server reject a thread request.
THREADS = json.dumps({"providers": {"anthropic": {"baseUrl": "http://127.0.0.1:47811", "compat": {"supportsMessageThreads": True}}}})
THREAD_FILES = {**PROJECT, "gone.txt": "THREADERR:continue:thread_not_found\n", "moved.txt": "THREADERR:continue:thread_fingerprint_mismatch\n"}


def thr(name, args, **kw):
    anth(name, args, models=THREADS, files=THREAD_FILES, **kw)


thr("anth-thread-print-hi", DEFAULT + ["hi"])
thr("anth-thread-json-tool", DEFAULT + ["--mode", "json", tool("read", {"path": "a.txt"})])
thr("anth-thread-sonnet-tool", ["-p", "--no-session", "--mode", "json", "--model", "anthropic/claude-sonnet-4-5", tool("read", {"path": "a.txt"})])
thr("anth-thread-oauth-tool", DEFAULT + ["--mode", "json", tool("read", {"path": "a.txt"})], env={"ANTHROPIC_OAUTH_TOKEN": "sk-ant-oat01-fake"})
thr("anth-thread-session", ["-p", "--session", "s/fixed.jsonl", tool("read", {"path": "a.txt"})])
thr("anth-thread-unsupported", DEFAULT + ["--mode", "json", "THREADERR:create:thread_unsupported_request " + tool("read", {"path": "a.txt"})])
thr("anth-thread-unknown-field", DEFAULT + ["--mode", "json", "THREADERR:any:none " + tool("read", {"path": "a.txt"})])
thr("anth-thread-other-error", DEFAULT + ["--mode", "json", "THREADERR:create:prompt_too_long hi"])
thr("anth-thread-continue-not-found", DEFAULT + ["--mode", "json", tool("read", {"path": "gone.txt"})])
thr("anth-thread-continue-mismatch", DEFAULT + [tool("read", {"path": "moved.txt"})])

# Key precedence for the OpenAI-compatible fake provider (Authorization: Bearer <key> is hashed).
case("fake-key-auth-json", CHAT + ["hi"], files=auth_json("fake", "auth-json-key"))
case("fake-key-cli", CHAT + ["--api-key", "cli-key", "hi"], files=auth_json("fake", "auth-json-key"))
FAKE_ENV_MODELS = json.dumps({"providers": {"fake": {**json.loads(FAKE_MODELS)["providers"]["fake"], "apiKey": "$FAKE_KEY"}}})
case("fake-key-models-env", CHAT + ["hi"], env={"FAKE_KEY": "env-key"}, files={"agent/models.json": FAKE_ENV_MODELS}, models=False)
case("fake-key-models-env-missing", CHAT + ["hi"], files={"agent/models.json": FAKE_ENV_MODELS}, models=False)

Path(__file__).with_name("inputs.jsonl").write_text("".join(json.dumps(c, ensure_ascii=False) + "\n" for c in cases))
print(len(cases), "cases")
