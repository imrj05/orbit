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
import { execFileSync, spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import test, { after } from "node:test";

import { buildProfile, canWrite, folderRequest, readSandboxEnabled, resolveScope, wrapCommand, fileProfile, writeInSandbox } from "./sandbox.js";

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
    const { root, gitDirs, locked, submodules } = resolveScope(cwd, { home });
    assert.deepEqual({ root, gitDirs, locked, submodules }, { root: null, gitDirs: [], locked: [], submodules: [] }, cwd);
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

test("a parent's folder is compared as it was given, not where it leads now", () => {
  const other = folder("home", "other", "deep");
  const swapped = path.join(base, "swapped");
  fs.symlinkSync(path.dirname(other), swapped);
  assert.equal(resolveScope(other, { home, parentRoot: swapped }).root, null);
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
  for (const file of ["s/.git/config", "s/.pi/x.js"]) {
    assert.equal(check(path.join(tmp, file)), false, `temporary ${file}`);
  }
  // Someone swapped the temporary folder for a way out.
  fs.rmSync(tmp, { recursive: true });
  fs.symlinkSync(home, tmp);
  assert.equal(check(path.join(tmp, ".zshrc")), false);
  assert.equal(check(path.join(home, ".orbit-pi/sandbox.json")), false);
  assert.equal(canWrite(resolveScope(home, { home }), path.join(project, "x"), { tmp, home }), false);
});

// ── against macOS ───────────────────────────────────────────────────────

const nests = process.platform === "darwin"
  && spawnSync("/usr/bin/sandbox-exec", ["-p", "(version 1)(allow default)", "/usr/bin/true"]).status === 0;
const skip = nests ? false : "needs macOS, outside any other sandbox";
const userTemp = process.platform === "darwin"
  ? fs.realpathSync.native(execFileSync("getconf", ["DARWIN_USER_TEMP_DIR"], { encoding: "utf8" }).trim())
  : os.tmpdir();

const runTmp = folder("run-tmp");

/** Run `command` as the tool would for a session in `cwd`. */
function sandboxed(cwd, command, more = {}) {
  const tmp = runTmp;
  const profile = buildProfile(resolveScope(cwd, { home }), { tmp, userTemp, home, ...more });
  const run = spawnSync("/bin/bash", ["-c", wrapCommand(profile, command)], {
    cwd,
    env: { ...gitEnv, TMPDIR: tmp },
    encoding: "utf8",
    timeout: 20_000,
  });
  return { ok: run.status === 0, text: `${run.stdout}${run.stderr}` };
}

function works(cwd, command, more) {
  const { ok, text } = sandboxed(cwd, command, more);
  assert.ok(ok, `${command}\n${text}`);
  return text;
}

/** A profile that fails to load refuses everything, so first prove it ran. */
function refused(cwd, command, more) {
  const { ok, text } = sandboxed(cwd, `echo started; ${command}`, more);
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
  for (const name of ["modules/foo", "feat/modules/foo", "worktrees/foo"]) {
    works(repo, `git checkout -q -b ${name} && git commit -q --allow-empty -m x && git checkout -q - && git branch -qD ${name}`);
  }
});

test("no service outside the sandbox can be sent to a site", () => {
  // trustd downloads whatever address a certificate names, asking nobody.
  assert.doesNotMatch(buildProfile(resolveScope(home, { home }), { tmp: runTmp, userTemp, home }), /trustd/);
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

test("submodules commit like any repository", { skip }, () => {
  const lib = repository("sub-lib");
  const repo = repository("super");
  for (const place of ["sub", "deep/refs/inner"]) {
    git(repo, "-c", "protocol.file.allow=always", "submodule", "add", "-q", lib, place);
  }
  git(repo, "commit", "-qm", "subs");
  const work = "echo x >> new && git add new && git commit -qm one && git switch -qc feat/hooks"
    + " && git commit -q --allow-empty -m two && git switch -q - && git rebase -q --force-rebase feat/hooks"
    + " && test ! -e \"$(git rev-parse --git-path rebase-merge)\" && git branch -qD feat/hooks";
  for (const place of ["sub", "deep/refs/inner"]) {
    works(repo, `cd ${place} && ${work}`);
    const inside = path.join(repo, place);
    const data = path.join(repo, ".git/modules", place);
    assert.deepEqual(resolveScope(inside, { home }).gitDirs, [{ path: data, kind: "main" }]);
    works(inside, "git switch -qc from-inside && git commit -q --allow-empty -m three");
    for (const cwd of [repo, inside]) {
      for (const command of [
        `echo x > '${data}/hooks/pre-commit'`,
        `echo x >> '${data}/config'`,
        `mv '${data}' old`,
        `ln -s /tmp '${data}/logs/x'`,
      ]) {
        refused(cwd, command);
      }
    }
    refused(inside, `echo x > '${repo}/out'`);
    refused(inside, `echo x > '${repo}/.git/HEAD'`);
  }
});

test("a planted submodule pointer opens nothing", () => {
  const project = folder("not-a-sub");
  const elsewhere = repository("victim");
  // Looks like a submodule's data and names the project, but is not above it.
  const data = folder("victim", ".git", "modules", "fake");
  fs.writeFileSync(path.join(data, "config"), `[core]\nworktree = ${project}\n`);
  fs.writeFileSync(path.join(project, ".git"), `gitdir: ${data}\n`);
  assert.ok(elsewhere);
  assert.deepEqual(resolveScope(project, { home }).gitDirs, []);
});

test("a rebase works in a linked worktree", { skip }, () => {
  const repo = repository("rebase");
  const linked = path.join(base, "rebase-linked");
  git(repo, "worktree", "add", "-q", linked);
  works(linked, "git commit -q --allow-empty -m a && git switch -qc side HEAD~1 && git commit -q --allow-empty -m b"
    + " && git rebase -q --force-rebase rebase-linked && test ! -e \"$(git rev-parse --git-path rebase-merge)\"");
});

/** Every way found to carry a prepared folder past rules on its contents. */
test("nothing that runs later can be moved into place", { skip }, async (t) => {
  const lib = repository("lib");
  const repo = repository("moves");
  git(repo, "-c", "protocol.file.allow=always", "submodule", "add", "-q", lib, "sub");
  git(repo, "commit", "-qm", "sub");
  const linked = path.join(base, "moves-linked");
  git(repo, "worktree", "add", "-q", linked);
  const generated = path.join(userTemp, "tmp.orbitTEST1");
  after(() => fs.rmSync(generated, { recursive: true, force: true }));
  for (const [cwd, command] of [
    [repo, "rm -rf \"$TMPDIR\" && ln -s /tmp \"$TMPDIR\""],
    [repo, "mv \"$TMPDIR\" ./taken"],
    [repo, `mv '${repo}' \"$TMPDIR/old\"`],
    [repo, "mkdir -p \"$TMPDIR/s/.git\""],
    [repo, "mkdir -p \"$TMPDIR/s/.pi/extensions\""],
    [repo, `mkdir -p '${generated}/.git'`],
    [repo, `mkdir -p '${generated}/.pi'`],
    [repo, "mv .git/modules/sub old"],
    [repo, "mv .git/modules old"],
    [repo, "mkdir staged && mv staged .git/modules/new"],
    [repo, "mv .git/worktrees/moves-linked old"],
    [linked, `mv '${repo}/.git/worktrees/moves-linked' old`],
    [repo, "ln -sf ../../out .git/logs/HEAD"],
    [repo, "ln -s ../../out link && mv link .git/logs/new"],
    [repo, "ln -s ../../out .git/refs/heads/new"],
    [linked, `ln -sf ../out '${repo}/.git/worktrees/moves-linked/logs/HEAD'`],
  ]) {
    await t.test(command, () => refused(cwd, command));
  }
  assert.ok(fs.lstatSync(runTmp).isDirectory() && fs.existsSync(repo));
  works(repo, "echo b > b && git add b && git commit -qm b && git stash list && rm \"$(mktemp)\"");
  works(linked, "echo b > b && git add b && git commit -qm b");
  works(repo, "cd sub && echo b > b && git add b && git commit -qm b");
});

test("hooks and config kept in the project stay as they are", { skip }, () => {
  const repo = repository("hooked");
  folder("hooked", "tools", ".husky", "_");
  folder("hooked", "tools", "other");
  fs.writeFileSync(path.join(repo, "tools/.husky/pre-commit"), "");
  fs.writeFileSync(path.join(repo, "tools/shared.gitconfig"), "[a]\nb = c\n");
  git(repo, "config", "core.hooksPath", "tools/.husky/_");
  git(repo, "config", "include.path", "../tools/shared.gitconfig");
  for (const file of ["tools/.husky/pre-commit", "tools/.husky/_/pre-commit", "tools/shared.gitconfig"]) {
    refused(repo, `echo x > ${file}`);
    assert.equal(canWrite(resolveScope(repo, { home }), path.join(repo, file), { tmp: runTmp, home }), false, file);
  }
  refused(repo, "mv tools old");
  works(repo, "echo x > tools/other/file && git add tools && git commit -qm tools");
});

test("a config file git would read later cannot be planted", { skip }, () => {
  const repo = repository("includes");
  folder("includes", "tools");
  fs.writeFileSync(path.join(repo, "tools/inactive"), "[include]\npath = nested\n");
  fs.symlinkSync("real-target", path.join(repo, "tools/dangling"));
  git(repo, "config", "include.path", "../.gitconfig.local");
  git(repo, "config", "--add", "include.path", "../tools/dangling");
  git(repo, "config", "includeIf.onbranch:Other/**.path", "../tools/inactive");
  const scope = resolveScope(repo, { home });
  for (const file of [".gitconfig.local", "tools/inactive", "tools/nested", "tools/real-target", "tools/dangling"]) {
    refused(repo, `printf '[core]\\nfsmonitor = x\\n' > ${file}`);
    assert.equal(canWrite(scope, path.join(repo, file), { tmp: runTmp, home }), false, file);
  }
  works(repo, "echo x > tools/other");
});

test("the script Orbit runs for a new worktree stays as it is", { skip }, () => {
  const repo = repository("setup");
  folder("setup", ".orbit");
  folder("setup", "scripts");
  fs.writeFileSync(path.join(repo, ".orbit/worktree.json"), JSON.stringify({ setup_script: "scripts/new.sh" }));
  const scope = resolveScope(repo, { home });
  for (const file of [".orbit/worktree-setup.sh", ".orbit/worktree.json", ".ORBIT/x", "scripts/new.sh"]) {
    refused(repo, `echo x > ${file}`);
    assert.equal(canWrite(scope, path.join(repo, file), { tmp: runTmp, home }), false, file);
  }
  refused(repo, "mv .orbit old");
  refused(repo, "mv scripts old");
  works(repo, "echo x > scripts/other");
  refused(repository("setup-none"), "mkdir made && mv made .orbit");
});

test("settings that are links are protected where they lead", { skip }, () => {
  const house = folder("linked-home");
  const files = folder("linked-home", "dotfiles", "deep", "orbit");
  const agent = folder("linked-home", "dotfiles", "agent");
  const own = folder("linked-home", "dotfiles", "own", "ext");
  folder("linked-home", ".pi", "agent", "extensions");
  fs.symlinkSync(files, path.join(house, ".orbit-pi"));
  fs.symlinkSync(own, path.join(house, ".pi/agent/extensions/ext"));
  fs.symlinkSync("../../dotfiles/pi.json", path.join(house, ".pi/agent/settings.json"));
  const dotfiles = path.join(house, "dotfiles");
  const protectedFiles = ["deep/orbit/sandbox.json", "agent/settings.json", "own/ext/index.js", "pi.json"];
  const more = { home: house, agentDir: agent };
  const project = folder("linked-home", "project");
  const outside = resolveScope(project, more);
  for (const name of [dotfiles, path.join(dotfiles, "deep"), files, agent, own]) {
    assert.equal(typeof folderRequest(name, outside, { cwd: project, home: house, tmp: runTmp }).block, "string", name);
  }
  const run = (scope, cwd, command, folders = []) => spawnSync("/bin/bash", ["-c",
    wrapCommand(buildProfile(scope, { tmp: runTmp, userTemp, home: house, folders }), `echo started; ${command}`)], { cwd, encoding: "utf8" });
  const inside = resolveScope(dotfiles, more);
  // As the project itself, and as a folder allowed before the link was made.
  for (const [scope, folders] of [[inside, []], [outside, [dotfiles]]]) {
    for (const file of protectedFiles) {
      const { status, stdout } = run(scope, dotfiles, `echo x > ${file}`, folders);
      assert.ok(stdout.includes("started") && status !== 0, file);
      assert.equal(canWrite(scope, path.join(dotfiles, file), { tmp: runTmp, home: house, folders }), false, file);
    }
    assert.notEqual(run(scope, dotfiles, "mv deep old", folders).status, 0);
    assert.equal(run(scope, dotfiles, "echo x > zshrc", folders).status, 0);
  }
});

test("a script or hook kept outside the project is protected there too", { skip }, () => {
  const repo = repository("points-out");
  const shared = folder("shared-tools");
  folder("shared-tools", "deep", "hooks");
  folder("points-out", ".orbit");
  fs.writeFileSync(path.join(repo, ".orbit/worktree.json"), JSON.stringify({ setup_script: path.join(shared, "deep/new.sh") }));
  git(repo, "config", "core.hooksPath", path.join(shared, "deep/hooks"));
  git(repo, "config", "include.path", path.join(shared, "extra"));
  const scope = resolveScope(repo, { home });
  const more = { folders: [shared] };
  assert.deepEqual(folderRequest(shared, scope, { cwd: repo, home, tmp: runTmp }), { path: shared }, "the rest may be allowed");
  for (const file of ["deep/new.sh", "deep/hooks/pre-commit", "extra"]) {
    refused(repo, `echo x > '${path.join(shared, file)}'`, more);
    assert.equal(canWrite(scope, path.join(shared, file), { tmp: runTmp, ...more }), false, file);
  }
  refused(repo, `mv '${shared}/deep' '${shared}/old'`, more);
  works(repo, `echo x > '${shared}/deep/other'`, more);
});

test("a subagent cannot make a protected folder its own", () => {
  const repo = repository("delegating");
  for (const parts of [[".pi", "extensions"], [".orbit"], ["hooks", "deep"], ["scripts"], ["lib"]]) folder("delegating", ...parts);
  fs.writeFileSync(path.join(repo, ".orbit/worktree.json"), JSON.stringify({ setup_script: "scripts/new.sh" }));
  git(repo, "config", "core.hooksPath", "hooks");
  const child = (dir) => resolveScope(path.join(repo, dir), { home, parentRoot: repo });
  for (const dir of [".pi", ".pi/extensions", ".orbit", ".git", ".git/objects", "hooks", "hooks/deep"]) {
    const scope = child(dir);
    assert.equal(scope.root, null, dir);
    assert.equal(canWrite(scope, path.join(repo, dir, "x"), { tmp: runTmp }), false, dir);
  }
  assert.equal(canWrite(child("scripts"), path.join(repo, "scripts/new.sh"), { tmp: runTmp }), false);
  assert.equal(canWrite(child("scripts"), path.join(repo, "scripts/x"), { tmp: runTmp }), true);
  assert.equal(child("lib").root, path.join(repo, "lib"));
  // A project may itself be kept under such a name.
  const kept = folder("kept", ".orbit", "work");
  assert.equal(resolveScope(kept, { home }).root, kept);
  assert.equal(resolveScope(folder("kept", ".orbit", "work", "a"), { home, parentRoot: kept }).root, path.join(kept, "a"));
});

test("git's own folders are no place to prepare another repository", { skip }, () => {
  const repo = repository("staging");
  const linked = path.join(base, "staging-linked");
  git(repo, "worktree", "add", "-q", linked);
  const bare = path.join(base, "staging-bare");
  git(base, "clone", "-q", "--bare", repo, bare);
  const work = path.join(base, "staging-work");
  git(bare, "worktree", "add", "-q", "-b", "work", work);
  for (const [cwd, data] of [[repo, `${repo}/.git`], [linked, `${repo}/.git`], [work, bare]]) {
    for (const place of ["objects", "refs", "logs"]) {
      for (const name of [".git/hooks", ".git", ".GIT", ".pi", ".orbit"]) {
        refused(cwd, `mkdir -p '${data}/${place}/staged' && mkdir -p '${data}/${place}/staged/${name}'`);
      }
    }
    works(cwd, "echo x >> f && git add f && git commit -qm x && git branch hooks/config && git branch -D hooks/config && git repack -adq");
  }
});

test("a submodule's hooks and included config stay as they are", { skip }, () => {
  const lib = repository("hooked-lib");
  const repo = repository("hooked-super");
  git(repo, "-c", "protocol.file.allow=always", "submodule", "add", "-q", lib, "deep/sub");
  const sub = path.join(repo, "deep/sub");
  fs.mkdirSync(path.join(sub, "hooks"));
  git(sub, "config", "core.hooksPath", "hooks");
  git(sub, "config", "include.path", path.join(sub, "extra"));
  const scope = resolveScope(repo, { home });
  for (const file of ["hooks/pre-commit", "extra"]) {
    refused(repo, `echo x > 'deep/sub/${file}'`);
    assert.equal(canWrite(scope, path.join(sub, file), { tmp: runTmp }), false, file);
  }
  refused(repo, "mv deep old");
  works(repo, "cd deep/sub && echo x > y && git add y");
});

test("a command runs in the shell the person set", { skip }, () => {
  const profile = buildProfile(resolveScope(folder("shells"), { home }), { tmp: runTmp, userTemp });
  const run = (...shell) => spawnSync("/bin/bash", ["-c", wrapCommand(profile, "echo \"${ZSH_VERSION:+zsh}${BASH_VERSION:+bash}\"", ...shell)], { encoding: "utf8" }).stdout;
  assert.equal(run("/bin/zsh"), "zsh\n");
  assert.equal(run(), "bash\n");
});

test("a terminal of its own, and nobody else's", { skip }, () => {
  const repo = folder("terminal");
  const script = path.join(repo, "terminal.py");
  // The outer half opens a terminal and has the inner half write to it.
  fs.writeFileSync(script, `import os,pty,sys
pid,fd=pty.fork()
if pid==0:
    print("own"); sys.exit(0)
print(os.read(fd,99).decode()); os.waitpid(pid,0)
`);
  assert.match(works(repo, "/usr/bin/python3 terminal.py"), /own/);
  const holder = spawnSync("/usr/bin/python3", ["-c", `import os,pty,subprocess,sys
master,slave=pty.openpty()
r=subprocess.run(["/bin/bash","-c",sys.argv[1].replace("TTY",os.ttyname(slave))],capture_output=True,text=True)
print(r.stdout,r.stderr)`,
  wrapCommand(buildProfile(resolveScope(repo, { home }), { tmp: runTmp, userTemp, home }), "echo started; echo hi > TTY && echo reached")],
  { encoding: "utf8", timeout: 20_000 });
  assert.match(holder.stdout, /started/);
  assert.doesNotMatch(holder.stdout, /^reached/m, holder.stdout);
});

test("pi's own writes land only where they were allowed to", { skip }, async () => {
  const repo = folder("writes");
  const outside = folder("writes-outside");
  const profile = buildProfile(resolveScope(repo, { home }), { tmp: runTmp, userTemp });
  const read = (file) => fs.readFileSync(file, "utf8");
  const file = path.join(repo, `a 'b' "é" $c`);
  await writeInSandbox(profile, file, "long text\n");
  fs.chmodSync(file, 0o755);
  await writeInSandbox(profile, file, "é\n");
  assert.equal(read(file), "é\n");
  assert.equal(fs.statSync(file).mode & 0o777, 0o755, "still the same file");
  const big = "x".repeat(3_000_000);
  await writeInSandbox(profile, file, big);
  assert.equal(read(file).length, big.length);
  await writeInSandbox(profile, path.join(repo, "new/deep"));
  assert.ok(fs.statSync(path.join(repo, "new/deep")).isDirectory());
  await assert.rejects(writeInSandbox(profile, repo, "x"), /directory/);

  // The folder became a link between the check and the write.
  fs.symlinkSync(outside, path.join(repo, "sub"));
  const [mine, other] = ["mine", "other"].map((name) => path.join(outside, name));
  fs.writeFileSync(mine, "mine");
  for (const allowed of [profile, fileProfile(path.join(repo, "sub/mine")), fileProfile(other)]) {
    await assert.rejects(writeInSandbox(allowed, path.join(repo, "sub/mine"), "x"), /^Error: Blocked:/);
    await assert.rejects(writeInSandbox(allowed, path.join(repo, "sub/made")), /^Error: Blocked:/);
  }
  assert.equal(read(mine), "mine", "not even emptied");
  assert.deepEqual(fs.readdirSync(outside), ["mine"]);
  const far = path.join(outside, "far/away/file");
  await writeInSandbox(fileProfile(far), path.dirname(far));
  await writeInSandbox(fileProfile(far), far, "out");
  assert.equal(read(far), "out");
});

test("one port on this Mac can be opened, and no other", { skip }, () => {
  const repo = folder("port");
  // The server has to answer while the test waits, so it is its own process.
  const code = `const net=require("net");const make=()=>new Promise(r=>{const s=net.createServer(c=>c.end("hi"));s.listen(0,"127.0.0.1",()=>r(s.address().port))});
Promise.all([make(),make()]).then(p=>{console.log(p.join(" "))});`;
  const ports = path.join(repo, "ports");
  const out = fs.openSync(ports, "w+");
  const written = () => {
    const text = Buffer.alloc(64);
    return text.toString("utf8", 0, fs.readSync(out, text, 0, text.length, 0));
  };
  const server = spawn(process.execPath, ["-e", code], { stdio: ["ignore", out, "ignore"] });
  try {
    const until = Date.now() + 5000;
    while (!/\d+ \d+\n/.test(written()) && Date.now() < until) spawnSync("/bin/sleep", ["0.05"]);
    const [port, other] = written().trim().split(" ").map(Number);
    const reach = (to) => `test "$(exec 3<>/dev/tcp/127.0.0.1/${to} && cat <&3)" = hi`;
    works(repo, reach(port), { port });
    refused(repo, reach(other), { port });
    refused(repo, reach(port));
    refused(repo, "exec 3<>/dev/tcp/1.1.1.1/443", { port });
  } finally {
    server.kill();
    fs.closeSync(out);
  }
});

test("an allowed folder can be written, but not what runs later in it", { skip }, () => {
  const repo = folder("with-folder");
  const cache = folder("caches", `it's a (test) v1.0 "é"`);
  folder("caches", `it's a (test) v1x0 "é"`);
  folder("caches", `it's a (test) v1.0 "é"`, "kept", ".git", "objects");
  folder("caches", `it's a (test) v1.0 "é"`, ".pi");
  const more = { folders: [cache] };
  const at = (file) => `'${path.join(cache, file).replaceAll("'", `'\\''`)}'`;
  const agree = (file, expected) =>
    assert.equal(canWrite(resolveScope(repo, { home }), path.join(cache, file), { tmp: runTmp, home, ...more }), expected, file);
  works(repo, `mkdir ${at("a")} && echo x > ${at("a/b")} && mv ${at("a")} ${at("c")}`, more);
  agree("a/b", true);
  refused(repo, `echo x > ${at("a")}`);
  for (const file of ["kept/.git/objects/x", "kept/.git/config", ".pi/settings.json", ".PI/x", "new/.git", "../other", "../it's a (test) v1x0 \"é\"/x"]) {
    agree(file, false);
    refused(repo, `mkdir -p ${at("new")}; echo x > ${at(file)}`, more);
  }
  refused(repo, `mkdir ${at(".GIT")}`, more);
  refused(repo, `mkdir made && mv made ${at("c/.git")}`, more);
  refused(repo, `mv ${at("kept/.git")} ${at("gone")}`, more);
  refused(repo, `mv ${at("")} away`, more);
  refused(repo, `rm -rf ${at("")}; test ! -d ${at("")}`, more);
});

test("which folders may be asked for", () => {
  const project = repository("home", "asks");
  const cache = folder("home", ".cache", "tool");
  const bare = folder("home", "bare", "data");
  folder("home", "asks", "src");
  folder("home", "asks", ".pi");
  folder("home", ".pi", "agent");
  folder("home", ".orbit-pi");
  folder("home", ".cache", ".git", "objects");
  fs.writeFileSync(path.join(home, ".cache", "file"), "");
  fs.rmSync(path.join(base, "to-cache"), { force: true });
  fs.symlinkSync(cache, path.join(base, "to-cache"));
  const scope = { ...resolveScope(project, { home }), gitDirs: [{ path: path.join(bare, "x.git"), kind: "common" }] };
  const ask = (text) => folderRequest(text, scope, { cwd: project, home, tmp: runTmp });
  assert.deepEqual(ask("~/.cache/tool"), { path: cache });
  assert.deepEqual(ask("../.cache/tool/"), { path: cache });
  assert.deepEqual(ask(path.join(base, "to-cache")), { path: cache }, "the real place is asked about");
  assert.deepEqual(ask("src"), { inside: true });
  assert.deepEqual(ask(runTmp), { inside: true });
  for (const bad of ["~", "~/", "/", base, "", 7, "~/none", "~/.cache/file", "~/bare", "~/bare/data", "~/.pi", "~/.pi/agent", "~/.orbit-pi",
    "~/.cache/.git", "~/.cache/.git/objects", ".git", ".pi", path.dirname(runTmp)]) {
    assert.equal(typeof ask(bad).block, "string", String(bad));
  }
});
