/**
 * The sandbox for the agent's commands: what one may touch, written as a macOS
 * Seatbelt profile. `index.js` runs each command through it and asks before one
 * leaves it.
 *
 * A command may read files, but write only to the session's folder and its
 * temporary one, with no network. Inside the folder, what would run later
 * *outside* the sandbox stays read-only: git's hooks and config, and `.pi`.
 *
 * Design and known limits: docs/superpowers/specs/2026-12-25-sandboxing-design.md
 */
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

export const SANDBOX_EXEC = "/usr/bin/sandbox-exec";

/** `ORBIT_SANDBOX_ROOT` when the parent session had no writable folder. */
export const NO_ROOT = "none";

export function sandboxFilePath() {
  const home = process.env.HOME || os.homedir() || ".";
  return path.join(home, ".orbit-pi", "sandbox.json");
}

/**
 * Whether the sandbox is on. Read fresh, like the access mode. Off until
 * someone turns it on, but a file that cannot be understood counts as on: a
 * damaged setting must not quietly take a protection away. Mirrored by
 * `crate::sandbox::enabled`.
 */
export function readSandboxEnabled(file = sandboxFilePath()) {
  let text;
  try {
    text = fs.readFileSync(file, "utf8");
  } catch (error) {
    return error?.code !== "ENOENT";
  }
  try {
    return JSON.parse(text)?.enabled !== false;
  } catch {
    return true;
  }
}

/** The real path, spelled as the disk spells it, or `null`. */
function real(file) {
  try {
    return fs.realpathSync.native(file);
  } catch {
    return null;
  }
}

function within(dir, file) {
  return file === dir || file.startsWith(dir.endsWith("/") ? dir : `${dir}/`);
}

function readLine(file) {
  try {
    return fs.readFileSync(file, "utf8").trim();
  } catch {
    return "";
  }
}

/**
 * What a session in `cwd` may write: its folder, and its repository's git data
 * where that lies outside the folder. Call it before any command has run, and
 * keep the answer: the agent can change what is on disk.
 *
 * `parentRoot` is `ORBIT_SANDBOX_ROOT`. The agent picks a subagent's folder, so
 * without it delegating would be a way out.
 */
export function resolveScope(cwd, { home, parentRoot = "" }) {
  const none = { root: null, gitDirs: [] };
  const root = real(cwd);
  const realHome = real(home) ?? home;
  if (root === null || within(root, realHome) || parentRoot === NO_ROOT) return none;
  if (parentRoot && !within(real(parentRoot) ?? parentRoot, root)) return none;
  return { root, gitDirs: gitDirsOf(root) };
}

/** Git data outside `root`: `main` whole, `linked` whole, `common` in part. */
function gitDirsOf(root) {
  for (let dir = root; ; dir = path.dirname(dir)) {
    const entry = path.join(dir, ".git");
    const stat = fs.lstatSync(entry, { throwIfNoEntry: false });
    if (stat?.isDirectory()) return dir === root ? [] : [{ path: entry, kind: "main" }];
    if (stat?.isFile()) return linkedWorktree(entry);
    if (stat || dir === path.dirname(dir)) return [];
  }
}

/**
 * The folders behind a linked worktree's `.git` file. Anyone who made the
 * project wrote that file, so it is believed only when git's side names it back
 * and lies where git puts it.
 */
function linkedWorktree(entry) {
  const pointer = /^gitdir: (.+)$/.exec(readLine(entry))?.[1];
  const linked = pointer && real(path.resolve(path.dirname(entry), pointer));
  if (!linked) return [];
  const back = readLine(path.join(linked, "gitdir"));
  if (!back || real(path.resolve(linked, back)) !== real(entry)) return [];
  const shared = readLine(path.join(linked, "commondir"));
  const common = shared && real(path.resolve(linked, shared));
  if (!common || path.dirname(linked) !== path.join(common, "worktrees")) return [];
  return [{ path: linked, kind: "linked" }, { path: common, kind: "common" }];
}

// ── the protected names ─────────────────────────────────────────────────

/** Any letter case, as the disk ignores it: `[gG][iI][tT]`. */
function anyCase(word) {
  return word.replace(/[a-z]/g, (letter) => `[${letter}${letter.toUpperCase()}]`).replaceAll(".", "\\.");
}

const GIT_CODE = `(${anyCase("hooks")}(/.*)?|${anyCase("config")}(${anyCase(".worktree")})?|${anyCase("commondir")}|${anyCase("gitdir")})`;

/** A `.git` itself (none may be made or moved), and what in it runs code. */
const GIT_PATTERN = `/${anyCase(".git")}(/(.*/)?${GIT_CODE})?$`;

/** The same inside a linked worktree's folder, whose path may lack `.git`. */
const LINKED_PATTERN = `/worktrees/[^/]+/${GIT_CODE}$`;

/** Project settings, extensions and MCP servers, which pi itself runs. */
const PI_PATTERN = `/${anyCase(".pi")}(/.*)?$`;

/** Where git keeps branches and history: a branch may be called `feat/hooks`. */
const GIT_DATA = ["objects", "refs", "logs"];

// ── the profile ─────────────────────────────────────────────────────────

/**
 * Services a build or a script needs. What is left out matters more: opening
 * apps, Apple events, the clipboard, launchd and the keychain all reach a
 * process outside the sandbox.
 */
const SERVICES = [
  "com.apple.system.opendirectoryd.libinfo",
  "com.apple.system.logger",
  "com.apple.logd",
  "com.apple.system.notification_center",
  "com.apple.trustd.agent",
  "com.apple.SystemConfiguration.configd",
  "com.apple.bsd.dirhelper",
  "com.apple.PowerManagement.control",
  "com.apple.cfprefsd.daemon",
  "com.apple.cfprefsd.agent",
];

const BASE = `(version 1)
(deny default)
(allow process-exec)
(allow process-fork)
(allow process-info* (target same-sandbox))
(allow signal (target same-sandbox))
(allow file-read*)
(allow file-test-existence)
(allow file-ioctl)
(allow sysctl-read)
(allow user-preference-read)
(allow pseudo-tty)
(allow ipc-posix-sem)
(allow ipc-posix-shm*)
(allow mach-lookup ${SERVICES.map((name) => `(global-name "${name}")`).join(" ")})
(allow file-write* (literal "/dev/null") (literal "/dev/zero") (literal "/dev/tty") (literal "/dev/dtracehelper") (subpath "/dev/fd") (regex #"^/dev/ttys[0-9]+$"))`;

function quoted(text) {
  return `"${text.replace(/[\\"]/g, "\\$&")}"`;
}

const subpath = (dir) => `(subpath ${quoted(dir)})`;
const literal = (file) => `(literal ${quoted(file)})`;
/** Under `dir` and ending like `pattern`, so no path has to go in a pattern. */
const matching = (dir, pattern) => `(require-all ${subpath(dir)} (regex #"${pattern}"))`;

/**
 * mktemp and clang ask macOS for the temporary folder and ignore `$TMPDIR`, so
 * the names they make up are allowed there. Seatbelt patterns have no `{n}`.
 */
function generatedNames(userTemp) {
  const alnum = (count) => "[A-Za-z0-9]".repeat(count);
  const hex = "[0-9a-f]".repeat(6);
  return [
    `/tmp\\.${alnum(10)}(/.*)?$`,
    `/TemporaryDirectory\\.${alnum(6)}(/.*)?$`,
    `/[^/]+-${hex}([0-9a-f][0-9a-f])?\\.[A-Za-z0-9.]+$`,
  ].map((pattern) => matching(userTemp, `/T${pattern}`));
}

/** The Seatbelt profile for `scope`. The last matching rule wins. */
export function buildProfile({ root, gitDirs }, { tmp, userTemp, home }) {
  const allow = [subpath(tmp), ...generatedNames(userTemp)];
  const deny = [];
  const allowAgain = [];
  const history = (dir) => allowAgain.push(...GIT_DATA.map((name) => subpath(path.join(dir, name))));

  if (root !== null) {
    allow.push(subpath(root));
    deny.push(matching(root, GIT_PATTERN));
    history(path.join(root, ".git"));
  }
  for (const { path: dir, kind } of gitDirs) {
    if (kind === "common") {
      history(dir);
      allowAgain.push(...["packed-refs", "packed-refs.lock", "packed-refs.new"].map((name) => literal(path.join(dir, name))));
      continue;
    }
    allow.push(subpath(dir));
    deny.push(matching(dir, kind === "main" ? GIT_PATTERN : LINKED_PATTERN));
    if (kind === "main") history(dir);
  }

  const always = [path.join(home, ".pi"), path.join(home, ".orbit-pi")].map(subpath);
  if (root !== null) always.push(matching(root, PI_PATTERN));
  return [
    BASE,
    `(allow file-write* ${allow.join(" ")})`,
    deny.length > 0 ? `(deny file-write* ${deny.join(" ")})` : "",
    allowAgain.length > 0 ? `(allow file-write* ${allowAgain.join(" ")})` : "",
    `(deny file-write* ${always.join(" ")})`,
  ].filter(Boolean).join("\n");
}

function shellQuote(text) {
  return `'${text.replaceAll("'", `'\\''`)}'`;
}

/**
 * A shell line that runs `command` under `profile`. `exec` keeps the process id
 * pi stops when a run is cancelled.
 */
export function wrapCommand(profile, command) {
  return `exec ${SANDBOX_EXEC} -p ${shellQuote(profile)} "\${BASH:-/bin/bash}" -c ${shellQuote(command)}`;
}

/** Follow links in the part of `file` that exists; `null` if one leads nowhere. */
function resolved(file) {
  const existing = real(file);
  if (existing !== null) return existing;
  if (fs.lstatSync(file, { throwIfNoEntry: false }) || path.dirname(file) === file) return null;
  const parent = resolved(path.dirname(file));
  return parent === null ? null : path.join(parent, path.basename(file));
}

const GIT_EDIT = /\/\.git(\/|$)/i;
const PI_EDIT = /\/\.pi(\/|$)/i;

/**
 * Whether pi's own edit tools may write `file`, an absolute path, without
 * asking. They run outside the sandbox, so this answers in its place.
 */
export function canWrite({ root }, file, { tmp, home }) {
  const target = resolved(file);
  if (target === null) return false;
  if (tmp && within(real(tmp) ?? tmp, target)) return true;
  const realHome = real(home) ?? home;
  if ([".pi", ".orbit-pi"].some((name) => within(path.join(realHome, name), target))) return false;
  if (root === null || !within(root, target)) return false;
  const inside = `/${path.relative(root, target)}`;
  return !GIT_EDIT.test(inside) && !PI_EDIT.test(inside);
}
