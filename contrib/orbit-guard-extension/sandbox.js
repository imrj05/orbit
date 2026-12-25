/**
 * The sandbox for the agent's commands: what one may touch, written as a macOS
 * Seatbelt profile. `index.js` runs each command through it and asks before one
 * leaves it.
 *
 * A command may read files, but write only to the session's folder and its
 * temporary one, and any the person allowed. It reaches no network but one port
 * on this Mac, where `network.js` asks about each site. What would run later
 * *outside* the sandbox stays read-only: git's hooks and config, and `.pi`.
 *
 * Design and known limits: docs/superpowers/specs/2026-12-25-sandboxing-design.md
 */
import { execFileSync } from "node:child_process";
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
  const none = { root: null, gitDirs: [], locked: [], submodules: [] };
  const root = real(cwd);
  const realHome = real(home) ?? home;
  if (root === null || within(root, realHome) || parentRoot === NO_ROOT) return none;
  // As the parent resolved it: by now a link may stand in its place.
  if (parentRoot && !within(parentRoot, root)) return none;
  const gitDirs = gitDirsOf(root);
  const whole = [path.join(root, ".git"), ...gitDirs.filter((dir) => dir.kind === "main").map((dir) => dir.path)];
  return { root, gitDirs, locked: gitFilesIn(root), submodules: whole.flatMap(submodulesOf) };
}

/** Git data outside `root`: `main` whole, `linked` whole, `common` in part. */
function gitDirsOf(root) {
  for (let dir = root; ; dir = path.dirname(dir)) {
    const entry = path.join(dir, ".git");
    const stat = fs.lstatSync(entry, { throwIfNoEntry: false });
    if (stat?.isDirectory()) return dir === root ? [] : [{ path: entry, kind: "main" }];
    if (stat?.isFile()) return pointedAt(entry);
    if (stat || dir === path.dirname(dir)) return [];
  }
}

/**
 * The folders behind the `.git` file of a linked worktree or a submodule.
 * Anyone who made the project wrote that file, so it is believed only when
 * git's side names it back and lies where git puts it.
 */
function pointedAt(entry) {
  const pointer = /^gitdir: (.+)$/.exec(readLine(entry))?.[1];
  const linked = pointer && real(path.resolve(path.dirname(entry), pointer));
  if (!linked) return [];
  if (isSubmodule(linked, path.dirname(entry))) return [{ path: linked, kind: "main" }];
  const back = readLine(path.join(linked, "gitdir"));
  if (!back || real(path.resolve(linked, back)) !== real(entry)) return [];
  const shared = readLine(path.join(linked, "commondir"));
  const common = shared && real(path.resolve(linked, shared));
  if (!common || path.dirname(linked) !== path.join(common, "worktrees")) return [];
  return [{ path: linked, kind: "linked" }, { path: common, kind: "common" }];
}

/** Whether `data` is where the repository around `dir` keeps submodule `dir`. */
function isSubmodule(data, dir) {
  const [above, name] = data.split("/.git/modules/");
  if (!name || dir === above || !within(above, dir)) return false;
  try {
    const worktree = execFileSync("git", ["config", "--file", path.join(data, "config"), "core.worktree"], { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"], timeout: 5000 });
    return real(path.resolve(data, worktree.trimEnd())) === dir;
  } catch {
    return false;
  }
}

/**
 * The data folders of the submodules in the git folder `dir`, theirs included.
 * Read from the disk: a submodule's name may hold slashes, or be `refs`.
 */
function submodulesOf(dir) {
  const found = [];
  const visit = (at) => {
    let entries;
    try {
      entries = fs.readdirSync(at, { withFileTypes: true });
    } catch {
      return;
    }
    if (entries.some((entry) => entry.name === "HEAD")) {
      found.push(at, ...submodulesOf(at));
      return;
    }
    for (const entry of entries) if (entry.isDirectory()) visit(path.join(at, entry.name));
  };
  visit(path.join(dir, "modules"));
  return found;
}

/**
 * Git's hooks and config files that the project keeps among its own files, as
 * husky does with `core.hooksPath`. Git runs or obeys them wherever they are.
 */
function gitFilesIn(root) {
  const git = (...args) => execFileSync("git", args, { cwd: root, encoding: "utf8", stdio: ["ignore", "pipe", "ignore"], timeout: 5000 });
  let top;
  let entries;
  try {
    top = git("rev-parse", "--show-toplevel").trimEnd();
    entries = git("config", "--list", "--show-origin", "-z").split("\0");
  } catch {
    return [];
  }
  const found = [];
  for (let ix = 0; ix + 1 < entries.length; ix += 2) {
    if (entries[ix].startsWith("file:")) found.push(path.resolve(top, entries[ix].slice("file:".length)));
    const [key, value] = entries[ix + 1].split(/\n(.*)/s);
    if (key !== "core.hookspath" || !value) continue;
    const hooks = path.resolve(top, value);
    // husky's own folder only calls the scripts beside it.
    found.push(path.basename(hooks) === "_" ? path.dirname(hooks) : hooks);
  }
  const both = found.flatMap((file) => [file, real(file) ?? file]);
  return [...new Set(both)].filter((file) => file !== root && within(root, file) && !GIT_EDIT.test(file.slice(root.length)));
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
/** All of any `.git`. Nothing says which of it is safe in a folder of others. */
const GIT_WHOLE = `/${anyCase(".git")}(/.*)?$`;
const PI_PATTERN = `/${anyCase(".pi")}(/.*)?$`;

/**
 * The folders of submodules and linked worktrees. macOS checks a folder that is
 * moved by its own name, not by what it holds, so none may come or go.
 */
const GIT_FOLDERS = "/(modules|worktrees)(/.*)?$";

/** Where git keeps branches and history: a branch may be called `feat/hooks`. */
const GIT_DATA = ["objects", "refs", "logs"];

/** Folders git itself makes and removes as it works. */
const GIT_STATE = [...GIT_DATA, "rebase-merge", "rebase-apply", "sequencer"];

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
(allow file-write* (literal "/dev/null") (literal "/dev/zero") (literal "/dev/tty") (literal "/dev/dtracehelper") (subpath "/dev/fd") (literal "/dev/ptmx") (require-all (regex #"^/dev/ttys[0-9]+$") (extension "com.apple.sandbox.pty")))`;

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
export function buildProfile({ root, gitDirs, locked, submodules }, { tmp, userTemp, home, port = null, folders = [] }) {
  const allow = [subpath(tmp), ...generatedNames(userTemp), ...folders.map(subpath)];
  // A folder prepared anywhere could be moved into the project whole, so the
  // protected names are refused in the temporary folders too.
  const places = [tmp, userTemp];
  const deny = places.map((dir) => matching(dir, GIT_PATTERN));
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
  submodules.forEach(history);

  if (root !== null) places.push(root);
  places.push(...folders);
  const always = [path.join(home, ".pi"), path.join(home, ".orbit-pi"), ...locked].map(subpath);
  always.push(...folders.flatMap((dir) => [literal(dir), matching(dir, GIT_WHOLE)]));
  always.push(...places.map((dir) => matching(dir, PI_PATTERN)));
  // The folders the rules are about must stay where they are, and so must
  // those on the way to a locked file.
  always.push(literal(tmp), ...gitDirs.map((dir) => literal(dir.path)));
  if (root !== null) always.push(literal(root));
  for (const file of locked) {
    for (let dir = path.dirname(file); dir !== root; dir = path.dirname(dir)) always.push(literal(dir));
  }
  const gitData = [...gitDirs.map((dir) => dir.path), ...(root === null ? [] : [path.join(root, ".git")])];
  const state = [...submodules, ...gitDirs.map((dir) => dir.path)]
    .flatMap((dir) => GIT_STATE.map((name) => subpath(path.join(dir, name))));
  const free = state.length > 0 ? ` (require-not (require-any ${state.join(" ")}))` : "";
  const fixed = gitData.flatMap((dir) => [
    `(require-all (vnode-type DIRECTORY) ${subpath(dir)} (regex #"${GIT_FOLDERS}")${free})`,
    // Git outside the sandbox would write through a link to anywhere.
    `(require-all (vnode-type SYMLINK) ${subpath(dir)})`,
  ]);
  return [
    BASE,
    `(allow file-write* ${allow.join(" ")})`,
    `(deny file-write* ${deny.join(" ")})`,
    allowAgain.length > 0 ? `(allow file-write* ${allowAgain.join(" ")})` : "",
    `(deny file-write* ${always.join(" ")})`,
    fixed.length > 0 ? `(deny file-write-create file-write-unlink ${fixed.join(" ")})` : "",
    port === null ? "" : `(allow network-outbound (remote ip "localhost:${port}"))`,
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
export function resolved(file) {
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
export function canWrite({ root, locked = [] }, file, { tmp, home, folders = [] }) {
  const target = resolved(file);
  if (target === null) return false;
  const realHome = real(home) ?? home;
  if ([".pi", ".orbit-pi"].some((name) => within(path.join(realHome, name), target))) return false;
  // Both were resolved before any command ran. Resolving them again would
  // follow a link a command has put in their place.
  const place = [tmp, root, ...folders].find((dir) => dir && within(dir, target));
  if (!place || locked.some((entry) => within(entry, target))) return false;
  const inside = target.slice(place.length);
  return !GIT_EDIT.test(inside) && !PI_EDIT.test(inside);
}

/**
 * A folder a command asks to write, as `{ path }`, its real place; or
 * `{ inside }` if commands may write there already; or `{ block }`, how to end
 * the sentence that begins with its name.
 */
export function folderRequest(text, scope, { cwd, home, tmp }) {
  if (typeof text !== "string" || !text.trim()) return { block: "is not a folder" };
  const expanded = text === "~" || text.startsWith("~/") ? path.join(home, text.slice(1)) : text;
  const folder = real(path.resolve(cwd, expanded));
  if (folder === null || !fs.statSync(folder, { throwIfNoEntry: false })?.isDirectory()) return { block: "is not a folder that exists" };
  const realHome = real(home) ?? home;
  if (GIT_EDIT.test(folder) || PI_EDIT.test(folder) || [".pi", ".orbit-pi"].some((name) => within(path.join(realHome, name), folder))) {
    return { block: "holds files that run outside the sandbox, so it stays read-only" };
  }
  if (canWrite(scope, folder, { tmp, home })) return { inside: true };
  const { root, gitDirs, locked = [] } = scope;
  if ([realHome, tmp, root, ...gitDirs.map((dir) => dir.path)].some((dir) => dir && within(folder, dir))
    || gitDirs.some((dir) => within(dir.path, folder)) || locked.some((entry) => within(entry, folder))) {
    return { block: "holds too much to allow: name a folder inside it" };
  }
  return { path: folder };
}
