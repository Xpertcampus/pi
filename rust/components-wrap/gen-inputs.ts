// Writes rust/components-rs/inputs.jsonl: the cases `record --inputs` runs through wrap.ts. Rerun after editing:
// node rust/components-wrap/gen-inputs.ts
//
// Every component at widths 0, 1, small, typical and very large, with ANSI-styled text, CJK, emoji, tabs, empty lines
// and long words; every constructor option and method; nested boxes and stacks whose sizes need allocation; loaders
// and flashes driven by the fake clock; mouse events through every container.

import { writeFileSync } from "node:fs";
import { join } from "node:path";
import type { Child, Entry, Node, Op, Style } from "./wrap.ts";

const out: string[] = [];
const seen = new Set<string>();
function add(tree: Node, ops: Op[]): void {
	const line = JSON.stringify({ fn: "components", args: [tree, ops] });
	if (seen.has(line)) return;
	seen.add(line);
	out.push(line);
}

const TEXTS = [
	"",
	" ",
	"\t \n ",
	"　",
	"hello",
	"hello world, this is a longer line of text that has to wrap at small widths",
	"\x1b[31mred\x1b[0m text and \x1b[1mbold words\x1b[22m that keep their style across wrapped lines",
	"\x1b[44mbackground spans\nseveral lines\x1b[49m",
	"a\tb\tc\ttabs",
	"line one\n\nline three\n",
	"世界你好こんにちは한국어テキストです",
	"😀 emoji 👨‍👩‍👧 family 🇯🇵 flag ❤️ heart",
	"supercalifragilisticexpialidociousandthensomemoreletters",
	"  leading and trailing  ",
	"\x1b]8;;https://example.com\x07a link\x1b]8;;\x07 after",
	"mixed 中文 and \x1b[32mgreen 😀\x1b[39m\tend",
	"é combining and ​zero width",
];
const WIDTHS = [0, 1, 2, 3, 5, 10, 20, 40, 80, 1000];
const STYLES: (Style | null)[] = [null, ["\x1b[44m", "\x1b[49m"], ["[", "]"]];
const render = (...widths: number[]): Op[] => widths.map((width) => ({ op: "render", width }));
const all = render(...WIDTHS);
const opt = <T>(v: T | undefined, k: string) => (v === undefined ? {} : { [k]: v });
const text = (t: string, paddingX?: number, paddingY?: number, bg?: Style | null): Node => ({
	type: "text",
	text: t,
	...opt(paddingX, "paddingX"),
	...opt(paddingY, "paddingY"),
	...(bg ? { bg } : {}),
});

// Text: every text, padding and background.
for (const t of TEXTS)
	for (const px of [undefined, 0, 1, 3])
		for (const py of [undefined, 0, 2])
			for (const bg of STYLES) {
				if (bg && px === 3) continue;
				add(text(t, px, py, bg), all);
			}
add({ type: "text" }, all);
// Text methods: same and new text, background and padding changes, invalidate.
for (const t of TEXTS.slice(4, 12)) {
	add(text(t), [
		...render(20),
		{ op: "setText", text: t },
		...render(20),
		{ op: "setText", text: `${t}!` },
		...render(20, 7),
		{ op: "setBg", style: ["\x1b[41m", "\x1b[49m"] },
		...render(7),
		{ op: "setBg", style: null },
		...render(7),
		{ op: "setPaddingX", n: 4 },
		...render(7, 30),
		{ op: "invalidate" },
		...render(30),
		{ op: "setText", text: "" },
		...render(30),
	]);
}

// TruncatedText.
for (const t of TEXTS)
	for (const px of [undefined, 0, 1, 2])
		for (const py of [undefined, 0, 1]) {
			const n: Node = { type: "truncated", text: t, ...opt(px, "paddingX"), ...opt(py, "paddingY") };
			add(n, [...all, { op: "invalidate" }, ...render(10)]);
		}

// Spacer.
for (const lines of [undefined, 0, 1, 3]) {
	add({ type: "spacer", ...opt(lines, "lines") }, [...render(0, 10), { op: "setLines", n: 2 }, ...render(5), { op: "invalidate" }]);
}

// Box: children, padding, background, methods.
const KIDS: Node[][] = [
	[],
	[text("hello")],
	[text("hello world wrapping inside a box", 0, 0), { type: "spacer" }, { type: "truncated", text: "truncated 世界 text" }],
	[{ type: "spacer", lines: 0 }],
	[text(TEXTS[6]!, 1, 0, ["\x1b[45m", "\x1b[49m"]), text("😀 second")],
	[{ type: "box", paddingX: 1, paddingY: 0, bg: ["[", "]"], children: [text("nested", 0, 0)] }, text("after")],
];
for (const children of KIDS)
	for (const px of [undefined, 0, 2])
		for (const py of [undefined, 0, 1])
			for (const bg of STYLES) add({ type: "box", ...opt(px, "paddingX"), ...opt(py, "paddingY"), ...(bg ? { bg } : {}), children }, all);
add({ type: "box", children: [text("one", 0, 0)] }, [
	...render(10),
	{ op: "add", child: text("two", 0, 0) },
	...render(10),
	{ op: "add", child: { type: "spacer", lines: 2 } },
	...render(10),
	{ op: "remove", target: 1 },
	...render(10),
	{ op: "remove", target: 1 },
	...render(10),
	{ op: "setBg", style: ["<", ">"] },
	...render(10),
	{ op: "setBg", style: ["<", ">"] },
	...render(10),
	{ op: "setBg", style: null },
	...render(10),
	{ op: "setPaddingX", n: 0 },
	...render(10),
	{ op: "setText", id: 2, text: "two changed" },
	...render(10),
	{ op: "invalidate" },
	...render(10),
	{ op: "clear" },
	...render(10),
	{ op: "add", child: text("back", 0, 0) },
	...render(3),
]);

// Container.
add({ type: "container", children: [] }, all);
add({ type: "container", children: KIDS[2]! }, all);
add({ type: "container", children: [{ type: "container", children: KIDS[4]! }, { type: "box", children: KIDS[1]! }] }, all);
add({ type: "container", children: [text("a", 0, 0)] }, [
	...render(10),
	{ op: "add", child: text("b", 0, 0) },
	...render(10),
	{ op: "remove", target: 1 },
	{ op: "remove", target: 1 },
	...render(10),
	{ op: "invalidate" },
	{ op: "clear" },
	...render(10),
]);

// Stacks: allocation with basis, grow, shrink, min/max sizes and visibility; gap and alignment.
const entry = (node: Node, o: Omit<Entry, "entry"> = {}): Entry => ({ entry: node, ...o });
const NUMS = [0, 1, 2, 3, 2.7, -1, 5, 100];
const STACK_KIDS: Child[][] = [
	[],
	[text("left", 0, 0), text("right side", 0, 0)],
	[entry(text("grow", 0, 0), { grow: 1 }), entry(text("grow twice", 0, 0), { grow: 2 }), text("fixed", 0, 0)],
	[entry(text("a long label that wants space", 0, 0), { shrink: 1 }), entry(text("another long label", 0, 0), { shrink: 3, minSize: 4 })],
	[entry(text("basis", 0, 0), { basis: 6 }), entry(text("auto", 0, 0), { basis: "auto", grow: 1, maxSize: 8 }), entry({ type: "spacer", lines: 3 }, { basis: 2 })],
	[entry(text("wide only", 0, 0), { visible: 30 }), text("always", 0, 0), entry(text("never", 0, 0), { visible: 100000 })],
	[entry({ type: "box", paddingX: 1, paddingY: 0, children: [text("boxed 世界", 0, 0)] }, { grow: 1 }), { type: "vstack", children: [text("x", 0, 0), text("yy", 0, 0)] }],
	[text("😀😀😀 emoji", 0, 0), text("\x1b[31mred\x1b[0m", 0, 0), entry(text("wrap me please now", 0, 0), { maxSize: 5 })],
	[entry({ type: "spacer", lines: 4 }, { basis: 0 }), entry(text("tall\ntext\nhere", 0, 0), { minSize: 2, maxSize: 2 })],
	[entry(text("g", 0, 0), { grow: 1, shrink: 0 }), entry(text("h", 0, 0), { grow: 0, shrink: 0, basis: 50 }), entry(text("i", 0, 0), { grow: 3, minSize: 100 })],
];
for (const children of STACK_KIDS)
	for (const type of ["vstack", "hstack"] as const)
		for (const gap of [undefined, 0, 1, 3])
			for (const align of [undefined, "start", "center", "end", "stretch"] as const) {
				if (type === "vstack" && align !== undefined) continue;
				add({ type, children, ...opt(gap, "gap"), ...opt(align, "align") }, [...all, { op: "layout" }]);
			}
for (const a of NUMS)
	for (const b of NUMS) {
		const kids = [
			entry(text("first entry text", 0, 0), { grow: a, shrink: b }),
			entry(text("second", 0, 0), { basis: a, minSize: b }),
			entry(text("third entry", 0, 0), { maxSize: a, shrink: b, grow: 1 }),
		];
		add({ type: "hstack", children: kids, gap: 1 }, [...render(1, 5, 12, 30, 60), { op: "layout" }]);
		add({ type: "vstack", children: kids }, [...render(5, 30), { op: "layout" }]);
	}
add({ type: "hstack", children: [entry(text("nan", 0, 0), { grow: { $num: "NaN" } as unknown as number, maxSize: { $num: "Infinity" } as unknown as number })], gap: { $num: "-Infinity" } as unknown as number }, [...render(10), { op: "layout" }]);
add({ type: "hstack", children: [text("a", 0, 0)], gap: 2.9 }, [
	...render(10),
	{ op: "add", child: entry(text("b", 0, 0), { grow: 1 }) },
	...render(10),
	{ op: "layout" },
	{ op: "remove", target: 1 },
	...render(10),
	{ op: "layout" },
	{ op: "clear" },
	...render(10),
	{ op: "layout" },
	{ op: "add", child: text("c", 0, 0) },
	...render(10),
]);
add(text("not a stack"), [{ op: "layout" }]);

// Loader: frames, intervals, messages, styles; the fake clock drives the spinner.
const SPIN: Style = ["\x1b[36m", "\x1b[39m"];
const DIM: Style = ["\x1b[2m", "\x1b[22m"];
const INDICATORS = [undefined, { frames: [] }, { frames: ["*"] }, { frames: ["a", "bb", "", "ccc"], intervalMs: 30 }, { intervalMs: 0 }, { intervalMs: -5 }, { intervalMs: 0.5 }, { frames: ["◐", "◓", "◑", "◒"], intervalMs: 120 }, {}];
for (const type of ["loader", "cancellable"] as const)
	for (const indicator of INDICATORS)
		for (const message of [undefined, "Working...", "", "a much longer loader message that has to wrap 世界"]) {
			const n: Node = { type, spinner: SPIN, message: DIM, ...opt(message, "text"), ...opt(indicator, "indicator") };
			add(n, [...render(0, 1, 10, 40), { op: "advance", ms: 79 }, ...render(40), { op: "advance", ms: 1 }, ...render(40), { op: "advance", ms: 500 }, ...render(40)]);
		}
add({ type: "loader", text: "plain" }, [...render(20), { op: "advance", ms: 1000 }, ...render(20)]);
add({ type: "loader", spinner: ["<", ">"], message: ["(", ")"], text: "msg" }, [
	...render(20),
	{ op: "advance", ms: 160 },
	{ op: "setMessage", text: "new message" },
	...render(20),
	{ op: "stop" },
	{ op: "advance", ms: 400 },
	...render(20),
	{ op: "start" },
	{ op: "advance", ms: 80 },
	...render(20),
	{ op: "setIndicator", indicator: { frames: ["x", "y"], intervalMs: 10 } },
	{ op: "advance", ms: 25 },
	...render(20),
	{ op: "setIndicator", indicator: null },
	{ op: "advance", ms: 85 },
	...render(20),
	{ op: "invalidate" },
	{ op: "setText", text: "overridden" },
	...render(20),
	{ op: "advance", ms: 80 },
	...render(20),
	{ op: "setPaddingX", n: 0 },
	{ op: "setBg", style: ["\x1b[44m", "\x1b[49m"] },
	...render(20),
	{ op: "stop" },
	{ op: "stop" },
]);
// CancellableLoader: cancel keys in every encoding, and keys that are not cancel.
const KEYS = ["\x1b", "\x03", "a", "\r", "\x1b[27u", "\x1b[27;1u", "\x1b[27;5u", "\x1b[99;5u", "\x1b[99;6u", "\x1b[67;5u", "\x1b[99;5:1u", "\x1b[99;5:3u", "\x1b[27;5;99~", "\x1b[27;1;27~", "\x1b[27;2;27~", "\x1b[99::99;5u", "\x1b[1089::99;5u", "\x1b[27;69u", "\x1b[27;129u", "\x1bc", "\x1b\x1b", "c", "C", "\x1b[A", ""];
for (const k of KEYS) add({ type: "cancellable", text: "Cancel me" }, [{ op: "input", text: k }, ...render(20)]);
add({ type: "cancellable" }, [{ op: "input", text: "\x1b" }, { op: "input", text: "\x03" }, { op: "dispose" }, { op: "advance", ms: 1000 }, ...render(20)]);
// Loaders inside containers: invalidate reaches them and asks for a render.
add({ type: "box", children: [{ type: "loader", text: "in box" }, text("below", 0, 0)] }, [...render(30), { op: "advance", ms: 80 }, ...render(30), { op: "invalidate" }, ...render(30)]);
add({ type: "container", children: [{ type: "cancellable", text: "c" }, { type: "loader" }] }, [{ op: "invalidate" }, { op: "advance", ms: 240 }, ...render(15)]);

// Flash container.
add({ type: "flash" }, [...all, { op: "invalidate" }]);
add({ type: "flash" }, [
	{ op: "flash", text: "saved" },
	...render(0, 1, 4, 20),
	{ op: "flash", text: "second 世界 message", ms: 500 },
	{ op: "flash", text: "zero", ms: 0 },
	{ op: "flash", text: "negative", ms: -10 },
	...render(5, 30),
	{ op: "advance", ms: 1 },
	...render(30),
	{ op: "advance", ms: 499 },
	...render(30),
	{ op: "advance", ms: 500 },
	...render(30),
	{ op: "flash", text: "\x1b[1mstyled\x1b[22m 😀", ms: 2000 },
	{ op: "flash", text: "a\tb", ms: 0.4 },
	...render(3, 9, 80),
	{ op: "dispose" },
	{ op: "advance", ms: 5000 },
	...render(30),
	{ op: "flash", text: "after dispose" },
	...render(30),
]);
for (const w of WIDTHS) add({ type: "flash" }, [{ op: "flash", text: TEXTS[11]! }, { op: "flash", text: TEXTS[10]! }, { op: "flash", text: "" }, ...render(w)]);

// Mouse: regions inside boxes, containers and stacks; every result shape; events outside and on padding.
const RESULTS = [null, {}, { handled: true }, { capture: true }, { focus: true, render: false }, { handled: false, render: true }, { render: true }];
const ev = (x: number, y: number, width: number, height: number, extra: object = {}) => ({
	type: "press",
	button: "left",
	x,
	y,
	screenX: x + 3,
	screenY: y + 7,
	width,
	height,
	shift: false,
	alt: false,
	ctrl: false,
	...extra,
});
const POINTS: [number, number][] = [
	[0, 0],
	[1, 0],
	[2, 1],
	[0, 2],
	[3, 3],
	[5, 4],
	[9, 5],
	[-1, 0],
	[0, -1],
	[12, 2],
	[4, 8],
];
const region = (child: Node, result: object | null): Node => ({ type: "region", child, result });
for (const result of RESULTS) {
	const trees: Node[] = [
		region(text("hi"), result),
		{ type: "box", paddingX: 2, paddingY: 1, children: [region(text("first", 0, 0), result), region(text("second line wraps here", 0, 0), result)] },
		{ type: "container", children: [{ type: "spacer", lines: 2 }, region(text("in container", 0, 0), result), text("plain", 0, 0)] },
		{ type: "vstack", gap: 1, children: [region(text("top", 0, 0), result), entry(region({ type: "spacer", lines: 2 }, result), { visible: 5 })] },
		{ type: "hstack", children: [region(text("left", 0, 0), result), region(text("right", 0, 0), result)] },
		region({ type: "box", paddingX: 1, paddingY: 0, children: [region(text("inner", 0, 0), { handled: true }), region(text("inner2", 0, 0), result)] }, result),
		region({ type: "box", children: [{ type: "container", children: [region(text("deep", 0, 0), result)] }] }, { focus: true }),
	];
	for (const tree of trees) {
		const events: Op[] = POINTS.map(([x, y]) => ({ op: "mouse", event: ev(x, y, 10, 6) }));
		add(tree, [...render(10), ...events]);
		add(tree, [...events.slice(0, 5), { op: "invalidate" }, ...render(4)]);
	}
}
add(region(text("w"), { handled: true }), [
	{ op: "mouse", event: ev(0, 0, 10, 1, { type: "wheel", button: "none", wheelDelta: -3 }) },
	{ op: "mouse", event: ev(0, 0, 10, 1, { type: "click", clickCount: 2, shift: true, alt: true, ctrl: true }) },
	{ op: "mouse", event: { type: "move", button: "none", x: 1, y: 0, screenX: 1, screenY: 0, width: 4 } as never },
]);
// Stale layouts: a box and a container dispatch on the lines of their last render at that width.
for (const type of ["box", "container"] as const) {
	const tree: Node = { type, paddingX: 0, paddingY: 0, children: [text("one", 0, 0), region(text("two", 0, 0), { handled: true })] };
	const at = (y: number, width = 10) => ({ op: "mouse", event: ev(1, y, width, 6) }) as Op;
	add(tree, [
		...render(10),
		at(1),
		{ op: "setText", id: 1, text: "one\nmore\nlines" },
		at(1),
		at(3),
		at(1, 11),
		at(3, 11),
		...render(10),
		at(3),
		{ op: "add", child: region(text("added", 0, 0), { focus: true }) },
		at(4),
		...render(10),
		at(4),
		{ op: "remove", target: 2 },
		at(3),
		at(4),
		{ op: "clear" },
		at(0),
		...render(10),
		at(0),
	]);
}

writeFileSync(join(import.meta.dirname, "../components-rs/inputs.jsonl"), `${out.join("\n")}\n`);
console.log(`${out.length} cases`);
