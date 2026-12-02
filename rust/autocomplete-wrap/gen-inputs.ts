// Writes rust/autocomplete-rs/inputs.jsonl: the cases `record --inputs` runs through wrap.ts. Rerun after editing:
// node rust/autocomplete-wrap/gen-inputs.ts
//
// 1. Path completion (natural and forced) over a real tree: relative, `./`, `../`, `~`, `~/`, absolute (`{ROOT}`),
//    hidden files, directories, symlinks (to dirs, files, broken, looping, unreadable), spaces, quotes, `=`, wrappers,
//    CJK names and punctuation, case-insensitive prefixes, missing dirs, files used as dirs, an unreadable dir.
// 2. Slash commands and their argument callbacks (sync, async, filtered, null, non-array, throwing).
// 3. `@` fuzzy search through the fake fd: scoped and unscoped queries, quoted, scripted output with noise, exit codes,
//    no fd, a missing or non-executable fd, aborts before and during a run.
// 4. Cursor positions inside lines, other lines, out of range; `applyCompletion` on every kind;
//    `shouldTriggerFileCompletion`.
// Paths that start with `~` but not `~/` are left out: the original resolves them against the process cwd.

import { writeFileSync } from "node:fs";
import { join } from "node:path";
import type { Command, Entry, FdReply, Op, Setup } from "./wrap.ts";

const out: string[] = [];
const seen = new Set<string>();
function add(setup: Setup, ops: Op[]): void {
	const line = JSON.stringify({ fn: "autocomplete", args: [setup, ops] });
	if (seen.has(line)) return;
	seen.add(line);
	out.push(line);
}

const tree: Entry[] = [
	"outside.txt",
	"proj/src/main.ts",
	"proj/src/main.test.ts",
	"proj/src/utils/helpers.ts",
	"proj/src/utils/format.ts",
	"proj/src/components/Button.tsx",
	"proj/src/.hidden.ts",
	"proj/README.md",
	"proj/package.json",
	"proj/.env",
	"proj/.github/workflows/ci.yml",
	"proj/my folder/file one.txt",
	"proj/my folder/sub dir/",
	"proj/it's.txt",
	'proj/say "hi".md',
	"proj/a=b.txt",
	"proj/docs/日本語.md",
	"proj/docs/guide.md",
	"proj/文档/说明.txt",
	"proj/(group)/page.tsx",
	"proj/app/[slug]/page.tsx",
	"proj/Zeta.txt",
	"proj/alpha.txt",
	"proj/Ärger.txt",
	"proj/éclair.md",
	"proj/eclair.md",
	"proj/_under.txt",
	"proj/-dash.txt",
	"proj/10.txt",
	"proj/9.txt",
	"proj/empty/",
	{ path: "proj/link-dir", link: "src" },
	{ path: "proj/link-file", link: "README.md" },
	{ path: "proj/link-abs", link: "{ROOT}/proj/docs" },
	{ path: "proj/broken", link: "missing-target" },
	{ path: "proj/loop", link: "loop" },
	"proj/locked/inner.txt",
	{ path: "proj/link-locked", link: "locked/inner.txt" },
	{ path: "proj/locked", mode: 0 },
	"home/notes.txt",
	"home/.config/pi/settings.json",
	"home/Documents/report.pdf",
	"home/my docs/x.txt",
];

const commands: Command[] = [
	{
		name: "model",
		description: "Select model",
		argumentHint: "<id>",
		args: {
			filter: true,
			items: [
				{ value: "claude-opus", label: "claude-opus", description: "Anthropic" },
				{ value: "claude-sonnet", label: "claude-sonnet" },
				{ value: "gpt-5", label: "gpt-5", description: "OpenAI" },
			],
		},
	},
	{ name: "settings", description: "Open settings" },
	{ name: "session", argumentHint: "<file>" },
	{ name: "skill:brave-search", description: "Web search" },
	{ name: "skill:commit" },
	{ value: "clear", label: "clear", description: "Clear the screen" },
	{ name: "export", description: "", argumentHint: "<path>" },
	{ name: "compact", args: { items: null } },
	{ name: "tree", args: { items: [], async: true } },
	{
		name: "login",
		args: { async: true, filter: true, items: [{ value: "anthropic", label: "anthropic" }, { value: "openai", label: "openai" }] },
	},
	{ name: "bad", args: { throws: "boom" } },
	{ name: "bad2", args: { throws: "async boom", async: true } },
	{ name: "obj", args: { items: { value: "x" } } },
	{ name: "日本", description: "CJK command" },
	{ name: "new", description: "New session", args: { items: [{ value: "{ROOT}/proj/x", label: "x" }] } },
	{ name: "s5", description: "digits" },
];

const base: Setup = { tree, cwd: "proj", home: "home", commands };
const gs = (lines: string[], line: number, col: number, force?: boolean, abort?: "before" | number): Op => ({
	op: "getSuggestions",
	lines,
	line,
	col,
	...(force !== undefined && { force }),
	...(abort !== undefined && { abort }),
});

// 1 + 2. Path prefixes and slash commands at the end of a line, natural and forced, plus the Tab check.
const texts = [
	"",
	" ",
	"s",
	"sr",
	"src",
	"src/",
	"src/u",
	"src/utils/",
	"src/utils/h",
	"src/m",
	"SRC/M",
	"src/.h",
	"./",
	"./s",
	"./src/",
	"../",
	"../h",
	"../home/",
	"~",
	"~/",
	"~/D",
	"~/Documents/",
	"~/.c",
	"~/.config/pi/",
	"~/my",
	".",
	".e",
	".github/",
	".github/workflows/c",
	"my",
	"my folder/",
	"my folder/f",
	'"my',
	'"my folder/',
	'"my folder/s',
	'"my folder/sub dir/',
	'say "my fo',
	"it",
	"say",
	"a=",
	"a=b",
	"key=src/",
	"日",
	"docs/",
	"docs/日",
	"文档/",
	"文档/说",
	"link-",
	"link-dir/",
	"link-abs/",
	"bro",
	"loop",
	"locked",
	"locked/",
	"empty/",
	"missing/",
	"missing/x",
	"README.md/",
	"README.md/x",
	"src/main.ts/",
	"Ä",
	"ä",
	"é",
	"e",
	"z",
	"Z",
	"1",
	"9",
	"_",
	"-",
	"(src/u",
	"(group)/p",
	"`src/m",
	"[sl",
	"app/[slug]/",
	"app/[slug]/p",
	"{src/",
	"<src/",
	"look at src/",
	"cat ./",
	"open ~/D",
	"x\tsrc/",
	"foo,src/",
	"看，src/",
	"文字：./",
	"（src/",
	"hello ",
	"hello　",
	"hello，",
	"hello",
	"cat {ROOT}/",
	"cat {ROOT}/proj/",
	"cat {ROOT}/proj/s",
	"cat {ROOT}/proj/src/ma",
	"cat {ROOT}/nope/",
	"cat {ROOT}/proj/my folder/",
	'cat "{ROOT}/proj/my',
	"/",
	"/m",
	"/mo",
	"/model",
	"/model ",
	"/model c",
	"/model claude-",
	"/model x",
	"/model a b",
	"/skill",
	"/brave",
	"/skill:b",
	"/sk co",
	"/s/m",
	"/xyz",
	"/clear",
	"/clear ",
	"/settings x",
	"/compact ",
	"/tree a",
	"/login an",
	"/login ",
	"/bad x",
	"/bad2 y",
	"/obj ",
	"  /mo",
	"/日",
	"/ms",
	"/5s",
	"/model\tc",
	"/export ",
	"/export src/",
	"/new ",
	"/MODEL",
	"text /mo",
	"/st",
	"/mdl",
	"//",
	"/ /",
	'see ("my fo',
	'(@"my fo',
	'x@"my fo',
	'x"my fo',
	'a "b" "c',
	"src/ma",
];
for (const t of texts) {
	add(base, [gs([t], 0, t.length)]);
	add(base, [gs([t], 0, t.length, true)]);
	add(base, [{ op: "shouldTriggerFileCompletion", lines: [t], line: 0, col: t.length }]);
}
// Forced only: these lines start with `/` once `{ROOT}` is expanded.
for (const t of ["{ROOT}/proj/s", "{ROOT}/", "{ROOT}/proj/docs/"]) add(base, [gs([t], 0, t.length, true)]);

// Other homes, base paths and trees.
add({ ...base, home: "nope" }, [gs(["~/"], 0, 2)]);
add({ ...base, home: "nope" }, [gs(["~"], 0, 1, true)]);
add({ ...base, home: "proj/README.md" }, [gs(["~/"], 0, 2)]);
add({ ...base, cwd: "" }, [gs(["proj/s"], 0, 6)]);
add({ ...base, cwd: "" }, [gs([""], 0, 0, true)]);
add({ ...base, cwd: "missing" }, [gs(["src/"], 0, 4)]);
add({ ...base, cwd: "missing" }, [gs(["../proj/"], 0, 8)]);
add({ ...base, cwd: "proj/README.md" }, [gs(["./"], 0, 2)]);
add({ tree: [] }, [gs([""], 0, 0, true)]);
add({ tree: [] }, [gs(["/x"], 0, 2)]);
add({ tree: ["a/", "A1/", "b", "B2", "c.d", "C/"] }, [gs([""], 0, 0, true)]);
add({ tree: ["résumé.txt", "resume.txt", "Resume.md", "résumé/", "日本/", "中文.txt", "한국어.txt", "emoji😀.txt", "~tilde", "#hash", "$dollar"] }, [
	gs([""], 0, 0, true),
	gs(["r"], 0, 1, true),
]);

add({ tree: ["../escape.txt"] }, [gs([""], 0, 0, true)]);
add({ tree: ["a/", "a/../../x/"] }, [gs([""], 0, 0, true)]);

// 4. Cursors inside lines and on other lines.
for (const [t, cols] of [
	["src/ma rest", [0, 1, 3, 4, 5, 6, 7, 11]],
	["see ./s and more", [4, 5, 6, 7, 8]],
	["/model cl now", [1, 3, 6, 7, 9, 13]],
	["@ma tail", [1, 3]],
	["日本 docs/日 終", [3, 8, 9, 10]],
	['"my folder/f" x', [1, 12, 13, 14]],
] as const) {
	for (const col of cols) {
		add(base, [gs([t], 0, col)]);
		add(base, [gs([t], 0, col, true)]);
		add(base, [{ op: "shouldTriggerFileCompletion", lines: [t], line: 0, col }]);
	}
}
for (const [lines, line, col] of [
	[["first", "src/"], 1, 4],
	[["src/", "second"], 0, 4],
	[["src/"], 1, 0],
	[["src/"], -1, 2],
	[["src/"], 0, 99],
	[["src/"], 0, -1],
	[["src/main"], 0, -4],
	[[], 0, 0],
] as [string[], number, number][]) {
	add(base, [gs(lines, line, col)]);
	add(base, [gs(lines, line, col, true)]);
	add(base, [{ op: "shouldTriggerFileCompletion", lines, line, col }]);
}

// 3. `@` fuzzy search. Two fd runs per query: the base directory (depth 1), then recursive.
const fdOut = (...outs: (string | FdReply)[]): FdReply[] => outs.map((o) => (typeof o === "string" ? { out: o } : o));
const atQueries = [
	"@",
	"@ma",
	"@main",
	"@MAIN",
	"@src/",
	"@src/ma",
	"@src/utils/",
	"@src/utils/h",
	'@"my fo',
	'@"my folder/',
	'@"my folder/f',
	"@~/",
	"@~/no",
	"@~/Documents/",
	"@{ROOT}/proj/",
	"@{ROOT}/proj/s",
	"@/",
	"@../",
	"@../h",
	"@nope/x",
	"@nope/x/",
	'(@"my fo',
	'x@"my fo',
	"@README.md/x",
	"@link-dir/",
	"@locked/",
	"see @ma",
	"(@src",
	"(@src/",
	"email@x",
	"@日本",
	"@docs/日",
	"@src\\ma",
	"@.git",
	"@.env",
	"@a.b",
	"@x+y",
	"@(group)",
	"文字，@ma",
	"@ma @src/",
];
const listings = [
	fdOut("src/\nREADME.md\n", "src/main.ts\nsrc/main.test.ts\nsrc/\nREADME.md\nsrc/utils/helpers.ts\n"),
	fdOut("", "main.ts\nutils/\nutils/helpers.ts\n"),
	fdOut(
		"src/main.ts\n\nsrc/\n",
		"\n  spaced name  \n./src/main.ts\n.git/\n.git/HEAD\nsub/.git/x\nsrc\\main.ts\nsrc/main.ts\r\ndocs/日本語.md\nmy folder/\nmy folder/file one.txt\n",
	),
	fdOut("README.md", "README.md\nREADME.md\n"),
];
for (const q of atQueries) {
	for (const fd of listings) add({ ...base, fd }, [gs([q], 0, q.length)]);
}
const many = Array.from({ length: 30 }, (_, i) => `dir${i % 3}/file${29 - i}.ts`).join("\n");
const atSetups: FdReply[][] = [
	[],
	fdOut("", many),
	fdOut(many, ""),
	fdOut({ out: "src/main.ts\n", code: 1 }, "src/main.ts\n"),
	fdOut("src/main.ts\n", { out: "src/main.ts\nREADME.md\n", code: 2 }),
	fdOut("\n\n", "   \n"),
	fdOut("a/\nb/\nab\nba\nAB\n", "a/ab\nb/ab/\nab/a\nc/d/ab\n"),
	fdOut("Ärger.txt\neclair.md\néclair.md\nZeta.txt\nalpha.txt\n", "deep/a/b/alpha.txt\n10.txt\n9.txt\n"),
	fdOut("x".repeat(70000) + "\n", "y\n"),
];
for (const q of ["@", "@a", "@ab", "@file", "@file1", "@e", "@x", "@y", "@src/"]) {
	for (const fd of atSetups) add({ ...base, fd }, [gs([q], 0, q.length)]);
}
for (const fd of [null, "missing", "noexec"] as const) {
	for (const q of ["@", "@ma", "@src/"]) add({ ...base, fd }, [gs([q], 0, q.length)]);
}
for (const abort of ["before", 0, 1, 5] as const) {
	for (const q of ["@", "@ma", "@src/"]) add({ ...base, fd: listings[0]! }, [gs([q], 0, q.length, undefined, abort)]);
	add(base, [gs(["/model c"], 0, 8, undefined, abort)]);
	add(base, [gs(["src/"], 0, 4, undefined, abort)]);
}
// Forced `@` and consecutive queries sharing the fd run count.
add({ ...base, fd: [...listings[0]!, ...listings[1]!] }, [gs(["@ma"], 0, 3, true), gs(["@src/"], 0, 5)]);
add({ ...base, fd: [...listings[0]!, ...listings[2]!] }, [gs(["@ma"], 0, 3), gs(["@ma"], 0, 3, undefined, 2)]);

// 4. applyCompletion on every kind, and the cursor after it.
type Apply = [string[], number, number, { value: string; label: string; description?: string }, string];
const it = (value: string, label: string) => ({ value, label });
const applies: Apply[] = [
	[["/mo"], 0, 3, it("model", "model"), "/mo"],
	[["/mo"], 0, 3, it("skill:brave-search", "skill:brave-search"), "/mo"],
	[["/mo rest"], 0, 3, it("model", "model"), "/mo"],
	[["  /mo"], 0, 5, it("model", "model"), "/mo"],
	[["/"], 0, 1, it("clear", "clear"), "/"],
	[["/日"], 0, 2, it("日本", "日本"), "/日"],
	[["/model cl"], 0, 9, it("claude-opus", "claude-opus"), "cl"],
	[["/model cl now"], 0, 9, it("claude-opus", "claude-opus"), "cl"],
	[["/model "], 0, 7, it("gpt-5", "gpt-5"), ""],
	[["/export src/"], 0, 12, it("src/utils/", "utils/"), "src/"],
	[["/export \"my fo"], 0, 14, it('"my folder/"', "my folder/"), '"my fo'],
	[["@ma"], 0, 3, it("@src/main.ts", "main.ts"), "@ma"],
	[["@sr"], 0, 3, it("@src/", "src/"), "@sr"],
	[["see @ma tail"], 0, 7, it("@src/main.ts", "main.ts"), "@ma"],
	[['@"my fo'], 0, 6, it('@"my folder/"', "my folder/"), '@"my fo'],
	[['@"my fo"'], 0, 6, it('@"my folder/"', "my folder/"), '@"my fo'],
	[['@"my folder/f"'], 0, 13, it('@"my folder/file one.txt"', "file one.txt"), '@"my folder/f'],
	[['@"my folder/f" x'], 0, 13, it('@"my folder/file one.txt"', "file one.txt"), '@"my folder/f'],
	[["@my"], 0, 3, it('@"my folder/"', "my folder/"), "@my"],
	[["src/ma"], 0, 6, it("src/main.ts", "main.ts"), "src/ma"],
	[["src/ma rest"], 0, 6, it("src/main.ts", "main.ts"), "src/ma"],
	[["src/u"], 0, 5, it("src/utils/", "utils/"), "src/u"],
	[["cat ./s"], 0, 7, it("./src/", "src/"), "./s"],
	[['"my fo'], 0, 6, it('"my folder/"', "my folder/"), '"my fo'],
	[['"my fo"'], 0, 6, it('"my folder/"', "my folder/"), '"my fo'],
	[['"my folder/f"'], 0, 12, it('"my folder/file one.txt"', "file one.txt"), '"my folder/f'],
	[["my"], 0, 2, it('"my folder/"', "my folder/"), "my"],
	[["~/D"], 0, 3, it("~/Documents/", "Documents/"), "~/D"],
	[["cat {ROOT}/proj/s"], 0, 17, it("{ROOT}/proj/src/", "src/"), "{ROOT}/proj/s"],
	[["cat {ROOT}/proj/s", "next"], 0, 17, it("{ROOT}/proj/src/", "src/"), "{ROOT}/proj/s"],
	[["first", "src/m"], 1, 5, it("src/main.ts", "main.ts"), "src/m"],
	[["hello "], 0, 6, it("README.md", "README.md"), ""],
	[["日本 docs/日"], 0, 8, it("docs/日本語.md", "日本語.md"), "docs/日"],
	[["src/ma"], 0, 6, it("src/main.ts", "main.ts"), "much longer prefix"],
	[["src/ma"], 2, 0, it("src/main.ts", "main.ts"), "src/ma"],
	[["src/ma"], 0, 99, it("src/main.ts", "main.ts"), "src/ma"],
	[["src/ma"], 0, 3, it("src/main.ts", "main.ts"), "src/ma"],
	[["a /b"], 0, 4, it("bin/", "bin/"), "/b"],
	[["/a/b"], 0, 4, it("/a/bin/", "bin/"), "/a/b"],
	[["x/y z"], 0, 5, it("zed", "zed"), "z"],
	[["dir/\"q"], 0, 6, it('"q"', "q"), '"q'],
];
for (const [lines, line, col, item, prefix] of applies) add(base, [{ op: "applyCompletion", lines, line, col, item, prefix }]);

writeFileSync(join(import.meta.dirname, "../autocomplete-rs/inputs.jsonl"), `${out.join("\n")}\n`);
console.log(`${out.length} cases`);
