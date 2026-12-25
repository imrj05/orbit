/**
 * The sandbox for the agent's commands: what one may touch, written as a macOS
 * Seatbelt profile. `index.js` runs each command through it and asks before one
 * leaves it.
 *
 * A command may read files, but write only to the session's folder and its
 * temporary one, and any the person allowed. It reaches no network but one port
 * on this Mac, where `network.js` asks about each site. What would run later
 * *outside* the sandbox stays read-only: git's hooks and config, `.pi`,
 * `.orbit`, and Orbit's and pi's own settings wherever they are kept.
 *
 * Design and known limits: docs/superpowers/specs/2026-12-25-sandboxing-design.md
 */
import { execFileSync, spawn } from "node:child_process";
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
 * without it delegating would be a way out, and so would a folder whose name
 * or place protects it in the parent. `agentDir` is
 * `PI_CODING_AGENT_DIR`, for a pi whose settings are not in `~/.pi`.
 */
export function resolveScope(cwd, { home, parentRoot = "", agentDir = "" }) {
  const settings = settingsOf(home, agentDir);
  const none = { root: null, gitDirs: [], locked: [], submodules: [], settings };
  const root = real(cwd);
  const realHome = real(home) ?? home;
  if (root === null || within(root, realHome) || parentRoot === NO_ROOT) return none;
  // As the parent resolved it: by now a link may stand in its place.
  if (parentRoot && (!within(parentRoot, root) || isProtected(root.slice(parentRoot.length)))) return none;
  const gitDirs = gitDirsOf(root);
  const whole = [path.join(root, ".git"), ...gitDirs.filter((dir) => dir.kind === "main").map((dir) => dir.path)];
  const submodules = whole.flatMap(submodulesOf);
  const repositories = new Set([root, parentRoot, ...submodules.map(worktreeOf)].filter(Boolean));
  const locked = [...[...repositories].flatMap((dir) => gitFilesIn(dir, home)), ...setupScripts(root, home), ...settings];
  if (parentRoot && locked.some((file) => within(file, root))) return none;
  return {
    root,
    gitDirs,
    // Those outside the folder count as well: the person may allow where they are.
    locked: [...new Set(locked)].filter((file) =>
      !within(file, root) && !(within(root, file) && GIT_EDIT.test(file.slice(root.length)))),
    submodules,
    settings,
  };
}

/** `file` as settings name one: from the home folder, or from `dir`. */
function expanded(file, dir, home) {
  return file === "~" || file.startsWith("~/") ? path.join(home, file.slice(1)) : path.resolve(dir, file);
}

/**
 * `file` and every place its links lead through, whether or not anything is
 * there: who can put a file at the end of a link has written the link's file.
 */
function trail(file) {
  const found = [file];
  for (let at = file; found.length < 40;) {
    const parent = real(path.dirname(at));
    if (parent !== null) at = path.join(parent, path.basename(at));
    found.push(at);
    try {
      at = path.resolve(path.dirname(at), fs.readlinkSync(at));
    } catch {
      break;
    }
    found.push(at);
  }
  const end = real(file);
  if (end !== null) found.push(end);
  return [...new Set(found)];
}

/**
 * Orbit's and pi's settings, which decide what runs outside the sandbox and
 * whether there is one. Dotfile managers keep them, or single files of them,
 * elsewhere and leave links, so the places those lead to count as well.
 */
function settingsOf(home, agentDir) {
  const own = [path.join(home, ".pi"), path.join(home, ".orbit-pi")];
  const agents = [path.join(home, ".pi", "agent")];
  if (agentDir) agents.push(expanded(agentDir, home, home));
  const found = [...own, ...agents].flatMap(trail);
  for (const dir of [...own, ...agents, ...agents.map((agent) => path.join(agent, "extensions"))]) {
    let entries = [];
    try {
      entries = fs.readdirSync(dir, { withFileTypes: true });
    } catch {
      // Not there, so nothing in it leads anywhere.
    }
    for (const entry of entries) {
      // Text for the model, not something that runs.
      if (["skills", "prompts", "themes"].includes(entry.name)) continue;
      if (entry.isSymbolicLink()) found.push(...trail(path.join(dir, entry.name)));
    }
  }
  return [...new Set(found)];
}

/**
 * The script Orbit itself runs in a new worktree, where a setting names one. The
 * repository it belongs to may begin above `root`.
 */
function setupScripts(root, home) {
  const named = (file) => {
    try {
      const script = JSON.parse(fs.readFileSync(file, "utf8"))?.setup_script;
      return typeof script === "string" ? script.trim() : "";
    } catch {
      return "";
    }
  };
  const general = named(path.join(home, ".orbit-pi", "worktrees.json"));
  const found = [];
  for (let dir = root; ; dir = path.dirname(dir)) {
    for (const script of [named(path.join(dir, ".orbit", "worktree.json")), general]) {
      if (script) found.push(...trail(expanded(script, dir, home)));
    }
    if (dir === path.dirname(dir)) return found;
  }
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
  return Boolean(name) && dir !== above && within(above, dir) && worktreeOf(data) === dir;
}

/** Where the files of the submodule with the git folder `data` are, or `null`. */
function worktreeOf(data) {
  try {
    const worktree = execFileSync("git", ["config", "--file", path.join(data, "config"), "core.worktree"], { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"], timeout: 5000 });
    return real(path.resolve(data, worktree.trimEnd()));
  } catch {
    return null;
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
 * A file that is only named counts too: whoever writes it first decides what
 * git does next.
 */
function gitFilesIn(root, home) {
  const git = (...args) => execFileSync("git", args, { cwd: root, encoding: "utf8", stdio: ["ignore", "pipe", "ignore"], timeout: 5000 });
  let top;
  let entries;
  try {
    top = git("rev-parse", "--show-toplevel").trimEnd();
    entries = git("config", "--list", "--show-origin", "-z").split("\0");
  } catch {
    return [];
  }
  const found = new Set();
  const read = (list) => {
    for (let ix = 0; ix + 1 < list.length; ix += 2) {
      const origin = list[ix].startsWith("file:") ? path.resolve(top, list[ix].slice("file:".length)) : null;
      if (origin) found.add(origin);
      const [key, value] = list[ix + 1].split(/\n(.*)/s);
      if (!value) continue;
      if (key === "core.hookspath") {
        const hooks = expanded(value, top, home);
        // husky's own folder only calls the scripts beside it.
        found.add(path.basename(hooks) === "_" ? path.dirname(hooks) : hooks);
      }
      if (!origin || !/^include(if\..*)?\.path$/is.test(key)) continue;
      // Git lists what it read, which leaves out files that are missing or
      // whose condition does not hold now.
      const file = expanded(value, path.dirname(real(origin) ?? origin), home);
      if (found.has(file)) continue;
      found.add(file);
      try {
        read(git("config", "--file", file, "--list", "--show-origin", "-z").split("\0"));
      } catch {
        // Not there yet, or not a config file.
      }
    }
  };
  read(entries);
  return [...found].flatMap(trail);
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

/** All of any `.git`. Nothing says which of it is safe in a folder of others. */
const GIT_WHOLE = `/${anyCase(".git")}(/.*)?$`;

/** Project settings, extensions, MCP servers and scripts that pi or Orbit runs. */
const PI_PATTERN = `/(${anyCase(".pi")}|${anyCase(".orbit")})(/.*)?$`;

/**
 * The folders of submodules and linked worktrees. macOS checks a folder that is
 * moved by its own name, not by what it holds, so none may come or go.
 */
const GIT_FOLDERS = "/(modules|worktrees)(/.*)?$";

/** Where git keeps branches and history: a branch may be called `feat/hooks`. */
const GIT_DATA = ["objects", "refs", "logs"];

/**
 * A `.git` among a repository's history, which git never puts there. It could be
 * moved into the project whole, with hooks and config of its own.
 */
const GIT_NESTED = `/${anyCase(".git")}/(.*/)?(${GIT_DATA.join("|")})/(.*/)?${anyCase(".git")}(/.*)?$`;

/** Folders git itself makes and removes as it works. */
const GIT_STATE = [...GIT_DATA, "rebase-merge", "rebase-apply", "sequencer"];

// ── the profile ─────────────────────────────────────────────────────────

/**
 * Services a build or a script needs. What is left out matters more: opening
 * apps, Apple events, the clipboard, launchd and the keychain all reach a
 * process outside the sandbox. So does trustd, which checks certificates: it
 * downloads from whatever address a certificate names, so anyone who can make
 * one can send a request anywhere. Go programs cannot check any without it.
 */
const SERVICES = [
  "com.apple.system.opendirectoryd.libinfo",
  "com.apple.system.logger",
  "com.apple.logd",
  "com.apple.system.notification_center",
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
export function buildProfile({ root, gitDirs, locked, submodules, settings }, { tmp, userTemp, port = null, folders = [] }) {
  const allow = [subpath(tmp), ...generatedNames(userTemp), ...folders.map(subpath)];
  // A folder prepared anywhere could be moved into the project whole, so the
  // protected names are refused in the temporary folders too.
  const places = [tmp, userTemp];
  const deny = places.map((dir) => matching(dir, GIT_PATTERN));
  const allowAgain = [];
  const always = [];
  const history = (dir) => {
    allowAgain.push(...GIT_DATA.map((name) => subpath(path.join(dir, name))));
    // A bare repository's own path has no `.git` to tell the two apart by.
    always.push(matching(dir, /\/\.git(\/|$)/i.test(dir) ? GIT_NESTED : GIT_WHOLE), matching(dir, PI_PATTERN));
  };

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
  always.push(...[...settings, ...locked].map(subpath));
  always.push(...folders.flatMap((dir) => [literal(dir), matching(dir, GIT_WHOLE)]));
  always.push(...places.map((dir) => matching(dir, PI_PATTERN)));
  // The folders the rules are about must stay where they are, and so must
  // those on the way to a locked file.
  always.push(literal(tmp), ...gitDirs.map((dir) => literal(dir.path)));
  if (root !== null) always.push(literal(root));
  for (const place of [root, ...folders]) {
    for (const file of [...locked, ...settings]) {
      if (place === null || file === place || !within(place, file)) continue;
      for (let dir = path.dirname(file); dir !== place; dir = path.dirname(dir)) always.push(literal(dir));
    }
  }
  const gitData = [...gitDirs.map((dir) => dir.path), ...(root === null ? [] : [path.join(root, ".git")])];
  const state = [...submodules, ...gitData]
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
    `(deny file-write* ${[...new Set(always)].join(" ")})`,
    fixed.length > 0 ? `(deny file-write-create file-write-unlink ${fixed.join(" ")})` : "",
    port === null ? "" : `(allow network-outbound (remote ip "localhost:${port}"))`,
  ].filter(Boolean).join("\n");
}

/** The profile for writing `file`, and making the folders it is in, alone. */
export function fileProfile(file) {
  const places = [file];
  for (let dir = path.dirname(file); dir !== path.dirname(dir); dir = path.dirname(dir)) places.push(dir);
  return `${BASE}\n(allow file-write* ${places.map(literal).join(" ")})`;
}

/**
 * Make the folder `file`, or with `content` write that file, under `profile`.
 * pi's own process may write anywhere, and a path that was checked can lead
 * elsewhere a moment later. macOS checks the real place as it is opened.
 */
export function writeInSandbox(profile, file, content) {
  const [program, ...args] = content === undefined
    ? ["/bin/mkdir", "-p", "--", file]
    : ["/bin/sh", "-c", 'exec /bin/cat > "$1"', "sh", file];
  return new Promise((resolve, reject) => {
    const child = spawn(SANDBOX_EXEC, ["-p", profile, program, ...args], { cwd: "/", env: {}, stdio: ["pipe", "ignore", "pipe"] });
    let problem = "";
    child.stderr.setEncoding("utf8").on("data", (text) => { problem += text; });
    child.once("error", reject);
    child.once("close", (code) => {
      if (code === 0) resolve();
      else if (/Operation not permitted/.test(problem)) reject(new Error("Blocked: this file is outside the sandbox, or changed place after it was checked."));
      else reject(new Error(problem.trim() || `Could not write ${file}`));
    });
    // It may end before it has read everything; its exit code says why.
    child.stdin.on("error", () => {});
    child.stdin.end(content);
  });
}

function shellQuote(text) {
  return `'${text.replaceAll("'", `'\\''`)}'`;
}

/**
 * A line for bash that runs `command` under `profile`, in `shell` where the
 * person set one. `exec` keeps the process id pi stops when a run is cancelled.
 */
export function wrapCommand(profile, command, shell) {
  const program = shell ? shellQuote(shell) : '"${BASH:-/bin/bash}"';
  return `exec ${SANDBOX_EXEC} -p ${shellQuote(profile)} ${program} -c ${shellQuote(command)}`;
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
const PI_EDIT = /\/\.(pi|orbit)(\/|$)/i;

/** Whether `inside`, a path from an allowed folder on, has a protected name. */
function isProtected(inside) {
  return GIT_EDIT.test(inside) || PI_EDIT.test(inside);
}

/**
 * Whether pi's own edit tools may write `file`, an absolute path, without
 * asking. They run outside the sandbox, so this answers in its place.
 */
export function canWrite({ root, locked, settings }, file, { tmp, folders = [] }) {
  const target = resolved(file);
  if (target === null) return false;
  if (settings.some((entry) => within(entry, target))) return false;
  // Both were resolved before any command ran. Resolving them again would
  // follow a link a command has put in their place.
  const place = [tmp, root, ...folders].find((dir) => dir && within(dir, target));
  if (!place || locked.some((entry) => within(entry, target))) return false;
  return !isProtected(target.slice(place.length));
}

/**
 * A folder a command asks to write, as `{ path }`, its real place; or
 * `{ inside }` if commands may write there already; or `{ block }`, how to end
 * the sentence that begins with its name.
 */
export function folderRequest(text, scope, { cwd, home, tmp }) {
  if (typeof text !== "string" || !text.trim()) return { block: "is not a folder" };
  const folder = real(expanded(text, cwd, home));
  if (folder === null || !fs.statSync(folder, { throwIfNoEntry: false })?.isDirectory()) return { block: "is not a folder that exists" };
  const { root, gitDirs, locked, settings } = scope;
  if (isProtected(folder) || settings.some((entry) => within(entry, folder))) {
    return { block: "holds files that run outside the sandbox, so it stays read-only" };
  }
  if (canWrite(scope, folder, { tmp })) return { inside: true };
  if ([real(home) ?? home, tmp, root, ...gitDirs.map((dir) => dir.path), ...settings].some((dir) => dir && within(folder, dir))
    || gitDirs.some((dir) => within(dir.path, folder)) || locked.some((entry) => within(entry, folder))) {
    return { block: "holds too much to allow: name a folder inside it" };
  }
  return { path: folder };
}
