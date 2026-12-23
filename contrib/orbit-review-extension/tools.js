// The four tools the agent reads and answers review threads with. Their
// `details` are what threads.js and Orbit (review_comments/log.rs) fold back
// into threads.

import { execFileSync } from "node:child_process";
import { randomInt } from "node:crypto";
import fs from "node:fs";
import path from "node:path";

import { foldEntries, quoteLine } from "./threads.js";

// Orbit holds a person's comments to the same limits (review_comments/mod.rs).
const MAX_LINES = 50;
const MAX_BODY_CHARS = 4000;
const MAX_FILE_BYTES = 5 * 1024 * 1024;

const GUIDELINE =
	"Answer review comments in their threads with review_reply. Call review_resolve only when the comment is done. When asked to review changes, leave comments on lines with review_comment instead of listing them in chat.";

const ID_DIGITS = "0123456789abcdefghijklmnopqrstuvwxyz";

const THREAD = { type: "string", description: "Thread id, as review_comments lists it." };
const BODY = { type: "string", description: "Comment text, at most 4,000 characters." };

/**
 * Register the tools. Returns `threads(ctx)`, the session's threads as of now.
 * `overrides.randomInt` is for tests.
 */
export function registerTools(pi, overrides = {}) {
	const draw = overrides.randomInt ?? randomInt;

	// pi puts a tool result on the branch only once its whole batch is done, so
	// what the tools did in this turn is kept here until it shows up there.
	let unlanded = [];
	const forget = () => {
		unlanded = [];
	};
	pi.on("session_start", forget);
	pi.on("session_tree", forget);

	function threads(ctx) {
		const branch = ctx.sessionManager.getBranch();
		unlanded = unlanded.filter(({ after, toolName, toolCallId }) => {
			const at = branch.findIndex((entry) => entry.id === after);
			// The branch moved away from where the call was made.
			if (after !== undefined && at === -1) return false;
			// Only later entries: some providers use a call id again.
			return !branch
				.slice(at + 1)
				.some(
					({ message }) =>
						message?.role === "toolResult" && message.toolCallId === toolCallId && message.toolName === toolName,
				);
		});
		const entries = unlanded.map(({ toolName, details }) => ({
			type: "message",
			message: { role: "toolResult", toolName, details },
		}));
		return foldEntries([...branch, ...entries]);
	}

	function find(ctx, id) {
		const thread = threads(ctx).find((thread) => thread.id === id);
		if (!thread) throw new Error(`No review thread "${id}". Call review_comments to list them.`);
		return thread;
	}

	/** The result of a call that changed a thread, remembered until it lands. */
	function record(ctx, toolName, toolCallId, details, text) {
		unlanded.push({ toolName, toolCallId, details, after: ctx.sessionManager.getBranch().at(-1)?.id });
		return { content: [{ type: "text", text }], details };
	}

	function newThreadId(ctx) {
		const taken = new Set(threads(ctx).map((thread) => thread.id));
		let id;
		do {
			id = "r";
			while (id.length < 7) id += ID_DIGITS[draw(ID_DIGITS.length)];
		} while (taken.has(id));
		return id;
	}

	// `execute` never awaits, so two calls of one batch cannot interleave.
	function register(name, label, description, properties, required, execute) {
		pi.registerTool({
			name,
			label,
			description,
			promptSnippet: description,
			promptGuidelines: [GUIDELINE],
			parameters: { type: "object", additionalProperties: false, properties, required },
			// A call made from inside another tool leaves no result in the session,
			// so what it did would be lost.
			exposure: "model-only",
			execute: async (toolCallId, params, _signal, _onUpdate, ctx) => execute(toolCallId, params, ctx),
		});
	}

	register(
		"review_comments",
		"Review comments",
		"List the review comment threads on lines of code.",
		{ all: { type: "boolean", description: "Include resolved threads." } },
		[],
		(_toolCallId, { all }, ctx) => {
			const listed = threads(ctx).filter((thread) => all === true || !thread.resolved);
			return { content: [{ type: "text", text: describe(listed, all === true) }], details: {} };
		},
	);

	register(
		"review_comment",
		"Review comment",
		"Comment on lines of a file, as it is on disk now.",
		{
			path: { type: "string", description: "File path, relative to the repository root." },
			line: { type: "integer", minimum: 1, description: "First line, counted from 1." },
			endLine: { type: "integer", minimum: 1, description: "Last line, for a range of at most 50 lines." },
			body: BODY,
		},
		["path", "line", "body"],
		(toolCallId, params, ctx) => {
			const body = checkBody(params.body);
			const anchor = readAnchor(ctx.cwd, params);
			const thread = newThreadId(ctx);
			const details = { v: 1, review: "comment", thread, ...anchor, body };
			return record(ctx, "review_comment", toolCallId, details, `Commented on ${location(anchor)} (thread ${thread}).`);
		},
	);

	register(
		"review_reply",
		"Review reply",
		"Reply in a review comment thread.",
		{ thread: THREAD, body: BODY },
		["thread", "body"],
		(toolCallId, params, ctx) => {
			const body = checkBody(params.body);
			const thread = find(ctx, params.thread);
			const details = { v: 1, review: "reply", thread: thread.id, body };
			const text = `Replied in thread ${thread.id} (${location(thread)}).`;
			return record(ctx, "review_reply", toolCallId, details, text);
		},
	);

	register(
		"review_resolve",
		"Review resolve",
		"Resolve a review comment thread, or reopen it.",
		{ thread: THREAD, resolved: { type: "boolean", description: "false reopens the thread. Default true." } },
		["thread"],
		(toolCallId, params, ctx) => {
			const thread = find(ctx, params.thread);
			const resolved = params.resolved !== false;
			const details = { v: 1, review: "state", thread: thread.id, resolved };
			let text = `${resolved ? "Resolved" : "Reopened"} thread ${thread.id}.`;
			if (thread.resolved === resolved) text = `Thread ${thread.id} is already ${resolved ? "resolved" : "open"}.`;
			return record(ctx, "review_resolve", toolCallId, details, text);
		},
	);

	return threads;
}

/** `path:line`, or `path:first-last`. */
function location({ path, start, end }) {
	return start === end ? `${path}:${start}` : `${path}:${start}-${end}`;
}

/** The threads as the model reads them; bodies are indented under their author. */
function describe(threads, all) {
	if (threads.length === 0) return "No open review comments.";
	const count = `${threads.length} ${all ? "" : "open "}review comment thread${threads.length === 1 ? "" : "s"}.`;
	const blocks = threads.map((thread) => {
		const side = thread.side === "old" ? " (old side)" : "";
		return [
			`[${thread.id}] ${location(thread)}${side} - ${thread.resolved ? "resolved" : "open"}`,
			...thread.quote.map((line) => `> ${line}`),
			...thread.comments.flatMap(({ author, body }) => [
				author === "you" ? "Person:" : "You:",
				...body.split("\n").map((line) => `  ${line}`),
			]),
		].join("\n");
	});
	return [count, ...blocks].join("\n\n");
}

/** The body as stored: trimmed, not empty, within the limit. */
function checkBody(body) {
	const trimmed = typeof body === "string" ? body.trim() : "";
	if (trimmed === "") throw new Error("The comment is empty.");
	if (Array.from(trimmed).length > MAX_BODY_CHARS) {
		throw new Error("The comment is over 4,000 characters. Shorten it.");
	}
	return trimmed;
}

/** `{ path, side, start, end, quote }` for lines of a file under the root. */
function readAnchor(cwd, { path: asked, line: start, endLine: end = start }) {
	if (typeof asked !== "string" || asked === "") throw new Error("path must name a file.");
	if (!Number.isInteger(start) || start < 1) throw new Error("line must be a whole number from 1.");
	if (!Number.isInteger(end) || end < start) throw new Error("endLine must be a whole number, not before line.");
	if (end - start + 1 > MAX_LINES) throw new Error("A comment covers at most 50 lines.");

	const root = repositoryRoot(cwd);
	const realRoot = fs.realpathSync(root);
	const relative = underRoot(root, realRoot, asked);
	const stored = relative.split(path.sep).join("/");
	// A comment's header is one line.
	if (/[\r\n]/.test(stored)) throw new Error("A path with a newline cannot be commented on.");

	const real = fs.realpathSync(path.join(root, relative));
	if (!isInside(realRoot, real)) throw outside(asked);
	const stat = fs.statSync(real);
	if (!stat.isFile()) throw new Error(`${asked} is not a file.`);
	if (stat.size > MAX_FILE_BYTES) throw new Error(`${asked} is over 5 MB.`);
	const content = fs.readFileSync(real);
	if (content.includes(0)) throw new Error(`${asked} is a binary file.`);

	const lines = content.toString("utf8").split("\n");
	if (lines.at(-1) === "") lines.pop();
	if (end > lines.length) throw new Error(`${asked} has ${lines.length} lines.`);
	return { path: stored, side: "new", start, end, quote: lines.slice(start - 1, end).map(quoteLine) };
}

/** The Git work tree holding `cwd`, or `cwd` itself. */
function repositoryRoot(cwd) {
	try {
		const output = execFileSync("git", ["rev-parse", "--show-toplevel"], {
			cwd,
			encoding: "utf8",
			stdio: ["ignore", "pipe", "ignore"],
			timeout: 10_000,
			windowsHide: true,
		});
		return path.resolve(output.replace(/\r?\n$/, ""));
	} catch {
		return cwd;
	}
}

/** `asked` as a path from the root, with links inside it left as written. */
function underRoot(root, realRoot, asked) {
	const absolute = path.resolve(root, asked);
	if (isInside(root, absolute)) return path.relative(root, absolute);
	// An absolute path may spell the root through a link (macOS's /var).
	if (path.isAbsolute(asked)) {
		for (let dir = path.dirname(absolute); dir !== path.dirname(dir); dir = path.dirname(dir)) {
			if (fs.existsSync(dir) && fs.realpathSync(dir) === realRoot) return path.relative(dir, absolute);
		}
	}
	throw outside(asked);
}

function isInside(root, target) {
	const relative = path.relative(root, target);
	return relative !== ".." && !relative.startsWith(`..${path.sep}`) && !path.isAbsolute(relative);
}

function outside(asked) {
	return new Error(`${asked} is outside the repository.`);
}
