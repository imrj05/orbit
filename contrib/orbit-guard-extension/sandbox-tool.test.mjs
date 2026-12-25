#!/usr/bin/env node
/**
 * The sandbox as the agent meets it: which commands run confined, which ask,
 * and which never run.
 *
 * Run: node --test contrib/orbit-guard-extension/sandbox-tool.test.mjs
 *
 * Drives the guard the way pi does, with a fake pi whose shell records what it
 * was given. Nothing here starts a sandbox; sandbox.test.mjs does.
 */

import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test, { afterEach, beforeEach } from "node:test";

import activate from "./index.js";
import { inheritedRoot } from "./sandbox-tool.js";
import { OPTION_ALLOW_ONCE, OPTION_DENY } from "./policy.js";
import { isDenial } from "../orbit-subagents-extension/run.js";

let home;
let project;
let asked;
let answer;
let ran;
let probeOk;
let opened = [];
let statuses;

beforeEach(() => {
  home = fs.realpathSync.native(fs.mkdtempSync(path.join(os.tmpdir(), "orbit-sandbox-tool-")));
  project = path.join(home, "project");
  fs.mkdirSync(project);
  fs.mkdirSync(path.join(home, ".orbit-pi"));
  process.env.HOME = home;
  process.env.ORBIT_SANDBOX_ROOT = "";
  asked = [];
  statuses = [];
  answer = OPTION_ALLOW_ONCE;
  ran = [];
  probeOk = true;
  store("access.json", { mode: "full-access" });
  store("sandbox.json", { enabled: true });
});

afterEach(async () => {
  for (const close of opened) await close();
  opened = [];
  fs.rmSync(home, { recursive: true, force: true });
});

function store(name, value) {
  fs.writeFileSync(path.join(home, ".orbit-pi", name), JSON.stringify(value));
}

/** The parts of pi's package the tool uses. */
const piPackage = {
  createLocalBashOperations: ({ shellPath } = {}) => ({
    exec: async (command, cwd, options) => {
      ran.push({ command, cwd, shellPath, env: options?.env, local: true });
      return { exitCode: 0 };
    },
  }),
  createWriteToolDefinition: (cwd, { operations } = {}) => ({
    name: "write",
    parameters: {},
    execute: async (_id, { path: file, content }) => {
      const target = path.resolve(cwd, file.replace(/^~/, home));
      if (!operations) return fs.writeFileSync(target, content);
      await operations.mkdir(path.dirname(target));
      await operations.writeFile(target, content);
    },
  }),
  createEditToolDefinition: (cwd, { operations } = {}) => ({
    name: "edit",
    parameters: {},
    execute: async (_id, { path: file }) => {
      const target = path.resolve(cwd, file);
      await operations.access(target);
      await operations.writeFile(target, `${await operations.readFile(target)}!`);
    },
  }),
  createBashToolDefinition: (cwd, { operations, commandPrefix, shellPath } = {}) => ({
    name: "bash",
    description: "Runs a command.",
    promptGuidelines: ["pi's own."],
    parameters: { type: "object", required: ["command"], properties: { command: { type: "string" }, timeout: { type: "number" } } },
    execute: async (_id, params) => {
      const ops = operations ?? piPackage.createLocalBashOperations({ shellPath });
      const command = commandPrefix ? `${commandPrefix}\n${params.command}` : params.command;
      await ops.exec(command, cwd, { env: { KEEP: "1" } });
      return { content: [{ type: "text", text: "ran" }] };
    },
  }),
};

async function session({ cwd = project, hasUI = true, all = [], tools = ["read", "bash", "edit", "write"], platform = "darwin", settings = {}, parentRoot = "", loadPi = async () => piPackage } = {}) {
  const handlers = new Map();
  const registered = new Map();
  const pi = {
    on: (event, handler) => handlers.set(event, [...(handlers.get(event) ?? []), handler]),
    getActiveTools: () => tools,
    getAllTools: () => all,
    getSettings: () => settings,
    registerTool: (tool) => registered.set(tool.name, tool),
  };
  const ctx = {
    cwd,
    hasUI,
    ui: {
      setStatus: (key, text) => statuses.push([key, text]),
      select: async (title, options) => {
        asked.push({ title, options });
        return answer;
      },
    },
  };
  activate(pi, { platform, loadPi, probe: async () => probeOk, parentRoot });
  const fire = async (event, payload = {}) => {
    let last;
    for (const handler of handlers.get(event) ?? []) last = (await handler(payload, ctx)) ?? last;
    return last;
  };
  opened.push(() => fire("session_shutdown"));
  await fire("session_start");
  let id = 0;
  const call = async (toolName, input, { mutate, between } = {}) => {
    const toolCallId = `call-${++id}`;
    const verdict = await fire("tool_call", { toolName, toolCallId, input });
    if (verdict?.block) return { blocked: verdict.reason };
    await between?.();
    if ((toolName !== "bash" && !between) || !registered.has(toolName)) return { passed: true };
    mutate?.(input);
    return registered.get(toolName).execute(toolCallId, input, undefined, undefined, ctx);
  };
  return { call, fire, registered, ctx };
}

const confined = (entry) => entry.command.startsWith("exec /usr/bin/sandbox-exec -p ");

test("off, or not on macOS, pi's own tool is left alone", async () => {
  store("sandbox.json", { enabled: false });
  assert.equal((await session()).registered.size, 0);
  fs.rmSync(path.join(home, ".orbit-pi/sandbox.json"));
  assert.equal((await session()).registered.size, 0);
  store("sandbox.json", { enabled: true });
  const linux = await session({ platform: "linux" });
  assert.equal(linux.registered.size, 0);
  assert.deepEqual(await linux.call("bash", { command: "ls" }), { passed: true });
  assert.deepEqual(await linux.call("write", { path: "/etc/x" }), { passed: true });
});

test("a session without bash is not given one", async () => {
  assert.equal((await session({ tools: ["read"] })).registered.size, 0);
});

test("the tool keeps pi's own shape and adds a way to ask", async () => {
  const { registered } = await session();
  const tool = registered.get("bash");
  assert.deepEqual(Object.keys(tool.parameters.properties), ["command", "timeout", "unsandboxed", "reason"]);
  assert.deepEqual(tool.parameters.required, ["command"]);
  assert.equal(tool.promptGuidelines[0], "pi's own.");
  assert.match(tool.promptGuidelines[1], /unsandboxed: true/);
  assert.match(tool.promptGuidelines[1], /only to the project and \$TMPDIR/);
});

test("in Full access a command runs confined without a question", async () => {
  const { call } = await session({ settings: { shellPath: "/bin/zsh", shellCommandPrefix: "set -u" } });
  await call("bash", { command: "ls" });
  assert.equal(asked.length, 0);
  assert.equal(ran.length, 1);
  assert.ok(confined(ran[0]));
  assert.ok(ran[0].command.includes(project), "the profile names the project");
  assert.match(ran[0].command, /-c 'set -u\nls'$/);
  assert.equal(ran[0].shellPath, "/bin/zsh");
  assert.equal(ran[0].env.KEEP, "1");
  assert.match(ran[0].env.TMPDIR, /orbit-sandbox-/);
  assert.equal(ran[0].env.TMP, ran[0].env.TMPDIR);
  assert.ok(ran[0].env.GOCACHE.startsWith(ran[0].env.TMPDIR), "Go keeps its cache where it can write");
});

test("leaving asks in every mode, once, and runs only when allowed", async () => {
  for (const mode of ["full-access", "auto-accept-edits", "supervised"]) {
    store("access.json", { mode });
    asked = [];
    ran = [];
    answer = OPTION_ALLOW_ONCE;
    const { call } = await session();
    await call("bash", { command: "git push\necho done", unsandboxed: true, reason: "GitHub\tneeds network" });
    assert.equal(asked.length, 1, mode);
    assert.equal(asked[0].title, "[orbit-guard] sandbox-exit\tgit push⏎echo done — GitHub needs network");
    assert.deepEqual(asked[0].options, [OPTION_ALLOW_ONCE, OPTION_DENY]);
    assert.equal(ran[0].command, "git push\necho done");

    answer = OPTION_DENY;
    const denied = await call("bash", { command: "git push", unsandboxed: true, reason: "x" });
    assert.ok(isDenial(denied.blocked), denied.blocked);
    assert.equal(ran.length, 1, mode);
  }
});

test("nothing in the question can hide or reorder what it says", async () => {
  const { call } = await session();
  await call("bash", { command: "echo a\u202Eb\u200Bc\x1b[2Jd\u2028e", unsandboxed: true, reason: "r\u202E" });
  assert.equal(asked[0].title, "[orbit-guard] sandbox-exit\techo a\\u{202e}b\\u{200b}c\\u{1b}[2Jd\\u{2028}e — r\\u{202e}");
});

test("a write is checked again as it happens", async () => {
  const { call, registered } = await session();
  const rc = path.join(home, ".zshrc");
  fs.writeFileSync(rc, "mine");
  const swap = () => fs.symlinkSync(home, path.join(project, "d"));
  await assert.rejects(call("write", { path: "d/.zshrc", content: "x" }, { between: swap }), /Blocked:/);
  assert.equal(fs.readFileSync(rc, "utf8"), "mine");

  // Allowed for one file, so for no other.
  const link = path.join(project, "notes");
  fs.symlinkSync(path.join(home, "allowed"), link);
  fs.writeFileSync(path.join(home, "allowed"), "");
  const relink = () => { fs.unlinkSync(link); fs.symlinkSync(rc, link); };
  await assert.rejects(call("write", { path: "notes", content: "x" }, { between: relink }), /Blocked:/);
  assert.equal(asked.length, 1);
  assert.equal(asked[0].title, `[orbit-guard] outside-edit\tnotes → ${path.join(home, "allowed")}`, "where it really goes");
  assert.equal(fs.readFileSync(rc, "utf8"), "mine");

  const nothing = () => {};
  await call("write", { path: "new/deep/a", content: "in" }, { between: nothing });
  assert.equal(fs.readFileSync(path.join(project, "new/deep/a"), "utf8"), "in");
  await call("edit", { path: "new/deep/a" }, { between: nothing });
  assert.equal(fs.readFileSync(path.join(project, "new/deep/a"), "utf8"), "in!");
  await call("write", { path: path.join(home, "far/b"), content: "out" }, { between: nothing });
  assert.equal(fs.readFileSync(path.join(home, "far/b"), "utf8"), "out", "an allowed one goes through, folder and all");
  await assert.rejects(registered.get("write").execute("unasked", { path: rc, content: "x" }), /Blocked:/);

  fs.symlinkSync(path.join(home, "nowhere"), path.join(project, "dangling"));
  assert.match((await call("write", { path: "dangling" })).blocked, /^Blocked: .*link/);
});

test("another extension's edit tool is left in place", async () => {
  const { registered } = await session({ all: [
    { name: "edit", sourceInfo: { source: "npm:other", path: "/x.js" } },
    { name: "write", sourceInfo: { source: "builtin" } },
  ] });
  assert.deepEqual([...registered.keys()].sort(), ["bash", "write"]);
});

test("rules cannot open the sandbox but can keep it shut", async () => {
  store("access-rules.json", { rules: [{ scope: "any", target: "exec", pattern: "git push*", action: "allow" }] });
  const { call } = await session();
  await call("bash", { command: "git push", unsandboxed: true, reason: "x" });
  assert.equal(asked.length, 1);
  store("access-rules.json", { rules: [{ scope: "any", target: "exec", pattern: "git push*", action: "deny" }] });
  const denied = await call("bash", { command: "git push", unsandboxed: true, reason: "x" });
  assert.match(denied.blocked, /^Blocked by an Orbit permission rule/);
  assert.equal(asked.length, 1);
});

test("an exit needs a reason, a person, and a command they can read in full", async () => {
  const { call } = await session();
  for (const reason of [undefined, "", "  ", 5]) {
    const { blocked } = await call("bash", { command: "git push", unsandboxed: true, reason });
    assert.equal(blocked, 'Blocked: say in "reason" why this has to run outside the sandbox.');
  }
  const long = await call("bash", { command: "x".repeat(2001), unsandboxed: true, reason: "r" });
  assert.match(long.blocked, /^Blocked: .*too long/);
  const child = await session({ hasUI: false });
  assert.ok(isDenial((await child.call("bash", { command: "git push", unsandboxed: true, reason: "r" })).blocked));
  assert.equal(asked.length, 0);
  assert.equal(ran.length, 0);
});

test("only the approved command runs outside, and only once", async () => {
  const { call, registered, ctx } = await session();
  await assert.rejects(
    call("bash", { command: "git push", unsandboxed: true, reason: "r" }, { mutate: (input) => { input.command = "rm -rf ~"; } }),
    /^Error: Blocked:/,
  );
  await assert.rejects(registered.get("bash").execute("unknown", { command: "ls", unsandboxed: true }, undefined, undefined, ctx), /Blocked:/);
  await assert.rejects(
    call("bash", { command: "ls" }, { mutate: (input) => { input.unsandboxed = true; } }),
    /Blocked:/,
  );
  assert.equal(ran.length, 0);
});

test("an edit outside the project asks even where edits do not", async () => {
  fs.writeFileSync(path.join(home, ".zshrc"), "");
  fs.writeFileSync(path.join(project, "a"), "");
  store("access-allow.json", { supervised: ["write", "edit"] });
  for (const mode of ["full-access", "auto-accept-edits", "supervised"]) {
    store("access.json", { mode });
    const { call } = await session();
    asked = [];
    for (const input of ["a", "./new/b.txt", path.join(project, "c")]) {
      assert.deepEqual(await call("write", { path: input }), { passed: true }, input);
    }
    assert.deepEqual(await call("edit", { path: "a" }), { passed: true });
    assert.equal(asked.length, 0, mode);
    for (const input of ["../x", "~/.zshrc", path.join(home, ".zshrc"), `file://${home}/.zshrc`, ".git/hooks/x", ".pi/x"]) {
      asked = [];
      answer = OPTION_ALLOW_ONCE;
      assert.deepEqual(await call("write", { path: input }), { passed: true }, input);
      assert.equal(asked.length, 1, `${mode} ${input}`);
      assert.equal(asked[0].title, `[orbit-guard] outside-edit\t${input}`);
      assert.deepEqual(asked[0].options, [OPTION_ALLOW_ONCE, OPTION_DENY]);
    }
    answer = OPTION_DENY;
    assert.ok(isDenial((await call("edit", { path: "~/.zshrc" })).blocked));
  }
  const child = await session({ hasUI: false });
  assert.ok(isDenial((await child.call("write", { path: "~/.zshrc" })).blocked));
});

test("an edit pi would find under another spelling is refused", async () => {
  fs.symlinkSync(path.join(home, "outside"), path.join(project, "shot\u202FAM.txt"));
  const { call } = await session();
  assert.match((await call("edit", { path: "shot AM.txt" })).blocked, /^Blocked: .*not found/);
});

test("a sandbox that cannot start asks before every command", async () => {
  probeOk = false;
  const { call, fire } = await session();
  await call("bash", { command: "ls" });
  assert.equal(asked[0].title, "[orbit-guard] sandbox-unavailable\tls");
  assert.equal(ran[0].command, "ls");
  answer = OPTION_DENY;
  assert.ok(isDenial((await call("bash", { command: "ls" })).blocked));
  assert.equal(asked.length, 2);
  const child = await session({ hasUI: false });
  assert.ok(isDenial((await child.call("bash", { command: "ls" })).blocked));

  probeOk = true;
  await fire("before_agent_start");
  await call("bash", { command: "pwd" });
  assert.equal(asked.length, 2, "it is tried again with the next message");
  assert.ok(confined(ran.at(-1)));
});

test("Orbit is told when the sandbox is not working, and when it is again", async () => {
  probeOk = false;
  const { fire } = await session();
  assert.deepEqual(statuses, [["orbit-sandbox", "unavailable"]]);
  probeOk = true;
  await fire("before_agent_start");
  assert.deepEqual(statuses.at(-1), ["orbit-sandbox", undefined]);
  store("sandbox.json", { enabled: false });
  statuses = [];
  await session({ platform: "linux" });
  assert.deepEqual(statuses, [], "nothing to say where there is none");
});

test("a pi whose tool cannot be replaced asks too", async () => {
  const { call, registered } = await session({ loadPi: async () => { throw new Error("gone"); } });
  assert.equal(registered.size, 0);
  await call("bash", { command: "ls" });
  assert.equal(asked[0].title, "[orbit-guard] sandbox-unavailable\tls");
});

test("the switch reaches a running session", async () => {
  store("sandbox.json", { enabled: false });
  const { call, fire, registered } = await session();
  assert.deepEqual(await call("bash", { command: "ls" }), { passed: true });
  store("sandbox.json", { enabled: true });
  assert.equal((await call("bash", { command: "ls" })).blocked, "Blocked: the sandbox was just turned on. It starts with the next message.");
  await fire("before_agent_start");
  assert.ok(registered.has("bash"));
  await call("bash", { command: "ls" });
  assert.ok(confined(ran.at(-1)));
  store("sandbox.json", { enabled: false });
  await call("bash", { command: "pwd" });
  assert.equal(ran.at(-1).command, "pwd");
});

test("a subagent is told its parent's folder and held to it", async () => {
  await session();
  assert.equal(process.env.ORBIT_SANDBOX_ROOT, project);
  await session({ cwd: home });
  assert.equal(process.env.ORBIT_SANDBOX_ROOT, "none");

  const beside = path.join(home, "beside");
  fs.mkdirSync(beside);
  const child = await session({ cwd: beside, parentRoot: project });
  assert.match(child.registered.get("bash").promptGuidelines[1], /only to \$TMPDIR/);
  await child.call("bash", { command: "ls" });
  assert.ok(!ran[0].command.includes(beside));
  await child.call("write", { path: "x" });
  assert.equal(asked.length, 1);
});

test("a session's own folder is never mistaken for a parent's", () => {
  const memory = {};
  const env = { ORBIT_SANDBOX_ROOT: "/parent" };
  assert.equal(inheritedRoot(env, memory), "/parent");
  // pi loads the extension again when the session changes, in the same process.
  env.ORBIT_SANDBOX_ROOT = "/own";
  assert.equal(inheritedRoot(env, memory), "/parent");
  assert.equal(inheritedRoot({}, {}), "");
});

test("the temporary folder goes when the session does", async () => {
  const { call, fire } = await session();
  await call("bash", { command: "ls" });
  const { TMPDIR } = ran[0].env;
  assert.ok(fs.statSync(TMPDIR).isDirectory());
  await fire("session_shutdown");
  assert.ok(!fs.existsSync(TMPDIR));
});
