// Plain-data entry point of pi-tui's leaf components (`components/text.ts`, `truncated-text.ts`, `spacer.ts`,
// `box.ts`, `stack.ts`, `v-stack.ts`, `h-stack.ts`, `loader.ts`, `cancellable-loader.ts`, `alt-screen-flash.ts`,
// `mouse-region.ts`) and `tui.ts`'s `Container`, for recording their Rust port (ADR-015). A scaffold: deleted at the
// lift. Style functions are data: `[prefix, suffix]` is `(s) => prefix + s + suffix`. Timers are faked:
// `setTimeout`/`setInterval` and their clears are replaced while `components` runs, and time only moves on `advance`.
// A fake TUI and the flash container's callback push `["requestRender"]`.

import type { StackLayoutEntry } from "../../packages/tui/src/layout-node.ts";
import { getLayoutNode } from "../../packages/tui/src/layout-node.ts";
import { AltScreenFlashContainer } from "../../packages/tui/src/components/alt-screen-flash.ts";
import { Box } from "../../packages/tui/src/components/box.ts";
import { CancellableLoader } from "../../packages/tui/src/components/cancellable-loader.ts";
import { HStack } from "../../packages/tui/src/components/h-stack.ts";
import { Loader, type LoaderIndicatorOptions } from "../../packages/tui/src/components/loader.ts";
import { MouseRegion } from "../../packages/tui/src/components/mouse-region.ts";
import { Spacer } from "../../packages/tui/src/components/spacer.ts";
import type { StackChild, StackEntry } from "../../packages/tui/src/components/stack.ts";
import { Text } from "../../packages/tui/src/components/text.ts";
import { TruncatedText } from "../../packages/tui/src/components/truncated-text.ts";
import { VStack } from "../../packages/tui/src/components/v-stack.ts";
import {
	type Component,
	Container,
	dispatchMouseEvent,
	type TUI,
	type TuiMouseEvent,
	type TuiMouseEventResult,
} from "../../packages/tui/src/tui.ts";

/** `(s) => prefix + s + suffix`. */
export type Style = [string, string];

/** A component. Nodes get ids in preorder from 0 (the root); `add` ops continue the count. */
export interface Node {
	readonly type:
		| "text"
		| "truncated"
		| "spacer"
		| "box"
		| "container"
		| "vstack"
		| "hstack"
		| "loader"
		| "cancellable"
		| "flash"
		| "region";
	readonly text?: string;
	readonly paddingX?: number;
	readonly paddingY?: number;
	readonly bg?: Style;
	readonly lines?: number;
	readonly children?: Child[];
	readonly gap?: number;
	readonly align?: "stretch" | "start" | "center" | "end";
	readonly spinner?: Style;
	readonly message?: Style;
	readonly indicator?: LoaderIndicatorOptions;
	readonly child?: Node;
	/** What a region's handler returns; null for undefined. */
	readonly result?: TuiMouseEventResult | null;
}

/** A stack entry; `visible` is the smallest viewport width it shows at. */
export interface Entry {
	readonly entry: Node;
	readonly basis?: number | "auto";
	readonly grow?: number;
	readonly shrink?: number;
	readonly minSize?: number;
	readonly maxSize?: number;
	readonly visible?: number;
}

export type Child = Node | Entry;

/** One step, on node `id` (default 0). */
export interface Op {
	readonly op:
		| "render"
		| "setText"
		| "setBg"
		| "setPaddingX"
		| "setLines"
		| "invalidate"
		| "add"
		| "remove"
		| "clear"
		| "start"
		| "stop"
		| "setMessage"
		| "setIndicator"
		| "input"
		| "dispose"
		| "flash"
		| "mouse"
		| "layout"
		| "advance";
	readonly id?: number;
	readonly width?: number;
	readonly text?: string;
	readonly style?: Style | null;
	readonly n?: number;
	readonly child?: Child;
	readonly target?: number;
	readonly indicator?: LoaderIndicatorOptions | null;
	readonly ms?: number;
	readonly event?: TuiMouseEvent;
}

export type Event = unknown[];

interface Timer {
	id: number;
	due: number;
	readonly every: number | undefined;
	readonly fn: () => void;
	unref(): Timer;
}

/** Builds `tree`, runs `ops` with a fake clock that starts at 0, and returns what was observed, in order. */
export function components(tree: Node, ops: Op[]): Event[] {
	const events: Event[] = [];
	const nodes: Component[] = [];
	const types: Node["type"][] = [];
	const ids = new Map<Component, number>();
	const ui = { requestRender: () => events.push(["requestRender"]) } as unknown as TUI;
	let now = 0;
	let seq = 1;
	let timers: Timer[] = [];
	const style = (s: Style | null | undefined) => (s ? (t: string) => s[0] + t + s[1] : undefined);
	// Node's coercion: a delay outside [1, 2^31 - 1] (or NaN) becomes 1 ms.
	const delay = (ms: number) => {
		const d = Number(ms);
		return d >= 1 && d <= 2 ** 31 - 1 ? d : 1;
	};
	const schedule = (fn: () => void, ms: number, repeat: boolean) => {
		const t: Timer = { id: seq++, due: now + delay(ms), every: repeat ? delay(ms) : undefined, fn, unref: () => t };
		timers.push(t);
		return t;
	};
	const cancel = (t: Timer | undefined) => {
		timers = timers.filter((x) => x !== t);
	};
	const saved = [globalThis.setTimeout, globalThis.clearTimeout, globalThis.setInterval, globalThis.clearInterval] as const;
	globalThis.setTimeout = ((fn: () => void, ms: number) => schedule(fn, ms, false)) as unknown as typeof setTimeout;
	globalThis.setInterval = ((fn: () => void, ms: number) => schedule(fn, ms, true)) as unknown as typeof setInterval;
	globalThis.clearTimeout = cancel as unknown as typeof clearTimeout;
	globalThis.clearInterval = cancel as unknown as typeof clearInterval;

	const build = (n: Node): Component => {
		const id = nodes.length;
		nodes.push(undefined as unknown as Component);
		types.push(n.type);
		const kids = (): StackChild[] => (n.children ?? []).map((k) => ("entry" in k ? child(k) : build(k)));
		const comps = () => kids().map((k) => ("component" in k ? k.component : k) as Component);
		let c: Component;
		if (n.type === "text") c = new Text(n.text, n.paddingX, n.paddingY, style(n.bg));
		else if (n.type === "truncated") c = new TruncatedText(n.text ?? "", n.paddingX, n.paddingY);
		else if (n.type === "spacer") c = new Spacer(n.lines);
		else if (n.type === "box") {
			const box = new Box(n.paddingX, n.paddingY, style(n.bg));
			for (const k of comps()) box.addChild(k);
			c = box;
		} else if (n.type === "container") {
			const container = new Container();
			for (const k of comps()) container.addChild(k);
			c = container;
		} else if (n.type === "vstack" || n.type === "hstack") {
			const options = { gap: n.gap, align: n.align };
			c = n.type === "vstack" ? new VStack(kids(), options) : new HStack(kids(), options);
		} else if (n.type === "loader" || n.type === "cancellable") {
			const L = n.type === "loader" ? Loader : CancellableLoader;
			const loader = new L(ui, style(n.spinner) ?? String, style(n.message) ?? String, n.text, n.indicator);
			if (n.type === "cancellable") (loader as CancellableLoader).onAbort = () => events.push(["abort"]);
			c = loader;
		} else if (n.type === "flash") c = new AltScreenFlashContainer(() => events.push(["requestRender"]));
		else {
			const result = n.result ?? undefined;
			c = new MouseRegion(build(n.child ?? { type: "spacer" }), (event) => {
				events.push(["region", id, event]);
				return result;
			});
		}
		nodes[id] = c;
		ids.set(c, id);
		return c;
	};
	const child = (k: Child): StackEntry => {
		if (!("entry" in k)) return { component: build(k) };
		const min = k.visible;
		return {
			component: build(k.entry),
			basis: k.basis,
			grow: k.grow,
			shrink: k.shrink,
			minSize: k.minSize,
			maxSize: k.maxSize,
			visible: min === undefined ? undefined : (viewport) => viewport.width >= min,
		};
	};
	const ref = (c: unknown) => ids.get(c as Component);

	try {
		build(tree);
		for (const o of ops) {
			const c = nodes[o.id ?? 0] as any;
			switch (o.op) {
				case "render":
					events.push(["render", [...c.render(o.width)]]);
					break;
				case "setText":
					c.setText(o.text);
					break;
				case "setBg":
					if (types[o.id ?? 0] === "box") c.setBgFn(style(o.style));
					else c.setCustomBgFn(style(o.style));
					break;
				case "setPaddingX":
					c.setPaddingX(o.n);
					break;
				case "setLines":
					c.setLines(o.n);
					break;
				case "invalidate":
					c.invalidate();
					break;
				case "add": {
					const k = child(o.child!);
					c.addChild(k.component, k);
					break;
				}
				case "remove":
					c.removeChild(nodes[o.target!]);
					break;
				case "clear":
					c.clear();
					break;
				case "start":
					c.start();
					break;
				case "stop":
					c.stop();
					break;
				case "setMessage":
					c.setMessage(o.text);
					break;
				case "setIndicator":
					c.setIndicator(o.indicator ?? undefined);
					break;
				case "input":
					c.handleInput(o.text);
					events.push(["aborted", c.aborted, c.signal.aborted]);
					break;
				case "dispose":
					c.dispose();
					break;
				case "flash":
					c.flash(o.text, o.ms);
					break;
				case "mouse": {
					const r = dispatchMouseEvent(c, o.event!);
					events.push([
						"mouse",
						r === undefined
							? null
							: {
									...r,
									...(r.focusTarget ? { focusTarget: ref(r.focusTarget) } : {}),
									target: { ...r.target, component: ref(r.target.component) },
								},
					]);
					break;
				}
				case "layout": {
					const node = getLayoutNode(c);
					events.push([
						"layout",
						node?.type === "vstack" || node?.type === "hstack"
							? {
									...node,
									entries: node.entries.map((e: StackLayoutEntry) => ({
										...e,
										component: ref(e.component),
										...(e.visible ? { visible: true } : {}),
									})),
								}
							: null,
					]);
					break;
				}
				case "advance": {
					const end = now + o.ms!;
					for (;;) {
						const due = timers.filter((t) => t.due <= end).sort((a, b) => a.due - b.due || a.id - b.id)[0];
						if (!due) break;
						now = due.due;
						if (due.every === undefined) cancel(due);
						else {
							due.due = now + due.every;
							due.id = seq++;
						}
						due.fn();
					}
					now = Math.max(now, end);
					break;
				}
			}
		}
		return events;
	} finally {
		[globalThis.setTimeout, globalThis.clearTimeout, globalThis.setInterval, globalThis.clearInterval] = saved;
	}
}
