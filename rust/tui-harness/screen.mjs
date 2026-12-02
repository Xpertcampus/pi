// Screen model for the TUI harness: one pinned emulator (@xterm/headless 5.5.0, what pi-tui's tests use)
// for record and replay. Reads JSON lines on stdin, answers each with one JSON line on stdout:
//   {"w": "<base64 bytes>"}       feed pty output                -> {}
//   {"resize": [cols, rows]}                                     -> {}
//   {"text": 1}                   viewport rows and cursor       -> {"rows": [...], "cursor": [row, col]}
//   {"snap": 1}                   full state (see snapshot())    -> {...}
// Usage: node screen.mjs <cols> <rows>
import { createRequire } from "node:module";
import { createInterface } from "node:readline";

const root = new URL("../../", import.meta.url).pathname;
const { Terminal } = createRequire(`${root}packages/tui/package.json`)("@xterm/headless");

const [cols, rows] = process.argv.slice(2).map(Number);
const term = new Terminal({ cols, rows, scrollback: 10000, allowProposedApi: true });
let title = "";
term.onTitleChange((t) => (title = t));

function color(isDefault, isPalette, value) {
	if (isDefault) return null;
	if (isPalette) return `p${value}`;
	return `#${value.toString(16).padStart(6, "0")}`;
}

function cellAttrs(c) {
	const a = [];
	const fg = color(c.isFgDefault(), c.isFgPalette(), c.getFgColor());
	const bg = color(c.isBgDefault(), c.isBgPalette(), c.getBgColor());
	if (fg) a.push(`fg=${fg}`);
	if (bg) a.push(`bg=${bg}`);
	for (const [name, on] of [
		["bold", c.isBold()],
		["dim", c.isDim()],
		["italic", c.isItalic()],
		["underline", c.isUnderline()],
		["inverse", c.isInverse()],
		["strike", c.isStrikethrough()],
		["blink", c.isBlink()],
		["invisible", c.isInvisible()],
		["overline", c.isOverline()],
	]) {
		if (on) a.push(name);
	}
	const urlId = c.extended?.urlId;
	if (urlId) a.push(`link=${term._core._oscLinkService.getLinkData(urlId)?.uri ?? "?"}`);
	return a.join(" ");
}

// Runs of equal non-default attributes on one row: "start-end attrs" (end inclusive, in cells).
function attrRuns(line) {
	const runs = [];
	let start = 0;
	let prev = null;
	const cell = line.getCell(0);
	for (let x = 0; x <= term.cols; x++) {
		const key = x < term.cols ? cellAttrs(line.getCell(x, cell)) : null;
		if (key !== prev) {
			if (prev) runs.push(`${start}-${x - 1} ${prev}`);
			start = x;
			prev = key;
		}
	}
	return runs;
}

function viewport() {
	const buf = term.buffer.active;
	const out = [];
	for (let y = 0; y < term.rows; y++) out.push(buf.getLine(buf.baseY + y)?.translateToString(true) ?? "");
	return out;
}

function snapshot() {
	const buf = term.buffer.active;
	const attrs = [];
	for (let y = 0; y < term.rows; y++) {
		const runs = attrRuns(buf.getLine(buf.baseY + y));
		if (runs.length) attrs.push(`${y + 1}: ${runs.join("; ")}`);
	}
	const scrollback = [];
	if (buf.type === "normal") for (let y = 0; y < buf.baseY; y++) scrollback.push(buf.getLine(y).translateToString(true));
	const m = term.modes;
	const mouse = term._core.coreMouseService;
	const modes = [
		m.bracketedPasteMode && "bracketed-paste",
		m.mouseTrackingMode !== "none" && `mouse=${m.mouseTrackingMode}`,
		mouse.activeEncoding !== "DEFAULT" && `mouse-encoding=${mouse.activeEncoding}`,
		m.sendFocusMode && "focus-events",
		!m.wraparoundMode && "no-autowrap",
		m.applicationCursorKeysMode && "app-cursor",
		m.applicationKeypadMode && "app-keypad",
		m.insertMode && "insert",
		m.originMode && "origin",
	].filter(Boolean);
	return {
		size: `${term.cols}x${term.rows}`,
		active: buf.type,
		cursor: [buf.cursorY + 1, buf.cursorX + 1, term._core.coreService.isCursorHidden ? "hidden" : "visible"],
		modes,
		title,
		rows: viewport(),
		attrs,
		scrollback,
	};
}

const lines = createInterface({ input: process.stdin });
const reply = (o) => process.stdout.write(`${JSON.stringify(o)}\n`);
// Requests are handled in order: a write's reply waits for xterm to have parsed it.
let queue = Promise.resolve();
lines.on("line", (line) => {
	const req = JSON.parse(line);
	queue = queue.then(
		() =>
			new Promise((done) => {
				if (req.w !== undefined) term.write(Buffer.from(req.w, "base64"), () => done(reply({})));
				else if (req.resize) {
					term.resize(...req.resize);
					done(reply({}));
				} else if (req.text) {
					const b = term.buffer.active;
					done(reply({ rows: viewport(), cursor: [b.cursorY + 1, b.cursorX + 1] }));
				} else if (req.snap) done(reply(snapshot()));
				else done(reply({ error: `unknown request ${line}` }));
			}),
	);
});
