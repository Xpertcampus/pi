// Preload for gen-inputs.ts: while pi-tui's own markdown tests run, appends every `Markdown` source text and render
// width to the JSONL file named by MARKDOWN_CAPTURE. The tests' themes are functions, so only texts and widths are kept.

import { appendFileSync } from "node:fs";
import { Markdown } from "../../packages/tui/src/components/markdown.ts";

const file = process.env.MARKDOWN_CAPTURE;
const render = Markdown.prototype.render;
Markdown.prototype.render = function (this: Markdown, width: number) {
	const self = this as unknown as { text: string; paddingX: number; paddingY: number };
	if (file) appendFileSync(file, `${JSON.stringify([self.text, width, self.paddingX, self.paddingY])}\n`);
	return render.call(this, width);
};
