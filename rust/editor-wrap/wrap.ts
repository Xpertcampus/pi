// Plain-data entry point of pi-tui's multi-line `Editor` (`components/editor.ts`), for recording its Rust port
// (ADR-015). A scaffold: deleted at the lift. Keybindings are the defaults. Theme functions are data: `[before, after]`
// wraps the text. Strings that can hold a lone surrogate (rendered lines, text) go out as a string when well-formed,
// else as the array of their UTF-16 code units. `editor-component.ts` is an interface only; `Editor` implements it.
//
// Autocomplete is async in the editor (a 20 ms debounce timer, then promise chains). It is driven deterministically:
// `setTimeout`/`clearTimeout` are replaced by a fake clock for the run, and nothing async runs between ops unless an
// op says so: `flush` drains the microtask queue (one `setImmediate` hop), `tick: ms` advances the fake clock, fires
// the due timers (each followed by a flush), and `resolve` settles the oldest deferred `getSuggestions` call, then
// flushes. A scripted provider answers `getSuggestions` from data keyed by the text before and after the cursor.

import type { AutocompleteItem, AutocompleteProvider, AutocompleteSuggestions } from "../../packages/tui/src/autocomplete.ts";
import { Editor } from "../../packages/tui/src/components/editor.ts";
import { setKittyProtocolActive } from "../../packages/tui/src/keys.ts";
import type { TUI, TuiMouseEvent } from "../../packages/tui/src/tui.ts";

/** A theme function as data: `text` becomes `before + text + after`; missing: `text` unchanged. */
export type Wrap = [string, string];

/** `SelectListTheme` as data (the autocomplete menu). */
export interface SelectTheme {
	readonly selectedPrefix?: Wrap;
	readonly selectedText?: Wrap;
	readonly description?: Wrap;
	readonly scrollInfo?: Wrap;
	readonly noMatch?: Wrap;
}

/** One scripted answer: used when the text before (and after) the cursor is exactly this; left out: any text. */
export interface Suggest {
	readonly before?: string;
	readonly after?: string;
	/** Only for requests with this `force` flag. */
	readonly force?: boolean;
	/** `null` answers no suggestions. */
	readonly result: { prefix: string; items: AutocompleteItem[] } | null;
	/** Keep the promise pending until a `resolve` op. */
	readonly defer?: boolean;
}

/** A scripted `AutocompleteProvider`. `applyCompletion` replaces `prefix` before the cursor with `item.value`. */
export interface Provider {
	readonly triggerCharacters?: string[];
	readonly suggest?: Suggest[];
	/** When given, `shouldTriggerFileCompletion` exists and is false when the text before the cursor is listed. */
	readonly noFileCompletion?: string[];
}

/** `new Editor(tui, theme, options)` as data, plus the fake terminal's rows. */
export interface Spec {
	readonly rows?: number;
	readonly border?: Wrap;
	readonly selectList?: SelectTheme;
	readonly paddingX?: number;
	readonly autocompleteMaxVisible?: number;
	readonly provider?: Provider;
}

/** A mouse event; the fields left out are 0 or false. */
export interface Mouse {
	readonly type: TuiMouseEvent["type"];
	readonly button: TuiMouseEvent["button"];
	readonly x: number;
	readonly y: number;
	readonly width?: number;
	readonly height?: number;
	readonly wheelDelta?: number;
}

/** One step. Exactly one field is read, in this order. */
export interface Op {
	readonly render?: number;
	readonly input?: string;
	readonly mouse?: Mouse;
	readonly kitty?: boolean;
	readonly flush?: boolean;
	readonly tick?: number;
	readonly resolve?: boolean;
	readonly setText?: string;
	readonly insertText?: string;
	readonly addToHistory?: string;
	readonly focused?: boolean;
	readonly disableSubmit?: boolean;
	readonly rows?: number;
	readonly setPaddingX?: number;
	readonly setAutocompleteMaxVisible?: number;
	readonly setProvider?: Provider;
	readonly border?: Wrap;
	/** Pushes `[name, value]` for a getter: `text`, `expandedText`, `lines`, `cursor`, `showingAutocomplete`,
	 * `capturesViewportInput`, `paddingX`, `autocompleteMaxVisible`. */
	readonly get?: string;
}

/** `[event, ...payload]` in order: renders, callbacks, provider calls and getter results. */
export type Event = unknown[];

function out(s: string): string | number[] {
	return s.isWellFormed() ? s : Array.from({ length: s.length }, (_, i) => s.charCodeAt(i));
}

const fn = (w: Wrap | undefined) => (text: string) => (w ? w[0] + text + w[1] : text);

/** A fake `setTimeout` clock for one run. */
class Clock {
	now = 0;
	private next = 1;
	private timers = new Map<number, { due: number; cb: () => void }>();
	setTimeout = (cb: () => void, ms?: number): number => {
		const id = this.next++;
		this.timers.set(id, { due: this.now + Math.max(0, Number(ms) || 0), cb });
		return id;
	};
	clearTimeout = (id: number | undefined): void => {
		if (id !== undefined) this.timers.delete(id);
	};
	/** The id of the earliest timer due by `now` (ties in creation order). */
	due(): number | undefined {
		let best: number | undefined;
		for (const [id, t] of this.timers) {
			if (t.due <= this.now && (best === undefined || t.due < this.timers.get(best)!.due)) best = id;
		}
		return best;
	}
	fire(id: number): void {
		const t = this.timers.get(id)!;
		this.timers.delete(id);
		t.cb();
	}
}

const drain = () => new Promise<void>((resolve) => setImmediate(resolve));

function provider(p: Provider, events: Event[], deferred: Array<() => void>): AutocompleteProvider {
	const text = (lines: string[], line: number, col: number) => {
		const before = [...lines.slice(0, line), (lines[line] ?? "").slice(0, col)].join("\n");
		const after = [(lines[line] ?? "").slice(col), ...lines.slice(line + 1)].join("\n");
		return { before, after };
	};
	const result: AutocompleteProvider = {
		triggerCharacters: p.triggerCharacters,
		getSuggestions(lines, cursorLine, cursorCol, options): Promise<AutocompleteSuggestions | null> {
			events.push(["getSuggestions", lines.map(out), cursorLine, cursorCol, options.force ?? false]);
			const { before, after } = text(lines, cursorLine, cursorCol);
			const hit = p.suggest?.find(
				(s) =>
					(s.before === undefined || s.before === before) &&
					(s.after === undefined || s.after === after) &&
					(s.force === undefined || s.force === (options.force ?? false)),
			);
			const answer = hit?.result ? { prefix: hit.result.prefix, items: hit.result.items } : null;
			if (!hit?.defer) return Promise.resolve(answer);
			return new Promise((resolve) => deferred.push(() => resolve(answer)));
		},
		applyCompletion(lines, cursorLine, cursorCol, item, prefix) {
			const line = lines[cursorLine] || "";
			const newLines = [...lines];
			newLines[cursorLine] = line.slice(0, cursorCol - prefix.length) + item.value + line.slice(cursorCol);
			const r = { lines: newLines, cursorLine, cursorCol: cursorCol - prefix.length + item.value.length };
			events.push(["applyCompletion", lines.map(out), cursorLine, cursorCol, item, out(prefix), r.cursorCol]);
			return r;
		},
	};
	const noFile = p.noFileCompletion;
	if (noFile) {
		result.shouldTriggerFileCompletion = (lines, cursorLine, cursorCol) => {
			const ok = !noFile.includes(text(lines, cursorLine, cursorCol).before);
			events.push(["shouldTriggerFileCompletion", ok]);
			return ok;
		};
	}
	return result;
}

/** Runs `ops` on `new Editor(tui, theme, options)`. Events: `render`, `submit`, `change`, `requestRender`, provider
 * calls (`getSuggestions`, `applyCompletion`, `shouldTriggerFileCompletion`), `mouse` results and getter results. */
export async function editor(spec: Spec | undefined, ops: Op[]): Promise<Event[]> {
	const events: Event[] = [];
	const clock = new Clock();
	const deferred: Array<() => void> = [];
	const realSetTimeout = globalThis.setTimeout;
	const realClearTimeout = globalThis.clearTimeout;
	// biome-ignore lint/suspicious/noExplicitAny: the fake clock stands in for Node's timer functions.
	(globalThis as any).setTimeout = clock.setTimeout;
	// biome-ignore lint/suspicious/noExplicitAny: as above.
	(globalThis as any).clearTimeout = clock.clearTimeout;
	try {
		const terminal = { rows: spec?.rows ?? 24 };
		const tui = { terminal, requestRender: () => events.push(["requestRender"]) } as unknown as TUI;
		const s = spec?.selectList;
		const ed = new Editor(
			tui,
			{
				borderColor: fn(spec?.border),
				selectList: {
					selectedPrefix: fn(s?.selectedPrefix),
					selectedText: fn(s?.selectedText),
					description: fn(s?.description),
					scrollInfo: fn(s?.scrollInfo),
					noMatch: fn(s?.noMatch),
				},
			},
			{ paddingX: spec?.paddingX, autocompleteMaxVisible: spec?.autocompleteMaxVisible },
		);
		ed.onSubmit = (text) => events.push(["submit", out(text)]);
		ed.onChange = (text) => events.push(["change", out(text)]);
		if (spec?.provider) ed.setAutocompleteProvider(provider(spec.provider, events, deferred));
		const flush = async () => {
			for (;;) {
				await drain();
				const id = clock.due();
				if (id === undefined) return;
				clock.fire(id);
			}
		};
		for (const op of ops) {
			if (op.render !== undefined) events.push(["render", ed.render(op.render).map(out)]);
			else if (op.input !== undefined) ed.handleInput(op.input);
			else if (op.mouse !== undefined) {
				const m = op.mouse;
				const event: TuiMouseEvent = { screenX: 0, screenY: 0, width: 0, height: 0, shift: false, alt: false, ctrl: false, ...m };
				events.push(["mouse", ed.handleMouse(event) ?? null]);
			} else if (op.kitty !== undefined) setKittyProtocolActive(op.kitty);
			else if (op.flush) await flush();
			else if (op.tick !== undefined) {
				clock.now += op.tick;
				await flush();
			} else if (op.resolve) {
				deferred.shift()?.();
				await flush();
			} else if (op.setText !== undefined) ed.setText(op.setText);
			else if (op.insertText !== undefined) ed.insertTextAtCursor(op.insertText);
			else if (op.addToHistory !== undefined) ed.addToHistory(op.addToHistory);
			else if (op.focused !== undefined) ed.focused = op.focused;
			else if (op.disableSubmit !== undefined) ed.disableSubmit = op.disableSubmit;
			else if (op.rows !== undefined) terminal.rows = op.rows;
			else if (op.setPaddingX !== undefined) ed.setPaddingX(op.setPaddingX);
			else if (op.setAutocompleteMaxVisible !== undefined) ed.setAutocompleteMaxVisible(op.setAutocompleteMaxVisible);
			else if (op.setProvider !== undefined) ed.setAutocompleteProvider(provider(op.setProvider, events, deferred));
			else if (op.border !== undefined) ed.borderColor = fn(op.border);
			else if (op.get !== undefined) events.push([op.get, get(ed, op.get)]);
		}
		// Later pushes from abandoned promise chains must not reach the returned copy.
		return events.slice();
	} finally {
		globalThis.setTimeout = realSetTimeout;
		globalThis.clearTimeout = realClearTimeout;
		setKittyProtocolActive(false);
	}
}

function get(ed: Editor, name: string): unknown {
	switch (name) {
		case "text":
			return out(ed.getText());
		case "expandedText":
			return out(ed.getExpandedText());
		case "lines":
			return ed.getLines().map(out);
		case "cursor":
			return ed.getCursor();
		case "showingAutocomplete":
			return ed.isShowingAutocomplete();
		case "capturesViewportInput":
			return ed.capturesViewportInput;
		case "paddingX":
			return ed.getPaddingX();
		case "autocompleteMaxVisible":
			return ed.getAutocompleteMaxVisible();
		default:
			return null;
	}
}
