// Converts highlight.js 10.7.3's grammars to data for `rust/syntax-highlight-rs` (ADR-016), as
// `syntax-highlight-rs/src/port/grammars.json`. Rerun after upgrading highlight.js:
//   node rust/syntax-highlight-wrap/convert.ts          # writes the file
//   node rust/syntax-highlight-wrap/convert.ts --check  # fails when the file is out of date
//
// The grammars are registered as the app registers them: `syntax-highlight.ts`'s 21 eager ones, then
// `highlight.js/lib/index.js` (a few grammars read what is registered, e.g. `c-like`'s aliases). Each language's raw
// mode tree (before highlight.js compiles it) becomes a table of objects, so shared modes, cycles and `self` keep their
// identity: an object is `[frozen, {key: value}]`, and a value is JSON, `{"$ref": n}` (object n of the table),
// `{"$re": source}` (a RegExp), `{"$u": 0}` (undefined) or `{"$fn": name}` (a JS callback, ported by hand in Rust).
// `compiled` holds, per language, a hash of highlight.js's own compiled mode tree, which the Rust compiler must
// reproduce (a test in the crate).

import { readFileSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { runInNewContext } from "node:vm";

const require = createRequire(import.meta.url);
const OUT = new URL("../syntax-highlight-rs/src/port/grammars.json", import.meta.url);
const HLJS = require.resolve("highlight.js/lib/core.js");

type Hljs = {
	listLanguages(): string[];
	getLanguage(name: string): Record<string, unknown> | undefined;
	highlight(code: string, options: { language: string }): unknown;
};

/** Callbacks by a fragment only they contain. */
const CALLBACKS: [string, string][] = [
	["shebang", "if (m.index !== 0) resp.ignoreMatch();"],
	["endSameAsBegin.begin", "resp.data._beginMatch = m[1];"],
	["endSameAsBegin.end", "if (resp.data._beginMatch !== m[1]) resp.ignoreMatch();"],
	["xml.isTrulyOpeningTag", "if (!hasClosingTag(match, { after: afterMatchIndex })) {"],
	["mathematica.systemSymbol", "if (!SYSTEM_SYMBOLS_SET.has(match[0])) response.ignoreMatch();"],
	["r.beforeMatch", 'if (mode.starts) throw new Error("beforeMatch cannot be used with starts");'],
];

function callbackName(fn: Function): string {
	const text = fn.toString();
	const names = CALLBACKS.filter(([, fragment]) => text.includes(fragment)).map(([name]) => name);
	if (names.length !== 1) throw new Error(`unknown callback: ${text}`);
	return names[0]!;
}

function serialize(root: object): unknown[] {
	const ids = new Map<object, number>();
	const table: unknown[] = [];
	const value = (v: unknown): unknown => {
		if (v === undefined) return { $u: 0 };
		if (v === null || typeof v !== "object") return typeof v === "function" ? { $fn: callbackName(v) } : v;
		if (v instanceof RegExp) return { $re: v.source };
		if (Array.isArray(v)) return v.map(value);
		return { $ref: object(v) };
	};
	const object = (o: object): number => {
		let id = ids.get(o);
		if (id !== undefined) return id;
		id = table.length;
		ids.set(o, id);
		table.push(null);
		const props: Record<string, unknown> = {};
		for (const key in o) {
			if (key !== "rawDefinition") props[key] = value((o as Record<string, unknown>)[key]);
		}
		table[id] = [Object.isFrozen(o) ? 1 : 0, props];
		return id;
	};
	object(root);
	return table;
}

/** A fresh highlight.js core, with the app's registration order; `all` adds `lib/index.js`. */
function freshHljs(all: boolean): Hljs {
	for (const key of Object.keys(require.cache)) if (key.includes("/highlight.js/lib/")) delete require.cache[key];
	const hljs = require("highlight.js/lib/core.js") as Hljs & { registerLanguage(n: string, f: unknown): void };
	const source = readFileSync(new URL("../../packages/coding-agent/src/utils/syntax-highlight.ts", import.meta.url), "utf8");
	const eager = /const eagerLanguages = \{([^}]*)\}/.exec(source)![1]!.split(",").map((s) => s.trim()).filter(Boolean);
	for (const name of eager) hljs.registerLanguage(name, require(`highlight.js/lib/languages/${name}.js`));
	if (all) require("highlight.js/lib/index.js");
	return hljs;
}

/** FNV-1a over UTF-16 code units, as hex. */
function fnv(text: string): string {
	let h = 0xcbf29ce484222325n;
	for (let i = 0; i < text.length; i++) h = BigInt.asUintN(64, (h ^ BigInt(text.charCodeAt(i))) * 0x100000001b3n);
	return h.toString(16);
}

/** highlight.js's compiled mode tree of `name`, one line per mode in depth-first order. */
function compiledDump(hljs: Hljs, name: string): string {
	hljs.highlight("", { language: name });
	const ids = new Map<object, number>();
	const lines: string[] = [];
	const src = (re: unknown) => (re instanceof RegExp ? re.source : "");
	const visit = (m: Record<string, any>): number => {
		if (ids.has(m)) return ids.get(m)!;
		const id = ids.size;
		ids.set(m, id);
		lines.push("");
		const contains = (m.contains as object[]).map((c) => visit(c as Record<string, any>));
		const starts = m.starts ? visit(m.starts) : -1;
		const keywords = m.keywords
			? Object.keys(m.keywords)
					.sort()
					.map((k) => `${k}:${m.keywords[k][0]}:${m.keywords[k][1]}`)
					.join(" ")
			: "";
		const flags = ["excludeBegin", "returnBegin", "excludeEnd", "returnEnd", "skip", "endsParent", "endsWithParent", "endSameAsBegin"]
			.filter((f) => m[f])
			.join(",");
		const rules = m.matcher.rules.map(([, o]: [unknown, { type: string; rule?: object }]) => (o.rule ? `${o.type}${ids.get(o.rule)}` : o.type));
		lines[id] = [
			id,
			m.className ?? "",
			m.relevance,
			src(m.beginRe),
			src(m.endRe),
			m.terminatorEnd ?? "",
			src(m.illegalRe),
			src(m.keywordPatternRe),
			keywords,
			flags,
			JSON.stringify(m.subLanguage ?? null),
			contains.join(","),
			starts,
			m.__beforeBegin ? "dot" : "",
			m["on:begin"] ? callbackName(m["on:begin"]) : "",
			m["on:end"] ? callbackName(m["on:end"]) : "",
			rules.join(","),
			m.matcher.getMatcher(0).matcherRe.source,
		].join("\t");
		return id;
	};
	visit(hljs.getLanguage(name)!);
	return lines.join("\n");
}

function convert(): string {
	const hljs = freshHljs(true);
	const eager = freshHljs(false).listLanguages();
	const names = hljs.listLanguages();
	const languages: Record<string, unknown> = {};
	for (const name of names) {
		const language = hljs.getLanguage(name)!;
		if (language.isCompiled) throw new Error(`${name} is compiled already`);
		languages[name] = serialize(language);
	}
	// The eager grammars before `lib/index.js` loads must be the same data as after.
	const before = freshHljs(false);
	for (const name of eager) {
		if (JSON.stringify(serialize(before.getLanguage(name)!)) !== JSON.stringify(languages[name])) throw new Error(`${name} changes on load`);
	}
	const compiled: Record<string, string> = {};
	const compiling = freshHljs(true);
	for (const name of names) compiled[name] = fnv(compiledDump(compiling, name));
	const mathematica = readFileSync(require.resolve("highlight.js/lib/languages/mathematica.js"), "utf8");
	const symbols = runInNewContext(`(${/const SYSTEM_SYMBOLS = (\[[^\]]*\]);/.exec(mathematica)![1]})`);
	const version = (require("highlight.js/package.json") as { version: string }).version;
	// Registration order of lib/index.js, which is also the order of the language list once it loaded.
	const order = [...readFileSync(require.resolve("highlight.js/lib/index.js"), "utf8").matchAll(/registerLanguage\('([^']+)'/g)].map((m) => m[1]);
	return `${JSON.stringify({ version, eager, order, systemSymbols: symbols, compiled, languages })}\n`;
}

if (process.argv[2] === "--dump") {
	process.stdout.write(`${compiledDump(freshHljs(true), process.argv[3]!)}\n`);
} else {
	const text = convert();
	if (process.argv[2] === "--check") {
		const current = readFileSync(OUT, "utf8");
		if (current !== text) {
			console.error(`${OUT.pathname} is out of date (highlight.js at ${HLJS}): run node rust/syntax-highlight-wrap/convert.ts`);
			process.exit(1);
		}
		console.log("grammars.json is up to date");
	} else {
		writeFileSync(OUT, text);
		console.log(`wrote ${OUT.pathname} (${text.length} bytes)`);
	}
}
