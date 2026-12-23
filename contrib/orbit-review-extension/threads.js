// Review comments as they travel in a prompt. Orbit writes them
// (crates/orbit-pi/src/review_comments/format.rs); both sides read them and run
// fixtures/format.json, so a change here is a change there.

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
