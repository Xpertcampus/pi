// Plain-data entry point of pi-tui's fullscreen layout (`layout.ts`, `layout-node.ts`), `components/scroll-view.ts`
// and `alt-screen-search.ts`, for recording their Rust port (ADR-015). A scaffold: deleted at the lift.
//
// A call builds a component tree from data, then runs ops: layout frames at viewport sizes, scroll ops, Kitty image
// registrations and transcript search. Style functions are data: `[before, after]` is `(s) => before + s + after`.
// `layout.ts` and `terminal-image.ts` are loaded anew per call (a module hook maps them to a per-call URL), because
// the Kitty image registry has no reset export. Timers are faked while a call runs (the scroll bar hide timer): time
// only moves on `advance`. Observed, in order: `["requestRender"]` from the layout's callback, `["rendered", id,
// width]` per `render()` of a `lines` leaf, `["query", q]` from the search component, and each op's result.

import { readFileSync } from "node:fs";
import { createRequire, registerHooks } from "node:module";
import { AltScreenSearchComponent, AltScreenSearchIndex, findAltScreenSearchMatches, getAltScreenSearchMatchKey } from "../../packages/tui/src/alt-screen-search.ts";
import { HStack } from "../../packages/tui/src/components/h-stack.ts";
import { ScrollView, type ScrollViewOptions } from "../../packages/tui/src/components/scroll-view.ts";
import type { StackChild, StackEntry } from "../../packages/tui/src/components/stack.ts";
import { VStack } from "../../packages/tui/src/components/v-stack.ts";
// Static imports name the sources this wrapper drives; each call runs fresh copies of them (below).
import type * as layoutModule from "../../packages/tui/src/layout.ts";
import type { LayoutBox, LayoutFrame } from "../../packages/tui/src/layout.ts";
import type * as terminalImageModule from "../../packages/tui/src/terminal-image.ts";
import type { KittyImageMetadata } from "../../packages/tui/src/terminal-image.ts";
import { type Component, Container } from "../../packages/tui/src/tui.ts";

const SRC = new URL("../../packages/tui/src/", import.meta.url).href;
const FRESH = new URL("./.fresh/", import.meta.url).href;
const FRESH_FILES = new Set([`${SRC}layout.ts`, `${SRC}terminal-image.ts`]);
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

/** `(s) => before + s + after`. */
export type Style = [string, string];

/** A component. Nodes get ids in preorder from 0 (the root); `add` ops continue the count. */
export interface Node {
	readonly type: "lines" | "container" | "vstack" | "hstack" | "scroll";
	/** A `lines` leaf renders these at every width. */
	readonly lines?: string[];
	readonly children?: Child[];
	readonly gap?: number;
	readonly align?: "stretch" | "start" | "center" | "end";
	/** A scroll view's child. */
	readonly child?: Node;
	readonly axis?: string;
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
	readonly entry: Node;
	readonly basis?: number | "auto";
	readonly grow?: number;
	readonly shrink?: number;
	readonly minSize?: number;
	readonly maxSize?: number;
	readonly visible?: number;
	readonly visibleRows?: number;
}

export type Child = Node | Entry;

/** One step, on node `id` (default 0). Layout queries use the last frame. */
export type Op =
	| { readonly op: "frame"; readonly width: number; readonly height: number; readonly reuse?: boolean }
	| { readonly op: "render"; readonly id?: number; readonly width: number }
	| { readonly op: "setLines"; readonly id: number; readonly lines: string[] }
	| { readonly op: "add"; readonly id?: number; readonly child: Child }
	| { readonly op: "remove"; readonly id?: number; readonly target: number }
	| { readonly op: "clear"; readonly id?: number }
	| { readonly op: "scrollBy"; readonly id: number; readonly n: number }
	| { readonly op: "scrollTo"; readonly id: number; readonly n: number; readonly disableFollow?: boolean }
	| { readonly op: "scrollToStart" | "scrollToEnd" | "state"; readonly id: number }
	| { readonly op: "setScrollbar"; readonly id: number; readonly scrollbar: "hidden" | "auto" | "always" }
	| { readonly op: "setScrollbarActive"; readonly id: number; readonly active: boolean }
	| { readonly op: "advance"; readonly ms: number }
	| { readonly op: "register"; readonly metadata: KittyImageMetadata }
	| { readonly op: "boxesAt" | "scrollViewsAt"; readonly x: number; readonly y: number }
	| { readonly op: "scrollbarAt"; readonly id: number; readonly hidden?: boolean }
	/** A fresh `AltScreenSearchComponent` and `AltScreenSearchIndex`; `button`/`hovered` style the navigation buttons. */
	| { readonly op: "searchOpen"; readonly button?: Style; readonly hovered?: Style }
	| { readonly op: "searchClose" }
	| { readonly op: "searchInput"; readonly text: string }
	| { readonly op: "searchFocus"; readonly focused: boolean }
	| { readonly op: "searchResult"; readonly index: number; readonly count: number }
	| { readonly op: "searchRender"; readonly width: number }
	| { readonly op: "searchAt"; readonly row: number; readonly col: number }
	| { readonly op: "searchHover"; readonly direction: -1 | 1 | null }
	/** `AltScreenSearchIndex.search` over the content of scroll view `id` (default: the frame's primary) and the query. */
	| { readonly op: "search"; readonly id?: number; readonly query?: string }
	/** `findAltScreenSearchMatches` over `lines` or the content of the frame's primary scroll view. */
	| { readonly op: "find"; readonly query: string; readonly lines?: string[] };

export type Event = unknown[];

interface Timer {
	id: number;
	due: number;
	readonly fn: () => void;
	unref(): Timer;
}

/** `[id, depth, x, y, width, height, clipX, clipY, clipWidth, clipHeight, lineOffset | null]` in preorder. */
function boxes(box: LayoutBox, ref: (c: Component) => number, depth = 0, out: unknown[] = []): unknown[] {
	const { rect: r, clip: c } = box;
	out.push([ref(box.component), depth, r.x, r.y, r.width, r.height, c.x, c.y, c.width, c.height, box.lineOffset ?? null]);
	for (const child of box.children) boxes(child, ref, depth + 1, out);
	return out;
}

/** Builds `tree`, runs `ops` with a fake clock that starts at 0, and returns what was observed, in order. */
export function layout(tree: Node, ops: Op[]): Event[] {
	calls += 1;
	const lay = require(`../../packages/tui/src/layout.ts?fresh=${calls}`) as typeof layoutModule;
	const ti = require(`../../packages/tui/src/terminal-image.ts?fresh=${calls}`) as typeof terminalImageModule;
	const events: Event[] = [];
	const nodes: Component[] = [];
	const ids = new Map<Component, number>();
	const ref = (c: Component) => ids.get(c) ?? -1;
	const style = (s: Style | undefined) => (s ? (t: string) => s[0] + t + s[1] : undefined);
	const requestRender = () => events.push(["requestRender"]);
	let now = 0;
	let seq = 1;
	let timers: Timer[] = [];
	let frame: LayoutFrame | undefined;
	let search: { component: AltScreenSearchComponent; index: AltScreenSearchIndex; query: string } | undefined;
	const saved = [globalThis.setTimeout, globalThis.clearTimeout] as const;
	globalThis.setTimeout = ((fn: () => void, ms: number) => {
		const d = Number(ms);
		const t: Timer = { id: seq++, due: now + (d >= 1 && d <= 2 ** 31 - 1 ? d : 1), fn, unref: () => t };
		timers.push(t);
		return t;
	}) as unknown as typeof setTimeout;
	globalThis.clearTimeout = ((t: Timer | undefined) => {
		timers = timers.filter((x) => x !== t);
	}) as unknown as typeof clearTimeout;

	const build = (n: Node): Component => {
		const id = nodes.length;
		nodes.push(undefined as unknown as Component);
		let c: Component;
		if (n.type === "lines") {
			const leaf = {
				lines: n.lines ?? [],
				render(width: number) {
					events.push(["rendered", id, width]);
					return leaf.lines;
				},
				invalidate() {},
			};
			c = leaf;
		} else if (n.type === "container") {
			const container = new Container();
			for (const k of n.children ?? []) container.addChild("entry" in k ? build(k.entry) : build(k));
			c = container;
		} else if (n.type === "vstack" || n.type === "hstack") {
			const kids: StackChild[] = (n.children ?? []).map((k) => ("entry" in k ? entry(k) : build(k)));
			const options = { gap: n.gap, align: n.align };
			c = n.type === "vstack" ? new VStack(kids, options) : new HStack(kids, options);
		} else {
			const child = build(n.child ?? { type: "lines" });
			const options: ScrollViewOptions = {
				axis: n.axis as "vertical" | undefined,
				follow: n.follow,
				primary: n.primary,
				overscroll: n.overscroll,
				scrollbar: n.scrollbar,
				scrollbarTrackStyle: style(n.track),
				scrollbarThumbStyle: style(n.thumb),
				scrollbarHideDelayMs: n.hideDelay,
			};
			c = new ScrollView(child, options);
		}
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
	const contentLines = (id: number | undefined) => {
		const view = id === undefined ? frame?.primaryScrollView : (nodes[id] as ScrollView);
		return frame && view ? lay.getScrollViewBox(frame, view)?.scrollContentLines : undefined;
	};

	try {
		build(tree);
		for (const o of ops) {
			const c = nodes["id" in o ? (o.id ?? 0) : 0] as any;
			switch (o.op) {
				case "frame":
					frame = lay.renderLayoutFrame(nodes[0]!, o.width, o.height, requestRender, o.reuse ? frame?.renderCache : undefined);
					events.push(["frame", frame.lines, frame.primaryScrollView ? ref(frame.primaryScrollView) : null, boxes(frame.root, ref)]);
					break;
				case "render":
					events.push(["render", [...c.render(o.width)]]);
					break;
				case "setLines":
					c.lines = o.lines;
					break;
				case "add": {
					const k = "entry" in o.child ? entry(o.child) : { component: build(o.child) };
					c.addChild(k.component, k);
					break;
				}
				case "remove":
					c.removeChild(nodes[o.target]);
					break;
				case "clear":
					c.clear();
					break;
				case "scrollBy":
					events.push(["scrollBy", c.scrollBy(o.n)]);
					break;
				case "scrollTo":
					c.scrollTo(o.n, o.disableFollow === undefined ? undefined : { disableFollow: o.disableFollow });
					break;
				case "scrollToStart":
					c.scrollToStart();
					break;
				case "scrollToEnd":
					c.scrollToEnd();
					break;
				case "setScrollbar":
					c.setScrollbar(o.scrollbar);
					break;
				case "setScrollbarActive":
					c.setScrollbarActive(o.active);
					break;
				case "state": {
					const s = c as ScrollView;
					events.push(["state", s.scrollTop, s.isFollowingEnd, s.viewportHeight, s.scrollbar, s.isScrollbarVisible, s.isScrollbarActive]);
					break;
				}
				case "advance": {
					const end = now + o.ms;
					for (;;) {
						const due = timers.filter((t) => t.due <= end).sort((a, b) => a.due - b.due || a.id - b.id)[0];
						if (!due) break;
						now = due.due;
						timers = timers.filter((x) => x !== due);
						due.fn();
					}
					now = Math.max(now, end);
					break;
				}
				case "register":
					ti.registerKittyImageMetadata(o.metadata);
					break;
				case "boxesAt":
					events.push(["boxesAt", frame ? lay.getLayoutBoxesAt(frame, o.x, o.y).map((b) => ref(b.component)) : null]);
					break;
				case "scrollViewsAt":
					events.push(["scrollViewsAt", frame ? lay.getScrollViewsAt(frame, o.x, o.y).map(ref) : null]);
					break;
				case "scrollbarAt": {
					const box = frame ? lay.getScrollViewBox(frame, c) : undefined;
					events.push(["scrollbarAt", box ? (lay.getScrollbarGeometry(box, o.hidden) ?? null) : null]);
					break;
				}
				case "searchOpen": {
					const button = o.button;
					const hovered = o.hovered;
					const state = {
						component: new AltScreenSearchComponent(
							(query) => {
								state.query = query;
								events.push(["query", query]);
							},
							button || hovered ? (text, h) => (h ? (style(hovered) ?? String) : (style(button) ?? String))(text) : undefined,
						),
						index: new AltScreenSearchIndex(),
						query: "",
					};
					search = state;
					break;
				}
				case "searchClose":
					search = undefined;
					break;
				case "searchInput":
					search?.component.handleInput(o.text);
					break;
				case "searchFocus":
					if (search) search.component.focused = o.focused;
					break;
				case "searchResult":
					search?.component.setResult(o.index, o.count);
					break;
				case "searchRender":
					events.push(["searchRender", search ? search.component.render(o.width) : null]);
					break;
				case "searchAt":
					events.push(["searchAt", search?.component.getNavigationDirectionAt(o.row, o.col) ?? null]);
					break;
				case "searchHover":
					events.push(["searchHover", search?.component.setHoveredNavigationDirection(o.direction ?? undefined) ?? null]);
					break;
				case "search": {
					const lines = contentLines(o.id);
					if (!search || !lines) {
						events.push(["search", null]);
						break;
					}
					const r = search.index.search(lines, o.query ?? search.query);
					events.push(["search", r.matches, r.changed, r.matches.map(getAltScreenSearchMatchKey)]);
					break;
				}
				case "find":
					events.push(["find", findAltScreenSearchMatches(o.lines ?? contentLines(undefined) ?? [], o.query)]);
					break;
			}
		}
		return events;
	} finally {
		[globalThis.setTimeout, globalThis.clearTimeout] = saved;
	}
}
