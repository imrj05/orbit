/**
 * Behaviour tests for `/orbit-review-state`, the command behind Orbit's Resolve
 * and Reopen.
 *
 * Run: node --test contrib/orbit-review-extension/*.test.mjs
 */

import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test from "node:test";

import activate from "./index.js";
import { foldEntries } from "./threads.js";

function session() {
	const tools = new Map();
	const commands = new Map();
	const appended = [];
	const branch = [
		{
			type: "message",
			id: "u1",
			message: {
				role: "user",
				content:
					"Review comments. Answer each in its thread with review_reply; call review_resolve when it is done.\n\n[review r000001 new 1-1] a.txt\n> one\n  Why?",
			},
		},
	];
	const pi = {
		registerTool: (tool) => tools.set(tool.name, tool),
		registerCommand: (name, options) => commands.set(name, options),
		appendEntry(customType, data) {
			appended.push({ customType, data });
			branch.push({ type: "custom", id: `c${branch.length}`, customType, data });
		},
		on: () => {},
	};
	activate(pi);
	const ctx = { cwd: os.tmpdir(), sessionManager: { getBranch: () => [...branch] } };
	const command = (args) => commands.get("orbit-review-state").handler(args, ctx);
	return { tools, commands, appended, branch, ctx, command };
}

test("the command appends the state as a custom entry", async () => {
	const s = session();
	assert.deepEqual([...s.commands.keys()], ["orbit-review-state"]);
	assert.ok(s.commands.get("orbit-review-state").description);
	await s.command('{"thread":"r000001","resolved":true}');
	await s.command(' {"thread":"r000001","resolved":false} ');
	assert.deepEqual(s.appended, [
		{ customType: "orbit:review", data: { v: 1, thread: "r000001", resolved: true } },
		{ customType: "orbit:review", data: { v: 1, thread: "r000001", resolved: false } },
	]);
	assert.equal(foldEntries(s.branch)[0].resolved, false);
});

test("bad JSON or an unknown thread appends nothing", async () => {
	const s = session();
	for (const args of [
		"",
		"not json",
		"null",
		"3",
		"[]",
		'{"thread":"r000001"}',
		'{"thread":"r000001","resolved":"yes"}',
		'{"thread":"r999999","resolved":true}',
		'{"resolved":true}',
	]) {
		await s.command(args);
	}
	assert.deepEqual(s.appended, []);
});

test("the command reaches a thread made earlier in this turn", async () => {
	const s = session();
	const dir = fs.mkdtempSync(path.join(os.tmpdir(), "orbit-review-"));
	try {
		fs.writeFileSync(path.join(dir, "a.txt"), "one\n");
		const made = await s.tools
			.get("review_comment")
			.execute("call-1", { path: "a.txt", line: 1, body: "x" }, undefined, undefined, { ...s.ctx, cwd: dir });
		await s.command(JSON.stringify({ thread: made.details.thread, resolved: true }));
		assert.equal(s.appended.length, 1);
	} finally {
		fs.rmSync(dir, { recursive: true, force: true });
	}
});
