// Plain-data entry points of pi-tui's `Markdown` component (`components/markdown.ts`) and of the `marked` 18.0.11
// parser it configures (with `marked-cjk-friendly`'s `emStrong` and the LaTeX extensions), for recording their Rust
// port (ADR-015, ADR-016). A scaffold: deleted at the lift. Theme functions are data: `[before, after]` wraps the text.
//
// markdown.ts keeps its parser in a module-level constant it does not export, so `lex` reads the tokens the component
// itself parsed (its private `cachedTokens`) rather than re-creating the parser: they are exactly `markdownParser.lexer`
// on the tab-expanded text, after `trimPartialClosingFences` and `removeHtmlCommentBlocks`.
//
// Inputs are checked strictly (a scaffold boundary): wrong shapes, non-integer or negative widths and strings with lone
// surrogates throw before the component runs, so the port need not reproduce JS coercions nobody calls it with.

import { Markdown, type MarkdownTheme } from "../../packages/tui/src/components/markdown.ts";
import { resetCapabilitiesCache, setCapabilities } from "../../packages/tui/src/terminal-image.ts";

/** A theme function as data: `text` becomes `before + text + after`; missing: `text` unchanged. */
export type Wrap = [string, string];

/** `MarkdownTheme` as data. `highlightCode` returns each code line as `before + lang + "|" + line + after`. */
export interface Theme {
	readonly heading?: Wrap;
	readonly link?: Wrap;
	readonly linkUrl?: Wrap;
	readonly code?: Wrap;
	readonly codeBlock?: Wrap;
	readonly codeBlockBorder?: Wrap;
	readonly quote?: Wrap;
	readonly quoteBorder?: Wrap;
	readonly hr?: Wrap;
	readonly listBullet?: Wrap;
	readonly bold?: Wrap;
	readonly italic?: Wrap;
	readonly strikethrough?: Wrap;
	readonly underline?: Wrap;
	readonly highlightCode?: Wrap;
	readonly codeBlockIndent?: string;
}

/** `DefaultTextStyle` as data. */
export interface TextStyle {
	readonly color?: Wrap;
	readonly bgColor?: Wrap;
	readonly bold?: boolean;
	readonly italic?: boolean;
	readonly strikethrough?: boolean;
	readonly underline?: boolean;
}

/**
 * Constructor arguments and `MarkdownOptions` as data. `transform` is a template: `{text}` and `{width}` are replaced.
 * `hyperlinks` is the terminal capability links read (default false).
 */
export interface Options {
	readonly paddingX?: number;
	readonly paddingY?: number;
	readonly defaultTextStyle?: TextStyle;
	readonly preserveOrderedListMarkers?: boolean;
	readonly preserveBackslashEscapes?: boolean;
	readonly renderLatex?: boolean;
	readonly transform?: string;
	readonly hyperlinks?: boolean;
}

/** One step: `render(width)`, `setText(text)` or `invalidate()`. */
export interface Op {
	readonly render?: number;
	readonly setText?: string;
	readonly invalidate?: boolean;
}

/** `["render", lines]`, `["highlight", code, lang | null]` and `["transform", source, width]`, in order. */
export type Event = unknown[];

const THEME_KEYS = [
	"heading",
	"link",
	"linkUrl",
	"code",
	"codeBlock",
	"codeBlockBorder",
	"quote",
	"quoteBorder",
	"hr",
	"listBullet",
	"bold",
	"italic",
	"strikethrough",
	"underline",
] as const;

function fail(what: string): never {
	throw new TypeError(`invalid ${what}`);
}

function isObject(v: unknown): v is Record<string, unknown> {
	return typeof v === "object" && v !== null && !Array.isArray(v);
}

function str(v: unknown, what: string): string {
	if (typeof v !== "string" || !v.isWellFormed()) fail(what);
	return v;
}

function int(v: unknown, what: string, max: number): number {
	if (typeof v !== "number" || !Number.isInteger(v) || v < 0 || v > max || Object.is(v, -0)) fail(what);
	return v;
}

function bool(v: unknown, what: string): boolean | undefined {
	if (v !== undefined && typeof v !== "boolean") fail(what);
	return v;
}

function wrap(v: unknown, what: string): ((text: string) => string) | undefined {
	if (v === undefined) return undefined;
	if (!Array.isArray(v) || v.length !== 2) fail(what);
	const before = str(v[0], what);
	const after = str(v[1], what);
	return (text) => before + text + after;
}

function obj(v: unknown, what: string): Record<string, unknown> {
	if (v === undefined) return {};
	if (!isObject(v)) fail(what);
	return v;
}

/** The tokens `Markdown` lexes `text` into, with the reference links, as plain data. */
export function lex(text: string): { tokens: unknown[]; links: Record<string, unknown> } {
	const md = new Markdown(str(text, "text"), 0, 0, markdownTheme(undefined, []));
	setCapabilities({ images: null, trueColor: true, hyperlinks: false });
	try {
		md.render(80);
	} finally {
		resetCapabilitiesCache();
	}
	const cached = (md as unknown as { cachedTokens?: WeakRef<{ tokens: unknown[] & { links: object } }> })
		.cachedTokens?.deref();
	if (!cached) return { tokens: [], links: {} };
	return JSON.parse(JSON.stringify({ tokens: cached.tokens, links: { ...cached.tokens.links } }));
}

function markdownTheme(t: unknown, events: Event[]): MarkdownTheme {
	const theme = obj(t, "theme");
	const out: Record<string, unknown> = {};
	for (const key of THEME_KEYS) out[key] = wrap(theme[key], `theme.${key}`) ?? ((text: string) => text);
	const hl = theme.highlightCode;
	if (hl !== undefined) {
		if (!Array.isArray(hl) || hl.length !== 2) fail("theme.highlightCode");
		const before = str(hl[0], "theme.highlightCode");
		const after = str(hl[1], "theme.highlightCode");
		out.highlightCode = (code: string, lang?: string) => {
			events.push(["highlight", code, lang ?? null]);
			return code.split("\n").map((line) => `${before}${lang ?? ""}|${line}${after}`);
		};
	}
	if (theme.codeBlockIndent !== undefined) out.codeBlockIndent = str(theme.codeBlockIndent, "theme.codeBlockIndent");
	return out as unknown as MarkdownTheme;
}

/** Runs `ops` on `new Markdown(text, paddingX, paddingY, theme, defaultTextStyle, options)`. */
export function markdown(text: string, options: Options | undefined, theme: Theme | undefined, ops: Op[]): Event[] {
	const events: Event[] = [];
	const o = obj(options, "options");
	const paddingX = o.paddingX === undefined ? 0 : int(o.paddingX, "paddingX", 100);
	const paddingY = o.paddingY === undefined ? 0 : int(o.paddingY, "paddingY", 100);
	let style: TextStyle | undefined;
	if (o.defaultTextStyle !== undefined) {
		const s = obj(o.defaultTextStyle, "defaultTextStyle");
		style = {
			color: wrap(s.color, "color"),
			bgColor: wrap(s.bgColor, "bgColor"),
			bold: bool(s.bold, "bold"),
			italic: bool(s.italic, "italic"),
			strikethrough: bool(s.strikethrough, "strikethrough"),
			underline: bool(s.underline, "underline"),
		} as unknown as TextStyle;
	}
	const template = o.transform === undefined ? undefined : str(o.transform, "transform");
	const hyperlinks = bool(o.hyperlinks, "hyperlinks") ?? false;
	const mdTheme = markdownTheme(theme, events);
	if (!Array.isArray(ops)) fail("ops");
	const steps = ops.map((op) => {
		if (!isObject(op) || Object.keys(op).length !== 1) fail("op");
		if (op.render !== undefined) return { render: int(op.render, "width", 100000) };
		if (op.setText !== undefined) return { setText: str(op.setText, "setText") };
		if (op.invalidate === true) return { invalidate: true };
		return fail("op");
	});
	const md = new Markdown(str(text, "text"), paddingX, paddingY, mdTheme, style as never, {
		preserveOrderedListMarkers: bool(o.preserveOrderedListMarkers, "preserveOrderedListMarkers"),
		preserveBackslashEscapes: bool(o.preserveBackslashEscapes, "preserveBackslashEscapes"),
		renderLatex: bool(o.renderLatex, "renderLatex"),
		transform:
			template === undefined
				? undefined
				: (source, width) => {
						events.push(["transform", source, width]);
						return template.replaceAll("{text}", () => source).replaceAll("{width}", String(width));
					},
	});
	setCapabilities({ images: null, trueColor: true, hyperlinks });
	try {
		for (const step of steps) {
			if (step.render !== undefined) events.push(["render", [...md.render(step.render)]]);
			else if (step.setText !== undefined) md.setText(step.setText);
			else md.invalidate();
		}
	} finally {
		resetCapabilitiesCache();
	}
	return events;
}
