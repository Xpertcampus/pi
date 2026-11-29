// Plain-data entry point of pi-tui's `StdinBuffer`, for recording its Rust port (ADR-015). A scaffold: deleted at the
// lift. Timers are faked: `setTimeout`/`clearTimeout` are replaced while `run` runs, and time only moves on `advance`.
// Strings that can hold a lone surrogate (event payloads, `flush()` and `getBuffer()` results) go out as a string when
// well-formed, else as the array of their UTF-16 code units.

import { StdinBuffer, type StdinBufferOptions } from "../../packages/tui/src/stdin-buffer.ts";

/** One step: `process(text)`, `process(Buffer.from(bytes))`, advance the fake clock, or call a method. */
export interface Op {
	readonly process?: string;
	readonly bytes?: number[];
	readonly advance?: number;
	readonly call?: "flush" | "clear" | "getBuffer" | "destroy";
}

/** `[event, payload]` in order: `data` and `paste` events, and `flush`/`getBuffer` results. */
export type Event = [string, string | number[] | (string | number[])[]];

function out(s: string): string | number[] {
	return s.isWellFormed() ? s : Array.from({ length: s.length }, (_, i) => s.charCodeAt(i));
}

interface Timer {
	readonly id: number;
	readonly due: number;
	readonly fn: () => void;
}

/** Runs `ops` on `new StdinBuffer(options)` with a fake clock that starts at 0. */
export function stdinBuffer(options: StdinBufferOptions | undefined, ops: Op[]): Event[] {
	const events: Event[] = [];
	let now = 0;
	let nextId = 1;
	let timers: Timer[] = [];
	const saved = [globalThis.setTimeout, globalThis.clearTimeout] as const;
	// Node's coercion: a delay outside [1, 2^31 - 1] (or NaN) becomes 1 ms.
	globalThis.setTimeout = ((fn: () => void, ms: number) => {
		const d = Number(ms);
		const t = { id: nextId++, due: now + (d >= 1 && d <= 2 ** 31 - 1 ? d : 1), fn };
		timers.push(t);
		return t;
	}) as unknown as typeof setTimeout;
	globalThis.clearTimeout = ((t: Timer | undefined) => {
		timers = timers.filter((x) => x !== t);
	}) as unknown as typeof clearTimeout;
	try {
		const buffer = new StdinBuffer(options);
		buffer.on("data", (s) => events.push(["data", out(s)]));
		buffer.on("paste", (s) => events.push(["paste", out(s)]));
		for (const op of ops) {
			if (op.process !== undefined) buffer.process(op.process);
			else if (op.bytes !== undefined) buffer.process(Buffer.from(op.bytes));
			else if (op.advance !== undefined) {
				const end = now + op.advance;
				for (;;) {
					const due = timers.filter((t) => t.due <= end).sort((a, b) => a.due - b.due || a.id - b.id)[0];
					if (!due) break;
					timers = timers.filter((t) => t !== due);
					now = due.due;
					due.fn();
				}
				now = Math.max(now, end);
			} else if (op.call === "flush") events.push(["flush", buffer.flush().map(out)]);
			else if (op.call === "getBuffer") events.push(["getBuffer", out(buffer.getBuffer())]);
			else if (op.call === "clear") buffer.clear();
			else if (op.call === "destroy") buffer.destroy();
		}
		return events;
	} finally {
		[globalThis.setTimeout, globalThis.clearTimeout] = saved;
	}
}
