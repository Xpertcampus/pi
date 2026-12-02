# pi CLI to Rust: map

Goal: the `pi` CLI (`packages/coding-agent` and the packages it depends on) as a standalone Rust binary that behaves the same as the TS original (ADR-001, ADR-003).

Read first: [DECISIONS.md](DECISIONS.md) (ADR index below), [GLOSSARY.md](GLOSSARY.md), [RULES.md](RULES.md), then [HANDOFF.md](HANDOFF.md) when it exists. Measured state: run `rust-anything map --write` and read `PORT_MAP.md`.

## ADRs
- ADR-001 Port the pi CLI first
- ADR-002 TS extensions run in a Node host process
- ADR-003 Equivalence bar
- ADR-004 On-disk and wire formats stay the same
- ADR-005 Providers over plain HTTP
- ADR-006 Targets
- ADR-007 Checkpoints and cutover
- ADR-008 Accept binding-only differences for scaffold units
- ADR-009 Float tolerance for oklab
- ADR-010 Port the print-mode slice before the remaining waves
- ADR-011 Request headers in the contract
- ADR-013 Port pi-tui's renderer, not a Rust TUI library
- ADR-014 Port pi-schema's validator as one unit
- ADR-015 Record classes and components through data-only wrappers
- ADR-016 Port marked and highlight.js, not Rust Markdown or highlighting crates (Q21)
- ADR-017 Grow interactive mode in Rust slice by slice, behind `PI_RUST_TUI=1` (Q23)
- ADR-012 Widen the slice to real setups
- ADR-009 Float tolerance for oklab
- ADR-010 Port the print-mode slice before the remaining waves

## Recording harness
- `rust/gen-inputs.py` writes `rust/inputs.jsonl`, the CLI cases.
- `rust/pi-env.sh <cmd>` runs record and replay isolated (fresh HOME, no API keys, offline) with `rust/fake-provider.mjs`, a scripted OpenAI-compatible server on 127.0.0.1:47811.
- Record: `rust/pi-env.sh rust-anything app record . --name pi --inputs rust/inputs.jsonl --normalize timestamps --normalize uuids -- node packages/coding-agent/dist/cli.js` (build the TS first: `npm run build`).
- Replay: `rust/pi-env.sh rust-anything app replay .`

## Print-mode slice (ADR-010)
Plan and rules: [main-rs/SLICE.md](main-rs/SLICE.md). Wired as unit `main` (kill switch `RUST_ANYTHING_UNIT_MAIN=original`).
- Stage A, config, args, list-models and startup errors: done. Replay 398/398, fallback 53.3%.
- Stage B1, built-in tools: done. 238 golden cases match the TS tools (`cargo test --test tools_golden`).
- Stage B2, openai-completions, agent loop, print and json output: done. Replay 398/398, fallback 36.4%.
- Stage C, tool round trips, session files and no fallback after a model request: done. Replay 400/400 (twice), fallback 27.0% (108/400).
- After the first model request the slice never falls back (that would repeat a paid request). What it cannot handle then ends the run with `pi stopped: ... not supported by the Rust port yet`; the list is in `session.rs`'s module doc.
- Headers are in the contract (ADR-011): replay 400/400 at 27.0% after re-recording with headers hashed. `pi-env.sh` holds a lock, so runs are serialized.
- ADR-012, real setups: D1 done: `research/providers.md` (Anthropic Messages, key precedence), the fake `/v1/messages`, and 38 new cases (`anth-*`, `fake-key-*`). Replay is 434/434 for both the original and Rust; the fallback is 44.9% because the case set grew and the trap set was reshuffled. D3 done: tokio, hyper and rustls transport (`slice::http`), json events streamed per event, HTTPS with Node-style trust (webpki-roots plus NODE_EXTRA_CA_CERTS), and HTTP(S)_PROXY/NO_PROXY through CONNECT tunnels. Bash now reads stdout and stderr with one poller, as libuv does, which fixed a `tool-bash` order race (`tests/bash_order.rs`). Replay 434/434 twice. D2 done: API keys from `--api-key`, auth.json, models.json and the environment (`config/auth.rs`), the global settings.json keys pi writes (`config/settings.rs`), and the Anthropic Messages provider (`slice/anthropic.rs`). Replay 434/434 twice, fallback 21.9% (95/434).
- Q13 (real Anthropic use): message threads (`Threads`: create, continue with only the new messages, the once-only resend on a thread rejection, off after an endpoint rejects threads), the default model's effort markers, in-place system messages and inline tool changes with the deferred placeholder, provider-level `compat` in models.json, V8's `Unexpected token` JSON.parse messages, and the `argumentsError` check before tool validation. A real install with only `ANTHROPIC_API_KEY` now runs in Rust; it was checked in pi-env up to the network call (dead proxy), where both print the same error. 26 new cases (`anth-thread-*`, `anth-default-*`, and the fake-provider words REDACTED, EMPTYSIG, NOSTOP, NOSTOPREASON, REFUSAL, SPLIT, SLOW, ERRTEXT, plus malformed tool JSON). Replay 460/460 for the original and Rust, fallback 18.7% (86/460); every new case runs in Rust. Not recorded: MAXTOK, because a recoverable `length` stop compacts and compaction is not ported (Rust stops with an error there). Still declined: fallback models (`claude-fable-5`), OpenRouter, Copilot, `model.headers`, cost tiers.
- Known flake: `example-037-resume` (a TUI race in the original under load; ADR-003 snapshot cases will replace it).
- Limit: the glue claims a case only in a clean setup (no provider keys, a minimal agent dir, no project `.pi`). Real installs still fall back until settings, auth and resources are ported.

## Research (pending; a unit that needs a topic waits for its file in `research/`)
- providers: Anthropic Messages and key precedence done (`research/providers.md`); OpenAI Responses, Google GenAI, Bedrock SigV4 + event stream pending (packages/ai, ADR-005)
- extension-host: JSON-RPC protocol for the Node extension host (core/extensions, ADR-002)
- tui: done, `research/tui.md` (ADR-013: pi-tui's two renderers ported line for line; rustix termios with libuv's raw flags, signal-hook and windows-sys for primitives, crossterm only for the size). Harness: a pty driver that answers pi's terminal queries from a fixed profile, compares screen state per checkpoint (`@xterm/headless`) plus the control sequences outside frames, cases in `tui-cases/`. Built: `tui-harness/` (Python pty driver, `@xterm/headless` screens; `record`/`replay [--build]`), 22 cases in `tui-cases/` (11 scenarios x fullscreen and regular). The original replays 22/22 three times in a row; the Rust front door 22/22.
- codemode: rquickjs vs quickjs-wasi semantics (packages/codemode)

## Units (145, 123618 lines), by wave

State: `open`, `claimed by <session> <date>`, `done (gate, replay)`, `deferred: <why>`. End state of every unit: scaffold (bindings deleted at the lift); this CLI version has no `bridge --end-state` flag, so it is recorded here.

| wave | unit | lines | analyze | state |
|---|---|---|---|---|
| 0 | `packages/ai/scripts/` | 399 | ready | deferred: dev scripts, not in pi's runtime |
| 0 | `packages/ai/src/session-resources.ts` | 21 | ready | deferred: every export takes or calls JS callbacks; port with its caller |
| 0 | `packages/codemode/src/identifier.ts` | 8 | ready | done (gate pass, 261/261) |
| 0 | `packages/codemode/src/source.ts` | 93 | ready | done (gate pass, 305/305; CodemodeSourceError class kept in TS) |
| 0 | `packages/codemode/src/wasm.ts` | 22 | ready | deferred: waits for codemode research |
| 0 | `packages/coding-agent/src/core/export-html/vendor/` | 1279 | caution | deferred: vendored browser JS embedded in the HTML export; stays an asset |
| 0 | `packages/coding-agent/src/experimental/` | 75 | ready | deferred: no bridgeable exports; port with its caller |
| 0 | `packages/mcp/src/auth-provider.ts` | 11 | ready | deferred: types only; port with its caller |
| 0 | `packages/mcp/src/config.ts` | 152 | ready | done (gate pass, 229/229; validateMcpServerConfig kept: callback option) |
| 0 | `packages/mcp/src/input-schema.ts` | 7 | ready | done (gate pass, 226/226, 1 known-diff per ADR-008) |
| 0 | `packages/mcp/src/naming.ts` | 19 | ready | done (gate pass, 491/491; createMcpToolName kept: callback) |
| 0 | `packages/mcp/src/protocol/` | 297 | ready | done (gate pass, 830/830; error classes and toError kept in TS) |
| 0 | `packages/mcp/src/result-schema.ts` | 55 | ready | done (gate pass, 230/230) |
| 0 | `packages/schema/src/builders.ts` | 149 | ready | deferred: TypeBox builders; needs a schema-type decision (research) |
| 0 | `packages/schema/src/formats/typebox/idna/pattern/` | 68 | ready | deferred: no exports; port with schema formats |
| 0 | `packages/schema/src/shared.ts` | 20 | ready | deferred: returns RegExp / reads a JS Map; port with its caller |
| 0 | `packages/schema/src/typebox-static.ts` | 71 | ready | deferred: types only; cycle with builders.ts |
| 0 | `packages/schema/src/types.ts` | 19 | ready | deferred: types only |
| 0 | `packages/telemetry/src/index.ts` | 387 | ready | deferred: JS-shaped cycle; port as one Rust module with the agent loop |
| 0 | `packages/telemetry/src/memory.ts` | 429 | ready | deferred: telemetry cycle |
| 0 | `packages/telemetry/src/metrics.ts` | 119 | caution | deferred: telemetry cycle |
| 0 | `packages/telemetry/src/noop.ts` | 28 | ready | deferred: telemetry cycle |
| 0 | `packages/tui/native/win32/` | 205 | ready | deferred: native Windows helper; check against crossterm (tui research) |
| 0 | `packages/tui/src/fuzzy.ts` | 114 | ready | done (gate pass, 412/412; fuzzyFilter kept: callback) |
| 0 | `packages/tui/src/keys.ts` | 1173 | ready | done (gate pass, 43812/43812; `Key` const object still TS) |
| 0 | `packages/tui/src/kill-ring.ts` | 24 | caution | done (gate pass, 3294/3294 through `editor-helpers-wrap/wrap.ts`, `editor-helpers-rs`; ICU 79.1's word rules (`data/word.brk`) and dictionary engines (Thai, Lao, Khmer, Burmese, CJ) ported, Q20) |
| 0 | `packages/tui/src/native-module-path.ts` | 25 | caution | deferred: Node native-module lookup, no Rust counterpart |
| 0 | `packages/tui/src/program-resume.ts` | 49 | ready | done (gate pass, 475/475; takeProgramResumeToken kept: mutates caller env) |
| 0 | `packages/tui/src/stdin-buffer.ts` | 315 | caution | done (gate pass, 2225/2225 through `stdin-buffer-wrap/wrap.ts`, ADR-015; fake timers; lone surrogates as UTF-16 arrays) |
| 0 | `packages/tui/src/terminal-colors.ts` | 72 | ready | done (gate pass, 473/473 cases; not wired: no command until the TUI unit) |
| 0 | `packages/tui/src/undo-stack.ts` | 15 | caution | done (gate pass, 3294/3294 through `editor-helpers-wrap/wrap.ts`, `editor-helpers-rs`; ICU 79.1's word rules (`data/word.brk`) and dictionary engines (Thai, Lao, Khmer, Burmese, CJ) ported, Q20) |
| 0 | `packages/tui/src/utils.ts` | 1184 | caution | done (gate pass, 19279/19279; segmenter getters and applyBackgroundToLine kept in TS) |
| 0 | `packages/tui/src/wheel-scroll.ts` | 55 | ready | done (gate pass, 234/234) |
| 1 | `packages/codemode/src/types.ts` | 110 | ready | deferred: types only |
| 1 | `packages/mcp/src/oauth/` | 1696 | caution | done (gate pass, 2424/2424, 2 known-diffs per ADR-008; network, URL-returning and error-class exports kept in TS) |
| 1 | `packages/mcp/src/output-limit.ts` | 47 | caution | deferred: JS-shaped; port with the MCP client |
| 1 | `packages/mcp/src/transports/` | 908 | caution | deferred: process spawn and HTTP streams; port with the MCP client as one Rust module |
| 1 | `packages/schema/src/checks.ts` | 470 | ready | done (gate pass, 1665/1665; check factories kept: closures; error messages approximate) |
| 1 | `packages/schema/src/formats/typebox/idna/format/` | 203 | ready | done (gate pass, 2388/2388) |
| 1 | `packages/schema/src/resolver.ts` | 160 | ready | done (gate pass, 1837/1837; Resolver class kept: identity-keyed maps) |
| 1 | `packages/telemetry/src/render.ts` | 57 | ready | done (gate pass, 236/236) |
| 1 | `packages/telemetry/src/testing/` | 381 | caution | deferred: test helper, not in pi's runtime |
| 1 | `packages/tui/src/autocomplete.ts` | 682 | caution | done (gate pass, 867/867, `autocomplete-rs` through `autocomplete-wrap/wrap.ts`: real temp trees, a scripted fake `fd`) |
| 1 | `packages/tui/src/keybindings.ts` | 301 | ready | done (gate pass, 236/236; global manager getters and getSelectPageIndex kept) |
| 1 | `packages/tui/src/latex.ts` | 1423 | caution | done (gate pass, 1276/1276; nesting limit 256) |
| 1 | `packages/tui/src/native-platform.ts` | 49 | caution | deferred: Node native-module glue |
| 1 | `packages/tui/src/oklab.ts` | 166 | ready | done (gate pass, 2524/2524 bit for bit on macOS arm64 only) |
| 1 | `packages/tui/src/program-status.ts` | 33 | ready | done (gate pass, 493/493) |
| 1 | `packages/tui/src/word-navigation.ts` | 76 | caution | done (gate pass, 3294/3294 through `editor-helpers-wrap/wrap.ts`, `editor-helpers-rs`; ICU 79.1's word rules (`data/word.brk`) and dictionary engines (Thai, Lao, Khmer, Burmese, CJ) ported, Q20) |
| 2 | `packages/codemode/src/declarations.ts` | 283 | ready | done (gate pass, 763/763; `renderDeclarations`, `renderToolSignature`, `renderToolSample` stay in TS: they take tools with `execute` callbacks; 4.2x slower through napi) |
| 2 | `packages/codemode/src/runtime/` | 1517 | caution | deferred: QuickJS wasm VM in worker threads; needs research/codemode.md and a decision on embedding QuickJS |
| 2 | `packages/mcp/src/client.ts` | 549 | caution | deferred: async and callback-shaped; port with mcp/protocol and mcp/transports |
| 2 | `packages/mcp/src/model-content.ts` | 60 | caution | deferred: async with a saveOutput callback; port with its caller (the MCP tool adapter) |
| 2 | `packages/mcp/src/testing/` | 1 | ready | deferred: test fixture, re-exports the in-memory transport |
| 2 | `packages/schema/src/annotations.ts` | 169 | ready | done (gate pass, 7/7; only `newAnnotations`, `ANNOTATING_TRUE/FALSE` cross the bridge; the 13 closure exports stay in TS, port them with the validator compiler; 5.8x slower through napi, do not enable for speed) |
| 2 | `packages/schema/src/formats/typebox/idna/label/` | 131 | ready | done (gate pass, 2132/2132; Unicode 18 tables from `icu_properties` to match Node 26 / ICU 79; 1.2x faster overall, `IsAsciiLabel` 3.2x slower through napi) |
| 2 | `packages/tui/src/colors.ts` | 305 | ready | done (gate pass, 3531/3531, 9 by binding-only known-diffs under ADR-008: the generated wire writer turns `colorToRgb`'s undefined into an object; not wired: no command until the TUI unit; 1.5x slower through napi) |
| 2 | `packages/tui/src/native-modifiers.ts` | 11 | ready | deferred: wraps the native platform helper; port with native-platform.ts |
| 3 | `packages/codemode/src/index.ts` | 66 | ready | deferred: barrel (re-exports only); nothing to port before the lift |
| 3 | `packages/codemode/src/portable.ts` | 47 | ready | deferred: no exports; wraps the deferred runtime/ and wasm.ts |
| 3 | `packages/mcp/src/index.ts` | 98 | ready | deferred: barrel (re-exports only); nothing to port before the lift |
| 3 | `packages/schema/src/compiler.ts` | 551 | caution | done (validator cluster, ADR-014: rust/schema-validator-rs, gate pass, 13314/13314, 4 by binding-only known-diffs under ADR-008; recorded through rust/schema-validator/check.ts with the JSON-Schema-Test-Suite 2020-12 and draft 7 and pi's tool schemas; `pattern` on the `regress` ECMAScript engine; 2.1x slower through napi because each call compiles) |
| 3 | `packages/schema/src/formats/typebox/idna/` | 98 | ready | done (gate pass, 883/883; Unicode 18 via icu_properties and icu_normalizer; 2.0x faster) |
| 3 | `packages/tui/src/terminal-image.ts` | 647 | ready | done (gate pass, 9839/9839; 15 pure exports ported; 18 stay in TS: module state (capabilities, cell size, kitty image registry), env, Math.random; port those with the TUI; 14.9x slower through napi). The stateful parts: done (gate pass, 2975/2975, `terminal-image-state-rs` through `terminal-image-wrap/wrap.ts`, with `components/image.ts`) |
| 3 | `packages/tui/src/terminal.ts` | 442 | ready | done in `tui-rs` (`terminal.rs`, `runtime.rs`; step 10), checked by the pty harness: 10/22 TUI cases under `PI_RUST_TUI=1`; suspend (SIGTSTP/SIGCONT) and Windows open |
| 4 | `packages/codemode/src/cloudflare.ts` | 27 | caution | deferred: Cloudflare Workers DurableObject with QuickJS wasm; port with codemode runtime/ |
| 4 | `packages/schema/src/coerce.ts` | 472 | ready | done (validator cluster, ADR-014: rust/schema-validator-rs, gate pass, 13314/13314, 4 by binding-only known-diffs under ADR-008; recorded through rust/schema-validator/check.ts with the JSON-Schema-Test-Suite 2020-12 and draft 7 and pi's tool schemas; `pattern` on the `regress` ECMAScript engine; 2.1x slower through napi because each call compiles) |
| 4 | `packages/schema/src/explain.ts` | 358 | ready | done (validator cluster, ADR-014: rust/schema-validator-rs, gate pass, 13314/13314, 4 by binding-only known-diffs under ADR-008; recorded through rust/schema-validator/check.ts with the JSON-Schema-Test-Suite 2020-12 and draft 7 and pi's tool schemas; `pattern` on the `regress` ECMAScript engine; 2.1x slower through napi because each call compiles) |
| 4 | `packages/schema/src/formats/typebox/` | 530 | ready | done (gate pass, 36422/36422; all 21 checks incl. a hand-written V8 `u`-mode regex validator and `URL.canParse` on the `url` crate with 3 ada patches; Unicode 18 via ICU4X) |
| 4 | `packages/tui/src/tui.ts` | 1221 | caution | partly: pure parts (overlays, layout, compositing, focus, input routing, cursor and line-reset steps) pass gate, 1196/1196, `tui-core-rs`; scheduling, colour query, start/stop in `tui-rs` (step 10); open: overlays, mouse dispatch, cell size |
| 5 | `packages/schema/src/formats/` | 45 | ready | open |
| 5 | `packages/schema/src/validator.ts` | 62 | caution | done (validator cluster, ADR-014: rust/schema-validator-rs, gate pass, 13314/13314, 4 by binding-only known-diffs under ADR-008; recorded through rust/schema-validator/check.ts with the JSON-Schema-Test-Suite 2020-12 and draft 7 and pi's tool schemas; `pattern` on the `regress` ECMAScript engine; 2.1x slower through napi because each call compiles) |
| 5 | `packages/tui/src/editor-component.ts` | 16 | ready | done: an interface only; `Editor` (`editor-rs`) implements it |
| 5 | `packages/tui/src/layout-node.ts` | 42 | caution | done (gate pass, 255/255, `layout-rs`) |
| 5 | `packages/tui/src/tui-main-screen.ts` | 535 | caution | done (gate pass, 1495/1495 byte for byte, `main-screen-rs` through `main-screen-wrap/wrap.ts`; frames via `renderNow`, scheduling is step 10; `PI_TUI_DEBUG` not ported) |
| 6 | `packages/schema/src/index.ts` | 33 | ready | open |
| 6 | `packages/tui/src/components/` | 4467 | caution | partly done: text, truncated-text, spacer, box, stacks, loaders, alt-screen-flash, mouse-region (gate pass, 1480/1480, `components-rs`, with tui.ts's Container, renderChildLines, mouse dispatch and compositeTuiLine); select-list, settings-list, input (gate pass, 4571/4571, `list-input-rs`); image (`terminal-image-state-rs`); markdown with marked 18.0.11's lexer and the CJK emStrong (gate pass, 7129/7129, `markdown-rs`, ADR-016). editor (gate pass, 1662/1662, `editor-rs`). scroll-view (`layout-rs`). All 18 done |
| 7 | `packages/ai/src/api/` | 12066 | blocked | open |
| 7 | `packages/ai/src/auth/` | 415 | blocked | open |
| 7 | `packages/ai/src/auth/oauth/` | 2681 | blocked | open |
| 7 | `packages/ai/src/env-api-keys.ts` | 145 | blocked | open |
| 7 | `packages/ai/src/model-catalog.ts` | 69 | caution | open |
| 7 | `packages/ai/src/models-store.ts` | 31 | caution | open |
| 7 | `packages/ai/src/models.generated.ts` | 310 | ready | open |
| 7 | `packages/ai/src/models.ts` | 1060 | caution | open |
| 7 | `packages/ai/src/providers/` | 3513 | caution | open |
| 7 | `packages/ai/src/telemetry.ts` | 202 | caution | open |
| 7 | `packages/ai/src/types.ts` | 577 | ready | open |
| 7 | `packages/ai/src/utils/` | 2280 | caution | open |
| 7 | `packages/tui/src/alt-screen-search.ts` | 289 | ready | done (gate pass, 255/255, `layout-rs`; next/prev and highlighting live in tui-alt-screen.ts) |
| 7 | `packages/tui/src/layout.ts` | 417 | caution | done (gate pass, 255/255, `layout-rs` through `layout-wrap/wrap.ts`) |
| 8 | `packages/ai/catalog/` | 536 | ready | open |
| 8 | `packages/ai/catalog/families/` | 340 | ready | open |
| 8 | `packages/ai/catalog/providers/` | 1816 | caution | open |
| 8 | `packages/ai/catalog/sources/` | 525 | ready | open |
| 8 | `packages/ai/src/bedrock-provider.ts` | 5 | ready | open |
| 8 | `packages/ai/src/bun-oauth.ts` | 23 | ready | open |
| 8 | `packages/ai/src/cache-warming.ts` | 77 | ready | open |
| 8 | `packages/ai/src/compat/` | 36 | ready | open |
| 8 | `packages/ai/src/image-models.ts` | 34 | ready | open |
| 8 | `packages/ai/src/images-api-registry.ts` | 45 | caution | open |
| 8 | `packages/ai/src/lazy-bedrock-provider.ts` | 4 | ready | open |
| 8 | `packages/ai/src/lazy-oauth.ts` | 14 | ready | open |
| 8 | `packages/ai/src/legacy-api-aliases.ts` | 83 | ready | open |
| 8 | `packages/tui/src/tui-alt-screen.ts` | 1637 | caution | done (gate pass, 483/483 byte for byte, `alt-screen-rs` through `alt-screen-wrap/wrap.ts`; recorded scheduling, the real 16 ms throttle is step 10) |
| 9 | `packages/ai/src/index.ts` | 45 | ready | open |
| 9 | `packages/ai/src/oauth.ts` | 9 | ready | open |
| 9 | `packages/ai/src/providers/images/` | 50 | ready | open |
| 9 | `packages/tui/src/index.ts` | 187 | ready | open |
| 10 | `packages/agent/src/proxy.ts` | 320 | caution | open |
| 10 | `packages/agent/src/types.ts` | 165 | ready | open |
| 10 | `packages/ai/src/cli.ts` | 115 | ready | open |
| 10 | `packages/ai/src/images.ts` | 18 | caution | open |
| 10 | `packages/coding-agent/src/config.ts` | 510 | ready | open |
| 10 | `packages/coding-agent/src/utils/` | 3069 | caution | partly: `syntax-highlight.ts` + `html.ts` with highlight.js 10.7.3 and all 191 grammars (`syntax-highlight-rs`, ADR-016): gate pass, 1715/1715; Q22: highlight.js's `core.js` runs from the byte-identical copy `syntax-highlight-wrap/vendor/core.js`, so `size` counts it (1.6x) |
| 11 | `packages/agent/src/stream-fn.ts` | 11 | caution | open |
| 11 | `packages/ai/src/compat.ts` | 247 | ready | open |
| 12 | `packages/agent/src/agent-loop.ts` | 775 | caution | open |
| 13 | `packages/agent/src/agent.ts` | 497 | caution | open |
| 14 | `packages/agent/src/index.ts` | 5 | ready | open |
| 15 | `packages/coding-agent/src/cli/` | 1736 | caution | open |
| 15 | `packages/coding-agent/src/core/` | 19388 | caution | open |
| 15 | `packages/coding-agent/src/core/compaction/` | 1171 | caution | open |
| 15 | `packages/coding-agent/src/core/export-html/` | 2172 | caution | open |
| 15 | `packages/coding-agent/src/core/extensions/` | 3642 | blocked | open |
| 15 | `packages/coding-agent/src/core/tools/` | 3247 | caution | open |
| 15 | `packages/coding-agent/src/core/tools/renderers/` | 899 | caution | open |
| 15 | `packages/coding-agent/src/extensions/` | 11 | ready | open |
| 15 | `packages/coding-agent/src/extensions/codemode/` | 1213 | caution | open |
| 15 | `packages/coding-agent/src/extensions/llama/` | 1481 | caution | open |
| 15 | `packages/coding-agent/src/extensions/mcp/` | 3166 | caution | open |
| 15 | `packages/coding-agent/src/extensions/tool-search/` | 254 | ready | open |
| 15 | `packages/coding-agent/src/index.ts` | 483 | ready | open |
| 15 | `packages/coding-agent/src/main.ts` | 929 | ready | open |
| 15 | `packages/coding-agent/src/migrations.ts` | 215 | ready | open |
| 15 | `packages/coding-agent/src/modes/` | 208 | ready | open |
| 15 | `packages/coding-agent/src/modes/interactive/` | 7127 | caution | slice 1 (ADR-017, `main-rs/src/port/slice/interactive/`): startup, resize, SIGTERM/SIGHUP, double Ctrl+C exit, transcript on exit, both renderers; slice 2: prompt submission and streamed reply; slice 3: tool rows (read, bash, ls; grep, find, write, edit since), slash autocomplete, Escape abort; slice 4a: session files and resume, the git branch, truecolor; slice 4b: `/quit`, `/hotkeys`, `/name`, `/session`, `/new`, `/changelog` (102/102 TUI cases in Rust); Ctrl+O expands the header and the tool rows; Shift+Tab cycles the thinking level; `!`/`!!` commands; open: the other 18 slash commands, cache warming, other tool rows, `--resume` picker |
| 15 | `packages/coding-agent/src/modes/interactive/components/` | 10010 | caution | open |
| 15 | `packages/coding-agent/src/modes/interactive/theme/` | 1794 | caution | partly: the `system` theme in 256 colours and the theme controller's colour query (slice 1) |
| 15 | `packages/coding-agent/src/modes/rpc/` | 1240 | caution | open |
| 15 | `packages/coding-agent/src/package-manager-cli.ts` | 1128 | ready | open |
| 16 | `packages/coding-agent/scripts/` | 301 | ready | open |
| 16 | `packages/coding-agent/src/cli.ts` | 5 | ready | open |
| 16 | `packages/coding-agent/src/rpc-entry.ts` | 10 | ready | open |
| 17 | `packages/coding-agent/src/bun/` | 31 | ready | open |

## Open questions
- Which TUI cases count as the contract (ADR-003 screen snapshots): not recorded yet.

## Out of scope
- apps/p2, apps/p3, apps/p2-mac, packages/chord, packages/durable, packages/env, packages/evals (ADR-001).
