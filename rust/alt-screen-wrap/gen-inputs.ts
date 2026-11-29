// Writes rust/alt-screen-rs/inputs.jsonl: the cases `record --inputs` runs through wrap.ts. Rerun after editing:
// node rust/alt-screen-wrap/gen-inputs.ts
//
// Start and its mode sequences (plain, tmux, screen, zellij, no mouse, iTerm2 and Kitty images), frames with and
// without changes, resizes (also while scrolled), follow mode, wheel and key scrolling, semantic prompt jumps, mouse
// dispatch to components (capture, focus, clicks), the scroll bar, the scroll-to-end indicator, text selection by
// drag across wide characters and ANSI, double and triple clicks, auto-scroll, copy (OSC 52 and the callback), OSC 8
// clicks, right-click paste, search (no, one and many matches, next, previous, wrap-around, buttons), overlays,
// focus and the hardware cursor, flashes, Kitty images in scrolled content, very wide lines, stop with and without
// the exit transcript, the exit restore, and seeded random op sequences.

import { writeFileSync } from "node:fs";
import { join } from "node:path";
import type { AltOptions, Op, Setup, Spec } from "./wrap.ts";

const out: string[] = [];
const seen = new Set<string>();
function add(setup: Setup, roots: Spec[], ops: Op[]): void {
	const line = JSON.stringify({ fn: "altScreen", args: [setup, roots, ops] });
	if (seen.has(line)) return;
	seen.add(line);
	out.push(line);
}

const C = "\x1b_pi:c\x07";
const FS = "\x1b_pi:fc\x07";
const FE = "\x1b_pi:/fc\x07";
const START: Op = { op: "start" };
const R: Op = { op: "render" };
const ST: Op = { op: "state" };
const SC: Op = { op: "screen" };
const STOP: Op = { op: "stop" };
const RR: Op = { op: "requestRender" };
const inp = (data: string): Op => ({ op: "input", data });
const adv = (ms: number): Op => ({ op: "advance", ms });
const set = (id: number, lines: string[]): Op => ({ op: "setLines", id, lines });
const n = (k: number, p = "line") => Array.from({ length: k }, (_, i) => `${p} ${i}`);
const S = (cols: number, rows: number, extra: Partial<Setup> = {}): Setup => ({ cols, rows, ...extra });
const sgr = (b: number, x: number, y: number, release = false) => `\x1b[<${b};${x + 1};${y + 1}${release ? "m" : "M"}`;
const press = (x: number, y: number, b = 0) => inp(sgr(b, x, y));
const drag = (x: number, y: number, b = 32) => inp(sgr(b, x, y));
const release = (x: number, y: number, b = 0) => inp(sgr(b, x, y, true));
const move = (x: number, y: number) => inp(sgr(35, x, y));
const wheel = (dir: -1 | 1, x = 0, y = 0, mods = 0) => inp(sgr((dir < 0 ? 64 : 65) | mods, x, y));
const x10 = (b: number, x: number, y: number) => inp(`\x1b[M${String.fromCharCode(b + 32, x + 33, y + 33)}`);
const click = (x: number, y: number): Op[] => [press(x, y), release(x, y)];
const KEY = {
	pageUp: "\x1b[5~",
	pageDown: "\x1b[6~",
	top: "\x1b[1;5H",
	bottom: "\x1b[1;5F",
	prevPrompt: "\x1b[1;5A",
	nextPrompt: "\x1b[1;5B",
	prevPromptShift: "\x1b[1;6A",
	search: "\x1b[102;6u",
	enter: "\r",
	shiftEnter: "\x1b[13;2u",
	ctrlG: "\x07",
	ctrlShiftG: "\x1b[103;6u",
	escape: "\x1b",
	pageUpRelease: "\x1b[5;1:3~",
	searchRelease: "\x1b[102;6:3u",
	enterRelease: "\x1b[13;1:3u",
	focusIn: "\x1b[I",
	focusOut: "\x1b[O",
	up: "\x1b[A",
	backspace: "\x7f",
};
const type = (text: string): Op[] => [...text].map((ch) => inp(ch));
const kitty = (id: number, rows?: number, cols?: number) =>
	`\x1b_Ga=T,f=100,q=2,i=${id}${cols === undefined ? "" : `,c=${cols}`}${rows === undefined ? "" : `,r=${rows}`};QUFBQQ==\x1b\\`;
const iterm = (width = "4") => `\x1b]1337;File=inline=1;width=${width};height=2:QUFBQQ==\x07`;

const RICH = [
	"plain ascii text",
	"\x1b[31mred\x1b[0m and \x1b[1;4mbold under\x1b[0m",
	"世界世界 wide chars",
	"emoji 😀👍🏽 ok",
	"\x1b]8;;https://example.com\x07link\x1b]8;;\x07 after",
	"\x1b]133;A\x07\x1b]133;B\x07prompt marked",
	"\x1b]133;C\x1b\\st marked",
	"tab\there",
	"é combining",
	"",
	"\x1b[38;2;10;20;30mtrue\x1b[48;5;200mcolor",
	"open \x1b[7mreverse",
	"path/to-file.txt ~home_dir a+b",
	"ไทยคำ Thai",
];
const PROMPTS = [
	"\x1b]133;A\x07$ first command",
	"output 1",
	"output 2",
	"\x1b]133;A\x07$ second",
	"out a",
	"out b",
	"out c",
	"\x1b]133;A\x1b\\$ third",
	"tail 1",
	"tail 2",
	"tail 3",
];

// Layout trees. Ids: roots first (implicit document children), then `build` ops.
const lines = (l: string[], extra: Partial<Spec> = {}): Spec => ({ lines: l, ...extra });
const chat = (l: string[], extra: Partial<Spec> = {}): Spec => ({
	type: "vstack",
	children: [
		{ entry: { type: "scroll", follow: "end", primary: true, scrollbar: "always", child: { type: "container", children: [lines(l)] }, ...extra }, grow: 1 },
		{ entry: lines(["> editor"], { focusable: true, input: true, focusedLines: [`> edi${C}tor`] }), shrink: 0 },
	],
});
// build ids: vstack (base), scroll (base+1), container (base+2), lines (base+3), editor (base+4).
const layoutOps = (spec: Spec): Op[] => [{ op: "build", node: spec }];

// ---- start, frames, env ---------------------------------------------------------------------------------------------

const ENVS: Record<string, string>[] = [
	{},
	{ TMUX: "/tmp/tmux-1/default,1,0" },
	{ ZELLIJ: "0" },
	{ STY: "1.pts" },
	{ TERM: "screen-256color" },
	{ TERM: "TMUX-256color" },
	{ TERM: "xterm-256color" },
	{ TERM: "Screen" },
];
for (const env of ENVS) {
	add(S(20, 4, { env }), [lines(n(3))], [START, R, R, STOP]);
	add(S(20, 4, { env, options: { mouse: false } }), [lines(n(3))], [START, R, { op: "exit" }]);
}
add(S(20, 4), [lines(n(3))], [R, START, R, { op: "stop", preserveScreen: true }, R, START, R, STOP]);
add(S(20, 4), [lines(n(3))], [STOP, START, STOP, STOP]);
add(S(20, 4), [lines(n(3))], [{ op: "exit" }, START, { op: "exit" }, STOP, { op: "exit" }]);
add(S(20, 4, { options: { mouse: false } }), [lines(n(3))], [START, R, { op: "stop", preserveScreen: true }]);
add(S(10, 3), [lines(RICH)], [START, R, STOP]);
add(S(1, 1), [lines(RICH)], [START, R, STOP]);
add(S(0, 0), [lines(n(4))], [START, R, ST, STOP]);
for (const images of ["iterm2", "kitty", null] as const) {
	add(S(20, 4, { images }), [lines([...n(3), images === "kitty" ? kitty(9) : iterm()])], [START, R, ST, STOP, START, R, STOP]);
}

// Frames with and without changes, all-same frames, growing and shrinking, content shorter than the screen.
for (const [cols, rows] of [
	[20, 5],
	[12, 3],
	[30, 8],
]) {
	for (const a of [0, 1, 3, 7, 12]) {
		for (const b of [0, 2, 5, 9, 20]) {
			if (a === b) continue;
			add(S(cols, rows), [lines(n(a))], [START, R, set(0, n(b)), R, R, ST]);
			add(S(cols, rows), [lines(n(a))], [START, R, set(0, n(b)), RR, R, SC]);
		}
	}
	add(S(cols, rows), [lines(RICH)], [START, R, R, { op: "renderNow" }, { op: "renderNow", force: true }, ST, SC]);
}
// Very wide lines are cut, not thrown; wide characters on the cut.
for (const cols of [5, 6, 7, 10]) {
	add(S(cols, 3), [lines(["a".repeat(40), "世界世界世界世界", "\x1b[31m" + "x".repeat(30) + "\x1b[0m", "a世界b😀c"])], [START, R, STOP]);
}

// Resize, also while scrolled.
for (const [c, r] of [
	[10, 3],
	[30, 6],
	[20, 4],
	[20, 8],
]) {
	add(S(20, 4), [lines(n(12))], [START, R, { op: "resize", cols: c, rows: r }, R, ST]);
	add(S(20, 4), [lines(n(12))], [START, R, wheel(-1), wheel(-1), R, { op: "resize", cols: c, rows: r }, R, ST, SC]);
	add(S(20, 4), [], [...layoutOps(chat(n(15))), { op: "layoutRoot", id: 0 }, START, R, inp(KEY.pageUp), R, { op: "resize", cols: c, rows: r }, R, ST, SC]);
}

// Follow mode: content grows while following and while scrolled away.
add(S(20, 4), [lines(n(5))], [START, R, set(0, n(8)), RR, R, ST, wheel(-1), R, ST, set(0, n(12)), RR, R, ST, { op: "scrollToBottom" }, R, ST]);
add(S(20, 4), [lines(n(5))], [START, R, { op: "scrollBy", n: -2 }, R, ST, { op: "scrollToTop" }, R, ST, { op: "scrollBy", n: 100 }, R, ST]);
// Content changed without requestRender: a view render reuses the previous output.
add(S(20, 4), [lines(n(10))], [START, R, set(0, n(10, "new")), wheel(-1), R, SC, RR, R, SC]);
add(S(20, 4), [lines(n(10))], [START, R, set(0, n(10, "new")), { op: "scrollBy", n: -1 }, R, { op: "invalidate" }, R]);

// ---- wheel and keys -------------------------------------------------------------------------------------------------

for (const wheelScrollLines of [undefined, 1, 3, 0, 2.7, "auto"] as const) {
	for (const platform of ["linux", "darwin"]) {
		const options: AltOptions = wheelScrollLines === undefined ? {} : { wheelScrollLines };
		const ops: Op[] = [START, R, wheel(-1), adv(50), wheel(-1), adv(20), wheel(-1), adv(3), wheel(-1), adv(10), wheel(-1), R, ST];
		ops.push(adv(300), wheel(1), adv(30), wheel(1), wheel(1, 0, 0, 8), R, ST, wheel(-1, 0, 0, 8), R, ST);
		add(S(20, 5, { platform, options }), [lines(n(60))], ops);
	}
}
add(S(20, 5, { platform: "darwin", env: { SSH_TTY: "/dev/ttys1" }, options: { wheelScrollLines: "auto" } }), [lines(n(60))], [START, R, wheel(-1), adv(20), wheel(-1), adv(20), wheel(-1), R, ST]);
add(S(20, 5), [lines(n(60))], [START, R, wheel(-1), { op: "setWheelScrollLines", wheel: 4 }, wheel(-1), { op: "setWheelScrollLines", wheel: "auto" }, wheel(-1), adv(30), wheel(-1), R, ST]);
add(S(20, 5), [lines(n(30))], [START, R, x10(64, 1, 1), x10(65, 1, 1), x10(64, 1, 1), x10(66, 1, 1), x10(0, 1, 1), x10(3, 1, 1), R, ST]);
add(S(20, 5), [lines(n(30))], [START, R, inp(sgr(66, 1, 1)), inp(sgr(67, 1, 1)), inp("\x1b[<64;1;1"), inp("\x1b[<64;a;1M"), R, ST]);
add(S(20, 5), [lines(n(30))], [START, R, inp(KEY.focusIn), inp(KEY.focusOut), R, ST]);
// Scrolling keys.
for (const key of [KEY.pageUp, KEY.pageDown, KEY.top, KEY.bottom, KEY.pageUpRelease, KEY.up, "x", "\x1b[5;5~"]) {
	add(S(20, 6), [lines(n(40))], [START, R, inp(key), R, ST, inp(KEY.pageUp), inp(KEY.pageUp), inp(key), R, ST]);
}
add(S(20, 2), [lines(n(40))], [START, R, inp(KEY.pageUp), R, ST, inp(KEY.pageDown), R, ST]);
add(S(20, 1), [lines(n(40))], [START, R, inp(KEY.pageUp), R, ST]);
// Semantic prompt jumps, in the implicit and in a layout scroll view.
for (const keys of [
	[KEY.prevPrompt, KEY.prevPrompt, KEY.prevPrompt, KEY.prevPrompt, KEY.nextPrompt, KEY.nextPrompt, KEY.nextPrompt],
	[KEY.prevPromptShift, KEY.top, KEY.nextPrompt, KEY.nextPrompt],
]) {
	const ops: Op[] = [];
	for (const k of keys) ops.push(inp(k), R, ST);
	add(S(24, 4), [lines(PROMPTS)], [START, R, ...ops]);
	add(S(24, 5), [], [...layoutOps(chat(PROMPTS)), { op: "layoutRoot", id: 0 }, START, R, ...ops]);
}
add(S(24, 4), [lines(PROMPTS)], [START, inp(KEY.prevPrompt), R, inp(KEY.prevPrompt), R, ST]);

// ---- layout roots, scroll views, scroll bar -------------------------------------------------------------------------

for (const scrollbar of ["always", "auto", "hidden"] as const) {
	const tree = chat(n(30), { scrollbar, track: ["\x1b[2m", "\x1b[22m"], thumb: ["\x1b[1m", "\x1b[22m"], hideDelay: 300 });
	add(S(20, 8), [], [
		...layoutOps(tree),
		{ op: "layoutRoot", id: 0 },
		START,
		R,
		move(19, 2),
		R,
		press(19, 1),
		R,
		ST,
		drag(19, 4),
		R,
		ST,
		drag(19, 6),
		R,
		release(19, 6),
		R,
		ST,
		press(19, 6),
		R,
		release(19, 6),
		wheel(-1, 3, 3),
		R,
		adv(400),
		R,
		move(5, 2),
		R,
		ST,
	]);
}
// The auto scroll bar shows on scrolling and hides after its delay; a focused leaf taller than its slot keeps the
// cursor row visible.
add(S(20, 6), [], [
	...layoutOps(chat(n(30), { scrollbar: "auto", hideDelay: 300 })),
	{ op: "layoutRoot", id: 0 },
	START,
	R,
	wheel(-1, 3, 2),
	R,
	adv(200),
	wheel(-1, 3, 2),
	R,
	adv(299),
	R,
	adv(1),
	R,
	SC,
]);
add(S(20, 5), [], [
	{
		op: "build",
		node: {
			type: "vstack",
			children: [
				{ entry: { type: "scroll", primary: true, follow: "end", child: lines(n(10)) }, grow: 1 },
				{ entry: lines(["a", "b", "c"], { focusable: true, focusedLines: ["a", "b", `c${C}`] }), maxSize: 1, shrink: 0 },
			],
		},
	},
	{ op: "layoutRoot", id: 0 },
	START,
	R,
	{ op: "setFocus", id: 3 },
	R,
	SC,
]);
// Two scroll views side by side: wheel routing with chain and contain.
for (const overscroll of ["chain", "contain"] as const) {
	const tree: Spec = {
		type: "hstack",
		children: [
			{ entry: { type: "scroll", primary: true, follow: "end", child: lines(n(20, "left")) }, grow: 1 },
			{ entry: { type: "scroll", overscroll, child: lines(n(8, "right")) }, grow: 1 },
		],
	};
	add(S(24, 4), [], [
		...layoutOps(tree),
		{ op: "layoutRoot", id: 0 },
		START,
		R,
		wheel(1, 15, 1),
		wheel(1, 15, 1),
		wheel(1, 15, 1),
		wheel(1, 15, 1),
		wheel(1, 15, 1),
		R,
		ST,
		wheel(-1, 15, 1),
		wheel(-1, 15, 1),
		wheel(-1, 15, 1),
		wheel(-1, 15, 1),
		wheel(-1, 15, 1),
		wheel(-1, 15, 1),
		R,
		ST,
		wheel(-1, 2, 1),
		R,
		{ op: "layoutRoot", id: null },
		R,
		ST,
	]);
}
// Layout root without a primary scroll view; set and unset; same root twice.
add(S(20, 4), [lines(n(3, "doc"))], [
	{ op: "build", node: { type: "vstack", children: [lines(n(2, "top")), lines(n(2, "bottom"))] } },
	START,
	R,
	{ op: "layoutRoot", id: 1 },
	{ op: "layoutRoot", id: 1 },
	R,
	wheel(-1, 1, 1),
	inp(KEY.pageUp),
	R,
	ST,
	{ op: "layoutRoot", id: null },
	R,
	STOP,
]);

// Scroll-to-end indicator.
for (const label of ["↓ jump", "a very long jump label here", ""]) {
	add(S(20, 6, { options: { scrollToEndIndicator: label } }), [], [
		...layoutOps(chat(n(30))),
		{ op: "layoutRoot", id: 0 },
		START,
		R,
		inp(KEY.pageUp),
		R,
		SC,
		...click(9, 4),
		R,
		ST,
		inp(KEY.pageUp),
		R,
		...click(1, 4),
		R,
		ST,
	]);
	add(S(20, 4, { options: { scrollToEndIndicator: label } }), [lines(n(20))], [START, R, wheel(-1), R, SC, press(9, 3), R, ST]);
}

// ---- mouse dispatch to components -----------------------------------------------------------------------------------

for (const mouse of [{ handled: true }, { capture: true }, { focus: true }, { render: false, handled: true }, {}, null]) {
	const tree: Spec = {
		type: "vstack",
		children: [
			{ entry: { type: "scroll", primary: true, child: lines(n(10)) }, grow: 1 },
			{ entry: lines(["[button]"], { mouse, focusable: true, input: true }), shrink: 0 },
		],
	};
	add(S(20, 5), [], [
		...layoutOps(tree),
		{ op: "layoutRoot", id: 0 },
		START,
		R,
		press(2, 4),
		drag(4, 4),
		release(4, 4),
		R,
		ST,
		press(3, 4),
		release(3, 4),
		adv(100),
		press(3, 4),
		release(3, 4),
		adv(100),
		press(3, 4),
		release(3, 4),
		adv(100),
		press(3, 4),
		release(3, 4),
		adv(600),
		press(3, 4),
		release(3, 4),
		move(3, 4),
		wheel(-1, 3, 4),
		R,
		ST,
		inp("k"),
	]);
	// Components inside the implicit document (Container.handleMouse).
	add(S(20, 5), [lines(n(3)), lines(["[a]", "[b]"], { mouse, input: true }), { children: [lines(["x"], { mouse })] }], [
		START,
		R,
		press(1, 3),
		release(1, 3),
		press(1, 4),
		drag(2, 4),
		release(2, 4),
		press(1, 5),
		release(1, 5),
		R,
		ST,
	]);
}

// ---- selection ------------------------------------------------------------------------------------------------------

const SEL_LINES = [
	"hello world foo",
	"\x1b[31mred\x1b[0m mixed \x1b[1mbold\x1b[0m end",
	"世界世界 wide 😀 x",
	"path/to-file.txt ~home_dir a+b",
	"\x1b]8;;https://example.com/x\x07link text\x1b]8;;\x07 after",
	"    indented   ",
	"last line",
];
const selCases: Op[][] = [
	[press(0, 0), drag(4, 0), release(4, 0)],
	[press(2, 1), drag(9, 2), release(9, 2)],
	[press(9, 2), drag(1, 0), release(1, 0)],
	[press(1, 2), drag(3, 2), release(3, 2)],
	[press(2, 2), drag(2, 3), release(2, 3)],
	[press(0, 5), drag(14, 5), release(14, 5)],
	[press(5, 0), release(5, 0)],
	[press(5, 0), drag(5, 0), release(5, 0)],
	[press(3, 0), drag(8, 0), inp(KEY.focusOut), release(8, 0)],
	[press(3, 0), drag(8, 0), release(8, 0, 3)],
	[press(3, 0), drag(8, 0), release(8, 0, 1)],
	[press(3, 0, 2), drag(8, 0, 34), release(8, 0, 2)],
	[press(3, 0, 4), drag(8, 0, 36), release(8, 0, 4)],
	[press(30, 9), drag(-1, -1), release(0, 0)],
	[drag(4, 0), release(4, 0)],
	[release(4, 0)],
];
for (const sel of selCases) {
	add(S(24, 7), [lines(SEL_LINES)], [START, R, ...sel, R, ST, SC, { op: "copy" }, STOP]);
}
// Double and triple clicks, within and past the window, on words, joiners, wide characters and blanks.
for (const [x, y] of [
	[2, 0],
	[8, 0],
	[11, 0],
	[5, 3],
	[18, 3],
	[1, 2],
	[9, 2],
	[13, 2],
	[2, 5],
	[20, 0],
	[2, 1],
]) {
	add(S(24, 7), [lines(SEL_LINES)], [START, R, ...click(x, y), adv(100), ...click(x, y), R, ST, SC, { op: "copy" }]);
	add(S(24, 7), [lines(SEL_LINES)], [START, R, ...click(x, y), adv(100), ...click(x, y), adv(100), ...click(x, y), R, SC, { op: "copy" }]);
}
add(S(24, 7), [lines(SEL_LINES)], [START, R, ...click(2, 0), adv(600), ...click(2, 0), R, SC, { op: "copy" }]);
add(S(24, 7), [lines(SEL_LINES)], [START, R, ...click(2, 0), adv(100), ...click(8, 0), R, SC]);
add(S(24, 7), [lines(SEL_LINES)], [START, R, ...click(2, 0), adv(100), ...click(2, 0), adv(100), ...click(2, 0), adv(100), ...click(2, 0), R, SC]);
// Word and line granularity drags.
add(S(24, 7), [lines(SEL_LINES)], [START, R, ...click(8, 0), adv(50), press(8, 0), drag(3, 3), release(3, 3), R, SC, { op: "copy" }]);
add(S(24, 7), [lines(SEL_LINES)], [START, R, ...click(8, 3), adv(50), press(8, 3), drag(2, 0), release(2, 0), R, SC, { op: "copy" }]);
add(S(24, 7), [lines(SEL_LINES)], [START, R, ...click(8, 1), adv(50), ...click(8, 1), adv(50), press(8, 1), drag(3, 4), release(3, 4), R, SC, { op: "copy" }]);
add(S(24, 7), [lines(SEL_LINES)], [START, R, ...click(8, 3), adv(50), ...click(8, 3), adv(50), press(8, 3), drag(3, 0), drag(20, 0), release(20, 0), R, SC, { op: "copy" }]);
// Copy paths: OSC 52, the callback (ok, failed, message), copy on select off, reset.
for (const copySelection of [undefined, true, false, "no clipboard"] as const) {
	for (const copyOnSelect of [undefined, false]) {
		const options: AltOptions = { ...(copySelection === undefined ? {} : { copySelection }), ...(copyOnSelect === undefined ? {} : { copyOnSelect }) };
		add(S(24, 7, { options }), [lines(SEL_LINES)], [START, R, press(0, 0), drag(10, 1), release(10, 1), R, ST, { op: "copy" }, R, adv(1500), R, adv(5000), R, ST]);
	}
}
add(S(24, 7), [lines(SEL_LINES)], [START, R, press(0, 0), drag(10, 1), release(10, 1), { op: "setCopyOnSelect", on: false }, ST, { op: "resetSelection" }, R, ST, { op: "copy" }]);
add(S(24, 7), [lines(SEL_LINES)], [START, R, press(0, 0), drag(10, 1), { op: "copy" }, release(10, 1), R]);
// Selection in a scroll view while it scrolls (wheel, auto-scroll at the edges, follow).
add(S(20, 6), [], [
	...layoutOps(chat(n(40), { scrollbar: "hidden" })),
	{ op: "layoutRoot", id: 0 },
	START,
	R,
	press(2, 2),
	drag(5, 3),
	R,
	wheel(-1, 5, 3),
	R,
	drag(6, 0),
	adv(49),
	R,
	adv(1),
	R,
	adv(100),
	R,
	ST,
	drag(6, 2),
	adv(100),
	R,
	drag(6, 4),
	adv(150),
	R,
	release(6, 4),
	R,
	ST,
	{ op: "copy" },
	adv(2000),
]);
add(S(20, 6), [], [
	...layoutOps(chat(n(12), { scrollbar: "hidden" })),
	{ op: "layoutRoot", id: 0 },
	START,
	R,
	press(2, 3),
	drag(6, 0),
	adv(1000),
	R,
	ST,
	inp(KEY.focusOut),
	adv(100),
	R,
	ST,
	press(2, 1),
	drag(4, 1),
	release(4, 1),
	set(3, n(12, "replaced")),
	RR,
	R,
	{ op: "copy" },
	press(3, 5),
	drag(5, 5),
	release(5, 5),
	R,
	{ op: "copy" },
]);
add(S(20, 6), [lines(n(30))], [START, R, press(2, 2), drag(6, 0), adv(200), R, drag(6, 5), adv(200), R, release(6, 5), R, { op: "copy" }]);
// Selection with an overlay open, and an overlay over a selection.
add(S(24, 7), [lines(SEL_LINES)], [
	{ op: "build", node: lines(["┌ overlay ┐", "└─────────┘"]) },
	START,
	R,
	press(0, 0),
	drag(10, 2),
	release(10, 2),
	{ op: "show", id: 1, options: { anchor: "center", width: 11 } },
	R,
	press(1, 6),
	drag(5, 6),
	release(5, 6),
	R,
	{ op: "copy" },
	{ op: "hide" },
	R,
]);
// OSC 8 links: click opens, drag does not, no openUrl selects.
for (const openUrl of [true, false]) {
	add(S(24, 7, { options: { openUrl } }), [lines(SEL_LINES)], [START, R, ...click(2, 4), R, ST, press(2, 4), drag(4, 4), release(4, 4), R, ST, ...click(15, 4), R]);
}
// Right-click paste: only on win32, and not in vscode or tabby.
for (const [platform, env, paste] of [
	["win32", {}, true],
	["win32", { TERM_PROGRAM: "vscode" }, true],
	["win32", { TERM_PROGRAM: "Tabby" }, true],
	["linux", {}, true],
	["win32", {}, false],
] as const) {
	add(S(24, 7, { platform, env, options: { onRightClickPaste: paste } }), [lines(SEL_LINES)], [START, R, press(2, 2, 2), release(2, 2, 2), press(2, 2, 6), R, ST]);
}

// ---- search ---------------------------------------------------------------------------------------------------------

const SEARCH_LINES = [
	"alpha beta gamma",
	"\x1b[31mbeta\x1b[0m in red",
	"nothing here",
	"BETA upper",
	"世界 beta 世界",
	"a long line with beta at the far end of the line beta",
	"gamma",
	"beta",
	"end",
];
const searchRuns: Op[][] = [
	[...type("zzz"), R],
	[...type("gamma"), R, inp(KEY.enter), R, inp(KEY.enter), R, inp(KEY.enter), R],
	[...type("beta"), R, inp(KEY.enter), R, inp(KEY.enter), R, inp(KEY.enter), R, inp(KEY.enter), R, inp(KEY.enter), R, inp(KEY.enter), R, inp(KEY.enter), R],
	[...type("beta"), R, inp(KEY.shiftEnter), R, inp(KEY.shiftEnter), R, inp(KEY.ctrlShiftG), R, inp(KEY.ctrlG), R],
	[...type("bet"), R, ...type("a"), R, inp(KEY.backspace), R, inp(KEY.backspace), inp(KEY.backspace), inp(KEY.backspace), R],
	[...type("end"), R, inp(KEY.escape), R, ST],
	[...type("beta"), R, inp(KEY.search), R, ST],
	[...type("beta"), R, inp(KEY.searchRelease), inp(KEY.enterRelease), R],
	[...type("  "), R, inp(KEY.enter), R],
	[...type("界"), R, inp(KEY.enter), R],
	[inp(KEY.enter), R, ...type("e"), R, inp(KEY.enter), R, inp(KEY.shiftEnter), inp(KEY.shiftEnter), R],
	[...type("beta"), R, inp(KEY.pageUp), R, wheel(-1, 2, 2), R, ST],
];
for (const run of searchRuns) {
	add(S(40, 5), [lines(SEARCH_LINES)], [START, R, inp(KEY.search), R, ...run, ST]);
}
for (const run of searchRuns.slice(1, 5)) {
	add(S(40, 6), [], [...layoutOps(chat([...SEARCH_LINES, ...SEARCH_LINES])), { op: "layoutRoot", id: 0 }, START, R, inp(KEY.search), R, ...run, ST]);
}
// Styles, the navigation buttons (hover and click), narrow overlays.
add(
	S(40, 5, {
		options: {
			searchMatchStyle: ["<", ">"],
			searchCurrentMatchStyle: ["[", "]"],
			searchNavigationButtonStyle: [["(", ")"], ["{", "}"]],
		},
	}),
	[lines(SEARCH_LINES)],
	[START, R, inp(KEY.search), ...type("beta"), R, SC, move(30, 3), R, move(37, 3), R, move(33, 3), R, ...click(37, 3), R, ...click(33, 3), R, press(33, 3, 1), R, move(1, 1), R, SC, ST],
);
for (const cols of [32, 34, 50, 80]) {
	const ops: Op[] = [START, R, inp(KEY.search), ...type("beta"), R, SC];
	for (let x = 10; x < cols; x += 3) ops.push(move(x, 3), ...click(x, 3));
	ops.push(R, SC, ST);
	add(S(cols, 6), [lines(SEARCH_LINES)], ops);
}
// Content changes under an open search; search closed by stop.
add(S(40, 5), [lines(SEARCH_LINES)], [START, R, inp(KEY.search), ...type("beta"), R, inp(KEY.enter), R, set(0, SEARCH_LINES.slice(3)), RR, R, set(0, [...SEARCH_LINES, "beta again"]), RR, R, inp(KEY.enter), R, set(0, ["none"]), RR, R, ST, STOP]);
add(S(40, 5), [lines(SEARCH_LINES)], [START, R, inp(KEY.search), ...type("beta"), R, inp(KEY.focusOut), inp(KEY.pageUp), R, { op: "resize", cols: 30, rows: 4 }, R, inp(KEY.enter), R, ST]);
add(S(40, 5), [lines(SEARCH_LINES)], [START, inp(KEY.search), ...type("beta"), inp(KEY.search), inp(KEY.search), ...type("gam"), R, ST]);
// Search while another overlay or a capturing component holds focus.
add(S(40, 5), [lines(SEARCH_LINES), lines(["> in"], { focusable: true, input: true, capturesViewportInput: true })], [
	START,
	{ op: "setFocus", id: 1 },
	R,
	inp(KEY.pageUp),
	inp("a"),
	R,
	inp(KEY.search),
	R,
	...type("beta"),
	R,
	inp(KEY.pageUp),
	R,
	ST,
	inp(KEY.escape),
	R,
	ST,
	inp(KEY.pageUp),
	R,
]);

// ---- overlays, focus, cursor ----------------------------------------------------------------------------------------

const OVERLAYS = [
	{ anchor: "center", width: 10 },
	{ anchor: "top-right", width: "50%", margin: 1 },
	{ anchor: "bottom-left", width: 8, maxHeight: 2 },
	{ row: 1, col: 2, width: 6 },
	{ anchor: "center", width: 10, nonCapturing: true },
	{ anchor: "center", width: 10, visible: { cols: 30 } },
];
for (const options of OVERLAYS) {
	add(S(24, 6), [lines(n(20)), lines(["> ed"], { focusable: true, input: true })], [
		{ op: "build", node: lines(["┌ pick ┐", "│ one  │", "└──────┘"], { focusable: true, input: true, mouse: { handled: true } }) },
		START,
		{ op: "setFocus", id: 1 },
		R,
		{ op: "show", id: 2, options },
		R,
		ST,
		inp(KEY.pageUp),
		inp("x"),
		R,
		ST,
		press(12, 2),
		release(12, 2),
		wheel(-1, 12, 2),
		wheel(-1, 0, 5),
		R,
		{ op: "resize", cols: 32, rows: 7 },
		R,
		{ op: "setHidden", hidden: true },
		R,
		inp("y"),
		ST,
		{ op: "setHidden", hidden: false },
		{ op: "hide" },
		R,
		ST,
	]);
}
// Hardware cursor, fake cursors, cursor beyond the width.
for (const showHardwareCursor of [false, true]) {
	add(S(20, 4, { showHardwareCursor }), [lines(n(2)), lines(["> ed"], { focusable: true, focusedLines: [`> ab${C}${FS}c${FE}d`] })], [
		START,
		R,
		{ op: "setFocus", id: 1 },
		R,
		{ op: "showCursor", on: !showHardwareCursor },
		R,
		set(1, ["x"]),
		RR,
		R,
		{ op: "setFocus", id: null },
		R,
		ST,
	]);
	add(S(8, 3, { showHardwareCursor }), [lines([`${"x".repeat(12)}${C}`])], [START, R, { op: "resize", cols: 20, rows: 3 }, R]);
}
// Keys go to the focused component; releases only when it wants them.
for (const wantsKeyRelease of [false, true]) {
	add(S(20, 4), [lines(n(10)), lines(["> ed"], { focusable: true, input: true, wantsKeyRelease })], [START, { op: "setFocus", id: 1 }, R, inp("a"), inp(KEY.pageUpRelease), inp("\x1b[97;1:3u"), inp(KEY.pageUp), R, ST]);
}

// ---- flashes ------------------------------------------------------------------------------------------------------

add(S(20, 4), [lines(n(6))], [START, R, { op: "flash", message: "Saved" }, R, { op: "flash", message: "a very long flash message", ms: 200 }, R, adv(150), R, adv(100), R, adv(900), R, { op: "flash", message: "neg", ms: -5 }, adv(1), R]);
add(S(20, 2), [lines(n(6))], [START, R, { op: "flash", message: "one" }, { op: "flash", message: "two" }, { op: "flash", message: "three" }, R, STOP, adv(2000), START, R]);
add(S(20, 4), [lines(n(6))], [{ op: "flash", message: "before start" }, START, R, adv(1000), R]);

// ---- images -------------------------------------------------------------------------------------------------------

const meta = (id: number, rows: number, extra: Record<string, number> = {}) => ({
	op: "register" as const,
	metadata: { imageId: id, rows, columns: 4, widthPx: 36, heightPx: rows * 18, ...extra },
});
const KIMG = (id: number, rows: number) => [kitty(id, rows, 4), ...Array.from({ length: rows - 1 }, () => "")];
add(S(20, 5, { images: "kitty" }), [lines([...n(4), ...KIMG(1, 2), ...n(4, "mid"), ...KIMG(2, 3), ...n(5, "end")])], [
	meta(1, 2),
	meta(2, 3),
	START,
	R,
	wheel(-1),
	R,
	wheel(-1),
	wheel(-1),
	wheel(-1),
	R,
	inp(KEY.top),
	R,
	inp(KEY.bottom),
	R,
	{ op: "resize", cols: 24, rows: 5 },
	R,
	STOP,
]);
add(S(20, 5, { images: "kitty" }), [lines([...KIMG(1, 2), ...n(3)])], [START, R, set(0, [...KIMG(1, 2), ...n(3, "x")]), RR, R, meta(1, 2), set(0, [...KIMG(1, 2), ...n(3, "y")]), RR, R, R, meta(1, 2, { widthPx: 40 }), RR, R, STOP]);
add(S(20, 5, { images: "kitty" }), [lines([...n(2), kitty(5), "a", "b"])], [START, R, { op: "build", node: lines(["over"]) }, { op: "show", id: 1, options: { row: 2, col: 0, width: 6 } }, R, { op: "hide" }, R, press(0, 0), drag(5, 3), release(5, 3), R]);
// Many images scrolled off: eviction from the upload cache.
{
	const content: string[] = [];
	const ops: Op[] = [];
	for (let i = 1; i <= 20; i++) {
		content.push(kitty(i, 1, 4), `text ${i}`);
		ops.push(meta(i, 1, i === 3 ? { widthPx: 5000, heightPx: 5000 } : {}));
	}
	const sweep = (dir: -1 | 1) => Array.from({ length: 20 }, () => [wheel(dir), wheel(dir), R]).flat();
	add(S(20, 4, { images: "kitty" }), [lines(content)], [...ops, START, R, ...sweep(-1), inp(KEY.top), R, ...sweep(1), STOP]);
}
add(S(20, 4, { images: "iterm2" }), [lines([...n(2), iterm(), "after"])], [START, R, wheel(-1), R, set(0, [...n(2, "x"), iterm(), "after"]), RR, R, STOP, ST]);
add(S(20, 4, { images: "iterm2" }), [lines(n(3))], [START, { op: "stop", preserveScreen: true }, START, { op: "exit" }]);

// ---- seeded random sequences ----------------------------------------------------------------------------------------

let seed = 7;
const rand = (k: number) => {
	seed = (seed * 1103515245 + 12345) % 2147483648;
	return seed % k;
};
const pick = <T>(xs: readonly T[]): T => xs[rand(xs.length)]!;
for (let i = 0; i < 120; i++) {
	const layout = rand(2) === 0;
	const cols = pick([16, 20, 30]);
	const rows = pick([3, 5, 7]);
	const content = Array.from({ length: rand(25) }, () => pick([...RICH, ...SEARCH_LINES, ...n(4)]));
	const setup = S(cols, rows, {
		env: pick([{}, { TMUX: "1" }]),
		showHardwareCursor: rand(4) === 0,
		options: { ...(rand(3) === 0 ? { scrollToEndIndicator: "↓ end" } : {}), ...(rand(4) === 0 ? { copySelection: true } : {}) },
	});
	const roots: Spec[] = layout ? [] : [lines(content)];
	const ops: Op[] = layout ? [...layoutOps(chat(content)), { op: "layoutRoot", id: 0 }] : [];
	ops.push(START, R);
	const target = layout ? 3 : 0;
	for (let k = 0, m = 5 + rand(20); k < m; k++) {
		const x = rand(cols + 2) - 1;
		const y = rand(rows + 1);
		switch (rand(16)) {
			case 0:
				ops.push(wheel(pick([-1, 1]), x, y));
				break;
			case 1:
				ops.push(inp(pick([KEY.pageUp, KEY.pageDown, KEY.top, KEY.bottom, KEY.prevPrompt])));
				break;
			case 2:
				ops.push(press(x, y), drag(rand(cols), rand(rows)), release(rand(cols), rand(rows)));
				break;
			case 3:
				ops.push(...click(x, y));
				break;
			case 4:
				ops.push(inp(KEY.search));
				break;
			case 5:
				ops.push(...type(pick(["beta", "a", "zz", "line"])));
				break;
			case 6:
				ops.push(inp(pick([KEY.enter, KEY.shiftEnter, KEY.escape])));
				break;
			case 7:
				ops.push({ op: "resize", cols: pick([16, 20, 30]), rows: pick([3, 5, 7]) });
				break;
			case 8:
				ops.push(set(target, Array.from({ length: rand(25) }, () => pick([...RICH, ...n(4)]))), RR);
				break;
			case 9:
				ops.push(adv(pick([10, 60, 400, 1200])));
				break;
			case 10:
				ops.push(move(x, y));
				break;
			case 11:
				ops.push({ op: "flash", message: pick(["hi", "Copied!"]) });
				break;
			case 12:
				ops.push(ST);
				break;
			default:
				ops.push(R);
		}
		if (rand(2) === 0) ops.push(R);
	}
	ops.push(R, ST, SC, { op: "copy" }, pick([STOP, { op: "stop", preserveScreen: true }, { op: "exit" }]));
	add(setup, roots, ops);
}

writeFileSync(join(import.meta.dirname, "../alt-screen-rs/inputs.jsonl"), `${out.join("\n")}\n`);
console.log(`${out.length} cases`);
