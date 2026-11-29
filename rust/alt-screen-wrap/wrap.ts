// Plain-data entry point of pi-tui's `TuiAltScreen` (`tui-alt-screen.ts`), the default fullscreen renderer, for
// recording its Rust port (ADR-015, research/tui.md section 7 step 9). A scaffold: deleted at the lift.
//
// Each call builds a real `TuiAltScreen` over a capturing fake terminal: every `write` and every other terminal call
// is recorded in order (`columns`/`rows` come from the call and change with `resize`, which also calls the resize
// handler `start` passed, as `ProcessTerminal` does). Nothing is scheduled: `requestRender`, `requestViewRender` and
// the private `requestImmediateRender` are replaced by recorders that keep their effect on renderer state
// (`requestRender(true)` resets it; all but `requestViewRender` mark the content changed). The `render` op then runs
// `doRender()` as the throttle timer would; `renderNow` is `renderNow(force)`. Scheduling is step 10.
//
// Fresh module state per call: every module under `packages/tui/src` is loaded anew per call through a module hook
// (the Kitty registry, the capability cache and the class identities `dispatchMouseToLayout` compares). Capabilities
// are set (`setCapabilities`) from `setup.images` before the TUI is built; their detection is ported in
// terminal-image-state-rs. While the call runs, the env keys below are unset and `setup.env` applied,
// `process.platform` is `setup.platform` (default linux), and `setTimeout`/`setInterval` (and their clears),
// `Date.now()` and `performance.now()` run on a fake clock from 0 that moves only on `advance`. After each op the
// call waits for pending promise jobs (the `copySelection` callback's flash). All are restored afterwards.

import { readFileSync } from "node:fs";
import { createRequire, registerHooks } from "node:module";
// Static imports name the sources this wrapper drives; each call runs fresh copies of them (below).
import * as stackModule from "../../packages/tui/src/components/h-stack.ts";
import * as scrollModule from "../../packages/tui/src/components/scroll-view.ts";
import type { StackChild, StackEntry } from "../../packages/tui/src/components/stack.ts";
import * as vStackModule from "../../packages/tui/src/components/v-stack.ts";
import * as terminalImageModule from "../../packages/tui/src/terminal-image.ts";
import type { KittyImageMetadata } from "../../packages/tui/src/terminal-image.ts";
import * as tuiModule from "../../packages/tui/src/tui.ts";
import type { Component, OverlayHandle, OverlayOptions, Terminal, TuiMouseEvent, TuiMouseEventResult } from "../../packages/tui/src/tui.ts";
import * as altScreenModule from "../../packages/tui/src/tui-alt-screen.ts";

const SRC = new URL("../../packages/tui/src/", import.meta.url).href;
const FRESH = new URL("./.fresh/", import.meta.url).href;
const real = (url: string | undefined) => (url?.startsWith(FRESH) ? SRC + url.slice(FRESH.length).replace(/^\d+\//, "") : url);
registerHooks({
	resolve(specifier, context, next) {
		const marked = /^(.*)\?fresh=(\d+)$/.exec(specifier);
		const call = marked ? marked[2] : context.parentURL?.startsWith(FRESH) ? /^\d+/.exec(context.parentURL.slice(FRESH.length))?.[0] : undefined;
		const resolved = next(marked ? marked[1]! : specifier, { ...context, parentURL: real(context.parentURL) });
		return call && resolved.url.startsWith(SRC) ? { ...resolved, url: `${FRESH}${call}/${resolved.url.slice(SRC.length)}` } : resolved;
	},
	load(url, context, next) {
		if (!url.startsWith(FRESH)) return next(url, context);
		return { format: "module-typescript", source: readFileSync(new URL(real(url)!)), shortCircuit: true };
	},
});
const require = createRequire(import.meta.url);
let calls = 0;
const ENV_KEYS = ["TMUX", "ZELLIJ", "STY", "TERM", "TERM_PROGRAM", "SSH_CONNECTION", "SSH_CLIENT", "SSH_TTY", "WT_SESSION"];

/** `(s) => before + s + after`. */
export type Style = [string, string];

/**
 * A component. Nodes get ids in preorder from 0, roots first; `add` and `build` ops continue the count. Without
 * `type`, `children` makes a `Container` and anything else a leaf: `lines` (`%w` becomes the render width) drawn
 * `repeat` times, `focusedLines` instead while `focused` is true. `focusable` gives it a `focused` field, `input` a
 * `handleInput` that records its calls, `mouse` a `handleMouse` that records its calls and returns that result (null
 * for undefined). Stacks and scroll views take the options layout-wrap's do.
 */
export interface Spec {
	readonly type?: "container" | "vstack" | "hstack" | "scroll";
	readonly lines?: string[];
	readonly repeat?: number;
	readonly focusedLines?: string[];
	readonly focusable?: boolean;
	readonly input?: boolean;
	readonly capturesViewportInput?: boolean;
	readonly wantsKeyRelease?: boolean;
	readonly mouse?: TuiMouseEventResult | null;
	readonly children?: Child[];
	readonly gap?: number;
	readonly align?: "stretch" | "start" | "center" | "end";
	readonly child?: Spec;
	readonly follow?: "none" | "end";
	readonly primary?: boolean;
	readonly overscroll?: "chain" | "contain";
	readonly scrollbar?: "hidden" | "auto" | "always";
	readonly track?: Style;
	readonly thumb?: Style;
	readonly hideDelay?: number;
}

/** A stack entry; `visible` and `visibleRows` are the smallest viewport width and height it shows at. */
export interface Entry {
	readonly entry: Spec;
	readonly basis?: number | "auto";
	readonly grow?: number;
	readonly shrink?: number;
	readonly minSize?: number;
	readonly maxSize?: number;
	readonly visible?: number;
	readonly visibleRows?: number;
}

export type Child = Spec | Entry;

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
 * `TuiAltScreenOptions` as data. Styles are `Style`s; `searchNavigationButtonStyle` is `[plain, hovered]`.
 * `scrollToEndIndicator` is the label. `openUrl`, `onRightClickPaste` and `copySelection` record their calls;
 * `copySelection` resolves to the given value.
 */
export interface AltOptions {
	readonly wheelScrollLines?: number | "auto";
	readonly mouse?: boolean;
	readonly searchMatchStyle?: Style;
	readonly searchCurrentMatchStyle?: Style;
	readonly searchNavigationButtonStyle?: [Style, Style];
	readonly scrollToEndIndicator?: string;
	readonly openUrl?: boolean;
	readonly onRightClickPaste?: boolean;
	readonly copyOnSelect?: boolean;
	readonly copySelection?: boolean | string;
}

export interface Setup {
	readonly cols: number;
	readonly rows: number;
	readonly showHardwareCursor?: boolean;
	readonly env?: Record<string, string>;
	readonly platform?: string;
	readonly images?: "kitty" | "iterm2" | null;
	readonly options?: AltOptions;
}

/** One step. `id` names a component, `h` an overlay handle in show order. */
export interface Op {
	readonly op:
		| "start"
		| "stop"
		| "exit"
		| "render"
		| "renderNow"
		| "requestRender"
		| "input"
		| "resize"
		| "advance"
		| "add"
		| "remove"
		| "build"
		| "layoutRoot"
		| "setLines"
		| "show"
		| "hide"
		| "setHidden"
		| "focus"
		| "unfocus"
		| "setFocus"
		| "showCursor"
		| "invalidate"
		| "scrollBy"
		| "scrollToTop"
		| "scrollToBottom"
		| "flash"
		| "copy"
		| "resetSelection"
		| "setCopyOnSelect"
		| "setWheelScrollLines"
		| "register"
		| "state"
		| "screen";
	readonly id?: number | null;
	readonly to?: number;
	readonly node?: Spec;
	readonly options?: Options;
	readonly h?: number;
	readonly hidden?: boolean;
	readonly target?: number | null;
	readonly data?: string;
	readonly cols?: number;
	readonly rows?: number;
	readonly ms?: number;
	readonly n?: number;
	readonly on?: boolean;
	readonly lines?: string[];
	readonly force?: boolean;
	readonly preserveScreen?: boolean;
	readonly message?: string;
	readonly wheel?: number | "auto";
	readonly metadata?: KittyImageMetadata;
}

/**
 * Per op `[op, ...observed]`, where observed is, in order: `["write", data, chunks]` for consecutive writes (joined,
 * with their count), `[method, ...args]` for other terminal calls, `["requestRender", force]`, `["viewRender"]`,
 * `["immediateRender"]`, component calls (`["input", id, data]`, `["mouse", id, event]`, `["invalidate", id]`),
 * option callbacks (`["openUrl", url]`, `["rightClickPaste"]`, `["copySelection", text]`), `["error", message]` and
 * the op's result.
 */
export type Event = unknown[];

interface Timer {
	id: number;
	due: number;
	readonly interval?: number;
	readonly fn: () => void;
	unref(): Timer;
	ref(): Timer;
	hasRef(): boolean;
}

/** Builds a `TuiAltScreen` of `setup` with `roots` as its children, runs `ops`, and returns what was observed. */
export async function altScreen(setup: Setup, roots: Spec[], ops: Op[]): Promise<Event[]> {
	calls += 1;
	const ti = require(`../../packages/tui/src/terminal-image.ts?fresh=${calls}`) as typeof terminalImageModule;
	const tui = require(`../../packages/tui/src/tui.ts?fresh=${calls}`) as typeof tuiModule;
	const alt = require(`../../packages/tui/src/tui-alt-screen.ts?fresh=${calls}`) as typeof altScreenModule;
	const { ScrollView } = require(`../../packages/tui/src/components/scroll-view.ts?fresh=${calls}`) as typeof scrollModule;
	const { VStack } = require(`../../packages/tui/src/components/v-stack.ts?fresh=${calls}`) as typeof vStackModule;
	const { HStack } = require(`../../packages/tui/src/components/h-stack.ts?fresh=${calls}`) as typeof stackModule;
	const savedEnv = ENV_KEYS.map((k) => [k, process.env[k]] as const);
	const platform = Object.getOwnPropertyDescriptor(process, "platform")!;
	const saved = [globalThis.setTimeout, globalThis.clearTimeout, globalThis.setInterval, globalThis.clearInterval] as const;
	const savedNow = [Date.now, performance.now] as const;
	const settle = () => new Promise<void>((resolve) => setImmediate(resolve));
	const out: Event[] = [];
	let current: Event[] = [];
	const record = (e: Event) => current.push(e);
	let now = 0;
	let seq = 1;
	let timers: Timer[] = [];
	let ui: InstanceType<typeof alt.TuiAltScreen> | undefined;
	try {
		for (const k of ENV_KEYS) delete process.env[k];
		for (const [k, v] of Object.entries(setup.env ?? {})) process.env[k] = v;
		Object.defineProperty(process, "platform", { ...platform, value: setup.platform ?? "linux" });
		const schedule = (fn: () => void, ms: unknown, repeat: boolean) => {
			const d = Number(ms);
			const delay = d >= 1 && d <= 2 ** 31 - 1 ? d : 1;
			const t: Timer = {
				id: seq++,
				due: now + delay,
				interval: repeat ? delay : undefined,
				fn,
				unref: () => t,
				ref: () => t,
				hasRef: () => false,
			};
			timers.push(t);
			return t;
		};
		const clear = (t: Timer | undefined) => {
			timers = timers.filter((x) => x !== t);
		};
		globalThis.setTimeout = ((fn: () => void, ms: number) => schedule(fn, ms, false)) as unknown as typeof setTimeout;
		globalThis.setInterval = ((fn: () => void, ms: number) => schedule(fn, ms, true)) as unknown as typeof setInterval;
		globalThis.clearTimeout = clear as unknown as typeof clearTimeout;
		globalThis.clearInterval = clear as unknown as typeof clearInterval;
		Date.now = () => now;
		performance.now = () => now;

		ti.setCapabilities({ images: setup.images ?? null, trueColor: true, hyperlinks: false });

		const size = { columns: setup.cols, rows: setup.rows };
		let onResize: (() => void) | undefined;
		const terminal = new Proxy(size, {
			get(target, prop) {
				if (prop === "columns" || prop === "rows") return target[prop];
				if (prop === "kittyProtocolActive") return false;
				if (typeof prop !== "string" || prop === "then") return undefined;
				return (...args: unknown[]) => {
					if (prop === "start") {
						onResize = args[1] as () => void;
						record(["start"]);
						return;
					}
					const last = current[current.length - 1];
					if (prop === "write" && last?.[0] === "write") {
						last[1] += String(args[0]);
						(last[2] as number)++;
					} else record(prop === "write" ? ["write", String(args[0]), 1] : [prop, ...args]);
				};
			},
		}) as unknown as Terminal;

		const style = (s: Style | undefined) => (s ? (t: string) => s[0] + t + s[1] : undefined);
		const o = setup.options ?? {};
		const nav = o.searchNavigationButtonStyle;
		const copyResult = o.copySelection;
		const options: altScreenModule.TuiAltScreenOptions = {
			wheelScrollLines: o.wheelScrollLines,
			mouse: o.mouse,
			searchMatchStyle: style(o.searchMatchStyle),
			searchCurrentMatchStyle: style(o.searchCurrentMatchStyle),
			searchNavigationButtonStyle: nav ? (text, hovered) => style(nav[hovered ? 1 : 0])!(text) : undefined,
			scrollToEndIndicator: o.scrollToEndIndicator === undefined ? undefined : () => o.scrollToEndIndicator!,
			openUrl: o.openUrl ? (url) => record(["openUrl", url]) : undefined,
			onRightClickPaste: o.onRightClickPaste ? () => record(["rightClickPaste"]) : undefined,
			copyOnSelect: o.copyOnSelect,
			copySelection:
				copyResult === undefined
					? undefined
					: (text) => {
							record(["copySelection", text]);
							return Promise.resolve(copyResult);
						},
		};

		class Alt extends alt.TuiAltScreen {
			constructor() {
				super(terminal, setup.showHardwareCursor, undefined, options);
				(this as any).requestImmediateRender = () => {
					this.contentChanged = true;
					record(["immediateRender"]);
				};
			}
			override requestRender(force = false): void {
				if (force) this.resetRenderState();
				this.contentChanged = true;
				record(["requestRender", force]);
			}
			protected override requestViewRender(): void {
				record(["viewRender"]);
			}
			frame(): void {
				this.doRender();
			}
		}
		const screen = new Alt();
		ui = screen;
		const nodes: Component[] = [];
		const ids = new Map<Component, number>();
		const handles: OverlayHandle[] = [];

		const build = (n: Spec): Component => {
			const id = nodes.length;
			nodes.push(undefined as unknown as Component);
			let c: any;
			if (n.type === "vstack" || n.type === "hstack") {
				const kids: StackChild[] = (n.children ?? []).map((k) => ("entry" in k ? entry(k) : build(k)));
				const stackOptions = { gap: n.gap, align: n.align };
				c = n.type === "vstack" ? new VStack(kids, stackOptions) : new HStack(kids, stackOptions);
			} else if (n.type === "scroll") {
				c = new ScrollView(build(n.child ?? {}), {
					axis: "vertical",
					follow: n.follow,
					primary: n.primary,
					overscroll: n.overscroll,
					scrollbar: n.scrollbar,
					scrollbarTrackStyle: style(n.track),
					scrollbarThumbStyle: style(n.thumb),
					scrollbarHideDelayMs: n.hideDelay,
				});
			} else if (n.type === "container" || n.children) {
				c = new tui.Container();
				for (const k of n.children ?? []) c.addChild(build("entry" in k ? k.entry : k));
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
					invalidate: () => record(["invalidate", id]),
				};
				if (n.mouse !== undefined) {
					const result = n.mouse ?? undefined;
					c.handleMouse = (event: TuiMouseEvent) => {
						record(["mouse", id, event]);
						return result;
					};
				}
			}
			if (n.focusable) c.focused = false;
			if (n.input) c.handleInput = (data: string) => record(["input", id, data]);
			if (n.capturesViewportInput) c.capturesViewportInput = true;
			if (n.wantsKeyRelease) c.wantsKeyRelease = true;
			nodes[id] = c;
			ids.set(c, id);
			return c;
		};
		const entry = (k: Entry): StackEntry => {
			const component = build(k.entry);
			const { visible: w, visibleRows: h } = k;
			return {
				component,
				basis: k.basis,
				grow: k.grow,
				shrink: k.shrink,
				minSize: k.minSize,
				maxSize: k.maxSize,
				visible: w === undefined && h === undefined ? undefined : (v) => v.width >= (w ?? 0) && v.height >= (h ?? 0),
			};
		};
		const overlayOptions = (o: Options | undefined): OverlayOptions | undefined => {
			if (o?.visible === undefined) return o as OverlayOptions | undefined;
			const { cols = 0, rows = 0 } = o.visible;
			return { ...o, visible: (w: number, h: number) => w >= cols && h >= rows } as OverlayOptions;
		};
		const comp = (id: number | null | undefined) => (id === null || id === undefined ? null : nodes[id]!);

		for (const r of roots) screen.addChild(build(r));
		for (const op of ops) {
			current = [op.op];
			out.push(current);
			try {
				switch (op.op) {
					case "start":
						screen.start();
						break;
					case "stop":
						screen.stop(op.preserveScreen === undefined ? undefined : { preserveScreen: op.preserveScreen });
						break;
					case "exit":
						(screen as any).exitRestoreHandler();
						break;
					case "render":
						screen.frame();
						break;
					case "renderNow":
						screen.renderNow(op.force);
						break;
					case "requestRender":
						screen.requestRender(op.force);
						break;
					case "input":
						(screen as any).handleTerminalInput(op.data!);
						break;
					case "resize":
						size.columns = op.cols!;
						size.rows = op.rows!;
						onResize?.();
						break;
					case "advance": {
						const end = now + op.ms!;
						for (;;) {
							const due = timers.filter((t) => t.due <= end).sort((a, b) => a.due - b.due || a.id - b.id)[0];
							if (!due) break;
							now = due.due;
							if (due.interval === undefined) timers = timers.filter((x) => x !== due);
							else due.due = now + due.interval;
							due.fn();
						}
						now = Math.max(now, end);
						break;
					}
					case "add": {
						const c = build(op.node!);
						if (op.to === undefined) screen.addChild(c);
						else (nodes[op.to] as tuiModule.Container).addChild(c);
						break;
					}
					case "remove":
						if (op.to === undefined) screen.removeChild(nodes[op.id!]!);
						else (nodes[op.to] as tuiModule.Container).removeChild(nodes[op.id!]!);
						break;
					case "build":
						build(op.node!);
						break;
					case "layoutRoot":
						screen.setLayoutRoot(comp(op.id) ?? undefined);
						break;
					case "setLines":
						(nodes[op.id!] as any).lines = op.lines!;
						break;
					case "show":
						handles.push(screen.showOverlay(nodes[op.id!]!, overlayOptions(op.options)));
						break;
					case "hide":
						handles[op.h ?? 0]!.hide();
						break;
					case "setHidden":
						handles[op.h ?? 0]!.setHidden(op.hidden!);
						break;
					case "focus":
						handles[op.h ?? 0]!.focus();
						break;
					case "unfocus":
						if ("target" in op) handles[op.h ?? 0]!.unfocus({ target: comp(op.target) });
						else handles[op.h ?? 0]!.unfocus();
						break;
					case "setFocus":
						screen.setFocus(comp(op.id));
						break;
					case "showCursor":
						screen.setShowHardwareCursor(op.on!);
						break;
					case "invalidate":
						screen.invalidate();
						break;
					case "scrollBy":
						screen.scrollBy(op.n!);
						break;
					case "scrollToTop":
						screen.scrollToTop();
						break;
					case "scrollToBottom":
						screen.scrollToBottom();
						break;
					case "flash":
						screen.flash(op.message!, op.ms);
						break;
					case "copy":
						record(["copied", await screen.copyActiveSelectionToClipboard()]);
						break;
					case "resetSelection":
						screen.resetTextSelection();
						break;
					case "setCopyOnSelect":
						screen.setCopyOnSelect(op.on!);
						break;
					case "setWheelScrollLines":
						screen.setWheelScrollLines(op.wheel!);
						break;
					case "register":
						ti.registerKittyImageMetadata(op.metadata!);
						break;
					case "state": {
						const focused = screen.getFocusedComponent();
						record([
							"state",
							screen.viewportTop,
							screen.isFollowingOutput,
							screen.hasActiveSelection(),
							screen.fullRedraws,
							focused ? (ids.get(focused) ?? -1) : null,
							screen.getCopyOnSelect(),
						]);
						break;
					}
					case "screen":
						record(["screen", screen.getScreenLines()]);
						break;
				}
			} catch (error) {
				record(["error", String((error as Error)?.message ?? error)]);
			}
			await settle();
		}
		return out;
	} finally {
		if (ui) process.off("exit", (ui as any).exitRestoreHandler);
		[globalThis.setTimeout, globalThis.clearTimeout, globalThis.setInterval, globalThis.clearInterval] = saved;
		[Date.now, performance.now] = savedNow;
		Object.defineProperty(process, "platform", platform);
		for (const [k, v] of savedEnv) {
			if (v === undefined) delete process.env[k];
			else process.env[k] = v;
		}
	}
}
