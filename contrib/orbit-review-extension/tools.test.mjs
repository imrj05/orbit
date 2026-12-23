/**
 * Behaviour tests for the review tools: a fake `pi`, a fake branch and temp
 * folders (with a real `git init` where a repository root is needed).
 *
 * Run: node --test contrib/orbit-review-extension/*.test.mjs
 */

import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test, { after, mock } from "node:test";

import activate from "./index.js";

const temps = [];
after(() => {
	for (const dir of temps) fs.rmSync(dir, { recursive: true, force: true });
});

function folder(files = {}) {
	const dir = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), "orbit-review-")));
	temps.push(dir);
	for (const [name, content] of Object.entries(files)) write(dir, name, content);
	return dir;
}

function write(dir, name, content) {
	fs.mkdirSync(path.dirname(path.join(dir, name)), { recursive: true });
	fs.writeFileSync(path.join(dir, name), content);
}

function repository(files) {
	const dir = folder(files);
	execFileSync("git", ["init", "--quiet"], { cwd: dir });
	return dir;
}

let calls = 0;

/** A session: the branch pi would hold, and the extension loaded over it. */
function session(cwd, overrides) {
	const tools = new Map();
	const handlers = new Map();
	const branch = [{ type: "message", id: "e0", message: { role: "user", content: "hello" } }];
	const pi = {
		registerTool: (tool) => tools.set(tool.name, tool),
		registerCommand: () => {},
		appendEntry: () => {},
		on: (event, handler) => handlers.set(event, handler),
	};
	activate(pi, overrides);
	const ctx = { cwd, sessionManager: { getBranch: () => [...branch] } };
	const append = (entry) => branch.push({ id: `e${branch.length}`, ...entry });
	/** Run a tool without its result reaching the branch, as inside a batch. */
	const call = async (name, params, toolCallId = `call-${++calls}`) => {
		const result = await tools.get(name).execute(toolCallId, params, undefined, undefined, ctx);
		return { ...result, toolName: name, toolCallId, text: result.content[0].text };
	};
	/** Put a result on the branch, as pi does once the batch is done. */
	const persist = ({ toolName, toolCallId, content, details }) =>
		append({ type: "message", message: { role: "toolResult", toolName, toolCallId, content, details, isError: false } });
	const run = async (name, params) => {
		const result = await call(name, params);
		persist(result);
		return result;
	};
	/** A person's comment, as it arrives in a prompt. */
	const comment = (thread, body = "This races.", side = "new", range = "2-2", file = "a.txt") =>
		append({
			type: "message",
			message: {
				role: "user",
				content: `Review comments. Answer each in its thread with review_reply; call review_resolve when it is done.\n\n[review ${thread} ${side} ${range}] ${file}\n> two\n  ${body.replaceAll("\n", "\n  ")}`,
			},
		});
	const fire = (event) => handlers.get(event)({}, ctx);
	return { tools, branch, call, run, persist, comment, fire };
}

const list = async (s, params = {}) => (await s.call("review_comments", params)).text;

test("four tools are registered with plain schemas and the guidance", () => {
	const { tools } = session(folder());
	assert.deepEqual([...tools.keys()], ["review_comments", "review_comment", "review_reply", "review_resolve"]);
	for (const tool of tools.values()) {
		assert.equal(tool.parameters.type, "object");
		assert.equal(tool.parameters.additionalProperties, false);
		assert.equal(tool.exposure, "model-only");
		assert.ok(tool.description && tool.promptSnippet);
		assert.deepEqual(tool.promptGuidelines, [
			"Answer review comments in their threads with review_reply. Call review_resolve only when the comment is done. When asked to review changes, leave comments on lines with review_comment instead of listing them in chat.",
		]);
	}
});

test("an empty list says so", async () => {
	const s = session(folder());
	assert.equal(await list(s), "No open review comments.");
	assert.equal(await list(s, { all: true }), "No open review comments.");
});

test("the list shows open threads, and resolved ones with all", async () => {
	const s = session(folder());
	s.comment("r000001", "This races.\n\nIt needs the lock.");
	s.comment("r000002", "Old one.", "old", "3-4", "b.txt");
	await s.run("review_reply", { thread: "r000001", body: "Locked now." });
	await s.run("review_resolve", { thread: "r000002" });
	assert.equal(
		await list(s),
		[
			"1 open review comment thread.",
			"",
			"[r000001] a.txt:2 - open",
			"> two",
			"Person:",
			"  This races.",
			"  ",
			"  It needs the lock.",
			"You:",
			"  Locked now.",
		].join("\n"),
	);
	const all = await list(s, { all: true });
	assert.match(all, /^2 review comment threads\./);
	assert.match(all, /\n\n\[r000002\] b\.txt:3-4 \(old side\) - resolved\n> two\nPerson:\n  Old one\.$/);
});

test("reply and resolve return the details the fold reads", async () => {
	const s = session(folder());
	s.comment("r000001");
	const reply = await s.run("review_reply", { thread: "r000001", body: "  Done.\n" });
	assert.deepEqual(reply.details, { v: 1, review: "reply", thread: "r000001", body: "Done." });
	const resolved = await s.run("review_resolve", { thread: "r000001" });
	assert.deepEqual(resolved.details, { v: 1, review: "state", thread: "r000001", resolved: true });
	assert.equal(resolved.text, "Resolved thread r000001.");
	assert.equal((await s.run("review_resolve", { thread: "r000001" })).text, "Thread r000001 is already resolved.");
	const reopened = await s.run("review_resolve", { thread: "r000001", resolved: false });
	assert.deepEqual(reopened.details, { v: 1, review: "state", thread: "r000001", resolved: false });
	assert.equal(reopened.text, "Reopened thread r000001.");
	assert.equal(
		(await s.run("review_resolve", { thread: "r000001", resolved: false })).text,
		"Thread r000001 is already open.",
	);
});

test("an unknown thread is an error that says how to list threads", async () => {
	const s = session(folder());
	const unknown = /No review thread "r999999"\. Call review_comments to list them\./;
	await assert.rejects(s.call("review_reply", { thread: "r999999", body: "x" }), unknown);
	await assert.rejects(s.call("review_resolve", { thread: "r999999" }), unknown);
});

test("a comment quotes the file as on disk, from the Git root", async () => {
	const root = repository({ "src/a.txt": "one\r\n\ttwo  \r\nthree\r\n" });
	const s = session(path.join(root, "src"));
	const made = await s.run("review_comment", { path: "src/../src/a.txt", line: 2, endLine: 3, body: " Look. " });
	const { thread, ...details } = made.details;
	assert.match(thread, /^r[0-9a-z]{6}$/);
	assert.deepEqual(details, {
		v: 1,
		review: "comment",
		path: "src/a.txt",
		side: "new",
		start: 2,
		end: 3,
		quote: ["\ttwo  ", "three"],
		body: "Look.",
	});
	assert.equal(made.text, `Commented on src/a.txt:2-3 (thread ${thread}).`);
});

test("without a repository the working folder is the root", async () => {
	const dir = folder({ "a.txt": "one\ntwo" });
	const s = session(dir);
	const made = await s.run("review_comment", { path: path.join(dir, "a.txt"), line: 2, body: "Last line." });
	assert.equal(made.details.path, "a.txt");
	assert.deepEqual(made.details.quote, ["two"]);
});

test("a path through a link inside the root is refused, and names the real one", async () => {
	const dir = repository({ ".env": "SECRET=1\n", "real/deep/a.txt": "one\n" });
	fs.symlinkSync(".env", path.join(dir, "public.txt"));
	fs.symlinkSync("real", path.join(dir, "alias"));
	fs.symlinkSync("public.txt", path.join(dir, "twice.txt"));
	const s = session(dir);
	const cases = [
		["public.txt", ".env"],
		["twice.txt", ".env"],
		[path.join(dir, "public.txt"), ".env"],
		["alias/deep/a.txt", "real/deep/a.txt"],
		["real/../alias/deep/a.txt", "real/deep/a.txt"],
	];
	for (const [asked, real] of cases) {
		await assert.rejects(s.call("review_comment", { path: asked, line: 1, body: "x" }), (error) => {
			assert.equal(error.message, `${asked} goes through a link. Comment on ${real} instead.`);
			return true;
		});
	}
	assert.equal(await list(s), "No open review comments.");
	const made = await s.call("review_comment", { path: "real/deep/a.txt", line: 1, body: "x" });
	assert.equal(made.details.path, "real/deep/a.txt");
});

test("an absolute path through a link to the root is inside it", async () => {
	const root = repository({ "a.txt": "one\n" });
	const link = path.join(folder(), "link");
	fs.symlinkSync(root, link);
	const made = await session(link).call("review_comment", { path: path.join(link, "a.txt"), line: 1, body: "x" });
	assert.equal(made.details.path, "a.txt");
	const relative = await session(link).call("review_comment", { path: "a.txt", line: 1, body: "x" });
	assert.equal(relative.details.path, "a.txt");
	// A link below the root is still one when the root is reached through another.
	fs.symlinkSync("a.txt", path.join(root, "b.txt"));
	const through = session(link).call("review_comment", { path: path.join(link, "b.txt"), line: 1, body: "x" });
	await assert.rejects(through, /goes through a link\. Comment on a\.txt instead/);
});

test("another case is not a link, but a link to another case is", async (t) => {
	const dir = folder({ "Src/A.txt": "one\n" });
	const comment = (asked) => session(dir).call("review_comment", { path: asked, line: 1, body: "x" });
	if (fs.existsSync(path.join(dir, "src/a.txt"))) {
		assert.equal((await comment("src/a.txt")).details.path, "src/a.txt");
		return;
	}
	t.diagnostic("this file system tells case apart");
	fs.symlinkSync("Src", path.join(dir, "src"));
	await assert.rejects(comment("src/A.txt"), /goes through a link\. Comment on Src\/A\.txt instead/);
});

test("a long quoted line is cut, the one exception", async () => {
	const dir = folder({ "a.txt": `${"\u{1F600}".repeat(2001)}\n` });
	const made = await session(dir).call("review_comment", { path: "a.txt", line: 1, body: "x" });
	assert.equal(made.details.quote[0], "\u{1F600}".repeat(2000));
});

test("limits are inclusive and count code points", async () => {
	const dir = folder({ "a.txt": "x\n".repeat(50), "big.txt": `${"x".repeat(5 * 1024 * 1024 - 1)}\n` });
	const s = session(dir);
	const body = "\u{1F600}".repeat(4000);
	const made = await s.call("review_comment", { path: "a.txt", line: 1, endLine: 50, body });
	assert.equal(made.details.quote.length, 50);
	assert.equal(made.details.body, body);
	await s.call("review_comment", { path: "big.txt", line: 1, body: "x" });
});

test("a comment that cannot be stored is refused", async () => {
	const outside = folder({ "secret.txt": "secret\n" });
	const dir = folder({
		"a.txt": "one\ntwo\n",
		"long.txt": "x\n".repeat(60),
		"empty.txt": "",
		"big.txt": "x".repeat(5 * 1024 * 1024 + 1),
		"binary.bin": "a\0b\n",
		"new\nline.txt": "one\n",
		"sub/keep.txt": "",
	});
	fs.symlinkSync(path.join(outside, "secret.txt"), path.join(dir, "leak.txt"));
	fs.symlinkSync(outside, path.join(dir, "leakdir"));
	const s = session(dir);
	const cases = [
		[{ path: "../x" }, /outside/],
		[{ path: `../${path.basename(outside)}/secret.txt` }, /outside/],
		[{ path: path.join(outside, "secret.txt") }, /outside/],
		[{ path: "leak.txt" }, /outside/],
		[{ path: "leakdir/secret.txt" }, /outside/],
		[{ path: "missing.txt" }, /missing\.txt/],
		[{ path: "sub" }, /not a file/],
		[{ path: "new\nline.txt" }, /newline/],
		[{ path: "" }, /path/],
		[{ line: 3 }, /has 2 lines/],
		[{ line: 1, endLine: 3 }, /has 2 lines/],
		[{ path: "empty.txt" }, /has 0 lines/],
		[{ line: 0 }, /line/],
		[{ line: 1.5 }, /line/],
		[{ line: 2, endLine: 1 }, /endLine/],
		[{ path: "long.txt", endLine: 51 }, /50 lines/],
		[{ path: "big.txt" }, /5 MB/],
		[{ path: "binary.bin" }, /binary/],
		[{ body: "" }, /empty/],
		[{ body: " \n\t " }, /empty/],
		[{ body: "x".repeat(4001) }, /4,000/],
	];
	for (const [params, expected] of cases) {
		await assert.rejects(
			s.call("review_comment", { path: "a.txt", line: 1, body: "x", ...params }),
			expected,
			JSON.stringify(params).slice(0, 80),
		);
	}
	// Where a link leads outside is not told.
	fs.symlinkSync(path.join(outside, "gone.txt"), path.join(dir, "broken.txt"));
	for (const asked of ["leak.txt", "leakdir/secret.txt", "leakdir/gone.txt", "broken.txt"]) {
		await assert.rejects(s.call("review_comment", { path: asked, line: 1, body: "x" }), (error) => {
			assert.ok(error.message.startsWith(asked), error.message);
			assert.ok(!`${error.message}${error.path}${error.stack}`.includes(path.basename(outside)), error.message);
			return true;
		});
	}
	assert.equal(await list(s), "No open review comments.");
	s.comment("r000001");
	await assert.rejects(s.call("review_reply", { thread: "r000001", body: "  " }), /empty/);
	await assert.rejects(s.call("review_reply", { thread: "r000001", body: "x".repeat(4001) }), /4,000/);
});

test("new ids avoid those on the branch and those made this turn", async () => {
	const dir = folder({ "a.txt": "one\n" });
	// Six draws make an id: `r000000`, again, `r111111`, again, `r222222`.
	const draws = [0, 0, 1, 1, 2].flatMap((digit) => Array(6).fill(digit));
	const s = session(dir, { randomInt: () => draws.shift() });
	s.comment("r000000");
	const first = await s.call("review_comment", { path: "a.txt", line: 1, body: "x" });
	const second = await s.call("review_comment", { path: "a.txt", line: 1, body: "y" });
	assert.equal(first.details.thread, "r111111");
	assert.equal(second.details.thread, "r222222");
});

test("work from earlier in the turn is seen before its results land, and once after", async () => {
	const s = session(folder({ "a.txt": "one\n" }));
	const made = await s.call("review_comment", { path: "a.txt", line: 1, body: "Here." });
	const { thread } = made.details;
	const reply = await s.call("review_reply", { thread, body: "More." });
	const resolved = await s.call("review_resolve", { thread });
	const expected = `1 review comment thread.\n\n[${thread}] a.txt:1 - resolved\n> one\nYou:\n  Here.\nYou:\n  More.`;
	assert.equal(await list(s, { all: true }), expected);
	assert.equal(await list(s), "No open review comments.");
	s.persist(made);
	assert.equal(await list(s, { all: true }), expected);
	s.persist(reply);
	s.persist(resolved);
	assert.equal(await list(s, { all: true }), expected);
});

test("a call id used again by a later turn does not hide the new result", async () => {
	const s = session(folder());
	s.comment("r000001");
	s.persist(await s.call("review_reply", { thread: "r000001", body: "first" }, "call_0"));
	s.comment("r000002");
	await s.call("review_reply", { thread: "r000002", body: "second" }, "call_0");
	assert.match(await list(s), /\[r000002\][^[]*You:\n  second/);
});

test("unlanded work is forgotten on another session or branch", async () => {
	for (const event of ["session_start", "session_tree"]) {
		const s = session(folder({ "a.txt": "one\n" }));
		await s.call("review_comment", { path: "a.txt", line: 1, body: "x" });
		s.fire(event);
		assert.equal(await list(s), "No open review comments.", event);
	}
	const s = session(folder({ "a.txt": "one\n" }));
	await s.call("review_comment", { path: "a.txt", line: 1, body: "x" });
	const [first] = s.branch.splice(0, 1, { type: "message", id: "other", message: { role: "user", content: "hi" } });
	assert.equal(await list(s), "No open review comments.");
	// Forgotten, not merely hidden.
	s.branch.splice(0, 1, first);
	assert.equal(await list(s), "No open review comments.");
});

test("a .git file, as in a worktree, marks the root", async () => {
	const root = folder({ ".git": "gitdir: /nowhere\n", "sub/a.txt": "one\n" });
	const made = await session(path.join(root, "sub")).call("review_comment", { path: "sub/a.txt", line: 1, body: "x" });
	assert.equal(made.details.path, "sub/a.txt");
});

test("core.worktree does not widen the root", async () => {
	const outside = folder({ "secret.txt": "secret\n" });
	const root = repository({ "sub/a.txt": "one\n" });
	execFileSync("git", ["config", "core.worktree", "/"], { cwd: root });
	const s = session(path.join(root, "sub"));
	const made = await s.call("review_comment", { path: "sub/a.txt", line: 1, body: "x" });
	assert.equal(made.details.path, "sub/a.txt");
	const secret = path.join(outside, "secret.txt");
	await assert.rejects(s.call("review_comment", { path: secret, line: 1, body: "x" }), /outside/);
});

test("no process is spawned", () => {
	for (const file of ["tools.js", "index.js", "threads.js"]) {
		assert.doesNotMatch(fs.readFileSync(new URL(file, import.meta.url), "utf8"), /child_process/, file);
	}
});

test("an outside absolute path is refused without touching it", async (t) => {
	const outside = folder({ "deep/secret.txt": "secret\n" });
	const s = session(repository({ "a.txt": "one\n" }));
	const touched = [];
	for (const name of ["accessSync", "existsSync", "lstatSync", "openSync", "readFileSync", "readlinkSync", "realpathSync", "statSync"]) {
		const real = fs[name];
		mock.method(fs, name, (file, ...rest) => {
			touched.push(String(file));
			return real(file, ...rest);
		});
	}
	t.after(() => mock.restoreAll());
	for (const asked of [path.join(outside, "deep", "secret.txt"), `../${path.basename(outside)}/deep/secret.txt`]) {
		await assert.rejects(s.call("review_comment", { path: asked, line: 1, body: "x" }), /outside/);
	}
	assert.ok(touched.length > 0, "the root was looked for");
	assert.deepEqual(touched.filter((file) => file.includes(path.basename(outside))), []);
});

test("a FIFO is refused without hanging", { skip: process.platform === "win32", timeout: 10_000 }, async () => {
	const dir = folder();
	execFileSync("mkfifo", [path.join(dir, "pipe")]);
	await assert.rejects(session(dir).call("review_comment", { path: "pipe", line: 1, body: "x" }), /not a file/);
});

test("a NUL in the path is refused, and a leading dash is only a name", async () => {
	const s = session(folder({ "-rf.txt": "one\n" }));
	await assert.rejects(s.call("review_comment", { path: "a\0b", line: 1, body: "x" }), /newline or NUL/);
	const made = await s.call("review_comment", { path: "-rf.txt", line: 1, body: "x" });
	assert.equal(made.details.path, "-rf.txt");
});
