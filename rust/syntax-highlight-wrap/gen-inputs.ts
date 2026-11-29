// Writes rust/syntax-highlight-rs/inputs.jsonl: the cases `record --inputs` runs through wrap.ts. Rerun after editing:
// node rust/syntax-highlight-wrap/gen-inputs.ts
//
// Every language highlights its highlight.js 10.7.3 test fixtures (`fixtures/`: `test/detect` and `test/markup` of the
// 10.7.3 tag, BSD-3-Clause, sources only) with its language, through highlight.js itself (raw HTML, relevance) and
// through `highlight` with pi's theme scopes, once all languages are loaded, and for the eager ones before that too.
// The detect fixtures are also auto-detected in both states. `c`, `c-like` and `htmlbars` have no fixtures and get
// snippets below. Then edge cases: empty code, unknown languages, aliases, illegal input, unterminated strings and
// comments, deep nesting, CRLF, tabs, unicode (case-insensitive grammars included), HTML-special characters, very long
// lines, language subsets, the language list in both states, and `renderHighlightedHtml` on hand-written HTML.

import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import grammars from "../syntax-highlight-rs/src/port/grammars.json" with { type: "json" };
import type { Op, Theme } from "./wrap.ts";

const out: string[] = [];
const seen = new Set<string>();
function add(ops: Op[]): void {
	// the record codec spells strings with lone surrogates as their code units
	const codec = (_: string, v: unknown) =>
		typeof v === "string" && !v.isWellFormed() ? { $utf16: Array.from({ length: v.length }, (_, i) => v.charCodeAt(i)) } : v;
	const line = JSON.stringify({ fn: "syntaxHighlight", args: [ops] }, codec);
	if (seen.has(line)) return;
	seen.add(line);
	out.push(line);
}

// pi's theme scopes (theme.ts `buildCliHighlightTheme`), each with its own markers.
const SCOPES = "default keyword built_in literal number regexp string subst comment doctag meta function title class type tag name attr variable params operator punctuation emphasis strong link addition deletion";
const THEME: Theme = Object.fromEntries(SCOPES.split(" ").map((s) => [s, [`<${s}>`, `</${s}>`]]));
const LOAD: Op = { op: "loadAllHighlightLanguages" };
const eager = new Set<string>(grammars.eager);

/** Raw highlight.js and themed `highlight` of `code`, in the eager state when `language` is eager, and loaded. */
function both(code: string, language?: string, ignoreIllegals = false): void {
	const ops: Op[] = [
		{ op: "hljs", code, language, ignoreIllegals },
		{ op: "highlight", code, language, ignoreIllegals: true, theme: THEME },
	];
	if (!language || eager.has(language)) add(ops);
	add([LOAD, ...ops]);
}

const FIXTURES = new URL("./fixtures/", import.meta.url);
const files = (dir: string, lang: string): string[] => {
	try {
		return readdirSync(new URL(`${dir}/${lang}/`, FIXTURES))
			.sort()
			.map((f) => readFileSync(new URL(`${dir}/${lang}/${f}`, FIXTURES), "utf8"));
	} catch {
		return [];
	}
};

const SNIPPETS: Record<string, string> = {
	c: '#include <stdio.h>\n\n/* entry point */\nint main(int argc, char **argv) {\n  for (int i = 0; i < argc; i++) {\n    printf("%d: %s\\n", i, argv[i]); // print\n  }\n  return 0x1F;\n}\n',
	"c-like": "#define MAX(a, b) ((a) > (b) ? (a) : (b))\ntypedef struct { int x; float y; } point;\nstatic const char *name = R\"(raw)\";\n",
	htmlbars: '<div class="entry">\n  {{#if author}}\n    <h1>{{firstName}} {{lastName}}</h1>\n  {{else}}\n    {{> partial name=value}}\n  {{/if}}\n  {{!-- comment --}}\n</div>\n',
};

for (const lang of grammars.order) {
	const codes = new Set([...files("detect", lang), ...files("markup", lang)]);
	if (SNIPPETS[lang]) codes.add(SNIPPETS[lang]);
	for (const code of codes) both(code, lang, true);
	const detect = files("detect", lang)[0] ?? SNIPPETS[lang]!;
	// illegal input is not ignored by highlight.js's own calls
	both(detect, lang, false);
	both(detect);
}

// Edge cases.
const EDGE: [string, string | undefined][] = [
	["", "javascript"],
	["", undefined],
	["", "xml"],
	["x", "python"],
	['const s = "unterminated\nnext line', "javascript"],
	["/* never closed\nint x = 1;", "c"],
	["'''never closed\nprint(1)", "python"],
	['print("unterminated', "python"],
	["<div><span>unclosed", "xml"],
	["<!-- unclosed comment", "xml"],
	['{"a": [1, 2, {"b": nul', "json"],
	["{ \"a\": 1 } trailing ¿garbage", "json"],
	["def f(x):\n\treturn x $ 2\n", "python"],
	["SELECT * FROM t WHERE ı = 'ſ' AND name LIKE 'ᾀ%'; -- İstanbul\n", "sql"],
	["Dim ı As Integer = ſ ' comment ᾳ\nIF x THEN\nEnd If\n", "vbnet"],
	["fn main() {\r\n    let x = \"crlf\";\r\n}\r\n", "rust"],
	["if [ \"$a\" = 1 ]; then\r\n  echo hi\r\nfi\r\n", "bash"],
	["\tfunc main() {\n\t\tfmt.Println(\"tabs\\t\")\n\t}\n", "go"],
	["// 日本語のコメント 😀\nconst emoji = \"👨‍👩‍👧 \\u{1F600}\";\nlet café = 'é';\n", "javascript"],
	["# Ünïcödé 😀\nnamé = \"ß\"\n", "python"],
	["if (a < b && c > d) { s = \"<\\\"&'>\"; } // <script>&amp;</script>", "javascript"],
	["<a href=\"x?a=1&b=2\" title='<>&\"'>&lt;&amp;</a>", "xml"],
	["#!/usr/bin/env node\nconsole.log(1);\n", "javascript"],
	["#!/bin/bash\necho $HOME\n", "bash"],
	["#!/usr/bin/env python3\nimport os\n", undefined],
	["<?php echo \"hi\"; ?>\n<div><?= $x ?></div>\n", "php"],
	["<?php\n$s = <<<EOT\nheredoc $x\nEOT;\n$t = <<<'NOW'\nraw\nNOW;\n", "php"],
	["cat <<EOF\nhello $name\nEOF\n", "bash"],
	["x <- r\"(raw string)\"\ny <- r'[another]'\nz <- 0x1F + 1e3L\n", "r"],
	["\\begin{verbatim}\n\\x\n\\end{verbatim}\n\\verb|a|b \\verb+c+\n", "latex"],
	["const el = <div className=\"a\">{x}<span/></div>;\nconst t = <Array<number>>[];\n", "javascript"],
	["const el = <div>text</div>;\nfunction f<T>(x: T): T { return x }\n", "typescript"],
	["const html = `<div>${a}</div>`; const css = css`a { color: red }`;", "javascript"],
	["Plot[Sin[x], {x, 0, Pi}]; myFunc[x_] := x^2; Integrate", "mathematica"],
	["a.class b.def c.if", "python"],
	["let c = '😀'; let d = '\ud800'; // \udc00 lone", "rust"],
	["+-<>😀.,[]\ud83d", "brainfuck"],
	["x = '\udfff' # 𝔘𝔫𝔦", "python"],
	["SELECT 'ᾀ' AS K, ſ FROM t", "sql"],
	["obj.if obj.for x.while", "javascript"],
];
for (const [code, language] of EDGE) {
	both(code, language, false);
	both(code, language, true);
}
const nest = (open: string, close: string, n: number, inner: string) => open.repeat(n) + inner + close.repeat(n);
both(nest("(", ")", 400, "+ 1 2"), "lisp");
both(nest("[", "]", 300, '"deep"'), "json");
both(nest("{", "}", 200, "x"), "javascript");
both(nest("`${", "}`", 60, "a"), "javascript");
both(nest("<div>", "</div>", 150, "text"), "xml");
both(`${"let x = 1 + 2 * 3; // ".repeat(2000)}\n`, "javascript");
both(`${"a".repeat(30000)} = "${"b".repeat(30000)}"`, "python");
both(`SELECT ${Array.from({ length: 3000 }, (_, i) => `c${i}`).join(", ")} FROM t;`, "sql");

// Unknown languages and aliases.
for (const language of ["nosuchlang", "JS", "Python", "py", "sh", "html", "c++", "h", "yml", "ts", "golang", "rs", "kt", "xhtml", "md", "plaintext", "text"]) {
	add([{ op: "highlight", code: "x = 1 # y", language, ignoreIllegals: true, theme: THEME }]);
	add([LOAD, { op: "highlight", code: "x = 1 # y", language, ignoreIllegals: true, theme: THEME }]);
}
add([{ op: "hljs", code: "x", language: "nosuchlang" }]);

// Language subsets for auto-detection.
const SUBSET_CODE = files("detect", "cpp")[0]!;
for (const subset of [[], ["python", "ruby"], ["JS", "nope", "bash"], ["arduino", "cpp", "c"], ["cpp", "arduino"], ["plaintext"]]) {
	add([{ op: "hljs", code: SUBSET_CODE, languageSubset: subset }]);
	add([LOAD, { op: "hljs", code: SUBSET_CODE, languageSubset: subset }]);
	add([LOAD, { op: "highlight", code: SUBSET_CODE, languageSubset: subset, theme: THEME }]);
}

// State across calls of one module: before and after loading, and repeated highlights.
const JSX = "const el = <div class=\"a\"><style>{`a{}`}</style></div>;";
add([{ op: "hljs", code: JSX, language: "javascript" }, LOAD, { op: "hljs", code: JSX, language: "javascript" }]);
add([{ op: "getHighlightLanguageCount" }, LOAD, { op: "getHighlightLanguageCount" }, LOAD, { op: "getHighlightLanguageCount" }]);
const PHP = files("detect", "php")[0]!;
add([LOAD, { op: "hljs", code: PHP, language: "php" }, { op: "hljs", code: PHP, language: "php" }, { op: "hljs", code: PHP }]);
const RUBY = files("markup", "ruby").join("\n");
add([{ op: "hljs", code: RUBY, language: "ruby" }, { op: "hljs", code: RUBY, language: "ruby", ignoreIllegals: true }, LOAD, { op: "hljs", code: RUBY, language: "ruby" }]);
for (const name of ["python", "PYTHON", "js", "html", "xml", "c-like", "htmlbars", "handlebars", "", "__proto__", "constructor", "hljs", "c++"]) {
	add([{ op: "supportsLanguage", name }, LOAD, { op: "supportsLanguage", name }]);
}

// renderHighlightedHtml on hand-written HTML.
const HTML = [
	"",
	"plain &amp; &lt;b&gt; &quot;q&quot; &#x27;a&#x27; &apos;",
	'<span class="hljs-keyword">if</span> <span class="hljs-string">"a\nb"</span>',
	'<span class="hljs-meta"><span class="hljs-meta-keyword">#include</span> <span class="hljs-meta-string">&lt;x&gt;</span></span>',
	"<span class='hljs-title other'>t</span><span class=\"other hljs-function\">f</span>",
	'<span class="hljs-">empty</span><span>bare</span><span\tclass="hljs-comment">tab</span>',
	'<spanx class="hljs-keyword">not a span</spanx><span class="hljs-keyword"',
	"</span></span>stray closes",
	"&#x1F600; &#128512; &#xD83D;&#xDE00; &#65;&#x42 &#; &#-1; &#x110000; &unknown; &ampx",
	'<span class="language-xml"><span class="hljs-tag">&lt;<span class="hljs-name">a</span>&gt;</span></span>',
	'<span class="hljs-title class_">C</span><span class="hljs-built_in.x">b</span><span class="hljs-meta-x.y">c</span>',
	"line1\n\nline3\n",
];
for (const html of HTML) {
	add([{ op: "renderHighlightedHtml", html }]);
	add([{ op: "renderHighlightedHtml", html, theme: THEME }]);
	add([{ op: "renderHighlightedHtml", html, theme: { keyword: ["[", "]"] } }]);
}

writeFileSync(new URL("../syntax-highlight-rs/inputs.jsonl", import.meta.url), `${out.join("\n")}\n`);
console.log(`${out.length} cases`);
