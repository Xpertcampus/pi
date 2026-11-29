// Writes rust/editor-helpers-rs/inputs.jsonl: the cases `record --inputs` runs through wrap.ts. Rerun after editing:
// node rust/editor-helpers-wrap/gen-inputs.ts
//
// 1. word-navigation.test.ts, translated (its custom segmenter becomes the `segments` map).
// 2. Every cursor of real-world texts (ASCII, punctuation, paths, CJK, Thai, emoji, combining marks, ZWJ, tabs), both
//    directions, with and without atomic segments. The Thai, Lao, Khmer, Burmese, Chinese and Japanese texts reach
//    ICU's dictionary break engines, also on the truncated words a backward search segments.
// 3. Kill-ring and undo-stack sequences as the editor and input components drive them.

import { writeFileSync } from "node:fs";
import { join } from "node:path";

const out: string[] = [];
const seen = new Set<string>();
function add(fn: string, args: unknown[]): void {
	const line = JSON.stringify({ fn, args });
	if (seen.has(line)) return;
	seen.add(line);
	out.push(line);
}

// 1. The test file's atomic-segment cases.
const marker = "[paste #1 +5 lines]";
const text = `hello ${marker} world`;
const words = (...s: [string, boolean][]) => s;
const opts = {
	segments: {
		[text]: words(["hello", true], [" ", false], [marker, true], [" ", false], ["world", true]),
		[text.slice(0, 26)]: words(["hello", true], [" ", false], [marker, true], [" ", false]),
		[text.slice(6)]: words([marker, true], [" ", false], ["world", true]),
	},
	atomic: [marker],
};
for (const c of [0, 5, 6, 25, 26, text.length]) {
	add("findWordBackward", [text, c, opts]);
	add("findWordForward", [text, c, opts]);
}
add("findWordBackward", [text, text.length, { segments: opts.segments }]);
add("findWordForward", [text, 6, { atomic: opts.atomic }]);
add("findWordForward", [text, 0, { segments: {} }]);
add("findWordBackward", [text, 10, { segments: {}, atomic: [] }]);

// 2. Every cursor, both directions.
const texts = [
	"hello world",
	"foo.bar",
	"foo:bar",
	"path/to/file",
	"你好世界 test",
	"  hello  ",
	"foo...bar",
	"hello",
	"",
	" ",
	"src/foo-bar_baz.ts:12:3",
	"https://example.com/a?b=c&d=e#f",
	"don't stop, won't stop!",
	"3.14 1,000 1e-9 0x1F",
	"snake_case camelCase kebab-case",
	"a\tb\t\tc",
	"line1\nline2\r\nline3",
	"x = (a + b) * c; // done",
	"\"quoted\" 'single' `back`",
	"日本語のテキストを編集する",
	"カタカナとひらがな",
	"한국어 텍스트 편집",
	"สวัสดีครับ ยินดีต้อนรับ",
	"مرحبا بالعالم",
	"a😀b 😀😀 c",
	"👨‍👩‍👧 family 👍🏽 ok",
	"🇯🇵🇺🇸 flags",
	"café crème brûlée",
	"été ñ",
	"hello世界test",
	"non breaking　space",
	"zero​width‍join",
	"emoji❤️heart ✨sparkle",
	"tab\tafter, comma;semi",
	"(){}[]<>",
	"...",
	"a",
	"Ünïcödé wörds ñ",
	"ﬁnancial ǅungla",
	"123abc456 def",
	"$HOME/~user@host:/var/log",
	"[paste #1 +5 lines] after",
	// Dictionary scripts: ICU4C's Thai, Lao, Khmer, Burmese and Chinese/Japanese engines.
	"ผู้ใช้สามารถติดตั้งโปรแกรมได้",
	"กรุงเทพฯ เด็กๆ ฯลฯ",
	"abcภาษาไทย123",
	"ພາສາລາວເປັນພາສາທາງການ",
	"ສະບາຍດີ ຂອບໃຈ",
	"ព្រះរាជាណាចក្រកម្ពុជា",
	"ភាសាខ្មែរ សួស្តី",
	"မြန်မာနိုင်ငံသည်အရှေ့တောင်အာရှ",
	"မင်္ဂလာပါ ကျေးဇူး",
	"私は東京大学の学生です。",
	"コンピューターソフトウェア",
	"今日はいい天気ですね",
	"ｺﾝﾋﾟｭｰﾀｰとﾊﾟｿｺﾝ",
	"ガッカリしたけどﾊﾞｶﾊﾞｶしい",
	"中华人民共和国是一个国家",
	"我爱北京天安门，你好！",
	"Rust語言とTypeScript言語",
	"iPhone15を買った",
	"日本語とภาษาไทย",
	"カタカナ_ひらがな 々ー",
];
for (const t of texts) {
	for (let c = -1; c <= t.length + 1; c++) {
		add("findWordBackward", [t, c]);
		add("findWordForward", [t, c]);
	}
	add("findWordBackward", [t, t.length / 2 + 0.5]);
	add("findWordForward", [t, t.length / 2 + 0.5]);
	add("findWordForward", [t, -t.length - 3]);
}
// Atomic segments over the default segmenter, as the editor treats paste markers.
for (const [t, atomic] of [
	["hello world foo", ["world"]],
	["a b  c", [" ", "  "]],
	["foo...bar", ["..."]],
	["x.y.z", ["x.y.z", "."]],
] as [string, string[]][]) {
	for (let c = 0; c <= t.length; c++) {
		add("findWordBackward", [t, c, { atomic }]);
		add("findWordForward", [t, c, { atomic }]);
	}
}

// 3. Kill ring: kills (accumulating while the last action was a kill), yank and yank-pop cycles.
type K = { op: "push" | "rotate"; text?: string; prepend?: boolean; accumulate?: boolean };
const kill = (text: string, prepend: boolean, accumulate?: boolean): K => ({ op: "push", text, prepend, accumulate });
const rotate: K = { op: "rotate" };
const rings: K[][] = [
	[],
	[rotate],
	[kill("", false)],
	[kill("", true, true)],
	[kill("a", false, true)],
	[kill("hello", false), rotate],
	[kill("one", false), kill("two", false), rotate, rotate, rotate],
	[kill("world", true), kill("hello ", true, true), kill(" again", false, true)],
	[kill("a", false), kill("b", false, false), kill("c", true, true), rotate, kill("d", false, true)],
	[kill("x", false), kill("", false, true), kill("y", true, false), rotate],
	[kill("\n", true, true), kill("line", true, true), kill("\n", false, true)],
	[kill("😀", false), kill("世界", true, true), kill("é", false, false), rotate, rotate],
	[kill("1", false), kill("2", false), kill("3", false), kill("4", false), rotate, rotate, rotate, rotate, rotate],
	Array.from({ length: 40 }, (_, i): K => (i % 3 === 2 ? rotate : kill(`k${i}`, i % 2 === 0, i % 5 === 0))),
	[{ op: "push", text: "no opts" }, { op: "push", text: "again", accumulate: true }],
];
for (const r of rings) add("killRing", [r]);

// Undo stack: snapshots as Input and Editor push them, pops past empty, clear.
type U = { op: "push" | "pop" | "clear"; state?: unknown };
const push = (state: unknown): U => ({ op: "push", state });
const pop: U = { op: "pop" };
const clear: U = { op: "clear" };
const snap = (lines: string[], line: number, col: number) => ({
	state: { lines, cursorLine: line, cursorCol: col },
	pastes: {},
	pasteCounter: 0,
});
const stacks: U[][] = [
	[],
	[pop],
	[clear],
	[push({ value: "", cursor: 0 }), pop, pop],
	[push({ value: "a", cursor: 1 }), push({ value: "ab", cursor: 2 }), pop, push({ value: "ac", cursor: 2 }), pop, pop],
	[push(snap(["hello"], 0, 5)), push(snap(["hello", "world"], 1, 5)), clear, pop],
	[push({ state: snap(["x"], 0, 1).state, pastes: { 1: "pasted\ntext" }, pasteCounter: 1 }), pop],
	[push(null), push(0), push(""), push(false), push([]), pop, pop, pop, pop, pop, pop],
	[{ op: "push" }, pop, pop],
	[push({ nested: { deep: [1, [2, { three: "😀" }]] } }), pop],
	Array.from({ length: 120 }, (_, i): U => (i < 100 ? push({ value: `v${i}`, cursor: i }) : pop)),
	[push(1), push(2), clear, push(3), pop, clear, clear],
];
for (const s of stacks) add("undoStack", [s]);

writeFileSync(join(import.meta.dirname, "../editor-helpers-rs/inputs.jsonl"), `${out.join("\n")}\n`);
console.log(`${out.length} cases`);
