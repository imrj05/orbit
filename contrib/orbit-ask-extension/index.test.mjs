/**
 * Behaviour tests for the `ask_user_question` tool.
 *
 * Run: node --test contrib/orbit-ask-extension/*.test.mjs
 */

import assert from "node:assert/strict";
import test from "node:test";

import activate, { ASK_TOOL } from "./index.js";

/** pi with `existing` tools; `start()` fires `session_start`. */
function fakePi(existing = []) {
	const tools = existing.map((name) => ({ name }));
	const handlers = [];
	activate({
		on: (event, handler) => event === "session_start" && handlers.push(handler),
		registerTool: (tool) => tools.push(tool),
		getAllTools: () => tools,
	});
	return { tools, start: () => handlers.forEach((handler) => handler({}, {})) };
}

/** Run the tool against scripted dialog replies, recording every dialog. */
async function ask(questions, replies, signal) {
	const pi = fakePi();
	pi.start();
	const dialogs = [];
	const reply = (method) => async (title, detail, options) => {
		dialogs.push({ method, title, detail, signal: options?.signal });
		return replies.shift();
	};
	const ctx = { hasUI: true, ui: { select: reply("select"), input: reply("input") } };
	const tool = pi.tools.find(({ name }) => name === ASK_TOOL);
	const result = await tool.execute("call", { questions }, signal, undefined, ctx);
	return { text: result.content[0].text, dialogs };
}

const FORMAT = {
	header: "Format",
	question: "Which format?",
	options: [{ label: "9:16", description: "Shorts" }, { label: "16:9" }],
};
const EXTRAS = { question: "Which extras?", multiSelect: true, options: [{ label: "Captions" }, { label: "Music" }, { label: "Logo" }] };
const answered = (pairs) => `User has answered your questions: ${pairs} You can now continue with the user's answers in mind.`;

test("the tool is registered once, at session start", () => {
	const pi = fakePi(["read"]);
	assert.deepEqual(pi.tools.map(({ name }) => name), ["read"]);
	pi.start();
	pi.start();
	assert.deepEqual(pi.tools.map(({ name }) => name), ["read", ASK_TOOL]);
	// Orbit tracks one questionnaire, so two calls must not overlap.
	assert.equal(pi.tools[1].executionMode, "sequential");
	// pi appends guidelines without the tool's name, so each has to say it.
	for (const line of pi.tools[1].promptGuidelines) assert.match(line, /ask_user_question/);
});

test("a question tool the person installed is left alone", () => {
	for (const name of ["ask_user_question", "ask_question", "ask_user"]) {
		const pi = fakePi([name]);
		pi.start();
		assert.equal(pi.tools.length, 1, name);
	}
});

test("options, typed answers and multi-select come back in one result", async () => {
	const { text, dialogs } = await ask(
		[FORMAT, { ...FORMAT, question: "Which topic?" }, EXTRAS],
		// The label of the last row is Orbit's own language; only the number counts.
		["1. 9:16", "3. Escribe algo.", "Time zones", "1,3"],
	);
	assert.equal(text, answered('"Which format?"="9:16". "Which topic?"="Time zones". "Which extras?"="Captions, Logo".'));
	assert.deepEqual(dialogs.map(({ method }) => method), ["select", "select", "input", "input"]);
	assert.deepEqual(dialogs[0].detail, ["1. 9:16 — Shorts", "2. 16:9", "3. Type something."]);
	assert.match(dialogs[0].title, /Which format\?/);
});

test("multi-select takes typed text, and out-of-range numbers are text", async () => {
	assert.equal((await ask([EXTRAS], ["Only subtitles"])).text, answered('"Which extras?"="Only subtitles".'));
	assert.equal((await ask([EXTRAS], ["1,9"])).text, answered('"Which extras?"="1,9".'));
	assert.equal((await ask([EXTRAS], ["2,2"])).text, answered('"Which extras?"="Music".'));
});

// What Orbit sends when a typed number could pass for a row (`ask.rs`,
// `replay_marks_a_typed_number_that_would_read_as_a_row`).
test("a typed number beside ticked options is not read as a row", async () => {
	const NUMBERS = { question: "How many?", multiSelect: true, options: [{ label: "2" }, { label: "3" }, { label: "4" }] };
	assert.equal((await ask([NUMBERS], ["2, “1”"])).text, answered('"How many?"="2, “1”".'));
	assert.equal((await ask([NUMBERS], ["“1, 3”"])).text, answered('"How many?"="“1, 3”".'));
	assert.equal((await ask([NUMBERS], ["1"])).text, answered('"How many?"="2".'));
});

test("an empty answer says so instead of looking chosen", async () => {
	assert.equal((await ask([EXTRAS], [""])).text, answered('"Which extras?"="(no answer)".'));
	assert.equal((await ask([FORMAT], ["3. Type something.", "  "])).text, answered('"Which format?"="(no answer)".'));
});

test("dismissing any question declines them all", async () => {
	for (const replies of [[undefined], ["1. 9:16", undefined], ["nonsense"], ["9. Nothing"]]) {
		const { text } = await ask([FORMAT, EXTRAS], replies);
		assert.equal(text, "User declined to answer questions");
	}
});

test("stopping the run reaches every dialog", async () => {
	const { signal } = new AbortController();
	const { dialogs } = await ask([FORMAT, EXTRAS], ["3. Type something.", "x", "1"], signal);
	assert.equal(dialogs.length, 3);
	for (const dialog of dialogs) assert.equal(dialog.signal, signal);
});

test("questions the answers could not be matched to are rejected", async () => {
	const bad = [
		[[], /1 to 4 questions/],
		[Array.from({ length: 5 }, (_, ix) => ({ ...FORMAT, question: `Q${ix}?` })), /1 to 4 questions/],
		[[{ ...FORMAT, question: " " }], /needs text/],
		[[FORMAT, FORMAT], /asked twice/],
		[[{ ...FORMAT, options: [{ label: "One" }] }], /2 to 6 options/],
		[[{ ...FORMAT, options: Array.from({ length: 7 }, (_, ix) => ({ label: `L${ix}` })) }], /2 to 6 options/],
		[[{ ...FORMAT, options: [{ label: "One" }, { label: "" }] }], /label/],
		[[{ ...FORMAT, options: [{ label: "One" }, { label: "One" }] }], /label/],
	];
	for (const [questions, reason] of bad) await assert.rejects(ask(questions, []), reason);
});

test("without a UI the model is told to ask in chat", async () => {
	const pi = fakePi();
	pi.start();
	await assert.rejects(pi.tools[0].execute("call", { questions: [FORMAT] }, undefined, undefined, { hasUI: false }), /in your reply/);
});
