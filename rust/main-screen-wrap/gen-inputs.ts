// Writes rust/main-screen-rs/inputs.jsonl: the cases `record --inputs` runs through wrap.ts. Rerun after editing:
// node rust/main-screen-wrap/gen-inputs.ts
//
// First frames, growing and shrinking content, changes at the top, middle and bottom, content taller than the
// terminal, width and height changes (and Termux), clearOnShrink, Unicode, ANSI, OSC 8 and OSC 133, Kitty and iTerm2
// image lines with registered metadata, overlays, cursor markers and fake cursors with the hardware cursor on and
// off, lines wider than the terminal (crash logs), frames over 1 MiB, stop, exit, forced renders, render state, and
// seeded random op sequences.

import { writeFileSync } from "node:fs";
import { join } from "node:path";
import type { Op, Options, Setup, Spec } from "./wrap.ts";

const out: string[] = [];
const seen = new Set<string>();
function add(setup: Setup, roots: Spec[], ops: Op[]): void {
	const line = JSON.stringify({ fn: "mainScreen", args: [setup, roots, ops] });
	if (seen.has(line)) return;
	seen.add(line);
	out.push(line);
}

const C = "\x1b_pi:c\x07";
const FS = "\x1b_pi:fc\x07";
const FE = "\x1b_pi:/fc\x07";
const R: Op = { op: "render" };
const ST: Op = { op: "state" };
const set = (lines: string[], id = 0): Op => ({ op: "setLines", id, lines });
const n = (k: number, p = "line") => Array.from({ length: k }, (_, i) => `${p} ${i}`);
const S = (cols: number, rows: number, extra: Partial<Setup> = {}): Setup => ({ cols, rows, ...extra });
const kitty = (id: number, rows?: number, cols?: number) =>
	`\x1b_Ga=T,f=100,q=2,i=${id}${cols === undefined ? "" : `,c=${cols}`}${rows === undefined ? "" : `,r=${rows}`};QUFBQQ==\x1b\\`;
const iterm = (up: number, width = "4") => `${up ? `\x1b[${up}A` : ""}\x1b]1337;File=inline=1;width=${width};height=2:QUFBQQ==\x07`;

const RICH = [
	"plain ascii",
	"\x1b[31mred\x1b[0m and \x1b[1;4mbold under\x1b[0m",
	"世界世界 wide",
	"emoji 😀👍🏽 ok",
	"\x1b]8;;https://example.com\x07link\x1b]8;;\x07 after",
	"\x1b]133;A\x07\x1b]133;B\x07prompt marked",
	"\x1b]133;C\x1b\\st marked",
	"tab\there",
	"é combining",
	"",
	"\x1b[38;2;10;20;30mtrue\x1b[48;5;200mcolor",
	"open \x1b[7mreverse",
];

// Growing, shrinking, changing one line, at several sizes and start lengths.
for (const [cols, rows] of [
	[20, 5],
	[40, 10],
	[12, 3],
]) {
	for (const a of [0, 1, 3, 5, 9, 14]) {
		for (const b of [0, 1, 2, 4, 6, 10, 17]) {
			if (a === b) continue;
			add(S(cols, rows), [{ lines: n(a) }], [R, set(n(b)), R, ST]);
			add(S(cols, rows), [{ lines: n(a) }], [R, set(n(b, "other")), R, R, ST]);
		}
		for (const at of [0, Math.floor(a / 2), a - 1]) {
			if (at < 0 || a === 0) continue;
			const changed = n(a);
			changed[at] = `changed ${at}`;
			add(S(cols, rows), [{ lines: n(a) }], [R, set(changed), R, ST]);
			const two = [...changed];
			two[a - 1] = "last too";
			add(S(cols, rows), [{ lines: n(a) }], [R, set(two), R, set(n(a + 2)), R, ST]);
		}
	}
}

// Unchanged renders, re-renders after nothing, empty content.
for (const lines of [[], [""], n(3), n(12), RICH]) {
	add(S(30, 6), [{ lines }], [R, R, R, ST]);
	add(S(30, 6), [{ lines }], [R, set([]), R, set(lines), R, ST]);
	add(S(30, 6), [{ lines }], [{ op: "render", force: true }, R, { op: "render", force: true }, ST]);
}

// Rich content and its changes.
for (const [cols, rows] of [
	[30, 6],
	[80, 24],
]) {
	add(S(cols, rows), [{ lines: RICH }], [R, ST]);
	for (let i = 0; i < RICH.length; i++) {
		const changed = [...RICH];
		changed[i] = `${RICH[(i + 3) % RICH.length]}!`;
		add(S(cols, rows), [{ lines: RICH }], [R, set(changed), R, ST]);
	}
}

// Content taller than the terminal: changes above, at and below the viewport top, then appends and deletes.
for (const total of [8, 15, 30]) {
	for (const rows of [3, 5, 7]) {
		for (const at of [0, total - rows - 1, total - rows, total - 1]) {
			if (at < 0) continue;
			const changed = n(total);
			changed[at] = "CHANGED";
			add(S(20, rows), [{ lines: n(total) }], [R, set(changed), R, ST]);
		}
		add(S(20, rows), [{ lines: n(total) }], [R, set(n(total + 1)), R, set(n(total + 9)), R, ST]);
		add(S(20, rows), [{ lines: n(total) }], [R, set(n(total - 2)), R, set(n(Math.max(0, total - rows - 2))), R, ST]);
		add(S(20, rows), [{ lines: n(total) }], [R, set(n(total + rows * 3)), R, set(n(total)), R, ST]);
	}
}

// clearOnShrink, with and without an overlay.
for (const on of [true, false]) {
	for (const [a, b] of [
		[6, 2],
		[6, 0],
		[2, 6],
		[12, 4],
	]) {
		add(S(20, 8), [{ lines: n(a) }], [{ op: "clearOnShrink", on }, R, set(n(b)), R, set(n(b + 1)), R, ST]);
		add(S(20, 8), [{ lines: n(a) }, { lines: ["[ov]"] }], [{ op: "clearOnShrink", on }, R, { op: "show", id: 1 }, set(n(b)), R, ST]);
	}
}

// Width and height changes, Termux.
for (const env of [undefined, { TERMUX_VERSION: "0.118.0" }, { TERMUX_VERSION: "" }]) {
	for (const [cols, rows] of [
		[20, 5],
		[30, 5],
		[20, 8],
		[20, 3],
		[10, 2],
		[30, 9],
	]) {
		for (const lines of [n(3), n(9), RICH.slice(0, 4)]) {
			const setup = S(20, 5, env ? { env } : {});
			add(setup, [{ lines }], [R, { op: "resize", cols, rows }, R, ST]);
			add(setup, [{ lines }], [R, { op: "resize", cols, rows }, set([...lines, "added"]), R, ST]);
			add(setup, [{ lines }], [R, { op: "resize", cols, rows }, set(lines.slice(1)), R, { op: "resize", cols: 20, rows: 5 }, R, ST]);
		}
	}
	add(S(20, 5, env ? { env } : {}), [{ lines: ["%w cols"] }], [R, { op: "resize", cols: 25, rows: 5 }, R, { op: "resize", cols: 25, rows: 2 }, R, ST]);
	// A size change before the first frame.
	add(S(20, 5, env ? { env } : {}), [{ lines: n(4) }], [{ op: "resize", cols: 20, rows: 7 }, R, ST]);
}

// Cursor markers, fake cursors, hardware cursor on and off.
const CURSORS = [
	["abc", `de${C}f`, "ghi"],
	[`${C}start`, "x"],
	["x", "y", `end${C}`],
	[`世界${C}${FS} ${FE}`, "z"],
	[`a${C}${FS}b${FE}c`, `${FS}q${FE} unfocused`],
	[`two${C}markers${C}`, `and${C}`],
	n(10).map((l, i) => (i === 1 ? l + C : l)),
	n(10).map((l, i) => (i === 8 ? l + C : l)),
	[`\x1b]133;A\x07${C}prompt`],
];
for (const lines of CURSORS) {
	for (const showHardwareCursor of [undefined, true, false]) {
		const setup = S(20, 4, showHardwareCursor === undefined ? {} : { showHardwareCursor });
		add(setup, [{ lines }], [R, R, ST]);
		add(setup, [{ lines }], [R, { op: "showCursor", on: !showHardwareCursor }, R, { op: "showCursor", on: false }, R, ST]);
		add(setup, [{ lines }], [R, set([...lines, "more"]), R, set(lines.slice(0, 1)), R, ST]);
	}
}
add(S(20, 4), [{ lines: ["plain"], focusedLines: [`foc${C}${FS}u${FE}sed`], focusable: true }], [R, { op: "setFocus", id: 0 }, R, { op: "setFocus", id: null }, R, ST]);

// Overlays over everything.
const BOX = ["+--%w--+", `|in${C}box|`, "+------+"];
const OVERLAY_OPTIONS: (Options | undefined)[] = [
	undefined,
	{ width: 8 },
	{ width: 8, anchor: "top-left" },
	{ width: 8, anchor: "bottom-right" },
	{ width: "50%", row: 0, col: 2 },
	{ width: 6, row: "100%", col: "100%" },
	{ width: 10, maxHeight: 2, anchor: "bottom-left", offsetY: -1 },
	{ width: 6, margin: 1, anchor: "top-right" },
	{ width: 30 },
	{ width: 5, visible: { cols: 25 } },
	{ width: 5, nonCapturing: true, anchor: "top-center" },
];
for (const options of OVERLAY_OPTIONS) {
	for (const base of [n(2), n(8), RICH.slice(0, 6)]) {
		const roots: Spec[] = [{ lines: base }, { lines: BOX }];
		add(S(20, 6), roots, [R, { op: "show", id: 1, options }, R, { op: "hide" }, R, ST]);
		add(S(20, 6), roots, [{ op: "show", id: 1, options }, R, set([...base, "grow"]), R, { op: "resize", cols: 26, rows: 6 }, R, ST]);
	}
}
{
	const roots: Spec[] = [{ lines: n(5) }, { lines: ["AAAA", "AAAA"] }, { lines: ["BB", "BB", "BB"] }];
	add(S(20, 6), roots, [
		R,
		{ op: "show", id: 1, options: { width: 4, row: 1, col: 1 } },
		{ op: "show", id: 2, options: { width: 2, row: 2, col: 2 } },
		R,
		{ op: "focus", h: 0 },
		R,
		{ op: "setHidden", h: 0, hidden: true },
		R,
		{ op: "setHidden", h: 0, hidden: false },
		R,
		{ op: "hideOverlay" },
		R,
		{ op: "hideOverlay" },
		R,
		ST,
	]);
	add(S(20, 6, { showHardwareCursor: true }), [{ lines: n(3) }, { lines: [`ov${C}${FS}x${FE}`], focusable: true }], [
		R,
		{ op: "show", id: 1, options: { width: 6 } },
		R,
		{ op: "showCursor", on: false },
		R,
		ST,
	]);
}

// Focus moving between overlays and the base: focused components draw a cursor marker.
{
	const F = (name: string): Spec => ({ lines: [name], focusedLines: [`${name}*${C}`], focusable: true });
	const roots: Spec[] = [F("base"), F("other"), F("ov1"), F("ov2")];
	for (const target of [undefined, null, 1, 0])
		for (const blocker of [1, 0, null]) {
			const unfocus: Op = target === undefined ? { op: "unfocus", h: 0 } : { op: "unfocus", h: 0, target };
			add(S(20, 6), roots, [
				{ op: "setFocus", id: 0 },
				R,
				{ op: "show", id: 2, options: { width: 6, row: 1 } },
				R,
				{ op: "setFocus", id: blocker },
				R,
				unfocus,
				R,
				{ op: "show", id: 3, options: { width: 6, row: 3 } },
				{ op: "unfocus", h: 1 },
				R,
				{ op: "hide", h: 1 },
				{ op: "setFocus", id: 0 },
				R,
				{ op: "hide", h: 0 },
				R,
				ST,
			]);
		}
}

// Kitty and iTerm2 image lines, with and without registered metadata, under overlays.
const IMAGE_BASES: string[][] = [
	["above", kitty(7, 3, 4), "", "", "below"],
	["above", kitty(7, 3), "", "text inside", "below"],
	[kitty(9), "after"],
	["above", kitty(11, 2, 3), "", kitty(12, 2, 3), "", "end"],
	["above", "", "", iterm(2), "after"],
	["x", iterm(0, "auto"), "y"],
	["above", `${kitty(13)}`, "", "", "", "", "below"],
	["a", kitty(14, 8, 2), "", "", "", "", "", "", "", "z"],
	["no semicolon \x1b_Gi=15,r=2", "", "after"],
	["\x1b_Ga=T,q,i=16,r=2,i=17,r=x,i=0,c=0x2;QQ==\x1b\\", "", "after"],
];
const META = [
	{ imageId: 9, columns: 6, rows: 3, widthPx: 54, heightPx: 54 },
	{ imageId: 13, columns: 10, rows: 5, widthPx: 90, heightPx: 90 },
	{ imageId: 7, columns: 2, rows: 3, widthPx: 18, heightPx: 54 },
];
for (const base of IMAGE_BASES) {
	for (const meta of [false, true]) {
		const reg: Op[] = meta ? META.map((metadata) => ({ op: "register", metadata }) as Op) : [];
		for (const rows of [4, 6, 10]) {
			add(S(20, rows), [{ lines: base }], [...reg, R, set(base.map((l) => (l === "below" || l === "end" ? "CHANGED" : l))), R, ST]);
			add(S(20, rows), [{ lines: base }], [...reg, R, set(["top changed", ...base.slice(1)]), R, set(base.slice(0, 2)), R, ST]);
			add(S(20, rows), [{ lines: base }], [...reg, R, set(["new", ...base]), R, { op: "resize", cols: 22, rows }, R, ST]);
			add(S(20, rows), [{ lines: ["start"] }], [...reg, R, set(["start", ...base]), R, set(["start"]), R, ST]);
		}
		add(S(20, 6), [{ lines: base }, { lines: ["[overlay]", "[overlay]"] }], [
			...reg,
			R,
			{ op: "show", id: 1, options: { width: 9, row: 1, col: 1 } },
			R,
			{ op: "hide" },
			R,
			ST,
		]);
		add(S(20, 6), [{ lines: base }, { lines: ["[o]"] }], [...reg, { op: "show", id: 1, options: { width: 3, row: 2, col: 15 } }, R, ST]);
	}
}

// Lines wider than the terminal: crash logs in the log dir, the temp dir, and an unwritable dir.
const WIDE = "w".repeat(25);
for (const setup of [
	S(20, 5),
	S(20, 5, { logDirectory: "logs" }),
	S(20, 5, { logDirectory: "deep/er/logs" }),
	S(20, 5, { logDirectory: "blocked/sub", files: { blocked: "a file" } }),
	S(20, 5, { logDirectory: "taken", files: { taken: "a file" } }),
	S(20, 5, { logDirectory: "logs", files: { "logs/pi-tui-crash.log/": "" } }),
	S(20, 5, { logDirectory: "logs", files: { "logs/pi-tui-crash.log": "old contents" } }),
	S(20, 5, { logDirectory: "logs", env: { PI_TUI_DEBUG_REDRAW: "1" } }),
	S(20, 5, { env: { PI_TUI_DEBUG_REDRAW: "1" } }),
	S(20, 5, { logDirectory: "blocked/sub", files: { blocked: "a file" }, env: { PI_TUI_DEBUG_REDRAW: "1" } }),
]) {
	add(setup, [{ lines: n(3) }], [R, set([...n(3), WIDE]), R, R, { op: "stop" }, { op: "exit" }, ST]);
	add(setup, [{ lines: n(3) }], [R, set(["x", `世界${"世".repeat(9)}`, "z"]), R, ST]);
	add(setup, [{ lines: [`a${C}`] }], [R, set([`a${C}`, `${FS}${"q".repeat(20)}${FE}`]), R, ST]);
}
add(S(20, 5, { logDirectory: "logs" }), [{ lines: n(2) }], [R, set([kitty(5), `${"n".repeat(21)}`]), R, ST]);
add(S(20, 5, { logDirectory: "logs" }), [{ lines: n(2) }], [R, set(["ok", "\x1b]8;;https://example.com/very/long/url\x07short\x1b]8;;\x07"]), R, ST]);
add(S(10, 5, { logDirectory: "logs" }), [{ lines: [WIDE] }], [R, set([WIDE, "next"]), R, ST]);

// Redraw debug log reasons.
for (const env of [{ PI_TUI_DEBUG_REDRAW: "1" }, { PI_TUI_DEBUG_REDRAW: "0" }]) {
	const setup = S(20, 4, { logDirectory: "logs", env });
	add(setup, [{ lines: n(6) }], [
		R,
		{ op: "resize", cols: 25, rows: 4 },
		R,
		{ op: "resize", cols: 25, rows: 6 },
		R,
		{ op: "clearOnShrink", on: true },
		set(n(2)),
		R,
		{ op: "clearOnShrink", on: false },
		set(n(9)),
		R,
		set(["changed", ...n(9).slice(1)]),
		R,
		set(n(1)),
		R,
		set([...n(1), kitty(3, 9)]),
		R,
		ST,
	]);
}

// Frames over 1 MiB: full renders, partial renders, and surrogate pairs at the chunk boundary.
for (const [cols, head] of [
	[80, ""],
	[80, "a"],
]) {
	const big: Spec = { lines: [head, "😀".repeat(40)], repeat: 11000 };
	add(S(cols, 24), [big], [R, ST]);
	add(S(cols, 24), [{ lines: ["small"] }], [R, { op: "add", node: big }, R, ST]);
}
add(S(80, 24), [{ lines: ["x".repeat(80)], repeat: 12000 }], [R, { op: "resize", cols: 79, rows: 24 }, { op: "render" }, ST]);

// stop, exit, preserveScreen, renders after stop.
for (const lines of [[], n(2), n(9), [`cur${C}`, "x"]]) {
	for (const preserveScreen of [undefined, true, false]) {
		const stop: Op = preserveScreen === undefined ? { op: "stop" } : { op: "stop", preserveScreen };
		add(S(20, 5), [{ lines }], [R, stop, R, { op: "showCursor", on: false }, { op: "exit" }, ST]);
		add(S(20, 5), [{ lines }], [R, set(n(4)), R, { op: "exit" }, stop, stop, ST]);
	}
	add(S(20, 5), [{ lines }], [{ op: "stop" }, ST]);
	add(S(20, 5), [{ lines }], [{ op: "exit" }]);
}

// Render state: capture, restore (image lines become ""), forced renders.
add(S(20, 5), [{ lines: ["a", kitty(4), "b"] }], [
	R,
	{
		op: "restore",
		state: {
			previousLines: ["a", kitty(4), "b", iterm(1)],
			previousWidth: 20,
			previousHeight: 5,
			cursorRow: 3,
			hardwareCursorRow: 2,
			maxLinesRendered: 4,
			previousViewportTop: 0,
		},
	},
	ST,
	R,
	ST,
]);
for (const state of [
	{ previousLines: n(3), previousWidth: 20, previousHeight: 5, cursorRow: 2, hardwareCursorRow: 0, maxLinesRendered: 6, previousViewportTop: 0 },
	{ previousLines: n(12), previousWidth: 20, previousHeight: 5, cursorRow: 11, hardwareCursorRow: 11, maxLinesRendered: 12, previousViewportTop: 7 },
	{ previousLines: [], previousWidth: 0, previousHeight: 0, cursorRow: 0, hardwareCursorRow: 0, maxLinesRendered: 0, previousViewportTop: 0 },
	{ previousLines: n(2), previousWidth: 30, previousHeight: 9, cursorRow: 1, hardwareCursorRow: 1, maxLinesRendered: 2, previousViewportTop: 0 },
]) {
	add(S(20, 5), [{ lines: n(4) }], [{ op: "restore", state }, R, ST]);
}
// Stale render state: a viewport top that no longer matches, a hardware cursor below the content.
for (const [previousViewportTop, hardwareCursorRow, lines] of [
	[0, 11, ["changed 0", ...n(12).slice(1)]],
	[0, 11, [...n(12).slice(0, 8), "changed 8", ...n(12).slice(9)]],
	[0, 11, n(2)],
	[0, 3, n(1)],
	[2, 11, [...n(12), "added"]],
	[0, 0, [...n(12).slice(0, 10), "changed 10"]],
] as const) {
	const state = { previousLines: n(12), previousWidth: 20, previousHeight: 5, cursorRow: 11, hardwareCursorRow, maxLinesRendered: 12, previousViewportTop };
	add(S(20, 5), [{ lines: [...lines] }], [{ op: "restore", state }, R, ST]);
}
add(S(20, 5), [{ lines: n(2) }], [
	R,
	{ op: "restore", state: { previousLines: n(2), previousWidth: 20, previousHeight: 5, cursorRow: 1, hardwareCursorRow: 6, maxLinesRendered: 2, previousViewportTop: 0 } },
	{ op: "stop" },
]);
add(S(20, 5), [{ lines: n(8) }], [R, { op: "render", force: true }, set(n(3)), { op: "render", force: false }, ST]);

// Seeded random op sequences.
let seed = 12345;
const rand = (k: number) => {
	seed = (seed * 1103515245 + 12345) & 0x7fffffff;
	return seed % k;
};
const pick = <T>(xs: readonly T[]): T => xs[rand(xs.length)]!;
const POOL = [...RICH, "short", "x", "", `cur${C}`, `${FS}f${FE}`, "世界世界世界", kitty(21, 2, 3), kitty(22), iterm(1)];
const lines = (): string[] => {
	const k = pick([0, 1, 2, 3, 5, 8, 13]);
	return Array.from({ length: k }, () => pick(POOL));
};
for (let c = 0; c < 400; c++) {
	const setup = S(pick([16, 24, 40]), pick([3, 5, 8]), rand(4) === 0 ? { showHardwareCursor: true } : {});
	const roots: Spec[] = [{ lines: lines() }, { lines: lines() }, { lines: ["[ov %w]", "[ov]"] }];
	const ops: Op[] = [];
	let shown = 0;
	for (let k = 0, m = 3 + rand(10); k < m; k++) {
		switch (rand(12)) {
			case 0:
				ops.push({ op: "resize", cols: pick([16, 20, 24, 40]), rows: pick([3, 5, 8]) });
				break;
			case 1:
				ops.push({ op: "show", id: 2, options: pick(OVERLAY_OPTIONS.slice(0, 8)) });
				shown++;
				break;
			case 2:
				if (shown) ops.push({ op: "hide", h: rand(shown) });
				break;
			case 3:
				ops.push({ op: "showCursor", on: rand(2) === 0 });
				break;
			case 4:
				ops.push({ op: "clearOnShrink", on: rand(2) === 0 });
				break;
			default:
				ops.push(set(lines(), rand(2)));
		}
		ops.push(R);
	}
	ops.push(ST);
	add(setup, roots, [R, ...ops]);
}

writeFileSync(join(import.meta.dirname, "../main-screen-rs/inputs.jsonl"), `${out.join("\n")}\n`);
console.log(`${out.length} cases`);
