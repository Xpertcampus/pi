// Writes rust/stdin-buffer-rs/inputs.jsonl: the cases `record --inputs` runs through wrap.ts. Rerun after editing:
// node rust/stdin-buffer-wrap/gen-inputs.ts
//
// 1. stdin-buffer.test.ts, translated (`await wait(ms)` and `t.mock.timers.tick(ms)` become `advance`).
// 2. Real-world input: keys, Kitty CSI-u, SGR and X10 mouse, OSC/DCS/APC replies, DA1, bracketed paste, split at
//    every position with gaps around the 10/50 ms timeouts; UTF-8 bytes split anywhere; emoji and CJK text.

import { writeFileSync } from "node:fs";
import { join } from "node:path";
import type { Op } from "./wrap.ts";

type Options = { timeout?: number; escapeTimeout?: number } | undefined;
const out: string[] = [];
const seen = new Set<string>();
function add(options: Options, ops: Op[]): void {
	// Lone surrogates cross in the record codec.
	const coded = ops.map((o) =>
		o.process === undefined || o.process.isWellFormed()
			? o
			: { process: { $utf16: Array.from(o.process, (_, i) => o.process!.charCodeAt(i)) } },
	);
	const line = JSON.stringify({ fn: "stdinBuffer", args: [options ?? { $undefined: true }, coded] });
	if (seen.has(line)) return;
	seen.add(line);
	out.push(line);
}
const p = (process: string): Op => ({ process });
const bytes = (b: number[]): Op => ({ bytes: b });
const adv = (advance: number): Op => ({ advance });
const flush: Op = { call: "flush" };
const get: Op = { call: "getBuffer" };
const clear: Op = { call: "clear" };
const destroy: Op = { call: "destroy" };
const t10 = { timeout: 10 };

// 1. The test file.
for (const s of ["a", "abc", "hello 世界", "\x1b[<35;20;5m", "\x1b[A", "\x1b[11~", "\x1ba", "\x1bOA"]) add(t10, [p(s)]);
add(t10, [p("\x1b"), get, p("[<35"), get, p(";20;5m"), get]);
add(t10, [p("\x1b["), p("1;"), p("5H")]);
add(t10, [..."\x1b[<35;20;5m"].map(p));
add(t10, [p("\x1b[<35"), adv(15)]);
add(t10, [p("\x1b"), adv(20), p("\r")]);
add({ escapeTimeout: 100 }, [p("\x1b"), adv(20), p("\r")]);
add({ timeout: 100 }, [p("\x1b"), adv(20), p("\r")]);
add(undefined, [p("\x1b["), adv(20), p("<65;48;39M"), destroy]);
const replies = [
	["\x1b]4;1;", "\x1b]4;1;rgb:eaea/6c6c/6d6d\x07"],
	["\x1b]10;", "\x1b]10;rgb:ffff/ffff/ffff\x1b\\"],
	["\x1b]11;", "\x1b]11;rgb:0000/0000/0000\x07"],
	["\x1b]4;1;", "\x1b]4;1;rgb:6464/6464/4d4d\x07"],
	["\x1bP>|", "\x1bP>|Ghostty 1.3.1\x1b\\"],
	["\x1b_Gi=1;", "\x1b_Gi=1;OK\x1b\\"],
	["\x1b]7501;?", "\x1b]7501;?\x1b\\"],
];
for (const [header, reply] of replies) {
	for (let split = header.length; split < reply.length; split++) {
		add(undefined, [p(reply.slice(0, split)), adv(5000), p(`${reply.slice(split)}x`), destroy]);
	}
}
add(t10, [p("\x1b]4;1;rgb:eaea/6c"), adv(100), p("6c/6d6d"), adv(100), p("\x07")]);
add(t10, ["\x1b]", "\x1bP", "\x1b_"].flatMap((s) => [p(s), adv(10)]));
for (const a of ["\x1b]a", "\x1b]1", "\x1b]10", "\x1b]0;title", "\x1b]4;", "\x1b]4;a;", "\x1bPa", "\x1bP>", "\x1b_a", "\x1b_G", "\x1b_Gi=1"]) {
	add(undefined, [p(a), adv(20), p("x\r\x03\x04"), adv(49), adv(1), get, p("y\r\x03\x04"), destroy]);
}
add(t10, [p("\x1b]1"), adv(5), p("0;"), adv(5000), p("rgb:ffff/ffff/ffff\x1b\\")]);
add(t10, [p("\x1b]4;1;rgb:eaea/6c"), adv(100), p("\x1b"), adv(100), p("[Ahello")]);
add(t10, [p("\x1b]11;rgb:0000\x18x"), p("\x1b]11;rgb:0000\x1ax")]);
for (const s of [
	"abc\x1b[A",
	"\x1b[Aabc",
	"\x1b[A\x1b[B\x1b[C",
	"\x1b[97u",
	"\x1b[97;1:3u",
	"\x1b[97u\x1b[97;1:3u",
	"\x1b[97u\x1b[97;1:3u\x1b[98u\x1b[98;1:3u",
	"\x1b[1;1:1A",
	"\x1b[3;1:3~",
	"\x1b\x1b[27;129:3u",
	"\x1b\x1b[27;1:3u",
	"\x1b\x1b",
	"a\x1b[97;1:3u",
	"\x1b[224uà",
	"\x1b[97ub",
	"\x1b[64;3u@",
	"\x1b[104u\x1b[104;1:3u\x1b[105u\x1b[105;1:3u",
	"\x1b[<0;10;5M",
	"\x1b[<0;10;5m",
	"\x1b[<35;1;1m\x1b[<35;2;2m\x1b[<35;3;3m",
	"\x1b[M abc",
	"",
	`\x1b[${"1;".repeat(50)}H`,
]) {
	add(t10, [p(s)]);
}
add(t10, [p("abc\x1b[<35"), get, p(";20;5m")]);
add(t10, [p("\x1b[64u"), p("@")]);
add(t10, [p("\x1b[<3"), p("5;1"), p("5;"), p("10m")]);
add(t10, [p("\x1b[M"), get, p(" a"), get, p("b")]);
add(t10, [p("\x1b"), adv(15)]);
add(undefined, [p("\x1b"), adv(20), destroy]);
add(t10, [p("\x1b"), flush]);
add(t10, [bytes([...Buffer.from("\x1b[A")])]);
add(t10, [p("\x1b[<35"), flush, get]);
add(t10, [flush]);
add(t10, [p("\x1b[<35"), get, clear, get]);
add(t10, [p("\x1b[200~hello world\x1b[201~")]);
add(t10, [p("\x1b[200~"), p("hello "), p("world\x1b[201~")]);
const pasteInput = "\x1b[200~ab\x1b[201~c";
for (let size = 1; size <= pasteInput.length; size++) {
	const ops: Op[] = [];
	for (let i = 0; i < pasteInput.length; i += size) ops.push(p(pasteInput.slice(i, i + size)));
	add(t10, ops);
}
add(t10, [p("a"), p("\x1b[200~pasted\x1b[201~"), p("b")]);
add(t10, [p("\x1b[200~line1\nline2\nline3\x1b[201~")]);
add(t10, [p("\x1b[200~Hello 世界 🎉\x1b[201~")]);
add(t10, [p("\x1b[<35"), get, destroy, get]);
add(t10, [p("\x1b[<35"), destroy, adv(15)]);

// 2. Real-world input split at every position, with gaps around the timeouts.
const keys = [
	"\x1b[A",
	"\x1bOA",
	"\x1b[1;5C",
	"\x1b[3~",
	"\x1b[15;2~",
	"\x1b[13;2u",
	"\x1b[97;5u",
	"\x1b[128512u",
	"\x1b[99;5:1u",
	"\x1b[27;129:3u",
	"\x1b[<64;48;39M",
	"\x1b[<0;1;1m",
	"\x1b[M !!",
	"\x1ba",
	"\x1b\r",
	"\x1b\x7f",
	"\x1b\x1b[A",
	"\x1b[I",
	"\x1b[?62;22c",
	"\x1b[?7u",
	"\x1b[6;18;9t",
	"\x1b]11;rgb:1e1e/1e1e/2e2e\x07",
	"\x1b]10;rgb:cccc/cccc/cccc\x1b\\",
	"\x1b]4;15;rgb:ffff/ffff/ffff\x07",
	"\x1bP>|kitty(0.40.1)\x1b\\",
	"\x1b_Gi=31,p=7;OK\x1b\\",
	"\x1b]7501;?\x1b\\",
	"\x1b]0;title\x07",
	"\x1b[200~hello\nworld\x1b[201~",
	"\x1b[200~😀 世界\x1b[201~x",
];
for (const key of keys) {
	for (const opts of [undefined, t10] as Options[]) add(opts, [...key].map(p).concat(adv(1000)));
	add({ escapeTimeout: 100 }, [...key].flatMap((c) => [p(c), adv(30)]));
	for (let split = 1; split < key.length; split++) {
		for (const gap of [0, 9, 10, 49, 50, 150]) {
			const mid = gap ? [adv(gap)] : [];
			add(undefined, [p(key.slice(0, split)), ...mid, get, p(key.slice(split)), adv(1000)]);
		}
	}
	add(undefined, [p(`a${key}b`), adv(100)]);
	add(undefined, [p(key + key), get, adv(100)]);
}

// Typed text: one code unit per event, emoji as lone surrogates, Kitty duplicates.
for (const s of ["a😀é", "👨‍👩‍👧", "🇯🇵", "é", "日本語", "\x1b[128512u😀", "\x1b[233ué", "\x1b[97uaa", "\x1ba😀"]) {
	add(undefined, [p(s)]);
	add(undefined, [...s].map(p));
}
add(undefined, [p("\ud83d"), p("\ude00a")]);

// UTF-8 bytes, whole and split; a single high byte is ESC + (byte - 128).
const utf8 = [...Buffer.from("aé😀世\x1b[A")];
add(undefined, [bytes(utf8)]);
for (let split = 1; split < utf8.length; split++) {
	add(undefined, [bytes(utf8.slice(0, split)), bytes(utf8.slice(split)), adv(100)]);
}
add(undefined, utf8.map((b) => bytes([b])).concat(adv(100)));
for (const b of [[0x80], [0xe1], [0xff], [0x1b], [0xff, 0xfe], [0xe2, 0x82], [0xc3], [], [0xef, 0xbb, 0xbf, 0x61], [0xf0, 0x9f, 0x98]]) {
	add(undefined, [bytes(b), adv(100)]);
}

// Paste edge cases.
add(undefined, [p("\x1b[200~\x1b[201~")]);
add(undefined, [p("\x1b[200~"), p(""), p("x"), p("\x1b[201~")]);
add(undefined, [p("\x1b[200~a\x1b[A\x1b[200~b\x1b[201~\x1b[B")]);
add(undefined, [p("ab\x1b[<35\x1b[200~x\x1b[201~")]);
add(undefined, [p("\x1b[64u\x1b[200~@\x1b[201~@")]);
add(undefined, [p("\x1b[200~half"), destroy, p("q"), p("\x1b[201~")]);
add(undefined, [p("\x1b[200~half"), flush, adv(100), p("\x1b[201~")]);
add(undefined, [p("\x1b[200~x\x1b[201~\x1b[200~y\x1b[201~z\x1b")]);
const longPaste = `\x1b[200~${"line of pasted text 😀\n".repeat(40)}\x1b[201~`;
for (let size = 7; size < 64; size += 9) {
	const ops: Op[] = [];
	for (let i = 0; i < longPaste.length; i += size) ops.push(p(longPaste.slice(i, i + size)));
	add(undefined, ops);
}

// Options and timer edges.
for (const opts of [{}, { timeout: 0 }, { escapeTimeout: 0 }, { timeout: 150, escapeTimeout: 150 }, { timeout: -5 }, { timeout: 2.5 }]) {
	add(opts, [p("\x1b"), adv(1), adv(1), p("\x1b["), adv(2), adv(200)]);
}
add(undefined, [p("\x1b["), adv(-5), adv(49.5), adv(0.5), get]);
add(undefined, [p("\x1b"), adv(5), p("["), adv(45), p("A")]);
add(undefined, [p("\x1b]"), adv(50), p("x"), adv(50)]);
add(undefined, [p("\x1b]11;rgb:00"), adv(100000), p("\x1b"), adv(9), p("\\")]);
add(undefined, [p("\x1b]11;rgb:00\x1b"), adv(50), p("[A")]);

writeFileSync(join(import.meta.dirname, "../stdin-buffer-rs/inputs.jsonl"), `${out.join("\n")}\n`);
console.log(`${out.length} cases`);
