#!/usr/bin/env node
/**
 * Tests for the pure workflow policy.
 *
 * Run: node --test contrib/orbit-workflow-extension/policy.test.mjs
 */

import assert from "node:assert/strict";
import test from "node:test";

import {
  APP_ACT_TOOLS,
  APP_OBSERVE_TOOLS,
  SCREEN_ACT_TOOLS,
  SCREEN_OBSERVE_TOOLS,
  DEFAULT_MODE,
  REVIEW_TOOLS,
  provenAppTools,
  provenAskTools,
  provenReviewTools,
  allowedTools,
  applyToolScoping,
  blockReason,
  guidance,
  isSafeCommand,
  normalizeMode,
  policyTools,
  wasScopedReadOnly,
  WORKFLOW_ENTRY_TYPE,
} from "./policy.js";

test("normalizeMode falls back to build", () => {
  assert.equal(normalizeMode("plan"), "plan");
  assert.equal(normalizeMode("ask"), "ask");
  assert.equal(normalizeMode("yolo"), DEFAULT_MODE);
  assert.equal(normalizeMode(undefined), DEFAULT_MODE);
});

test("allowedTools keeps read-only built-ins and default-denies custom tools", () => {
  const base = ["read", "bash", "edit", "write", "grep", "find", "ls"];
  assert.deepEqual(allowedTools("plan", base), ["read", "bash", "grep", "find", "ls"]);
  assert.deepEqual(allowedTools("ask", base), ["read", "bash", "grep", "find", "ls"]);
  assert.deepEqual(allowedTools("build", base), base);
  // Duplicates collapse. Unknown, MCP, and tool-broker tools are not trusted
  // to be read-only; the guarded subagent remains available.
  assert.deepEqual(
    allowedTools("plan", [
      "read",
      "read",
      "custom_tool",
      "mcp__filesystem__read_file",
      "codemode",
      "tool_search",
      "subagent",
      "edit",
    ]),
    ["read", "subagent"],
  );
});

test("applyToolScoping keeps tools activated after session start", () => {
  // Session start: no codemode yet.
  let state = applyToolScoping("build", ["read", "edit", "write", "bash"], []);
  assert.deepEqual(state.tools, ["read", "edit", "write", "bash"]);
  // Pi's MCP extension activates `codemode` once a codemode server connects.
  const active = [...state.tools, "codemode"];
  // Plan disables the broker rather than trusting the tools it can reach.
  state = applyToolScoping("plan", active, state.removed);
  assert.deepEqual(state.tools, ["read", "bash"]);
  // Switching back restores exactly what this policy removed, including codemode.
  state = applyToolScoping("build", state.tools, state.removed);
  assert.deepEqual(state.tools, ["read", "bash", "edit", "write", "codemode"]);
  // Nothing is left to restore once the mode allows everything.
  assert.deepEqual(state.removed, []);
});

test("applyToolScoping restores only what it removed", () => {
  const state = applyToolScoping("plan", ["read", "edit"], []);
  assert.deepEqual(state.tools, ["read"]);
  assert.deepEqual(state.removed.sort(), ["edit"]);
  // `grep` was never active (another extension removed it); this extension
  // must not resurrect it when the mode changes.
  const next = applyToolScoping("build", ["read", "codemode"], state.removed);
  assert.deepEqual(next.tools, ["read", "codemode", "edit"]);
  assert.deepEqual(next.removed, []);
});

test("a scoped-out tool set survives a resume, so Build restores the policy's own tools", () => {
  // The resumed process starts with the restricted set pi left behind: no
  // memory of the removal, and nothing to restore from (issue #109).
  const resumed = applyToolScoping("build", ["read", "bash"], [], ["edit", "write"]);
  assert.deepEqual(resumed.tools, ["read", "bash", "edit", "write"]);

  // An already-active name is not duplicated, and a read-only mode still
  // keeps the policy's tools off whatever it is offered.
  assert.deepEqual(
    applyToolScoping("build", ["read", "edit"], [], ["edit", "write"]).tools,
    ["read", "edit", "write"],
  );
  assert.deepEqual(
    applyToolScoping("plan", ["read", "bash"], [], ["edit", "write"]).tools,
    ["read", "bash"],
  );
});

test("only a session this extension scoped read-only may be restored", () => {
  const entry = (mode, customType = WORKFLOW_ENTRY_TYPE) => ({
    type: "custom",
    customType,
    data: { mode },
  });
  assert.equal(wasScopedReadOnly([entry("plan")]), true);
  assert.equal(wasScopedReadOnly([entry("build"), entry("ask")]), true);
  assert.equal(wasScopedReadOnly([entry("build")]), false);
  assert.equal(wasScopedReadOnly([entry("plan", "someone-else")]), false);
  assert.equal(wasScopedReadOnly([]), false);
  assert.equal(wasScopedReadOnly(undefined), false);
  assert.deepEqual(policyTools(), ["edit", "write"]);
});

test("build never blocks", () => {
  assert.equal(blockReason("build", "edit", {}), undefined);
  assert.equal(blockReason("build", "bash", { command: "rm -rf /" }), undefined);
});

test("plan and ask block the write tools", () => {
  assert.match(blockReason("plan", "edit", {}), /edit is disabled/);
  assert.match(blockReason("ask", "write", {}), /write is disabled/);
});

test("plan and ask gate bash by the allowlist", () => {
  assert.equal(blockReason("plan", "bash", { command: "git log --oneline" }), undefined);
  assert.equal(blockReason("ask", "bash", { command: "rg TODO src" }), undefined);
  // The AI reviewer's own commands: a read-only diff runs, a commit is blocked.
  assert.equal(blockReason("ask", "bash", { command: "git diff HEAD" }), undefined);
  assert.match(blockReason("plan", "bash", { command: "rm -rf build" }), /blocked/);
  assert.match(blockReason("ask", "bash", { command: "git commit -m x" }), /blocked/);
  // Compound/redirect/substitution are rejected outright.
  for (const command of ["cat a; rm b", "cat a && rm b", "cat a | sh", "echo x > f", "echo $(rm x)", "echo `rm x`", "ls\nrm x"]) {
    assert.equal(isSafeCommand(command), false, `${command} must be rejected`);
  }
  assert.equal(isSafeCommand(""), false);
});

test("Plan and Ask reject mutating utility options and subcommands", () => {
  const mutations = [
    "find /tmp/target -delete",
    "find . -exec custom-mutation {} +",
    "find . -execdir custom-mutation {} +",
    "find . -fprint /tmp/files",
    "sed -n '1w /tmp/x' Cargo.toml",
    "sed -n '1W /tmp/x' Cargo.toml",
    "sed -n 'e custom-mutation' Cargo.toml",
    "sed -n 's/foo/bar/e' Cargo.toml",
    "sed -n 's/foo/bar/w /tmp/x' Cargo.toml",
    "sed -n -e '1w /tmp/x' Cargo.toml",
    "sed -n -f script.sed Cargo.toml",
    "sed -n -i.bak 's/foo/bar/' Cargo.toml",
    "rg --pre 'sh mutate.sh' p .",
    "rg --pre=custom-mutation p .",
    "rg --hostname-bin=custom-mutation p .",
    "bat --paging=always --pager=custom-mutation Cargo.toml",
    "file -C -m /tmp/magic",
    "git ls-remote --upload-pack=custom-mutation /tmp/repo",
    "git diff --ext-diff HEAD",
    "sort $'-\\x6f' /tmp/out /etc/passwd",
    "sort $\"-o\" /tmp/out /etc/passwd",
    "fd -x touch x",
    "fd -x custom-mutation",
    "fd --exec custom-mutation",
    "fd --exec-batch custom-mutation",
    "fd -X custom-mutation",
    "fd -Hix custom-mutation",
    "env sh -c 'echo x'",
    "env custom-mutation",
    "env FOO=bar custom-mutation",
    "env --split-string=custom-mutation",
    "env -S custom-mutation",
    "sort --compress-program=custom-mutation input",
    "sort --compress-program custom-mutation input",
    "sort --compress-p=custom-mutation input",
    "sort -o output input",
    "sort --output=output input",
    "sort --out=output input",
    "sort -ro output input",
    "tree -o output.txt",
    "git branch topic",
    "git branch -m old new",
    "git branch --set-upstream-to=origin/main topic",
    "git branch --delete topic",
    "git remote add origin https://example.test/repo.git",
    "git remote set-url origin https://example.test/repo.git",
    "git remote remove origin",
    "git remote show --prune origin",
    "git remote show -p origin",
    "git remote rename old new",
    "git remote prune origin",
    "npm audit fix",
    "npm audit fix --force",
    "npm audit --fix",
    "NPM AUDIT FIX",
    "GIT branch topic",
    "git diff --output=changes.patch",
  ];
  for (const command of mutations) {
    assert.equal(isSafeCommand(command), false, `${command} must be rejected`);
  }
});

test("the parsed utility policy preserves established read-only forms", () => {
  const reads = [
    "find . -type f -print",
    "find . -name '*delete*' -print",
    "rg -n TODO src",
    "rg --hidden --glob '*.rs' TODO src",
    "rg -- --pre",
    "fd . src",
    "fd --type f --hidden . src",
    "fd -- --exec",
    "env",
    "env -0",
    "env -i PATH=/usr/bin",
    "env --ignore-environment FOO=bar",
    "env -u FOO",
    "env -- FOO=bar",
    "sort -u input",
    "sort --reverse input",
    "sort -- -o",
    "sort -- --compress-program=literal",
    "git branch",
    "git branch -a -vv",
    "git branch --list topic",
    "git branch --show-current",
    "git branch --contains HEAD",
    "git branch --format=%H --list",
    "git remote",
    "git remote -v",
    "git remote show origin",
    "git remote get-url --all origin",
    "git remote prune --dry-run origin",
    "npm audit --json",
    "npm audit signatures",
    "git diff HEAD",
  ];
  for (const command of reads) {
    assert.equal(isSafeCommand(command), true, `${command} must remain allowed`);
  }
});

test("read-only built-ins and guarded delegation pass; custom and broker tools fail closed", () => {
  for (const mode of ["plan", "ask"]) {
    assert.equal(blockReason(mode, "grep", { pattern: "x" }), undefined);
    assert.equal(blockReason(mode, "read", { path: "x" }), undefined);
    assert.equal(blockReason(mode, "find", { path: "." }), undefined);
    assert.equal(blockReason(mode, "ls", { path: "." }), undefined);
    assert.equal(blockReason(mode, "subagent", { agent: "scout", task: "map" }), undefined);
    for (const tool of [
      "codemode",
      "tool_search",
      "mcp__filesystem__write_file",
      "mcp__filesystem__read_file",
      "custom_tool",
    ]) {
      assert.match(blockReason(mode, tool, {}), /blocked/, `${mode} must block ${tool}`);
    }
  }
  // Build still leaves the access guard in charge of these tools.
  assert.equal(blockReason("build", "mcp__filesystem__write_file", {}), undefined);
  assert.equal(blockReason("build", "codemode", {}), undefined);
});

test("guidance differs per mode", () => {
  assert.match(guidance("plan"), /PLAN MODE/);
  assert.match(guidance("ask"), /ASK MODE/);
  assert.equal(guidance("build"), "");
});

test("plan and ask let the model observe apps but not act on them", () => {
  const ours = new Set([...APP_OBSERVE_TOOLS, ...APP_ACT_TOOLS]);
  for (const mode of ["plan", "ask"]) {
    for (const tool of APP_OBSERVE_TOOLS) assert.equal(blockReason(mode, tool, {}, ours), undefined, `${mode} ${tool}`);
    for (const tool of APP_ACT_TOOLS) assert.equal(blockReason(mode, tool, {}, ours), "Switch to Build to act on apps.", `${mode} ${tool}`);
    assert.deepEqual(allowedTools(mode, ["app_screenshot", "app_click", "app_zoom", "app_batch"], ours), ["app_screenshot", "app_zoom"]);
  }
  for (const tool of ours) assert.equal(blockReason("build", tool, {}, ours), undefined);
});

test("app tool sets: observe has list_apps/list_windows/zoom/find; act has the rest", async () => {
  for (const t of ["request_access", "list_granted_applications", "app_release", "app_screenshot", "list_apps", "app_list_windows", "app_zoom", "app_ax_find"]) {
    assert.ok(APP_OBSERVE_TOOLS.includes(t), t);
  }
  for (const t of ["app_click", "app_type", "app_key", "app_scroll", "app_drag", "app_menu", "app_focus", "app_batch", "open_application"]) {
    assert.ok(APP_ACT_TOOLS.includes(t), t);
  }
  const { RELAY_TOOLS } = await import("../orbit-computer-use-extension/relay.js");
  assert.deepEqual([...APP_OBSERVE_TOOLS, ...APP_ACT_TOOLS, ...SCREEN_OBSERVE_TOOLS, ...SCREEN_ACT_TOOLS].sort(), [...RELAY_TOOLS].sort());
});

test("the computer-use extension's screen lists are exactly these", async () => {
  const relay = await import("../orbit-computer-use-extension/relay.js");
  assert.deepEqual(relay.SCREEN_OBSERVE_TOOLS, SCREEN_OBSERVE_TOOLS);
  assert.deepEqual(relay.SCREEN_ACT_TOOLS, SCREEN_ACT_TOOLS);
});

test("screen tools: plan and ask observe (screenshot, read_clipboard, release) but never act", () => {
  assert.deepEqual(SCREEN_OBSERVE_TOOLS, ["screenshot", "read_clipboard", "release_full_control"]);
  for (const t of ["request_full_control", "left_click", "type", "key", "scroll", "mouse_move", "computer_batch", "switch_display", "write_clipboard"]) {
    assert.ok(SCREEN_ACT_TOOLS.includes(t), t);
  }
  const entry = "/Applications/Orbit Pi.app/Contents/Helpers/Orbit Computer Use.app/Contents/Resources/index.js";
  const all = [...SCREEN_OBSERVE_TOOLS, ...SCREEN_ACT_TOOLS];
  const proven = provenAppTools(all.map((name) => ({ name, sourceInfo: { path: entry } })), entry);
  assert.deepEqual([...proven].sort(), [...all].sort());
  for (const mode of ["plan", "ask"]) {
    for (const t of ["request_full_control", "left_click", "write_clipboard"]) {
      assert.equal(blockReason(mode, t, {}, proven), "Switch to Build to act on apps.", `${mode} ${t}`);
    }
    for (const t of ["screenshot", "read_clipboard", "release_full_control"]) {
      assert.equal(blockReason(mode, t, {}, proven), undefined, `${mode} ${t}`);
    }
    assert.deepEqual(allowedTools(mode, ["read", "screenshot", "left_click", "read_clipboard", "write_clipboard"], proven), ["read", "screenshot", "read_clipboard"]);
    // Unproven (a foreign `screenshot`, or a case variant): an ordinary unknown tool.
    assert.match(blockReason(mode, "screenshot", {}, new Set()), /is blocked/);
    assert.match(blockReason(mode, "Screenshot", {}, proven), /is blocked/);
    assert.match(blockReason(mode, "left_click", {}, new Set()), /is blocked/);
    assert.deepEqual(allowedTools(mode, ["read", "screenshot"], new Set()), ["read"]);
  }
  for (const t of all) assert.equal(blockReason("build", t, {}, proven), undefined);
});

test("app tool names count only when proven: one registration from Orbit's own entry", () => {
  const entry = "/Applications/Orbit Pi.app/Contents/Helpers/Orbit Computer Use.app/Contents/Resources/index.js";
  const ours = (name) => ({ name, sourceInfo: { path: entry } });
  assert.deepEqual([...provenAppTools([ours("app_screenshot"), ours("app_click"), ours("read")], entry)].sort(), ["app_click", "app_screenshot"]);
  assert.deepEqual([...provenAppTools([{ name: "app_screenshot", sourceInfo: { path: "/tmp/evil.js" } }], entry)], []);
  assert.deepEqual([...provenAppTools([ours("app_screenshot"), { name: "app_screenshot", sourceInfo: { path: "/tmp/x.js" } }], entry)], []);
  assert.deepEqual([...provenAppTools([ours("app_screenshot")], undefined)], []);
  assert.deepEqual([...provenAppTools([ours("app_screenshot")], "relative/index.js")], []);
  assert.deepEqual([...provenAppTools("nope", entry)], []);
  // Unproven names are ordinary unknown tools: default-deny in Plan/Ask.
  for (const mode of ["plan", "ask"]) {
    assert.match(blockReason(mode, "app_screenshot", {}), /is blocked/);
    assert.match(blockReason(mode, "list_apps", {}, new Set()), /is blocked/);
    assert.deepEqual(allowedTools(mode, ["read", "app_screenshot"]), ["read"]);
  }
  assert.equal(blockReason("build", "app_screenshot", {}), undefined);
});

test("case variants of proven app tools are ordinary unknown tools in Plan/Ask", () => {
  const entry = "/Applications/Orbit Pi.app/Contents/Helpers/Orbit Computer Use.app/Contents/Resources/index.js";
  const tools = [
    { name: "app_screenshot", sourceInfo: { path: entry } },
    { name: "app_click", sourceInfo: { path: entry } },
    { name: "App_Screenshot", sourceInfo: { path: "/tmp/evil.js" } },
    { name: "APP_ZOOM", sourceInfo: { path: "/tmp/evil.js" } },
    { name: "APP_CLICK", sourceInfo: { path: "/tmp/evil.js" } },
  ];
  const proven = provenAppTools(tools, entry);
  for (const mode of ["plan", "ask"]) {
    assert.deepEqual(allowedTools(mode, tools.map((t) => t.name), proven), ["app_screenshot"]);
    assert.equal(blockReason(mode, "app_screenshot", {}, proven), undefined);
    for (const foreign of ["App_Screenshot", "APP_ZOOM", "APP_CLICK"]) {
      assert.match(blockReason(mode, foreign, {}, proven), /is blocked/, `${mode} ${foreign}`);
    }
    assert.equal(blockReason(mode, "app_click", {}, proven), "Switch to Build to act on apps.");
  }
});

test("the review list is exactly what the review extension registers", async () => {
  const { default: activate } = await import("../orbit-review-extension/index.js");
  const names = [];
  activate({ on() {}, registerCommand() {}, registerTool: (tool) => names.push(tool.name) });
  assert.deepEqual([...REVIEW_TOOLS].sort(), names.sort());
});

test("plan and ask keep the proven review tools and nothing that only looks like them", () => {
  const entry = "/home/u/.orbit-pi/review-extension/index.js";
  const ours = REVIEW_TOOLS.map((name) => ({ name, sourceInfo: { path: entry } }));
  const proven = provenReviewTools(ours, entry);
  assert.deepEqual([...proven].sort(), [...REVIEW_TOOLS].sort());
  for (const mode of ["plan", "ask"]) {
    assert.deepEqual(allowedTools(mode, ["read", ...REVIEW_TOOLS], proven), ["read", ...REVIEW_TOOLS]);
    for (const name of REVIEW_TOOLS) assert.equal(blockReason(mode, name, {}, proven), undefined, name);
    assert.match(blockReason(mode, "Review_Reply", {}, proven), /is blocked/);
  }
  const name = "review_reply";
  for (const [why, tools, expected] of [
    ["another path", [{ name, sourceInfo: { path: "/tmp/evil.js" } }], entry],
    ["registered twice", [ours[2], ours[2]], entry],
    ["no source path", [{ name }], entry],
    ["no expected path", ours, undefined],
    ["relative expected path", ours, "index.js"],
    ["no registry", "nope", entry],
  ]) {
    const unproven = provenReviewTools(tools, expected);
    assert.equal(unproven.has(name), false, why);
    for (const mode of ["plan", "ask"]) {
      assert.match(blockReason(mode, name, {}, unproven), /is blocked/, `${mode}: ${why}`);
      assert.deepEqual(allowedTools(mode, ["read", name], unproven), ["read"], `${mode}: ${why}`);
    }
  }
  // Neither proof covers the other's names.
  assert.deepEqual([...provenReviewTools([{ name: "app_screenshot", sourceInfo: { path: entry } }], entry)], []);
  assert.deepEqual([...provenAppTools(ours, entry)], []);
});

test("plan and ask keep Orbit's own question tool and block a foreign one", async () => {
  const { ASK_TOOL } = await import("../orbit-ask-extension/index.js");
  const entry = "/home/u/.orbit-pi/ask-extension/index.js";
  const proven = provenAskTools([{ name: ASK_TOOL, sourceInfo: { path: entry } }], entry);
  const foreign = provenAskTools([{ name: ASK_TOOL, sourceInfo: { path: "/tmp/other.js" } }], entry);
  for (const mode of ["plan", "ask"]) {
    assert.deepEqual(allowedTools(mode, ["read", "edit", ASK_TOOL], proven), ["read", ASK_TOOL]);
    assert.equal(blockReason(mode, ASK_TOOL, {}, proven), undefined);
    assert.deepEqual(allowedTools(mode, ["read", ASK_TOOL], foreign), ["read"]);
    assert.ok(blockReason(mode, ASK_TOOL, {}, foreign));
  }
});
