// Scripted OpenAI-compatible chat-completions and Anthropic Messages server for recording and replaying pi.
// Replies carry a hash of the normalized request, so any change in what pi sends shows up in pi's output.
// The last user message picks the script: "TOOL:<name> <json args>" asks for that tool call first; "HOLD" sends the
// reply text, then holds the stream open (no finish) until the client goes away, or for 30 s.
// shortcut: Node-only test fixture, port it to Rust when the lift removes Node from CI.
import { createHash } from "node:crypto";
import { mkdirSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";

const port = Number(process.env.FAKE_PROVIDER_PORT ?? 47811);
const dumpDir = process.env.FAKE_PROVIDER_DUMP;

// Strip what differs between runs of the same case: sandbox paths and dates.
function normalize(text) {
	return text
		.replace(/\/(?:private\/)?(?:var|tmp)\/[^\s"'\\]*/g, "<TMP>")
		.replace(/\d{4}-\d{2}-\d{2}(?:[T ][\d:.]+Z?)?/g, "<DATE>")
		.replace(/\b(?:Mon|Tue|Wed|Thu|Fri|Sat|Sun)[a-z]*,? [A-Z][a-z]+ \d{1,2},? \d{4}\b/g, "<DATE>");
}

function chunk(delta, finish = null, usage) {
	const body = { id: "fake", object: "chat.completion.chunk", created: 0, model: "fake-1", choices: [{ index: 0, delta, finish_reason: finish }] };
	if (usage) body.usage = usage;
	return `data: ${JSON.stringify(body)}\n\n`;
}

function textOf(content) {
	return typeof content === "string" ? content : (content ?? []).map((p) => p.text ?? "").join("");
}

// The request headers in the contract (ADR-011), the user-agent's runtime slot normalized.
function contractHeaders(headers) {
	const pick = {};
	for (const name of ["accept", "authorization", "content-type", "user-agent"]) {
		if (headers[name] !== undefined) pick[name] = headers[name];
	}
	if (pick["user-agent"]) pick["user-agent"] = pick["user-agent"].replace(/; (?:node|rust)\/[^;)]*;/, "; <runtime>;");
	return pick;
}

function reply(request, headers) {
	const normalized = normalize(JSON.stringify({ headers: contractHeaders(headers), body: request }));
	const hash = createHash("sha256").update(normalized).digest("hex").slice(0, 12);
	if (dumpDir) {
		mkdirSync(dumpDir, { recursive: true });
		writeFileSync(`${dumpDir}/${hash}.json`, normalized);
	}
	const messages = request.messages ?? [];
	const last = messages.at(-1) ?? {};
	const usage = { prompt_tokens: 100, completion_tokens: 5, total_tokens: 105 };
	const tool = last.role === "user" ? /TOOL:(\w+) (\{.*\})/s.exec(textOf(last.content)) : null;
	if (tool) {
		const call = { index: 0, id: "call_1", type: "function", function: { name: tool[1], arguments: tool[2] } };
		return [chunk({ role: "assistant", tool_calls: [call] }), chunk({}, "tool_calls", usage)];
	}
	const prefix = last.role === "tool" ? `tool said ${normalize(textOf(last.content)).length} chars. ` : "";
	const text = chunk({ role: "assistant", content: `${prefix}fake reply ${hash}` });
	if (last.role === "user" && /\bHOLD\b/.test(textOf(last.content))) return { hold: [text] };
	return [text, chunk({}, "stop", usage)];
}

// Anthropic Messages (POST /v1/messages, research/providers.md). The contract headers are the ones pi sets
// (accept, anthropic-dangerous-direct-browser-access, user-agent; x-app for OAuth) and the ones that carry
// API meaning (anthropic-version, anthropic-beta, the x-api-key or bearer authorization, content-type).
// Left out, as in ADR-011: the SDK's x-stainless-* telemetry and fetch transport headers.
const ANTHROPIC_HEADERS = [
	"accept",
	"anthropic-beta",
	"anthropic-dangerous-direct-browser-access",
	"anthropic-version",
	"authorization",
	"content-type",
	"user-agent",
	"x-api-key",
	"x-app",
];
const ANTHROPIC_ERROR_TYPES = {
	400: "invalid_request_error",
	401: "authentication_error",
	403: "permission_error",
	404: "not_found_error",
	413: "request_too_large",
	429: "rate_limit_error",
	500: "api_error",
	529: "overloaded_error",
};

function sse(type, data) {
	return `event: ${type}\ndata: ${JSON.stringify({ type, ...data })}\n\n`;
}

function textBlocks(content) {
	return typeof content === "string" ? content : (content ?? []).map((p) => (p.type === "text" ? p.text : "")).join("");
}

// Returns { status, body } for an HTTP error, or { events } for a 200 SSE stream.
// Script words in the last user message: "HTTPERR:<status>" fails the request with that status,
// "ERRTEXT" fails it with a 400 plain-text body, "SSEERR" sends an error event after the first text delta,
// "TOOL:<name> <json>" asks for a tool call ("SPLIT": its JSON one code point per delta).
// A request with thinking on gets a thinking block with a signature first ("EMPTYSIG": without one);
// "REDACTED" adds a redacted_thinking block. Stream ends: "MAXTOK" and "REFUSAL" set that stop reason,
// "NOSTOP" leaves out message_stop, "NOSTOPREASON" leaves out message_delta. "SLOW" sends one event per 20 ms.
function anthropicReply(url, request, headers) {
	const pick = {};
	for (const name of ANTHROPIC_HEADERS) if (headers[name] !== undefined) pick[name] = headers[name];
	if (pick["user-agent"]) pick["user-agent"] = pick["user-agent"].replace(/; (?:node|rust)\/[^;)]*;/, "; <runtime>;");
	// Only the body is normalized: the dates in anthropic-version and anthropic-beta are contract.
	const normalized = JSON.stringify({ url, headers: pick, body: JSON.parse(normalize(JSON.stringify(request))) });
	const hash = createHash("sha256").update(normalized).digest("hex").slice(0, 12);
	if (dumpDir) {
		mkdirSync(dumpDir, { recursive: true });
		writeFileSync(`${dumpDir}/${hash}.json`, normalized);
	}
	const last = (request.messages ?? []).findLast((m) => m.role === "user") ?? {};
	const blocks = typeof last.content === "string" ? [] : (last.content ?? []);
	const toolResult = blocks.find((b) => b.type === "tool_result");
	const text = textBlocks(last.content);
	// "THREADERR:<create|continue|any>:<code|none>" (in the text or a tool result) rejects a request in a thread
	// of that type as Anthropic does: with `error.details.error_code`, or ("none") as an endpoint that does not
	// know the `thread` field.
	const scriptText = text + blocks.map((b) => (b.type === "tool_result" ? textBlocks(b.content) : "")).join("");
	const threadErr = request.thread ? /THREADERR:(create|continue|any):(\w+)/.exec(scriptText) : null;
	if (threadErr && (threadErr[1] === "any" || threadErr[1] === request.thread.type)) {
		const error =
			threadErr[2] === "none"
				? { type: "invalid_request_error", message: "thread: Extra inputs are not permitted" }
				: { type: "invalid_request_error", message: `fake rejection ${hash}`, details: { error_code: threadErr[2] } };
		return { status: 400, body: { type: "error", error, request_id: "req_fake" } };
	}
	const word = (w) => !toolResult && new RegExp(`\\b${w}\\b`).test(text);
	if (word("ERRTEXT")) return { status: 400, text: `fake upstream text ${hash}` };
	const err = toolResult ? null : /HTTPERR:(\d{3})/.exec(text);
	if (err) {
		const status = Number(err[1]);
		const type = ANTHROPIC_ERROR_TYPES[status] ?? "api_error";
		return { status, body: { type: "error", error: { type, message: `fake ${type} ${hash}` }, request_id: "req_fake" } };
	}
	const events = [];
	let index = 0;
	const usage = { input_tokens: 100, cache_creation_input_tokens: 10, cache_read_input_tokens: 20, output_tokens: 1 };
	const message = { id: "msg_fake", type: "message", role: "assistant", model: request.model, content: [] };
	events.push(sse("message_start", { message: { ...message, stop_reason: null, stop_sequence: null, usage } }));
	events.push(sse("ping", {}));
	if (request.thinking && request.thinking.type !== "disabled") {
		events.push(sse("content_block_start", { index, content_block: { type: "thinking", thinking: "", signature: "" } }));
		events.push(sse("content_block_delta", { index, delta: { type: "thinking_delta", thinking: "fake " } }));
		events.push(sse("content_block_delta", { index, delta: { type: "thinking_delta", thinking: "thought" } }));
		if (!word("EMPTYSIG")) {
			events.push(sse("content_block_delta", { index, delta: { type: "signature_delta", signature: `sig-${hash}` } }));
		}
		events.push(sse("content_block_stop", { index: index++ }));
	}
	if (word("REDACTED")) {
		events.push(sse("content_block_start", { index, content_block: { type: "redacted_thinking", data: `redacted-${hash}` } }));
		events.push(sse("content_block_stop", { index: index++ }));
	}
	const tool = toolResult ? null : /TOOL:(\w+) (\{.*\})/s.exec(text);
	let stop = "end_turn";
	if (tool) {
		const args = tool[2];
		const half = Math.floor(args.length / 2);
		const parts = word("SPLIT") ? Array.from(args) : ["", args.slice(0, half), args.slice(half)];
		events.push(sse("content_block_start", { index, content_block: { type: "tool_use", id: "toolu_fake_1", name: tool[1], input: {} } }));
		for (const partial_json of parts) {
			events.push(sse("content_block_delta", { index, delta: { type: "input_json_delta", partial_json } }));
		}
		events.push(sse("content_block_stop", { index: index++ }));
		stop = "tool_use";
	} else {
		const prefix = toolResult ? `tool said ${normalize(textBlocks(toolResult.content)).length} chars. ` : "";
		events.push(sse("content_block_start", { index, content_block: { type: "text", text: "" } }));
		events.push(sse("content_block_delta", { index, delta: { type: "text_delta", text: `${prefix}fake reply ` } }));
		if (!toolResult && text.includes("SSEERR")) {
			events.push(sse("error", { error: { type: "overloaded_error", message: "Overloaded" } }));
			return { events };
		}
		events.push(sse("content_block_delta", { index, delta: { type: "text_delta", text: hash } }));
		events.push(sse("content_block_stop", { index: index++ }));
	}
	if (word("MAXTOK")) stop = "max_tokens";
	if (word("REFUSAL")) stop = "refusal";
	if (!word("NOSTOPREASON")) {
		events.push(sse("message_delta", { delta: { stop_reason: stop, stop_sequence: null }, usage: { output_tokens: 5 } }));
	}
	if (!word("NOSTOP")) events.push(sse("message_stop", {}));
	return { events, slow: word("SLOW") };
}

function anthropic(req, res, body) {
	let request;
	try {
		request = JSON.parse(body);
	} catch {
		const error = { type: "error", error: { type: "invalid_request_error", message: "bad json" } };
		res.writeHead(400, { "content-type": "application/json" }).end(JSON.stringify(error));
		return;
	}
	const reply = anthropicReply(req.url, request, req.headers);
	if (reply.text) {
		res.writeHead(reply.status, { "content-type": "text/plain", "request-id": "req_fake" }).end(reply.text);
		return;
	}
	if (reply.status) {
		res.writeHead(reply.status, { "content-type": "application/json", "request-id": "req_fake" }).end(JSON.stringify(reply.body));
		return;
	}
	res.writeHead(200, { "content-type": "text/event-stream; charset=utf-8", "request-id": "req_fake" });
	if (!reply.slow) {
		for (const part of reply.events) res.write(part);
		res.end();
		return;
	}
	const next = (i) => {
		if (i === reply.events.length) return res.end();
		res.write(reply.events[i]);
		setTimeout(() => next(i + 1), 20);
	};
	next(0);
}

createServer((req, res) => {
	let body = "";
	req.on("data", (d) => (body += d));
	req.on("end", () => {
		if (req.method === "POST" && req.url.split("?")[0] === "/v1/messages") {
			anthropic(req, res, body);
			return;
		}
		if (req.method !== "POST" || !req.url.endsWith("/chat/completions")) {
			res.writeHead(404, { "content-type": "application/json" }).end(`{"error":{"message":"not found: ${req.url}"}}`);
			return;
		}
		let request;
		try {
			request = JSON.parse(body);
		} catch {
			res.writeHead(400, { "content-type": "application/json" }).end('{"error":{"message":"bad json"}}');
			return;
		}
		res.writeHead(200, { "content-type": "text/event-stream" });
		const parts = reply(request, req.headers);
		if (parts.hold) {
			for (const part of parts.hold) res.write(part);
			const timer = setTimeout(() => res.end(), 30_000);
			res.on("close", () => clearTimeout(timer));
			return;
		}
		for (const part of parts) res.write(part);
		res.end("data: [DONE]\n\n");
	});
}).listen(port, "127.0.0.1");
