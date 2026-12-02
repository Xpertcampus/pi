// Writes rust/tui-core-rs/inputs.jsonl: the cases `record --inputs` runs through wrap.ts. Rerun after editing:
// node rust/tui-core-wrap/gen-inputs.ts
//
// Every overlay option and anchor, overlays larger than the terminal, stacked and overlapping overlays, wide
// characters and ANSI at overlay edges, image lines under overlays, cursor and fake cursor markers, line resets,
// input routing, mouse dispatch to overlays, and focus restore driven by seeded random op sequences.

import { writeFileSync } from "node:fs";
import { join } from "node:path";
import type { Op, Options, Setup, Spec } from "./wrap.ts";

const out: string[] = [];
const seen = new Set<string>();
function add(setup: Setup, roots: Spec[], ops: Op[]): void {
	const line = JSON.stringify({ fn: "tui", args: [setup, roots, ops] });
	if (seen.has(line)) return;
	seen.add(line);
	out.push(line);
}

const C = "\x1b_pi:c\x07";
const FS = "\x1b_pi:fc\x07";
const FE = "\x1b_pi:/fc\x07";
const fake = (t: string) => FS + t + FE;
const ev = (screenX: number, screenY: number, extra: object = {}) => ({
	type: "press",
	button: "left",
	x: screenX,
	y: screenY,
	screenX,
	screenY,
	width: 80,
	height: 24,
	shift: false,
	alt: false,
	ctrl: false,
	...extra,
});

const BASE = ["base line 0", "\x1b[31mred base 1\x1b[0m", "世界世界世界世界世界世界", "", "line 4 😀😀😀 end", "abcdefghijklmnopqrstuvwxyz"];
const BOX = ["+%w+", "|ab|", "+--+"];
const after = (o: Op[]): Op[] => [...o, { op: "frame" }, { op: "getBounds" }, { op: "state" }];
const S = (cols: number, rows: number, showHardwareCursor?: boolean): Setup =>
	showHardwareCursor === undefined ? { cols, rows } : { cols, rows, showHardwareCursor };

// Layout: anchors x margins.
const ANCHORS = ["center", "top-left", "top-right", "bottom-left", "bottom-right", "top-center", "bottom-center", "left-center", "right-center"];
const MARGINS: Options["margin"][] = [undefined, 0, 2, 100, -3, { top: 1, left: 3 }, { right: 2, bottom: 1 }, { top: -1, right: 50 }, {}];
for (const anchor of [undefined, ...ANCHORS])
	for (const margin of MARGINS)
		for (const [cols, rows] of [
			[20, 6],
			[7, 3],
		]) {
			const options: Options = { width: 6, ...(anchor ? { anchor } : {}), ...(margin === undefined ? {} : { margin }) };
			add(S(cols, rows), [{ lines: BASE }, { lines: BOX }], after([{ op: "show", id: 1, options }]));
		}

// Sizes: width, minWidth, maxHeight; overlay heights 0, 1, 3 and taller than the terminal.
const WIDTHS: Options["width"][] = [undefined, 0, 1, 5, 19, 20, 200, -4, 7.5, "50%", "12.5%", "100%", "150%", "0%", "abc", "50", " 5%", "-10%"];
const HEIGHTS = [[], ["one %w"], BOX, Array.from({ length: 10 }, (_, i) => `row ${i} %w`)];
for (const width of WIDTHS)
	for (const lines of HEIGHTS)
		add(S(20, 6), [{ lines: BASE }, { lines }], after([{ op: "show", id: 1, options: width === undefined ? {} : { width } }]));
for (const minWidth of [0, 3, 12, 50])
	for (const width of [undefined, 4, "10%"] as Options["width"][])
		add(S(20, 6), [{ lines: BASE }, { lines: BOX }], after([{ op: "show", id: 1, options: { minWidth, ...(width === undefined ? {} : { width }) } }]));
for (const maxHeight of [0, 1, 2, 4, 100, -1, "50%", "10%", "100%", "x%", 2.5] as Options["maxHeight"][])
	for (const anchor of ["center", "bottom-right"])
		add(S(20, 6), [{ lines: BASE }, { lines: HEIGHTS[3] }], after([{ op: "show", id: 1, options: { maxHeight, anchor } }]));
add(S(20, 6), [{ lines: BASE }, { lines: BOX }], after([{ op: "show", id: 1 }]));
add(S(100, 30), [{ lines: BASE }, { lines: BOX }], after([{ op: "show", id: 1 }]));
add(S(1, 1), [{ lines: BASE }, { lines: BOX }], after([{ op: "show", id: 1 }]));

// Position: row and col as numbers, percentages and invalid strings, with offsets and margins.
const POS: (number | string | undefined)[] = [undefined, 0, 2, 50, -5, 3.5, "0%", "50%", "100%", "33.3%", "200%", "bad", "-1%"];
for (const row of POS)
	for (const col of POS) {
		if (typeof row === "number" && typeof col === "string") continue;
		const options: Options = { width: 5, ...(row === undefined ? {} : { row }), ...(col === undefined ? {} : { col }) };
		add(S(20, 6), [{ lines: BASE }, { lines: BOX }], after([{ op: "show", id: 1, options }]));
	}
for (const [offsetX, offsetY] of [
	[0, 0],
	[3, 1],
	[-3, -1],
	[100, 100],
	[-100, -100],
])
	for (const options of [{}, { anchor: "top-left" }, { row: 1, col: 2 }, { margin: 1, anchor: "bottom-right" }, { row: "50%", col: "50%", margin: { left: 4 } }] as Options[])
		add(S(20, 6), [{ lines: BASE }, { lines: BOX }], after([{ op: "show", id: 1, options: { width: 6, offsetX, offsetY, ...options } }]));

// Stacked and overlapping overlays, base content shorter and longer than the terminal.
const LONG = Array.from({ length: 12 }, (_, i) => `long base ${i} ${"#".repeat(i)}`);
for (const base of [[], BASE, LONG])
	for (const second of [{ anchor: "center" }, { anchor: "top-left" }, { row: 1, col: 1 }, { row: 10 }] as Options[])
		add(S(20, 6), [{ lines: base }, { lines: ["AAAAAAAA", "AAAAAAAA", "AAAAAAAA"] }, { lines: ["BBB", "BBB"] }, { lines: ["C"] }], [
			{ op: "show", id: 1, options: { width: 8 } },
			{ op: "show", id: 2, options: { width: 3, ...second } },
			{ op: "show", id: 3, options: { width: 1, anchor: "top-left", row: 1, col: 2, nonCapturing: true } },
			{ op: "frame" },
			{ op: "getBounds", h: 0 },
			{ op: "getBounds", h: 1 },
			{ op: "getBounds", h: 2 },
			{ op: "focus", h: 0 },
			{ op: "frame" },
			{ op: "setHidden", h: 1, hidden: true },
			{ op: "frame" },
			{ op: "getBounds", h: 1 },
			{ op: "hide", h: 0 },
			{ op: "frame" },
			{ op: "getBounds", h: 0 },
			{ op: "hideOverlay" },
			{ op: "hideOverlay" },
			{ op: "frame" },
			{ op: "state" },
		]);

// Wide characters and ANSI at overlay edges.
const EDGE_BASE = [
	"世界世界世界世界世界世界",
	"a世界世界世界世界世界世界",
	"\x1b[31mred\x1b[0m\x1b[42mgreen background text\x1b[0m",
	"\x1b]8;;https://example.com\x07linked text spans here\x1b]8;;\x07 tail",
	"😀😀😀😀😀😀😀😀😀😀",
	"éééééééé",
	"tab\there\tand\tthere",
	"\x1b[1mbold that never resets",
];
const EDGE_OVERLAYS = [
	["xx"],
	["中文中文"],
	["\x1b[44mblue overlay text\x1b[0m"],
	["a😀b"],
	["\x1b]8;;http://x\x07lnk\x1b]8;;\x07"],
	["way too wide for its width 中文"],
];
for (const lines of EDGE_OVERLAYS)
	for (const col of [0, 1, 2, 3, 5, 15])
		for (const width of [2, 3, 5])
			add(S(20, 8), [{ lines: EDGE_BASE }, { lines: Array(8).fill(lines[0]) }], [
				{ op: "show", id: 1, options: { width, row: 0, col } },
				{ op: "frame" },
			]);
for (const cols of [10, 11, 25])
	add(S(cols, 8), [{ lines: EDGE_BASE }, { lines: ["[ov]"] }], [{ op: "show", id: 1, options: { width: 4, anchor: "right-center" } }, { op: "frame" }]);

// Image lines under, beside and above overlays.
const KITTY = (c: string) => `\x1b_Ga=p,i=1,${c};\x1b\\`;
const ITERM = (up: number, w: string) => `${up ? `\x1b[${up}A` : ""}\x1b]1337;File=${w}inline=1:AAAA\x07`;
const IMAGES = [
	KITTY("c=4,r=3"),
	`ab${KITTY("c=4,r=3")}`,
	`abcdefghijkl${KITTY("c=2,r=1")}`,
	KITTY("r=2"),
	KITTY("c=3"),
	`\x1b_Gm=1,c=2,r=2;AAAA\x1b\\\x1b_Gm=0;BBBB\x1b\\`,
	ITERM(0, "width=5;"),
	ITERM(2, "width=5;"),
	`xyz${ITERM(1, "width=auto;")}`,
	ITERM(3, "name=a;width=3:"),
	`\x1b_Gc=4,r=2;no terminator`,
];
for (const image of IMAGES)
	for (const at of [0, 2, 5])
		for (const options of [{ row: 1, col: 1, width: 4 }, { row: 3, col: 10, width: 3 }, { anchor: "bottom-right", width: 2 }] as Options[]) {
			const base = Array.from({ length: 7 }, (_, i) => (i === at ? image : `text row ${i}`));
			add(S(16, 6), [{ lines: base }, { lines: ["OV", "OV"] }], [{ op: "show", id: 1, options }, { op: "frame" }]);
		}
add(S(16, 6), [{ lines: [KITTY("c=4,r=3"), "a"] }, { lines: [] }], [{ op: "show", id: 1 }, { op: "frame" }]);
add(S(16, 6), [{ lines: [ITERM(1, "width=5;")] }, { lines: [KITTY("c=2,r=1"), "x"] }, { lines: ["top"] }], [
	{ op: "show", id: 1, options: { row: 0, col: 0, width: 5 } },
	{ op: "show", id: 2, options: { row: 0, col: 0, width: 5 } },
	{ op: "frame" },
]);

// Cursor markers, fake cursors and the hardware cursor setting.
const CURSOR_LINES = [
	[`ab${C}cd`],
	[`${C}${fake("x")}rest`],
	[`end${C}${fake(" ")}`],
	[`trunc${C}${FS}y`],
	[`wide 世${C}${fake("界")}界`],
	[`${C}${fake("😀")}`],
	[`${fake("a")} unfocused ${fake("b")}`],
	[`two ${C}a${C}b`],
	[`\x1b[31m${C}${fake("\x1b[1mz\x1b[22m")}\x1b[0m`],
	[`${C}${FE}odd`],
	[`${FS}${C}${FS}x${FE}`],
	["no markers"],
];
for (const lines of CURSOR_LINES)
	for (const hw of [undefined, true, false]) {
		add(S(20, 5, hw), [{ lines: BASE }], [{ op: "fakeCursors", lines }, { op: "cursor", lines, height: 5 }]);
		add(S(20, 5, hw), [{ lines: BASE }, { lines, focusable: true }], [{ op: "show", id: 1, options: { width: 10 } }, { op: "frame" }]);
	}
add(S(20, 3), [], [
	{ op: "cursor", lines: [`a${C}`, "b", "c", "d"], height: 3 },
	{ op: "cursor", lines: ["a", `b${C}`, `c${C}x`, "d"], height: 3 },
	{ op: "cursor", lines: ["a", `b${C}`, `c${C}x`, "d"], height: 10 },
	{ op: "cursor", lines: [], height: 3 },
	{ op: "cursor", lines: [`${C}`], height: 0 },
	{ op: "showCursor", on: true },
	{ op: "fakeCursors", lines: [`${C}${fake("x")}`] },
	{ op: "showCursor", on: true },
	{ op: "showCursor", on: false },
	{ op: "fakeCursors", lines: [`${C}${fake("x")}`] },
]);
for (const hw of [true, false])
	add(S(20, 4, hw), [{ lines: [`base${C}${fake("_")}`], focusable: true, focusedLines: [`focused${C}${fake("F")}`] }, { lines: [`over${C}${fake("o")}`, `x${C}`] }], [
		{ op: "frame" },
		{ op: "setFocus", id: 0 },
		{ op: "frame" },
		{ op: "show", id: 1, options: { anchor: "top-left", width: 8 } },
		{ op: "frame" },
		{ op: "show", id: 1, options: { anchor: "bottom-left", width: 8, nonCapturing: true } },
		{ op: "frame" },
	]);

// Line resets.
add(S(20, 4), [], [
	{
		op: "resets",
		lines: ["", "plain", "a\tb", "\x1b[31m\tred\t\x1b[0m", "Thai ำ Lao ຳ", `mark${C}er${C}`, KITTY("c=1"), ITERM(0, ""), `\x1b]8;;u\x07\tlink`, "\x1b_pi:x\x07\tapc"],
	},
]);

// Input routing: listeners, cell size replies, the debug key, key releases, scheme reports.
const INPUTS = [
	"a",
	"\r",
	"\x1b",
	"😀",
	"\x1b[6;18;9t",
	"\x1b[6;0;9t",
	"\x1b[6;18;0t",
	"\x1b[6;18t",
	"\x1b[6;18;9tx",
	"\x1b[6;99999999999999999999;1t",
	"\x1b[100;6u",
	"\x1b[68;6u",
	"\x1b[27;6;100~",
	"\x1b[100;5u",
	"\x04",
	"\x1b[97;1:3u",
	"\x1b[97u",
	"\x1b[1;1:3A",
	"\x1b[200~paste :3u\x1b[201~",
	"\x1b[?997;1n",
	"\x1b[?997;2n",
	"\x1b[?997;3n",
	"\x1b]11;rgb:0000/0000/0000\x07",
	"\x1b[?62;22c",
	"",
];
for (const debug of [false, true])
	for (const release of [false, true])
		add(S(20, 5), [{ lines: ["e"], input: true, focusable: true, wantsKeyRelease: release }], [
			...(debug ? [{ op: "debug" } as Op, { op: "scheme" } as Op] : []),
			{ op: "input", data: "x" },
			{ op: "setFocus", id: 0 },
			...INPUTS.map((data): Op => ({ op: "input", data })),
			{ op: "cellSize" },
		]);
for (const listeners of [
	[{}],
	[{ consume: true }],
	[{ consume: false }],
	[{ data: "" }],
	[{ data: "rewritten" }],
	[{ data: "\x1b[6;20;10t" }],
	[{ data: "one" }, { data: "two" }],
	[{ data: "one" }, { consume: true }, { data: "never" }],
	[{ consume: false, data: "both" }, {}],
])
	add(S(20, 5), [{ lines: ["e"], input: true }], [
		{ op: "setFocus", id: 0 },
		...listeners.map((l): Op => ({ op: "listen", ...l })),
		{ op: "input", data: "k" },
		{ op: "input", data: "\x1b[?997;2n" },
		{ op: "unlisten", k: 0 },
		{ op: "input", data: "m" },
		{ op: "cellSize" },
	]);

// An overlay that goes invisible on resize, then input.
for (const second of [false, true])
	for (const preFocus of [null, 0])
		add(S(30, 10), [{ lines: ["base"], input: true, focusable: true }, { lines: ["small"], input: true }, { lines: ["big"], input: true, focusable: true }], [
			...(preFocus === null ? [] : [{ op: "setFocus", id: preFocus } as Op]),
			...(second ? [{ op: "show", id: 1 } as Op] : []),
			{ op: "show", id: 2, options: { visible: { cols: 25, rows: 8 } } },
			{ op: "state" },
			{ op: "resize", cols: 20, rows: 10 },
			{ op: "state" },
			{ op: "input", data: "a" },
			{ op: "state" },
			{ op: "resize", cols: 30, rows: 10 },
			{ op: "state" },
			{ op: "input", data: "b" },
			{ op: "state" },
			{ op: "frame" },
		]);

// Mouse dispatch to overlays, nested containers, focus targets, retargeting.
const LEAF = (mouse: Spec["mouse"], extra: Partial<Spec> = {}): Spec => ({ lines: ["leaf"], mouse, ...extra });
const RESULTS: Spec["mouse"][] = [null, {}, { handled: true }, { capture: true }, { focus: true }, { handled: false, render: false }, { focus: true, render: true }];
for (const r of RESULTS)
	for (const input of [false, true]) {
		const roots: Spec[] = [
			{ lines: BASE },
			{ children: [{ lines: ["top row"], mouse: { handled: true } }, LEAF(r), { children: [LEAF(r, { input: true }), { lines: ["x", "y"] }] }], input },
			{ lines: ["small"], mouse: r },
		];
		const points = [
			[0, 0],
			[5, 1],
			[5, 2],
			[6, 3],
			[6, 4],
			[7, 5],
			[19, 5],
			[2, 2],
			[3, 1],
			[-1, 2],
		];
		add(S(20, 6), roots, [
			{ op: "show", id: 1, options: { row: 1, col: 2, width: 10 } },
			{ op: "show", id: 6, options: { row: 2, col: 1, width: 3 } },
			{ op: "mouseOverlay", event: ev(5, 1) },
			{ op: "frame" },
			...points.map(([x, y]): Op => ({ op: "mouseOverlay", event: ev(x!, y!, { type: "wheel", button: "none", wheelDelta: 3 }) })),
			{ op: "mouse", id: 1, event: { ...ev(1, 1), height: 4, width: 10 } as never },
			{ op: "mouse", id: 1, event: { ...ev(1, 7), height: 4 } as never },
			{ op: "mouse", id: 4, event: { ...ev(0, 0), height: 3 } as never },
			{ op: "mouse", id: 1, event: { ...ev(1, 6), height: 10, width: 10 } as never },
			{ op: "invalidate" },
			{ op: "focusTarget", id: 3 },
			{ op: "focusTarget", id: 5 },
			{ op: "focusTarget", id: 0 },
			{ op: "setHidden", h: 0, hidden: true },
			{ op: "focusTarget", id: 3 },
			{ op: "mouseOverlay", event: ev(5, 2) },
			{ op: "frame" },
			{ op: "mouseOverlay", event: ev(5, 2) },
			{ op: "hide", h: 1 },
			{ op: "frame" },
			{ op: "mouseOverlay", event: ev(2, 2) },
		]);
	}
add(S(20, 6), [], [
	{ op: "mouseOverlay", event: ev(0, 0) },
	{ op: "retarget", event: ev(7, 3) as never, origin: { component: 0, originX: 2, originY: 1, width: 4, height: 2 } },
	{ op: "retarget", event: ev(0, 0, { type: "click", clickCount: 2 }) as never, origin: { component: 0, originX: 5, originY: 5, width: 1, height: 1 } },
	{ op: "fakeCursor", text: "" },
	{ op: "fakeCursor", text: "x" },
	{ op: "fakeCursor", text: "\x1b[1m世\x1b[0m" },
	{ op: "isFocusable", id: null },
]);
add(S(20, 6), [{ lines: ["a"] }, { lines: ["b"], focusable: true }, { children: [], focusable: true }, { children: [] }], [
	{ op: "isFocusable", id: 0 },
	{ op: "isFocusable", id: 1 },
	{ op: "isFocusable", id: 2 },
	{ op: "isFocusable", id: 3 },
	{ op: "add", node: { lines: ["%w wide"] } },
	{ op: "add", to: 3, node: { lines: ["in container"] } },
	{ op: "render" },
	{ op: "render", cols: 3 },
	{ op: "setLines", id: 4, lines: ["changed", "two"] },
	{ op: "render" },
	{ op: "remove", id: 5, to: 3 },
	{ op: "remove", id: 0 },
	{ op: "render" },
	{ op: "show", id: 4 },
	{ op: "invalidate" },
	{ op: "composite", lines: ["x", "y"], cols: 10, rows: 2 },
	{ op: "composite", lines: [], cols: 5, rows: 1 },
	{ op: "getBounds" },
]);
add(S(20, 6), [{ lines: ["a"] }], [{ op: "composite", lines: ["x"] }, { op: "hideOverlay" }, { op: "state" }]);

// Focus restore: seeded random op sequences over a base editor, a container with a focusable child, and overlays.
let seed = 7;
const rand = (n: number) => {
	seed = (seed * 1103515245 + 12345) % 2147483648;
	return Math.floor((seed / 2147483648) * n);
};
const pick = <T>(xs: readonly T[]): T => xs[rand(xs.length)]!;
const FOCUS_ROOTS: Spec[] = [
	{ lines: [`editor${C}`], input: true, focusable: true },
	{ children: [{ lines: ["child"], input: true, focusable: true }], input: true },
	{ lines: ["overlay A"], input: true, focusable: true },
	{ lines: ["overlay B"], input: true, focusable: true },
	{ children: [{ lines: ["inner"], input: true, focusable: true, mouse: { focus: true } }], input: true },
	{ lines: ["plain"] },
];
const OVERLAY_OPTIONS: (Options | undefined)[] = [undefined, {}, { nonCapturing: true }, { visible: { cols: 30 } }, { anchor: "top-left", width: 5 }];
for (let n = 0; n < 400; n++) {
	const ops: Op[] = [];
	let shown = 0;
	const len = 6 + rand(20);
	for (let i = 0; i < len; i++) {
		const r = rand(18);
		const h = shown ? rand(shown) : 0;
		if (r < 4 || shown === 0) {
			const options = pick(OVERLAY_OPTIONS);
			ops.push({ op: "show", id: pick([3, 4, 5, 3, 4, 2, 0]), ...(options === undefined ? {} : { options }) });
			shown++;
		} else if (r === 4) ops.push({ op: "hide", h });
		else if (r === 5) ops.push({ op: "setHidden", h, hidden: rand(2) === 0 });
		else if (r === 6) ops.push({ op: "focus", h });
		else if (r === 7) ops.push({ op: "unfocus", h });
		else if (r === 8) ops.push({ op: "unfocus", h, target: pick([null, 0, 2, 3, 6]) });
		else if (r === 9) ops.push({ op: "hideOverlay" });
		else if (r === 10) ops.push({ op: "setFocus", id: pick([null, 0, 1, 2, 3, 6, 7]) });
		else if (r === 11) ops.push({ op: "input", data: pick(["a", "\x1b[97;1:3u"]) });
		else if (r === 12) ops.push({ op: "resize", cols: pick([20, 40]), rows: 10 });
		else if (r === 13) ops.push(pick<Op>([{ op: "remove", id: 1 }, { op: "remove", id: 0 }, { op: "add", node: { lines: ["late"], input: true, focusable: true } }]));
		else if (r === 14) ops.push({ op: "isFocused", h }, { op: "isHidden", h }, { op: "getBounds", h });
		else if (r === 15) ops.push({ op: "frame" });
		else if (r === 16) ops.push({ op: "mouseOverlay", event: ev(rand(40), rand(10)) });
		else ops.push({ op: "focusTarget", id: pick([3, 6, 2]) });
		ops.push({ op: "state" });
	}
	ops.push({ op: "input", data: "z" }, { op: "state" });
	add(S(40, 10), FOCUS_ROOTS, ops);
}

// Focus restore after hiding in every order, by each way of hiding.
const perms = (xs: number[]): number[][] => (xs.length <= 1 ? [xs] : xs.flatMap((x) => perms(xs.filter((y) => y !== x)).map((p) => [x, ...p])));
for (const order of perms([0, 1, 2]))
	for (const how of ["hide", "setHidden", "hideOverlay", "unfocus"] as const)
		for (const pre of [null, 0]) {
			const ops: Op[] = [...(pre === null ? [] : [{ op: "setFocus", id: pre } as Op])];
			for (const id of [3, 4, 5]) ops.push({ op: "show", id });
			ops.push({ op: "state" });
			for (const h of order) {
				ops.push(how === "hideOverlay" ? { op: "hideOverlay" } : how === "setHidden" ? { op: "setHidden", h, hidden: true } : { op: how, h });
				ops.push({ op: "state" });
			}
			if (how === "setHidden") for (const h of order) ops.push({ op: "setHidden", h, hidden: false }, { op: "state" });
			add(S(40, 10), FOCUS_ROOTS, ops);
		}

// The blocked restore paths: focus moved off an overlay, then back by input, unfocus or unmounting the blocker.
for (const tail of [
	[{ op: "input", data: "a" }],
	[{ op: "setFocus", id: null }],
	[{ op: "setFocus", id: 0 }, { op: "input", data: "a" }],
	[{ op: "unfocus", h: 0 }, { op: "input", data: "a" }],
	[{ op: "unfocus", h: 0, target: 0 }, { op: "setFocus", id: null }],
	[{ op: "unfocus", h: 0, target: null }, { op: "input", data: "a" }],
	[{ op: "remove", id: 1 }, { op: "setFocus", id: 0 }],
	[{ op: "remove", id: 1 }, { op: "setFocus", id: null }],
	[{ op: "setHidden", h: 0, hidden: true }, { op: "input", data: "a" }, { op: "setHidden", h: 0, hidden: false }],
	[{ op: "hide", h: 0 }, { op: "input", data: "a" }],
	[{ op: "show", id: 4 }, { op: "hide", h: 1 }, { op: "input", data: "a" }],
] as Op[][])
	for (const blocker of [2, 0, 7])
		add(S(40, 10), FOCUS_ROOTS, [
			{ op: "setFocus", id: 0 },
			{ op: "show", id: 3 },
			{ op: "setFocus", id: blocker },
			{ op: "state" },
			...tail.flatMap((o) => [o, { op: "state" } as Op]),
			{ op: "input", data: "z" },
			{ op: "state" },
		]);

// A blocked restore whose blocker lost focus through the invisible-overlay redirect of input.
for (const target of [undefined, 2, null])
	add(S(40, 10), FOCUS_ROOTS, [
		{ op: "setFocus", id: 7 },
		{ op: "show", id: 4 },
		{ op: "setHidden", h: 0, hidden: true },
		{ op: "show", id: 3, options: { nonCapturing: true } },
		{ op: "focus", h: 1 },
		{ op: "setFocus", id: 0 },
		...(target === undefined ? [] : [{ op: "unfocus", h: 1, target } as Op]),
		{ op: "state" },
		{ op: "setFocus", id: 4 },
		{ op: "state" },
		{ op: "input", data: "a" },
		{ op: "state" },
	]);

writeFileSync(join(import.meta.dirname, "../tui-core-rs/inputs.jsonl"), `${out.join("\n")}\n`);
console.log(`${out.length} cases`);
