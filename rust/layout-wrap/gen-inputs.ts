// Writes rust/layout-rs/inputs.jsonl: the cases `record --inputs` runs through wrap.ts. Rerun after editing:
// node rust/layout-wrap/gen-inputs.ts
//
// Nested stacks with scroll views at many viewport sizes, content shorter and longer than the viewport, every scroll
// op and scroll bar mode, the hide timer, Kitty images cropped at scroll edges, cursor markers scrolled out, wide
// characters at box and scroll bar edges, hit tests, the render cache reused across frames, and transcript search
// over ANSI-styled, CJK and emoji text (no matches, many matches, matches across lines, case folding traps), plus the
// search box itself at every width.

import { writeFileSync } from "node:fs";
import { join } from "node:path";
import type { Child, Node, Op, Style } from "./wrap.ts";

const out: string[] = [];
const seen = new Set<string>();
function add(tree: Node, ops: Op[]): void {
	const line = JSON.stringify({ fn: "layout", args: [tree, ops] });
	if (seen.has(line)) return;
	seen.add(line);
	out.push(line);
}

const CURSOR = "\x1b_pi:c\x07";
const lines = (...l: string[]): Node => ({ type: "lines", lines: l });
const numbered = (n: number, prefix = "line"): string[] => Array.from({ length: n }, (_, i) => `${prefix} ${i}`);
const frame = (width: number, height: number, reuse?: boolean): Op => ({ op: "frame", width, height, ...(reuse ? { reuse } : {}) });
const frames = (...sizes: [number, number][]): Op[] => sizes.map(([w, h]) => frame(w, h));
const SIZES: [number, number][] = [
	[1, 1],
	[2, 3],
	[10, 3],
	[20, 6],
	[40, 12],
	[80, 24],
];
const STYLED = [
	"\x1b[31mred\x1b[0m plain \x1b[1mbold\x1b[22m",
	"\x1b[44mbackground to the end of the row\x1b[49m",
	"世界你好こんにちは한국어テキストです",
	"ab世界cd你好ef",
	"😀 emoji 👨‍👩‍👧 family 🇯🇵 flag",
	"\x1b]8;;https://example.com\x07a link\x1b]8;;\x07 after",
	"\x1b]133;A\x07\x1b]133;B\x07prompt line",
	"\x1b]133;C\x1b\\output line",
	"",
	"   leading spaces",
	"tab\there",
	"é combining and zero​width",
];
const transcript = (n: number): string[] => Array.from({ length: n }, (_, i) => STYLED[i % STYLED.length]! || `row ${i}`);
const scroll = (child: Node, extra: Partial<Node> = {}): Node => ({ type: "scroll", child, ...extra });
const grow = (entry: Node, more: Partial<Child> = {}): Child => ({ entry, grow: 1, ...more }) as Child;
const chat = (content: Node, extra: Partial<Node> = {}): Node => ({
	type: "vstack",
	children: [lines("header"), grow(scroll(content, { primary: true, ...extra })), lines("> editor", "footer")],
});

// 1. A chat layout: header, primary scroll view, footer; content shorter and longer than the viewport, every scroll
// bar and follow mode, at every size.
for (const n of [0, 1, 3, 8, 40])
	for (const scrollbar of [undefined, "auto", "always"] as const)
		for (const follow of [undefined, "end"] as const) {
			const extra: Partial<Node> = { ...(scrollbar ? { scrollbar } : {}), ...(follow ? { follow } : {}) };
			add(chat(lines(...numbered(n)), extra), [...frames(...SIZES), { op: "state", id: 2 }]);
			add(chat(lines(...numbered(n)), extra), [
				frame(20, 8),
				{ op: "state", id: 2 },
				{ op: "scrollBy", id: 2, n: 3 },
				frame(20, 8),
				{ op: "state", id: 2 },
				{ op: "scrollBy", id: 2, n: 100 },
				frame(20, 8),
				{ op: "state", id: 2 },
				{ op: "scrollBy", id: 2, n: -2 },
				{ op: "scrollBy", id: 2, n: 0 },
				frame(20, 8, true),
				{ op: "state", id: 2 },
				{ op: "scrollTo", id: 2, n: 5 },
				frame(20, 8),
				{ op: "scrollToStart", id: 2 },
				frame(20, 8),
				{ op: "state", id: 2 },
				{ op: "scrollToEnd", id: 2 },
				frame(20, 8),
				{ op: "state", id: 2 },
				{ op: "scrollToEnd", id: 2 },
				{ op: "scrollToStart", id: 2 },
				{ op: "scrollBy", id: 2, n: -1 },
				{ op: "scrollTo", id: 2, n: 1e9, disableFollow: true },
				{ op: "state", id: 2 },
				frame(20, 8),
				{ op: "state", id: 2 },
				{ op: "scrollTo", id: 2, n: 1e9 },
				{ op: "state", id: 2 },
				frame(20, 5),
				{ op: "state", id: 2 },
			]);
		}

// Odd scroll positions: fractions, NaN-like (non-finite) and negative targets, before and after the first layout.
for (const n of [-3, 2.7, -0.5, 1e9, Number.MAX_SAFE_INTEGER])
	add(chat(lines(...numbered(30))), [
		{ op: "scrollTo", id: 2, n },
		{ op: "scrollBy", id: 2, n },
		{ op: "state", id: 2 },
		frame(30, 10),
		{ op: "scrollBy", id: 2, n },
		{ op: "state", id: 2 },
		{ op: "scrollTo", id: 2, n },
		{ op: "state", id: 2 },
		frame(30, 10),
	]);

// 2. Follow-end while content grows and shrinks; reused render cache (no re-render) versus a fresh frame.
for (const follow of [undefined, "end"] as const)
	add(chat(lines(...numbered(10)), follow ? { follow } : {}), [
		frame(20, 7),
		{ op: "state", id: 2 },
		{ op: "setLines", id: 3, lines: numbered(14) },
		frame(20, 7, true),
		{ op: "state", id: 2 },
		frame(20, 7),
		{ op: "state", id: 2 },
		{ op: "scrollBy", id: 2, n: -3 },
		{ op: "setLines", id: 3, lines: numbered(20) },
		frame(20, 7),
		{ op: "state", id: 2 },
		{ op: "scrollToEnd", id: 2 },
		{ op: "setLines", id: 3, lines: numbered(2) },
		frame(20, 7),
		{ op: "state", id: 2 },
		{ op: "setLines", id: 3, lines: numbered(30) },
		frame(20, 7),
		{ op: "state", id: 2 },
		frame(25, 7, true),
		frame(25, 9, true),
	]);

// 3. The scroll bar: auto shows while scrolling and hides after the delay; active keeps it; mode changes.
for (const hideDelay of [undefined, 0, 50, -5, 2.5])
	add(chat(lines(...numbered(30)), { scrollbar: "auto", ...(hideDelay === undefined ? {} : { hideDelay }) }), [
		frame(20, 8),
		{ op: "state", id: 2 },
		{ op: "scrollBy", id: 2, n: 4 },
		{ op: "state", id: 2 },
		frame(20, 8),
		{ op: "scrollbarAt", id: 2 },
		{ op: "advance", ms: 40 },
		{ op: "state", id: 2 },
		{ op: "scrollBy", id: 2, n: 1 },
		{ op: "advance", ms: 999 },
		{ op: "state", id: 2 },
		{ op: "advance", ms: 1 },
		{ op: "state", id: 2 },
		frame(20, 8),
		{ op: "scrollbarAt", id: 2 },
		{ op: "scrollbarAt", id: 2, hidden: true },
		{ op: "setScrollbarActive", id: 2, active: true },
		{ op: "setScrollbarActive", id: 2, active: true },
		{ op: "state", id: 2 },
		frame(20, 8),
		{ op: "advance", ms: 5000 },
		{ op: "state", id: 2 },
		{ op: "setScrollbar", id: 2, scrollbar: "always" },
		frame(20, 8),
		{ op: "setScrollbar", id: 2, scrollbar: "auto" },
		{ op: "state", id: 2 },
		{ op: "setScrollbarActive", id: 2, active: false },
		{ op: "advance", ms: 2000 },
		{ op: "state", id: 2 },
		{ op: "setScrollbar", id: 2, scrollbar: "hidden" },
		{ op: "setScrollbar", id: 2, scrollbar: "hidden" },
		{ op: "state", id: 2 },
		frame(20, 8),
		{ op: "scrollbarAt", id: 2, hidden: true },
	]);
const TRACK: Style = ["<", ">"];
const THUMB: Style = ["\x1b[7m", "\x1b[27m"];
add(chat(lines(...numbered(30))), [
	frame(20, 8),
	{ op: "setScrollbarActive", id: 2, active: true },
	{ op: "setScrollbar", id: 2, scrollbar: "auto" },
	{ op: "state", id: 2 },
	{ op: "scrollBy", id: 2, n: 2 },
	{ op: "advance", ms: 3000 },
	{ op: "state", id: 2 },
	frame(20, 8),
]);
// Scroll bar cells over styled, wide and short rows, with custom styles; the thumb at every position.
for (const scrollbar of ["auto", "always"] as const)
	for (const width of [1, 2, 5, 9, 10, 11, 20])
		add(chat(lines(...transcript(24)), { scrollbar, track: TRACK, thumb: THUMB }), [
			{ op: "setScrollbarActive", id: 2, active: true },
			frame(width, 9),
			{ op: "scrollBy", id: 2, n: 5 },
			frame(width, 9),
			{ op: "scrollBy", id: 2, n: 50 },
			frame(width, 9),
			{ op: "scrollbarAt", id: 2 },
			{ op: "render", id: 2, width },
		]);

// 4. Nested stacks and scroll views: side by side panes, a scroll view inside a scroll view, alignment, gaps.
const panes = (align?: "stretch" | "start" | "center" | "end", gap?: number): Node => ({
	type: "hstack",
	...(align ? { align } : {}),
	...(gap === undefined ? {} : { gap }),
	children: [
		grow(scroll(lines(...numbered(12, "left")), { scrollbar: "always" })),
		lines("|", "|", "|"),
		grow(scroll(lines(...transcript(9)), { primary: true })),
		{ entry: lines("narrow"), basis: 6, shrink: 0 },
	],
});
for (const align of [undefined, "start", "center", "end"] as const)
	for (const gap of [undefined, 0, 1, 3]) {
		add(panes(align, gap), [
			...frames(...SIZES, [33, 5]),
			{ op: "scrollBy", id: 1, n: 4 },
			{ op: "scrollBy", id: 4, n: 2 },
			frame(40, 6),
			{ op: "boxesAt", x: 3, y: 2 },
			{ op: "scrollViewsAt", x: 3, y: 2 },
			{ op: "scrollViewsAt", x: 25, y: 1 },
			{ op: "boxesAt", x: 39, y: 0 },
			{ op: "render", width: 40 },
		]);
		add({ type: "vstack", ...(gap === undefined ? {} : { gap }), children: [lines("top"), grow(panes(align, gap)), lines("bottom")] }, [
			...frames([30, 8], [60, 4], [12, 12]),
		]);
	}
const inner = scroll(lines(...numbered(10, "inner")), { scrollbar: "always", overscroll: "contain" });
const nestedTree = (primaryInner: boolean): Node => ({
	type: "scroll",
	scrollbar: "always",
	child: {
		type: "vstack",
		children: [lines(...numbered(6, "outer")), { entry: { ...inner, ...(primaryInner ? { primary: true } : {}) }, basis: 4 }, lines(...numbered(6, "tail"))],
	},
});
for (const primaryInner of [false, true])
	add(nestedTree(primaryInner), [
		frame(24, 8),
		{ op: "state", id: 0 },
		{ op: "state", id: 3 },
		{ op: "scrollBy", id: 3, n: 3 },
		{ op: "scrollBy", id: 0, n: 5 },
		frame(24, 8),
		{ op: "scrollViewsAt", x: 2, y: 2 },
		{ op: "scrollViewsAt", x: 23, y: 0 },
		{ op: "boxesAt", x: 2, y: 2 },
		{ op: "boxesAt", x: 30, y: 2 },
		{ op: "scrollbarAt", id: 3 },
		{ op: "scrollbarAt", id: 0 },
		{ op: "scrollBy", id: 0, n: 50 },
		frame(24, 8),
		{ op: "state", id: 3 },
		{ op: "render", width: 24 },
		{ op: "render", id: 3, width: 10 },
	]);

// Stack sizing: basis, grow, shrink, min/max sizes and entries shown only at large enough viewports.
const sized = (horizontal: boolean): Node => ({
	type: horizontal ? "hstack" : "vstack",
	gap: 1,
	children: [
		{ entry: lines("a1", "a2", "a3"), basis: 2, minSize: 1 },
		{ entry: lines("b1 wide wide", "b2"), grow: 2, maxSize: 8 },
		{ entry: lines("c1"), visible: 30 },
		{ entry: lines("d1", "d2"), visibleRows: 10, shrink: 0 },
		{ entry: scroll(lines(...numbered(9))), grow: 1, shrink: 3, minSize: 2 },
		{ entry: lines("e"), basis: "auto", maxSize: 0 },
	],
});
for (const horizontal of [false, true]) add(sized(horizontal), [...frames(...SIZES, [30, 9], [30, 10], [100, 40], [7, 30])]);

// 5. Cursor markers: a leaf taller than its slot scrolls to show the marker; markers scrolled out of a scroll view.
for (const at of [0, 2, 5, 9])
	for (const height of [3, 6, 12]) {
		const field = lines(...numbered(10).map((l, i) => (i === at ? `${l}${CURSOR}|` : l)));
		add({ type: "vstack", children: [lines("title"), { entry: field, basis: 4 }, lines("end")] }, [frame(20, height), frame(20, height, true)]);
		add(chat(lines(...numbered(20).map((l, i) => (i === at * 2 ? `${CURSOR}${l}` : l)))), [
			frame(20, height),
			{ op: "scrollBy", id: 2, n: 8 },
			frame(20, height),
		]);
	}
add({ type: "container", children: [lines("one", "two"), lines(`three${CURSOR}`, "four")] }, [...frames([10, 2], [10, 3], [10, 5])]);
add(lines(`a${CURSOR}`, `b${CURSOR}`, "c"), [...frames([4, 1], [4, 2])]);

// 6. Wide characters and styles at box edges: hstack columns that cut CJK and emoji, over-wide rows.
const wide = "世界你好こんにちは한국어";
for (const width of [3, 4, 5, 7, 8, 15, 16])
	add(
		{
			type: "hstack",
			children: [
				{ entry: lines(wide, `a${wide}`, "\x1b[41mred bg\x1b[49m"), basis: 5 },
				grow(scroll(lines(`😀${wide}`, `x${wide}`, ...transcript(6)), { scrollbar: "always" })),
				{ entry: lines("|世|", "😀😀"), basis: 3 },
			],
		},
		[frame(width, 4), { op: "scrollBy", id: 2, n: 2 }, frame(width + 1, 3)],
	);
add(lines("x".repeat(50), wide.repeat(5), `\x1b[1m${"y".repeat(30)}`), [...frames([10, 3], [1, 1])]);

// 7. Kitty images: an image line followed by its placeholder rows, cropped at the bottom and top scroll edges.
const kitty = (id: number, rows: number, extra = "") => `\x1b_Ga=T,f=100,q=2,c=8,r=${rows},i=${id}${extra};AAAA\x1b\\`;
const imageContent = (rows: number) =>
	lines("before 0", "before 1", kitty(7, rows), ...Array.from({ length: rows - 1 }, () => ""), "after 0", "after 1", ...numbered(6, "more"));
for (const rows of [1, 3, 5])
	for (const registered of [true, false])
		for (const top of [0, 1, 2, 3, 4, 6]) {
			const ops: Op[] = [];
			if (registered) ops.push({ op: "register", metadata: { imageId: 7, columns: 8, rows, widthPx: 72, heightPx: 18 * rows + 5 } });
			ops.push(frame(20, 5), { op: "scrollTo", id: 2, n: top }, frame(20, 5), frame(20, 4), frame(20, 9));
			add(chat(imageContent(rows)), ops);
		}
// An image in an hstack (no top-edge crop: not full width), an explicit `r=`, a taller image registered later, and
// an image line under OSC 133 markers.
add(
	{ type: "hstack", children: [lines("side"), grow(scroll(imageContent(4), { primary: true }))] },
	[{ op: "register", metadata: { imageId: 7, columns: 8, rows: 4, widthPx: 72, heightPx: 80 } }, frame(20, 5), { op: "scrollBy", id: 2, n: 3 }, frame(20, 5)],
);
add(chat(lines("x", kitty(9, 2, ",y=3,h=4"), "", "\x1b]133;A\x07" + kitty(9, 2), "", ...numbered(5))), [
	{ op: "register", metadata: { imageId: 9, columns: 8, rows: 2, widthPx: 30, heightPx: 31 } },
	{ op: "register", metadata: { imageId: 11, columns: 8, rows: 20, widthPx: 30, heightPx: 300 } },
	frame(20, 4),
	{ op: "scrollBy", id: 2, n: 2 },
	frame(20, 4),
	{ op: "scrollBy", id: 2, n: 1 },
	frame(20, 4),
	{ op: "register", metadata: { imageId: 9, columns: 8, rows: 3, widthPx: 30, heightPx: 31 } },
	frame(20, 4),
]);

// 8. Tree edits and the errors the original throws.
add(chat(lines("a")), [frame(10, 5), { op: "add", child: lines("added") }, frame(10, 5), { op: "remove", target: 1 }, frame(10, 5), { op: "clear" }, frame(10, 5)]);
add({ type: "container", children: [lines("a"), chat(lines("b"))] }, [frame(10, 6), { op: "remove", target: 1 }, frame(10, 6), { op: "add", child: { entry: lines("z"), grow: 1 } }, frame(10, 6)]);
for (const op of ["add", "remove", "clear"] as const)
	add(scroll(lines("a")), [frame(5, 2), op === "add" ? { op, child: lines("b") } : op === "remove" ? { op, target: 1 } : { op }]);
add(scroll(lines("a"), { axis: "horizontal" }), [frame(5, 2)]);
add(scroll(lines("a"), { axis: "vertical" }), [frame(5, 2), { op: "render", width: 5 }]);
add(lines("a"), [{ op: "boxesAt", x: 0, y: 0 }, { op: "scrollViewsAt", x: 0, y: 0 }, { op: "search" }, { op: "find", query: "a" }, frame(0, 0), frame(-3, 2.5), frame(3.9, 1.2)]);

// 9. Search over the primary scroll view's content: ANSI-styled, CJK, emoji, matches across rows, many matches, none.
const corpus = [
	"\x1b[31mError:\x1b[0m file not found",
	"the \x1b[1mquick\x1b[22m brown fox",
	"jumps over the lazy dog",
	"世界你好 こんにちは 世界",
	"ab世界cd 世界ef",
	"😀 emoji 👨‍👩‍👧 family",
	"\x1b]8;;https://example.com\x07link text\x1b]8;;\x07 after",
	"   indented   words   here",
	"",
	"end of the quick test",
	"Straße STRASSE strasse",
	"Kelvin K and k and ſ s S",
	"İstanbul istanbul ISTANBUL ı",
	"a.b*c+d?e(f)[g]{h}|i^j$k\\l",
	"tab\tseparated\tvalues",
	"x x x x x x x x x x x x",
];
const QUERIES = [
	"",
	"   ",
	"quick",
	"QUICK",
	"fox jumps",
	"dog 世界",
	"世界",
	"界你",
	"こんにちは 世界",
	"emoji 👨‍👩‍👧",
	"link text after",
	"words here",
	"test Straße",
	"strasse",
	"k",
	"s",
	"i",
	"ı",
	"İ",
	"a.b*c+d?e(f)[g]{h}|i^j$k\\l",
	".",
	"x",
	"x x",
	"  quick\t\nbrown  ",
	"zzz not there",
	"file not found the",
	"separated values",
	"Error: file",
];
const searchTree = chat(lines(...corpus));
for (const query of QUERIES) {
	add(searchTree, [frame(30, 8), { op: "searchOpen" }, { op: "search", query }, { op: "search", query }, { op: "find", query }]);
}
add(searchTree, [
	frame(40, 10),
	{ op: "search" },
	{ op: "searchOpen" },
	{ op: "search" },
	{ op: "searchInput", text: "q" },
	{ op: "search" },
	{ op: "searchInput", text: "u" },
	{ op: "search" },
	{ op: "search", query: "qu" },
	{ op: "setLines", id: 3, lines: [...corpus, "quiet quay"] },
	frame(40, 10),
	{ op: "search" },
	{ op: "search" },
	{ op: "setLines", id: 3, lines: [...corpus.slice(0, -1), "quick and quiet"] },
	frame(40, 10),
	{ op: "search" },
	{ op: "setLines", id: 3, lines: corpus.slice(1) },
	frame(40, 10),
	{ op: "search" },
	{ op: "search", id: 2, query: "the" },
	{ op: "searchClose" },
	{ op: "search" },
]);
// Many matches, wrapped transcripts (a match split over rows), and the always-visible scroll bar narrowing the content.
add(chat(lines(...Array.from({ length: 300 }, (_, i) => `match ${i} match`)), { scrollbar: "always" }), [
	frame(30, 10),
	{ op: "searchOpen" },
	{ op: "search", query: "match 2" },
	{ op: "find", query: "1 match match 1" },
]);
add({ type: "lines", lines: [] }, [
	{ op: "find", query: "a", lines: ["a", "", "a a", "  a  ", "\x1b[7ma\x1b[27ma"] },
	{ op: "find", query: "a a", lines: ["a", "", "a a", "  a  ", "\x1b[7ma\x1b[27ma"] },
	{ op: "find", query: "世 界", lines: ["世", "界 世", "　界　"] },
	{ op: "find", query: "é", lines: ["é", "é", "É"] },
	{ op: "find", query: "e", lines: ["é", "é", "ẹ́"] },
	{ op: "find", query: "ab", lines: ["a", "b", "ab", "a b"] },
	{ op: "find", query: "Ω", lines: ["Ω ω Ω", "ΣΑΣ σας"] },
	{ op: "find", query: "σ", lines: ["ΣΑΣ σας ς"] },
	{ op: "find", query: "ǅ", lines: ["Ǆ ǅ ǆ"] },
	{ op: "find", query: " x", lines: [" x　x x"] },
]);

// 10. The search box: typing, editing keys, results, widths where the buttons shorten or disappear, hover, styles.
const BOX_WIDTHS = [1, 2, 3, 4, 5, 8, 12, 20, 26, 27, 28, 32, 40, 80];
const render = (...widths: number[]): Op[] => widths.map((width) => ({ op: "searchRender", width }));
const nav = (...cols: number[]): Op[] => [0, 1, 2].flatMap((row) => cols.map((col) => ({ op: "searchAt", row, col }) as Op));
for (const [button, hovered] of [
	[undefined, undefined],
	[["[", "]"], undefined],
	[undefined, ["\x1b[7m", "\x1b[27m"]],
	[["\x1b[2m", "\x1b[22m"], ["\x1b[1m", "\x1b[22m"]],
] as [Style | undefined, Style | undefined][]) {
	const open: Op = { op: "searchOpen", ...(button ? { button } : {}), ...(hovered ? { hovered } : {}) };
	add(lines(), [
		open,
		...render(...BOX_WIDTHS),
		{ op: "searchFocus", focused: true },
		...render(10, 40),
		{ op: "searchInput", text: "h" },
		{ op: "searchInput", text: "é" },
		{ op: "searchInput", text: "世" },
		{ op: "searchInput", text: "😀" },
		...render(...BOX_WIDTHS),
		{ op: "searchResult", index: 0, count: 0 },
		...render(20, 40),
		{ op: "searchResult", index: 4, count: 12 },
		...render(...BOX_WIDTHS),
		...nav(-1, 0, 1, 5, 10, 14, 15, 16, 20, 25, 26, 30, 39, 40),
		{ op: "searchHover", direction: -1 },
		{ op: "searchHover", direction: -1 },
		...render(40),
		{ op: "searchHover", direction: 1 },
		...render(40, 12),
		{ op: "searchHover", direction: null },
		{ op: "searchHover", direction: null },
		{ op: "searchResult", index: 99998, count: 99999 },
		...render(20, 32, 40),
		{ op: "searchFocus", focused: false },
		...render(40),
		{ op: "searchClose" },
		...render(40),
		{ op: "searchInput", text: "x" },
		{ op: "searchAt", row: 2, col: 20 },
		{ op: "searchHover", direction: 1 },
	]);
}
// Editing keys reach the box's `Input`: backspace, word deletion, cursor moves, line kill, undo, paste, enter, escape.
const KEYS = ["\x7f", "\x17", "\x1b[D", "\x1b[C", "\x01", "\x05", "\x0b", "\x15", "\x19", "\x1f", "\r", "\x1b", "\x1b[200~pasted\ttext\n\x1b[201~", "\x1bb", "\x1bf", "\x1b[3~"];
for (const key of KEYS)
	add(lines(), [
		{ op: "searchOpen" },
		{ op: "searchFocus", focused: true },
		{ op: "searchInput", text: "hello" },
		{ op: "searchInput", text: " " },
		{ op: "searchInput", text: "world" },
		{ op: "searchInput", text: "\x1b[D" },
		{ op: "searchInput", text: key },
		...render(30),
		{ op: "searchInput", text: key },
		...render(30, 12),
	]);
// A long query scrolls inside the box; the box drives a search through its callback.
add(searchTree, [
	frame(40, 8),
	{ op: "searchOpen" },
	{ op: "searchFocus", focused: true },
	...Array.from("the quick brown fox jumps over the lazy dog", (text) => ({ op: "searchInput", text }) as Op),
	...render(20, 32, 60),
	{ op: "search" },
	{ op: "searchInput", text: "\x17" },
	{ op: "search" },
	...render(32),
	{ op: "searchInput", text: "\x15" },
	{ op: "search" },
	...render(32),
	{ op: "searchInput", text: "\x1f" },
	{ op: "search" },
	...render(32),
]);

writeFileSync(join(import.meta.dirname, "../layout-rs/inputs.jsonl"), `${out.join("\n")}\n`);
console.log(`${out.length} cases`);
