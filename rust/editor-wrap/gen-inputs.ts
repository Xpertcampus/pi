// Writes rust/editor-rs/inputs.jsonl: the cases `record --inputs` runs through wrap.ts. Rerun after editing:
// node rust/editor-wrap/gen-inputs.ts
//
// 1. editor.test.ts and editor-history-keybindings.test.ts, translated (from-tests.ts).
// 2. Every default editing key (legacy, Kitty CSI-u, modifyOtherKeys) on multi-line text, with renders.
// 3. Wrapping: prose, CJK, emoji, Thai, long words, space runs and very long lines at many widths and paddings,
//    with the cursor walked through every position.
// 4. Typed text one UTF-16 code unit at a time (lone surrogates), history, kill ring, undo coalescing, jumps.
// 5. Bracketed pastes around the marker thresholds, marker deletion and renumbering, expansion.
// 6. Autocomplete: slash commands, triggers, debounce, Tab, force, deferred answers, mouse, page keys.
// 7. Scrolling beyond the terminal height, page keys, mouse clicks, submit and backslash-enter.
// 8. Seeded random key sequences over all of the above.

import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { cases } from "./from-tests.ts";
import type { Op, Provider, Spec } from "./wrap.ts";

const lines: string[] = [];
const seen = new Set<string>();
const U = { $undefined: true };
// Lone surrogates cross in the record codec.
const str = (s: string): unknown => (s.isWellFormed() ? s : { $utf16: Array.from(s, (_, i) => s.charCodeAt(i)) });
const enc = (o: Op): unknown =>
	Object.fromEntries(Object.entries(o).map(([k, v]) => [k, typeof v === "string" ? str(v) : v]));
function add(spec: Spec | undefined, ops: Op[]): void {
	const line = JSON.stringify({ fn: "editor", args: [spec ?? U, ops.map(enc)] });
	if (seen.has(line)) return;
	seen.add(line);
	lines.push(line);
}

const K = {
	up: "\x1b[A",
	down: "\x1b[B",
	right: "\x1b[C",
	left: "\x1b[D",
	home: "\x1b[H",
	end: "\x1b[F",
	pageUp: "\x1b[5~",
	pageDown: "\x1b[6~",
	ctrlPageUp: "\x1b[5;5~",
	ctrlPageDown: "\x1b[6;5~",
	enter: "\r",
	lf: "\n",
	shiftEnter: "\x1b[13;2~",
	altEnter: "\x1b\r",
	ctrlJ: "\n",
	escape: "\x1b",
	ctrlC: "\x03",
	tab: "\t",
	backspace: "\x7f",
	ctrlH: "\x08",
	delete: "\x1b[3~",
	shiftDelete: "\x1b[3;2~",
	ctrlA: "\x01",
	ctrlB: "\x02",
	ctrlD: "\x04",
	ctrlE: "\x05",
	ctrlF: "\x06",
	ctrlK: "\x0b",
	ctrlU: "\x15",
	ctrlW: "\x17",
	ctrlY: "\x19",
	undo: "\x1f",
	jumpF: "\x1d",
	jumpB: "\x1b\x1d",
	altB: "\x1bb",
	altF: "\x1bf",
	altD: "\x1bd",
	altY: "\x1by",
	altBackspace: "\x1b\x7f",
	altDelete: "\x1b[3;3~",
	altLeft: "\x1b[1;3D",
	altRight: "\x1b[1;3C",
	ctrlLeft: "\x1b[1;5D",
	ctrlRight: "\x1b[1;5C",
};
const KITTY = {
	enter: "\x1b[13u",
	shiftEnter: "\x1b[13;2u",
	kpEnter: "\x1b[57414u",
	escape: "\x1b[27u",
	tab: "\x1b[9u",
	ctrlC: "\x1b[99;5u",
	backspace: "\x1b[127u",
	shiftBackspace: "\x1b[127;2u",
	altBackspace: "\x1b[127;3u",
	ctrlW: "\x1b[119;5u",
	ctrlY: "\x1b[121;5u",
	altY: "\x1b[121;3u",
	ctrlA: "\x1b[97;5u",
	ctrlE: "\x1b[101;5u",
	ctrlK: "\x1b[107;5u",
	ctrlU: "\x1b[117;5u",
	ctrlJ: "\x1b[106;5u",
	undo: "\x1b[45;5u",
	altD: "\x1b[100;3u",
	altB: "\x1b[98;3u",
	altF: "\x1b[102;3u",
	jumpF: "\x1b[93;5u",
	jumpB: "\x1b[93;7u",
	a: "\x1b[97u",
	A: "\x1b[97:65;2u",
	space: "\x1b[32u",
	shiftSpace: "\x1b[32;2u",
	euro: "\x1b[8364u",
	emoji: "\x1b[128512u",
	superA: "\x1b[97;9u",
	capsA: "\x1b[97;65u",
	f13: "\x1b[57376u",
	mokA: "\x1b[27;1;97~",
	mokShiftA: "\x1b[27;2;65~",
	mokCtrlA: "\x1b[27;5;97~",
};
const keys = (...k: string[]): Op[] => k.map((input) => ({ input }));
const typed = (s: string): Op[] => Array.from({ length: s.length }, (_, i) => ({ input: s[i]! }));
const r = (render: number): Op => ({ render });
const G = (...names: string[]): Op[] => names.map((get) => ({ get }));
const state = G("text", "cursor");
const F: Op = { flush: true };
const paste = (s: string): Op => ({ input: `\x1b[200~${s}\x1b[201~` });
const DIM: [string, string] = ["\x1b[2m", "\x1b[22m"];
const theme: Spec = {
	border: DIM,
	selectList: { selectedPrefix: ["<", ">"], selectedText: ["\x1b[1m", "\x1b[22m"], description: DIM, scrollInfo: DIM, noMatch: DIM },
};

// 1. The tests.
for (const [spec, ops] of cases) add(spec, ops);

// 2. Every editing key, legacy and Kitty, on multi-line text.
const texts = {
	ascii: "hello world foo bar\nsecond line here\nthird",
	words: "foo.bar(baz) qux-quux   multiple   spaces\n  indented line\n\nafter blank",
	cjk: "中文字符测试一下\n日本語のテキスト、カタカナ\n한국어 텍스트",
	emoji: "a😀b👨‍👩‍👧c🇯🇵d\n❤️ é é x",
	thai: "ภาษาไทยสวัสดีครับ ทดสอบ\nສະບາຍດີ ລາວ",
	mixed: "path/to/file.ts:12 中文 😀 tab\tend\n(@src/foo) `#123`",
	long: `${"word ".repeat(40)}\n${"x".repeat(150)}`,
};
const allKeys = [...Object.values(K), ...Object.values(KITTY)];
for (const [name, text] of Object.entries(texts)) {
	for (const key of allKeys) {
		add(undefined, [{ setText: text }, ...keys(K.up, K.home), r(30), ...keys(key), ...state, ...keys(K.right, key, key), ...state, r(30)]);
	}
	// Each key from the end of the text, then undo all.
	const ops: Op[] = [{ setText: text }];
	for (const key of allKeys) ops.push(...keys(key), ...state);
	ops.push(...keys(...Array(30).fill(K.undo)), ...state, r(25));
	add(undefined, ops);
	add(undefined, [{ kitty: true }, { setText: text }, ...keys(...Object.values(KITTY)), ...state, r(40)]);
	void name;
}

// 3. Wrapping at many widths and paddings; the cursor walked through.
const wrapTexts = [
	...Object.values(texts),
	"a b c d e f g h i j k l m n o p",
	"supercalifragilisticexpialidocious and more",
	"     leading and trailing spaces     ",
	"中a文b字c符d测e试",
	"😀😀😀😀😀😀😀😀😀😀",
	"word,word.word;word:word!word?word",
	`${"lorem ipsum dolor sit amet ".repeat(80)}`,
	"x​y​z zero⁠width",
	"　全角　空格　",
];
const widths = [1, 2, 3, 4, 5, 6, 7, 8, 10, 11, 13, 17, 20, 25, 33, 40, 61, 80, 120];
for (const text of wrapTexts) {
	for (const paddingX of [0, 1, 3]) {
		const ops: Op[] = [{ setText: text }];
		for (const w of widths) ops.push(r(w));
		add({ paddingX }, ops);
	}
	for (const w of [3, 6, 10, 20, 41]) {
		const ops: Op[] = [{ setText: text }, r(w), ...keys(K.up, K.up, K.up, K.ctrlA)];
		for (let i = 0; i < Math.min(text.length + 2, 60); i++) ops.push(...keys(K.right), ...G("cursor"), r(w));
		for (let i = 0; i < 12; i++) ops.push(...keys(K.up), ...G("cursor"), ...keys(K.down, K.down), ...G("cursor"));
		add(undefined, ops);
	}
}
for (const w of [-1, 0, 0.5, 2.5, 9.7, 1e9]) add(undefined, [{ setText: "abc def" }, r(w)]);
add(undefined, [{ setText: "中文" }, r(2)]);
add(undefined, [{ setText: "abc😀" }, r(2)]);
add({ paddingX: 2.7, autocompleteMaxVisible: 99 }, [r(12), ...G("paddingX", "autocompleteMaxVisible"), { setPaddingX: -3 }, { setPaddingX: 4 }, { setPaddingX: 4 }, ...G("paddingX"), r(12), r(3), { setAutocompleteMaxVisible: 1 }, { setAutocompleteMaxVisible: 7.9 }, ...G("autocompleteMaxVisible")]);
add({ paddingX: -2, autocompleteMaxVisible: 2 }, [...G("paddingX", "autocompleteMaxVisible"), { setText: "ab" }, r(5)]);
for (const p of [1, 2]) {
	const ops: Op[] = [];
	for (const s of ["", "abcdefgh", "abcdefghij", "abcdefghijkl"]) ops.push({ setText: s }, r(10), r(14), { focused: true }, r(10), { focused: false });
	add({ paddingX: p }, ops);
}

// 4. Typed text one code unit at a time, history, kill ring, undo coalescing, jumps.
for (const text of ["héllo wörld", "a😀b", "日本語 テキスト", "👨‍👩‍👧 family", "ภาษาไทย", "é̂", "x  y z"]) {
	const ops: Op[] = [];
	for (const op of typed(text)) ops.push(op, r(9), ...G("text"));
	ops.push(...keys(K.left, K.left, K.backspace), ...state, ...keys(K.right, K.delete), ...state, ...keys(K.ctrlW, K.ctrlY, K.altB, K.altF), ...state);
	ops.push(...keys(K.undo, K.undo, K.undo, K.undo, K.undo), ...state, ...keys(K.enter));
	add({ rows: 12 }, ops);
	add(undefined, [{ focused: true }, ...typed(text), r(6), r(40), ...keys(K.home), r(6), { insertText: text }, r(6), ...state]);
}
for (let c = 0; c < 0x20; c++) add(undefined, [...typed("ab"), { input: String.fromCharCode(c) }, ...state]);
for (const c of [0x7f, 0x80, 0x9f, 0xa0, 0xad, 0x200b, 0xfeff, 0xd800, 0xdfff]) {
	add(undefined, [...typed("a"), { input: String.fromCharCode(c) }, { input: `x${String.fromCharCode(c)}y` }, ...state, r(10)]);
}
add(undefined, [...keys("abc", "multi char", "with\nnewline", "x\x1b", "\x1bx", "y\x1b[31mred"), ...state, r(30)]);
{
	const hist = ["first prompt", "second\nmultiline\nprompt", "third", "  padded  ", "", "   ", "third"];
	const ops: Op[] = [];
	for (const h of hist) ops.push({ addToHistory: h });
	ops.push(...keys(K.up), ...state, ...keys(K.up), ...state, ...keys(K.up, K.up, K.up), ...state, ...keys(K.down), ...state);
	ops.push(...keys(K.down, K.down, K.down, K.down), ...state, ...typed("draft"), ...keys(K.up), ...state, ...keys(K.down), ...state);
	ops.push(...keys(K.home, K.up), ...state, ...keys("x", K.down), ...state, ...keys(K.undo, K.undo), ...state);
	add(undefined, ops);
	add({ rows: 10 }, [...hist.map((h) => ({ addToHistory: h })), r(8), ...keys(K.up, K.up), r(8), ...keys(K.end, K.up), ...state, ...keys(K.up, K.up), ...state, { addToHistory: "new" }, ...keys(K.down), ...state]);
	const many: Op[] = [];
	for (let i = 0; i < 105; i++) many.push({ addToHistory: `entry ${i}` });
	for (let i = 0; i < 102; i++) many.push(...keys(K.up));
	many.push(...state, ...keys(K.down), ...state);
	add(undefined, many);
}
add(undefined, [{ setText: "one two three\nfour five" }, ...keys(K.ctrlW, K.ctrlW, K.ctrlW, K.ctrlW), ...state, ...keys(K.ctrlY), ...state, ...keys(K.altY), ...state, ...keys(K.ctrlU, K.ctrlY, K.altY, K.altY, K.altY), ...state]);
add(undefined, [{ setText: "alpha beta\ngamma delta\nepsilon" }, ...keys(K.up, K.up, K.home, K.ctrlK, K.ctrlK, K.ctrlK, K.ctrlK), ...state, ...keys(K.ctrlE, K.ctrlY, K.altD, K.altD, K.altDelete), ...state, ...keys(K.ctrlY, K.altY), ...state, ...keys(K.down, K.ctrlU, K.ctrlU, K.ctrlU), ...state, ...keys(K.ctrlY), ...state]);
add(undefined, [{ setText: "a\nb\nc" }, ...keys(K.ctrlW, K.ctrlW, K.ctrlW, K.ctrlW), ...state, ...keys(K.ctrlY), ...state, ...keys(K.up, K.home, K.altD, K.altD, K.altD), ...state]);
add(undefined, [...keys(K.ctrlY, K.altY), ...typed("x"), ...keys(K.ctrlW, K.ctrlY, K.altY), ...state]);
add(undefined, [...typed("hello world  again"), ...keys(K.undo), ...state, ...keys(K.undo), ...state, ...keys(K.undo), ...state, ...keys(K.undo), ...state]);
add(undefined, [...typed("ab cd"), ...keys(K.left, K.left), ...typed("xy"), ...keys(K.undo), ...state, ...typed(" z"), ...keys(K.backspace, K.backspace, K.undo, K.undo, K.undo), ...state]);
add(undefined, [{ setText: "abc" }, { setText: "abc" }, { setText: "def" }, { insertText: "1\r\n2\t3\r4" }, ...state, ...keys(K.undo), ...state, ...keys(K.undo), ...state, ...keys(K.undo), ...state, { insertText: "" }, ...state]);
for (const [ch, start] of [["o", "home"], ["x", "end"], ["\n", "home"], ["😀", "home"], ["l", "end"], ["a", "home"]] as const) {
	const pos = start === "home" ? [K.up, K.up, K.ctrlA] : [];
	add(undefined, [{ setText: "hello world\nfoo 😀 bar lol\nlast line a" }, ...keys(...pos, K.jumpF, ch), ...state, ...keys(K.jumpF, ch), ...state, ...keys(K.jumpB, ch), ...state, ...keys(K.jumpB, ch, K.jumpB, ch), ...state]);
}
add(undefined, [{ setText: "abc abc" }, ...keys(K.home, K.jumpF, K.jumpF, "c", K.jumpF, K.escape, "z", K.jumpB, K.left, K.jumpF, KITTY.a), ...state]);
add(undefined, [{ setText: "a" }, ...keys(K.home, K.jumpB, "a"), ...state, ...keys(K.jumpF, "\x1b[97u", K.jumpF, "ab"), ...state]);

// 5. Pastes around the thresholds; markers.
const big = (n: number) => Array.from({ length: n }, (_, i) => `line ${i}`).join("\n");
for (const text of [big(10), big(11), "x".repeat(1000), "x".repeat(1001), `${big(3)}\r\n\tq\r`, "\x1b[106;5u\x1b[65;5u\x1b[200;5u\x1b[1;5u", "/path/to/file", "~/home", "./rel", "\u0000\u0007bell\x1b[31m"]) {
	for (const before of ["", "word", "word ", "a\nb"]) {
		add(undefined, [{ setText: before }, paste(text), ...G("text", "expandedText", "cursor"), r(30), ...keys(K.backspace), ...G("text", "expandedText"), ...keys(K.undo), ...G("text", "expandedText"), ...keys(K.enter)]);
	}
}
{
	const ops: Op[] = [paste(big(12)), ...typed(" mid "), paste("y".repeat(1200)), ...typed(" "), paste(big(20)), ...G("text", "expandedText"), r(20), r(8)];
	ops.push(...keys(K.ctrlA, K.right, K.right, K.right), ...state, ...keys(K.ctrlE, K.left), ...state, ...keys(K.altB, K.altB, K.altF), ...state);
	ops.push(...keys(K.ctrlE, K.backspace), ...G("text", "expandedText"), ...keys(K.ctrlA, K.delete), ...G("text", "expandedText"));
	ops.push(...keys(K.ctrlE, K.ctrlW), ...G("text", "expandedText"), ...keys(K.undo, K.undo, K.undo), ...G("text", "expandedText"), r(15));
	add(undefined, ops);
	add(undefined, [paste(big(12)), paste(big(13)), paste(big(14)), ...keys(K.ctrlA, K.right, K.right, K.backspace), ...G("text", "expandedText"), ...keys(K.ctrlA, K.right, K.backspace), ...G("text", "expandedText"), paste(big(15)), ...G("text", "expandedText")]);
	add(undefined, [{ setText: "[paste #1 +12 lines] typed" }, ...keys(K.ctrlA, K.right, K.right), ...state, paste(big(11)), ...G("text", "expandedText"), ...keys(K.ctrlA, K.right, K.backspace), ...G("text", "expandedText")]);
	add(undefined, [paste(big(30)), ...keys(K.enter, K.enter), paste(big(11)), ...keys(K.up, K.up), ...state, ...keys(K.down, K.down), ...state, r(10), r(4), ...keys(K.up), ...state, ...keys(K.enter)]);
	add(undefined, [paste(big(11)), { setText: "[paste #1]" }, ...G("expandedText"), paste(big(11)), ...typed("x"), ...keys("\x1b[200~part one "), ...state, ...keys("part two\x1b[201~after"), ...state]);
	add(undefined, [...typed("ab"), paste(""), ...state, { input: "\x1b[200~\x1b[201~x" }, ...state, { input: "pre\x1b[200~mid\x1b[201~" }, ...state]);
}

// 6. Autocomplete.
const cmds = [
	{ value: "/model", label: "model", description: "Select model" },
	{ value: "/mode", label: "mode", description: "Switch\nmode" },
	{ value: "/help", label: "help" },
	{ value: "/history", label: "history", description: "A very long description that will need truncation at narrow widths" },
];
const files = [
	{ value: "@src/", label: "src/" },
	{ value: "@src/index.ts", label: "src/index.ts", description: "file" },
	{ value: "@scripts/", label: "scripts/" },
];
const many = Array.from({ length: 25 }, (_, i) => ({ value: `/cmd-${i}`, label: `cmd-${i}`, description: `desc ${i}` }));
const slash: Provider = {
	suggest: [
		{ before: "/", result: { prefix: "/", items: cmds } },
		{ before: "/m", result: { prefix: "/m", items: cmds.slice(0, 2) } },
		{ before: "/mo", result: { prefix: "/mo", items: cmds.slice(0, 2) } },
		{ before: "/mod", result: { prefix: "/mod", items: cmds.slice(0, 2) } },
		{ before: "/mode", result: { prefix: "/mode", items: cmds.slice(0, 2) } },
		{ before: "/h", result: { prefix: "/h", items: cmds.slice(2) } },
		{ before: "/model ", result: { prefix: "", items: [{ value: "opus", label: "opus" }, { value: "sonnet", label: "sonnet" }] } },
		{ before: "/model o", result: { prefix: "o", items: [{ value: "opus", label: "opus" }] } },
		{ before: "/c", result: { prefix: "/c", items: many } },
		{ before: "@", result: { prefix: "@", items: files } },
		{ before: "@s", result: { prefix: "@s", items: files } },
		{ before: "@sr", result: { prefix: "@sr", items: files.slice(0, 2) } },
		{ before: "see @s", result: { prefix: "@s", items: files } },
		{ before: "@\"my f", result: { prefix: "@\"my f", items: [{ value: "@\"my file.txt\"", label: "my file.txt" }] } },
		{ before: "#1", result: { prefix: "#1", items: [{ value: "#123", label: "#123 issue" }] } },
		{ before: "$x", result: { prefix: "$x", items: [{ value: "$xyz", label: "xyz" }] } },
		{ before: "src", force: true, result: { prefix: "src", items: [{ value: "src/", label: "src/" }] } },
		{ before: "sr", force: true, result: { prefix: "sr", items: [{ value: "src/", label: "src/" }, { value: "srv/", label: "srv/" }] } },
		{ before: "", force: true, result: { prefix: "", items: files } },
		{ before: "none", result: null },
	],
	triggerCharacters: ["$", "/", " ", "ab", "#", "-"],
};
const flows: Op[][] = [
	[...typed("/"), F, r(40), ...keys(K.down, K.down), r(40), ...keys(K.up, K.up, K.up), r(40), ...keys(K.enter), ...state],
	[...typed("/mo"), F, r(60), ...keys(K.tab), ...state, F, r(60), ...typed(" "), F, r(60), ...keys(K.down, K.tab), ...state],
	[...typed("/mo"), F, ...keys(K.enter), ...state],
	[...typed("/mode"), F, ...G("showingAutocomplete"), ...keys(K.enter), ...state],
	[...typed("/model "), F, ...keys(K.enter), ...state],
	[...typed("/mo"), F, ...keys(K.escape), ...G("showingAutocomplete"), ...typed("d"), F, ...G("showingAutocomplete"), ...keys(K.ctrlC), ...G("showingAutocomplete"), r(40)],
	[...typed("/mod"), F, ...keys(K.backspace), F, r(40), ...keys(K.backspace, K.backspace), F, r(40), ...keys(K.backspace), F, ...G("showingAutocomplete")],
	[...typed("/mod"), F, ...keys(K.left), F, r(40), ...keys(K.left, K.left), F, r(40), ...keys(K.right), F, r(40)],
	[...typed("/c"), F, r(50), ...keys(K.pageDown, K.pageDown), r(50), ...keys(K.pageUp), r(50), ...keys(K.up), r(50), ...keys(K.tab), ...state],
	[...typed("/c"), F, r(50), ...G("capturesViewportInput"), { mouse: { type: "wheel", button: "none", x: 2, y: 4, width: 50, wheelDelta: 1 } }, { mouse: { type: "click", button: "left", x: 3, y: 5, width: 50 } }, ...state, r(50)],
	[...typed("/c"), F, r(50), { mouse: { type: "press", button: "left", x: 3, y: 6, width: 50 } }, { mouse: { type: "release", button: "left", x: 3, y: 6, width: 50 } }, { mouse: { type: "click", button: "left", x: 3, y: 6, width: 50 } }, ...state],
	[...typed("@"), F, ...G("showingAutocomplete"), { tick: 19 }, ...G("showingAutocomplete"), { tick: 1 }, r(40), ...typed("s"), { tick: 10 }, ...typed("r"), { tick: 15 }, r(40), { tick: 5 }, r(40), ...keys(K.tab), ...state],
	[...typed("see @s"), { tick: 20 }, r(40), ...keys(K.enter), ...state],
	[...typed('@"my f'), { tick: 20 }, r(40), ...keys(K.tab), ...state],
	[...typed("#1"), { tick: 20 }, r(40), ...keys(K.enter), ...state, ...typed(" $x"), { tick: 20 }, r(40), ...keys(K.tab), ...state],
	[...typed("src"), ...keys(K.tab), F, ...state, ...G("showingAutocomplete")],
	[...typed("sr"), ...keys(K.tab), F, r(40), ...keys(K.down, K.tab), ...state, ...keys(K.undo), ...state],
	[...keys(K.tab), F, r(40), ...typed("x"), F, r(40), ...keys(K.tab), ...state],
	[...typed("none"), ...keys(K.tab), F, ...G("showingAutocomplete"), r(40)],
	[...typed("/m"), ...keys(K.tab), F, r(40), ...keys(K.tab), ...state],
	[...typed("ab\n/"), F, ...G("showingAutocomplete"), ...keys(K.up), ...typed("/"), F, ...G("showingAutocomplete")],
	[...typed("  /"), F, ...G("showingAutocomplete"), ...typed("m"), F, r(40)],
	[...typed("/mo"), F, { setText: "x" }, ...G("showingAutocomplete"), F, r(40)],
	[...typed("/mo"), F, paste("pasted"), ...G("showingAutocomplete"), ...state],
	[...typed("/mo"), F, { insertText: "z" }, ...G("showingAutocomplete"), ...state],
	[...typed("/mo"), F, ...keys(K.ctrlA, K.ctrlE), F, r(40), ...keys(K.ctrlW), F, r(40), ...keys(K.undo), F, r(40)],
	[...typed("/mo"), F, { setAutocompleteMaxVisible: 3 }, r(40), ...typed("d"), F, r(40), { setProvider: { suggest: [] } }, ...G("showingAutocomplete")],
	[...typed("/"), ...typed("m"), ...typed("o"), F, r(40), ...typed("\x7f"), r(40), F, r(40)],
	[...typed("/mo"), F, ...keys(K.delete), F, ...G("showingAutocomplete"), ...keys(K.left, K.delete), F, r(40)],
	[...typed("/mo"), F, ...keys(K.up, K.up), { mouse: { type: "click", button: "left", x: 1, y: 1, width: 40 } }, F, r(40)],
	[...typed("/mo"), F, r(40), { mouse: { type: "click", button: "left", x: 1, y: 3, width: 40 } }, F, r(40), { mouse: { type: "click", button: "right", x: 1, y: 1, width: 40 } }],
	[...typed("/mo"), F, ...keys(K.shiftEnter), ...state, ...G("showingAutocomplete")],
	[...typed("/mo"), F, { disableSubmit: true }, ...keys(K.enter), ...state],
	[...typed("ab$x"), { tick: 20 }, ...G("showingAutocomplete"), ...typed(" $x"), { tick: 20 }, ...G("showingAutocomplete"), r(40)],
	[...typed("/mo"), F, { addToHistory: "h" }, ...keys(K.up), ...state, ...G("showingAutocomplete")],
];
for (const ops of flows) {
	add({ provider: slash }, ops);
	add({ ...theme, paddingX: 2, rows: 30, autocompleteMaxVisible: 4, provider: slash }, [{ focused: true }, ...ops, r(30)]);
}
add({ provider: { ...slash, noFileCompletion: ["src", ""] } }, [...typed("src"), ...keys(K.tab), F, ...state, ...typed("x"), ...keys(K.tab), F, ...state, { setText: "" }, ...keys(K.tab), F, ...G("showingAutocomplete")]);
add({ provider: { ...slash, noFileCompletion: ["sr"] } }, [...typed("s"), ...keys(K.tab), F, r(40), ...typed("r"), F, r(40), ...G("showingAutocomplete")]);
add(undefined, [...typed("/mo"), ...keys(K.tab), F, ...G("showingAutocomplete"), { setProvider: slash }, ...keys(K.backspace), ...typed("o"), F, r(40)]);
// Deferred answers: superseded, stale, aborted, and resolved in time.
const slow: Provider = {
	suggest: [
		{ before: "/m", defer: true, result: { prefix: "/m", items: cmds.slice(0, 2) } },
		{ before: "/mo", defer: true, result: { prefix: "/mo", items: cmds.slice(0, 2) } },
		{ before: "/mod", result: { prefix: "/mod", items: cmds.slice(0, 1) } },
		{ before: "sr", force: true, defer: true, result: { prefix: "sr", items: [{ value: "src/", label: "src/" }] } },
		{ before: "/h", defer: true, result: null },
	],
};
add({ provider: slow }, [...typed("/m"), F, ...G("showingAutocomplete"), { resolve: true }, ...G("showingAutocomplete"), r(40)]);
add({ provider: slow }, [...typed("/m"), F, ...typed("o"), F, { resolve: true }, ...G("showingAutocomplete"), { resolve: true }, r(40), { resolve: true }]);
add({ provider: slow }, [...typed("/m"), F, ...typed("o"), ...typed("d"), F, { resolve: true }, r(40), ...G("showingAutocomplete")]);
add({ provider: slow }, [...typed("/m"), F, ...keys(K.escape), { resolve: true }, ...G("showingAutocomplete")]);
add({ provider: slow }, [...typed("/m"), F, ...keys(K.left), { resolve: true }, ...G("showingAutocomplete"), F]);
add({ provider: slow }, [...typed("sr"), ...keys(K.tab), F, ...typed("c"), ...keys(K.backspace), { resolve: true }, ...state]);
add({ provider: slow }, [...typed("sr"), ...keys(K.tab), F, { resolve: true }, ...state]);
add({ provider: slow }, [...typed("/h"), F, { resolve: true }, ...G("showingAutocomplete"), ...keys(K.backspace, K.backspace), ...typed("/m"), F, { setProvider: slash }, { resolve: true }, F, r(40)]);
add({ provider: slow }, [...typed("/m"), ...typed("o"), { resolve: true }, F, { resolve: true }, r(40)]);

// 7. Scrolling, page keys, mouse, submit.
for (const rows of [5, 10, 17, 24, 40]) {
	const text = Array.from({ length: 30 }, (_, i) => `row ${i} ${"z".repeat(i % 7)}`).join("\n");
	const ops: Op[] = [{ setText: text }, r(20), ...keys(K.pageUp), r(20), ...keys(K.pageUp, K.pageUp, K.pageUp), r(20), ...G("cursor")];
	ops.push(...keys(K.pageDown), r(20), ...keys(K.ctrlPageDown), r(20), ...keys(K.down, K.down), r(20), { rows: 3 }, r(20), { rows: 60 }, r(20));
	ops.push(...keys(K.pageUp), r(7), r(4), r(1), ...G("cursor"));
	for (const y of [0, 1, 2, 3, 5, 9, 40]) ops.push({ mouse: { type: "click", button: "left", x: 4, y, width: 20 } }, ...G("cursor"));
	ops.push({ mouse: { type: "press", button: "left", x: 4, y: 2, width: 20 } }, { mouse: { type: "wheel", button: "none", x: 0, y: 1, wheelDelta: -1 } });
	add({ rows }, ops);
}
add({ paddingX: 2 }, [{ setText: "中文字符测试 wrap here and more\nsecond 😀 line" }, r(14), ...[0, 1, 2, 3, 4, 5, 8, 11, 13, 30].flatMap((x) => [{ mouse: { type: "click" as const, button: "left" as const, x, y: 1, width: 14 } }, ...G("cursor"), { mouse: { type: "click" as const, button: "left" as const, x, y: 2, width: 14 } }, ...G("cursor")])]);
add(undefined, [{ setText: "a\\" }, ...keys(K.enter), ...state, ...typed("b\\"), ...keys(K.left), ...keys(K.enter), ...state, ...keys(K.ctrlE, KITTY.enter), ...state, ...keys(K.enter)]);
add(undefined, [{ setText: "x\\" }, { disableSubmit: true }, ...keys(K.enter, K.lf, K.altEnter, K.shiftEnter, KITTY.shiftEnter, "\n\r", "\x1b[13;5u"), ...state, { disableSubmit: false }, ...keys(K.enter)]);
add(undefined, [...typed("  spaced  "), paste(big(12)), ...keys(K.enter, K.enter), { setText: "\n\n" }, ...keys(K.enter)]);

// 8. Seeded random key sequences.
let seed = 12345;
const rand = (n: number) => {
	seed = (seed * 1103515245 + 12345) & 0x7fffffff;
	return seed % n;
};
const alphabet = [
	...allKeys,
	"a", "b", " ", "z", "中", "😀", "\ud83d", "\ude00", "é", "/", "@", "#", ".", "-", "\\", "(", "\t",
	"\x1b[200~pasted text\x1b[201~", `\x1b[200~${big(11)}\x1b[201~`,
];
const seeds = ["", "hello world", "multi\nline\ntext here", "中文 text 😀 more\nline two", "/mo", "@sr", `${"long ".repeat(30)}`];
for (let c = 0; c < 400; c++) {
	const ops: Op[] = [{ setText: seeds[rand(seeds.length)]! }];
	const w = [5, 10, 17, 30, 80][rand(5)]!;
	for (let i = 0; i < 40; i++) {
		const roll = rand(20);
		if (roll === 0) ops.push(r(w));
		else if (roll === 1) ops.push(F);
		else if (roll === 2) ops.push({ tick: 20 });
		else if (roll === 3) ops.push(...state);
		else if (roll === 4) ops.push({ mouse: { type: "click", button: "left", x: rand(w), y: rand(6), width: w } });
		else ops.push({ input: alphabet[rand(alphabet.length)]! });
	}
	ops.push(r(w), ...G("text", "expandedText", "cursor", "showingAutocomplete"));
	add({ rows: [6, 24][rand(2)], paddingX: rand(3), provider: slash }, ops);
}

writeFileSync(join(import.meta.dirname, "../editor-rs/inputs.jsonl"), `${lines.join("\n")}\n`);
console.log(`${lines.length} cases`);
