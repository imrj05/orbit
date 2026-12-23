// Review comments as they travel in a prompt, and the threads a session's
// entries add up to. Orbit does both in crates/orbit-pi/src/review_comments/
// (format.rs, log.rs) and runs the same fixtures/{format,fold}.json, so a change
// here is a change there.

export const INTRO =
	"Review comments. Answer each in its thread with review_reply; call review_resolve when it is done.";

export const THREAD_ID = /^r[0-9a-z]{6}$/;

const MAX_QUOTE_LINE_CHARS = 2000;
const INDENT = "  ";
// Line numbers are unsigned 32-bit in Orbit.
const MAX_LINE_NUMBER = 0xffffffff;

const COMMENT_HEADER = /^\[review (r[0-9a-z]{6}) (old|new) (\d+)-(\d+)\] ([^\n]+)$/;
const REPLY_HEADER = /^\[review-reply (r[0-9a-z]{6})\]$/;

/** A file line as a comment stores it: no CRLF `\r`, at most 2,000 characters. */
export function quoteLine(raw) {
	const line = raw.replace(/\r+$/, "");
	// By code point, as Rust counts, so a surrogate pair is never split.
	return line.length <= MAX_QUOTE_LINE_CHARS ? line : Array.from(line).slice(0, MAX_QUOTE_LINE_CHARS).join("");
}

/**
 * Read the blocks off the front of a sent message. `rest` is everything from the
 * first part that is not a block; a message with no block is returned whole.
 */
export function parseMessage(text) {
	const blocks = [];
	const lead = `${INTRO}\n\n`;
	if (!text.startsWith(lead)) return { blocks, rest: text };
	let rest = text.slice(lead.length);
	while (rest !== "") {
		const end = rest.indexOf("\n\n");
		const block = parseBlock(end === -1 ? rest : rest.slice(0, end));
		if (!block) break;
		blocks.push(block);
		rest = end === -1 ? "" : rest.slice(end + 2);
	}
	return { blocks, rest: blocks.length === 0 ? text : rest };
}

/** One block: a header, a comment's quoted lines, then the indented text. */
function parseBlock(part) {
	const [header, ...lines] = part.split("\n");
	const reply = REPLY_HEADER.exec(header);
	if (reply) {
		const body = parseBody(lines);
		return body === null ? null : { kind: "reply", thread: reply[1], body };
	}
	const comment = COMMENT_HEADER.exec(header);
	if (!comment) return null;
	const [, thread, side, first, last, path] = comment;
	const start = Number(first);
	const end = Number(last);
	if (start < 1 || end < start || end > MAX_LINE_NUMBER) return null;
	const quote = [];
	while (quote.length < lines.length && lines[quote.length].startsWith(">")) {
		const line = lines[quote.length];
		if (line !== ">" && !line.startsWith("> ")) return null;
		quote.push(line.slice(2));
	}
	if (quote.length === 0) return null;
	const body = parseBody(lines.slice(quote.length));
	return body === null ? null : { kind: "comment", thread, path, side, start, end, quote, body };
}

/** The indented lines that end a block; there is at least one. */
function parseBody(lines) {
	if (lines.length === 0 || !lines.every((line) => line.startsWith(INDENT))) return null;
	return lines.map((line) => line.slice(INDENT.length)).join("\n");
}

/**
 * The threads of an already-ordered branch, oldest first. Entries are pi's and
 * an extension's: anything missing or of another type is skipped.
 */
export function foldEntries(entries) {
	const threads = new Map();
	for (const record of entries.flatMap(entryRecords)) {
		const thread = threads.get(record.thread);
		if (record.kind === "comment") {
			// A used id keeps its first comment.
			if (thread) continue;
			const { kind, thread: id, author, body, ...anchor } = record;
			threads.set(id, { id, ...anchor, comments: [{ author, body }], resolved: false });
		} else if (!thread) {
			continue;
		} else if (record.kind === "reply") {
			thread.comments.push({ author: record.author, body: record.body });
			// The agent lists open threads, so a person's answer reopens.
			if (record.author === "you") thread.resolved = false;
		} else {
			thread.resolved = record.resolved;
		}
	}
	return [...threads.values()];
}

/** The changes one entry makes: a comment, a reply or a state. */
function entryRecords(entry) {
	if (entry?.type === "custom") {
		const state = entry.customType === "orbit:review" ? stateRecord(entry.data) : null;
		return state ? [state] : [];
	}
	const message = entry?.type === "message" ? entry.message : null;
	if (message?.role === "user") {
		return parseMessage(userText(message.content)).blocks.map((block) => ({ ...block, author: "you" }));
	}
	if (message?.role !== "toolResult" || message.isError === true) return [];
	if (typeof message.toolName !== "string" || !message.toolName.startsWith("review_")) return [];
	const record = toolRecord(message.details);
	return record ? [record] : [];
}

/** A user message's text: `content` itself, or its text blocks. */
function userText(content) {
	if (typeof content === "string") return content;
	if (!Array.isArray(content)) return "";
	return content
		.filter((block) => block?.type === "text" && typeof block.text === "string")
		.map((block) => block.text)
		.join("\n\n");
}

/** The `details` of a review tool result. */
function toolRecord(details) {
	if (details?.review === "state") return stateRecord(details);
	if (details?.v !== 1 || !isThreadId(details.thread) || typeof details.body !== "string") return null;
	const { review, thread, body } = details;
	if (review === "reply") return { kind: "reply", thread, author: "agent", body };
	if (review !== "comment") return null;
	const { path, side, start, end, quote } = details;
	if (typeof path !== "string" || path === "" || (side !== "old" && side !== "new")) return null;
	if (!isLine(start) || !isLine(end) || end < start) return null;
	if (!Array.isArray(quote) || quote.length === 0 || !quote.every((line) => typeof line === "string")) return null;
	return { kind: "comment", thread, path, side, start, end, quote: [...quote], author: "agent", body };
}

/** `{ v: 1, thread, resolved }`, from a tool result or the custom entry. */
function stateRecord(data) {
	if (data?.v !== 1 || !isThreadId(data.thread) || typeof data.resolved !== "boolean") return null;
	return { kind: "state", thread: data.thread, resolved: data.resolved };
}

function isThreadId(id) {
	return typeof id === "string" && THREAD_ID.test(id);
}

function isLine(line) {
	return Number.isInteger(line) && line >= 1 && line <= MAX_LINE_NUMBER;
}
