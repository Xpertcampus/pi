// Plain-data entry point of the pure parts of pi-tui's `tui.ts` `TuiBase` (overlays and their layout, compositing,
// fake and hardware cursor markers, line resets, focus and overlay focus restore, mouse dispatch to overlays, input
// routing) and its module functions, for recording their Rust port (ADR-015). A scaffold: deleted at the lift.
//
// A minimal subclass with a fake terminal (size from the call, `resize` op) exposes the protected steps; no renderer
// `doRender` runs. `requestRender` and the private `requestImmediateRender` are replaced by recorders, so no timer
// or `nextTick` is scheduled. Components are data: fixed lines (`%w` becomes the render width), optional focus,
// input and mouse handlers that record their calls. Terminal colour queries (timers) are left to step 10. The cell
// size a call sets is module state; it is restored afterwards.

import { getCellDimensions, setCellDimensions } from "../../packages/tui/src/terminal-image.ts";
import {
	type Component,
	Container,
	dispatchMouseEvent,
	isFocusable,
	type OverlayHandle,
	type OverlayOptions,
	renderFakeCursor,
	retargetMouseEvent,
	type Terminal,
	TuiBase,
	type TuiMouseDispatchResult,
	type TuiMouseEvent,
	type TuiMouseEventResult,
} from "../../packages/tui/src/tui.ts";

/**
 * A component. Nodes get ids in preorder from 0; `add` ops continue the count. `children` makes a `Container`.
 * `focusedLines` are drawn while `focused` is true. `focusable` gives it a `focused` field, as `Focusable`
 * components have. `input` gives it a `handleInput` that records its calls. `mouse` gives a leaf a `handleMouse`
 * that records its calls and returns that result, null for undefined.
 */
export interface Spec {
	readonly lines?: string[];
	readonly focusedLines?: string[];
	readonly focusable?: boolean;
	readonly input?: boolean;
	readonly wantsKeyRelease?: boolean;
	readonly mouse?: TuiMouseEventResult | null;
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

export interface Setup {
	readonly cols: number;
	readonly rows: number;
	readonly showHardwareCursor?: boolean;
}

/** One step. `id` names a component, `h` a handle in show order, `k` a listener in add order. */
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
		| "isHidden"
		| "isFocused"
		| "getBounds"
		| "hideOverlay"
		| "setFocus"
		| "state"
		| "input"
		| "listen"
		| "unlisten"
		| "debug"
		| "scheme"
		| "resize"
		| "showCursor"
		| "invalidate"
		| "render"
		| "frame"
		| "fakeCursors"
		| "composite"
		| "cursor"
		| "resets"
		| "mouse"
		| "mouseOverlay"
		| "focusTarget"
		| "retarget"
		| "fakeCursor"
		| "isFocusable"
		| "cellSize";
	readonly id?: number | null;
	readonly to?: number;
	readonly node?: Spec;
	readonly options?: Options;
	readonly h?: number;
	readonly k?: number;
	readonly hidden?: boolean;
	/** A component id or null: unfocus with that target; absent: unfocus without options. */
	readonly target?: number | null;
	readonly data?: string;
	readonly consume?: boolean;
	readonly cols?: number;
	readonly rows?: number;
	readonly on?: boolean;
	readonly lines?: string[];
	readonly height?: number;
	readonly event?: TuiMouseEvent;
	readonly origin?: { component: number; originX: number; originY: number; width: number; height: number };
	readonly text?: string;
}

export type Event = unknown[];

class Tui extends TuiBase {
	readonly mode = "regular" as const;
	private readonly events: Event[];
	constructor(terminal: Terminal, showHardwareCursor: boolean | undefined, events: Event[]) {
		super(terminal, showHardwareCursor);
		this.events = events;
		(this as any).requestImmediateRender = () => this.events.push(["immediateRender"]);
	}
	protected doRender(): void {}
	override requestRender(force = false): void {
		this.events.push(["requestRender", force]);
	}
	input(data: string): void {
		(this as any).handleTerminalInput(data);
	}
	fakeCursors(lines: string[]): string[] {
		return this.resolveFakeCursors(lines);
	}
	composite(lines: string[], w: number, h: number): string[] {
		return this.compositeOverlays(lines, w, h);
	}
	cursor(lines: string[], h: number) {
		return this.extractCursorPosition(lines, h);
	}
	resets(lines: string[]): string[] {
		return this.applyLineResets(lines);
	}
	overlayFocused(): boolean {
		return this.isOverlayFocused();
	}
	mouseOverlay(event: TuiMouseEvent) {
		return this.dispatchMouseToOverlay(event);
	}
	focusTarget(c: Component): Component {
		return this.resolveMouseFocusTarget(c);
	}
	/** The main-screen frame pipeline up to the diff, without OSC 133 stripping. */
	frame(): [string[], { row: number; col: number } | null] {
		const w = this.terminal.columns;
		const h = this.terminal.rows;
		let lines = this.resolveFakeCursors(this.render(w));
		if (this.hasOverlayEntries) lines = this.compositeOverlays(lines, w, h);
		const cursor = this.extractCursorPosition(lines, h);
		return [this.applyLineResets(lines), cursor];
	}
}

/** Builds the TUI of `setup` with `roots` as its children, runs `ops`, and returns what was observed, in order. */
export function tui(setup: Setup, roots: Spec[], ops: Op[]): Event[] {
	const events: Event[] = [];
	const nodes: Component[] = [];
	const ids = new Map<Component, number>();
	const terminal = {
		columns: setup.cols,
		rows: setup.rows,
		hideCursor: () => events.push(["hideCursor"]),
	} as unknown as Terminal & { columns: number; rows: number };
	const ui = new Tui(terminal, setup.showHardwareCursor, events);
	const handles: OverlayHandle[] = [];
	const listeners: (() => void)[] = [];
	const savedCells = getCellDimensions();

	const build = (n: Spec): Component => {
		const id = nodes.length;
		nodes.push(undefined as unknown as Component);
		let c: any;
		if (n.children) {
			c = new Container();
			for (const k of n.children) c.addChild(build(k));
		} else {
			c = {
				lines: n.lines ?? [],
				render: (width: number) =>
					(c.focused === true && n.focusedLines ? n.focusedLines : (c.lines as string[])).map((l) =>
						l.replaceAll("%w", String(width)),
					),
				invalidate: () => events.push(["invalidate", id]),
			};
			if (n.mouse !== undefined) {
				const result = n.mouse ?? undefined;
				c.handleMouse = (event: TuiMouseEvent) => {
					events.push(["mouse", id, event]);
					return result;
				};
			}
		}
		if (n.focusable) c.focused = false;
		if (n.input) c.handleInput = (data: string) => events.push(["input", id, data]);
		if (n.wantsKeyRelease) c.wantsKeyRelease = true;
		nodes[id] = c;
		ids.set(c, id);
		return c;
	};
	const ref = (c: Component | null | undefined) => (c ? ids.get(c) : null);
	const comp = (id: number | null | undefined) => (id === null || id === undefined ? null : nodes[id]!);
	const result = (r: TuiMouseDispatchResult | undefined) =>
		r === undefined
			? null
			: {
					...r,
					...(r.focusTarget ? { focusTarget: ref(r.focusTarget) } : {}),
					target: { ...r.target, component: ref(r.target.component) },
				};
	const options = (o: Options | undefined): OverlayOptions | undefined => {
		if (o?.visible === undefined) return o as OverlayOptions | undefined;
		const { cols = 0, rows = 0 } = o.visible;
		return { ...o, visible: (w: number, h: number) => w >= cols && h >= rows } as OverlayOptions;
	};

	try {
		for (const r of roots) ui.addChild(build(r));
		for (const o of ops) {
			const h = handles[o.h ?? 0]!;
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
					h.hide();
					break;
				case "setHidden":
					h.setHidden(o.hidden!);
					break;
				case "focus":
					h.focus();
					break;
				case "unfocus":
					if ("target" in o) h.unfocus({ target: comp(o.target) });
					else h.unfocus();
					break;
				case "isHidden":
					events.push(["isHidden", h.isHidden()]);
					break;
				case "isFocused":
					events.push(["isFocused", h.isFocused()]);
					break;
				case "getBounds":
					events.push(["getBounds", h.getBounds() ?? null]);
					break;
				case "hideOverlay":
					ui.hideOverlay();
					break;
				case "setFocus":
					ui.setFocus(comp(o.id));
					break;
				case "state":
					events.push([
						"state",
						ref(ui.getFocusedComponent()),
						nodes.flatMap((c, i) => ((c as any).focused === true ? [i] : [])),
						ui.overlayFocused(),
						ui.hasOverlay(),
					]);
					break;
				case "input":
					ui.input(o.data!);
					break;
				case "listen": {
					const k = listeners.length;
					const consume = o.consume;
					const data = o.data;
					listeners.push(
						ui.addInputListener((d) => {
							events.push(["listener", k, d]);
							return consume === undefined && data === undefined
								? undefined
								: { ...(consume === undefined ? {} : { consume }), ...(data === undefined ? {} : { data }) };
						}),
					);
					break;
				}
				case "unlisten":
					listeners[o.k!]!();
					break;
				case "debug":
					ui.onDebug = () => events.push(["debug"]);
					break;
				case "scheme":
					ui.onTerminalColorSchemeChange((s) => events.push(["scheme", s]));
					break;
				case "resize":
					terminal.columns = o.cols!;
					terminal.rows = o.rows!;
					break;
				case "showCursor":
					ui.setShowHardwareCursor(o.on!);
					break;
				case "invalidate":
					ui.invalidate();
					break;
				case "render":
					events.push(["render", [...ui.render(o.cols ?? terminal.columns)]]);
					break;
				case "frame": {
					const [lines, cursor] = ui.frame();
					events.push(["frame", lines, cursor]);
					break;
				}
				case "fakeCursors":
					events.push(["fakeCursors", ui.fakeCursors(o.lines!)]);
					break;
				case "composite":
					events.push([
						"composite",
						ui.composite([...o.lines!], o.cols ?? terminal.columns, o.rows ?? terminal.rows),
					]);
					break;
				case "cursor": {
					const lines = [...o.lines!];
					const cursor = ui.cursor(lines, o.height ?? terminal.rows);
					events.push(["cursor", cursor, lines]);
					break;
				}
				case "resets":
					events.push(["resets", ui.resets([...o.lines!])]);
					break;
				case "mouse":
					events.push(["mouse", result(dispatchMouseEvent(nodes[o.id!]!, o.event!))]);
					break;
				case "mouseOverlay": {
					const r = ui.mouseOverlay(o.event!);
					events.push(["mouseOverlay", r.hit, result(r.result)]);
					break;
				}
				case "focusTarget":
					events.push(["focusTarget", ref(ui.focusTarget(nodes[o.id!]!))]);
					break;
				case "retarget": {
					const t = o.origin!;
					events.push(["retarget", retargetMouseEvent(o.event!, { ...t, component: nodes[t.component]! })]);
					break;
				}
				case "fakeCursor":
					events.push(["fakeCursor", renderFakeCursor(o.text!)]);
					break;
				case "isFocusable":
					events.push(["isFocusable", isFocusable(comp(o.id))]);
					break;
				case "cellSize":
					events.push(["cellSize", { ...getCellDimensions() }]);
					break;
			}
		}
		return events;
	} finally {
		setCellDimensions(savedCells);
	}
}
