// Writes tools.golden.json: the built-in tools of the TS original (packages/coding-agent/dist/core/tools)
// run on fixture directories, for tests/tools_golden.rs to compare the Rust port against.
//
// Regenerate (after `npm run build` in packages/coding-agent):
//   node rust/main-rs/tests/golden/gen.mjs
// grep cases need ripgrep: PI_GOLDEN_RG=<path to rg>, else rg on PATH, else Claude Code's
// bundled one (CLAUDE_CODE_EXECPATH, run as `exec -a rg`). find runs a fake fd that prints its
// arguments, so the port's fd arguments and output handling are compared without fd installed.

import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, "../../../..");
const dist = path.join(repo, "packages/coding-agent/dist/core/tools/index.js");
const { createAllTools } = await import(dist);
const { validateToolArguments } = await import("@earendil-works/pi-ai");

// ---------------------------------------------------------------------------------------------
// Fixtures: lists of entries, built the same way by tools_golden.rs.
// {path, text} | {path, base64} | {path, repeat, count} | {path, dir: true} | {path, symlink}
// | {path, mode}. "{{ROOT}}" in text is the fixture root.
// ---------------------------------------------------------------------------------------------

const PNG_1x1 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";
const GIF_1x1 = "R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7";
const WEBP_LOSSY = "UklGRiIAAABXRUJQVlA4IBYAAAAwAQCdASoBAAEADsD+JaQAA3AAAAAA";
const WEBP_LOSSLESS = "UklGRhoAAABXRUJQVlA4TA0AAAAvAAAAEAcQERGIiP4HAA==";

function jpegBase64() {
	const dir = fs.mkdtempSync(path.join(os.tmpdir(), "pi-golden-jpeg-"));
	try {
		fs.writeFileSync(path.join(dir, "a.png"), Buffer.from(PNG_1x1, "base64"));
		execFileSync("sips", ["-s", "format", "jpeg", path.join(dir, "a.png"), "--out", path.join(dir, "a.jpg")], {
			stdio: "ignore",
		});
		return fs.readFileSync(path.join(dir, "a.jpg")).toString("base64");
	} finally {
		fs.rmSync(dir, { recursive: true, force: true });
	}
}

function bigPngHeader() {
	const b = Buffer.alloc(64);
	Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]).copy(b, 0);
	b.writeUInt32BE(13, 8);
	b.write("IHDR", 12, "ascii");
	b.writeUInt32BE(3000, 16);
	b.writeUInt32BE(10, 20);
	b.writeUInt32BE(0, 33);
	b.write("IDAT", 37, "ascii");
	return b.toString("base64");
}

function bmp() {
	const b = Buffer.alloc(58);
	b.write("BM", 0, "ascii");
	b.writeUInt32LE(58, 2);
	b.writeUInt32LE(54, 10);
	b.writeUInt32LE(40, 14);
	b.writeInt32LE(1, 18);
	b.writeInt32LE(1, 22);
	b.writeUInt16LE(1, 26);
	b.writeUInt16LE(24, 28);
	return b.toString("base64");
}

const lines = (n, f) => Array.from({ length: n }, (_, i) => f(i + 1)).join("\n");

const basic = [
	{ path: "a.txt", text: "hello world\n" },
	{ path: "notes.md", text: "# Notes\n\nSome notes here.\nhello again\n" },
	{ path: "src/main.ts", text: 'export const x = 1;\nconsole.log("hello");\n' },
	{ path: "src/util.ts", text: "export function util() {\n\treturn 42;\n}\n" },
	{ path: "src/deep/inner.ts", text: "// inner\nconst hello = 'HELLO';\n" },
	{ path: "unicode.txt", text: "héllo wörld\n日本語のテキスト\nemoji 👍🏽 here\nΣίσυφος\n" },
	{ path: "empty.txt", text: "" },
	{ path: "nonl.txt", text: "line1\nline2" },
	{ path: "crlf.txt", text: "one\r\ntwo\r\nthree\r\n" },
	{ path: "bom.txt", text: "﻿bom first\nsecond\n" },
	{ path: "binary.bin", base64: Buffer.from([0, 1, 2, 0xff, 0xfe, 10, 0x80, 65, 66, 10]).toString("base64") },
	{ path: "invalid-utf8.txt", base64: Buffer.from([0x61, 0xe2, 0x82, 0x0a, 0x62, 0xc3, 0x0a]).toString("base64") },
	{ path: ".hidden", text: "secret\n" },
	{ path: "emptydir", dir: true },
	{ path: "Capture d\u2019ecran.txt", text: "curly\n" },
	{ path: "Shot 1.2\u202FPM.txt", text: "ampm\n" },
	{ path: "a b.txt", text: "spaced\n" },
	{ path: "link.txt", symlink: "a.txt" },
	{ path: "dangling", symlink: "nothing-here" },
];

const big = [
	{ path: "lines3000.txt", text: `${lines(3000, (i) => `line ${i}`)}\n` },
	{ path: "wide.txt", text: `${lines(1000, (i) => `${String(i).padStart(4, "0")} ${"x".repeat(95)}`)}\n` },
	{ path: "longline.txt", text: `${"y".repeat(60000)}\nshort\n` },
	{ path: "second-long.txt", text: `short\n${"z".repeat(60000)}\n` },
	{ path: "multibyte-wide.txt", text: `${lines(800, (i) => `${i} ${"é".repeat(40)}`)}\n` },
	{ path: "exact2000.txt", text: `${lines(2000, (i) => `l${i}`)}\n` },
	{ path: "exact2000-nonl.txt", text: lines(2001, (i) => `l${i}`) },
];

const images = [
	{ path: "img/one.png", base64: PNG_1x1 },
	{ path: "img/one.gif", base64: GIF_1x1 },
	{ path: "img/lossy.webp", base64: WEBP_LOSSY },
	{ path: "img/lossless.webp", base64: WEBP_LOSSLESS },
	{ path: "img/one.jpg", base64: jpegBase64() },
	{ path: "img/not-really.png", text: "just text pretending\n" },
	{ path: "img/huge.png", base64: bigPngHeader() },
	{ path: "img/pic.bmp", base64: bmp() },
];

const editFiles = [
	{ path: "e.txt", text: "alpha\nbeta\ngamma\ndelta\nepsilon\n" },
	{ path: "dup.txt", text: "same\nother\nsame\n" },
	{ path: "crlf.txt", text: "first\r\nsecond\r\nthird\r\n" },
	{ path: "mixed.txt", text: "a\r\nb\nc\r\nd" },
	{ path: "cr.txt", text: "mac\rclassic\rline\r" },
	{ path: "bom.txt", text: "﻿key = 1\nother = 2\n" },
	{ path: "smart.txt", text: "He said “hello” and ‘bye’ — then left.   \nNext line here\n" },
	{ path: "trailing.txt", text: "value = 1    \nkeep = 2\t\n" },
	{ path: "unicode.txt", text: "café 日本 👍\nzweite Zeile\n" },
	{ path: "nonl.txt", text: "no newline at end" },
	{ path: "long.txt", text: `${lines(200, (i) => `row ${i}`)}\n` },
	{ path: "ro.txt", text: "read only\n", mode: 0o444 },
	{ path: "sub", dir: true },
	{ path: "fuzzy-crlf.txt", text: "say \u201Chi\u201D   \r\nnext\r\nlast\r\n" },
	{ path: "fuzzy-dup.txt", text: "x \u201Cq\u201D\nx \"q\"\n" },
	{ path: "ligature.txt", text: "the \uFB01le name\nother\n" },
];

const grepFiles = [
	...basic,
	{ path: ".gitignore", text: "ignored.txt\nbuild/\n" },
	{ path: "ignored.txt", text: "hello ignored\n" },
	{ path: "build/out.js", text: "hello build\n" },
	{ path: ".git/HEAD", text: "ref: refs/heads/main\n" },
	{ path: "ctx.txt", text: `${lines(12, (i) => (i % 4 === 0 ? `match ${i}` : `ctx ${i}`))}\n` },
	{ path: "many.txt", text: `${lines(150, (i) => `hit ${i}`)}\n` },
	{ path: "longmatch.txt", text: `hello ${"w".repeat(700)}\nhello 😀${"😀".repeat(300)}\n` },
	{ path: "cr-inside.txt", text: "hello\rworld\r\nhello crlf\r\n" },
	{ path: "regex.txt", text: "foo.bar\nfooxbar\na+b\n" },
	{ path: "Upper.txt", text: "HELLO upper\n" },
	{ path: "latin1.txt", base64: Buffer.from([0x68, 0x65, 0x6c, 0x6c, 0x6f, 0x20, 0xe9, 0x0a]).toString("base64") },
	{ path: "bigout.txt", text: `${lines(100, (i) => `needle ${String(i).padStart(3, "0")} ${"q".repeat(600)}`)}\n` },
];

const lsFiles = [
	{ path: "b.txt", text: "b" },
	{ path: "a.txt", text: "a" },
	{ path: "Zeta.md", text: "" },
	{ path: "alpha", dir: true },
	{ path: ".dotfile", text: "" },
	{ path: "_under", text: "" },
	{ path: "-dash", text: "" },
	{ path: "10.txt", text: "" },
	{ path: "9.txt", text: "" },
	{ path: "a b.txt", text: "" },
	{ path: "a-b.txt", text: "" },
	{ path: "a_b.txt", text: "" },
	{ path: "a.b.txt", text: "" },
	{ path: "ab.txt", text: "" },
	{ path: "éclair", text: "" },
	{ path: "eclair2", text: "" },
	{ path: "~tilde", text: "" },
	{ path: "link-to-alpha", symlink: "alpha" },
	{ path: "broken-link", symlink: "does-not-exist" },
	{ path: "alpha/inside.txt", text: "" },
];

const manyFiles = Array.from({ length: 30 }, (_, i) => ({ path: `f${String(i).padStart(2, "0")}.txt`, text: "" }));
const longNames = Array.from({ length: 600 }, (_, i) => ({ path: `${"n".repeat(100)}${String(i).padStart(4, "0")}`, text: "" }));

const fakeFd = [
	...basic,
	{ path: "fd-output.txt", text: "{{ROOT}}/src/main.ts\n{{ROOT}}/src/util.ts\n{{ROOT}}/src/deep/\n\n  {{ROOT}}/spaced.ts  \r\nrelative/path.ts\n" },
];
const fakeFdMany = [
	{ path: "fd-output.txt", text: `${lines(1001, (i) => `{{ROOT}}/r${i}.ts`)}\n` },
];
const fakeFdBig = [
	{ path: "fd-quiet.txt", text: "" },
	{ path: "fd-output.txt", text: `${lines(600, (i) => `{{ROOT}}/${"d".repeat(120)}${i}.ts`)}\n` },
];
const fakeFdFail = [
	{ path: "fd-exit.txt", text: "1" },
	{ path: "fd-stderr.txt", text: "[fd error]: bad glob\n" },
];
const fakeFdFailSilent = [{ path: "fd-exit.txt", text: "2" }];
const fakeFdEmpty = [{ path: "fd-output.txt", text: "" }];
const gitRepo = [...fakeFd, { path: ".git", dir: true }, { path: "nested/x.ts", text: "" }];

const fixtures = {
	basic,
	big,
	images,
	edit: editFiles,
	grep: grepFiles,
	ls: lsFiles,
	many: manyFiles,
	longNames,
	fakeFd,
	fakeFdMany,
	fakeFdBig,
	fakeFdFail,
	fakeFdFailSilent,
	fakeFdEmpty,
	gitRepo,
	none: [],
};

// The arguments go to stdout, or to stderr when the fixture makes fd fail, or nowhere with
// fd-quiet.txt (where byte counts are compared: root paths differ in length between runs).
const FAKE_FD = `#!/bin/bash
out=1; [ -f "{{ROOT}}/fd-exit.txt" ] && out=2
[ -f "{{ROOT}}/fd-quiet.txt" ] || { printf 'ARGS'; for a in "$@"; do printf ' [%s]' "$a"; done; printf '\\n'; } >&$out
cat "{{ROOT}}/fd-output.txt" 2>/dev/null
cat "{{ROOT}}/fd-stderr.txt" >&2 2>/dev/null
exit "$(cat "{{ROOT}}/fd-exit.txt" 2>/dev/null || echo 0)"
`;

function findRg() {
	if (process.env.PI_GOLDEN_RG) return process.env.PI_GOLDEN_RG;
	for (const dir of (process.env.PATH ?? "").split(":")) {
		if (dir && fs.existsSync(path.join(dir, "rg"))) return path.join(dir, "rg");
	}
	return process.env.CLAUDE_CODE_EXECPATH;
}
// One thread, so rg lists files in the same order for the TS and the Rust run.
const RG_SCRIPT = '#!/bin/bash\nexec -a rg "{{RG}}" -j1 "$@"\n';

// ---------------------------------------------------------------------------------------------
// Cases. options: cwd (relative to root), bin ({name: script}), offline, path (PATH override),
// autoResize, modelWithoutImages, commandPrefix, shellPath, session, after (files to capture),
// unsupported (the port must refuse it; the TS result is not compared), updates (capture onUpdate).
// ---------------------------------------------------------------------------------------------

const cases = [];
const add = (name, tool, args, fixture, options = {}) => cases.push({ name, tool, args, fixture, options });

// Unknown tools and argument validation.
add("unknown-tool", "nosuchtool", {}, "basic");
add("powershell", "powershell", { command: "x" }, "basic", { unsupported: true });
add("read-bad-args", "read", { nopath: 1 }, "basic");
add("read-no-args", "read", {}, "basic");
add("read-path-array", "read", { path: ["a.txt"] }, "basic");
add("read-path-object", "read", { path: { x: 1 }, offset: [1] }, "basic");
add("read-offset-string", "read", { path: "notes.md", offset: "2", limit: "1" }, "basic");
add("read-offset-bad-string", "read", { path: "a.txt", offset: "two" }, "basic");
add("read-offset-null", "read", { path: "a.txt", offset: null, limit: null }, "basic");
add("read-path-null", "read", { path: null }, "basic");
add("read-path-number", "read", { path: 3 }, "basic");
add("read-offset-bool", "read", { path: "notes.md", offset: true }, "basic");
add("read-offset-hex", "read", { path: "big/../lines3000.txt", offset: "0x10", limit: 2 }, "big");
add("read-limit-float-args", "read", { path: "a.txt", limit: 1.5, extra: { nested: [1, 2.5, "x"] } }, "basic");
add("bash-bad-args", "bash", { command: 5, timeout: "soon" }, "basic");
add("edit-bad-args", "edit", { path: "e.txt", edits: "not json" }, "edit");
add("edit-bad-edit-item", "edit", { path: "e.txt", edits: [{ oldText: "alpha" }, 3] }, "edit");
add("edit-no-args", "edit", {}, "edit");
add("grep-bad-args", "grep", { pattern: "x", ignoreCase: "maybe", context: "2" }, "grep");
add("ls-bad-limit", "ls", { limit: [] }, "ls");
add("write-missing-content", "write", { path: "x.txt" }, "basic");

// read
add("read-basic", "read", { path: "a.txt" }, "basic");
add("read-abs", "read", { path: "{{ROOT}}/notes.md" }, "basic");
add("read-at-prefix", "read", { path: "@src/main.ts" }, "basic");
add("read-missing", "read", { path: "missing.txt" }, "basic");
add("read-missing-dir", "read", { path: "nodir/missing.txt" }, "basic");
add("read-dir", "read", { path: "src" }, "basic");
add("read-unicode", "read", { path: "unicode.txt" }, "basic");
add("read-unicode-offset", "read", { path: "unicode.txt", offset: 2, limit: 2 }, "basic");
add("read-empty", "read", { path: "empty.txt" }, "basic");
add("read-empty-offset", "read", { path: "empty.txt", offset: 2 }, "basic");
add("read-nonl", "read", { path: "nonl.txt" }, "basic");
add("read-crlf", "read", { path: "crlf.txt" }, "basic");
add("read-bom", "read", { path: "bom.txt" }, "basic");
add("read-binary", "read", { path: "binary.bin" }, "basic");
add("read-invalid-utf8", "read", { path: "invalid-utf8.txt" }, "basic");
add("read-hidden", "read", { path: ".hidden" }, "basic");
add("read-offset", "read", { path: "notes.md", offset: 2 }, "basic");
add("read-offset-limit", "read", { path: "notes.md", offset: 2, limit: 2 }, "basic");
add("read-offset-zero", "read", { path: "notes.md", offset: 0, limit: 1 }, "basic");
add("read-offset-negative", "read", { path: "notes.md", offset: -3, limit: 2 }, "basic");
add("read-offset-beyond", "read", { path: "notes.md", offset: 99 }, "basic");
add("read-offset-at-end", "read", { path: "notes.md", offset: 6 }, "basic");
add("read-offset-last", "read", { path: "notes.md", offset: 5 }, "basic");
add("read-offset-fraction", "read", { path: "notes.md", offset: 2.5, limit: 2 }, "basic");
add("read-limit-zero", "read", { path: "notes.md", limit: 0 }, "basic");
add("read-limit-negative", "read", { path: "notes.md", limit: -1 }, "basic");
add("read-limit-negative-big", "read", { path: "notes.md", offset: 2, limit: -10 }, "basic");
add("read-limit-fraction", "read", { path: "notes.md", limit: 2.7 }, "basic");
add("read-limit-exact", "read", { path: "notes.md", limit: 5 }, "basic");
add("read-limit-over", "read", { path: "notes.md", limit: 50 }, "basic");
add("read-tilde-missing", "read", { path: "~/definitely-missing-pi-golden-file.txt" }, "basic");
add("read-cwd-sub", "read", { path: "main.ts" }, "basic", { cwd: "src" });
add("read-parent", "read", { path: "../a.txt" }, "basic", { cwd: "src" });
add("read-lines3000", "read", { path: "lines3000.txt" }, "big");
add("read-lines3000-offset", "read", { path: "lines3000.txt", offset: 2500 }, "big");
add("read-lines3000-offset-limit", "read", { path: "lines3000.txt", offset: 10, limit: 2500 }, "big");
add("read-wide", "read", { path: "wide.txt" }, "big");
add("read-wide-offset", "read", { path: "wide.txt", offset: 600, limit: 10 }, "big");
add("read-longline", "read", { path: "longline.txt" }, "big");
add("read-longline-offset2", "read", { path: "longline.txt", offset: 2 }, "big");
add("read-second-long", "read", { path: "second-long.txt" }, "big");
add("read-second-long-offset", "read", { path: "second-long.txt", offset: 2 }, "big");
add("read-multibyte-wide", "read", { path: "multibyte-wide.txt" }, "big");
add("read-exact2000", "read", { path: "exact2000.txt" }, "big");
add("read-exact2000-nonl", "read", { path: "exact2000-nonl.txt" }, "big");
add("read-exact2000-limit", "read", { path: "exact2000.txt", limit: 2000 }, "big");
add("read-wide-fraction", "read", { path: "wide.txt", offset: 1.5 }, "big");
add("read-longline-fraction", "read", { path: "longline.txt", offset: 0.5 }, "big");
add("read-png", "read", { path: "img/one.png" }, "images");
add("read-gif", "read", { path: "img/one.gif" }, "images");
add("read-webp-lossy", "read", { path: "img/lossy.webp" }, "images");
add("read-webp-lossless", "read", { path: "img/lossless.webp" }, "images");
add("read-jpg", "read", { path: "img/one.jpg" }, "images");
add("read-png-noresize", "read", { path: "img/one.png" }, "images", { autoResize: false });
add("read-png-model-text", "read", { path: "img/one.png" }, "images", { modelWithoutImages: "text-only-model" });
add("read-fake-png", "read", { path: "img/not-really.png" }, "images");
add("read-huge-png", "read", { path: "img/huge.png" }, "images", { unsupported: true });
add("read-bmp", "read", { path: "img/pic.bmp" }, "images", { unsupported: true });
add("read-curly", "read", { path: "Capture d'ecran.txt" }, "basic");
add("read-ampm", "read", { path: "Shot 1.2 PM.txt" }, "basic");
add("read-nbsp-path", "read", { path: "a\u00A0b.txt" }, "basic");
add("read-symlink", "read", { path: "link.txt" }, "basic");
add("read-dangling", "read", { path: "dangling" }, "basic");
add("read-file-url", "read", { path: "file://{{ROOT}}/a.txt" }, "basic");
add("read-file-url-host", "read", { path: "file://host/a.txt" }, "basic");
add("read-noperm", "read", { path: "ro.txt" }, "edit", { chmod: { "ro.txt": 0 } });

// bash
add("bash-echo", "bash", { command: "echo hello" }, "basic");
add("bash-exit-stderr", "bash", { command: "echo out; echo err >&2; exit 3" }, "basic");
add("bash-no-output", "bash", { command: "true" }, "basic");
add("bash-no-output-fail", "bash", { command: "exit 7" }, "basic");
add("bash-cwd", "bash", { command: "pwd; ls" }, "basic", { cwd: "src" });
add("bash-unicode", "bash", { command: "printf 'héllo 👍\\nlast'" }, "basic");
add("bash-invalid-utf8", "bash", { command: "printf 'a\\xff\\xfeb\\n\\xe2\\x82'" }, "basic");
add("bash-bom", "bash", { command: "printf '\\xef\\xbb\\xbfbom\\n'" }, "basic");
add("bash-signal", "bash", { command: "kill -TERM $$" }, "basic");
add("bash-lines", "bash", { command: "seq 1 3000" }, "basic");
add("bash-lines-fail", "bash", { command: "seq 1 2500; exit 2" }, "basic");
add("bash-bytes", "bash", { command: "for i in $(seq 1 700); do printf 'row %04d %0100d\\n' $i 0; done" }, "basic");
add("bash-longline", "bash", { command: "head -c 60000 /dev/zero | tr '\\0' 'a'; echo" }, "basic");
add("bash-longline-blank", "bash", { command: "head -c 60000 /dev/zero | tr '\\0' 'b'; printf '\\n\\n\\n'" }, "basic");
add("bash-huge", "bash", { command: "head -c 1200000 /dev/zero | tr '\\0' 'c' | fold -w 99" }, "basic");
add("bash-timeout", "bash", { command: "echo before; sleep 5; echo after", timeout: 0.5 }, "basic");
add("bash-timeout-invalid", "bash", { command: "echo x", timeout: 0 }, "basic");
add("bash-timeout-negative", "bash", { command: "echo x", timeout: -1 }, "basic");
add("bash-timeout-huge", "bash", { command: "echo x", timeout: 3000000 }, "basic");
add("bash-timeout-ok", "bash", { command: "echo quick", timeout: 10 }, "basic");
add("bash-background", "bash", { command: "(sleep 2; echo late) & echo early" }, "basic");
add("bash-path", "bash", { command: 'echo "$PATH" | cut -d: -f1' }, "basic");
add("bash-pi-env", "bash", { command: "env | grep '^PI_' | grep -v PI_CODING_AGENT_DIR | sort" }, "basic", {
	session: { sessionId: "sess-1", sessionFile: "/tmp/sess.jsonl", provider: "fake", model: "fake-1", thinkingLevel: "high" },
});
add("bash-pi-env-none", "bash", { command: "env | grep '^PI_' | grep -v PI_CODING_AGENT_DIR | sort; echo done" }, "basic");
add("bash-prefix", "bash", { command: "echo $GREETING" }, "basic", { commandPrefix: "GREETING=hi-from-prefix" });
add("bash-shell-missing", "bash", { command: "echo x" }, "basic", { shellPath: "/no/such/shell" });
add("bash-shell-sh", "bash", { command: "echo $0" }, "basic", { shellPath: "/bin/sh" });
add("bash-cwd-missing", "bash", { command: "echo x" }, "basic", { cwd: "gone" });
add("bash-cr", "bash", { command: "printf 'a\\r\\nb\\r'" }, "basic");
add("bash-stdin", "bash", { command: "cat; echo eof" }, "basic");
add("bash-updates", "bash", { command: "echo one" }, "basic", { updates: true });
add("bash-updates-none", "bash", { command: "true" }, "basic", { updates: true });

// edit
const e = (oldText, newText) => ({ oldText, newText });
add("edit-basic", "edit", { path: "e.txt", edits: [e("beta", "BETA")] }, "edit", { after: ["e.txt"] });
add("edit-multi", "edit", { path: "e.txt", edits: [e("delta", "D"), e("alpha\n", "")] }, "edit", { after: ["e.txt"] });
add("edit-multiline", "edit", { path: "e.txt", edits: [e("beta\ngamma", "b\ng\nnew")] }, "edit", { after: ["e.txt"] });
add("edit-nomatch", "edit", { path: "e.txt", edits: [e("absent", "x")] }, "edit");
add("edit-nomatch-multi", "edit", { path: "e.txt", edits: [e("alpha", "a"), e("absent", "x")] }, "edit");
add("edit-duplicate", "edit", { path: "dup.txt", edits: [e("same", "x")] }, "edit");
add("edit-duplicate-multi", "edit", { path: "dup.txt", edits: [e("other", "o"), e("same", "x")] }, "edit");
add("edit-overlap", "edit", { path: "e.txt", edits: [e("beta\ngamma", "x"), e("gamma\ndelta", "y")] }, "edit");
add("edit-empty-old", "edit", { path: "e.txt", edits: [e("", "x")] }, "edit");
add("edit-empty-old-multi", "edit", { path: "e.txt", edits: [e("alpha", "a"), e("", "x")] }, "edit");
add("edit-nochange", "edit", { path: "e.txt", edits: [e("beta", "beta")] }, "edit");
add("edit-nochange-multi", "edit", { path: "e.txt", edits: [e("beta", "beta"), e("gamma", "gamma")] }, "edit");
add("edit-empty-edits", "edit", { path: "e.txt", edits: [] }, "edit");
add("edit-missing-file", "edit", { path: "nope.txt", edits: [e("a", "b")] }, "edit");
add("edit-dir", "edit", { path: "sub", edits: [e("a", "b")] }, "edit");
add("edit-readonly", "edit", { path: "ro.txt", edits: [e("read", "write")] }, "edit");
add("edit-crlf", "edit", { path: "crlf.txt", edits: [e("second\nthird", "2nd\nmiddle\n3rd")] }, "edit", { after: ["crlf.txt"] });
add("edit-crlf-oldtext-crlf", "edit", { path: "crlf.txt", edits: [e("first\r\nsecond", "1\r\n2")] }, "edit", { after: ["crlf.txt"] });
add("edit-mixed", "edit", { path: "mixed.txt", edits: [e("b\nc", "B\nC")] }, "edit", { after: ["mixed.txt"] });
add("edit-mixed-end", "edit", { path: "mixed.txt", edits: [e("d", "D\nE")] }, "edit", { after: ["mixed.txt"] });
add("edit-cr", "edit", { path: "cr.txt", edits: [e("classic", "new\nline")] }, "edit", { after: ["cr.txt"] });
add("edit-bom", "edit", { path: "bom.txt", edits: [e("key = 1", "key = 10")] }, "edit", { after: ["bom.txt"] });
add("edit-smart-quotes", "edit", { path: "smart.txt", edits: [e('He said "hello" and \'bye\' - then left.', "Replaced.")] }, "edit", { after: ["smart.txt"] });
add("edit-nbsp", "edit", { path: "smart.txt", edits: [e("Next line here", "Next line there")] }, "edit", { after: ["smart.txt"] });
add("edit-trailing-ws", "edit", { path: "trailing.txt", edits: [e("value = 1\nkeep = 2", "value = 2\nkeep = 3")] }, "edit", { after: ["trailing.txt"] });
add("edit-fuzzy-and-exact", "edit", { path: "smart.txt", edits: [e("Next line here", "N"), e("He said", "She said")] }, "edit", { after: ["smart.txt"] });
add("edit-unicode", "edit", { path: "unicode.txt", edits: [e("日本", "Japan"), e("zweite", "second")] }, "edit", { after: ["unicode.txt"] });
add("edit-emoji", "edit", { path: "unicode.txt", edits: [e("👍", "👎🏽")] }, "edit", { after: ["unicode.txt"] });
add("edit-nonl", "edit", { path: "nonl.txt", edits: [e("at end", "at the end\nplus")] }, "edit", { after: ["nonl.txt"] });
add("edit-nonl-delete-all", "edit", { path: "nonl.txt", edits: [e("no newline at end", "")] }, "edit", { after: ["nonl.txt"] });
add("edit-long-distant", "edit", { path: "long.txt", edits: [e("row 5\n", "row five\n"), e("row 150\n", "row 150\nrow 150b\n"), e("row 199\n", "")] }, "edit", { after: ["long.txt"] });
add("edit-long-near", "edit", { path: "long.txt", edits: [e("row 50\n", "R50\n"), e("row 60\n", "R60\n"), e("row 100\n", "R100\n")] }, "edit", { after: ["long.txt"] });
add("edit-long-first-last", "edit", { path: "long.txt", edits: [e("row 1\n", ""), e("row 200\n", "end\n")] }, "edit", { after: ["long.txt"] });
add("edit-legacy", "edit", { path: "e.txt", oldText: "gamma", newText: "GAMMA" }, "edit", { after: ["e.txt"] });
add("edit-legacy-plus-edits", "edit", { edits: [e("alpha", "A")], path: "e.txt", oldText: "gamma", newText: "G" }, "edit", { after: ["e.txt"] });
add("edit-edits-string", "edit", { path: "e.txt", edits: JSON.stringify([e("beta", "B")]) }, "edit", { after: ["e.txt"] });
add("edit-edits-string-single", "edit", { path: "e.txt", edits: JSON.stringify(e("beta", "B")) }, "edit", { after: ["e.txt"] });
add("edit-edits-object", "edit", { path: "e.txt", edits: e("beta", "B") }, "edit", { after: ["e.txt"] });
add("edit-abs", "edit", { path: "{{ROOT}}/e.txt", edits: [e("epsilon", "E")] }, "edit", { after: ["e.txt"] });
add("edit-fuzzy-crlf", "edit", { path: "fuzzy-crlf.txt", edits: [e('say "hi"', "say bye")] }, "edit", { after: ["fuzzy-crlf.txt"] });
add("edit-fuzzy-dup", "edit", { path: "fuzzy-dup.txt", edits: [e('x "q"', "y")] }, "edit");
add("edit-ligature", "edit", { path: "ligature.txt", edits: [e("the file name", "renamed")] }, "edit", { after: ["ligature.txt"] });
add("edit-ws-only-old", "edit", { path: "trailing.txt", edits: [e("    ", "")] }, "edit", { after: ["trailing.txt"] });

// write
add("write-new", "write", { path: "new.txt", content: "fresh\n" }, "basic", { after: ["new.txt"] });
add("write-nested", "write", { path: "x/y/z.txt", content: "deep 👍" }, "basic", { after: ["x/y/z.txt"] });
add("write-overwrite", "write", { path: "a.txt", content: "" }, "basic", { after: ["a.txt"] });
add("write-dir", "write", { path: "src", content: "x" }, "basic");
add("write-parent-file", "write", { path: "a.txt/child.txt", content: "x" }, "basic");
add("write-parent-file-deep", "write", { path: "a.txt/b/c.txt", content: "x" }, "basic");
add("write-abs", "write", { path: "{{ROOT}}/abs.txt", content: "abs" }, "basic", { after: ["abs.txt"] });
add("write-readonly", "write", { path: "ro.txt", content: "x" }, "edit");
add("write-unicode-space", "write", { path: "u space.txt", content: "nbsp" }, "basic", { after: ["u space.txt"] });

// grep
const rgBin = { rg: RG_SCRIPT };
const g = (name, args, options = {}) => add(name, "grep", args, "grep", { bin: rgBin, ...options });
g("grep-basic", { pattern: "hello" });
g("grep-nomatch", { pattern: "zzzznotthere" });
g("grep-ignore-case", { pattern: "hello", ignoreCase: true, glob: "*.ts" });
g("grep-literal", { pattern: "foo.bar", literal: true });
g("grep-regex", { pattern: "foo.bar" });
g("grep-regex-plus", { pattern: "a+b", path: "regex.txt" });
g("grep-bad-regex", { pattern: "(unclosed" });
g("grep-glob", { pattern: "hello", glob: "src/**/*.ts" });
g("grep-glob-dotslash", { pattern: "hello", glob: "./src/*.ts" });
g("grep-glob-negated", { pattern: "hello", glob: "!./src/**" });
g("grep-glob-negated-plain", { pattern: "hello", glob: "!*.md" });
g("grep-path-file", { pattern: "hello", path: "notes.md" });
g("grep-path-dir", { pattern: "hello", path: "src" });
g("grep-path-missing", { pattern: "hello", path: "nowhere" });
g("grep-context", { pattern: "match", path: "ctx.txt", context: 1 });
g("grep-context-limit", { pattern: "match", path: "ctx.txt", context: 2, limit: 2 });
g("grep-context-fraction", { pattern: "match", path: "ctx.txt", context: 1.7, limit: 1 });
g("grep-limit", { pattern: "hit", path: "many.txt" });
g("grep-limit-small", { pattern: "hit", path: "many.txt", limit: 3 });
g("grep-limit-exact", { pattern: "hello", path: "notes.md", limit: 1 });
g("grep-limit-zero", { pattern: "hit", path: "many.txt", limit: 0 });
g("grep-limit-fraction", { pattern: "hit", path: "many.txt", limit: 2.9 });
g("grep-long-lines", { pattern: "hello", path: "longmatch.txt" });
g("grep-cr-inside", { pattern: "hello", path: "cr-inside.txt" });
g("grep-latin1", { pattern: "hello", path: "latin1.txt" });
g("grep-unicode", { pattern: "wörld|テキスト" });
g("grep-bytes-cap", { pattern: "needle", path: "bigout.txt" });
g("grep-hidden", { pattern: "secret" });
g("grep-gitignored", { pattern: "hello ignored|hello build" });
g("grep-cwd-sub", { pattern: "hello" }, { cwd: "src" });
g("grep-literal-ignore-case", { pattern: "FOO.BAR", literal: true, ignoreCase: true });
g("grep-dash-pattern", { pattern: "-x" });
g("grep-no-rg", { pattern: "hello" }, { bin: {}, offline: true, path: "/usr/bin:/bin" });
g("grep-no-rg-online", { pattern: "hello" }, { bin: {}, path: "/usr/bin:/bin", unsupported: true });

// find (fake fd)
const fdBin = { fd: FAKE_FD };
const f = (name, args, fixture = "fakeFd", options = {}) => add(name, "find", args, fixture, { bin: fdBin, ...options });
f("find-basic", { pattern: "*.ts" });
f("find-path-pattern", { pattern: "src/**/*.ts" });
f("find-dotslash", { pattern: "./src/*.ts" });
f("find-dotslash-twice", { pattern: "././*.md" });
f("find-upper", { pattern: "*.TS" });
f("find-abs-pattern", { pattern: "/abs/**/*.ts" });
f("find-path", { pattern: "*.ts", path: "src" });
f("find-path-missing", { pattern: "*.ts", path: "nowhere" });
f("find-limit", { pattern: "*.ts", limit: 2 });
f("find-limit-zero", { pattern: "*.ts", limit: 0 });
f("find-limit-fraction", { pattern: "*.ts", limit: 3.5 });
f("find-escape", { pattern: "x/*.ts" }, "fakeFd", { cwd: "src" });
f("find-git-repo", { pattern: "*.ts" }, "gitRepo", { cwd: "nested" });
f("find-many", { pattern: "*.ts" }, "fakeFdMany");
f("find-big", { pattern: "*.ts" }, "fakeFdBig");
f("find-fail", { pattern: "[" }, "fakeFdFail");
f("find-fail-silent", { pattern: "x" }, "fakeFdFailSilent");
f("find-empty", { pattern: "x" }, "fakeFdEmpty");
f("find-no-fd", { pattern: "*.ts" }, "basic", { bin: {}, offline: true, path: "/usr/bin:/bin" });
f("find-no-fd-online", { pattern: "*.ts" }, "basic", { bin: {}, path: "/usr/bin:/bin", unsupported: true });

// ls
add("ls-basic", "ls", {}, "ls");
add("ls-path", "ls", { path: "alpha" }, "ls");
add("ls-link", "ls", { path: "link-to-alpha" }, "ls");
add("ls-file", "ls", { path: "a.txt" }, "ls");
add("ls-missing", "ls", { path: "nowhere" }, "ls");
add("ls-empty", "ls", { path: "emptydir" }, "basic");
add("ls-limit", "ls", { limit: 3 }, "ls");
add("ls-limit-zero", "ls", { limit: 0 }, "ls");
add("ls-limit-fraction", "ls", { limit: 2.5 }, "ls");
add("ls-many", "ls", { limit: 10 }, "many");
add("ls-bytes", "ls", { limit: 1000 }, "longNames");
add("ls-cwd-sub", "ls", { path: ".." }, "basic", { cwd: "src" });
add("ls-noperm", "ls", { path: "alpha" }, "ls", { chmod: { alpha: 0 } });

// ---------------------------------------------------------------------------------------------
// Running
// ---------------------------------------------------------------------------------------------

const base = fs.mkdtempSync(path.join(os.tmpdir(), "pi-tools-golden-"));
const rg = findRg();
const fill = (text, root) => text.replaceAll("{{ROOT}}", root).replaceAll("{{RG}}", rg ?? "rg");

function build(entries, root) {
	fs.mkdirSync(root, { recursive: true });
	const chmods = [];
	for (const entry of entries) {
		const file = path.join(root, entry.path);
		fs.mkdirSync(path.dirname(file), { recursive: true });
		if (entry.dir) fs.mkdirSync(file, { recursive: true });
		else if (entry.symlink !== undefined) fs.symlinkSync(entry.symlink, file);
		else if (entry.base64 !== undefined) fs.writeFileSync(file, Buffer.from(entry.base64, "base64"));
		else if (entry.repeat !== undefined) fs.writeFileSync(file, entry.repeat.repeat(entry.count));
		else fs.writeFileSync(file, fill(entry.text, root));
		if (entry.mode !== undefined) chmods.push([file, entry.mode]);
	}
	for (const [file, mode] of chmods) fs.chmodSync(file, mode);
}

function normalize(json, root, agent) {
	const realRoot = fs.realpathSync(root);
	let out = json;
	for (const [from, to] of [
		[agent, "<AGENT>"],
		[realRoot, "<ROOT>"],
		[root, "<ROOT>"],
		[os.tmpdir(), "<TMP>"],
		[os.homedir(), "<HOME>"],
	]) {
		out = out.split(from).join(to);
	}
	return out
		.replace(/pi-bash-[0-9a-f]{16}\.log/g, "pi-bash-<HEX>.log")
		.replace(/"wall_time_seconds":[0-9.e+-]+/g, '"wall_time_seconds":0');
}

const savedPath = process.env.PATH;
const results = [];
for (const [index, c] of cases.entries()) {
	const caseDir = path.join(base, String(index));
	const root = path.join(caseDir, "root");
	const agent = path.join(caseDir, "agent");
	build(fixtures[c.fixture], root);
	fs.mkdirSync(path.join(agent, "bin"), { recursive: true });
	for (const [name, script] of Object.entries(c.options.bin ?? {})) {
		const file = path.join(agent, "bin", name);
		fs.writeFileSync(file, fill(script, root), { mode: 0o755 });
	}
	for (const [file, mode] of Object.entries(c.options.chmod ?? {})) fs.chmodSync(path.join(root, file), mode);
	process.env.PI_CODING_AGENT_DIR = agent;
	if (c.options.offline) process.env.PI_OFFLINE = "1";
	else delete process.env.PI_OFFLINE;
	process.env.PATH = c.options.path ?? savedPath;
	const cwd = path.join(root, c.options.cwd ?? "");
	const args = JSON.parse(fill(JSON.stringify(c.args), root));

	let outcome;
	const updates = [];
	if (c.options.unsupported) {
		outcome = null;
	} else {
		const tools = createAllTools(cwd, {
			read: { autoResizeImages: c.options.autoResize ?? true },
			bash: { commandPrefix: c.options.commandPrefix, shellPath: c.options.shellPath },
		});
		const tool = tools[c.tool];
		const s = c.options.session;
		const ctx = {
			cwd,
			model: c.options.modelWithoutImages
				? { id: c.options.modelWithoutImages, provider: "p", input: ["text"] }
				: s
					? { id: s.model, provider: s.provider, input: ["text", "image"] }
					: undefined,
			sessionManager: s
				? { getSessionId: () => s.sessionId, getSessionFile: () => s.sessionFile }
				: undefined,
			thinkingLevel: s?.thinkingLevel,
		};
		const hasCtx = Boolean(s || c.options.modelWithoutImages);
		try {
			if (!tool) throw new Error(`Tool ${c.tool} not found`);
			const toolCall = { type: "toolCall", id: "call_1", name: c.tool, arguments: structuredClone(args) };
			const prepared = tool.prepareArguments ? tool.prepareArguments(toolCall.arguments) : toolCall.arguments;
			const preparedCall = prepared === toolCall.arguments ? toolCall : { ...toolCall, arguments: prepared };
			const validated = validateToolArguments(tool, preparedCall);
			const result = await tool.execute(
				"call_1",
				validated,
				undefined,
				c.options.updates ? (u) => updates.push(JSON.parse(JSON.stringify(u))) : undefined,
				hasCtx ? ctx : undefined,
			);
			outcome = { result, isError: result.isError === true };
		} catch (error) {
			outcome = {
				result: { content: [{ type: "text", text: error instanceof Error ? error.message : String(error) }], details: {} },
				isError: true,
			};
		}
	}
	const files = {};
	for (const file of c.options.after ?? []) {
		const full = path.join(root, file);
		files[file] = fs.existsSync(full) ? fs.readFileSync(full).toString("base64") : null;
	}
	for (const file of Object.keys(c.options.chmod ?? {})) fs.chmodSync(path.join(root, file), 0o755);
	const expected = outcome && JSON.parse(normalize(JSON.stringify({ ...outcome, files, ...(c.options.updates ? { updates } : {}) }), root, agent));
	results.push({ ...c, expected });
	process.stderr.write(`${c.name}\n`);
}
process.env.PATH = savedPath;
fs.rmSync(base, { recursive: true, force: true });

// Declarations as toToolDeclaration (packages/ai/src/utils/transcript.ts) writes them.
const all = createAllTools(base);
const definitions = ["read", "bash", "edit", "write", "grep", "find", "ls"].map((name) => {
	const t = all[name];
	return {
		name: t.name,
		description: t.description,
		parameters: JSON.parse(JSON.stringify(t.parameters)),
		...(t.constrainedSampling === undefined ? {} : { constrainedSampling: t.constrainedSampling }),
	};
});
fs.writeFileSync(path.join(here, "tools.golden.json"), `${JSON.stringify({ definitions, fixtures, cases: results }, null, 1)}\n`);
console.log(`wrote ${results.length} cases to ${path.join(here, "tools.golden.json")}`);
process.exit(0);
