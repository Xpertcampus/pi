// Plain-data entry point of the stateful parts of pi-tui's `terminal-image.ts` and the `Image` component
// (`components/image.ts`), for recording their Rust port (ADR-015). A scaffold: deleted at the lift.
//
// Each call starts from fresh module state: both modules are loaded anew per call (a module hook maps them to a
// per-call URL, because the Kitty registry has no reset export). While the call runs, `process.env` is the given
// map, `process.platform` the given platform, the real `HOME` (which `os.homedir()` reads) is `env.HOME` or
// `/home/pi`, `execSync` (the tmux probe) answers `tmux` (a string is its stdout, `null` makes it throw) and
// `Math.random` returns `random` in order, then 0. All are restored afterwards.

import * as childProcess from "node:child_process";
import { readFileSync } from "node:fs";
import { createRequire, registerHooks, syncBuiltinESMExports } from "node:module";
// Static imports name the sources this wrapper drives; each call runs fresh copies of them (below).
import * as imageModule from "../../packages/tui/src/components/image.ts";
import type { ImageOptions } from "../../packages/tui/src/components/image.ts";
import * as terminalImageModule from "../../packages/tui/src/terminal-image.ts";
import type {
	CellDimensions,
	ImageDimensions,
	ImageRenderOptions,
	KittyImageMetadata,
	TerminalCapabilities,
} from "../../packages/tui/src/terminal-image.ts";

const SRC = new URL("../../packages/tui/src/", import.meta.url).href;
const FRESH = new URL("./.fresh/", import.meta.url).href;
const FRESH_FILES = new Set([`${SRC}terminal-image.ts`, `${SRC}components/image.ts`]);
const real = (url: string | undefined) => (url?.startsWith(FRESH) ? SRC + url.slice(FRESH.length).replace(/^\d+\//, "") : url);
registerHooks({
	resolve(specifier, context, next) {
		const marked = /^(.*)\?fresh=(\d+)$/.exec(specifier);
		const call = marked ? marked[2] : context.parentURL?.startsWith(FRESH) ? /^\d+/.exec(context.parentURL.slice(FRESH.length))?.[0] : undefined;
		const resolved = next(marked ? marked[1]! : specifier, { ...context, parentURL: real(context.parentURL) });
		return call && FRESH_FILES.has(resolved.url) ? { ...resolved, url: `${FRESH}${call}/${resolved.url.slice(SRC.length)}` } : resolved;
	},
	load(url, context, next) {
		if (!url.startsWith(FRESH)) return next(url, context);
		return { format: "module-typescript", source: readFileSync(new URL(real(url)!)), shortCircuit: true };
	},
});
const require = createRequire(import.meta.url);
let calls = 0;

export interface Setup {
	readonly env: Record<string, string>;
	readonly platform?: string;
	/** `tmux display-message` stdout; `null` (or missing) makes the probe throw. */
	readonly tmux?: string | null;
	/** What `Math.random()` returns, in order; 0 once used up. */
	readonly random?: number[];
}

/** `fallbackColor` is `(s) => prefix + s + suffix`. */
export type Theme = [string, string];

export type Op =
	| { readonly op: "detectCapabilities"; readonly forwards?: boolean }
	| { readonly op: "getCapabilities" | "resetCapabilitiesCache" | "getCellDimensions" | "allocateImageId" | "getMaxKittyImageRows" }
	| { readonly op: "getTerminalColorMode"; readonly caps?: TerminalCapabilities }
	| { readonly op: "setCapabilityOverrides"; readonly overrides: Partial<TerminalCapabilities> }
	| { readonly op: "setCapabilities"; readonly caps: TerminalCapabilities }
	| { readonly op: "setCellDimensions"; readonly dims: CellDimensions }
	| { readonly op: "registerKittyImageMetadata"; readonly metadata: KittyImageMetadata }
	| { readonly op: "getKittyImageMetadata" | "getKittyImagePlacementRows" | "getKittyImagePlacement" | "getImageLineExtent"; readonly line: string }
	| { readonly op: "cropKittyImageLine"; readonly line: string; readonly hiddenRows: number; readonly visibleRows: number }
	| { readonly op: "renderImage"; readonly data: string; readonly dims: ImageDimensions; readonly options?: ImageRenderOptions }
	| { readonly op: "imageFallback"; readonly mimeType: string; readonly dims?: ImageDimensions; readonly filename?: string }
	/** `pngs` maps source data to the transcoder's result (missing: `null`); without it the transcoder is unset. */
	| { readonly op: "setImageTranscoder"; readonly pngs?: Record<string, string | null> }
	| { readonly op: "newImage"; readonly data: string; readonly mimeType: string; readonly theme: Theme; readonly options?: ImageOptions; readonly dims?: ImageDimensions }
	/** `image` is the index of a `newImage`; ops on a missing image do nothing. */
	| { readonly op: "render"; readonly image: number; readonly width: number }
	| { readonly op: "invalidate" | "getImageId"; readonly image: number };

/** `[op, result]` for each op that returns something, `["probe"]` per tmux probe, `["forwards"]` per callback call,
 * `["transcode", data, mimeType]` per transcoder call. */
export type Event = [string, ...unknown[]];

/** Runs `ops` against fresh `terminal-image.ts` and `components/image.ts` module state. */
export function terminalImage(setup: Setup, ops: Op[]): Event[] {
	const events: Event[] = [];
	calls += 1;
	const ti = require(`../../packages/tui/src/terminal-image.ts?fresh=${calls}`) as typeof terminalImageModule;
	const im = require(`../../packages/tui/src/components/image.ts?fresh=${calls}`) as typeof imageModule;
	const savedEnv = process.env;
	const savedHome = savedEnv.HOME;
	const savedPlatform = Object.getOwnPropertyDescriptor(process, "platform")!;
	const savedExec = childProcess.execSync;
	const savedRandom = Math.random;
	const random = [...(setup.random ?? [])];
	const cjsChildProcess = require("node:child_process") as typeof childProcess;
	try {
		savedEnv.HOME = setup.env.HOME ?? "/home/pi";
		process.env = { ...setup.env };
		if (setup.platform !== undefined) Object.defineProperty(process, "platform", { ...savedPlatform, value: setup.platform });
		cjsChildProcess.execSync = (() => {
			events.push(["probe"]);
			if (typeof setup.tmux !== "string") throw new Error("tmux: no server running");
			return setup.tmux;
		}) as typeof childProcess.execSync;
		syncBuiltinESMExports();
		Math.random = () => random.shift() ?? 0;

		const images: imageModule.Image[] = [];
		for (const o of ops) {
			switch (o.op) {
				case "detectCapabilities":
					events.push([o.op, o.forwards === undefined ? ti.detectCapabilities() : ti.detectCapabilities(() => (events.push(["forwards"]), o.forwards!))]);
					break;
				case "getCapabilities":
					events.push([o.op, ti.getCapabilities()]);
					break;
				case "resetCapabilitiesCache":
					ti.resetCapabilitiesCache();
					break;
				case "getCellDimensions":
					events.push([o.op, ti.getCellDimensions()]);
					break;
				case "allocateImageId":
					events.push([o.op, ti.allocateImageId()]);
					break;
				case "getMaxKittyImageRows":
					events.push([o.op, ti.getMaxKittyImageRows()]);
					break;
				case "getTerminalColorMode":
					events.push([o.op, ti.getTerminalColorMode(o.caps)]);
					break;
				case "setCapabilityOverrides":
					ti.setCapabilityOverrides(o.overrides);
					break;
				case "setCapabilities":
					ti.setCapabilities(o.caps);
					break;
				case "setCellDimensions":
					ti.setCellDimensions(o.dims);
					break;
				case "registerKittyImageMetadata":
					ti.registerKittyImageMetadata(o.metadata);
					break;
				case "getKittyImageMetadata":
				case "getKittyImagePlacementRows":
				case "getKittyImagePlacement":
				case "getImageLineExtent":
					events.push([o.op, ti[o.op](o.line)]);
					break;
				case "cropKittyImageLine":
					events.push([o.op, ti.cropKittyImageLine(o.line, o.hiddenRows, o.visibleRows)]);
					break;
				case "renderImage":
					events.push([o.op, ti.renderImage(o.data, o.dims, o.options)]);
					break;
				case "imageFallback":
					events.push([o.op, ti.imageFallback(o.mimeType, o.dims, o.filename)]);
					break;
				case "setImageTranscoder": {
					const pngs = o.pngs;
					im.setImageTranscoder(
						pngs &&
							((data, mimeType) => {
								events.push(["transcode", data, mimeType]);
								return Object.hasOwn(pngs, data) ? pngs[data]! : null;
							}),
					);
					break;
				}
				case "newImage": {
					const [prefix, suffix] = o.theme;
					images.push(new im.Image(o.data, o.mimeType, { fallbackColor: (s) => prefix + s + suffix }, o.options, o.dims));
					break;
				}
				case "render":
				case "invalidate":
				case "getImageId": {
					const image = images[o.image];
					if (!image) break;
					if (o.op === "render") events.push([o.op, [...image.render(o.width)]]);
					else if (o.op === "invalidate") image.invalidate();
					else events.push([o.op, image.getImageId()]);
					break;
				}
			}
		}
		return events;
	} finally {
		process.env = savedEnv;
		if (savedHome === undefined) delete savedEnv.HOME;
		else savedEnv.HOME = savedHome;
		Object.defineProperty(process, "platform", savedPlatform);
		cjsChildProcess.execSync = savedExec;
		syncBuiltinESMExports();
		Math.random = savedRandom;
	}
}
