import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

import { INTRO, THREAD_ID, foldEntries, parseMessage, quoteLine } from "./threads.js";

const fixtures = JSON.parse(readFileSync(new URL("./fixtures/format.json", import.meta.url), "utf8"));

const folds = JSON.parse(readFileSync(new URL("./fixtures/fold.json", import.meta.url), "utf8"));

/** The entries from the root to `leafId`, as pi's `getBranch` gives them. */
function branch(entries, leafId) {
	const byId = new Map(entries.filter((entry) => entry?.id).map((entry) => [entry.id, entry]));
	const path = [];
	for (let at = byId.get(leafId); at; at = byId.get(at.parentId)) path.unshift(at);
	return path;
}

test("every fold fixture gives its threads", () => {
	assert.ok(folds.length > 0);
	for (const { name, entries, leafId, threads } of folds) {
		assert.deepEqual(foldEntries(branch(entries, leafId)), threads, name);
	}
});

test("folding skips what is not an entry", () => {
	assert.deepEqual(foldEntries([null, undefined, 3, "x", {}, []]), []);
});

test("parsing every fixture gives its blocks and text", () => {
	assert.ok(fixtures.cases.length > 0);
	for (const { name, message, blocks, text } of fixtures.cases) {
		assert.ok(message.startsWith(`${INTRO}\n\n`), name);
		assert.deepEqual(parseMessage(message), { blocks, rest: text }, name);
		for (const block of blocks) assert.match(block.thread, THREAD_ID, name);
	}
});

test("messages that are not reviews stay whole", () => {
	assert.ok(fixtures.plain.length > 0);
	for (const { name, message, rest } of fixtures.plain) {
		assert.deepEqual(parseMessage(message), { blocks: [], rest }, name);
	}
});

test("quoteLine drops a carriage return and cuts long lines", () => {
	assert.equal(quoteLine("let x = 1;\r"), "let x = 1;");
	assert.equal(quoteLine("  indented\t"), "  indented\t");
	// Characters, not UTF-16 units: an astral character is never split.
	assert.equal(quoteLine("é".repeat(2001)), "é".repeat(2000));
	assert.equal(quoteLine("🙂".repeat(2001)), "🙂".repeat(2000));
});
