// Writes rust/list-input-rs/inputs.jsonl: the cases `record --inputs` runs through wrap.ts. Rerun after editing:
// node rust/list-input-wrap/gen-inputs.ts
//
// 1. select-list.test.ts, settings-list.test.ts and input.test.ts, translated.
// 2. SelectList: item sets (descriptions, multiline, long, CJK, emoji, empty labels) x themes x layouts at narrow and
//    wide widths; navigation with wrap-around, paging, filters, mouse.
// 3. SettingsList: values, submenus (navigateTo), search (fuzzyFilter), descriptions, mouse.
// 4. Input: every editing key (legacy and Kitty), kill/yank/yank-pop, undo, word moves, bracketed paste, horizontal
//    scroll, the cursor at every position, typed text one UTF-16 code unit at a time (lone surrogates).

import { writeFileSync } from "node:fs";
import { join } from "node:path";
import type { Op, SelectLayout, SelectTheme, Setting, SettingsTheme } from "./wrap.ts";

const lines: string[] = [];
const seen = new Set<string>();
const U = { $undefined: true };
// Lone surrogates cross in the record codec.
const str = (s: string): unknown => (s.isWellFormed() ? s : { $utf16: Array.from(s, (_, i) => s.charCodeAt(i)) });
const enc = (o: Op): unknown =>
	Object.fromEntries(Object.entries(o).map(([k, v]) => [k, typeof v === "string" ? str(v) : v]));
function add(fn: string, args: unknown[], ops: Op[]): void {
	const line = JSON.stringify({ fn, args: [...args.map((a) => a ?? U), ops.map(enc)] });
	if (seen.has(line)) return;
	seen.add(line);
	lines.push(line);
}

// Keys as the terminal sends them (legacy, then Kitty CSI-u).
const K = {
	up: "\x1b[A",
	down: "\x1b[B",
	right: "\x1b[C",
	left: "\x1b[D",
	home: "\x1b[H",
	end: "\x1b[F",
	pageUp: "\x1b[5~",
	pageDown: "\x1b[6~",
	enter: "\r",
	escape: "\x1b",
	ctrlC: "\x03",
	tab: "\t",
	backspace: "\x7f",
	delete: "\x1b[3~",
	ctrlA: "\x01",
	ctrlB: "\x02",
	ctrlD: "\x04",
	ctrlE: "\x05",
	ctrlF: "\x06",
	ctrlK: "\x0b",
	ctrlU: "\x15",
	ctrlW: "\x17",
	ctrlY: "\x19",
	undo: "\x1f",
	altB: "\x1bb",
	altF: "\x1bf",
	altD: "\x1bd",
	altY: "\x1by",
	altBackspace: "\x1b\x7f",
	altDelete: "\x1b[3;3~",
	altLeft: "\x1b[1;3D",
	altRight: "\x1b[1;3C",
	ctrlLeft: "\x1b[1;5D",
	ctrlRight: "\x1b[1;5C",
};
const KITTY = {
	enter: "\x1b[13u",
	escape: "\x1b[27u",
	ctrlC: "\x1b[99;5u",
	backspace: "\x1b[127u",
	altBackspace: "\x1b[127;3u",
	ctrlW: "\x1b[119;5u",
	ctrlY: "\x1b[121;5u",
	altY: "\x1b[121;3u",
	ctrlA: "\x1b[97;5u",
	ctrlE: "\x1b[101;5u",
	ctrlK: "\x1b[107;5u",
	ctrlU: "\x1b[117;5u",
	undo: "\x1b[45;5u",
	altD: "\x1b[100;3u",
	up: "\x1b[1;1A",
	down: "\x1b[1;1B",
	kpEnter: "\x1b[57414u",
	a: "\x1b[97u",
	A: "\x1b[97;2u",
	shiftA: "\x1b[65;2u",
	cyr: "\x1b[1081u",
	emoji: "\x1b[128512u",
	space: "\x1b[32u",
	release: "\x1b[97;1:3u",
	repeat: "\x1b[97;1:2u",
	altA: "\x1b[97;3u",
	lone: "\x1b[55357u",
};
const allKeys = [...Object.values(K), ...Object.values(KITTY), "\n", "\x08", "\x1b[1~", "\x1b[4~", "\x1bOH", "\x1bOF"];
const typed = (s: string): Op[] => Array.from({ length: s.length }, (_, i) => ({ input: s[i]! }));
const keys = (...k: string[]): Op[] => k.map((input) => ({ input }));
const r = (render: number): Op => ({ render });
const widths = [0, 1, 2, 3, 5, 8, 10, 12, 20, 39, 40, 41, 42, 50, 60, 80, 120];

// ---- SelectList ----------------------------------------------------------------------------------------------------

const sgr: SelectTheme = {
	selectedPrefix: ["\x1b[36m", "\x1b[39m"],
	selectedText: ["\x1b[1m", "\x1b[22m"],
	description: ["\x1b[2m", "\x1b[22m"],
	scrollInfo: ["\x1b[90m", "\x1b[39m"],
	noMatch: ["\x1b[33m", "\x1b[39m"],
};
const marks: SelectTheme = {
	selectedText: ["<", ">"],
	description: ["{", "}"],
	scrollInfo: ["(", ")"],
	noMatch: ["!", "!"],
};
const themes: (SelectTheme | undefined)[] = [undefined, sgr, marks];
const it = (value: string, label: string, description?: string) =>
	description === undefined ? { value, label } : { value, label, description };
const itemSets = {
	plain: [it("one", "One"), it("two", "Two"), it("three", "Three")],
	twelve: Array.from({ length: 12 }, (_, i) => it(`item-${i}`, `Item ${i}`)),
	described: [
		it("model", "model", "Change the model"),
		it("thinking", "thinking", "Set the thinking level\nfor reasoning models"),
		it("compact", "compact", "  Compact the session\r\n\r\nnow  "),
		it("x", "", "empty label uses the value"),
		it("long", "very-long-command-name-that-needs-truncation", "first"),
		it("short", "short", "second"),
		it("nodesc", "no description"),
		it("blank", "blank description", ""),
		it("ws", "whitespace description", " \n "),
	],
	wide: [
		it("cjk", "日本語のコマンド", "説明文はここにあります。とても長い説明文です。"),
		it("emoji", "🚀 launch 😀", "emoji 👨‍👩‍👧 family and 🇯🇵 flag"),
		it("mixed", "café ñ", "combining é and tab\there"),
		it("ansi", "\x1b[31mred\x1b[39m label", "\x1b[32mgreen\x1b[39m description"),
		it("korean", "한국어", "한국어 설명"),
	],
	longValues: [
		it("a".repeat(70), "a".repeat(70), "b".repeat(90)),
		it("mid", "x".repeat(31), "y".repeat(5)),
		it("edge", "z".repeat(30), "w".repeat(11)),
	],
	empty: [],
	single: [it("only", "Only one", "the only item")],
	prefixes: [
		it("model", "model"),
		it("Models", "Models"),
		it("mode", "mode"),
		it("compact", "compact"),
		it("COPY", "copy"),
		it("İstanbul", "istanbul"),
		it("ßtraße", "strasse"),
	],
};
const layouts: (SelectLayout | undefined)[] = [
	undefined,
	{ minPrimaryColumnWidth: 12, maxPrimaryColumnWidth: 12 },
	{ minPrimaryColumnWidth: 10 },
	{ maxPrimaryColumnWidth: 20 },
	{ minPrimaryColumnWidth: 40, maxPrimaryColumnWidth: 8 },
	{ minPrimaryColumnWidth: 0, maxPrimaryColumnWidth: -5 },
	{ minPrimaryColumnWidth: 12, maxPrimaryColumnWidth: 12, truncatePrimary: "{ellipsis}" },
	{ truncatePrimary: "{text}|{maxWidth}|{columnWidth}|{selected}|{value}" },
	{ maxPrimaryColumnWidth: 16, truncatePrimary: "[{text}]" },
];

// 1. The test file.
add("selectList", [[it("test", "test", "Line one\nLine two\nLine three")], 5, undefined, undefined], [r(100)]);
add(
	"selectList",
	[
		[it("long", "very-long-command-name-that-needs-truncation", "first"), it("short", "short", "second")],
		5,
		undefined,
		undefined,
	],
	[r(80)],
);
add(
	"selectList",
	[itemSets.twelve, 5, undefined, undefined],
	[...keys(K.pageDown, K.pageDown, K.pageDown, K.pageDown, K.pageUp), r(80), ...keys(K.pageDown)],
);

// 2. Every item set, theme and layout at every width.
for (const [name, items] of Object.entries(itemSets)) {
	for (const theme of themes) {
		for (const layout of layouts) {
			if (theme !== undefined && layout !== undefined && name !== "described" && name !== "wide") continue;
			for (const maxVisible of name === "twelve" ? [5] : [5]) {
				add("selectList", [items, maxVisible, theme, layout], widths.map(r));
			}
		}
	}
	// Navigation: wrap-around both ways, paging, confirm and cancel, with renders.
	for (const maxVisible of [1, 2, 3, 5, 10, 20]) {
		const nav: Op[] = [];
		for (let i = 0; i < Math.max(3, items.length + 2); i++) nav.push({ input: K.down }, r(60));
		for (let i = 0; i < Math.max(3, items.length + 2); i++) nav.push({ input: K.up }, r(60));
		add("selectList", [items, maxVisible, marks, undefined], [r(60), ...nav, { getSelectedItem: true }]);
		add(
			"selectList",
			[items, maxVisible, undefined, undefined],
			[
				...keys(K.pageDown),
				r(30),
				...keys(K.pageDown, K.pageDown),
				{ getSelectedItem: true },
				...keys(K.pageUp),
				r(30),
				...keys(K.pageUp, K.pageUp, K.pageUp),
				{ getSelectedItem: true },
				...keys(K.enter, K.escape, K.ctrlC, KITTY.enter, KITTY.escape, KITTY.ctrlC, KITTY.kpEnter),
				...keys(K.up, K.enter, KITTY.up, KITTY.down, KITTY.down),
				{ getSelectedItem: true },
			],
		);
	}
	// Every key once, then the state.
	add("selectList", [items, 5, undefined, undefined], [...allKeys.flatMap((k) => [{ input: k }, r(50)]), { getSelectedItem: true }]);
	// Filters and setters.
	add(
		"selectList",
		[items, 5, sgr, undefined],
		[
			{ setFilter: "mod" },
			r(80),
			{ getSelectedItem: true },
			...keys(K.down),
			{ setFilter: "MODE" },
			r(80),
			{ setFilter: "zzz" },
			r(80),
			r(10),
			{ getSelectedItem: true },
			...keys(K.down, K.up, K.pageDown, K.enter),
			{ setFilter: "" },
			{ setSelectedIndex: 100 },
			r(80),
			{ setSelectedIndex: -3 },
			{ getSelectedItem: true },
			{ setSelectedIndex: 2.5 },
			{ getSelectedItem: true },
			{ setFilter: "i" },
			{ setFilter: "İ" },
			r(40),
			{ setFilter: "it" },
			r(40),
			{ setFilter: "item-1" },
			r(40),
			...keys(K.enter),
		],
	);
	// Mouse: wheel, hover, press, click (drag-select between press and click), right button, outside rows.
	const m = (type: string, y: number, button = "left", wheelDelta?: number): Op => ({
		mouse: (wheelDelta === undefined ? { type, button, x: 3, y } : { type, button, x: 3, y, wheelDelta }) as never,
	});
	add(
		"selectList",
		[items, 3, marks, undefined],
		[
			m("wheel", 0, "none", 1),
			r(40),
			m("wheel", 0, "none", 3),
			m("wheel", 0, "none", -1),
			m("wheel", 0, "none", 0),
			m("wheel", 0, "none", -100),
			m("move", 1),
			m("press", 1),
			r(40),
			m("click", 1),
			m("press", 0),
			m("click", 2),
			m("press", 2, "right"),
			m("release", 2),
			m("click", 2),
			m("press", 5),
			m("press", -1),
			m("click", 3),
			m("drag", 1),
			m("click", 0),
			r(40),
		],
	);
}

// ---- SettingsList --------------------------------------------------------------------------------------------------

const S = (id: string, label: string, currentValue: string, extra: Partial<Setting> = {}): Setting => ({
	id,
	label,
	currentValue,
	...extra,
});
const stheme: SettingsTheme = {
	label: ["", ""],
	labelSelected: ["\x1b[1m", "\x1b[22m"],
	value: ["\x1b[2m", "\x1b[22m"],
	valueSelected: ["\x1b[36m", "\x1b[39m"],
	description: ["\x1b[3m", "\x1b[23m"],
	cursor: "\x1b[36m→\x1b[39m ",
	hint: ["\x1b[90m", "\x1b[39m"],
	submenu: { selectedText: ["<", ">"], scrollInfo: ["(", ")"] },
};
const testTheme: SettingsTheme = { cursor: "> " };
const settingSets: Record<string, Setting[]> = {
	tui: [S("tui-mode", "TUI mode", "regular", { values: ["regular", "fullscreen"] })],
	modes: ["Alpha mode", "Beta mode", "Other"].map((l) => S(l, l, "off", { values: ["off", "on"] })),
	twelve: Array.from({ length: 12 }, (_, i) => S(`setting-${i}`, `Setting ${i}`, String(i))),
	real: [
		S("autocompact", "Auto-compact", "true", {
			values: ["true", "false"],
			description: "Automatically compact the context when it gets too large",
		}),
		S("steering", "Steering mode", "one-at-a-time", {
			values: ["all", "one-at-a-time"],
			description:
				"How queued steering messages are delivered: all at once, or one at a time after each turn. This line is long enough to wrap at narrow widths.",
		}),
		S("thinking", "Thinking level", "medium", {
			submenu: { values: ["off", "minimal", "low", "medium", "high", "xhigh"], maxVisible: 3 },
			description: "Reasoning depth",
		}),
		S("theme", "Theme", "dark", {
			submenu: { values: ["dark", "light"], navigateTo: "thinking" },
		}),
		S("hidden", "Hidden value", "unknown", { values: ["a", "b", "c"] }),
		S("empty", "No values", "fixed", { values: [] }),
		S("model", "Model", "claude-opus-5-5-with-a-very-long-identifier-that-will-not-fit", {
			submenu: { values: ["claude-opus-5-5", "claude-sonnet"], cancelNavigateTo: "autocompact" },
		}),
	],
	wide: [
		S("cjk", "日本語の設定", "有効", { values: ["有効", "無効"], description: "説明：これは日本語の説明文です。とても長い説明文が折り返されます。" }),
		S("emoji", "🚀 Launch", "😀", { values: ["😀", "👨‍👩‍👧"], description: "\x1b[31mred\x1b[39m description with 🇯🇵" }),
		S("long-label", "A label that is longer than thirty-six columns wide", "v", { values: ["v", "w"] }),
		S("tab", "tab\tlabel", "x\ty", { values: ["x\ty"] }),
	],
	empty: [],
	navloop: [
		S("a", "First", "1", { submenu: { values: ["1", "2"], navigateTo: "b" } }),
		S("b", "Second", "x", { values: ["x", "y"] }),
		S("c", "Third", "p", { submenu: { values: ["p", "q"], navigateTo: "missing" } }),
		S("d", "Fourth", "z", { submenu: { values: ["z"], navigateTo: "c" } }),
	],
};

// 1. The test file.
add("settingsList", [settingSets.tui, 10, testTheme, { enableSearch: true }], [...typed("TUI mode"), r(80), ...keys(K.enter)]);
add(
	"settingsList",
	[settingSets.modes, 10, testTheme, { enableSearch: true }],
	[...typed("mode"), ...keys(K.down), r(80), ...keys(K.left, K.home), r(80), ...keys(K.enter)],
);
add("settingsList", [settingSets.tui, 10, testTheme, { enableSearch: true }], keys(" "));
add(
	"settingsList",
	[settingSets.twelve, 5, testTheme, undefined],
	[...keys(K.pageDown), r(80), ...keys(K.pageDown, K.pageDown), r(80), ...keys(K.pageUp), r(80)],
);

// 2. Every set at every width, with and without search, plain and SGR themes.
for (const [name, items] of Object.entries(settingSets)) {
	for (const theme of [testTheme, stheme, undefined]) {
		for (const options of [undefined, { enableSearch: true }, { enableSearch: false }]) {
			if (theme === undefined && options?.enableSearch === false) continue;
			add("settingsList", [items, 5, theme, options], widths.map(r));
		}
	}
	for (const maxVisible of [1, 3, 5, 10]) {
		for (const options of [undefined, { enableSearch: true }]) {
			const nav: Op[] = [];
			for (let i = 0; i < items.length + 2; i++) nav.push({ input: K.down }, r(60));
			for (let i = 0; i < items.length + 2; i++) nav.push({ input: K.up }, r(60));
			add("settingsList", [items, maxVisible, stheme, options], [r(60), ...nav]);
			add(
				"settingsList",
				[items, maxVisible, testTheme, options],
				[
					...keys(K.pageDown),
					r(40),
					...keys(K.pageDown, K.pageUp),
					r(40),
					...keys(K.enter),
					r(40),
					...keys(" "),
					r(40),
					...keys(K.down, " ", K.down, K.enter, KITTY.enter, KITTY.space),
					r(40),
					...keys(K.escape, K.ctrlC, KITTY.escape),
					r(40),
				],
			);
		}
	}
	// Every key once (in a submenu, keys go there).
	for (const options of [undefined, { enableSearch: true }]) {
		add("settingsList", [items, 5, testTheme, options], allKeys.flatMap((k) => [{ input: k }, r(50)]));
	}
	// Setters.
	add(
		"settingsList",
		[items, 5, testTheme, undefined],
		[
			{ updateValue: [items[0]?.id ?? "x", "updated value"] },
			{ updateValue: ["missing", "nope"] },
			r(60),
			{ selectItem: items[items.length - 1]?.id ?? "x" },
			r(60),
			{ selectItem: "missing" },
			r(60),
			...keys(K.enter),
			r(60),
		],
	);
}

// 3. Submenus: open, navigate, select, cancel, navigateTo chains, mouse inside.
for (const set of [settingSets.real, settingSets.navloop]) {
	for (const options of [undefined, { enableSearch: true }]) {
		for (let start = 0; start < set.length; start++) {
			const down = Array.from({ length: start }, () => ({ input: K.down }));
			add("settingsList", [set, 5, stheme, options], [...down, ...keys(K.enter), r(60), ...keys(K.down), r(60), ...keys(K.enter), r(60), ...keys(K.enter), r(60)]);
			add("settingsList", [set, 5, testTheme, options], [...down, ...keys(K.enter, K.up, K.up), r(30), ...keys(K.escape), r(30), ...keys(" ", " "), r(30)]);
			add("settingsList", [set, 5, testTheme, options], [...down, ...keys(K.enter, K.pageDown), r(30), ...keys(KITTY.enter), r(30)]);
		}
	}
}

// 4. Search: fuzzyFilter over labels, tokens, no match, deleting, cursor keys, Kitty text.
const queries = ["mode", "a", "st", "steer mode", "th lvl", "zzz", "  ", "s/m", "MO", "auto compact", "日本", "🚀", "5gpt", "1st", "e e", "-", "t\tm"];
for (const set of [settingSets.real, settingSets.modes, settingSets.twelve, settingSets.wide, settingSets.empty]) {
	for (const q of queries) {
		add("settingsList", [set, 5, stheme, { enableSearch: true }], [...typed(q), r(60), ...keys(K.down), r(60), ...keys(K.enter), r(60)]);
	}
	add(
		"settingsList",
		[set, 5, testTheme, { enableSearch: true }],
		[
			...typed("se"),
			r(40),
			...keys(K.backspace),
			r(40),
			...keys(K.backspace, K.backspace),
			r(40),
			...keys(KITTY.a, KITTY.shiftA, K.ctrlW, KITTY.cyr),
			r(40),
			...keys(K.ctrlU, " "),
			r(40),
			...keys("x", " ", "y", K.enter),
			r(40),
			...keys(K.ctrlA, K.ctrlE, K.altB, K.ctrlY, K.undo, K.undo),
			r(40),
			...keys("\x1b[200~pasted\nmode\x1b[201~"),
			r(40),
		],
	);
}

// 5. Mouse: rows, the search row, wheel, submenu delegation.
const sm = (type: string, y: number, x = 4, button = "left", wheelDelta?: number): Op => ({
	mouse: (wheelDelta === undefined ? { type, button, x, y } : { type, button, x, y, wheelDelta }) as never,
});
for (const set of [settingSets.real, settingSets.twelve, settingSets.empty]) {
	for (const options of [undefined, { enableSearch: true }]) {
		add(
			"settingsList",
			[set, 4, testTheme, options],
			[
				sm("wheel", 3, 4, "none", 1),
				r(50),
				sm("wheel", 3, 4, "none", -2),
				sm("wheel", 3, 4, "none", 0),
				sm("move", 3),
				sm("press", 3),
				r(50),
				sm("click", 4),
				r(50),
				sm("press", 0, 6),
				sm("press", 1),
				sm("click", 2),
				r(50),
				sm("press", 9),
				sm("press", 2, 4, "right"),
				sm("click", 5),
				r(50),
				sm("wheel", 0, 4, "none", 1),
				sm("press", 1),
				r(50),
			],
		);
	}
}

// ---- Input ---------------------------------------------------------------------------------------------------------

const inputOptions = [
	undefined,
	{ prompt: "$ " },
	{ prompt: "" },
	{ prompt: "你好> " },
	{ placeholder: "Type here" },
	{ prompt: "? ", placeholder: "Search settings…", placeholderStyle: ["\x1b[2m", "\x1b[22m"] as [string, string] },
	{ placeholder: "日本語のプレースホルダー" },
	{ placeholder: "😀 emoji first" },
];

// 1. The test file.
add("input", [undefined], [...typed("hello\\"), ...keys(K.enter)]);
add("input", [undefined], [...typed("a\\b"), { getValue: true }]);
add("input", [{ prompt: "$ ", placeholder: "Type here", placeholderStyle: ["<", ">"] }], [r(20), { focused: true }, r(20), r(4)]);
for (const [text, width] of [
	["你好世界你好世界你好世界", 10],
	["ｈｅｌｌｏ　ｗｏｒｌｄ", 9],
	["abc日本語def", 7],
] as const) {
	add("input", [undefined], [{ setValue: text }, ...keys(K.ctrlE), r(width), ...keys(K.ctrlA), r(width), ...keys(K.right, K.right, K.right), r(width)]);
}
add("input", [undefined], [{ setValue: "0123456789abcdefghij" }, ...keys(K.ctrlE), r(10), ...keys(K.left, K.left, K.left), r(10)]);
add("input", [undefined], [...typed("foo bar baz"), ...keys(K.ctrlW), { getValue: true }, ...keys(K.ctrlA, K.ctrlY), { getValue: true }]);
add("input", [undefined], [...typed("foo.bar"), ...keys(K.ctrlW), { getValue: true }, ...keys(K.ctrlW), { getValue: true }]);
add("input", [undefined], [...typed("hello 世界 test"), ...keys(K.ctrlW, K.ctrlW, K.ctrlW), { getValue: true }]);
add("input", [undefined], [...typed("hello world"), ...keys(K.ctrlA), ...keys(K.ctrlY, K.altY), { getValue: true }]);
add("input", [undefined], [...typed("first"), ...keys(K.ctrlW), ...typed("second"), ...keys(K.ctrlW), ...typed("third"), ...keys(K.ctrlW, K.ctrlY, K.altY, K.altY, K.altY), { getValue: true }]);
add("input", [undefined], [...typed("abc"), ...keys(K.ctrlW, K.ctrlY, "x", K.altY), { getValue: true }]);
add("input", [undefined], [...typed("one two three"), ...keys(K.ctrlW, K.ctrlW, K.ctrlA, K.ctrlY), { getValue: true }]);
add("input", [undefined], [...typed("one two"), ...keys(K.ctrlW, K.left, K.ctrlW, K.ctrlY), { getValue: true }]);
add("input", [undefined], [...typed("foo bar baz"), ...keys(K.ctrlA, K.altD), { getValue: true }, ...keys(K.altD, K.altD, K.ctrlY), { getValue: true }]);
add("input", [undefined], [...typed("hello world"), ...keys(K.undo), { getValue: true }, ...keys(K.undo), { getValue: true }]);
add("input", [undefined], [...typed("a b c"), ...Array.from({ length: 6 }, () => [{ input: K.undo }, { getValue: true }]).flat()]);
add("input", [undefined], [...keys(K.undo), { getValue: true }]);
add("input", [undefined], [...typed("abc"), ...keys(K.left, K.left), ...typed("xy"), ...keys(K.undo), { getValue: true }, ...keys(K.undo), { getValue: true }]);
add("input", [undefined], [...typed("hello"), ...keys("\x1b[200~ world\x1b[201~", K.undo), { getValue: true }]);

// 2. Every key on texts with the cursor at the start, middle and end; renders, values, then undo all the way.
const texts = [
	"",
	"hello world",
	"foo.bar/baz-qux_quux",
	"  leading and trailing  ",
	"你好世界 test 日本語",
	"한국어 텍스트",
	"a😀b 👨‍👩‍👧 c 🇯🇵",
	"café crème é",
	"tab\there",
	"x",
	"https://example.com/path?q=1&r=2",
	"สวัสดีครับ",
	"日本語のテキストを編集する",
	"\x1b[31mred\x1b[39m",
];
for (const text of texts) {
	for (const at of [K.ctrlA, K.ctrlE, "mid"]) {
		const place: Op[] = at === "mid" ? [...keys(K.ctrlA), ...keys(...Array(Math.floor(text.length / 2)).fill(K.right))] : keys(at);
		for (const key of allKeys) {
			add("input", [undefined], [{ setValue: text }, ...place, { input: key }, r(30), { getValue: true }, ...keys(K.undo), { getValue: true }]);
		}
	}
}

// 3. The cursor at every position, rendered at several widths (horizontal scroll), with and without focus.
const scrollTexts = [
	"0123456789abcdefghijklmnopqrstuvwxyz",
	"你好世界你好世界你好世界你好世界",
	"ab你cd好ef世gh界",
	"😀😀😀 emoji 👨‍👩‍👧 zwj 🇯🇵🇺🇸 flags",
	"ééé combining marks",
	"short",
	"",
	"tab\tand\tmore\ttabs",
	"\x1b[1mbold\x1b[22m and plain text here",
];
for (const text of scrollTexts) {
	for (const options of [undefined, { prompt: "你好> " }]) {
		const ops: Op[] = [{ setValue: text }, { focused: true }, ...keys(K.ctrlE)];
		for (let i = 0; i <= text.length + 1; i++) {
			for (const w of [1, 2, 3, 4, 5, 6, 9, 12, 20, 40]) ops.push(r(w));
			ops.push({ input: K.left });
		}
		add("input", [options], ops);
	}
	// Mouse press at every column.
	const ops: Op[] = [{ setValue: text }, ...keys(K.ctrlE), r(12)];
	for (let x = 0; x < 16; x++) ops.push({ mouse: { type: "press", button: "left", x, y: 0 } }, r(12));
	ops.push({ mouse: { type: "press", button: "left", x: 3, y: 1 } }, { mouse: { type: "click", button: "left", x: 3, y: 0 } });
	ops.push({ mouse: { type: "press", button: "right", x: 3, y: 0 } }, r(12));
	add("input", [undefined], ops);
}

// 4. Word moves and deletes from every position, both directions.
const wordTexts = [
	"hello world",
	"foo.bar",
	"path/to/file.ts:12:3",
	"  spaced   out  ",
	"don't stop, won't stop!",
	"snake_case camelCase kebab-case",
	"你好世界 test",
	"hello世界test",
	"a😀b 😀😀 c",
	"日本語のテキストを編集する",
	"สวัสดีครับ ยินดีต้อนรับ",
	"x = (a + b) * c; // done",
];
for (const text of wordTexts) {
	for (const [move, back] of [
		[K.altF, K.altB],
		[K.ctrlRight, K.ctrlLeft],
		[K.altRight, K.altLeft],
	]) {
		const ops: Op[] = [{ setValue: text }];
		for (let i = 0; i < 12; i++) ops.push({ input: move }, { getValue: true }, r(80));
		for (let i = 0; i < 12; i++) ops.push({ input: back }, r(80));
		add("input", [undefined], ops);
	}
	for (let i = 0; i <= text.length; i++) {
		const place: Op[] = [{ setValue: text }, ...keys(K.ctrlA), ...keys(...Array(i).fill(K.right))];
		add("input", [undefined], [...place, ...keys(K.ctrlW), { getValue: true }, r(80), ...keys(K.ctrlW, K.ctrlY), { getValue: true }]);
		add("input", [undefined], [...place, ...keys(K.altD), { getValue: true }, r(80), ...keys(K.altD, K.altDelete, K.ctrlY), { getValue: true }]);
	}
}

// 5. Kill ring: accumulation, prepend/append, yank-pop cycles, breaks.
const killSeqs: string[][] = [
	[K.ctrlW, K.ctrlW, K.ctrlY],
	[K.ctrlW, K.left, K.ctrlW, K.ctrlY, K.altY, K.altY],
	[K.ctrlU, K.ctrlY, K.ctrlY, K.altY],
	[K.ctrlA, K.ctrlK, K.ctrlY, K.ctrlY],
	[K.altB, K.ctrlK, K.ctrlW, K.ctrlY, K.altY],
	[K.ctrlW, "x", K.ctrlW, K.ctrlY, K.altY, K.altY, K.altY],
	[K.ctrlA, K.altD, K.altD, K.ctrlE, K.ctrlY],
	[K.altBackspace, K.altBackspace, KITTY.altBackspace, K.ctrlY, K.altY],
	[KITTY.ctrlW, KITTY.ctrlY, KITTY.altY, KITTY.ctrlU, KITTY.ctrlK, KITTY.altD],
	[K.ctrlY, K.altY],
	[K.ctrlW, K.ctrlY, K.altY],
	[K.ctrlW, K.ctrlB, K.ctrlW, K.ctrlE, K.ctrlY, K.altY, K.ctrlF, K.altY],
	[K.ctrlA, K.altD, K.ctrlE, K.ctrlW, K.ctrlY, K.altY, K.altY, K.undo, K.undo, K.undo],
	[K.ctrlW, K.ctrlW, K.ctrlW, K.ctrlW, K.ctrlW, K.ctrlY],
	[K.ctrlU, K.ctrlU, K.ctrlY],
	[K.ctrlK, K.ctrlY],
	[K.ctrlW, "\x1b[200~p\x1b[201~", K.ctrlW, K.ctrlY, K.altY],
];
for (const text of ["one two three four", "a😀b 你好 c", "foo.bar baz"]) {
	for (const seq of killSeqs) {
		add("input", [undefined], [{ setValue: text }, ...keys(K.ctrlE), ...seq.flatMap((k) => [{ input: k }, { getValue: true }]), r(40)]);
	}
}

// 6. Undo coalescing and every undoable edit.
const undoSeqs: Op[][] = [
	[...typed("hello world  again"), ...Array(8).fill({ input: K.undo })],
	[...typed("abc"), ...keys(K.backspace, K.backspace, K.undo, K.undo, K.undo)],
	[...typed("abc"), ...keys(K.ctrlA, K.delete, K.ctrlD, K.undo, K.undo, K.undo)],
	[...typed("abc def"), ...keys(K.left, K.left), ...typed("xy"), ...keys(K.right), ...typed("z"), ...Array(4).fill({ input: K.undo })],
	[...typed("abc"), { setValue: "replaced" }, ...keys(K.undo)],
	[...typed("a"), ...keys(KITTY.a, KITTY.A, KITTY.shiftA, KITTY.cyr, KITTY.emoji, KITTY.space, KITTY.altA, KITTY.release, KITTY.repeat, KITTY.lone), { getValue: true }, ...keys(K.undo, K.undo), { getValue: true }],
	[...keys("\x1b[200~one\r\ntwo\rthree\nfour\tfive\x1b[201~"), { getValue: true }, ...keys(K.undo), { getValue: true }],
	[...typed("x y"), ...keys(KITTY.undo, KITTY.undo), { getValue: true }],
	[...typed("ab"), ...keys(K.ctrlW, K.undo, K.ctrlU, K.undo, K.ctrlK, K.undo, K.altD, K.undo, K.ctrlY, K.undo)],
	[...typed("one"), ...keys(K.left), ...typed("  "), ...keys(K.undo), { getValue: true }],
	[...typed("a b"), ...keys(K.home), ...typed("c"), ...keys(K.end), ...typed("d"), ...keys(K.undo, K.undo), { getValue: true }],
	[...typed("a"), ...keys(K.right, K.left), ...typed("b"), ...keys(K.undo), { getValue: true }],
	[...typed("a"), { mouse: { type: "press", button: "left", x: 2, y: 0 } }, ...typed("b"), ...keys(K.undo), { getValue: true }],
];
for (const seq of undoSeqs) add("input", [undefined], [...seq, { getValue: true }, r(30)]);

// 7. Bracketed paste: in one input, split across inputs, with text before and after, nested markers, never closed.
const pastes: string[][] = [
	["\x1b[200~hello\x1b[201~"],
	["\x1b[200~multi\nline\r\ntext\rend\x1b[201~"],
	["\x1b[200~", "chunk one ", "chunk two", "\x1b[201~"],
	["\x1b[200~start", " middle ", "end\x1b[201~after"],
	["before\x1b[200~inside\x1b[201~"],
	["\x1b[200~a\x1b[201~b\x1b[200~c\x1b[201~"],
	["\x1b[200~tabs\tand\t\ttabs\x1b[201~"],
	["\x1b[200~😀 emoji 你好\x1b[201~"],
	["\x1b[200~\x1b[31mansi\x1b[39m\x1b[201~"],
	["\x1b[200~\x1b[200~double\x1b[201~"],
	["\x1b[200~never closed", "x", K.enter],
	["\x1b[200~\x1b[201~"],
	["\x1b[200~ends\x1b[201~\r"],
	["\x1b[200~x\x1b[201~\x1b[D\x1b[D"],
	["\x1b[200~part", "\x1b[201", "~tail"],
	["\x1b[200~\u0007\u0000ctl\x1b[201~"],
	["\x1b[200~" + "long ".repeat(40) + "\x1b[201~"],
];
for (const p of pastes) {
	for (const text of ["", "ab"]) {
		add("input", [undefined], [{ setValue: text }, ...keys(K.ctrlE, K.left), ...keys(...p), { getValue: true }, r(20), r(80), ...keys(K.undo), { getValue: true }]);
	}
}

// 8. Typed text one code unit at a time (emoji as lone surrogates), with renders between halves; control characters.
for (const text of ["a😀é", "👨‍👩‍👧", "🇯🇵x", "你好", "é", "\ud83d", "\ude00", "\ude00\ud83d", "x\ud83dy"]) {
	for (const options of [undefined, { placeholder: "ph" }]) {
		const ops: Op[] = [{ focused: true }];
		for (const op of typed(text)) ops.push(op, r(10), { getValue: true });
		ops.push(...keys(K.left), r(10), ...keys(K.left), r(10), ...keys(K.backspace), { getValue: true }, ...keys(K.right, K.delete), { getValue: true }, r(10));
		ops.push(...keys(K.enter));
		add("input", [options], ops);
	}
}
for (let c = 0; c < 0x20; c++) add("input", [undefined], [...typed("a"), { input: String.fromCharCode(c) }, { getValue: true }]);
for (const c of [0x7f, 0x80, 0x85, 0x9f, 0xa0, 0xad, 0x200b, 0xfeff]) {
	add("input", [undefined], [...typed("a"), { input: String.fromCharCode(c) }, { input: `x${String.fromCharCode(c)}y` }, { getValue: true }, r(10)]);
}
add("input", [undefined], [...keys("abc", "multi char", "with\nnewline", "x\x1b"), { getValue: true }]);

// 9. Submit, escape, setValue clamping, placeholders, kitty mode.
for (const options of inputOptions) {
	const ops: Op[] = [];
	for (const w of widths) ops.push(r(w));
	ops.push({ focused: true });
	for (const w of widths) ops.push(r(w));
	ops.push(...typed("typed"), r(12), ...keys(K.ctrlU), r(12), { focused: false }, r(12));
	ops.push(...keys(K.enter, "\n", KITTY.enter, KITTY.kpEnter, K.escape, KITTY.escape, K.ctrlC, KITTY.ctrlC));
	add("input", [options], ops);
}
add("input", [undefined], [{ setValue: "abcdef" }, ...keys(K.ctrlE), { setValue: "ab" }, ...typed("X"), { getValue: true }, { setValue: "" }, ...typed("Y"), { getValue: true }]);
add("input", [undefined], [{ kitty: true }, ...keys(K.altBackspace, "\x1bb", "\x1bf", "\x1bd", "\x1by"), ...typed("kitty on"), ...keys(...Object.values(KITTY)), { getValue: true }, r(40)]);
add("input", [undefined], [{ kitty: true }, ...typed("one two"), ...keys(K.ctrlW, K.altBackspace, K.ctrlY, KITTY.altBackspace, KITTY.ctrlY, KITTY.altY, K.altY), { getValue: true }]);
add("settingsList", [settingSets.real, 5, testTheme, { enableSearch: true }], [{ kitty: true }, ...keys(KITTY.a, KITTY.down, KITTY.enter, KITTY.space, " ", KITTY.escape), r(50)]);
add("selectList", [itemSets.twelve, 5, undefined, undefined], [{ kitty: true }, ...keys(KITTY.down, KITTY.up, KITTY.up, KITTY.enter, KITTY.escape, "\x1b[6;1~", "\x1b[57421u"), r(50)]);

writeFileSync(join(import.meta.dirname, "../list-input-rs/inputs.jsonl"), `${lines.join("\n")}\n`);
console.log(`${lines.length} cases`);
