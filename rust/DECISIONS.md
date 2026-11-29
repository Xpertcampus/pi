# Decisions

## ADR-001: Port the pi CLI first
Status: accepted (2026-11-27)
Context: The repo is a monorepo (335K source lines): the `pi` CLI (`packages/coding-agent`), the p2 and p3 apps, p2-mac (Swift) and shared libraries.
Decision: The first migration is the `pi` CLI and the packages it depends on (`agent`, `ai`, `codemode`, `mcp`, `tui`, plus what they import). p2 and p3 are a later, separate migration; p2-mac is out of scope.
Consequences: UI `.tsx` units in `apps/` are out of scope here. Shared libraries are ported only as far as `pi` uses them.

## ADR-002: TS extensions run in a Node host process
Status: accepted (2026-11-27)
Context: Extensions are TypeScript loaded at runtime through `jiti` (`core/extensions/`), and they are public API (79 examples in `packages/coding-agent/examples/extensions`). No Rust crate loads TS.
Decision: The Rust core talks over JSON-RPC to a small Node host process that loads and runs the extensions. Node is needed only when an extension is installed.
Consequences: The extension API surface becomes a wire protocol that both sides must keep in step.

## ADR-003: Equivalence bar
Status: accepted (2026-11-27)
Decision: print, json and rpc modes must match byte for byte (stdout, stderr and exit code), after normalizing timestamps and UUIDs. The TUI is compared on normalized screen snapshots. Model API calls are recorded and replayed through the HTTP effect sink or fixtures; replay makes no real calls.
Consequences: Any other difference is a bug in the port, unless it is listed in a unit's `known-diffs.jsonl` with the user's approval.

## ADR-004: On-disk and wire formats stay the same
Status: accepted (2026-11-27)
Decision: Session JSONL files, `settings.json`, `models.json`, `auth.json`, environment variables, CLI flags and the RPC protocol do not change.
Consequences: The Rust app reads and writes existing user data in place, and the TS and Rust versions can run against the same agent directory.

## ADR-005: Providers over plain HTTP
Status: accepted (2026-11-27)
Context: The Anthropic, OpenAI, Google and Bedrock SDKs have no official Rust versions.
Decision: Each provider is plain HTTP with streamed responses, on `reqwest` and `tokio`. Bedrock signs its requests with SigV4.
Consequences: The SDK request and response shapes that `packages/ai` relies on are re-implemented, so they need research files citing the provider docs.

## ADR-006: Targets
Status: accepted (2026-11-27)
Decision: macOS, Linux and Windows, on stable Rust, shipped as a single binary.

## ADR-007: Checkpoints and cutover
Status: accepted (2026-11-27)
Decision: Stop for the user's go-ahead after each wave. The Rust binary runs alongside the TS version, which stays in place as reference until the user retires it.

## ADR-008: Accept binding-only differences for scaffold units
Status: accepted (2026-11-27)
Context: `mcp/src/input-schema.ts` differs on one case only because the generated JS wire reader drops a `__proto__` key that port.rs keeps, as the original does.
Decision: List it in `input-schema-rs/known-diffs.jsonl`. Scaffold bindings are deleted at the lift, where the Rust code is called directly.
Consequences: Applies only to differences that the bindings cause, never to differences in port.rs.

## ADR-009: Float tolerance for oklab
Status: accepted (2026-11-27)
Context: `oklab-rs` matched V8 bit for bit only by reproducing V8's cbrt, atan2 and hypot, and was verified only on macOS arm64. Its colours end as whole 0-255 values.
Decision: `oklab-rs` is recorded with `--float-tolerance 1e-9`. No other unit gets a tolerance without its own ADR.
Consequences: Linux and Windows builds can use the platform maths library. Integers and strings still match exactly.

## ADR-010: Port the print-mode slice before the remaining waves
Status: accepted (2026-11-27)
Context: Going bottom-up wave by wave wires no CLI command until waves 15-16, so integration problems surface late.
Decision: Next, port a vertical slice: `pi -p` in text and json modes, with openai-completions streaming, models.json, the system prompt, the built-in tools and session files, as one Rust crate (`rust/pi-core`) wired into the front door. The glue falls back to the original for any argument or setting the slice does not handle yet.
Consequences: The slice is checked by `app replay` on the CLI cases, not by unit `diff`. The remaining waves then fill in around it, and `pi-core` is the crate the lift grows from.

## ADR-011: Request headers in the contract
Status: accepted (2026-11-28)
Context: The original sends `accept`, `authorization`, `content-type` and pi's `user-agent: pi/<version> (<platform>; node/<version>; <arch>)`, plus the openai SDK's `x-stainless-*` headers and fetch transport headers (`accept-encoding`, `accept-language`, `sec-fetch-mode`, `connection`).
Decision: The fake provider hashes `accept`, `authorization`, `content-type` and `user-agent` together with the body. The runtime slot of `user-agent` is normalized, so the Rust binary sends `rust/<version>` there instead of claiming a Node version. The `x-stainless-*` and transport headers are left out of the contract, and the Rust port does not send them.
Consequences: Every recorded case changes its hash, so the cases are recorded again from the original.

## ADR-012: Widen the slice to real setups
Status: accepted (2026-11-28)
Decision: Next, the slice takes API keys from `auth.json` and the environment, HTTPS, and the Anthropic Messages provider (after `research/providers.md`), and streams json events as they happen (tokio).
Consequences: The fake provider gains an Anthropic Messages endpoint and HTTPS cases, so the slice's new paths are recorded before they are ported.

## ADR-013: Port pi-tui's renderer, not a Rust TUI library
Status: accepted (2026-11-28)
Context: ADR-003 compares TUI screens as snapshots. A Rust TUI library (ratatui and the like) draws with its own diffing and escape sequences, so its output would never match pi-tui's.
Decision: Port `packages/tui` (the differential renderer in `tui.ts`, components, terminal handling) line for line. Write `research/tui.md` and record TUI screen snapshots before porting `tui.ts`.
Consequences: Terminal crates are used only for primitives (raw mode, size, signals), not for drawing.

## ADR-014: Port pi-schema's validator as one unit
Status: accepted (2026-11-28, under Q17)
Context: `compiler.ts`, `coerce.ts`, `explain.ts` and `validator.ts` build and use JS closures (`Compiler`, `Coercer`, `Explainer`); no export takes and returns plain data, so none can be recorded alone.
Decision: Port them together with the closure parts of `checks.ts` and `annotations.ts` as one Rust validator, pulled forward from wave 5. Record it through a data-only wrapper module kept in `rust/` (it calls `compile(schema, options)` and returns plain results), with the JSON-Schema-Test-Suite and pi's tool schemas as inputs. The user's TS sources are not edited.
Consequences: The wrapper is a scaffold, deleted at the lift. `main-rs`'s `tools/schema.rs` (four keywords) is replaced by this validator when custom and MCP tools are ported.

## ADR-015: Record classes and components through data-only wrappers
Status: accepted (2026-11-28, under Q19; generalizes ADR-014)
Context: Most of `packages/tui` (and the editor helpers deferred in wave 0) are classes or components with state and callbacks; no export takes and returns plain data, so `record` cannot capture them.
Decision: For each such unit, write a small wrapper module in `rust/<unit>-wrap/` that drives the TS class from plain data (a list of operations in, the observable results out: returned values, emitted events, rendered lines, written bytes) and bridge that wrapper as the unit. Clocks, timers, randomness and spawned processes are injected or scripted by the wrapper. The user's TS sources are not edited.
Consequences: Wrappers are scaffolds, deleted at the lift. App-level TUI behavior (timing, the event loop, the real terminal) is checked by the TUI snapshot harness (`research/tui.md` section 6), not by wrappers.

## ADR-016: Port marked and highlight.js, not Rust Markdown or highlighting crates
Status: accepted (2026-11-28, Q21)
Context: Markdown and code blocks are on almost every screen. `pulldown-cmark` and `syntect` tokenize and colour differently from `marked` 18.0.11 (with `marked-cjk-friendly`) and highlight.js 10.7.3, so their output would differ.
Decision: Port marked's lexer and the CJK `emStrong` tokenizer line for line (`markdown-rs`). Port highlight.js's core line for line and convert all 191 language grammars to data with a script, with the grammars' JS regexes run on `regress` (ECMAScript semantics) and their JS callbacks ported by hand (`syntax-highlight-rs`).
Consequences: A large generated grammar file and a regex engine dependency. Upgrading marked or highlight.js means re-running the conversion and re-recording. Q22: so gate's `size` check counts the ported code, the highlight wrapper runs `core.js` from a byte-identical copy in `syntax-highlight-wrap/vendor/` and refuses to run if it differs from node_modules.

## ADR-017: Grow interactive mode in Rust slice by slice
Status: accepted (2026-11-28, Q23)
Context: An interactive session cannot hand over to the original halfway through: the screen, the terminal modes and the session state live in one process.
Decision: Merge the copied TUI code into one crate (`rust/tui-rs`) that the front door uses, add the real scheduler and terminal (step 10) on top, and port `modes/interactive` in slices (step 11). The front door runs an interactive session in Rust only when `PI_RUST_TUI=1` is set and the arguments and settings are within what is ported; otherwise it runs the original. Each slice is proven by `tui-harness replay --build "env PI_RUST_TUI=1 rust/app/target/debug/pi"` on `tui-cases/`, plus new cases for what it adds.
Consequences: Interactive mode stays on the original by default until a slice covers everything a user can reach in a session; then the opt-in flips to an opt-out. The unit crates keep their copies until the lift; new code goes in `tui-rs`.
