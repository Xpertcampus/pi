// pi-tui's editor tests (packages/tui/test/editor.test.ts, editor-history-keybindings.test.ts) as data cases for
// `editor()` in wrap.ts: each test's steps as ops, with `get`/`render` ops where the test asserts.

import type { Op, Provider, Spec } from "./wrap.ts";

// defaultEditorTheme (test-themes.ts) as wraps: chalk level 3 dim/blue/bold.
const DIM: [string, string] = ["\x1b[2m", "\x1b[22m"];
const theme: Spec = {
	border: DIM,
	selectList: {
		selectedPrefix: ["\x1b[34m", "\x1b[39m"],
		selectedText: ["\x1b[1m", "\x1b[22m"],
		description: DIM,
		scrollInfo: DIM,
		noMatch: DIM,
	},
};
const S = (extra: Spec = {}): Spec => ({ ...theme, ...extra });
const I = (input: string): Op => ({ input });
const keys = (...inputs: string[]): Op[] => inputs.map(I);
const rep = (n: number, input: string): Op[] => Array.from({ length: n }, () => ({ input }));
const T: Op = { get: "text" };
const C: Op = { get: "cursor" };
const L: Op = { get: "lines" };
const AC: Op = { get: "showingAutocomplete" };
const F: Op = { flush: true };
const R = (render: number): Op => ({ render });
const UP = "\x1b[A";
const DOWN = "\x1b[B";
const RIGHT = "\x1b[C";
const LEFT = "\x1b[D";
const CL = "\x1b[1;5D";
const CR = "\x1b[1;5C";
const UNDO = "\x1b[45;5u"; // Ctrl+-
const JF = "\x1d"; // Ctrl+]
const JB = "\x1b\x1d"; // Ctrl+Alt+]
const item = (value: string, label = value, description?: string) =>
	description === undefined ? { value, label } : { value, label, description };
const P = (suggest: Provider["suggest"], extra: Omit<Provider, "suggest"> = {}): Provider => ({ suggest, ...extra });
const literalPaste = [...Array.from({ length: 10 }, (_, i) => `line ${i + 1}`), "tokens $1 $2 $& $$ $` $' end"].join("\n");
const lines20 = Array.from({ length: 20 }, (_, i) => `line ${i}`).join("\n");

export const cases: Array<[Spec | undefined, Op[]]> = [
	// --- Prompt history navigation
	[S(), [I(UP), T]],
	[S(), [{ addToHistory: "first prompt" }, { addToHistory: "second prompt" }, I(UP), T]],
	[S(), [{ addToHistory: "first" }, { addToHistory: "second" }, { addToHistory: "third" }, I(UP), T, I(UP), T, I(UP), T, I(UP), T]],
	[S(), [{ addToHistory: "prompt" }, { setText: "draft" }, I(LEFT), I(LEFT), I(UP), T, C, I(UP), T, I(DOWN), T, C]],
	[S(), [{ addToHistory: "first" }, { addToHistory: "second" }, { addToHistory: "third" }, { setText: "draft" }, ...rep(4, UP), I(DOWN), T, I(DOWN), T, I(DOWN), T]],
	[S(), [{ addToHistory: "old prompt" }, I(UP), I("x"), T]],
	[S(), [{ addToHistory: "first" }, { addToHistory: "second" }, I(UP), { setText: "" }, I(UP), T]],
	[S(), [{ addToHistory: "" }, { addToHistory: "   " }, { addToHistory: "valid" }, I(UP), T, I(UP), T]],
	[S(), [{ addToHistory: "same" }, { addToHistory: "same" }, { addToHistory: "same" }, I(UP), T, I(UP), T]],
	[S(), [{ addToHistory: "first" }, { addToHistory: "second" }, { addToHistory: "first" }, I(UP), T, I(UP), T, I(UP), T]],
	[S(), [...["p1", "p2", "p3", "p4", "p5", "p1", "p2", "p3"].map((p) => ({ addToHistory: p })), ...Array.from({ length: 6 }, () => [I(UP), T]).flat()]],
	[S(), [{ addToHistory: "history item" }, { setText: "line1\nline2" }, I(UP), I("X"), T]],
	[S(), [...Array.from({ length: 105 }, (_, i) => ({ addToHistory: `prompt ${i}` })), ...rep(100, UP), T, I(UP), T]],
	[S(), [{ addToHistory: "older entry" }, { addToHistory: "line1\nline2\nline3" }, I(UP), T, C, I(UP), T, C]],
	[S(), [{ addToHistory: "older entry" }, { addToHistory: "line1\nline2\nline3" }, { addToHistory: "newer entry" }, ...rep(3, UP), I(DOWN), T, C, I(DOWN), T]],
	[S(), [{ addToHistory: "line1\nline2\nline3" }, I(UP), C, I(DOWN), T, C, I(UP), T, C]],
	// --- public state accessors
	[S(), [C, I("a"), I("b"), I("c"), C, I(LEFT), C]],
	[S(), [{ setText: "a\nb" }, L, L]],
	// --- Backslash+Enter newline workaround
	[S(), [I("\\"), T]],
	[S(), [I("\\"), I("\r"), T]],
	[S(), [I("\\"), I("x"), T]],
	[S(), [I("\\"), I("x"), I("\r"), T]],
	[S(), [I("\\"), I("\\"), I("\\"), T, I("\r"), T]],
	// --- Kitty CSI-u handling
	[S(), [I("\x1b[99;9u"), T]],
	[S(), [I("\x1b[69;2u"), T]],
	[S(), [I("\x1b[27;2;69~"), T]],
	// --- Unicode text editing behavior
	[S(), [...keys("H", "e", "l", "l", "o", " ", "ä", "ö", "ü", " ", "😀"), T]],
	[S(), [...keys("ä", "ö", "ü", "\x7f"), T]],
	[S(), [...keys("😀", "👍", "\x7f"), T]],
	[S(), [...keys("ä", "ö", "ü", LEFT, LEFT, "x"), T]],
	[S(), [...keys("😀", "👍", "🎉", LEFT, LEFT, "x"), T]],
	[S(), [...keys("ä", "ö", "ü", "\n", "Ä", "Ö", "Ü"), T]],
	[S(), [{ setText: "Hällö Wörld! 😀 äöüÄÖÜß" }, T]],
	[S(), [...keys("a", "b", "\x01", "x"), T]],
	[
		S(),
		[
			...[
				["foo bar baz"],
				["foo bar   "],
				["foo bar..."],
				["foo.bar"],
				["foo:bar"],
				["line one\nline two"],
				["line one\n"],
			].flatMap(([t]) => [{ setText: t }, I("\x17"), T]),
			{ setText: "foo 😀😀 bar" },
			I("\x17"),
			T,
			I("\x17"),
			T,
			{ setText: "foo bar" },
			I("\x1b\x7f"),
			T,
		],
	],
	[
		S(),
		[
			{ setText: "foo bar... baz" },
			...[CL, CL, CL, CR, CR, CR].flatMap((k) => [I(k), C]),
			{ setText: "   foo bar" },
			I("\x01"),
			I(CR),
			C,
			{ setText: "foo.bar baz" },
			...[CL, CL, CL].flatMap((k) => [I(k), C]),
			I("\x01"),
			...[CR, CR, CR].flatMap((k) => [I(k), C]),
		],
	],
	[S(), [{ setText: "你好，世界" }, ...[CL, CL, CL, CR, CR, CR].flatMap((k) => [I(k), C])]],
	[S(), [{ setText: "hello你好，world世界" }, ...[CL, CL, CL, CL, CL, CR, CR, CR, CR, CR].flatMap((k) => [I(k), C])]],
	// --- Scroll indicators
	[S(), [{ setText: lines20 }, R(40), ...rep(10, UP), R(40)]],
	[S({ border: ["\x1b[35m", "\x1b[39m"] }), [{ setText: lines20 }, R(10), ...rep(10, UP), R(10)]],
	// --- Grapheme-aware text wrapping
	[S(), [{ setText: "Hello ✅ World" }, R(20)]],
	[S(), [{ setText: "✅✅✅✅✅✅" }, R(10)]],
	[S(), [{ setText: "ำabc" }, R(8)]],
	[S(), [{ setText: "ຳabc" }, R(8)]],
	[S(), [{ setText: "日本語テスト" }, R(11)]],
	[S(), [{ setText: "Test ✅ OK 日本" }, R(16)]],
	[S(), [{ setText: "A✅B" }, R(20)]],
	[S(), [{ setText: "0123456789✅" }, R(11)]],
	...[0, 1].map((paddingX): [Spec, Op[]] => [S({ paddingX }), [...keys(..."aaaaaaaaa"), R(10 + paddingX), I("a"), R(10 + paddingX)]]),
	// --- Word wrapping
	[S(), [{ setText: "Hello world this is a test of word wrapping functionality" }, R(40)]],
	[S(), [{ setText: "Word1 Word2 Word3 Word4 Word5 Word6" }, R(20)]],
	[S(), [{ setText: "Check https://example.com/very/long/path/that/exceeds/width here" }, R(30)]],
	[S(), [{ setText: "Word1   Word2    Word3" }, R(50)]],
	[S(), [{ setText: "" }, R(40)]],
	[S(), [{ setText: "1234567890" }, R(11)]],
	// wordWrapLine(text, w) tests: the editor wraps its lines with wordWrapLine at layout width = render width - 1.
	...(
		[
			["hello world test", 11],
			["hello world test", 12],
			["aaaaaaaaaaaa aaaa", 12],
			["      aaaaaaaaaaaa", 12],
			["Lorem ipsum dolor sit amet,    consectetur", 30],
			["Lorem ipsum dolor sit amet,              consectetur", 30],
			["Lorem ipsum dolor sit amet,               consectetur", 30],
			["Lorem ipsum dolor sit amet,                         consectetur", 30],
			["Lorem ipsum dolor sit amet,                          consectetur", 30],
			["Lorem ipsum dolor sit amet,                                     consectetur", 30],
			[` ${"a".repeat(186)}你`, 187],
		] as const
	).map(([t, w]): [Spec, Op[]] => [S(), [{ setText: t }, R(w + 1), L]]),
	// Pre-segmented wordWrapLine tests: a real 20-/30-line paste makes the atomic `[paste #N +K lines]` marker.
	[S(), [I("A"), I(paste(20)), I("B"), R(11), L]],
	[S(), [I(paste(20)), I("B"), R(11), L]],
	[S(), [I("A"), I(paste(20)), R(11), L]],
	[S(), [I(paste(20)), I(paste(30)), R(11), L]],
	[S(), [I(paste(20)), ...keys(..." hello world"), R(11), L]],
	// --- Kill ring
	[S(), [{ setText: "foo bar baz" }, I("\x17"), T, I("\x01"), I("\x19"), T]],
	[S(), [{ setText: "hello world" }, I("\x01"), ...rep(6, RIGHT), I("\x15"), T, I("\x19"), T]],
	[S(), [{ setText: "hello world" }, I("\x01"), I("\x0b"), T, I("\x19"), T]],
	[S(), [{ setText: "test" }, I("\x19"), T]],
	[S(), [...["first", "second", "third"].flatMap((t) => [{ setText: t }, I("\x17")]), T, I("\x19"), T, I("\x1by"), T, I("\x1by"), T, I("\x1by"), T]],
	[S(), [{ setText: "test" }, I("\x17"), { setText: "other" }, I("x"), T, I("\x1by"), T]],
	[S(), [{ setText: "only" }, I("\x17"), I("\x19"), T, I("\x1by"), T]],
	[S(), [{ setText: "one two three" }, I("\x17"), I("\x17"), I("\x17"), T, I("\x19"), T]],
	[S(), [{ setText: "line1\nline2\nline3" }, ...Array.from({ length: 5 }, () => [I("\x15"), T]).flat(), I("\x19"), T]],
	[S(), [{ setText: "prefix|suffix" }, I("\x01"), ...rep(6, RIGHT), I("\x0b"), I("\x0b"), T, I("\x19"), T]],
	[S(), [{ setText: "foo bar baz" }, I("\x17"), T, I("x"), T, I("\x17"), T, I("\x19"), T, I("\x1by"), T]],
	[S(), [{ setText: "first" }, I("\x17"), { setText: "second" }, I("\x17"), { setText: "" }, I("\x19"), T, I("x"), T, I("\x1by"), T]],
	[S(), [...["first", "second", "third"].flatMap((t) => [{ setText: t }, I("\x17")]), { setText: "" }, I("\x19"), I("\x1by"), T, I("x"), { setText: "" }, I("\x19"), T]],
	[S(), [{ setText: "1\n2\n3" }, ...Array.from({ length: 5 }, () => [I("\x17"), T]).flat(), I("\x19"), T]],
	[S(), [{ setText: "" }, ...keys("a", "b", "\n", "c", "d", UP, "\x05", "\x0b"), T, I("\x0b"), T, I("\x19"), T]],
	[S(), [{ setText: "word" }, I("\x17"), { setText: "hello world" }, I("\x01"), ...rep(6, RIGHT), I("\x19"), T]],
	[S(), [{ setText: "FIRST" }, I("\x17"), { setText: "SECOND" }, I("\x17"), { setText: "hello world" }, I("\x01"), ...rep(6, RIGHT), I("\x19"), T, I("\x1by"), T]],
	[S(), [{ setText: "SINGLE" }, I("\x17"), { setText: "A\nB" }, ...rep(3, "\x15"), { setText: "hello world" }, I("\x01"), ...rep(6, RIGHT), I("\x19"), T, I("\x1by"), T]],
	[S(), [{ setText: "hello world test" }, I("\x01"), I("\x1bd"), T, I("\x1bd"), T, I("\x19"), T]],
	[S(), [{ setText: "line1\nline2" }, I(UP), I("\x05"), I("\x1bd"), T, I("\x19"), T]],
	// --- Undo
	[S(), [I(UNDO), T]],
	[S(), [...keys(..."hello world"), T, I(UNDO), T, I(UNDO), T]],
	[S(), [...keys(..."hello  "), T, I(UNDO), T, I(UNDO), T, I(UNDO), T]],
	[S(), [...keys(..."hello\nworld"), T, I(UNDO), T, I(UNDO), T, I(UNDO), T]],
	[S(), [...keys(..."hello", "\x7f"), T, I(UNDO), T]],
	[S(), [...keys(..."hello", "\x01", RIGHT, "\x1b[3~"), T, I(UNDO), T]],
	[S(), [...keys(..."hello world"), T, I("\x17"), T, I(UNDO), T]],
	[S(), [...keys(..."hello world", "\x01"), ...rep(6, RIGHT), I("\x0b"), T, I(UNDO), T, I("|"), T]],
	[S(), [...keys(..."hello world", "\x01"), ...rep(6, RIGHT), I("\x15"), T, I(UNDO), T]],
	[S(), [...keys(..."hello ", "\x17", "\x19"), T, I(UNDO), T]],
	[S(), [{ setText: "hello world" }, I("\x01"), ...rep(5, RIGHT), I("\x1b[200~beep boop\x1b[201~"), T, I(UNDO), T, I("|"), T]],
	[S({ provider: P([]) }), [I("\x1b[200~look at @node_modules/react/index.js please\x1b[201~"), T, AC]],
	[S(), [I("\x1b[200~line1\x1b[106;5uline2\x1b[106;5uline3\x1b[201~"), T]],
	[S(), [{ setText: "hello world" }, I("\x01"), ...rep(5, RIGHT), I("\x1b[200~line1\nline2\nline3\x1b[201~"), T, I(UNDO), T, I("|"), T]],
	[S(), [{ setText: "hello world" }, I("\x01"), ...rep(5, RIGHT), { insertText: "/tmp/image.png" }, T, I(UNDO), T, I("|"), T]],
	[S(), [{ setText: "hello world" }, I("\x01"), ...rep(5, RIGHT), { insertText: "line1\nline2\nline3" }, T, C, I(UNDO), T]],
	[S(), [{ setText: "" }, { insertText: "a\r\nb\r\nc" }, T, I(UNDO), T, { insertText: "x\ry\rz" }, T]],
	[S(), [...keys(..."hello world"), T, { setText: "" }, T, I(UNDO), T]],
	[S(), [...keys(..."hello", "\r"), T, I(UNDO), T]],
	[S(), [{ addToHistory: "hello" }, T, ...keys(..."world"), T, I("\x17"), T, I(UP), T, I(UNDO), T, I(UNDO), T]],
	[S(), [...["first", "second", "third"].map((h) => ({ addToHistory: h })), ...keys(..."current"), T, I("\x17"), T, I(UP), T, I(UP), T, I(UP), T, I(UNDO), T, I(UNDO), T]],
	[S(), [...keys(..."hello world"), T, ...rep(5, LEFT), ...keys(..."lol"), T, I(UNDO), T, I("|"), T]],
	[S(), [...keys(..."hello"), T, I("\x17"), T, I("\x17"), I("\x17"), I(UNDO), T]],
	[S({ provider: P([{ before: "di", result: { prefix: "di", items: [item("dist/")] } }]) }), [I("d"), I("i"), T, I("\t"), F, T, AC, I(UNDO), T]],
	// --- Autocomplete
	[
		S({ provider: P([{ result: { prefix: "/", items: Array.from({ length: 12 }, (_, i) => item(`/command-${i}`, `command-${i}`)) } }]) }),
		[{ get: "capturesViewportInput" }, I("/"), F, { get: "capturesViewportInput" }, I("\x1b[6~"), I("\x1b[6~"), I("\x1b[5~"), I("\r")],
	],
	...["查看，", "　", ..."，．：；！？（）［］｛｝“”‘’…—。、「」『』《》【】", "(", "see (", "`", "["].flatMap((before) =>
		["@", "#", "$", "-"].map((trigger): [Spec, Op[]] => [
			S({ provider: P([], { triggerCharacters: ["$", "-"] }) }),
			[{ setText: before }, I(trigger), { tick: 19 }, F, { tick: 1 }, F, I("r"), I("e"), { tick: 19 }, F, { tick: 1 }, F],
		]),
	),
	[
		S({ provider: P([]) }),
		[
			"user@example.com",
			"张三@example.com",
			"查看@src",
			"あ@src",
			"カ@src",
			"한@src",
			"ㄅ@src",
			"𠮷@src",
			"が@src",
			"禰\u{e0100}@src",
			"々@src",
			"Ａ@src",
			"文档@备份",
			"prefix#123",
			"foo(@src",
			"问题#123",
			"查看，/path/",
			"查看，./文档/",
			"src/index.ts",
			"./文档/说明.md",
			"文档/说明.md",
			"查看src/index.ts",
		].flatMap((text): Op[] => [{ setText: "" }, ...keys(...text), { tick: 20 }, F]),
	],
	[S({ provider: P([]) }), [...keys(..."查看，/path/"), { tick: 20 }, F, I("\t"), F]],
	// Approximates CombinedAutocompleteProvider over a temp dir holding 文档/说明.md with scripted answers.
	...[" ", "\t", "　", " ", "，", "。"].map((sep): [Spec, Op[]] => {
		const before = `查看${sep.replace("\t", "    ")}`;
		return [
			S({
				provider: P([
					{ before: `${before}文`, result: { prefix: "文", items: [item("文档/")] } },
					{ before: `${before}文档/说`, result: { prefix: "文档/说", items: [item("文档/说明.md", "说明.md")] } },
				]),
			}),
			[{ setText: `查看${sep}` }, T, I("文"), I("\t"), F, T, I("说"), I("\t"), F, T, C],
		];
	}),
	[
		S({ provider: P([{ result: { prefix: "/tmp/x/fi", items: [item("/tmp/x/file-one.md", "file-one.md"), item("/tmp/x/file-two.md", "file-two.md")] } }]) }),
		[{ setText: "look at /tmp/x/fi" }, I("\t"), F, AC, I("\r"), T],
	],
	// Approximates CombinedAutocompleteProvider with an `open` command whose argument completions match "/".
	[
		S({ provider: P([{ before: "/open /tm", result: { prefix: "/tm", items: [item("/tmp/alpha", "alpha")] } }]) }),
		[...keys(..."/open /tm"), F, AC, I("\r"), T],
	],
	// Approximates CombinedAutocompleteProvider with commands model and session.
	[
		S({ provider: P([{ before: "/mo", result: { prefix: "/mo", items: [item("/model", "model")] } }]) }),
		[{ setText: "/mo" }, I("\t"), F, AC, I("\r")],
	],
	...[" ", "　", "，", "。"].flatMap((sep) =>
		["@", "#", "$"].map((trigger): [Spec, Op[]] => {
			const prefix = `${trigger}src`;
			return [
				S({ provider: P([{ before: prefix, result: { prefix, items: [item(`${prefix}/`, "src/")] } }], { triggerCharacters: ["$"] }) }),
				[{ setText: `${trigger}sr` }, I("c"), { tick: 20 }, F, AC, I(sep), F, AC, I("文"), { tick: 20 }, F],
			];
		}),
	),
	// Unquoted directory only; the quoted ones need CombinedAutocompleteProvider.applyCompletion's quote handling.
	[
		S({
			provider: P([
				{ before: "查看：@文", result: { prefix: "@文", items: [item("@文档/", "文档/")] } },
				{ before: "查看：@文档/说", result: { prefix: "@文档/说", items: [item("@文档/说明.md", "说明.md")] } },
			]),
		}),
		[
			{ setText: "查看：@文" },
			I("\t"),
			F,
			T,
			AC,
			I("说"),
			{ tick: 20 },
			F,
			AC,
			...["\x7f", "\x1b[3~"].flatMap((del): Op[] => [I("错"), { tick: 20 }, F, AC, ...(del === "\x1b[3~" ? [I(LEFT)] : []), I(del), { tick: 20 }, F, AC]),
			I("\t"),
			T,
			C,
		],
	],
	[S({ provider: P([{ before: "Work", force: true, result: { prefix: "Work", items: [item("Workspace/")] } }]) }), [...keys(..."Work"), T, I("\t"), F, T, AC, I(UNDO), T]],
	[S({ provider: P([{ before: "src", force: true, result: { prefix: "src", items: [item("src/"), item("src.txt")] } }]) }), [...keys(..."src"), T, I("\t"), F, T, AC, I("\t"), T, AC]],
	[
		S({
			provider: P([
				{ before: "", force: true, result: { prefix: "", items: ["readme.md", "package.json", "src/", "dist/"].map((v) => item(v)) } },
				{ before: "r", force: true, result: { prefix: "r", items: [item("readme.md")] } },
				{ before: "re", force: true, result: { prefix: "re", items: [item("readme.md")] } },
			]),
		}),
		[I("\t"), F, AC, I("r"), F, T, AC, I("e"), F, T, AC, I("\t"), T, AC],
	],
	[S({ provider: P(echo("@mai", [item("@main.ts", "main.ts")])) }), [...keys(..."@mai"), AC, { tick: 50 }, F, AC]],
	[
		S({ provider: P(fromFn("/cmd ", (b) => (b.includes(" ") ? { prefix: b.slice(b.indexOf(" ") + 1), items: ["repo", "message", "help"].map((v) => item(v)) } : { prefix: b, items: [item("cmd")] }))) }),
		[...[..."/cmd "].flatMap((ch) => [I(ch), F]), T, AC, R(80), I(LEFT), F, R(80)],
	],
	[S({ provider: P(echo("#298", [item("#2983")])) }), [...keys(..."#298"), AC, { tick: 50 }, F, AC]],
	[S({ provider: P(echo("$sk", [item("$skill-name", "skill-name")]), { triggerCharacters: ["$"] }) }), [...keys(..."$sk"), { tick: 50 }, F, AC]],
	[
		S({ provider: P([{ result: { prefix: "$", items: [item("$skill-name", "skill-name")] } }], { triggerCharacters: ["$"] }) }),
		[{ setProvider: P([{ result: { prefix: "$", items: [item("$skill-name", "skill-name")] } }]) }, I("$"), I("s"), { tick: 50 }, F, AC],
	],
	// The original resolves null on abort; here the stale request stays pending and is resolved at the end.
	[
		S({ provider: P([{ before: "@mai", defer: true, result: { prefix: "@main", items: [item("@main.ts", "main.ts")] } }]) }),
		[...keys(..."@mai"), { tick: 250 }, I("n"), { tick: 50 }, AC, { resolve: true }, AC],
	],
	[
		S({ provider: P(fromFn("/", (b) => (b === "/" ? { prefix: "/", items: [item("/model", "model", "Change model"), item("/help", "help", "Show help")] } : null))) }),
		[I("/"), F, T, AC, I("\x7f"), F, T, AC],
	],
	...(
		[
			["/argtest two", ["one", "two", "three"], true],
			["/argtest t", ["two", "three", "twelve"], true],
			["/argtest tw", ["one", "two", "three"], false],
			["/argtest t", ["one", "two", "three"], false],
			["/model gpt-4o-mini", ["gpt-4o", "gpt-4o-mini", "claude-sonnet"], true],
		] as const
	).map(([typed, all, filter]): [Spec, Op[]] => [
		S({
			provider: P(
				fromFn(typed, (b) => {
					const m = b.match(/^\/\w+\s+(\S+)$/);
					if (!m) return null;
					const items = all.filter((v) => !filter || v.startsWith(m[1]!)).map((v) => item(v));
					return items.length ? { prefix: m[1]!, items } : null;
				}),
			),
		}),
		[...keys(...typed), T, F, AC, I("\r"), T],
	]),
	// Approximates CombinedAutocompleteProvider with a load-skills command completing "s" to skill-a.
	[
		S({ provider: P([{ before: "/load-skills s", result: { prefix: "s", items: [item("skill-a")] } }]) }),
		[{ setText: "/load-skills " }, I("s"), F, AC, I("\t"), T, AC],
	],
	// Approximates CombinedAutocompleteProvider whose argument completer returns a non-array (no suggestions).
	[S({ provider: P([]) }), [{ setText: "/load-skills " }, I("s"), F, AC, T]],
	// Approximates CombinedAutocompleteProvider with commands help and model.
	[
		S({ provider: P([{ before: "/he", result: { prefix: "/he", items: [item("/help ", "help", "Show help")] } }]) }),
		[...keys(..."/he"), F, AC, I("\t"), T, AC],
	],
	// --- Character jump (Ctrl+])
	[S(), [{ setText: "hello world" }, I("\x01"), C, I(JF), I("o"), C]],
	[S(), [{ setText: "hello world" }, I("\x01"), ...rep(4, RIGHT), C, I(JF), I("o"), C]],
	[S(), [{ setText: "abc\ndef\nghi" }, I(UP), I(UP), I("\x01"), C, I(JF), I("g"), C]],
	[S(), [{ setText: "hello world" }, C, I(JB), I("o"), C]],
	[S(), [{ setText: "abc\ndef\nghi" }, C, I(JB), I("a"), C]],
	[S(), [{ setText: "hello world" }, I("\x01"), C, I(JF), I("z"), C]],
	[S(), [{ setText: "hello world" }, C, I(JB), I("z"), C]],
	[S(), [{ setText: "Hello World" }, I("\x01"), C, I(JF), I("h"), C, I(JF), I("W"), C]],
	[S(), [{ setText: "hello world" }, I("\x01"), C, I(JF), I(JF), I("o"), T]],
	[S(), [{ setText: "hello world" }, I("\x01"), C, I(JF), I("\x1b"), C, I("o"), T]],
	[S(), [{ setText: "hello world" }, C, I(JB), I(JB), I("o"), T]],
	[S(), [{ setText: "foo(bar) = baz;" }, I("\x01"), C, I(JF), I("("), C, I(JF), I("="), C]],
	[S(), [{ setText: "" }, C, I(JF), I("x"), C]],
	[S(), [{ setText: "hello world" }, I("\x01"), I("x"), T, I(JF), I("o"), I("Y"), T, I(UNDO), T]],
	// --- Sticky column
	[S(), [{ setText: "2222222222x222\n\n1111111111_111111111111" }, C, I("\x01"), ...rep(10, RIGHT), C, I(UP), C, I(UP), C]],
	[S(), [{ setText: "1111111111_111\n\n2222222222x222222222222" }, I(UP), I(UP), I("\x01"), ...rep(10, RIGHT), C, I(DOWN), C, I(DOWN), C]],
	[S(), [{ setText: "1234567890\n\n1234567890" }, I("\x01"), ...rep(5, RIGHT), C, I(UP), I(UP), C, I(LEFT), C, I(DOWN), I(DOWN), C]],
	[S(), [{ setText: "1234567890\n\n1234567890" }, I(UP), I(UP), I("\x01"), ...rep(5, RIGHT), C, I(DOWN), I(DOWN), C, I(RIGHT), C, I(UP), I(UP), C]],
	[S(), [{ setText: "1234567890\n\n1234567890" }, I("\x01"), ...rep(8, RIGHT), I(UP), I(UP), C, I("X"), C, I(DOWN), I(DOWN), C]],
	[S(), [{ setText: "1234567890\n\n1234567890" }, I("\x01"), ...rep(8, RIGHT), I(UP), I(UP), C, I("\x7f"), C, I(DOWN), I(DOWN), C]],
	[S(), [{ setText: "1234567890\n\n1234567890" }, I("\x01"), ...rep(8, RIGHT), I(UP), I("\x01"), C, I(UP), C]],
	[S(), [{ setText: "12345\n\n1234567890" }, I("\x01"), ...rep(3, RIGHT), I(UP), I(UP), C, I("\x05"), C, I(DOWN), I(DOWN), C]],
	[S(), [{ setText: "hello world\n\nhello world" }, C, I(UP), I(UP), C, I(CL), C, I(DOWN), I(DOWN), C]],
	[S(), [{ setText: "hello world\n\nhello world" }, I(UP), I(UP), I("\x01"), C, I(DOWN), I(DOWN), C, I(CR), C, I(UP), I(UP), C]],
	[
		S(),
		[{ setText: "1234567890\n\n1234567890" }, I(UP), I(UP), I("\x01"), ...rep(8, RIGHT), C, I(DOWN), I(DOWN), C, I("X"), T, C, I(UP), I(UP), C, I(UNDO), T, C, I(UP), I(UP), C],
	],
	[S(), [{ setText: "1234567890\nab\ncd\nef\n1234567890" }, I("\x01"), ...rep(7, RIGHT), C, ...rep(4, UP), C, ...rep(4, DOWN), C]],
	[S({ rows: 24 }), [{ setText: "short\n123456789012345678901234567890" }, R(15), C, I(UP), C, I(UP), C, I(UP), C]],
	[S(), [{ setText: "1234567890\n\n1234567890" }, I("\x01"), ...rep(8, RIGHT), I(UP), { setText: "abcdefghij\n\nabcdefghij" }, C, I(UP), I(UP), C]],
	[S(), [{ setText: "111111111x1111111111\n\n333333333_" }, I(UP), I(UP), I("\x05"), C, I(DOWN), I(DOWN), C, I(RIGHT), C, I(UP), I(UP), C]],
	[S(), [{ setText: "12345678901234567890\n\n12345678901234567890" }, I("\x01"), ...rep(15, RIGHT), I(UP), I(UP), C, R(12), I(DOWN), I(DOWN), C]],
	[S(), [{ setText: "short\n12345678901234567890" }, I("\x01"), ...rep(15, RIGHT), C, I(UP), C, R(10), I(DOWN), C, I(UP), C, R(80), I(DOWN), C]],
	[S(), [{ setText: "abcdefghijklmnopqr\n123456789012345678" }, ...pos(0, 18), C, R(10), I(DOWN), C, R(80), I(UP), C, I(DOWN), C]],
	[S(), [{ setText: "abcdefghijklmnopqr\n123456789012345678\nab" }, ...pos(0, 18), C, R(10), I(DOWN), C, R(80), I(DOWN), C, I(UP), C]],
	// --- Paste marker atomic behavior
	[S(), [I(paste(20)), T]],
	[S(), [I("A"), I(paste(20)), I("B"), I("\x01"), C, I(RIGHT), C, I(RIGHT), T, C, I(RIGHT), C]],
	[S(), [I("A"), I(paste(20)), I("B"), I(LEFT), T, C, I(LEFT), C, I(LEFT), C]],
	[S(), [I("A"), I(paste(20)), I("B"), T, I("\x01"), I(RIGHT), I(RIGHT), C, I("\x7f"), T, C]],
	[S(), [I("A"), I(paste(20)), I("B"), I("\x01"), I(RIGHT), I("\x1b[3~"), T, C]],
	[S(), [I("X"), I(" "), I(paste(20)), I(" "), I("Y"), T, I("\x01"), I(CR), C, I(CR), C]],
	[S(), [I("A"), I(paste(20)), I("B"), T, I("\x01"), I(RIGHT), I(RIGHT), I("\x7f"), T, I(UNDO), T]],
	[S(), [I(bracket(bigPaste("alpha"))), I("\x7f"), I(UNDO), I("\r")]],
	[S(), [I(bracket(bigPaste("alpha"))), I(bracket(bigPaste("beta"))), I("\x01"), I(RIGHT), I("\x7f"), I(UNDO), I("\r")]],
	[S(), [I(bracket(bigPaste("alpha"))), I("\x01"), I(bracket(bigPaste("beta"))), I("\x01"), I(bracket(bigPaste("gamma"))), I("\x05"), I("\x7f"), I("\r")]],
	[S(), [I(bracket(bigPaste("alpha"))), I(bracket(bigPaste("beta"))), I("\x15"), ...keys(..."[paste #1][paste #2]"), I(LEFT), I("\x7f"), T, I("\r")]],
	[S(), [I(bracket(bigPaste("alpha"))), { setText: "replacement" }, I(UNDO), I("\r")]],
	[S(), [I(paste(20)), I(" "), I(paste(20)), T, I("\x01"), I(RIGHT), C, I(RIGHT), C, I(RIGHT), C]],
	[S(), [...keys(..."[paste #99 +5 lines]"), T, I("\x01"), I(RIGHT), C]],
	[S(), [I(paste(47)), T, R(8)]],
	[S(), [...rep(35, "b"), I(paste(27)), ...rep(4, "b"), ...rep(5, LEFT), R(54)]],
	[S(), [I(" "), ...rep(35, "b"), I(paste(27)), ...rep(4, "b"), R(54)]],
	[S(), [I(bracket(literalPaste)), T, { get: "expandedText" }]],
	[
		S(),
		[{ setText: "12345678901234567890\n\nhello " }, I(bracket("x".repeat(2000))), R(80), T, I(UP), I(UP), I("\x01"), ...rep(10, RIGHT), C, I(DOWN), C, I(DOWN), C],
	],
	[
		S(),
		[
			...keys(..."1234567890123456", "\n", "\n"),
			I(bracket("x".repeat(2000))),
			...keys("\n", "\n", ..."abcdefghijklmnop"),
			R(30),
			...rep(4, UP),
			I("\x01"),
			...rep(10, RIGHT),
			C,
			...Array.from({ length: 4 }, () => [I(DOWN), C]).flat(),
		],
	],
	...[6, 3].map((col): [Spec, Op[]] => [
		S(),
		[
			...keys(..."abcdefgh"),
			I(paste(100)),
			...keys(..."ijklmnopqr", "\n", ..."123456789012345678"),
			R(20),
			T,
			I(UP),
			I("\x01"),
			...rep(col, RIGHT),
			C,
			...[DOWN, DOWN, UP, UP].flatMap((k) => [I(k), C]),
		],
	]),
	[S(), [I(bracket(literalPaste)), I("\r")]],
	// skipped: Editor prompt history keybindings > browses history directly without first moving the cursor: needs setKeybindings (ctrl+p/ctrl+n rebinding)
];

function bracket(text: string): string {
	return `\x1b[200~${text}\x1b[201~`;
}

/** The tests' pasteWithMarker: an n-line paste that the editor replaces with `[paste #N +n lines]`. */
function paste(n: number): string {
	return bracket(Array.from({ length: n }, () => "line").join("\n"));
}

function bigPaste(tag: string): string {
	return Array.from({ length: 12 }, (_, i) => `${tag}${i}`).join("\n");
}

/** Scripted answers for every prefix of `typed` (by code point), from a provider function of the text before the cursor. */
function fromFn(typed: string, f: (before: string) => { prefix: string; items: ReturnType<typeof item>[] } | null) {
	const chars = [...typed];
	return chars.flatMap((_, i) => {
		const before = chars.slice(0, i + 1).join("");
		const result = f(before);
		return result ? [{ before, result }] : [];
	});
}

/** A provider echoing the whole text before the cursor as the prefix, for every prefix of `typed`. */
function echo(typed: string, items: ReturnType<typeof item>[]) {
	return fromFn(typed, (before) => ({ prefix: before, items }));
}

/** The sticky-column tests' positionCursor. */
function pos(line: number, col: number): Op[] {
	return [...rep(20, UP), ...rep(line, DOWN), I("\x01"), ...rep(col, RIGHT)];
}
