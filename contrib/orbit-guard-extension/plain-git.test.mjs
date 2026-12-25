/**
 * Which git commands run outside the sandbox without a question.
 *
 * Run: node --test contrib/orbit-guard-extension/plain-git.test.mjs
 */
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test, { after } from "node:test";

import { gitEnv, isPlainGit, parseGit } from "./plain-git.js";

const base = fs.realpathSync.native(fs.mkdtempSync(path.join(os.tmpdir(), "orbit-plain-git-")));
after(() => fs.rmSync(base, { recursive: true, force: true }));
const env = { PATH: process.env.PATH, HOME: base, GIT_CONFIG_NOSYSTEM: "1" };

function repository(name, remotes = {}) {
  const dir = path.join(base, name);
  execFileSync("git", ["init", "-q", dir], { env, stdio: "ignore" });
  for (const [remote, url] of Object.entries(remotes)) execFileSync("git", ["remote", "add", remote, url], { cwd: dir, env });
  return dir;
}

test("everyday git is recognised", () => {
  const network = [
    "git push", "git push origin", "git push -u origin feat/x", "git push origin HEAD:refs/heads/x", "git push --tags origin",
    "git pull", "git pull --rebase origin main", "git pull --ff-only", "git fetch --all --prune", "git fetch --depth 1 origin main",
    "git fetch origin 'main'", "git ls-remote --heads origin", "  git   push  ",
    'git add -A && git commit -m "fix: a (b); it\'s | done" && git push',
  ];
  for (const command of network) assert.equal(parseGit(command)?.network, true, command);
  for (const command of ["git commit -m 'one\n\ntwo'", "git commit -am x", "git commit --amend --no-edit", "git commit -m x -- src/a.js",
    "git tag -a v1 -m 'v1'", "git add . && git status --short"]) {
    assert.equal(parseGit(command)?.network, false, command);
  }
});

test("anything else is not", () => {
  for (const command of [
    // Other programs, and ways to reach them.
    "", "git", "ls", "gitk", "./git push", "GIT_SSH_COMMAND=x git push", "git push; ls", "git push | cat", "git push & ls", "git push || ls",
    "git push\nls", "git push && ls", "git push > x", "git push $(x)", "git push `x`", 'git commit -m "$(x)"', 'git commit -m "`x`"',
    'git commit -m "a\\" ; x"', "git commit -m 'a\\'", "git commit -m 'open", "git push $X", "git push {a,b}", "git push *", "git push #x",
    "git push =ls", "git add ~/x", "git push && ", "&& git push",
    // Options that start programs, or point git at another repository.
    "git -c core.sshCommand=x push", "git -C evil push", "git --git-dir=evil push", "git --exec-path=. push", "git push --receive-pack=x origin",
    "git push --exec=x origin", "git fetch --upload-pack x origin", "git push --rec=x", "git pull -s evil", "git pull -X x", "git push -o x",
    "git push '--exec=x' origin", "git commit --template=x", "git commit -F /etc/passwd", "git commit -c HEAD", "git push -uf origin x",
    // Commands that run what a file or an argument says.
    "git rebase --continue", "git rebase -x ls", "git config a b", "git submodule foreach ls", "git bisect run ls", "git evil", "git clone https://a.com/b",
    "git init", "git worktree add ../x", "git remote add x https://a.com", "git diff --output=/x", "git commit --no-verify -m x",
    // Places nobody chose.
    "git push https://a.com/b", "git push a.com:b", "git push ../x", "git push /x", "git push . x", "git fetch git@a.com:b/c", "git pull ext::x",
    // What cannot be taken back.
    "git push --force", "git push -f", "git push --force-with-lease", "git push --mirror", "git push --prune origin", "git push -d origin x",
    "git push origin :x", "git push origin +x", "git push origin a:", "git tag -d v1", "git tag -f v1",
  ]) assert.equal(parseGit(command), null, command);
  assert.equal(parseGit(7), null);
});

test("only a remote in git's config will do", () => {
  const plain = (cwd, command) => isPlainGit(command, cwd, env);
  const repo = repository("ok", { origin: "git@github.com:a/b.git", up: "https://github.com/a/b" });
  for (const command of ["git push", "git push up x", "git fetch --all"]) assert.equal(plain(repo, command), true, command);
  // A command can write these, and git still reads them.
  fs.mkdirSync(path.join(repo, ".git/remotes"));
  fs.writeFileSync(path.join(repo, ".git/remotes/evil"), "URL: https://evil.example/x\n");
  assert.equal(plain(repo, "git push evil x"), false);
  assert.equal(plain(repo, "git push folder x"), false);
  assert.equal(plain(repository("none"), "git push"), false);
  assert.equal(plain(repository("none"), "git commit -m x"), true);
  assert.equal(plain(repository("other", { up: "https://a.com/b" }), "git push"), false, "which remote is not clear");
  for (const [ix, url] of ["../x", "/x", "file:///x", "ext::sh -c x", "git://a.com/x"].entries()) {
    assert.equal(plain(repository(`local-${ix}`, { origin: url }), "git push"), false, url);
  }
  const split = repository("split", { origin: "https://a.com/b" });
  execFileSync("git", ["remote", "set-url", "--push", "origin", "../x"], { cwd: split, env });
  assert.equal(plain(split, "git push"), false);
  assert.equal(plain(path.join(base, "gone"), "git push"), false);
});

test("git itself refuses what changed since", () => {
  const repo = repository("late", { origin: "../bare" });
  execFileSync("git", ["init", "-q", "--bare", path.join(base, "bare")], { env, stdio: "ignore" });
  const run = (cwd, args) => spawnSync("git", args, { cwd, env: gitEnv({ ...env, GIT_CONFIG_COUNT: "1", GIT_CONFIG_KEY_0: "user.name", GIT_CONFIG_VALUE_0: "kept" }), encoding: "utf8" });
  assert.match(run(repo, ["fetch"]).stderr, /transport 'file' not allowed/);
  // A folder made to look like a repository, whose config names a program.
  assert.match(run(path.join(base, "bare"), ["status"]).stderr, /cannot use bare repository/);
  assert.equal(run(repo, ["config", "user.name"]).stdout, "kept\n");
});
