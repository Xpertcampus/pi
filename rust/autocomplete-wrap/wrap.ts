// Plain-data entry point of pi-tui's `CombinedAutocompleteProvider` (`autocomplete.ts`), for recording its Rust port
// (ADR-015). A scaffold: deleted at the lift.
//
// Each call builds a real directory tree from `setup.tree` in a fresh temporary directory `<tmp>`: the tree is
// `<tmp>/root` (written `{ROOT}` in the data, in both directions), the provider's base path is `{ROOT}/<cwd>` and
// `HOME` (which `os.homedir()` reads) is `{ROOT}/<home>` while the call runs. `fd` is `<tmp>/fd`, a symlink to the
// fake `fd` script next to this file, whose replies `setup.fd` scripts (see `fake-fd`); `"missing"` leaves `<tmp>/fd`
// out, `"noexec"` makes it a file without execute bits, `null` passes no fd path. Slash commands' argument callbacks
// are data (`args`). Every op is awaited before the next. `<tmp>` is removed afterwards.

import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import {
	type AutocompleteItem,
	CombinedAutocompleteProvider,
	type SlashCommand,
} from "../../packages/tui/src/autocomplete.ts";

const FAKE_FD = fileURLToPath(new URL("./fake-fd", import.meta.url));
const ROOT = "{ROOT}";

/** `"a/b.txt"` is an empty file, `"a/"` a directory; `link` makes a symlink to that target (`{ROOT}` expanded);
 * `{path, mode}` without `link` creates nothing: it sets the mode of an entry once the whole tree exists. Parents are
 * created as needed. */
export type Entry = string | { readonly path: string; readonly link?: string; readonly mode?: number };

/** One fd run: what it prints and its exit code (default 0). Runs past the list print nothing and exit 0. */
export interface FdReply {
	readonly out?: string;
	readonly code?: number;
}

/** A slash command or item; `args` makes `getArgumentCompletions`, which returns `items` (only those whose `value`
 * starts with the argument prefix with `filter`), as a promise with `async`, or throws `throws`. */
export interface Command {
	readonly name?: string;
	readonly value?: string;
	readonly label?: string;
	readonly description?: string;
	readonly argumentHint?: string;
	readonly args?: { readonly items?: unknown; readonly filter?: boolean; readonly async?: boolean; readonly throws?: string };
}

export interface Setup {
	readonly tree: Entry[];
	readonly cwd?: string;
	readonly home?: string;
	readonly commands?: Command[];
	readonly fd?: FdReply[] | "missing" | "noexec" | null;
}

/** `col` counts `{ROOT}` as written. `abort`: the signal is aborted before the call, or once fd run n (counted over
 * the whole call) has started, which then hangs until killed. */
export type Op =
	| {
			readonly op: "getSuggestions";
			readonly lines: string[];
			readonly line: number;
			readonly col: number;
			readonly force?: boolean;
			readonly abort?: "before" | number;
	  }
	| {
			readonly op: "applyCompletion";
			readonly lines: string[];
			readonly line: number;
			readonly col: number;
			readonly item: AutocompleteItem;
			readonly prefix: string;
	  }
	| { readonly op: "shouldTriggerFileCompletion"; readonly lines: string[]; readonly line: number; readonly col: number };

/** In order: `["args", command, prefix]` per argument callback, `["fd", argv]` per fd run (after the op), then
 * `[op, result]`, or `["error", message]` when the op throws. */
export type Event = unknown[];

/** Runs `ops` on `new CombinedAutocompleteProvider(commands, {ROOT}/<cwd>, fd)` over a real tree. */
export async function autocomplete(setup: Setup, ops: Op[]): Promise<Event[]> {
	const tmp = mkdtempSync(join(tmpdir(), "pi-autocomplete-"));
	const root = join(tmp, "root");
	const sub = (s: string) => s.replaceAll(ROOT, root);
	const unsub = (v: unknown): unknown =>
		typeof v === "string"
			? v.replaceAll(root, ROOT)
			: Array.isArray(v)
				? v.map(unsub)
				: v && typeof v === "object"
					? Object.fromEntries(Object.entries(v).map(([k, x]) => [k, unsub(x)]))
					: v;
	const state = join(tmp, "fd.d");
	const savedHome = process.env.HOME;
	const modes: string[] = [];
	const events: Event[] = [];
	try {
		mkdirSync(root);
		for (const e of setup.tree) {
			const name = typeof e === "string" ? e : e.path;
			const path = join(root, name);
			if (!path.startsWith(`${root}/`)) throw new Error(`tree entry outside the tree: ${name}`);
			if (typeof e !== "string" && e.link === undefined) continue;
			if (typeof e !== "string" && e.link !== undefined) {
				mkdirSync(dirname(path), { recursive: true });
				symlinkSync(sub(e.link), path);
			} else if (name.endsWith("/")) mkdirSync(path, { recursive: true });
			else {
				mkdirSync(dirname(path), { recursive: true });
				writeFileSync(path, "");
			}
		}
		for (const e of setup.tree) {
			if (typeof e !== "string" && e.mode !== undefined) {
				chmodSync(join(root, e.path), e.mode);
				modes.push(join(root, e.path));
			}
		}
		const fd = setup.fd ?? null;
		const fdPath = join(tmp, "fd");
		mkdirSync(state);
		if (fd === "noexec") writeFileSync(fdPath, "#!/bin/sh\n", { mode: 0o644 });
		else if (Array.isArray(fd)) {
			symlinkSync(FAKE_FD, fdPath);
			fd.forEach((r, i) => {
				if (r.out !== undefined) writeFileSync(join(state, `out.${i}`), r.out);
				if (r.code !== undefined) writeFileSync(join(state, `code.${i}`), String(r.code));
			});
		}
		process.env.HOME = join(root, setup.home ?? "home");

		const commands = (setup.commands ?? []).map(({ args, ...c }): SlashCommand | AutocompleteItem => {
			if (!args) return c as AutocompleteItem;
			return {
				...(c as SlashCommand),
				getArgumentCompletions: (prefix: string) => {
					events.push(["args", c.name ?? c.value, prefix]);
					if (args.throws !== undefined) {
						const error = new Error(args.throws);
						if (args.async) return Promise.reject(error);
						throw error;
					}
					const items =
						args.filter && Array.isArray(args.items)
							? args.items.filter((i) => typeof i?.value === "string" && i.value.startsWith(prefix))
							: args.items;
					return (args.async ? Promise.resolve(items) : items) as AutocompleteItem[] | null;
				},
			};
		});
		const provider = new CombinedAutocompleteProvider(
			commands,
			join(root, setup.cwd ?? ""),
			fd === null ? null : fdPath,
		);

		let runs = 0;
		for (const o of ops) {
			const lines = o.lines.map(sub);
			const written = o.lines[o.line] ?? "";
			// The cursor column in the real line: the written prefix expanded, plus any overshoot.
			const col =
				Number.isInteger(o.col) && o.col >= 0
					? sub(written.slice(0, o.col)).length + Math.max(0, o.col - written.length)
					: o.col;
			try {
				if (o.op === "getSuggestions") {
					const controller = new AbortController();
					if (o.abort === "before") controller.abort();
					let timer: NodeJS.Timeout | undefined;
					if (typeof o.abort === "number") {
						const n = o.abort;
						writeFileSync(join(state, `hang.${n}`), "");
						timer = setInterval(() => {
							if (existsSync(join(state, `args.${n}`))) controller.abort();
						}, 1);
					}
					try {
						const result = await provider.getSuggestions(lines, o.line, col, {
							signal: controller.signal,
							...(o.force !== undefined && { force: o.force }),
						});
						runs = fdRuns(state, runs, events, unsub);
						events.push([o.op, unsub(result)]);
					} finally {
						clearInterval(timer);
					}
				} else if (o.op === "applyCompletion") {
					const result = provider.applyCompletion(lines, o.line, col, subItem(o.item, sub), sub(o.prefix));
					const out = result.lines[result.cursorLine] ?? "";
					const back =
						Number.isInteger(result.cursorCol) && result.cursorCol >= 0
							? (unsub(out.slice(0, result.cursorCol)) as string).length +
								Math.max(0, result.cursorCol - out.length)
							: result.cursorCol;
					events.push([o.op, { ...(unsub(result) as object), cursorCol: back }]);
				} else {
					events.push([o.op, provider.shouldTriggerFileCompletion(lines, o.line, col)]);
				}
			} catch (e) {
				runs = fdRuns(state, runs, events, unsub);
				events.push(["error", String((e as Error).message)]);
			}
		}
		return events;
	} finally {
		if (savedHome === undefined) delete process.env.HOME;
		else process.env.HOME = savedHome;
		for (const p of modes.reverse()) chmodSync(p, 0o755);
		rmSync(tmp, { recursive: true, force: true });
	}
}

function subItem(item: AutocompleteItem, sub: (s: string) => string): AutocompleteItem {
	return { ...item, value: sub(item.value), label: sub(item.label) };
}

/** Pushes `["fd", argv]` for each fd run since `runs`; returns the new count. */
function fdRuns(state: string, runs: number, events: Event[], unsub: (v: unknown) => unknown): number {
	let n = runs;
	while (existsSync(join(state, `args.${n}`))) {
		const argv = readFileSync(join(state, `args.${n}`), "utf8").split("\0").slice(0, -1);
		events.push(["fd", unsub(argv)]);
		n += 1;
	}
	return n;
}
