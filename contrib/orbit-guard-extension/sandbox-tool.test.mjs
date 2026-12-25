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
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test, { afterEach, beforeEach } from "node:test";
import { setTimeout as sleep } from "node:timers/promises";

import activate from "./index.js";
import { inherited } from "./sandbox-tool.js";
import { LASTING_OPTIONS, OPTION_ALLOW_CHAT, OPTION_ALLOW_ONCE, OPTION_ALWAYS, OPTION_DENY } from "./policy.js";
import { isDenial } from "../orbit-subagents-extension/run.js";

let home;
let project;
let asked;
let answer;
let ran;
let probeOk;
let opened = [];
let statuses;
/** What a command does while it runs, given its proxy. */
let work;
let proxies;
let output;
let proxyFails;
let written;

/** Stands in for `startProxy`: a command "connects" by calling `reach`. */
async function fakeProxy({ allow, onBlocked }) {
  if (proxyFails) throw new Error("no port");
  const made = {
    port: 40000 + proxies.length,
    open: true,
    reach: async (site) => {
      const ok = await allow(site);
      if (!ok) onBlocked(site, false);
      return ok;
    },
    reachLocal: (site) => onBlocked(site, true),
    close: () => { made.open = false; },
  };
  proxies.push(made);
  return made;
}

/** Stands in for `writeInSandbox`, which sandbox.test.mjs tries for real. */
async function fakeWrite(profile, file, content) {
  written.push({ profile, file });
  if (content === undefined) fs.mkdirSync(file, { recursive: true });
  else fs.writeFileSync(file, content);
}

beforeEach(() => {
  written = [];
  home = fs.realpathSync.native(fs.mkdtempSync(path.join(os.tmpdir(), "orbit-sandbox-tool-")));
  project = path.join(home, "project");
  fs.mkdirSync(project);
  fs.mkdirSync(path.join(home, ".orbit-pi"));
  process.env.HOME = home;
  process.env.ORBIT_SANDBOX_ROOT = "";
  process.env.ORBIT_SANDBOX_ALLOW = "";
  asked = [];
  statuses = [];
  proxies = [];
  proxyFails = false;
  output = "";
  work = async () => {};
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
      const entry = { command, cwd, shellPath, env: options?.env, timeout: options?.timeout, output: "" };
      ran.push(entry);
      const send = (text) => { entry.output += text; };
      entry.onData = options?.onData;
      const stopped = new Promise((_, fail) => options?.signal?.addEventListener("abort", () => fail(new Error("aborted")), { once: true }));
      await Promise.race([work({ site: proxies.at(-1), send }), stopped]);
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
    execute: async (_id, params, signal) => {
      const ops = operations ?? piPackage.createLocalBashOperations({ shellPath });
      const command = commandPrefix ? `${commandPrefix}\n${params.command}` : params.command;
      let text = "";
      const onData = (data) => { text += data; };
      const env = { KEEP: "1", NO_PROXY: "a.com", all_proxy: "socks5://x", NODE_USE_SYSTEM_CA: "1", NPM_CONFIG_CACHE: "/x", https_proxy: "http://y" };
      await ops.exec(command, cwd, { env, onData, signal, timeout: params.timeout }).finally(() => { output = text; });
      return { content: [{ type: "text", text: text || "ran" }] };
    },
  }),
};

async function session({ cwd = project, hasUI = true, all = [], tools = ["read", "bash", "edit", "write"], platform = "darwin", settings = {}, parentRoot = "", parentAllow = "", loadPi = async () => piPackage } = {}) {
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
      select: async (title, options, { signal } = {}) => {
        asked.push({ title, options });
        if (typeof answer !== "function") return answer;
        const gone = new Promise((done) => signal?.addEventListener("abort", () => done(undefined), { once: true }));
        return Promise.race([answer(title), gone]);
      },
    },
  };
  activate(pi, { platform, loadPi, probe: async () => probeOk, parentRoot, parentAllow, proxy: fakeProxy, write: fakeWrite });
  const fire = async (event, payload = {}) => {
    let last;
    for (const handler of handlers.get(event) ?? []) last = (await handler(payload, ctx)) ?? last;
    return last;
  };
  opened.push(() => fire("session_shutdown"));
  await fire("session_start");
  let id = 0;
  const call = async (toolName, input, { mutate, between, signal } = {}) => {
    const toolCallId = `call-${++id}`;
    const verdict = await fire("tool_call", { toolName, toolCallId, input });
    if (verdict?.block) return { blocked: verdict.reason };
    await between?.();
    if ((toolName !== "bash" && !between) || !registered.has(toolName)) return { passed: true };
    mutate?.(input);
    return registered.get(toolName).execute(toolCallId, input, signal, undefined, ctx);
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
  assert.deepEqual(Object.keys(tool.parameters.properties), ["command", "timeout", "write", "unsandboxed", "reason"]);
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
  assert.match(ran[0].command, / '\/bin\/zsh' -c 'set -u\nls'$/);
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

test("nothing after blank space can be missed", async () => {
  const { call } = await session();
  const blank = ["\u00A0", "\u2003", "\u3000", " "].map((char) => char.repeat(200)).join("");
  await call("bash", { command: `git status${blank}; x\u2800\u3164\u115F\u1160\uFFA0\u034F`, unsandboxed: true, reason: "r" });
  assert.equal(asked[0].title, "[orbit-guard] sandbox-exit\tgit status ; x\\u{2800}\\u{3164}\\u{115f}\\u{1160}\\u{ffa0}\\u{34f} — r");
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
  const rules = (name) => written.findLast(({ file }) => file.endsWith(name)).profile;
  assert.ok(rules("deep/a").includes(`(subpath "${project}")`), "written as a command would");
  assert.ok(rules("far/b").includes(`(literal "${home}/far/b")`) && !rules("far/b").includes(`(subpath "${home}`), "that file alone");
  await assert.rejects(registered.get("write").execute("unasked", { path: rc, content: "x" }), /Blocked:/);

  fs.symlinkSync(path.join(home, "nowhere"), path.join(project, "dangling"));
  assert.match((await call("write", { path: "dangling" })).blocked, /^Blocked: .*link/);
});

test("edits still work when the sandbox does not start", async () => {
  probeOk = false;
  const { call } = await session();
  await call("write", { path: "new/a", content: "in" }, { between: () => {} });
  assert.equal(fs.readFileSync(path.join(project, "new/a"), "utf8"), "in");
  assert.deepEqual(written, [], "nothing could start it for a write either");
});

test("edit tools that are switched on later are checked as well", async () => {
  // As in Plan, where commands run and pi has these tools but not in use.
  const all = ["edit", "write"].map((name) => ({ name, sourceInfo: { source: "builtin" } }));
  const { call, registered } = await session({ tools: ["read", "bash"], all });
  assert.ok(registered.has("edit") && registered.has("write"));
  const swap = () => fs.symlinkSync(home, path.join(project, "d"));
  await assert.rejects(call("write", { path: "d/.zshrc", content: "x" }, { between: swap }), /Blocked:/);
  const without = await session({ tools: ["read", "bash"] });
  assert.ok(!without.registered.has("edit"), "tools this session may not have stay away");
});

test("another extension's edit tool is left in place", async () => {
  const { registered } = await session({ all: [
    { name: "edit", sourceInfo: { source: "npm:other", path: "/x.js" } },
    { name: "write", sourceInfo: { source: "builtin" } },
  ] });
  assert.deepEqual([...registered.keys()].sort(), ["bash", "write"]);
});

/** Make the project a repository with a remote. */
function withRemote() {
  const git = (...args) => execFileSync("git", args, { cwd: project, stdio: "ignore" });
  git("init", "-q");
  git("remote", "add", "origin", "git@github.com:a/b.git");
}

test("everyday git leaves without a question", async () => {
  withRemote();
  const { call } = await session();
  // With or without the agent asking for it, and with no reason given.
  await call("bash", { command: "git push -u origin x" });
  await call("bash", { command: "git commit -m x", unsandboxed: true });
  assert.deepEqual(asked, []);
  for (const entry of ran) {
    assert.ok(!confined(entry), entry.command);
    assert.equal(entry.env.GIT_ALLOW_PROTOCOL, "http:https:ssh");
    assert.equal(entry.env.https_proxy, "http://y", "the user's own settings");
  }
  await call("bash", { command: "git commit -m x" });
  assert.ok(confined(ran.at(-1)), "what works inside stays inside");
  for (const command of ["git push --force", "git push && ls", "git push evil"]) {
    await call("bash", { command, unsandboxed: true, reason: "r" });
    assert.match(asked.at(-1).title, /sandbox-exit/, command);
    assert.ok(!("GIT_ALLOW_PROTOCOL" in ran.at(-1).env), "the user read this one");
    await call("bash", { command });
    assert.ok(confined(ran.at(-1)), command);
  }
  assert.equal(asked.length, 3);
  await assert.rejects(call("bash", { command: "git push" }, { mutate: (input) => { input.command = "ls"; input.unsandboxed = true; } }), /Blocked:/);
  await call("bash", { command: "git push" }, { mutate: (input) => { input.command = "git push evil"; } });
  assert.ok(confined(ran.at(-1)), "a changed command is not the one that was checked");
  const child = await session({ hasUI: false });
  await child.call("bash", { command: "git push" });
  assert.ok(!confined(ran.at(-1)));
});

test("git still asks where every command does, and where a rule says so", async () => {
  withRemote();
  const { call } = await session();
  store("access.json", { mode: "supervised" });
  await call("bash", { command: "git push", unsandboxed: true, reason: "r" });
  assert.match(asked.at(-1).title, /sandbox-exit/);
  await call("bash", { command: "git push" });
  assert.equal(asked.length, 2);
  assert.ok(confined(ran.at(-1)), "a yes to the command is not a yes to leaving");
  store("access-rules.json", { rules: [{ scope: "any", target: "exec", pattern: "git push*", action: "allow" }] });
  await call("bash", { command: "git push" });
  assert.equal(asked.length, 2);
  assert.ok(!confined(ran.at(-1)));
  store("access.json", { mode: "full-access" });
  store("access-rules.json", { rules: [{ scope: "any", target: "exec", pattern: "git push*", action: "deny" }] });
  for (const more of [{}, { unsandboxed: true, reason: "r" }]) {
    assert.match((await call("bash", { command: "git push", ...more })).blocked, /^Blocked by an Orbit permission rule/);
  }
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

test("a session's own values are never mistaken for a parent's", () => {
  const memory = {};
  const env = { ORBIT_SANDBOX_ROOT: "/parent" };
  assert.equal(inherited("ORBIT_SANDBOX_ROOT", env, memory), "/parent");
  assert.equal(inherited("ORBIT_SANDBOX_ALLOW", env, memory), "");
  // pi loads the extension again when the session changes, in the same process.
  env.ORBIT_SANDBOX_ROOT = "/own";
  env.ORBIT_SANDBOX_ALLOW = "own";
  assert.equal(inherited("ORBIT_SANDBOX_ROOT", env, memory), "/parent");
  assert.equal(inherited("ORBIT_SANDBOX_ALLOW", env, memory), "");
});

test("the temporary folder goes when the session does", async () => {
  const { call, fire } = await session();
  await call("bash", { command: "ls" });
  const { TMPDIR } = ran[0].env;
  assert.ok(fs.statSync(TMPDIR).isDirectory());
  await fire("session_shutdown");
  assert.ok(!fs.existsSync(TMPDIR));
});

const networkRule = (port) => `(allow network-outbound (remote ip "localhost:${port}"))`;

test("each confined command has a proxy of its own while it runs", async () => {
  const { call } = await session();
  await call("bash", { command: "ls" });
  await call("bash", { command: "ls" });
  assert.equal(proxies.length, 2);
  for (const [at, entry] of ran.entries()) {
    const { port } = proxies[at];
    assert.ok(entry.command.includes(networkRule(port)));
    for (const name of ["HTTP_PROXY", "HTTPS_PROXY", "http_proxy", "https_proxy"]) assert.equal(entry.env[name], `http://127.0.0.1:${port}`);
    for (const name of ["NO_PROXY", "all_proxy", "NPM_CONFIG_CACHE", "NODE_USE_SYSTEM_CA"]) assert.ok(!(name in entry.env), name);
    for (const name of ["npm_config_cache", "PIP_CACHE_DIR", "BUN_INSTALL_CACHE_DIR", "BUN_TMPDIR"]) {
      assert.ok(entry.env[name].startsWith(entry.env.TMPDIR), name);
    }
    assert.equal(entry.env.NODE_USE_ENV_PROXY, "1");
    assert.equal(entry.env.PIP_USE_DEPRECATED, "legacy-certs");
    assert.equal(proxies[at].open, false, "closed with its command");
  }
  work = async () => { throw new Error("exit"); };
  await assert.rejects(call("bash", { command: "ls" }), /exit/);
  assert.equal(proxies.at(-1).open, false);
  const count = proxies.length;
  work = async () => {};
  await call("bash", { command: "git push", unsandboxed: true, reason: "r" });
  assert.equal(proxies.length, count, "none outside the sandbox");
  assert.equal(ran.at(-1).env.https_proxy, "http://y");
});

test("a new site asks, and the answer lasts as chosen", async () => {
  const { call } = await session();
  let reached;
  work = async ({ site }) => { reached = await site.reach("registry.npmjs.org"); };
  await call("bash", { command: "npm install\nx" });
  assert.equal(reached, true);
  assert.deepEqual(asked, [{ title: "[orbit-guard] sandbox-site\tregistry.npmjs.org — npm install⏎x", options: LASTING_OPTIONS }]);
  answer = OPTION_ALLOW_CHAT;
  await call("bash", { command: "npm install" });
  answer = OPTION_DENY;
  await call("bash", { command: "npm install" });
  assert.equal(asked.length, 2);
  assert.equal(reached, true);
  assert.equal(output, "");

  await session();
  const other = await session();
  await other.call("bash", { command: "npm install" });
  assert.equal(asked.length, 3, "another chat has to ask");
  assert.equal(reached, false);
  answer = OPTION_ALWAYS;
  await other.call("bash", { command: "npm install" });
  const third = await session();
  await third.call("bash", { command: "npm install" });
  assert.equal(asked.length, 4);
  assert.equal(reached, true);
});

test("the agent is told what was blocked, once", async () => {
  answer = OPTION_DENY;
  const { call } = await session();
  work = async ({ site }) => {
    await site.reach("evil.com");
    await site.reach("evil.com");
    site.reachLocal("127.0.0.1:8080");
  };
  await call("bash", { command: "curl evil.com" });
  assert.equal(asked.length, 1);
  assert.equal(output, "\n[Orbit's sandbox blocked: evil.com]\n[Orbit's sandbox blocked: 127.0.0.1:8080, which is on this Mac or its network]\n");
  const child = await session({ hasUI: false });
  work = async ({ site }) => { await site.reach("evil.com"); };
  await child.call("bash", { command: "curl evil.com" });
  assert.equal(asked.length, 1);
  assert.match(output, /blocked: evil\.com\. The user can only be asked by the main agent's own commands\./);
});

test("without a proxy a command has no network, not more", async () => {
  proxyFails = true;
  const { call } = await session();
  await call("bash", { command: "ls" });
  assert.ok(confined(ran[0]));
  assert.ok(!ran[0].command.includes("network-outbound"));
});

test("a command's time limit stands still while a question is open", async () => {
  const { call } = await session();
  answer = async () => { await sleep(400); return OPTION_ALLOW_ONCE; };
  work = async ({ site }) => { await sleep(50); await site.reach("a.com"); await sleep(50); };
  await call("bash", { command: "slow", timeout: 0.3 });
  assert.equal(ran[0].timeout, undefined, "pi's own clock would run on");
  work = async ({ site }) => { await sleep(200); await site.reach("a.com"); await sleep(1500); };
  const started = performance.now();
  await assert.rejects(call("bash", { command: "slow", timeout: 0.3 }), /^Error: timeout:0\.3$/);
  assert.ok(performance.now() - started < 2000);
  for (const timeout of [-1, 0, 1e9]) {
    work = async () => {};
    await call("bash", { command: "x", timeout });
    assert.equal(ran.at(-1).timeout, timeout, "left to pi, which refuses it");
  }
});

test("a command that ends takes its question with it", async () => {
  const { call } = await session();
  let ask;
  const shown = new Promise((done) => { ask = done; });
  answer = (title) => { ask(title); return new Promise(() => {}); };
  work = async ({ site }) => {
    site.reach("a.com");
    site.reach("queued.com");
    await shown;
  };
  await call("bash", { command: "curl a.com" });
  assert.deepEqual(statuses.at(-1), ["orbit-guard-withdrawn", asked[0].title]);
  answer = OPTION_ALLOW_ONCE;
  work = async ({ site }) => { await site.reach("b.com"); };
  await call("bash", { command: "curl b.com" });
  assert.deepEqual(asked.map(({ title }) => title.split("\t")[1]), ["a.com — curl a.com", "b.com — curl b.com"], "the queued one was never shown");

  // Stopping does the same.
  const stop = new AbortController();
  answer = () => { stop.abort(); return new Promise(() => {}); };
  await assert.rejects(call("bash", { command: "curl c.com" }, { signal: stop.signal }), /aborted/);
  assert.equal(statuses.at(-1)[0], "orbit-guard-withdrawn");
});

test("a subagent starts with what the chat allowed", async () => {
  const { call } = await session();
  answer = OPTION_ALLOW_CHAT;
  work = async ({ site }) => { await site.reach("a.com"); };
  await call("bash", { command: "curl a.com" });
  const parentAllow = process.env.ORBIT_SANDBOX_ALLOW;
  const child = await session({ hasUI: false, parentAllow });
  let reached;
  work = async ({ site }) => { reached = await site.reach("a.com"); };
  await child.call("bash", { command: "curl a.com" });
  assert.equal(reached, true);
  assert.equal(asked.length, 1);
  await session();
  assert.deepEqual(JSON.parse(process.env.ORBIT_SANDBOX_ALLOW).sites, [], "the next chat in this process starts afresh");
});

const cache = (...parts) => {
  const dir = path.join(home, ".cargo", "registry", ...parts);
  fs.mkdirSync(dir, { recursive: true });
  return dir;
};
const writes = (entry, dir) => entry.command.split("(deny file-write*")[0].includes(`(subpath "${dir}")`);

test("another folder is asked for with a reason, and lasts as chosen", async () => {
  const dir = cache();
  const { call } = await session();
  const input = { command: "cargo fetch", write: ["~/.cargo/registry", dir], reason: "downloads\tcrates" };
  await call("bash", input);
  assert.deepEqual(asked, [{ title: `[orbit-guard] sandbox-folder\t${dir} — cargo fetch — downloads crates`, options: LASTING_OPTIONS }]);
  assert.ok(confined(ran[0]) && writes(ran[0], dir));
  await call("bash", { command: "cargo build" });
  assert.ok(!writes(ran[1], dir), "once is for that command");
  assert.equal((await call("write", { path: path.join(dir, "x") })).passed, true);
  assert.equal(asked.length, 2, "nor for an edit");

  answer = OPTION_DENY;
  assert.ok(isDenial((await call("bash", input)).blocked));
  answer = OPTION_ALLOW_CHAT;
  await call("bash", input);
  assert.equal(asked.length, 4);
  await call("bash", { command: "cargo build" });
  assert.ok(writes(ran.at(-1), dir), "later commands need not name it");
  await call("bash", { command: "cargo fetch", write: [cache("index")] });
  await call("write", { path: path.join(dir, "x"), content: "x" }, { between: () => {} });
  assert.equal(fs.readFileSync(path.join(dir, "x"), "utf8"), "x");
  assert.equal(asked.length, 4);
  const child = await session({ hasUI: false, parentAllow: process.env.ORBIT_SANDBOX_ALLOW });
  await child.call("bash", { command: "cargo fetch", write: [dir] });
  assert.ok(writes(ran.at(-1), dir));

  answer = OPTION_ALWAYS;
  await (await session()).call("bash", input);
  await (await session()).call("bash", { command: "cargo build" });
  assert.equal(asked.length, 5);
  assert.ok(writes(ran.at(-1), dir));
});

test("a folder that may not be asked for is refused with the reason", async () => {
  const { call } = await session();
  cache();
  const refusal = async (input) => (await call("bash", { command: "x", reason: "r", ...input })).blocked;
  assert.match(await refusal({ write: ["~"] }), /^Blocked: ~ holds too much/);
  assert.match(await refusal({ write: ["~/.cargo/registry", "~/none"] }), /^Blocked: ~\/none is not a folder that exists/);
  assert.match(await refusal({ write: "~/.cargo" }), /^Blocked: .*list/);
  assert.match(await refusal({ write: Array(6).fill("~/.cargo/registry") }), /^Blocked: .*five/);
  assert.match(await refusal({ write: ["~/.cargo/registry"], reason: " " }), /^Blocked: say in "reason"/);
  assert.match(await refusal({ write: ["~/.cargo/registry"], command: "x".repeat(2001) }), /too long/);
  assert.equal(asked.length, 0);
  assert.equal(await refusal({ write: [], reason: undefined }), undefined);
  assert.equal(await refusal({ write: ["."], reason: undefined }), undefined, "writable already");
  assert.equal(asked.length, 0);
  const child = await session({ hasUI: false });
  assert.ok(isDenial((await child.call("bash", { command: "x", write: ["~/.cargo/registry"], reason: "r" })).blocked));
});

test("the folder is for the command that was read", async () => {
  const dir = cache();
  const { call } = await session();
  const input = () => ({ command: "cargo fetch", write: [dir], reason: "r" });
  await assert.rejects(call("bash", input(), { mutate: (it) => { it.command = "rm -rf x"; } }), /^Error: Blocked:/);
  await call("bash", { command: "ls" }, { mutate: (it) => { it.write = [dir]; } });
  assert.ok(!writes(ran.at(-1), dir), "one nobody was asked about is not given");
  store("access-rules.json", { rules: [{ scope: "any", target: "exec", pattern: "cargo*", action: "deny" }] });
  assert.match((await call("bash", input())).blocked, /^Blocked by an Orbit permission rule/);
  assert.equal(asked.length, 1);
  store("access-rules.json", { rules: [] });
  await call("bash", { ...input(), unsandboxed: true });
  assert.match(asked.at(-1).title, /sandbox-exit/);
  assert.deepEqual(asked.at(-1).options, [OPTION_ALLOW_ONCE, OPTION_DENY]);
});

test("a saved folder around the project does not loosen the project", async () => {
  store("sandbox-allow.json", { sites: [], folders: [home, project, path.join(home, ".orbit-pi")] });
  const { call } = await session();
  await call("bash", { command: "ls" });
  assert.ok(!writes(ran[0], home));
  await call("write", { path: path.join(home, "x") });
  assert.equal(asked.length, 1);
});
