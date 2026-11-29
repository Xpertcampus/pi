// Plain-data entry point of `packages/coding-agent/src/utils/syntax-highlight.ts` and the highlight.js 10.7.3 it
// drives, for recording their Rust port (ADR-015, ADR-016). A scaffold: deleted at the lift.
//
// Each call starts from fresh module state: `syntax-highlight.ts`, highlight.js's `lib/core.js` and `lib/index.js`
// are loaded anew per call (a module hook maps them to a per-call URL; the grammar modules are shared, they keep no
// state), so only the 21 eager grammars are registered until a `loadAllHighlightLanguages` op. That op stands for
// `await loadAllHighlightLanguages()`: it requires the module the function imports (`highlight.js/lib/index.js`),
// synchronously, because a recorded call cannot wait. Themes are data: `{scope: [before, after]}` is
// `{scope: (s) => before + s + after}`.

import { readFileSync } from "node:fs";
import { createRequire, registerHooks } from "node:module";
import { fileURLToPath } from "node:url";
import { compileFunction } from "node:vm";
// Static imports name the sources this wrapper drives; each call runs fresh copies of them (below).
import * as syntaxHighlightModule from "../../packages/coding-agent/src/utils/syntax-highlight.ts";
// highlight.js's core runs from this byte-identical copy so the gate's size check counts the code the port follows (Q22).
import "./vendor/core.js";

const ROOT = new URL("../../", import.meta.url).href;
const FRESH = new URL("./.fresh/", import.meta.url).href;
const SOURCE = `${ROOT}packages/coding-agent/src/utils/syntax-highlight.ts`;
const HLJS = `${ROOT}node_modules/highlight.js/lib/`;
const require = createRequire(import.meta.url);
const VENDORED_CORE = readFileSync(new URL("./vendor/core.js", import.meta.url), "utf8");
if (VENDORED_CORE !== readFileSync(new URL(`${HLJS}core.js`), "utf8")) {
	throw new Error("rust/syntax-highlight-wrap/vendor/core.js differs from node_modules/highlight.js/lib/core.js: copy it again");
}

// highlight.js is CommonJS: per call, `core.js` and `index.js` run as fresh sloppy-mode CommonJS modules (as Node
// runs them), and the fresh `syntax-highlight.ts` imports them through ESM shims that hand out this call's instance.
const instances = new Map<string, unknown>();
function cjs(file: string, call: string): unknown {
	const key = `${call}/${file}`;
	if (!instances.has(key)) {
		const filename = fileURLToPath(HLJS + file);
		const module = { exports: {} as unknown };
		const real = createRequire(filename);
		const req = (id: string) => (id === "./core" ? cjs("core.js", call) : real(id));
		compileFunction(file === "core.js" ? VENDORED_CORE : readFileSync(filename, "utf8"), ["module", "exports", "require"], { filename })(module, module.exports, req);
		instances.set(key, module.exports);
	}
	return instances.get(key);
}
(globalThis as Record<symbol, unknown>)[Symbol.for("syntax-highlight-wrap")] = cjs;

registerHooks({
	resolve(specifier, context, next) {
		const marked = /^(.*)\?fresh=(\d+)$/.exec(specifier);
		const parent = context.parentURL?.startsWith(FRESH) ? context.parentURL.slice(FRESH.length) : undefined;
		const call = marked ? marked[2] : parent && /^\d+/.exec(parent)?.[0];
		const resolved = next(marked ? marked[1]! : specifier, { ...context, parentURL: parent ? SOURCE : context.parentURL });
		const fresh = resolved.url === SOURCE || resolved.url === `${HLJS}core.js` || resolved.url === `${HLJS}index.js`;
		return call && fresh ? { ...resolved, url: `${FRESH}${call}/${resolved.url.slice(ROOT.length)}` } : resolved;
	},
	load(url, context, next) {
		if (!url.startsWith(FRESH)) return next(url, context);
		const [, call, path] = /^(\d+)\/(.*)$/.exec(url.slice(FRESH.length))!;
		const file = new URL(ROOT + path!);
		if (file.href === SOURCE) return { format: "module-typescript", source: readFileSync(file), shortCircuit: true };
		const shim = `export default globalThis[Symbol.for("syntax-highlight-wrap")](${JSON.stringify(file.href.slice(HLJS.length))}, "${call}");`;
		return { format: "module", source: shim, shortCircuit: true };
	},
});
let calls = 0;

/** A formatter per scope, as data: `[before, after]` is `(s) => before + s + after`. */
export type Theme = Record<string, [string, string]>;

export type Op =
	| {
			readonly op: "highlight";
			readonly code: string;
			readonly language?: string;
			readonly ignoreIllegals?: boolean;
			readonly languageSubset?: string[];
			readonly theme?: Theme;
	  }
	/** highlight.js's own `highlight`/`highlightAuto` on the same instance: `[value, relevance, language, illegal,
	 * secondBest]`, `secondBest` being `[language, relevance]` of an auto-detection (else `null`). */
	| {
			readonly op: "hljs";
			readonly code: string;
			readonly language?: string;
			readonly ignoreIllegals?: boolean;
			readonly languageSubset?: string[];
	  }
	| { readonly op: "supportsLanguage"; readonly name: string }
	| { readonly op: "getHighlightLanguageCount" | "loadAllHighlightLanguages" }
	| { readonly op: "renderHighlightedHtml"; readonly html: string; readonly theme?: Theme };

function theme(t: Theme | undefined): syntaxHighlightModule.HighlightTheme | undefined {
	return t && Object.fromEntries(Object.entries(t).map(([scope, [before, after]]) => [scope, (s: string) => before + s + after]));
}

/** Runs `ops` against fresh module state; one result per op (`null` for `loadAllHighlightLanguages`). */
export function syntaxHighlight(ops: Op[]): unknown[] {
	calls += 1;
	const sh = require(`../../packages/coding-agent/src/utils/syntax-highlight.ts?fresh=${calls}`) as typeof syntaxHighlightModule;
	const results: unknown[] = [];
	try {
		for (const o of ops) {
			switch (o.op) {
				case "highlight":
					results.push(
						sh.highlight(o.code, { language: o.language, ignoreIllegals: o.ignoreIllegals, languageSubset: o.languageSubset, theme: theme(o.theme) }),
					);
					break;
				case "hljs": {
					type Result = { value: string; relevance: number; language?: string; illegal: boolean; second_best?: Result };
					const hljs = cjs("core.js", String(calls)) as {
						highlight(code: string, o: { language: string; ignoreIllegals?: boolean }): Result;
						highlightAuto(code: string, subset?: string[]): Result;
					};
					const r = o.language ? hljs.highlight(o.code, { language: o.language, ignoreIllegals: o.ignoreIllegals }) : hljs.highlightAuto(o.code, o.languageSubset);
					const second = r.second_best ? [r.second_best.language ?? null, r.second_best.relevance] : null;
					results.push([r.value, r.relevance, r.language ?? null, r.illegal, second]);
					break;
				}
				case "supportsLanguage":
					results.push(sh.supportsLanguage(o.name));
					break;
				case "getHighlightLanguageCount":
					results.push(sh.getHighlightLanguageCount());
					break;
				case "loadAllHighlightLanguages":
					cjs("index.js", String(calls));
					results.push(null);
					break;
				case "renderHighlightedHtml":
					results.push(sh.renderHighlightedHtml(o.html, theme(o.theme)));
					break;
			}
		}
	} finally {
		// The ESM cache keeps this call's modules alive: drop the grammars they hold.
		const hljs = cjs("core.js", String(calls)) as { listLanguages(): string[]; unregisterLanguage(name: string): void };
		for (const name of hljs.listLanguages()) hljs.unregisterLanguage(name);
		for (const key of instances.keys()) if (key.startsWith(`${calls}/`)) instances.delete(key);
	}
	return results;
}
