// Writes rust/terminal-image-state-rs/inputs.jsonl: the cases `record --inputs` runs through wrap.ts. Rerun after
// editing: node rust/terminal-image-wrap/gen-inputs.ts
//
// 1. Every branch of `detectCapabilities` (each terminal's env, tmux probe answers, PI_* overrides, win32), through
//    `detectCapabilities`, `getCapabilities` and `getTerminalColorMode`, and the programmatic overrides and cache.
// 2. Cell dimensions, `allocateImageId` with scripted `Math.random`, the Kitty registry (eviction after 1000).
// 3. `renderImage` for Kitty and iTerm2 at many widths, heights and cell sizes; each Kitty result cropped at every
//    hidden/visible split and turned into a placement; hand-made and malformed Kitty and iTerm2 lines.
// 4. `Image` with each protocol, each mime type, the transcoder, the fallback and its truncation, render caching.

import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { type Op, type Setup, terminalImage } from "./wrap.ts";

const out: string[] = [];
const seen = new Set<string>();
function add(setup: Setup, ops: Op[]): void {
	const line = JSON.stringify({ fn: "terminalImage", args: [setup, ops] });
	if (seen.has(line)) return;
	seen.add(line);
	out.push(line);
}

// 1. Capabilities.
const caps: Op[] = [{ op: "detectCapabilities" }, { op: "getCapabilities" }, { op: "getTerminalColorMode" }];
const terminals: Record<string, string>[] = [
	{},
	{ TERM: "xterm-256color" },
	{ TERM: "xterm-256color", COLORTERM: "truecolor" },
	{ COLORTERM: "24bit" },
	{ COLORTERM: "TrueColor" },
	{ COLORTERM: "yes" },
	{ TERM: "xterm-direct" },
	{ TERM: "XTERM-DIRECT" },
	{ TMUX: "/tmp/tmux-501/default,1,0" },
	{ TMUX: "/tmp/tmux-501/default,1,0", COLORTERM: "truecolor" },
	{ TMUX: "/tmp/tmux-501/default,1,0", WT_SESSION: "x", TERM_PROGRAM: "WarpTerminal", KITTY_WINDOW_ID: "1" },
	{ TMUX: "" },
	{ TERM: "tmux-256color" },
	{ TERM: "tmux-direct" },
	{ TERM: "screen" },
	{ TERM: "screen.xterm-256color", COLORTERM: "24bit", KITTY_WINDOW_ID: "1" },
	{ TERM_PROGRAM: "herdr", KITTY_WINDOW_ID: "3" },
	{ TERM_PROGRAM: "Herdr", COLORTERM: "truecolor" },
	{ TERM_PROGRAM: "rex" },
	{ TERM_PROGRAM: "orca" },
	{ TERM_PROGRAM: "orca", ORCA_IMAGE_PROTOCOL: "kitty" },
	{ TERM_PROGRAM: "orca", ORCA_IMAGE_PROTOCOL: "KITTY" },
	{ KITTY_WINDOW_ID: "1" },
	{ KITTY_WINDOW_ID: "" },
	{ TERM_PROGRAM: "kitty" },
	{ TERM_PROGRAM: "ghostty" },
	{ TERM: "xterm-ghostty" },
	{ GHOSTTY_RESOURCES_DIR: "/Applications/Ghostty.app/Contents/Resources/ghostty", CMUX_WORKSPACE_ID: "1" },
	{ WEZTERM_PANE: "0" },
	{ TERM_PROGRAM: "WezTerm" },
	{ TERM_PROGRAM: "WarpTerminal" },
	{ WARP_SESSION_ID: "abc" },
	{ WARP_TERMINAL_SESSION_UUID: "123e4567" },
	{ ITERM_SESSION_ID: "w0t0p0:1" },
	{ TERM_PROGRAM: "iTerm.app" },
	{ WT_SESSION: "guid" },
	{ TERM_PROGRAM: "alacritty" },
	{ TERM: "alacritty" },
	{ TERM: "xterm-256color", ALACRITTY_WINDOW_ID: "42" },
	{ TERM_PROGRAM: "vscode" },
	{ TERM_PROGRAM: "zed" },
	{ TERMINAL_EMULATOR: "JetBrains-JediTerm" },
	{ TERM_PROGRAM: "Apple_Terminal", TERM: "xterm-256color" },
	{ TERM_PROGRAM: "İTERM.APP" },
];
const overrides: Record<string, string>[] = [
	{},
	{ PI_HYPERLINKS: "1" },
	{ PI_HYPERLINKS: "0" },
	{ PI_HYPERLINKS: "true" },
	{ PI_IMAGE_PROTOCOL: "kitty" },
	{ PI_IMAGE_PROTOCOL: "ITERM2" },
	{ PI_IMAGE_PROTOCOL: "none" },
	{ PI_IMAGE_PROTOCOL: "0" },
	{ PI_IMAGE_PROTOCOL: "sixel" },
	{ PI_TRUE_COLOR: "1" },
	{ PI_TRUE_COLOR: "0" },
	{ PI_TRUE_COLOR: "" },
	{ PI_HYPERLINKS: "0", PI_IMAGE_PROTOCOL: "iterm2", PI_TRUE_COLOR: "0" },
];
const probes: (string | null | undefined)[] = [undefined, "hyperlinks", "RGB, hyperlinks ,extkeys\n", "RGB,clipboard", "", "HYPERLINKS", "\u00a0hyperlinks\ufeff"];
for (const env of terminals) {
	const tmux = "TMUX" in env || env.TERM?.startsWith("tmux");
	for (const o of overrides) {
		for (const platform of [undefined, "win32", "linux"]) {
			for (const probe of tmux && Object.keys(o).length === 0 ? probes : [tmux ? "hyperlinks" : undefined]) {
				add({ env: { ...env, ...o }, platform, tmux: probe }, caps);
			}
		}
	}
	add({ env }, [{ op: "detectCapabilities", forwards: true }, { op: "detectCapabilities", forwards: false }, { op: "getCapabilities" }]);
}
add({ env: { TMUX: "1" }, tmux: null }, caps);

// Programmatic overrides and the cache.
const kittyCaps = { images: "kitty", trueColor: true, hyperlinks: true } as const;
const nullCaps = { images: null, trueColor: false, hyperlinks: false } as const;
for (const env of [{}, { TMUX: "1" }, { KITTY_WINDOW_ID: "1" }, { TMUX: "1", PI_HYPERLINKS: "0" }, { ITERM_SESSION_ID: "1", PI_TRUE_COLOR: "0" }]) {
	for (const tmux of ["hyperlinks", "RGB"]) {
		const seq: Op[] = [
			{ op: "getCapabilities" },
			{ op: "setCapabilityOverrides", overrides: { hyperlinks: false } },
			{ op: "getCapabilities" },
			{ op: "setCapabilityOverrides", overrides: { hyperlinks: false } },
			{ op: "getCapabilities" },
			{ op: "setCapabilityOverrides", overrides: { hyperlinks: true, images: "iterm2" } },
			{ op: "getCapabilities" },
			{ op: "getTerminalColorMode" },
			{ op: "setCapabilityOverrides", overrides: { trueColor: true } },
			{ op: "getTerminalColorMode" },
			{ op: "setCapabilities", caps: nullCaps },
			{ op: "getCapabilities" },
			{ op: "setCapabilityOverrides", overrides: { trueColor: true } },
			{ op: "getCapabilities" },
			{ op: "setCapabilityOverrides", overrides: {} },
			{ op: "getCapabilities" },
			{ op: "resetCapabilitiesCache" },
			{ op: "getCapabilities" },
			{ op: "setCapabilityOverrides", overrides: { images: null } },
			{ op: "getCapabilities" },
			{ op: "getTerminalColorMode", caps: kittyCaps },
			{ op: "getTerminalColorMode", caps: nullCaps },
		];
		add({ env, tmux }, seq);
		for (let i = 1; i < seq.length; i += 3) add({ env, tmux }, seq.slice(i, i + 6));
	}
}
const undef = { $undefined: true } as unknown as undefined;
add({ env: { KITTY_WINDOW_ID: "1" } }, [
	{ op: "setCapabilityOverrides", overrides: { images: undef, trueColor: false } },
	{ op: "getCapabilities" },
	{ op: "setCapabilityOverrides", overrides: { images: undef, trueColor: false } },
	{ op: "getCapabilities" },
	{ op: "setCapabilityOverrides", overrides: { trueColor: false, hyperlinks: undef } },
	{ op: "getCapabilities" },
]);

// 2. Cell dimensions and image ids.
add({ env: {} }, [{ op: "getCellDimensions" }, { op: "setCellDimensions", dims: { widthPx: 7, heightPx: 15 } }, { op: "getCellDimensions" }]);
for (const random of [[0], [0.5], [0.999999999999], [0.9999999999999999], [1e-10, 0.25, 0.75], [], [0.123456789, 0.987654321]]) {
	add({ env: {}, random }, [{ op: "allocateImageId" }, { op: "allocateImageId" }, { op: "allocateImageId" }]);
}

// 3. The Kitty registry, renderImage, crops and placements.
const meta = (imageId: number, columns: number, rows: number, widthPx: number, heightPx: number) => ({ imageId, columns, rows, widthPx, heightPx });
const kitty = (controls: string, data = "AAAA") => `\x1b_G${controls};${data}\x1b\\`;
const big = "A".repeat(8192);
const chunked = (controls: string, data: string) => {
	const chunks: string[] = [];
	for (let i = 0; i < data.length; i += 4096) {
		const last = i + 4096 >= data.length;
		chunks.push(i === 0 ? kitty(`${controls},m=1`, data.slice(i, i + 4096)) : kitty(last ? "m=0" : "m=1", data.slice(i, i + 4096)));
	}
	return chunks.join("");
};
const lines = [
	kitty("a=T,f=100,q=2,C=1,c=3,r=3,i=42"),
	kitty("a=T,f=100,q=2,c=3,i=42"),
	kitty("a=T,f=100,q=2,c=3,r=0,i=42"),
	kitty("a=T,f=100,q=2,r=5"),
	kitty("i=42"),
	kitty("i=7,c=2"),
	kitty("a=T,i=042,c=1"),
	kitty("a=T,i=4x2"),
	kitty("i=99,r=2"),
	`left ${kitty("a=T,f=100,q=2,C=1,c=3,r=3,i=42")} right`,
	`\x1b[31m日本😀 ${kitty("a=T,f=100,q=2,C=1,c=3,r=3,i=42,y=1,h=5,x=2,w=3,X=1,Y=1,U=1,z=-1,P=1,Q=2,H=3,V=4,p=9,s=100,v=100")}\x1b[0m`,
	`left ${chunked("a=T,f=100,q=2,C=1,c=3,r=3,i=42", big)} right`,
	chunked("a=T,f=100,q=2,c=3,r=3,i=42", "B".repeat(12000)),
	"\x1b_Ga=T,f=100,q=2,c=3,r=3,i=42,m=1;AAAA\x1b\\x\x1b_Gm=0;AAAA\x1b\\",
	"\x1b_Ga=T,f=100,q=2,c=3,r=3,i=42,m=1;AAAA\x1b\\\x1b_Gm=0AAAA\x1b\\",
	"\x1b_Ga=T,f=100,q=2,c=3,r=3,i=42,m=1;AAAA\x1b\\\x1b_Gm=1;AAAA\x1b\\",
	"\x1b_Ga=T,c=3,r=3,i=42;AAAA",
	"\x1b_Ga=T,c=3,r=3,i=42",
	"no image here",
	"",
	"\x1b]1337;File=inline=1;size=3;width=10;height=auto:AAAA\x07",
	"\x1b[4A\x1b]1337;File=inline=1;size=3;width=10;height=auto:AAAA\x07",
	"ab\x1b[12A\x1b]1337;File=inline=1;size=3;width=auto:AAAA\x07",
	"\x1b]1337;File=inline=1;size=3;width=50%;height=2:AAAA\x07",
	"x\x1b]1337;File=width=7:AAAA\x07",
	"日本\x1b]1337;File=inline=1;width=7;preserveAspectRatio=0:AAAA\x07",
];
const lineOps = (line: string): Op[] => [
	{ op: "getKittyImageMetadata", line },
	{ op: "getKittyImagePlacementRows", line },
	{ op: "getKittyImagePlacement", line },
	{ op: "getImageLineExtent", line },
];
const crops: [number, number][] = [[0, 1], [0, 3], [0, 9], [1, 1], [1, 2], [2, 1], [2, 5], [3, 1], [-1, 1], [0, 0], [1, -1], [0.5, 1.5]];
for (const line of lines) {
	add({ env: {} }, lineOps(line));
	add({ env: {} }, [
		{ op: "registerKittyImageMetadata", metadata: meta(42, 3, 3, 100, 100) },
		{ op: "registerKittyImageMetadata", metadata: meta(7, 2, 1, 100, 50) },
		...lineOps(line),
		...crops.flatMap(([hiddenRows, visibleRows]): Op[] => {
			const crop = { op: "cropKittyImageLine", line, hiddenRows, visibleRows } as const;
			return [crop];
		}),
		{ op: "getMaxKittyImageRows" },
	]);
}
for (const m of [meta(42, 3, 3, 100, 100), meta(42, 5, 7, 3840, 2160), meta(42, 1, 1, 1, 1), meta(42, 2, 4, 0, 0), meta(42, 2, 3, 99, 101), meta(42, 4, 6, 1000, 333)]) {
	const line = kitty("a=T,f=100,q=2,C=1,c=3,r=3,i=42");
	add({ env: {} }, [
		{ op: "registerKittyImageMetadata", metadata: m },
		...lineOps(line),
		...[0, 1, 2, 3, 4, 5, 6].flatMap((h) => [1, 2, 3, 4, 8].map((v): Op => ({ op: "cropKittyImageLine", line, hiddenRows: h, visibleRows: v }))),
	]);
}
add({ env: {} }, [
	{ op: "registerKittyImageMetadata", metadata: meta(42, 3, 3, 100, 100) },
	{ op: "getKittyImagePlacement", line: kitty("i=42") },
	{ op: "registerKittyImageMetadata", metadata: meta(43, 3, 9, 100, 100) },
	{ op: "getKittyImagePlacement", line: kitty("i=42") },
	{ op: "registerKittyImageMetadata", metadata: meta(42, 3, 2, 100, 100) },
	{ op: "getKittyImagePlacement", line: kitty("i=42") },
	{ op: "getKittyImagePlacement", line: kitty("i=43") },
	{ op: "getMaxKittyImageRows" },
]);
// Eviction: the 1001st registration drops the oldest.
for (const reregister of [false, true]) {
	const ops: Op[] = [];
	for (let id = 1; id <= 1001; id++) {
		ops.push({ op: "registerKittyImageMetadata", metadata: meta(id, 1, (id % 7) + 1, 10, 10) });
		if (reregister && id === 500) ops.push({ op: "registerKittyImageMetadata", metadata: meta(1, 1, 1, 10, 10) });
	}
	for (const id of [1, 2, 3, 500, 1001]) ops.push({ op: "getKittyImageMetadata", line: kitty(`i=${id}`) });
	ops.push({ op: "getMaxKittyImageRows" });
	add({ env: {} }, ops);
}

const cells = [
	{ widthPx: 9, heightPx: 18 },
	{ widthPx: 10, heightPx: 10 },
	{ widthPx: 10, heightPx: 20 },
	{ widthPx: 7, heightPx: 15 },
	{ widthPx: 1, heightPx: 1 },
	{ widthPx: 16, heightPx: 34 },
];
const dimsList = [
	{ widthPx: 100, heightPx: 100 },
	{ widthPx: 1200, heightPx: 12 },
	{ widthPx: 12, heightPx: 1200 },
	{ widthPx: 1920, heightPx: 1080 },
	{ widthPx: 800, heightPx: 600 },
	{ widthPx: 1, heightPx: 1 },
	{ widthPx: 0, heightPx: 0 },
	{ widthPx: 333, heightPx: 777 },
];
const widths = [1, 2, 3, 7, 10, 33, 60, 80, 1.5];
const heights = [undefined, 1, 2, 5, 12, 40];
for (const capsSet of [kittyCaps, { images: "iterm2", trueColor: true, hyperlinks: true } as const, nullCaps]) {
	for (const cell of cells) {
		for (const dims of dimsList) {
			const ops: Op[] = [{ op: "setCapabilities", caps: capsSet }, { op: "setCellDimensions", dims: cell }];
			for (const maxWidthCells of widths) {
				for (const maxHeightCells of heights) {
					ops.push({ op: "renderImage", data: "AAAA", dims, options: { maxWidthCells, maxHeightCells, imageId: 42, moveCursor: false } });
				}
			}
			add({ env: {} }, ops);
		}
	}
}
for (const options of [undefined, {}, { moveCursor: true }, { moveCursor: false }, { imageId: 5 }, { preserveAspectRatio: false }, { preserveAspectRatio: true, maxWidthCells: 4 }]) {
	for (const capsSet of [kittyCaps, { images: "iterm2", trueColor: true, hyperlinks: true } as const, nullCaps]) {
		add({ env: {} }, [{ op: "setCapabilities", caps: capsSet }, { op: "renderImage", data: "iVBORw0KGgo=", dims: { widthPx: 20, heightPx: 20 }, options }, { op: "getMaxKittyImageRows" }]);
	}
	add({ env: { KITTY_WINDOW_ID: "1" } }, [{ op: "renderImage", data: big, dims: { widthPx: 640, heightPx: 480 }, options }]);
	add({ env: { TERM_PROGRAM: "iTerm.app" } }, [{ op: "renderImage", data: "AAA=", dims: { widthPx: 640, heightPx: 480 }, options }]);
	add({ env: {} }, [{ op: "renderImage", data: "AAAA", dims: { widthPx: 640, heightPx: 480 }, options }]);
}
// Crop and place each rendered Kitty image at every split.
for (const cell of cells.slice(0, 4)) {
	for (const dims of dimsList.slice(0, 5)) {
		for (const maxWidthCells of [3, 10, 60]) {
			// The 8 KiB payload only once: every crop op repeats the line.
			for (const data of cell === cells[0] && dims === dimsList[0] && maxWidthCells === 3 ? ["AAAA", big] : ["AAAA"]) {
				const setup: Setup = { env: {} };
				const render: Op[] = [
					{ op: "setCapabilities", caps: kittyCaps },
					{ op: "setCellDimensions", dims: cell },
					{ op: "renderImage", data, dims, options: { maxWidthCells, maxHeightCells: 12, imageId: 42, moveCursor: false } },
				];
				const [, result] = terminalImage(setup, render)[0] as [string, { sequence: string; rows: number }];
				const ops: Op[] = [...render];
				for (let h = 0; h <= result.rows; h++) {
					for (let v = 1; v <= result.rows - h + 1; v++) {
						const cropped = `pre ${terminalImage(setup, [...render, { op: "cropKittyImageLine", line: result.sequence, hiddenRows: h, visibleRows: v }])[1]![1]} post`;
						ops.push({ op: "cropKittyImageLine", line: result.sequence, hiddenRows: h, visibleRows: v }, ...lineOps(cropped));
					}
				}
				add(setup, ops);
			}
		}
	}
}

// 4. Image.
const png = (w: number, h: number) => {
	const b = Buffer.alloc(33);
	Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13]).copy(b);
	b.write("IHDR", 12, "ascii");
	b.writeUInt32BE(w, 16);
	b.writeUInt32BE(h, 20);
	return b.toString("base64");
};
const jpeg = (w: number, h: number) => {
	const b = Buffer.from([0xff, 0xd8, 0xff, 0xe0, 0, 4, 0, 0, 0xff, 0xc0, 0, 17, 8, 0, 0, 0, 0, 3, 0, 0, 0, 0]);
	b.writeUInt16BE(h, 13);
	b.writeUInt16BE(w, 15);
	return b.toString("base64");
};
const gif = (w: number, h: number) => {
	const b = Buffer.alloc(13);
	b.write("GIF89a", 0, "ascii");
	b.writeUInt16LE(w, 6);
	b.writeUInt16LE(h, 8);
	return b.toString("base64");
};
const webp = (w: number, h: number) => {
	const b = Buffer.alloc(30);
	b.write("RIFF", 0, "ascii");
	b.write("WEBPVP8X", 8, "ascii");
	b.writeUIntLE(w - 1, 24, 3);
	b.writeUIntLE(h - 1, 27, 3);
	return b.toString("base64");
};
const sources: [string, string][] = [
	[png(640, 480), "image/png"],
	[png(20, 2000), "image/png"],
	[png(3000, 40), "image/png"],
	[jpeg(1024, 768), "image/jpeg"],
	[gif(32, 32), "image/gif"],
	[webp(500, 300), "image/webp"],
	["AAAA", "image/png"],
	["AAAA", "image/bmp"],
	["", "image/png"],
];
const themes: [string, string][] = [["", ""], ["\x1b[33m", "\x1b[0m"], ["\x1b[2m", "\x1b[22m"]];
const imageCaps = [kittyCaps, { images: "iterm2", trueColor: true, hyperlinks: true } as const, nullCaps, { images: null, trueColor: true, hyperlinks: true } as const];
const renderWidths = [0, 1, 2, 3, 4, 10, 12, 40, 62, 80, 120];
const home = "/Users/pi";
for (const capsSet of imageCaps) {
	for (const [data, mimeType] of sources) {
		for (const options of [undefined, { maxWidthCells: 10 }, { maxHeightCells: 3 }, { imageId: 9, filename: `${home}/shots/a b#1.png` }, { filename: "relative/pic.png", maxWidthCells: 200 }]) {
			const ops: Op[] = [
				{ op: "setCapabilities", caps: capsSet },
				{ op: "newImage", data, mimeType, theme: themes[1]!, options },
				{ op: "getImageId", image: 0 },
			];
			for (const width of renderWidths) ops.push({ op: "render", image: 0, width });
			ops.push({ op: "render", image: 0, width: 120 }, { op: "getImageId", image: 0 }, { op: "getMaxKittyImageRows" });
			add({ env: { HOME: home }, random: [0.25, 0.5] }, ops);
		}
		add({ env: { HOME: home } }, [
			{ op: "setCapabilities", caps: capsSet },
			{ op: "newImage", data, mimeType, theme: themes[2]!, dims: { widthPx: 10, heightPx: 100 } },
			{ op: "render", image: 0, width: 12 },
			{ op: "setCellDimensions", dims: { widthPx: 10, heightPx: 20 } },
			{ op: "render", image: 0, width: 12 },
			{ op: "invalidate", image: 0 },
			{ op: "render", image: 0, width: 12 },
			{ op: "render", image: 3, width: 12 },
			{ op: "getImageId", image: 1 },
			{ op: "invalidate", image: -1 },
		]);
	}
}
// Images on detected terminals, with the transcoder.
const converted = png(300, 200);
for (const env of [{ KITTY_WINDOW_ID: "1" }, { TERM_PROGRAM: "iTerm.app" }, {}, { TMUX: "1" }, { WT_SESSION: "1" }, { TERM_PROGRAM: "ghostty", PI_IMAGE_PROTOCOL: "none" }]) {
	for (const [data, mimeType] of sources) {
		for (const pngs of [undefined, { [data]: converted }, { [data]: null }, { [data]: "" }, { other: converted }]) {
			add({ env: { ...env, HOME: home }, tmux: "hyperlinks", random: [0.75] }, [
				{ op: "setImageTranscoder", pngs },
				{ op: "newImage", data, mimeType, theme: themes[0]!, options: { filename: `${home}/x.png` } },
				{ op: "newImage", data, mimeType, theme: themes[0]! },
				{ op: "render", image: 0, width: 40 },
				{ op: "render", image: 1, width: 40 },
				{ op: "render", image: 0, width: 30 },
				{ op: "setImageTranscoder", pngs: { [data]: converted } },
				{ op: "render", image: 0, width: 20 },
				{ op: "newImage", data, mimeType, theme: themes[0]! },
				{ op: "render", image: 2, width: 40 },
				{ op: "setImageTranscoder" },
				{ op: "newImage", data, mimeType, theme: themes[0]! },
				{ op: "render", image: 3, width: 40 },
			]);
		}
	}
}
// pngCache holds 32 entries, least recently used first.
{
	const pngs: Record<string, string> = {};
	const ops: Op[] = [];
	for (let i = 0; i < 40; i++) pngs[gif(i + 1, 10)] = png(i + 1, 10);
	ops.push({ op: "setCapabilities", caps: kittyCaps }, { op: "setImageTranscoder", pngs });
	const order = [...Array(40).keys(), 0, 5, 39, 7, 8, 0, 1, 2];
	order.forEach((i, k) => ops.push({ op: "newImage", data: gif(i + 1, 10), mimeType: "image/gif", theme: themes[0]! }, { op: "render", image: k, width: 20 }));
	add({ env: {}, random: [0.1] }, ops);
}

// Fallback text: home shortening, hyperlinks, file URLs.
const filenames = [
	undefined,
	"",
	"pic.png",
	"relative/pic.png",
	`${home}/shots/pic.png`,
	home,
	`${home}\\win\\pic.png`,
	`${home}x/pic.png`,
	"/tmp/a b/c#d?e%f[g]^`{|}~\"<>\\.png",
	"/tmp/ünï cödé/😀.png",
	"/tmp/./a/../b//c.png",
	"/tmp/dir/",
	"/tmp/tab\there\nnl\r.png",
	"/",
	"C:\\Users\\pi\\pic.png",
	`/tmp/${"long-directory-name-".repeat(30)}x.png`,
];
for (const hyperlinks of [false, true]) {
	for (const HOME of [home, "", "/", `${home}/`]) {
		add({ env: { HOME } }, [
			{ op: "setCapabilities", caps: { images: null, trueColor: false, hyperlinks } },
			...filenames.map((filename): Op => ({ op: "imageFallback", mimeType: "image/png", filename })),
			{ op: "imageFallback", mimeType: "image/jpeg", dims: { widthPx: 1280, heightPx: 720 }, filename: `${home}/a.jpg` },
			{ op: "imageFallback", mimeType: "", dims: { widthPx: 0.5, heightPx: -1 } },
		]);
	}
	for (const width of [10, 20, 40, 41, 80, 400]) {
		add({ env: { HOME: home } }, [
			{ op: "setCapabilities", caps: { images: null, trueColor: false, hyperlinks } },
			...filenames.map((filename): Op => ({ op: "newImage", data: "AAAA", mimeType: "image/png", theme: themes[1]!, options: { filename }, dims: { widthPx: 1280, heightPx: 720 } })),
			...filenames.map((_, image): Op => ({ op: "render", image, width })),
		]);
	}
}
add({ env: {} }, [{ op: "imageFallback", mimeType: "image/png", filename: "/home/pi/a.png" }, { op: "getCapabilities" }]);
add({ env: { TERM_PROGRAM: "vscode", HOME: join("/home", "pi") } }, [{ op: "imageFallback", mimeType: "image/png", filename: "/home/pi/a.png" }]);

writeFileSync(new URL("../terminal-image-state-rs/inputs.jsonl", import.meta.url), `${out.join("\n")}\n`);
console.log(`${out.length} cases`);
