#!/usr/bin/env node
/**
 * Tests for the sandbox rules, first as decisions, then against macOS itself.
 *
 * Run: node --test contrib/orbit-guard-extension/sandbox.test.mjs
 *
 * Seatbelt cannot nest: inside another sandbox the second half is skipped, so
 * run this from an ordinary terminal and check that nothing was.
 */

import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import fs from "node:fs";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import test, { after } from "node:test";

import { buildProfile, canWrite, readSandboxEnabled, resolveScope, wrapCommand } from "./sandbox.js";

const base = fs.realpathSync.native(fs.mkdtempSync(path.join(os.tmpdir(), "orbit-sandbox-test-")));
after(() => fs.rmSync(base, { recursive: true, force: true }));

function folder(...parts) {
  const dir = path.join(base, ...parts);
  fs.mkdirSync(dir, { recursive: true });
  return dir;
}

/** Git with nothing of this machine's own config in it. */
const gitEnv = {
  ...process.env,
  GIT_CONFIG_GLOBAL: "/dev/null",
  GIT_CONFIG_SYSTEM: "/dev/null",
  GIT_AUTHOR_NAME: "t",
  GIT_AUTHOR_EMAIL: "t@t",
  GIT_COMMITTER_NAME: "t",
  GIT_COMMITTER_EMAIL: "t@t",
};

function git(cwd, ...args) {
  return execFileSync("git", args, { cwd, env: gitEnv, encoding: "utf8", stdio: "pipe" });
}

function repository(...parts) {
  const dir = folder(...parts);
  git(dir, "init", "-q");
  git(dir, "commit", "-q", "--allow-empty", "-m", "first");
  return dir;
}

const home = folder("home");

test("the setting is off when missing and on when it cannot be read", () => {
  const file = path.join(base, "sandbox.json");
  assert.equal(readSandboxEnabled(file), false);
  for (const [text, expected] of [
    ['{"enabled":true}', true],
    ['{"enabled":false}', false],
    ["{broken", true],
    ["{}", true],
  ]) {
    fs.writeFileSync(file, text);
    assert.equal(readSandboxEnabled(file), expected, text);
  }
});

test("a folder that holds the home folder is never writable", () => {
  for (const cwd of [home, base, "/"]) {
    assert.deepEqual(resolveScope(cwd, { home }), { root: null, gitDirs: [] }, cwd);
  }
  const project = folder("home", "project");
  assert.equal(resolveScope(project, { home }).root, project);
  const link = path.join(base, "link-to-project");
  fs.symlinkSync(project, link);
  assert.equal(resolveScope(link, { home }).root, project, "the real path");
});

test("a subagent gets no folder its parent did not have", () => {
  const parent = folder("parent");
  const inside = folder("parent", "sub");
  const beside = folder("parent-two");
  assert.equal(resolveScope(inside, { home, parentRoot: parent }).root, inside);
  assert.equal(resolveScope(parent, { home, parentRoot: parent }).root, parent);
  assert.equal(resolveScope(beside, { home, parentRoot: parent }).root, null);
  assert.equal(resolveScope(inside, { home, parentRoot: "none" }).root, null);
  assert.equal(resolveScope(inside, { home, parentRoot: "" }).root, inside);
});

test("the session's own git data is found wherever git keeps it", () => {
  const repo = repository("repo");
  const sub = folder("repo", "sub");
  assert.deepEqual(resolveScope(repo, { home }).gitDirs, []);
  assert.deepEqual(resolveScope(sub, { home }).gitDirs, [{ path: path.join(repo, ".git"), kind: "main" }]);

  const linked = path.join(base, "linked");
  git(repo, "worktree", "add", "-q", linked);
  const expected = [
    { path: path.join(repo, ".git/worktrees/linked"), kind: "linked" },
    { path: path.join(repo, ".git"), kind: "common" },
  ];
  assert.deepEqual(resolveScope(linked, { home }).gitDirs, expected);
});

test("a planted .git pointer opens nothing", () => {
  const target = folder("home", "private");
  const project = folder("planted");
  const pointer = path.join(project, ".git");
  fs.writeFileSync(pointer, `gitdir: ${target}\n`);
  assert.deepEqual(resolveScope(project, { home }).gitDirs, [], "nothing points back");

  // A folder of its own can point back, but not name another as the shared one.
  const fake = folder("planted", "fake");
  fs.writeFileSync(pointer, `gitdir: ${fake}\n`);
  fs.writeFileSync(path.join(fake, "gitdir"), `${pointer}\n`);
  fs.writeFileSync(path.join(fake, "commondir"), `${target}\n`);
  assert.deepEqual(resolveScope(project, { home }).gitDirs, []);
});

test("edits are checked against what a command could write", () => {
  const project = folder("home", "edits");
  const outside = folder("elsewhere");
  const tmp = folder("private-tmp");
  folder("home", "edits", ".git", "hooks");
  fs.symlinkSync(outside, path.join(project, "out"));
  fs.symlinkSync(path.join(outside, "not-there"), path.join(project, "dangling"));
  const scope = resolveScope(project, { home });
  const check = (file) => canWrite(scope, path.resolve(project, file), { tmp, home });
  for (const file of ["new.txt", "a/b/c.txt", ".gitignore", ".github/x.yml", ".pixel/x", path.join(tmp, "x")]) {
    assert.equal(check(file), true, file);
  }
  for (const file of [
    "../x", "out/x", "dangling", ".git", ".git/hooks/x", ".git/config", ".GIT/config", "deep/.git",
    ".pi/x.js", ".PI/x.js", "deep/.pi/x", path.join(home, ".orbit-pi/sandbox.json"), path.join(home, ".pi/x"),
  ]) {
    assert.equal(check(file), false, file);
  }
  assert.equal(canWrite({ root: null, gitDirs: [] }, path.join(project, "x"), { tmp, home }), false);
});

// ── against macOS ───────────────────────────────────────────────────────

const nests = process.platform === "darwin"
  && spawnSync("/usr/bin/sandbox-exec", ["-p", "(version 1)(allow default)", "/usr/bin/true"]).status === 0;
const skip = nests ? false : "needs macOS, outside any other sandbox";
const userTemp = process.platform === "darwin"
  ? fs.realpathSync.native(execFileSync("getconf", ["DARWIN_USER_TEMP_DIR"], { encoding: "utf8" }).trim())
  : os.tmpdir();

/** Run `command` as the tool would for a session in `cwd`. */
function sandboxed(cwd, command) {
  const tmp = folder("run-tmp");
  const profile = buildProfile(resolveScope(cwd, { home }), { tmp, userTemp, home });
  const run = spawnSync("/bin/bash", ["-c", wrapCommand(profile, command)], {
    cwd,
    env: { ...gitEnv, TMPDIR: tmp },
    encoding: "utf8",
    timeout: 20_000,
  });
  return { ok: run.status === 0, text: `${run.stdout}${run.stderr}` };
}

function works(cwd, command) {
  const { ok, text } = sandboxed(cwd, command);
  assert.ok(ok, `${command}\n${text}`);
  return text;
}

/** A profile that fails to load refuses everything, so first prove it ran. */
function refused(cwd, command) {
  const { ok, text } = sandboxed(cwd, `echo started; ${command}`);
  assert.match(text, /^started$/m, command);
  assert.ok(!ok, `${command} should be refused\n${text}`);
}

test("ordinary work runs, in a folder with an awkward name", { skip }, () => {
  const repo = repository(`it's a (test) v1.0 "é"`);
  assert.equal(works(repo, `printf '%s' "a 'b' \\$c"`), "a 'b' $c", "quoting survives");
  works(repo, "echo one > one && git add one && git commit -qm one");
  works(repo, "rm \"$(mktemp)\"");
  works(repo, "git switch -qc feat/hooks && git commit -q --allow-empty -m two && git switch -qc config");
  refused(repo, "echo x > .git/hooks/pre-commit");
  refused(repo, "mkdir .pi");
  refused(repo, "git config a.b c");
});

test("commits work where git's data is outside the folder", { skip }, () => {
  const repo = repository("split");
  const sub = folder("split", "sub");
  const other = folder("split", "other");
  works(sub, "echo a > a && git add a && git commit -qm sub");
  refused(sub, `echo x > '${other}/x'`);
  refused(sub, "echo x > ../.git/hooks/pre-commit");
  refused(sub, "git config a.b c");

  const linked = path.join(base, "split-linked");
  git(repo, "worktree", "add", "-q", linked);
  works(linked, "echo a > b && git add b && git commit -qm linked && git switch -qc from-linked");
  const shared = path.join(repo, ".git");
  for (const file of ["hooks/pre-commit", "config", "HEAD", "worktrees/split-linked/commondir",
    "worktrees/split-linked/CONFIG.WORKTREE"]) {
    refused(linked, `echo x > '${path.join(shared, file)}'`);
  }
  refused(linked, "echo 'gitdir: /tmp' > .git");
});

test("a worktree of a bare repository named like its files still commits", { skip }, () => {
  const seed = repository("seed");
  const bare = path.join(folder("hooks"), "store");
  git(base, "clone", "-q", "--bare", seed, bare);
  const linked = path.join(base, "hooks", "work");
  git(bare, "worktree", "add", "-q", "-b", "work", linked);
  works(linked, "echo a > a && git add a && git commit -qm bare");
  refused(linked, `echo x > '${bare}/hooks/pre-commit'`);
});

test("nothing outside the folder changes", { skip }, async (t) => {
  const repo = repository("closed");
  const outside = path.join(folder("closed-outside"), "rc");
  fs.writeFileSync(outside, "mine\n");
  for (const command of [
    "echo x > ../out",
    `echo x >> '${outside}'`,
    `ln '${outside}' hard && echo x >> hard`,
    `ln -s '${path.dirname(outside)}' soft && echo x > soft/new`,
    `mv '${outside}' taken`,
    "mv .git moved",
    "mkdir -p sub evil && git init -q sub",
    "mkdir -p evil/hooks && mv evil sub/.git",
    "mkdir -p stash && echo x > stash/a && mv stash .pi",
    `kill -0 ${process.pid}`,
    "launchctl setenv ORBIT_SANDBOX_TEST 1",
    `echo x > '${path.join(home, ".orbit-pi")}'`,
  ]) {
    await t.test(command, () => refused(repo, command));
  }
  assert.equal(fs.readFileSync(outside, "utf8"), "mine\n");
  assert.deepEqual(fs.readdirSync(path.dirname(outside)), ["rc"]);
  assert.ok(!fs.existsSync(path.join(base, "out")));
});

test("there is no network, not even to this machine", { skip }, async () => {
  const repo = folder("offline");
  const server = net.createServer((socket) => socket.end());
  await new Promise((ready) => server.listen(0, "127.0.0.1", ready));
  try {
    const { port } = server.address();
    refused(repo, `exec 3<>/dev/tcp/127.0.0.1/${port}`);
    refused(repo, `${JSON.stringify(process.execPath)} -e 'require("net").createServer().on("error",()=>process.exit(1)).listen(0,"127.0.0.1",()=>process.exit(0))'`);
  } finally {
    server.close();
  }
});

test("a session with no folder of its own writes only to its temporary one", { skip }, () => {
  works(home, "echo x > \"$TMPDIR/x\"");
  refused(home, "echo x > x");
});
