// Writes rust/markdown-rs/inputs.jsonl: the cases `record --inputs` runs through wrap.ts. Rerun after editing:
// node rust/markdown-wrap/gen-inputs.ts
//
// Sources: every text pi-tui's own markdown tests render (captured by running them with capture.ts preloaded), plus
// pi-shaped Markdown written here: headings, nested and task lists, fences, indented code, nested quotes, tables with
// alignment, inline markup and CJK cells, links, autolinks, images, HTML, emphasis and CJK emphasis edge cases, hard
// breaks, escapes, entities, LaTeX, long words and ANSI. Each text is lexed, rendered at widths 1 to 200 with an ANSI
// theme, and a subset with every option, a marker theme, highlighting, streaming (`setText` per prefix) and invalidate.
// marked ships no CommonMark/GFM spec JSON in node_modules, so none is used.

import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import type { Op, Options, Theme } from "./wrap.ts";

const here = dirname(fileURLToPath(import.meta.url));
const root = join(here, "..", "..");

const out: string[] = [];
const seen = new Set<string>();
function add(fn: string, args: unknown[]): void {
	const line = JSON.stringify({ fn, args });
	if (seen.has(line)) return;
	seen.add(line);
	out.push(line);
}

// 1. The texts and widths of pi-tui's markdown tests.
const dir = mkdtempSync(join(tmpdir(), "md-capture-"));
const capFile = join(dir, "cap.jsonl");
writeFileSync(capFile, "");
execFileSync(process.execPath, ["--import", join(here, "capture.ts"), "--test", "packages/tui/test/markdown.test.ts"], {
	cwd: root,
	env: { ...process.env, MARKDOWN_CAPTURE: capFile },
	stdio: "ignore",
});
const captured = readFileSync(capFile, "utf8")
	.split("\n")
	.filter(Boolean)
	.map((l) => JSON.parse(l) as [string, number, number, number]);
rmSync(dir, { recursive: true });

// 2. pi-shaped Markdown.
const CORPUS: string[] = [
	"",
	"   ",
	"\n\n",
	"plain text",
	"# H1\n## H2\n### H3 with `code` and **bold**\n#### H4\n##### H5\n###### H6\n####### not a heading",
	"#hashtag is not a heading\n#\n# \n## trailing hashes ##\n### trailing # inside#\n#5 bolt",
	"Setext 1\n===\n\nSetext 2\n---\n\nnot setext\n- - -",
	"- one\n- two\n  - nested a\n  - nested b\n    - deeper\n- three",
	"1. first\n2. second\n   1. inner\n   2. inner two\n3. third",
	"3. starts at three\n4. four\n\n10) paren style\n11) eleven",
	"- [ ] todo\n- [x] done\n- [X] also done\n- [ ]not a task\n-  [x] spaced",
	"1. [x] ordered task\n2. [ ] open task\n\n   with a second paragraph",
	"- loose one\n\n- loose two\n\n- loose three",
	"- tight\n- list\n\n\n- after two blank lines",
	"* star\n+ plus\n- dash",
	"- item\n\n      indented code in item\n\n- next",
	"- a\n  > quote in list\n- b\n  ```js\n  code in list\n  ```",
	"-\n  empty first line item\n- \n-",
	"1. a\n1. b\n1. c",
	"- [ ] task with **bold** and `code`\n  - [x] nested task",
	"```\nno lang\n```",
	"```typescript\nconst x: number = 1;\nfunction f() {\n\treturn x;\n}\n```",
	"~~~python\ndef f():\n    pass\n~~~",
	"````md\n```\nnested fence\n```\n````",
	"```js\nunclosed fence\nstill code",
	"```js\nstreaming\n``",
	"```js\nstreaming\n`",
	"    indented code\n    second line\n\n    after blank",
	"para\n    not code (lazy)\n\n    code now",
	"  ```\n  indented fence\n    more\n  ```",
	"``` js extra info\ncode\n```",
	"```\\`js\nescaped lang\n```",
	"> quote\n> continues\n>\n> new para",
	"> outer\n>> inner\n>>> innermost\n> back to outer",
	"> quote with lazy\ncontinuation line",
	"> - list in quote\n> - second\n>\n> ```\n> code in quote\n> ```",
	"> # heading in quote\n> text",
	">\n>\n> trailing",
	"| a | b | c |\n|:--|:-:|--:|\n| left | center | right |\n| `code` | **bold** | [link](http://x.io) |",
	"| Name | 説明 |\n|---|---|\n| 日本語 | 中文测试内容很长很长很长 |\n| 한국어 | 혼합 mixed text |",
	"a | b\n--|--\n1 | 2",
	"| only header |\n|---|",
	"| a | b |\n|---|---|\n| 1 |\n| 1 | 2 | 3 |",
	"| esc \\| pipe | b |\n|---|---|\n| x \\| y | z |",
	"| long | table |\n|---|---|\n| supercalifragilisticexpialidocious_and_more_words_here | short |\n| a b c d e f g h i j k l m n o p | q |",
	"| a |\n|---|\n| b |\nlazy row\n\nafter",
	"|a|b|\n|-|-|\n|1|2|\n> quote ends table",
	"Not a table\n|---|---|",
	"[link](https://example.com) and [titled](https://example.com \"Title\") and [empty]()",
	"<https://autolink.example.com/path?q=1> and <mailto:me@x.com> and <me@example.com>",
	"Bare https://example.com/path, www.example.org and foo@bar.com end.",
	"https://example.com/中文。后面 and http://x.io（括号）",
	"![image](https://img.example.com/a.png \"alt title\") and ![alt *em*](b.png)",
	"[ref link][ref] and [ref] and [Ref][]\n\n[ref]: https://ref.example.com \"Ref Title\"",
	"[missing ref][nope] stays text",
	"[nested [brackets]](http://x.io) and [a](<url with spaces>)",
	"[link with `code`](http://x.io) [**bold link**](http://y.io)",
	"[outer [inner](http://i.io)](http://o.io)",
	"<div>\nblock html\n</div>\n\nafter",
	"<!-- comment -->\n\ntext\n\n<!-- another\nmultiline -->",
	"a <!-- inline comment --> b",
	"<!-- unclosed comment\nstill hidden",
	"Inline <span>html</span> and <br/> and <a href=\"x\">a</a>",
	"<pre>\n  pre block\n</pre>",
	"<script>alert(1)</script>",
	"*em* **strong** ***both*** _em_ __strong__ ___both___",
	"**bold *nested em* bold** and *em **nested strong** em*",
	"a*b*c a_b_c a**b**c a__b__c",
	"*unclosed and **also unclosed",
	"**a*b*c** and *a**b**c*",
	"*(*foo*)* and **foo*bar*baz**",
	"foo*bar* and *foo*bar and _foo_bar_",
	"***strong em*** ****quad**** *****five*****",
	"* not em * and ** not strong **",
	"~~strike~~ and ~single~ and ~~~triple~~~ and ~~ spaced ~~",
	"~~strike with **bold**~~ and **bold ~~strike~~**",
	"**中文粗体**测试和*斜体*文字",
	"日本語の**強調**です。と*斜体*。",
	"**「括弧」**の中と__下線__も",
	"한국어 **굵게**와 *기울임*입니다",
	"中文**加粗：**后面和**加粗。**后面",
	"**テスト**テスト *テスト*テスト ~~削除~~削除",
	"𠀀**astral CJK**𠀀 and 😀**emoji**😀",
	"line with two spaces  \nhard break and backslash\\\nbreak",
	"trailing spaces at end  ",
	"\\*not em\\* \\_not em\\_ \\# not heading \\[not link\\] \\` \\\\ backslash",
	"&amp; &lt; &gt; &quot; &#35; &#x22; &copy; &nbsp; &invalid;",
	"`code` and ``double `tick` code`` and ` spaced ` and `` ` ``",
	"`unclosed code",
	"---\n***\n___\n- - -\n* * *",
	"text\n***\ntext",
	"Supercalifragilisticexpialidocioussupercalifragilisticexpialidocioussupercalifragilisticexpialidocious",
	"https://example.com/a/very/long/url/that/does/not/fit/in/any/narrow/terminal/width/at/all/really/long",
	"\x1b[31mred ansi\x1b[0m text and \x1b[1mbold ansi\x1b[22m in markdown",
	"emoji 😀 👨‍👩‍👧 🇯🇵 ❤️ and wide 中文字符 mixed",
	"Inline math $x^2 + y^2 = z^2$ and \\(\\alpha\\) and $$\\sum_i i$$",
	"$$\n\\frac{a}{b}\n$$\n\nafter display",
	"\\[\n\\int_0^1 f(x)\\,dx\n\\]",
	"Price is $5 and $10, not math",
	"$\\alpha + \\beta",
	"$$\n| a | b |\n|---|---|\n| 1 | 2 |",
	"$UNCLOSED and $HOME_DIR$x",
	"tab\tseparated\ttext\n\tindented by tab",
	"line one\r\nline two\rline three",
	"# Title\n\nParagraph with **bold**, *italic*, `code`, and a [link](https://pi.dev).\n\n- item one\n- item two\n\n```bash\nnpm install\n```\n\n> Note: quoted\n\n| k | v |\n|---|---|\n| a | 1 |",
	"Here's the fix:\n\n```diff\n- old line\n+ new line\n```\n\nThat should work. Let me know if you need **anything else**!",
	"1. First, run `npm test`\n2. Then check the output:\n   ```\n   PASS src/a.test.ts\n   ```\n3. Done",
	"**Summary**\n\n- Changed `foo()` to return `null`\n- Updated tests in `test/foo.test.ts`\n\n**Risks**: none known.",
	"Paragraph\n# Heading right after\nParagraph again\n```\ncode right after\n```\ntext",
	"para one\npara one continued\n\npara two",
	"   leading spaces paragraph\n  and continuation",
	"* * *\n\n- - -\n\n_ _ _",
	"[x]: http://def-only.example",
	"Text with [def] later\n\n[def]: <http://angle.example> 'single'\n[def]: http://dup.example",
	"\\$ escaped dollar and \\\\( not math",
	"Image line \x1b_Ga=T,f=100;AAAA\x1b\\ end",
	"<details>\n<summary>Click</summary>\n\nHidden **content**\n\n</details>",
	"Footnote-like[^1] text\n\n[^1]: note",
	"- a\n- b\n<!-- c -->\n- d",
	"<!-- only comment -->",
	"x\n\n<!-- c -->\n\ny",
	"Ünïcödé ćhàrs and ΑΒΓ Ελληνικά and Кириллица",
	"\u00a0nbsp\u00a0start and\u3000ideographic space",
	"word_with_underscores and snake_case_name and __init__",
	"*a* *b* *c* **d** **e** _f_ __g__ ~~h~~",
	"**bold**text *em*text **bold**中文",
	"a ** b ** c and a __ b __ c",
	"***\n**\n*",
];

// Emphasis edge cases: every delimiter run between every kind of neighbour.
const DELIMS = ["*", "**", "***", "_", "__", "___", "~", "~~"];
const NEIGHBOURS = ["", " ", "a", "中", "。", "(", ")", "\"", "😀", "1", "、", "「", "」"];
const emphasis: string[] = [];
for (const d of DELIMS)
	for (const before of NEIGHBOURS)
		for (const after of NEIGHBOURS) emphasis.push(`${before}${d}word${d}${after}`);
for (const d of DELIMS) for (const inner of ["中文", "テスト。", "a b", "**x**", "*x*", "`c`", "[l](u)"]) emphasis.push(`x${d}${inner}${d}y`);

const PI: Theme = {
	heading: ["\x1b[38;5;75m", "\x1b[39m"],
	link: ["\x1b[38;5;39m", "\x1b[39m"],
	linkUrl: ["\x1b[38;5;244m", "\x1b[39m"],
	code: ["\x1b[38;5;180m", "\x1b[39m"],
	codeBlock: ["\x1b[38;5;250m", "\x1b[39m"],
	codeBlockBorder: ["\x1b[38;5;240m", "\x1b[39m"],
	quote: ["\x1b[38;5;246m", "\x1b[39m"],
	quoteBorder: ["\x1b[38;5;240m", "\x1b[39m"],
	hr: ["\x1b[38;5;240m", "\x1b[39m"],
	listBullet: ["\x1b[38;5;75m", "\x1b[39m"],
	bold: ["\x1b[1m", "\x1b[22m"],
	italic: ["\x1b[3m", "\x1b[23m"],
	strikethrough: ["\x1b[9m", "\x1b[29m"],
	underline: ["\x1b[4m", "\x1b[24m"],
};
const MARKERS: Theme = {
	heading: ["<h>", "</h>"],
	link: ["<a>", "</a>"],
	linkUrl: ["<u>", "</u>"],
	code: ["<c>", "</c>"],
	codeBlock: ["<cb>", "</cb>"],
	codeBlockBorder: ["<f>", "</f>"],
	quote: ["\x1b[0m<q>", "</q>"],
	quoteBorder: ["<qb>", "</qb>"],
	hr: ["<hr>", "</hr>"],
	listBullet: ["<li>", "</li>"],
	bold: ["<b>", "</b>"],
	italic: ["<i>", "</i>"],
	strikethrough: ["<s>", "</s>"],
	underline: ["<un>", "</un>"],
	highlightCode: ["<hl>", "</hl>"],
	codeBlockIndent: "» ",
};
/** `undefined` inside recorded arguments. */
const U = { $undefined: true };
const render = (...widths: number[]): Op[] => widths.map((w) => ({ render: w }));
const WIDTHS = render(1, 2, 3, 4, 6, 9, 14, 20, 30, 45, 60, 80, 120, 200);

const texts = [...new Set([...captured.map((c) => c[0]), ...CORPUS, ...emphasis])];
for (const t of texts) add("lex", [t]);
for (const t of [...captured.map((c) => c[0]), ...CORPUS]) add("markdown", [t, { paddingX: 1 }, PI, WIDTHS]);
for (const t of emphasis) add("markdown", [t, U, MARKERS, render(80)]);
for (const [t, width, px, py] of captured) add("markdown", [t, { paddingX: px, paddingY: py }, MARKERS, render(width)]);

// Options, themes and op sequences over a subset.
const SUBSET = CORPUS.filter((_, i) => i % 3 === 0);
const OPTIONS: Options[] = [
	{},
	{ paddingX: 2, paddingY: 1 },
	{ paddingX: 1, defaultTextStyle: { color: ["\x1b[32m", "\x1b[39m"], bgColor: ["\x1b[44m", "\x1b[49m"] } },
	{ defaultTextStyle: { bold: true, italic: true, strikethrough: true, underline: true } },
	{ defaultTextStyle: { color: ["<dc>", "</dc>"], italic: true }, paddingY: 2 },
	{ preserveOrderedListMarkers: true, preserveBackslashEscapes: true },
	{ renderLatex: false },
	{ hyperlinks: true },
	{ transform: "{text}\n\n_width {width}_", paddingX: 3 },
];
for (const t of SUBSET)
	for (const o of OPTIONS)
		for (const theme of [MARKERS, U]) add("markdown", [t, o, theme, render(1, 10, 37, 100)]);
for (const t of CORPUS.filter((t) => /```|~~~| {4}/.test(t)))
	add("markdown", [t, {}, MARKERS, [...render(40, 40, 20), { invalidate: true }, ...render(20, 60)]]);

// Streaming: every prefix, rendered as it grows, which exercises block reuse.
const STREAMS = [
	CORPUS.find((t) => t.startsWith("# Title"))!,
	CORPUS.find((t) => t.startsWith("Here's the fix"))!,
	CORPUS.find((t) => t.startsWith("1. First"))!,
	"Some **bold** text\n\n```ts\nconst a = 1;\nconst b = 2;\n```\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n> done $x^2$",
	"<!-- hidden -->\n\n- [ ] a\n- [x] b\n\n~~~\ncode\n~~~\n\n[r]: http://r.io\n\n[r]",
];
for (const s of STREAMS) {
	const ops: Op[] = [];
	for (let i = 1; i <= s.length; i += 3) ops.push({ setText: s.slice(0, i) }, { render: 50 });
	ops.push({ setText: s }, { render: 50 }, { render: 30 }, { invalidate: true }, { render: 30 });
	add("markdown", ["", { paddingX: 1 }, MARKERS, ops]);
}

// Random documents from Markdown fragments (fixed seed): line starts, inline pieces and separators in every order,
// to reach the lexer's interplay of rules that hand-written cases miss.
let seed = 0x5eed1234;
function rand(n: number): number {
	seed = (seed + 0x6d2b79f5) | 0;
	let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
	t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
	return (((t ^ (t >>> 14)) >>> 0) % n);
}
const pick = <T>(xs: readonly T[]): T => xs[rand(xs.length)]!;
const STARTS = ["", "", "", "# ", "### ", "- ", "* ", "1. ", "2) ", "- [ ] ", "- [x] ", "> ", "> > ", "    ", "  ", "   - ", "```", "~~~", "| ", "---", "***", "<div>", "<!-- ", "$$", "\\[", "[a]: http://a.io ", "\t"];
const PIECES = ["word", "中文", "テスト", "한국", "😀", " ", "  ", "*", "**", "***", "_", "__", "~", "~~", "`", "``", "[", "]", "(", ")", "[x](http://x.io)", "![i](p.png)", "[a]", "[a][]", "<http://u.io>", "http://bare.io/p", "www.w.io", "a@b.io", "<span>", "</span>", "<br>", "<!-- c -->", "&amp;", "&#x41;", "\\", "\\*", "\\_", "$x$", "$", "\\(y\\)", "|", ":", "-", "。", "、", "「", "」", "（", "）", "!", "?", ".", ",", "\"", "'", "#", "=", "+", "1", "x"];
const SEPS = ["\n", "\n", "\n\n", "  \n", "\\\n", "\n\n\n", "\r\n"];
const fuzz: string[] = [];
for (let d = 0; d < 1500; d++) {
	let doc = "";
	const lines = 1 + rand(6);
	for (let l = 0; l < lines; l++) {
		doc += pick(STARTS);
		const n = rand(9);
		for (let k = 0; k < n; k++) doc += pick(PIECES);
		if (l < lines - 1) doc += pick(SEPS);
	}
	fuzz.push(doc);
}
for (const t of fuzz) add("lex", [t]);
for (const t of fuzz.slice(0, 600)) add("markdown", [t, { paddingX: rand(3) }, MARKERS, render(1 + rand(200), 1 + rand(60), 80)]);

// Errors: the wrapper's checks.
add("markdown", ["x", { paddingX: -1 }, U, []]);
add("markdown", ["x", U, { bold: ["a"] }, []]);
add("markdown", ["x", U, U, [{ render: 1.5 }]]);
add("markdown", ["x", U, U, [{ nope: 1 }]]);
add("markdown", ["x", { renderLatex: "yes" }, U, []]);

writeFileSync(join(root, "rust", "markdown-rs", "inputs.jsonl"), `${out.join("\n")}\n`);
console.log(`${out.length} cases`);
