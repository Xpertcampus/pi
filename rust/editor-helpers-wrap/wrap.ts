// Plain-data entry points of pi-tui's editor helpers (`kill-ring.ts`, `undo-stack.ts`, `word-navigation.ts`), for
// recording their Rust port (ADR-015). A scaffold: deleted at the lift.

import { KillRing } from "../../packages/tui/src/kill-ring.ts";
import { UndoStack } from "../../packages/tui/src/undo-stack.ts";
import * as nav from "../../packages/tui/src/word-navigation.ts";

/** A `KillRing` call: `push(text, { prepend, accumulate })` or `rotate()`. */
export interface KillRingOp {
	readonly op: "push" | "rotate";
	readonly text?: string;
	readonly prepend?: boolean;
	readonly accumulate?: boolean;
}

/** Runs `ops` on a new `KillRing`; after each, `[peek() ?? null, length]`. */
export function killRing(ops: KillRingOp[]): [string | null, number][] {
	const ring = new KillRing();
	return ops.map((o) => {
		if (o.op === "push") ring.push(o.text as string, { prepend: o.prepend as boolean, accumulate: o.accumulate });
		else ring.rotate();
		return [ring.peek() ?? null, ring.length];
	});
}

/** An `UndoStack` call: `push(state)`, `pop()` or `clear()`. */
export interface UndoStackOp {
	readonly op: "push" | "pop" | "clear";
	readonly state?: unknown;
}

/** Runs `ops` on a new `UndoStack`; after each, `[length]`, plus the popped snapshot when `pop()` returned one. */
export function undoStack(ops: UndoStackOp[]): unknown[][] {
	const stack = new UndoStack<unknown>();
	return ops.map((o) => {
		let popped: unknown[] = [];
		if (o.op === "push") stack.push(o.state);
		else if (o.op === "pop") {
			const s = stack.pop();
			if (s !== undefined) popped = [s];
		} else stack.clear();
		return [stack.length, ...popped];
	});
}

/** WordNavigationOptions as data: `segments` maps each input to its `[segment, isWordLike]` list (missing: none). */
export interface NavOptions {
	readonly segments?: Record<string, [string, boolean][]>;
	readonly atomic?: string[];
}

function options(o: NavOptions | undefined): nav.WordNavigationOptions | undefined {
	if (!o) return undefined;
	const { segments, atomic } = o;
	return {
		segment: segments
			? (input) => (Object.hasOwn(segments, input) ? segments[input]! : []).map(([segment, isWordLike]) => ({ segment, isWordLike, index: 0, input }))
			: undefined,
		isAtomicSegment: atomic ? (s) => atomic.includes(s) : undefined,
	};
}

/** `findWordBackward(text, cursor, options)`. */
export function findWordBackward(text: string, cursor: number, opts?: NavOptions): number {
	return nav.findWordBackward(text, cursor, options(opts));
}

/** `findWordForward(text, cursor, options)`. */
export function findWordForward(text: string, cursor: number, opts?: NavOptions): number {
	return nav.findWordForward(text, cursor, options(opts));
}
