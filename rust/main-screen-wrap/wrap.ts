// Plain-data entry point of pi-tui's `TuiMainScreen` (`tui-main-screen.ts`), the main-screen differential renderer,
// for recording its Rust port (ADR-015, research/tui.md section 7 step 8). A scaffold: deleted at the lift.
//
// Each call builds a real `TuiMainScreen` over a capturing fake terminal: every `write` and every other terminal call
// is recorded in order (`columns`/`rows` come from the call and change with `resize`). Frames are rendered
// synchronously through `renderNow` (the `render` op); `requestRender` is replaced by a recorder, so no `nextTick`
// or timer is ever scheduled (scheduling is step 10). `start()` is not called (step 10 too); `stop()` and the exit
// restore handler are ops.
//
// Fresh module state per call: `terminal-image.ts` (whose Kitty image registry has no reset export), `tui.ts` and
// `tui-main-screen.ts` are loaded anew per call through a module hook, as `terminal-image-wrap` does. While the call
// runs, `TERMUX_VERSION`, `PI_TUI_DEBUG` and `PI_TUI_DEBUG_REDRAW` are unset, then `env` is applied; `TMPDIR` (which
// `os.tmpdir()` reads) is `<dir>/tmp`, where `<dir>` is a fresh temp dir; `new Date()` is 2026-11-28T00:00:00.000Z.
// All are restored and the dir removed afterwards. Paths in messages read `<dir>` for it.

import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { registerHooks } from "node:module";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
// Static imports name the sources this wrapper drives; each call runs fresh copies of them (below).
import * as terminalImageModule from "../../packages/tui/src/terminal-image.ts";
import type { KittyImageMetadata } from "../../packages/tui/src/terminal-image.ts";
import type { Component, OverlayHandle, OverlayOptions, Terminal } from "../../packages/tui/src/tui.ts";
import { Container } from "../../packages/tui/src/tui.ts";
import * as mainScreenModule from "../../packages/tui/src/tui-main-screen.ts";
import type { TuiMainScreenRenderState } from "../../packages/tui/src/tui-main-screen.ts";

const SRC = new URL("../../packages/tui/src/", import.meta.url).href;
const FRESH = new URL("./.fresh/", import.meta.url).href;
const FRESH_FILES = new Set([`${SRC}terminal-image.ts`, `${SRC}tui.ts`, `${SRC}tui-main-screen.ts`]);
const real = (url: string | undefined) => (url?.startsWith(FRESH) ? SRC + url.slice(FRESH.length).replace(/^\d+\//, "") : url);
registerHooks({
	resolve(specifier, context, next) {
		const marked = /^(.*)\?fresh=(\d+)$/.exec(specifier);
		const call = marked ? marked[2] : context.parentURL?.startsWith(FRESH) ? /^\d+/.exec(context.parentURL.slice(FRESH.length))?.[0] : undefined;
		const resolved = next(marked ? marked[1]! : specifier, { ...context, parentURL: real(context.parentURL) });
		return call && FRESH_FILES.has(resolved.url) ? { ...resolved, url: `${FRESH}${call}/${resolved.url.slice(SRC.length)}` } : resolved;
	},
	load(url, context, next) {
		if (!url.startsWith(FRESH)) return next(url, context);
		return { format: "module-typescript", source: readFileSync(new URL(real(url)!)), shortCircuit: true };
	},
});
const require = createRequire(import.meta.url);
let calls = 0;
const NOW = Date.UTC(2026, 10, 28);
const ENV_KEYS = ["TERMUX_VERSION", "PI_TUI_DEBUG", "PI_TUI_DEBUG_REDRAW", "TMPDIR"];

/**
 * A component. Nodes get ids in preorder from 0; `add` ops continue the count. `children` makes a `Container`.
 * `lines` (`%w` becomes the render width) are drawn `repeat` times; `focusedLines` instead while `focused` is true.
 * `focusable` gives it a `focused` field.
 */
export interface Spec {
	readonly lines?: string[];
	readonly repeat?: number;
	readonly focusedLines?: string[];
	readonly focusable?: boolean;
	readonly children?: Spec[];
}

/** `OverlayOptions`, with `visible` as the smallest terminal size it shows at. */
export interface Options {
	readonly width?: number | string;
	readonly minWidth?: number;
	readonly maxHeight?: number | string;
	readonly anchor?: string;
	readonly offsetX?: number;
	readonly offsetY?: number;
	readonly row?: number | string;
	readonly col?: number | string;
	readonly margin?: number | { top?: number; right?: number; bottom?: number; left?: number };
	readonly visible?: { cols?: number; rows?: number };
	readonly nonCapturing?: boolean;
}

/**
 * `logDirectory` is relative to `<dir>` (absent: undefined, so crash logs go to `os.tmpdir()`). `files` are created
 * under `<dir>` first; a key ending in `/` is a directory.
 */
export interface Setup {
	readonly cols: number;
	readonly rows: number;
	readonly showHardwareCursor?: boolean;
	readonly logDirectory?: string;
	readonly env?: Record<string, string>;
	readonly files?: Record<string, string>;
}

/**
 * One step. `id` names a component, `h` an overlay handle in show order. `unfocus` with `target` (a component id or
 * null) passes it as the option; without, it passes no options.
 */
export interface Op {
	readonly op:
		| "add"
		| "remove"
		| "setLines"
		| "show"
		| "hide"
		| "setHidden"
		| "focus"
		| "unfocus"
		| "hideOverlay"
		| "setFocus"
		| "resize"
		| "showCursor"
		| "clearOnShrink"
		| "register"
		| "render"
		| "stop"
		| "exit"
		| "state"
		| "restore";
	readonly id?: number | null;
	readonly to?: number;
	readonly node?: Spec;
	readonly options?: Options;
	readonly h?: number;
	readonly hidden?: boolean;
	readonly target?: number | null;
	readonly cols?: number;
	readonly rows?: number;
	readonly on?: boolean;
	readonly lines?: string[];
	readonly force?: boolean;
	readonly preserveScreen?: boolean;
	readonly metadata?: KittyImageMetadata;
	readonly state?: TuiMainScreenRenderState;
}

/**
 * Per op `[op, ...observed]`, where observed is, in order: `["write", data, chunks]` for consecutive writes (joined,
 * with their count), `[method, ...args]` for other terminal calls, `["requestRender", force]`, `["error", message]` (what an op threw)
 * and the op's result (`["renderState", state, fullRedraws]`). Last, `["files", {path: content, "dir/": null}]`.
 */
export type Event = unknown[];

/** Builds a `TuiMainScreen` of `setup` with `roots` as its children, runs `ops`, and returns what was observed. */
export function mainScreen(setup: Setup, roots: Spec[], ops: Op[]): Event[] {
	calls += 1;
	const ti = require(`../../packages/tui/src/terminal-image.ts?fresh=${calls}`) as typeof terminalImageModule;
	const ms = require(`../../packages/tui/src/tui-main-screen.ts?fresh=${calls}`) as typeof mainScreenModule;
	const dir = mkdtempSync(join(tmpdir(), "main-screen-"));
	const norm = (s: string) => s.replaceAll(dir, "<dir>");
	const savedEnv = ENV_KEYS.map((k) => [k, process.env[k]] as const);
	const RealDate = Date;
	const out: Event[] = [];
	let current: Event[] = [];
	const record = (e: Event) => current.push(e);
	try {
		for (const k of ENV_KEYS) delete process.env[k];
		for (const [k, v] of Object.entries(setup.env ?? {})) process.env[k] = v;
		process.env.TMPDIR = join(dir, "tmp");
		globalThis.Date = class extends RealDate {
			constructor(...args: unknown[]) {
				if (args.length === 0) super(NOW);
				else super(...(args as [number]));
			}
			static override now() {
				return NOW;
			}
		} as DateConstructor;
		for (const [p, content] of Object.entries(setup.files ?? {})) {
			if (p.endsWith("/")) mkdirSync(join(dir, p), { recursive: true });
			else {
				mkdirSync(dirname(join(dir, p)), { recursive: true });
				writeFileSync(join(dir, p), content);
			}
		}

		const size = { columns: setup.cols, rows: setup.rows };
		const terminal = new Proxy(size, {
			get(target, prop) {
				if (prop === "columns" || prop === "rows") return target[prop];
				if (prop === "kittyProtocolActive") return false;
				if (typeof prop !== "string" || prop === "then") return undefined;
				return (...args: unknown[]) => {
					const last = current[current.length - 1];
					if (prop === "write" && last?.[0] === "write") {
						last[1] += String(args[0]);
						(last[2] as number)++;
					} else record(prop === "write" ? ["write", String(args[0]), 1] : [prop, ...args]);
				};
			},
		}) as unknown as Terminal;

		class Main extends ms.TuiMainScreen {
			override requestRender(force = false): void {
				record(["requestRender", force]);
			}
		}
		const logDirectory = setup.logDirectory === undefined ? undefined : join(dir, setup.logDirectory);
		const ui = new Main(terminal, setup.showHardwareCursor, logDirectory);
		const nodes: Component[] = [];
		const handles: OverlayHandle[] = [];

		const build = (n: Spec): Component => {
			const id = nodes.length;
			nodes.push(undefined as unknown as Component);
			let c: any;
			if (n.children) {
				c = new Container();
				for (const k of n.children) c.addChild(build(k));
			} else {
				const times = n.repeat ?? 1;
				c = {
					lines: n.lines ?? [],
					render: (width: number) => {
						const lines = (c.focused === true && n.focusedLines ? n.focusedLines : (c.lines as string[])).map((l) =>
							l.replaceAll("%w", String(width)),
						);
						return times === 1 ? lines : Array.from({ length: times }, () => lines).flat();
					},
					invalidate: () => {},
				};
			}
			if (n.focusable) c.focused = false;
			nodes[id] = c;
			return c;
		};
		const options = (o: Options | undefined): OverlayOptions | undefined => {
			if (o?.visible === undefined) return o as OverlayOptions | undefined;
			const { cols = 0, rows = 0 } = o.visible;
			return { ...o, visible: (w: number, h: number) => w >= cols && h >= rows } as OverlayOptions;
		};

		for (const r of roots) ui.addChild(build(r));
		for (const o of ops) {
			current = [o.op];
			out.push(current);
			try {
				switch (o.op) {
					case "add": {
						const c = build(o.node!);
						if (o.to === undefined) ui.addChild(c);
						else (nodes[o.to] as Container).addChild(c);
						break;
					}
					case "remove":
						if (o.to === undefined) ui.removeChild(nodes[o.id!]!);
						else (nodes[o.to] as Container).removeChild(nodes[o.id!]!);
						break;
					case "setLines":
						(nodes[o.id!] as any).lines = o.lines!;
						break;
					case "show":
						handles.push(ui.showOverlay(nodes[o.id!]!, options(o.options)));
						break;
					case "hide":
						handles[o.h ?? 0]!.hide();
						break;
					case "setHidden":
						handles[o.h ?? 0]!.setHidden(o.hidden!);
						break;
					case "focus":
						handles[o.h ?? 0]!.focus();
						break;
					case "unfocus":
						if ("target" in o) handles[o.h ?? 0]!.unfocus({ target: o.target === null || o.target === undefined ? null : nodes[o.target]! });
						else handles[o.h ?? 0]!.unfocus();
						break;
					case "hideOverlay":
						ui.hideOverlay();
						break;
					case "setFocus":
						ui.setFocus(o.id === null || o.id === undefined ? null : nodes[o.id]!);
						break;
					case "resize":
						size.columns = o.cols!;
						size.rows = o.rows!;
						break;
					case "showCursor":
						ui.setShowHardwareCursor(o.on!);
						break;
					case "clearOnShrink":
						ui.setClearOnShrink(o.on!);
						break;
					case "register":
						ti.registerKittyImageMetadata(o.metadata!);
						break;
					case "render":
						ui.renderNow(o.force);
						break;
					case "stop":
						ui.stop(o.preserveScreen === undefined ? undefined : { preserveScreen: o.preserveScreen });
						break;
					case "exit":
						(ui as any).exitRestoreHandler();
						break;
					case "state":
						record(["renderState", ui.captureRenderState(), ui.fullRedraws]);
						break;
					case "restore":
						ui.restoreRenderState(o.state!);
						break;
				}
			} catch (error) {
				record(["error", norm(String((error as Error)?.message ?? error))]);
			}
		}

		const files: Record<string, string | null> = {};
		const walk = (rel: string) => {
			for (const name of readdirSync(join(dir, rel)).sort()) {
				const p = rel ? `${rel}/${name}` : name;
				if (statSync(join(dir, p)).isDirectory()) {
					files[`${p}/`] = null;
					walk(p);
				} else files[p] = norm(readFileSync(join(dir, p), "utf8"));
			}
		};
		walk("");
		out.push(["files", files]);
		return out;
	} finally {
		globalThis.Date = RealDate;
		for (const [k, v] of savedEnv) {
			if (v === undefined) delete process.env[k];
			else process.env[k] = v;
		}
		rmSync(dir, { recursive: true, force: true });
	}
}
