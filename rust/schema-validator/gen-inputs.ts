// Writes rust/schema-validator-rs/inputs.jsonl: the cases `record --inputs` runs through check.ts. Rerun after editing:
// node rust/schema-validator/gen-inputs.ts
//
// 1. Every (schema, data) pair of the vendored JSON-Schema-Test-Suite (drafts 2020-12 and 7), as conformance.test.ts
//    runs it, for check, errors and parse with coercion. Each case carries only the registered documents it needs
//    (the full registry is 200 KB): the smallest candidate set that gives the same results as the full one.
// 2. pi's tool schemas (createAllToolDefinitions) with valid, invalid and coercible arguments, for every function.

import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { createAllToolDefinitions } from "../../packages/coding-agent/src/core/tools/index.ts";
import { suiteFiles, suiteSchemas } from "../../packages/schema/test/suite.ts";
import { check, errors, type Options, parse } from "./check.ts";

const out: string[] = [];
const seen = new Set<string>();
function add(fn: string, args: unknown[]): void {
	const line = JSON.stringify({ fn, args });
	if (seen.has(line)) return;
	seen.add(line);
	out.push(line);
}

function outcome(f: () => unknown): string {
	try {
		return JSON.stringify(f());
	} catch (error) {
		return `throw ${String(error)}`;
	}
}

const all = suiteSchemas();
const uris = Object.keys(all);

/** The registered documents a schema names, by file name, and the ones those name, transitively. */
function named(schema: unknown): Record<string, unknown> {
	const picked: Record<string, unknown> = {};
	let text = JSON.stringify(schema);
	for (let changed = true; changed; ) {
		changed = false;
		for (const uri of uris) {
			const name = uri.replace(/^https?:\/\/[^/]+\//, "").replace(/\.json$/, "");
			if (picked[uri] === undefined && text.includes(name.split("/").pop() as string)) {
				picked[uri] = all[uri];
				text += JSON.stringify(all[uri]);
				changed = true;
			}
		}
	}
	return picked;
}

function results(schema: unknown, data: unknown[], options: Options): string {
	return data.map((d) => outcome(() => [check(schema, d, options), errors(schema, d, options)])).join("\n");
}

for (const file of suiteFiles()) {
	const formats = file.name.includes("/optional/format/");
	for (const group of file.groups) {
		const base: Options = formats ? { draft: file.draft, formats: true } : { draft: file.draft };
		const data = group.tests.map((t) => t.data);
		const full = results(group.schema, data, { ...base, schemas: all });
		const candidates: Options[] = [base, { ...base, schemas: named(group.schema) }, { ...base, schemas: all }];
		const options = candidates.find((o) => results(group.schema, data, o) === full) as Options;
		for (const test of group.tests) {
			add("check", [group.schema, test.data, options]);
			add("errors", [group.schema, test.data, options]);
			add("parse", [group.schema, test.data, { ...options, coerce: true }]);
		}
	}
}

// Tool arguments as models send them: valid, invalid, and loosely typed values the coercer converts.
const toolArgs: Record<string, unknown[]> = {
	read: [
		{ path: "a.ts" },
		{ path: "a.ts", offset: 10, limit: 20 },
		{ path: "a.ts", offset: "10", limit: "20" },
		{ path: "a.ts", offset: null },
		{ path: "a.ts", offset: "ten" },
		{ path: 5 },
		{ path: null },
		{ offset: 1 },
		{ path: "a.ts", extra: true },
		{ path: ["a.ts"] },
		{ path: "a.ts", limit: true },
		{ path: "a.ts", offset: " 3 " },
		{ path: "a.ts", offset: "1e3" },
		{ path: "a.ts", offset: "" },
		"a.ts",
		null,
		[],
	],
	bash: [
		{ command: "ls -la" },
		{ command: "sleep 1", timeout: 5 },
		{ command: "sleep 1", timeout: "5" },
		{ command: "sleep 1", timeout: "5.5" },
		{ command: "sleep 1", timeout: null },
		{ command: "sleep 1", timeout: "never" },
		{ command: 42 },
		{ command: true },
		{ command: ["ls", "-la"] },
		{ timeout: 5 },
		{},
	],
	edit: [
		{ path: "a.ts", edits: [{ oldText: "a", newText: "b" }] },
		{ path: "a.ts", edits: [{ oldText: "a", newText: "b" }, { oldText: "c", newText: "d" }] },
		{ path: "a.ts", edits: { oldText: "a", newText: "b" } },
		{ path: "a.ts", edits: [] },
		{ path: "a.ts", edits: [{ oldText: "a" }] },
		{ path: "a.ts", edits: [{ oldText: 1, newText: 2 }] },
		{ path: "a.ts", edits: [{ oldText: null, newText: "b" }] },
		{ path: "a.ts", edits: "a -> b" },
		{ path: "a.ts", edits: null },
		{ path: "a.ts" },
		{ edits: [{ oldText: "a", newText: "b" }] },
		{ path: "a.ts", edits: [{ oldText: "a", newText: "b", extra: 1 }] },
		{ path: "a.ts", edits: [null] },
	],
	write: [
		{ path: "a.ts", content: "x" },
		{ path: "a.ts", content: "" },
		{ path: "a.ts", content: 12 },
		{ path: "a.ts", content: null },
		{ path: "a.ts", content: false },
		{ path: "a.ts", content: { text: "x" } },
		{ path: "a.ts" },
		{ content: "x" },
		{ path: "ünï/cødé 🚀.ts", content: "✓\n" },
	],
	grep: [
		{ pattern: "foo" },
		{ pattern: "foo", path: "src", glob: "*.ts", ignoreCase: true, literal: false, context: 2, limit: 50 },
		{ pattern: "foo", ignoreCase: "true", literal: "false", context: "2", limit: "50" },
		{ pattern: "foo", ignoreCase: "yes" },
		{ pattern: "foo", ignoreCase: 1, literal: 0 },
		{ pattern: "foo", ignoreCase: null, context: null },
		{ pattern: "foo", context: "two" },
		{ pattern: 1 },
		{ pattern: null },
		{ path: "src" },
		{ pattern: "foo", ignoreCase: "TRUE" },
	],
	find: [
		{ pattern: "*.ts" },
		{ pattern: "src/**/*.ts", path: "src", limit: 10 },
		{ pattern: "*.ts", limit: "10" },
		{ pattern: "*.ts", limit: null },
		{ pattern: "*.ts", limit: [10] },
		{ pattern: ["*.ts"] },
		{ pattern: "*.ts", path: 3 },
	],
	ls: [{}, { path: "." }, { path: ".", limit: 5 }, { limit: "5" }, { path: null }, { limit: "lots" }, { path: [] }],
};

for (const [name, def] of Object.entries(createAllToolDefinitions(process.cwd()))) {
	const schema = (def as { parameters: unknown }).parameters;
	for (const value of toolArgs[name] ?? toolArgs.bash) {
		add("check", [schema, value]);
		add("errors", [schema, value]);
		add("parse", [schema, value, { coerce: true }]);
		add("parse", [schema, value]);
	}
}

// Compile options and failures the suite does not reach.
const refMissing = { $ref: "#/$defs/missing" };
for (const options of [undefined, { unresolvedRefs: "reject" }, { unresolvedRefs: "throw" }] as Options[]) {
	add("check", [refMissing, 1, options]);
	add("errors", [refMissing, 1, options]);
	add("parse", [{ type: "object", properties: { a: refMissing } }, { a: "1" }, { ...options, coerce: true }]);
	add("errors", [{ $ref: "http://example.com/none.json" }, 1, options]);
}
for (const schema of [5, "x", null, [], { properties: { a: 3 } }, { items: "no" }, { pattern: "(" }, { pattern: "\\c" }]) {
	add("check", [schema, "a"]);
	add("errors", [schema, "a"]);
	add("parse", [schema, "a", { coerce: true }]);
}

const path = join(import.meta.dirname, "..", "schema-validator-rs", "inputs.jsonl");
writeFileSync(path, `${out.join("\n")}\n`);
console.log(`wrote ${out.length} cases to ${path}`);
