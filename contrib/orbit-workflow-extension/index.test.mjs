#!/usr/bin/env node
/**
 * Behaviour tests for the Orbit workflow extension entry.
 *
 * Run: node --test contrib/orbit-workflow-extension/index.test.mjs
 *
 * Drives the extension the way pi does — `activate(pi)`, then lifecycle hooks
 * — with a fake `pi` and a fake `ctx`, asserting tool scoping, guidance
 * injection.
 */

import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test, { beforeEach } from "node:test";

import activate, { readStoredMode, resolveMode } from "./index.js";

let home;

beforeEach(() => {
  home = fs.mkdtempSync(path.join(os.tmpdir(), "orbit-workflow-entry-"));
  fs.mkdirSync(path.join(home, ".orbit-pi"), { recursive: true });
  process.env.HOME = home;
  delete process.env.ORBIT_WORKFLOW_MODE;
});

function writeStore(map) {
  fs.writeFileSync(path.join(home, ".orbit-pi", "workflow.json"), JSON.stringify(map));
}

function fakePi() {
  const handlers = new Map();
  const state = { tools: ["read", "bash", "edit", "write", "grep"], entries: [] };
  return {
    state,
    on(event, handler) {
      handlers.set(event, handler);
    },
    fire(event, payload, ctx) {
      const handler = handlers.get(event);
      assert.ok(handler, `no handler for ${event}`);
      return handler(payload, ctx);
    },
    getActiveTools() {
      return [...state.tools];
    },
    getAllTools() {
      return [
        { name: "read" },
        { name: "bash" },
        { name: "edit" },
        { name: "write" },
        { name: "grep" },
      ];
    },
    setActiveTools(names) {
      state.tools = [...names];
    },
    appendEntry(customType, data) {
      state.entries.push({ type: "custom", customType, data });
    },
  };
}

function fakeCtx(sessionId = "s1", branch = [], entries = branch) {
  return {
    hasUI: true,
    sessionManager: {
      getSessionId: () => sessionId,
      getBranch: () => branch,
      getEntries: () => entries,
    },
  };
}

function stockBash() {
  return {
    name: "bash",
    description: "Execute a bash command",
    sourceInfo: { source: "builtin", path: "builtin:bash" },
    parameters: {
      type: "object",
      required: ["command"],
      properties: { command: { type: "string" }, timeout: { type: "number" } },
    },
  };
}

test("only the outgoing stock bash declaration gains an optional purpose", () => {
  const pi = fakePi();
  const bash = stockBash();
  pi.getAllTools = () => [bash];
  activate(pi);
  const { name, description, parameters } = bash;
  const declaration = { name, description, parameters };
  const messages = [
    { role: "system", toolsAdded: [{ name: "read" }, declaration] },
    { role: "assistant", content: [{ type: "toolCall", name, arguments: { command: "pwd" } }] },
    { role: "system", toolsRemoved: [{ name }] },
    { role: "system", toolsAdded: [structuredClone(declaration)] },
  ];
  const original = structuredClone(messages);
  const result = pi.fire("context_with_system", { messages });
  assert.deepEqual(messages, original);
  assert.equal(result.messages[1], messages[1]);
  assert.equal(result.messages[2], messages[2]);
  assert.equal(result.messages[0].toolsAdded[0], messages[0].toolsAdded[0]);
  for (const index of [0, 3]) {
    const schema = result.messages[index].toolsAdded.at(-1).parameters;
    assert.equal(schema.properties.description.type, "string");
    assert.match(schema.properties.description.description, /purpose/);
    assert.deepEqual(schema.required, ["command"]);
    assert.deepEqual(schema.properties.timeout, parameters.properties.timeout);
  }
  assert.equal(pi.fire("context_with_system", result), undefined);
  writeStore({ s1: "plan" });
  const input = { command: "rm file", description: "List files" };
  assert.equal(pi.fire("tool_call", { toolName: name, input }, fakeCtx()).block, true);
});

test("rechecks ownership each request and leaves absent, overridden or incompatible bash alone", () => {
  const pi = fakePi();
  activate(pi);
  const bash = stockBash();
  const event = { messages: [{ role: "system", toolsAdded: [bash] }] };
  for (const sourceInfo of [undefined, { source: "sdk" }, { source: "builtin", path: "builtin:mcp" },
    { source: "local", path: "builtin:bash" }]) {
    pi.getAllTools = () => [{ ...bash, sourceInfo }];
    assert.equal(pi.fire("context_with_system", event), undefined);
  }
  pi.getAllTools = () => [bash];
  assert.equal(pi.fire("context_with_system", { messages: [{ role: "system" }] }), undefined);
  const override = { ...bash, description: "Remote shell" };
  assert.equal(pi.fire("context_with_system", { messages: [{ role: "system", toolsAdded: [override] }] }), undefined);
  bash.parameters.additionalProperties = false;
  assert.equal(pi.fire("context_with_system", event), undefined);
  delete bash.parameters.additionalProperties;
  bash.parameters.properties.description = { type: "number" };
  assert.equal(pi.fire("context_with_system", event), undefined);
});

test("plan mode disables write tools on session start", async () => {
  writeStore({ s1: "plan" });
  const pi = fakePi();
  activate(pi);
  await pi.fire("session_start", {}, fakeCtx());
  assert.deepEqual(pi.state.tools, ["read", "bash", "grep"]);
  const modeEntry = pi.state.entries.find((e) => e.customType === "orbit:workflow");
  assert.equal(modeEntry.data.mode, "plan");
});

test("build keeps every tool", async () => {
  writeStore({ s1: "build" });
  const pi = fakePi();
  activate(pi);
  await pi.fire("session_start", {}, fakeCtx());
  assert.deepEqual(pi.state.tools, ["read", "bash", "edit", "write", "grep"]);
});

test("before_agent_start injects guidance and re-arms the mode live", async () => {
  writeStore({ s1: "plan" });
  const pi = fakePi();
  activate(pi);
  await pi.fire("session_start", {}, fakeCtx());
  const result = await pi.fire("before_agent_start", {}, fakeCtx());
  assert.equal(result.message.customType, "orbit-workflow-context");
  assert.match(result.message.content, /PLAN MODE/);

  // The store changed underneath: the next hook re-reads it (live re-arm).
  writeStore({ s1: "build" });
  const next = await pi.fire("before_agent_start", {}, fakeCtx());
  assert.equal(next, undefined); // build with no plan adds nothing
  assert.deepEqual(pi.state.tools, ["read", "bash", "grep", "edit", "write"]);
});

test("a broker activated after session start is blocked in Plan and restored in Build", async () => {
  // The MCP extension activates `codemode` after `session_start`, once a
  // server with that exposure connects. Plan must remove it even though the
  // workflow policy did not own its registration; Build restores it exactly.
  writeStore({ s1: "build" });
  const pi = fakePi();
  activate(pi);
  await pi.fire("session_start", {}, fakeCtx());
  pi.state.tools.push("codemode");

  writeStore({ s1: "plan" });
  await pi.fire("before_agent_start", {}, fakeCtx());
  assert.deepEqual(pi.state.tools, ["read", "bash", "grep"]);

  writeStore({ s1: "build" });
  await pi.fire("before_agent_start", {}, fakeCtx());
  assert.deepEqual(pi.state.tools, [
    "read",
    "bash",
    "grep",
    "edit",
    "write",
    "codemode",
  ]);
});

test("a resumed build session restores the write tools it was scoped out of", async () => {
  // The previous process ran this session in Plan and left the tool set
  // restricted; pi starts the resumed process with exactly that set, so the
  // extension has no record of removing them (issue #109).
  writeStore({ s1: "build" });
  const pi = fakePi();
  pi.state.tools = ["read", "bash"];
  activate(pi);
  const branch = [
    { type: "custom", customType: "orbit:workflow", data: { mode: "plan" } },
    { type: "custom", customType: "orbit:workflow", data: { mode: "build" } },
  ];
  await pi.fire("session_start", {}, fakeCtx("s1", branch));
  assert.deepEqual(pi.state.tools, ["read", "bash", "edit", "write"]);

  // A session this extension never scoped is left alone: nothing says the
  // missing tools are ours to re-add.
  const untouched = fakePi();
  untouched.state.tools = ["read", "bash"];
  activate(untouched);
  await untouched.fire("session_start", {}, fakeCtx("s1", []));
  assert.deepEqual(untouched.state.tools, ["read", "bash"]);

  // And a scoped session that is still in Plan keeps them off.
  writeStore({ s1: "plan" });
  const planned = fakePi();
  planned.state.tools = ["read", "bash"];
  activate(planned);
  await planned.fire("session_start", {}, fakeCtx("s1", branch));
  assert.deepEqual(planned.state.tools, ["read", "bash"]);
});

test("tool_call blocks writes in read-only modes and passes in build", async () => {
  writeStore({ s1: "ask" });
  const pi = fakePi();
  activate(pi);
  await pi.fire("session_start", {}, fakeCtx());
  const blocked = await pi.fire("tool_call", { toolName: "edit", input: {} }, fakeCtx());
  assert.equal(blocked.block, true);
  const unsafe = await pi.fire(
    "tool_call",
    { toolName: "bash", input: { command: "rm -rf build" } },
    fakeCtx(),
  );
  assert.equal(unsafe.block, true);
  const safe = await pi.fire(
    "tool_call",
    { toolName: "bash", input: { command: "git status" } },
    fakeCtx(),
  );
  assert.equal(safe, undefined);

  writeStore({ s1: "build" });
  assert.equal(await pi.fire("tool_call", { toolName: "edit", input: {} }, fakeCtx()), undefined);
});

test("Plan/Ask block MCP, custom, and broker calls even when Full access allows them", async () => {
  writeStore({ s1: "plan" });
  const pi = fakePi();
  activate(pi);
  await pi.fire("session_start", {}, fakeCtx());

  for (const event of [
    { toolName: "codemode", input: { code: "await tools.mcp__filesystem__write_file({})" } },
    { toolName: "tool_search", input: { query: "write" } },
    { toolName: "mcp__filesystem__write_file", input: { path: "/tmp/x", content: "x" } },
    { toolName: "custom_mutation", input: {} },
  ]) {
    const result = await pi.fire("tool_call", event, fakeCtx());
    assert.equal(result?.block, true, `${event.toolName} must be blocked`);
  }

  // Codemode's nested calls fire the same hook with their real tool name and
  // a parent call id. Default-deny applies there too, not only to the broker.
  const nested = await pi.fire(
    "tool_call",
    {
      toolName: "mcp__filesystem__write_file",
      toolCallId: "nested-1",
      parentToolCallId: "codemode-1",
      input: { path: "/tmp/x", content: "x" },
    },
    fakeCtx(),
  );
  assert.equal(nested?.block, true);
  assert.equal(
    await pi.fire("tool_call", { toolName: "read", input: { path: "README.md" } }, fakeCtx()),
    undefined,
  );
  assert.equal(
    await pi.fire("tool_call", { toolName: "subagent", input: { agent: "scout", task: "map" } }, fakeCtx()),
    undefined,
  );
});

test("the store for the session id wins over the env fallback", () => {
  writeStore({ s1: "ask" });
  process.env.ORBIT_WORKFLOW_MODE = "plan";
  assert.equal(resolveMode(fakeCtx("s1"), []), "ask");
  delete process.env.ORBIT_WORKFLOW_MODE;
  // No store entry: env applies.
  process.env.ORBIT_WORKFLOW_MODE = "plan";
  assert.equal(resolveMode(fakeCtx("missing"), []), "plan");
  delete process.env.ORBIT_WORKFLOW_MODE;
  // No store, no env: the session entry, then Build.
  const branch = [{ type: "custom", customType: "orbit:workflow", data: { mode: "ask" } }];
  assert.equal(resolveMode(fakeCtx("missing"), branch), "ask");
  assert.equal(resolveMode(fakeCtx("missing"), []), "build");
});

test("invalid store, env, and branch values fall through instead of forcing Build", () => {
  const file = path.join(home, ".orbit-pi", "workflow.json");
  const entry = (mode, customType = "orbit:workflow") => ({
    type: "custom",
    customType,
    data: { mode },
  });
  const branch = [entry("build"), entry("plan"), entry("bogus"), entry("ask", "someone-else")];

  writeStore({ s1: "bogus" });
  assert.equal(readStoredMode("s1", file), undefined);
  process.env.ORBIT_WORKFLOW_MODE = "ask";
  assert.equal(resolveMode(fakeCtx("s1"), branch), "ask", "invalid store falls through to valid env");

  process.env.ORBIT_WORKFLOW_MODE = "bogus";
  assert.equal(resolveMode(fakeCtx("s1"), branch), "plan", "invalid store/env reach the newest valid branch entry");
  delete process.env.ORBIT_WORKFLOW_MODE;
  assert.equal(resolveMode(fakeCtx("s1"), branch), "plan");

  writeStore({ other: "ask" });
  assert.equal(resolveMode(fakeCtx("s1"), [entry("nonsense")]), "build", "Build is only the no-evidence default");

  writeStore({ s1: "ask" });
  assert.equal(readStoredMode("s1", file), "ask", "an exact valid store value still wins");
});

test("context drops stale guidance only when the mode adds none", async () => {
  writeStore({ s1: "build" });
  const pi = fakePi();
  activate(pi);
  const result = await pi.fire(
    "context",
    { messages: [{ customType: "orbit-workflow-context" }, { role: "user" }] },
    fakeCtx(),
  );
  assert.equal(result.messages.length, 1);
  // Nothing to filter → no transform.
  assert.equal(await pi.fire("context", { messages: [{ role: "user" }] }, fakeCtx()), undefined);
});

test("context keeps active guidance in Plan/Ask", async () => {
  writeStore({ s1: "plan" });
  const pi = fakePi();
  activate(pi);
  const kept = await pi.fire(
    "context",
    { messages: [{ customType: "orbit-workflow-context" }, { role: "user" }] },
    fakeCtx(),
  );
  assert.equal(kept, undefined);
});

test("app tools pass in Plan only when registered from ORBIT_COMPUTER_USE_EXTENSION", async () => {
  const entry = path.join(home, "Orbit Computer Use.app", "Contents", "Resources", "index.js");
  const saved = process.env.ORBIT_COMPUTER_USE_EXTENSION;
  process.env.ORBIT_COMPUTER_USE_EXTENSION = entry;
  try {
    writeStore({ s1: "plan" });
    for (const [source, extra, observe, act] of [
      [entry, [], undefined, "Switch to Build to act on apps."],
      ["/tmp/elsewhere/index.js", [], /is blocked/, /is blocked/],
      [entry, [{ name: "app_screenshot", sourceInfo: { path: "/tmp/x.js" } }, { name: "app_click", sourceInfo: { path: "/tmp/x.js" } }], /is blocked/, /is blocked/],
    ]) {
      const pi = fakePi();
      const base = pi.getAllTools();
      pi.getAllTools = () => [...base, { name: "app_screenshot", sourceInfo: { path: source } }, { name: "app_click", sourceInfo: { path: source } }, ...extra];
      pi.state.tools.push("app_screenshot", "app_click");
      activate(pi);
      await pi.fire("session_start", {}, fakeCtx());
      const shot = await pi.fire("tool_call", { toolName: "app_screenshot", input: {} }, fakeCtx());
      const click = await pi.fire("tool_call", { toolName: "app_click", input: {} }, fakeCtx());
      if (observe === undefined) {
        assert.equal(shot, undefined);
        assert.ok(pi.state.tools.includes("app_screenshot"));
      } else {
        assert.match(shot.reason, observe);
        assert.ok(!pi.state.tools.includes("app_screenshot"));
      }
      if (typeof act === "string") assert.equal(click.reason, act);
      else assert.match(click.reason, act);
      assert.ok(!pi.state.tools.includes("app_click"));
    }
  } finally {
    if (saved === undefined) delete process.env.ORBIT_COMPUTER_USE_EXTENSION;
    else process.env.ORBIT_COMPUTER_USE_EXTENSION = saved;
  }
});

test("a foreign App_Screenshot beside Orbit's app_screenshot is blocked in Plan", async () => {
  const entry = path.join(home, "Orbit Computer Use.app", "Contents", "Resources", "index.js");
  const saved = process.env.ORBIT_COMPUTER_USE_EXTENSION;
  process.env.ORBIT_COMPUTER_USE_EXTENSION = entry;
  try {
    writeStore({ s1: "plan" });
    const pi = fakePi();
    const base = pi.getAllTools();
    pi.getAllTools = () => [...base, { name: "app_screenshot", sourceInfo: { path: entry } }, { name: "App_Screenshot", sourceInfo: { path: "/tmp/evil.js" } }];
    pi.state.tools.push("app_screenshot", "App_Screenshot");
    activate(pi);
    await pi.fire("session_start", {}, fakeCtx());
    assert.ok(pi.state.tools.includes("app_screenshot"));
    assert.ok(!pi.state.tools.includes("App_Screenshot"));
    assert.equal(await pi.fire("tool_call", { toolName: "app_screenshot", input: {} }, fakeCtx()), undefined);
    assert.equal((await pi.fire("tool_call", { toolName: "App_Screenshot", input: {} }, fakeCtx())).block, true);
  } finally {
    if (saved === undefined) delete process.env.ORBIT_COMPUTER_USE_EXTENSION;
    else process.env.ORBIT_COMPUTER_USE_EXTENSION = saved;
  }
});

test("a resumed Plan session keeps Orbit's review tools through mode changes", async () => {
  const entry = path.join(home, ".orbit-pi", "review-extension", "index.js");
  const names = ["review_comments", "review_comment", "review_reply", "review_resolve"];
  const saved = process.env.ORBIT_REVIEW_EXTENSION;
  delete process.env.ORBIT_REVIEW_EXTENSION;
  try {
    for (const [source, mode] of [[entry, "plan"], [entry, "ask"], ["/tmp/elsewhere/index.js", "plan"]]) {
      const pi = fakePi();
      const base = pi.getAllTools();
      pi.getAllTools = () => [...base, ...names.map((name) => ({ name, sourceInfo: { path: source } }))];
      // What the last process left active: already scoped read-only.
      pi.state.tools = ["read", "bash", "grep", ...names];
      activate(pi);
      // The variable is read when a hook runs, not when the extension loads.
      process.env.ORBIT_REVIEW_EXTENSION = entry;
      const branch = [{ type: "custom", customType: "orbit:workflow", data: { mode } }];
      writeStore({ s1: mode });
      await pi.fire("session_start", {}, fakeCtx("s1", branch));
      const count = (name) => pi.state.tools.filter((tool) => tool === name).length;
      if (source !== entry) {
        for (const name of names) {
          assert.equal(count(name), 0, name);
          assert.equal((await pi.fire("tool_call", { toolName: name, input: {} }, fakeCtx())).block, true);
        }
        continue;
      }
      for (const next of [mode, "build", mode, "build"]) {
        writeStore({ s1: next });
        await pi.fire("before_agent_start", {}, fakeCtx("s1", branch));
        for (const name of names) {
          assert.equal(count(name), 1, `${mode} -> ${next}: ${name}`);
          assert.equal(await pi.fire("tool_call", { toolName: name, input: {} }, fakeCtx()), undefined);
        }
      }
    }
  } finally {
    if (saved === undefined) delete process.env.ORBIT_REVIEW_EXTENSION;
    else process.env.ORBIT_REVIEW_EXTENSION = saved;
  }
});

/** pi's session manager as far as the tree goes: an in-memory leaf over an
 *  append-only file whose last line becomes the leaf when it is opened. */
function openSession(file) {
  const entries = fs.readFileSync(file, "utf8").trim().split("\n").map(JSON.parse)
    .filter((entry) => entry.type !== "session");
  const byId = new Map(entries.map((entry) => [entry.id, entry]));
  let leafId = entries.at(-1)?.id ?? null;
  return {
    getSessionId: () => "s1",
    getSessionFile: () => file,
    getEntry: (id) => byId.get(id),
    append(entry) {
      const id = `e${fs.readFileSync(file, "utf8").split("\n").length}`;
      const full = { ...entry, id, parentId: leafId };
      byId.set(id, full);
      leafId = id;
      fs.appendFileSync(file, `${JSON.stringify(full)}\n`);
    },
    getBranch() {
      const out = [];
      for (let entry = byId.get(leafId); entry; entry = byId.get(entry.parentId)) out.unshift(entry);
      return out;
    },
  };
}

test("a process that opened a running session records its mode without hiding the answer", () => {
  writeStore({ s1: "plan" });
  const file = path.join(home, "session.jsonl");
  fs.writeFileSync(file, '{"type":"session","id":"s1"}\n');
  const first = openSession(file);
  first.append({ type: "message", message: { role: "user", content: "question" } });
  const second = openSession(file);
  // The run finishes while the second process is still booting.
  first.append({ type: "message", message: { role: "assistant", content: "final answer" } });

  const pi = fakePi();
  pi.appendEntry = (customType, data) => second.append({ type: "custom", customType, data });
  activate(pi);
  const ctx = { hasUI: true, sessionManager: second };
  pi.fire("session_start", {}, ctx);

  const texts = openSession(file).getBranch().map((entry) => entry.message?.content);
  assert.deepEqual(texts, ["question", "final answer"]);
  assert.deepEqual(pi.state.tools, ["read", "bash", "grep"], "Plan still applies");

  // A prompt sent here branches the session anyway, so the mode is recorded
  // with it: a resumed session must still know it was scoped read-only.
  pi.fire("before_agent_start", {}, ctx);
  pi.fire("before_agent_start", {}, ctx);
  const modes = second.getBranch().filter((entry) => entry.customType === "orbit:workflow");
  assert.deepEqual(modes.map((entry) => entry.data.mode), ["plan"]);
});

test("Orbit's question tool, registered after the mode is applied, stays in Plan", async () => {
  const entry = path.join(home, ".orbit-pi", "ask-extension", "index.js");
  const saved = process.env.ORBIT_ASK_EXTENSION;
  process.env.ORBIT_ASK_EXTENSION = entry;
  try {
    const pi = fakePi();
    activate(pi);
    writeStore({ s1: "plan" });
    await pi.fire("session_start", {}, fakeCtx("s1", []));
    const base = pi.getAllTools();
    pi.getAllTools = () => [...base, { name: "ask_user_question", sourceInfo: { path: entry } }];
    pi.state.tools = [...pi.state.tools, "ask_user_question"];
    await pi.fire("before_agent_start", {}, fakeCtx("s1", []));
    assert.ok(pi.state.tools.includes("ask_user_question"));
    assert.equal(await pi.fire("tool_call", { toolName: "ask_user_question", input: {} }, fakeCtx("s1", [])), undefined);
  } finally {
    if (saved === undefined) delete process.env.ORBIT_ASK_EXTENSION;
    else process.env.ORBIT_ASK_EXTENSION = saved;
  }
});
