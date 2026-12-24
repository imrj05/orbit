#!/usr/bin/env node
/**
 * Behaviour tests for the Orbit guard extension entry.
 *
 * Run: node --test contrib/orbit-guard-extension/index.test.mjs
 *
 * Drives the extension the way pi does — `activate(pi)`, then `tool_call`
 * events — with a fake `pi` and a fake `ctx.ui`, asserting exactly when a
 * tool call is prompted, allowed, or blocked.
 */

import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test, { beforeEach } from "node:test";

import activate from "./index.js";
import { OPTION_ALLOW_ONCE, OPTION_ALWAYS_ALLOW, OPTION_DENY } from "./policy.js";
import { blockReason, provenReviewTools } from "../orbit-workflow-extension/policy.js";

let home;
let selectCalls;
let selectResult;
let lastOptions;

beforeEach(() => {
  home = fs.mkdtempSync(path.join(os.tmpdir(), "orbit-guard-entry-"));
  fs.mkdirSync(path.join(home, ".orbit-pi"), { recursive: true });
  selectCalls = 0;
  selectResult = OPTION_ALLOW_ONCE;
  lastOptions = [];
  process.env.HOME = home;
});

function setMode(mode) {
  fs.writeFileSync(path.join(home, ".orbit-pi", "access.json"), JSON.stringify({ mode }));
}

function allowFile() {
  return path.join(home, ".orbit-pi", "access-allow.json");
}

function fakePi(tools) {
  const handlers = new Map();
  return {
    ...(tools ? { getAllTools: () => tools } : {}),
    on(event, handler) {
      handlers.set(event, handler);
    },
    fire(event, payload, ctx) {
      const handler = handlers.get(event);
      assert.ok(handler, `no handler for ${event}`);
      return handler(payload, ctx);
    },
  };
}

function fakeCtx({ hasUI = true } = {}) {
  return {
    hasUI,
    ui: {
      select: async (title, options) => {
        selectCalls += 1;
        lastOptions = options;
        assert.ok(options.includes(OPTION_ALLOW_ONCE), "offers allow-once");
        assert.ok(options.includes(OPTION_DENY), "offers deny");
        assert.ok(title.startsWith("[orbit-guard] "), "title carries the marker");
        return selectResult;
      },
    },
  };
}

test("a broken rules store blocks tools even when the mode normally allows them", async () => {
  fs.writeFileSync(path.join(home, ".orbit-pi", "access-rules.json"), "{broken");
  const pi = fakePi();
  activate(pi);
  for (const mode of ["supervised", "auto-accept-edits", "full-access"]) {
    setMode(mode);
    for (const toolName of ["read", "webfetch", "edit", "bash"]) {
      const result = await pi.fire("tool_call", { toolName, input: {} }, fakeCtx());
      assert.equal(result.block, true, `${mode} ${toolName}`);
      assert.match(result.reason, /permission rules/i);
    }
  }
  assert.equal(selectCalls, 0);
});

test("full-access never prompts", async () => {
  setMode("full-access");
  const pi = fakePi();
  activate(pi);
  const result = await pi.fire(
    "tool_call",
    { toolName: "bash", input: { command: "rm -rf build" } },
    fakeCtx(),
  );
  assert.equal(result, undefined);
  assert.equal(selectCalls, 0);
});

test("supervised allows reads and prompts for edits", async () => {
  setMode("supervised");
  const pi = fakePi();
  activate(pi);

  const read = await pi.fire("tool_call", { toolName: "read", input: { path: "a" } }, fakeCtx());
  assert.equal(read, undefined, "reads pass through");
  assert.equal(selectCalls, 0);

  const edit = await pi.fire("tool_call", { toolName: "edit", input: { path: "a" } }, fakeCtx());
  assert.equal(edit, undefined, "allowed once runs");
  assert.equal(selectCalls, 1);
});

test("a denied call blocks with a reason", async () => {
  setMode("supervised");
  selectResult = OPTION_DENY;
  const pi = fakePi();
  activate(pi);
  const result = await pi.fire(
    "tool_call",
    { toolName: "bash", input: { command: "sudo rm -rf /" } },
    fakeCtx(),
  );
  assert.equal(result.block, true);
  assert.match(result.reason, /Denied/);
});

test("always allow records a whole-file tool and stops prompting for it", async () => {
  setMode("supervised");
  selectResult = OPTION_ALWAYS_ALLOW;
  const pi = fakePi();
  activate(pi);

  await pi.fire("tool_call", { toolName: "edit", input: { path: "a" } }, fakeCtx());
  assert.equal(selectCalls, 1);
  assert.ok(lastOptions.includes(OPTION_ALWAYS_ALLOW), "edit may be granted");
  const written = JSON.parse(fs.readFileSync(allowFile(), "utf8"));
  assert.deepEqual(written.supervised, ["edit"]);

  // A second edit in the same mode is allowed without a prompt.
  const second = await pi.fire("tool_call", { toolName: "edit", input: { path: "b" } }, fakeCtx());
  assert.equal(second, undefined);
  assert.equal(selectCalls, 1, "no second prompt");
});

test("a command can never be granted for the whole session", async () => {
  // Approving `ls` once must not approve every later command: the button is not
  // offered for exec tools, and a legacy `["bash"]` grant in the file is ignored.
  setMode("supervised");
  selectResult = OPTION_ALWAYS_ALLOW;
  const pi = fakePi();
  activate(pi);

  const result = await pi.fire(
    "tool_call",
    { toolName: "bash", input: { command: "ls" } },
    fakeCtx(),
  );
  assert.ok(!lastOptions.includes(OPTION_ALWAYS_ALLOW), "no grant button for bash");
  assert.equal(result.block, true, "an unsupported choice is a denial, not an allow");
  assert.equal(fs.existsSync(allowFile()), false, "nothing recorded");

  // A grant written by an older Orbit does not survive either.
  fs.writeFileSync(allowFile(), JSON.stringify({ supervised: ["bash"] }));
  selectResult = OPTION_DENY;
  await pi.fire("tool_call", { toolName: "bash", input: { command: "ls" } }, fakeCtx());
  assert.equal(selectCalls, 2, "still asks after a stale grant");
});

test("auto-accept-edits skips the prompt for edits but asks for exec", async () => {
  setMode("auto-accept-edits");
  const pi = fakePi();
  activate(pi);

  const edit = await pi.fire("tool_call", { toolName: "write", input: { path: "a" } }, fakeCtx());
  assert.equal(edit, undefined);
  assert.equal(selectCalls, 0, "edits are not confirmed");

  await pi.fire("tool_call", { toolName: "bash", input: { command: "ls" } }, fakeCtx());
  assert.equal(selectCalls, 1, "exec is confirmed");
});

test("without a UI a confirmation-required call is blocked, not allowed", async () => {
  setMode("supervised");
  const pi = fakePi();
  activate(pi);
  const result = await pi.fire(
    "tool_call",
    { toolName: "edit", input: { path: "a" } },
    fakeCtx({ hasUI: false }),
  );
  assert.equal(result.block, true);
  assert.equal(selectCalls, 0);
});

test("a dismissed or throwing prompt fails closed", async () => {
  setMode("supervised");
  const pi = fakePi();
  activate(pi);

  selectResult = undefined; // Esc / cancel
  const dismissed = await pi.fire("tool_call", { toolName: "bash", input: { command: "ls" } }, fakeCtx());
  assert.equal(dismissed.block, true);

  const throwing = {
    hasUI: true,
    ui: {
      select: async () => {
        throw new Error("dialog cancelled");
      },
    },
  };
  const threw = await pi.fire("tool_call", { toolName: "bash", input: { command: "ls" } }, throwing);
  assert.equal(threw.block, true);
});

test("a missing mode file behaves as supervised, not full-access", async () => {
  // The file is absent, so the guard has no mode to enforce: the safe reading is
  // "ask", never "allow everything".
  const pi = fakePi();
  activate(pi);
  const result = await pi.fire("tool_call", { toolName: "bash", input: { command: "ls" } }, fakeCtx());
  assert.equal(selectCalls, 1, "it asked instead of allowing");
  assert.equal(result, undefined, "the answer was allow-once");
});

test("a corrupt mode file behaves as supervised, not full-access", async () => {
  fs.writeFileSync(path.join(home, ".orbit-pi", "access.json"), "{not json");
  const pi = fakePi();
  activate(pi);
  await pi.fire("tool_call", { toolName: "edit", input: { path: "a" } }, fakeCtx());
  assert.equal(selectCalls, 1, "a half-written file must not widen access");
});

test("parallel prompts are serialized, never stacked", async () => {
  setMode("supervised");
  let active = 0;
  let maxActive = 0;
  const ctx = {
    hasUI: true,
    ui: {
      select: async () => {
        active += 1;
        maxActive = Math.max(maxActive, active);
        await new Promise((resolve) => setTimeout(resolve, 5));
        active -= 1;
        return OPTION_ALLOW_ONCE;
      },
    },
  };
  const pi = fakePi();
  activate(pi);
  await Promise.all([
    pi.fire("tool_call", { toolName: "bash", input: { command: "a" } }, ctx),
    pi.fire("tool_call", { toolName: "bash", input: { command: "b" } }, ctx),
  ]);
  assert.equal(maxActive, 1, "only one prompt in flight at a time");
});

test("a child's ceiling is enforced even under full-access", async () => {
  setMode("full-access");
  process.env.ORBIT_SUBAGENT_CEILING = "read";
  process.env.ORBIT_SUBAGENT_AGENT = "scout";
  try {
    const pi = fakePi();
    activate(pi);
    const allowed = await pi.fire("tool_call", { toolName: "grep", input: { pattern: "x" } }, fakeCtx());
    assert.equal(allowed, undefined, "read tool runs");
    const blocked = await pi.fire("tool_call", { toolName: "bash", input: { command: "rm -rf x" } }, fakeCtx({ hasUI: false }));
    assert.equal(blocked.block, true);
    assert.match(blocked.reason, /Blocked: Subagent scout is read-only and cannot use bash/);
    assert.equal(selectCalls, 0, "a tier is not something the user can approve away");
  } finally {
    delete process.env.ORBIT_SUBAGENT_CEILING;
    delete process.env.ORBIT_SUBAGENT_AGENT;
  }
});

test("no ceiling leaves the previous behaviour untouched", async () => {
  setMode("supervised");
  delete process.env.ORBIT_SUBAGENT_CEILING;
  const pi = fakePi();
  activate(pi);
  const result = await pi.fire("tool_call", { toolName: "edit", input: { path: "a" } }, fakeCtx());
  assert.equal(result, undefined);
  assert.equal(selectCalls, 1);
});

// ── permission rules (Settings → Permissions) ───────────────────────────

/** Write the rules file Orbit's Settings page owns. */
function setRules(rules) {
  fs.writeFileSync(
    path.join(home, ".orbit-pi", "access-rules.json"),
    JSON.stringify({ version: 1, rules }),
  );
}

test("an allow rule runs a command without prompting", async () => {
  setMode("supervised");
  setRules([{ scope: "any", target: "exec", pattern: "git status*", action: "allow" }]);
  const pi = fakePi();
  activate(pi);

  const result = await pi.fire(
    "tool_call",
    { toolName: "bash", input: { command: "git status --short" } },
    fakeCtx(),
  );
  assert.equal(result, undefined, "runs");
  assert.equal(selectCalls, 0, "no prompt");
});

test("full-access never prompts, even with an ask rule stored", async () => {
  setMode("full-access");
  setRules([
    { scope: "any", target: "exec", pattern: "rm *", action: "ask" },
    { scope: "any", target: "edit", pattern: "", action: "deny" },
  ]);
  const pi = fakePi();
  activate(pi);

  for (const [tool, input] of [
    ["bash", { command: "rm -rf build" }],
    ["edit", { path: "a" }],
  ]) {
    const result = await pi.fire("tool_call", { toolName: tool, input }, fakeCtx());
    assert.equal(result, undefined, `${tool} runs`);
  }
  assert.equal(selectCalls, 0, "nothing asked");
});

test("a deny rule blocks without a prompt and names the call", async () => {
  setMode("supervised");
  setRules([{ scope: "any", target: "exec", pattern: "rm *", action: "deny" }]);
  const pi = fakePi();
  activate(pi);

  const result = await pi.fire("tool_call", { toolName: "bash", input: { command: "rm -rf .." } }, fakeCtx());
  assert.equal(result.block, true);
  assert.match(result.reason, /permission rule/);
  assert.match(result.reason, /rm -rf \.\./);
  assert.equal(selectCalls, 0, "nothing to approve");
});

test("a subagent-scoped rule applies to that child only", async () => {
  setMode("supervised");
  setRules([{ scope: "agent:worker", target: "exec", pattern: "git *", action: "allow" }]);
  const pi = fakePi();
  activate(pi);

  process.env.ORBIT_SUBAGENT_CEILING = "exec";
  process.env.ORBIT_SUBAGENT_AGENT = "worker";
  try {
    const child = await pi.fire(
      "tool_call",
      { toolName: "bash", input: { command: "git status" } },
      fakeCtx({ hasUI: false }),
    );
    assert.equal(child, undefined, "the worker's own rule allows it with no UI");
  } finally {
    delete process.env.ORBIT_SUBAGENT_CEILING;
    delete process.env.ORBIT_SUBAGENT_AGENT;
  }

  selectResult = OPTION_ALLOW_ONCE;
  await pi.fire("tool_call", { toolName: "bash", input: { command: "git status" } }, fakeCtx());
  assert.equal(selectCalls, 1, "the main session is still asked");
});

test("a main-session rule never applies to a child", async () => {
  setMode("supervised");
  setRules([{ scope: "session", target: "exec", pattern: "git *", action: "allow" }]);
  const pi = fakePi();
  activate(pi);

  process.env.ORBIT_SUBAGENT_CEILING = "exec";
  process.env.ORBIT_SUBAGENT_AGENT = "worker";
  try {
    const child = await pi.fire(
      "tool_call",
      { toolName: "bash", input: { command: "git status" } },
      fakeCtx({ hasUI: false }),
    );
    assert.equal(child.block, true, "a child has no UI, so an unruled call is blocked");
  } finally {
    delete process.env.ORBIT_SUBAGENT_CEILING;
    delete process.env.ORBIT_SUBAGENT_AGENT;
  }
});

test("a rule cannot widen a child past its ceiling", async () => {
  setMode("full-access");
  setRules([{ scope: "any", target: "exec", pattern: "*", action: "allow" }]);
  process.env.ORBIT_SUBAGENT_CEILING = "read";
  process.env.ORBIT_SUBAGENT_AGENT = "scout";
  try {
    const pi = fakePi();
    activate(pi);
    const result = await pi.fire(
      "tool_call",
      { toolName: "bash", input: { command: "ls" } },
      fakeCtx({ hasUI: false }),
    );
    assert.equal(result.block, true, "the ceiling still clamps");
    assert.match(result.reason, /read-only/);
  } finally {
    delete process.env.ORBIT_SUBAGENT_CEILING;
    delete process.env.ORBIT_SUBAGENT_AGENT;
  }
});

test("a missing rules file keeps the mode default", async () => {
  setMode("supervised");
  const pi = fakePi();
  activate(pi);
  await pi.fire("tool_call", { toolName: "edit", input: { path: "a" } }, fakeCtx());
  assert.equal(selectCalls, 1, "asked as supervised does");
});

test("Orbit's own computer_use is not asked twice; a lookalike or a rule still is", async () => {
  setMode("supervised");
  const entry = path.join(home, "Orbit Computer Use.app", "Contents", "Resources", "index.js");
  const call = { toolName: "computer_use", input: { op: "snapshot" } };
  const saved = process.env.ORBIT_COMPUTER_USE_EXTENSION;
  process.env.ORBIT_COMPUTER_USE_EXTENSION = entry;
  try {
    const ours = fakePi([{ name: "computer_use", sourceInfo: { path: entry } }]);
    activate(ours);
    assert.equal(await ours.fire("tool_call", call, fakeCtx()), undefined);
    assert.equal(selectCalls, 0, "the tool asks for itself");

    const lookalike = fakePi([{ name: "computer_use", sourceInfo: { path: path.join(home, "other.js") } }]);
    activate(lookalike);
    await lookalike.fire("tool_call", call, fakeCtx());
    assert.equal(selectCalls, 1, "a same-named tool from elsewhere is prompted");

    const noRegistry = fakePi();
    activate(noRegistry);
    await noRegistry.fire("tool_call", call, fakeCtx());
    assert.equal(selectCalls, 2, "no provenance, no exemption");

    setRules([{ scope: "any", target: "other", pattern: "", action: "deny" }]);
    const denied = await ours.fire("tool_call", call, fakeCtx());
    assert.equal(denied?.block, true, "a deny rule still blocks it");
    assert.equal(selectCalls, 2);
  } finally {
    if (saved === undefined) delete process.env.ORBIT_COMPUTER_USE_EXTENSION;
    else process.env.ORBIT_COMPUTER_USE_EXTENSION = saved;
  }
});

test("Orbit's own review tools are not asked about; a foreign review_reply still is", async () => {
  setMode("supervised");
  const entry = path.join(home, ".orbit-pi", "review-extension", "index.js");
  const names = ["review_comments", "review_comment", "review_reply", "review_resolve"];
  const saved = process.env.ORBIT_REVIEW_EXTENSION;
  delete process.env.ORBIT_REVIEW_EXTENSION;
  try {
    const ours = fakePi(names.map((name) => ({ name, sourceInfo: { path: entry } })));
    activate(ours);
    // The variable is read when the call happens, not when the guard loads.
    process.env.ORBIT_REVIEW_EXTENSION = entry;
    for (const toolName of names) {
      assert.equal(await ours.fire("tool_call", { toolName, input: {} }, fakeCtx()), undefined);
    }
    assert.equal(selectCalls, 0);

    const foreign = fakePi([{ name: "review_reply", sourceInfo: { path: path.join(home, "other.js") } }]);
    activate(foreign);
    selectResult = OPTION_DENY;
    const result = await foreign.fire("tool_call", { toolName: "review_reply", input: {} }, fakeCtx());
    assert.equal(result?.block, true);
    assert.equal(selectCalls, 1, "a same-named tool from elsewhere is prompted");

    setRules([{ scope: "any", target: "other", pattern: "", action: "deny" }]);
    const denied = await ours.fire("tool_call", { toolName: "review_reply", input: {} }, fakeCtx());
    assert.equal(denied?.block, true, "a deny rule still blocks it");
    assert.equal(selectCalls, 1);
  } finally {
    if (saved === undefined) delete process.env.ORBIT_REVIEW_EXTENSION;
    else process.env.ORBIT_REVIEW_EXTENSION = saved;
  }
});

/** Orbit's own review tools behind the guard, in a repository whose `apps/web`
 * is the session's folder. `comment` calls review_comment on a path. */
function reviewSession() {
  const repo = path.join(home, "repo");
  const cwd = path.join(repo, "apps", "web");
  fs.mkdirSync(path.join(repo, ".git"), { recursive: true });
  fs.mkdirSync(cwd, { recursive: true });
  const entry = path.join(home, ".orbit-pi", "review-extension", "index.js");
  const tools = ["review_comments", "review_comment"].map((name) => ({ name, sourceInfo: { path: entry } }));
  const pi = fakePi(tools);
  activate(pi);
  process.env.ORBIT_REVIEW_EXTENSION = entry;
  const comment = (asked, ctx = fakeCtx()) =>
    pi.fire("tool_call", { toolName: "review_comment", input: { path: asked, line: 1, body: "Look." } }, { ...ctx, cwd });
  return { repo, cwd, entry, tools, comment };
}

test("review_comment obeys the rules on reading its file", async (t) => {
  t.after(() => {
    delete process.env.ORBIT_REVIEW_EXTENSION;
    delete process.env.ORBIT_SUBAGENT_AGENT;
  });
  const { repo, cwd, entry, tools, comment } = reviewSession();
  const rule = (pattern, action, scope = "any") => ({ scope, target: "read", pattern, action });
  for (const mode of ["supervised", "auto-accept-edits"]) {
    setMode(mode);
    setRules([]);
    assert.equal(await comment(".env"), undefined, "no rule, no prompt");
    setRules([rule("*.env", "deny")]);
    assert.equal(await comment("src/app.js"), undefined, "a rule on other files changes nothing");
    const denied = await comment(".env");
    assert.equal(denied?.block, true, mode);
    assert.match(denied.reason, /permission rule: read \.env$/);
    assert.equal(selectCalls, 0);
  }

  // The path is from the repository root. A rule can name the file from there,
  // from the session's folder or in full, and so can the call.
  const secret = path.join(cwd, "secret.txt");
  for (const pattern of ["apps/web/secret.txt", "secret.txt", secret, `${repo}/*`]) {
    setRules([rule(pattern, "deny")]);
    for (const asked of ["apps/web/secret.txt", "./apps/web/../web/secret.txt", secret]) {
      assert.equal((await comment(asked))?.block, true, `${pattern} on ${asked}`);
    }
  }

  setRules([rule("*.env", "ask")]);
  assert.equal(await comment(".env"), undefined, "allowed once");
  assert.equal(selectCalls, 1);
  assert.ok(!lastOptions.includes(OPTION_ALWAYS_ALLOW));
  selectResult = OPTION_DENY;
  assert.equal((await comment(".env"))?.block, true);
  assert.equal(selectCalls, 2);
  assert.equal((await comment(".env", fakeCtx({ hasUI: false })))?.block, true, "nobody to ask");

  // The stricter answer wins, whichever rule gives it.
  const own = (action) => ({ scope: "any", target: "other", pattern: "review_comment *", action });
  setRules([rule("*.env", "allow"), own("deny")]);
  assert.equal((await comment(".env"))?.block, true);
  setRules([rule("*.env", "deny"), own("allow")]);
  assert.equal((await comment(".env"))?.block, true);
  assert.equal(selectCalls, 2);

  // Rules keep their scope.
  setRules([rule("*.env", "deny", "agent:scout")]);
  assert.equal(await comment(".env"), undefined);
  process.env.ORBIT_SUBAGENT_AGENT = "scout";
  assert.equal((await comment(".env"))?.block, true);
  delete process.env.ORBIT_SUBAGENT_AGENT;

  // Plan mode lets the tool through; the rule still stands.
  setRules([rule("*.env", "deny")]);
  assert.equal(blockReason("plan", "review_comment", {}, provenReviewTools(tools, entry)), undefined);
  assert.equal((await comment(".env"))?.block, true);

  setMode("full-access");
  assert.equal(await comment(".env"), undefined, "Full access asks and refuses nothing");
});

test("Orbit's question tool runs unprompted; a foreign one is still asked about", async () => {
  setMode("supervised");
  const entry = path.join(home, ".orbit-pi", "ask-extension", "index.js");
  const saved = process.env.ORBIT_ASK_EXTENSION;
  process.env.ORBIT_ASK_EXTENSION = entry;
  try {
    for (const [source, prompts] of [[entry, 0], [path.join(home, "other.js"), 1]]) {
      const pi = fakePi([{ name: "ask_user_question", sourceInfo: { path: source } }]);
      activate(pi);
      let asked = 0;
      const ctx = { ...fakeCtx(), ui: { select: async () => { asked += 1; return "Allow once"; } } };
      assert.equal(await pi.fire("tool_call", { toolName: "ask_user_question", input: {} }, ctx), undefined);
      assert.equal(asked, prompts, source);
    }
  } finally {
    if (saved === undefined) delete process.env.ORBIT_ASK_EXTENSION;
    else process.env.ORBIT_ASK_EXTENSION = saved;
  }
});
