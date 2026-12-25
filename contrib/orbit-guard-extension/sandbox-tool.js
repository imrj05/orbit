/**
 * The sandbox at work: replaces pi's `bash` with one that runs each command
 * through macOS's sandbox, and its `edit` and `write` with ones that check again
 * as they write. It tells the guard (`index.js`) what has to be asked first.
 * The rules themselves are in `sandbox.js`.
 *
 * pi loads extensions named on its command line first and the first tool of a
 * name wins, so this one stands ahead of any other extension's `bash`.
 */
import { execFile, execFileSync } from "node:child_process";
import fs, { constants } from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { createApprovals } from "./approvals.js";
import { startProxy } from "./network.js";
import { gitEnv, isPlainGit, parseGit } from "./plain-git.js";
import { LASTING_OPTIONS, formatTitle } from "./policy.js";
import {
  NO_ROOT,
  SANDBOX_EXEC,
  buildProfile,
  canWrite,
  fileProfile,
  folderRequest,
  readSandboxEnabled,
  resolveScope,
  resolved,
  wrapCommand,
  writeInSandbox,
} from "./sandbox.js";

/** What the approval bar is asked about. Kept in sync with `crate::dialog`. */
export const ASK_EXIT = "sandbox-exit";
export const ASK_UNAVAILABLE = "sandbox-unavailable";
export const ASK_EDIT = "outside-edit";
export const ASK_SITE = "sandbox-site";
export const ASK_FOLDER = "sandbox-folder";

/** Longer commands cannot be read in the approval bar, so cannot be approved. */
const MAX_COMMAND = 2000;
const MAX_REASON = 300;
const MAX_FOLDERS = 5;
/** How much of a command a question about a site shows. */
const MAX_SHOWN = 300;
/** The longest time limit pi takes; it refuses others itself. */
const MAX_TIMEOUT_MS = 2 ** 31 - 1;

/** Tells Orbit's labels when the sandbox does not work. Kept in sync with
 * `SessionExecution::apply_event`. */
const STATUS = "orbit-sandbox";

const INHERITED = Symbol.for("orbit.sandbox.inherited");

/**
 * What the parent session set `name` to, or `""`. pi loads this extension again
 * whenever the session changes, in one process, and by then the variable holds
 * this session's own value, so the first one is kept.
 */
export function inherited(name, env = process.env, memory = globalThis) {
  memory[INHERITED] ??= {};
  memory[INHERITED][name] ??= env[name] ?? "";
  return memory[INHERITED][name];
}

function startsSandbox(profile) {
  return new Promise((resolve) => {
    execFile(SANDBOX_EXEC, ["-p", profile, "/usr/bin/true"], { timeout: 5000 }, (error) => resolve(!error));
  });
}

/** Where mktemp and clang put files whatever `$TMPDIR` says. */
function darwinTemp() {
  try {
    return fs.realpathSync.native(execFileSync("/usr/bin/getconf", ["DARWIN_USER_TEMP_DIR"], { encoding: "utf8" }).trim());
  } catch {
    return fs.realpathSync.native(os.tmpdir());
  }
}

function guideline(root) {
  const where = root === null ? "$TMPDIR" : "the project and $TMPDIR";
  return `Commands run in a sandbox: they can write only to ${where}, and the user is asked when one connects to a new site. Local servers and private addresses cannot be reached. Git hooks, git config, .pi and .orbit are read-only. Plain git push, pull, fetch and commit with a configured remote need no approval when run alone, not joined with other programs, forced or with quoted text the shell has to work out. To write another folder, name it in write with a short reason; the user is asked. Cargo needs ~/.cargo/registry to download. Programs written in Go, such as go and gh, cannot check certificates here, so they need unsandboxed to use the network. If a command still fails because of this, run it again with unsandboxed: true and a short reason; the user is asked. Do not work around it.`;
}

/**
 * One line, with nothing in it that could hide or reorder the rest: the person
 * approves what they read.
 */
function oneLine(text) {
  return text.trim()
    .replace(/\r?\n|\r/g, "⏎")
    .replace(/[\t\v\f\p{Zs}]+/gu, " ")
    // The last two show nothing, or a blank as wide as a letter.
    .replace(/[\p{Cc}\p{Cf}\p{Zl}\p{Zp}\p{Default_Ignorable_Code_Point}\u2800]/gu, (char) => `\\u{${char.codePointAt(0).toString(16)}}`);
}

/**
 * A time limit that can stand still, or `null` where pi's own has to do: with
 * none, or one that it refuses.
 */
function startClock(seconds, onEnd) {
  let left = seconds * 1000;
  if (!(left > 0 && left <= MAX_TIMEOUT_MS)) return null;
  let since;
  let timer;
  let paused = 0;
  const run = () => {
    since = performance.now();
    timer = setTimeout(onEnd, left);
  };
  run();
  return {
    pause() {
      if (paused++ > 0) return;
      clearTimeout(timer);
      left -= performance.now() - since;
    },
    resume() {
      if (--paused === 0) run();
    },
    stop() {
      paused = Infinity;
      clearTimeout(timer);
    },
  };
}

/** What a command finds the proxy and a place for downloads by. */
function commandEnv(env, tmp, port) {
  const own = {
    TMPDIR: tmp,
    TMP: tmp,
    TEMP: tmp,
    GOCACHE: path.join(tmp, "go-build"),
    npm_config_cache: path.join(tmp, "npm"),
    PIP_CACHE_DIR: path.join(tmp, "pip"),
    // pip asks macOS about certificates, which cannot be reached; this is its own list.
    PIP_USE_DEPRECATED: "legacy-certs",
    BUN_INSTALL_CACHE_DIR: path.join(tmp, "bun"),
    BUN_TMPDIR: tmp,
  };
  if (port !== null) {
    const url = `http://127.0.0.1:${port}`;
    Object.assign(own, { HTTP_PROXY: url, HTTPS_PROXY: url, http_proxy: url, https_proxy: url, NODE_USE_ENV_PROXY: "1" });
  }
  // Programs differ in which spelling they prefer, so none of the user's stays.
  // Node crashes when told to read certificates from the keychain, which is shut.
  const replaced = new Set([...Object.keys(own), "no_proxy", "all_proxy", "node_use_system_ca"].map((name) => name.toLowerCase()));
  return { ...Object.fromEntries(Object.entries(env).filter(([name]) => !replaced.has(name.toLowerCase()))), ...own };
}

/** Where pi would write `file` (its `resolveToCwd`), or `null`. */
function editTarget(file, cwd, home) {
  try {
    if (file === "~") return home;
    if (file.startsWith("~/")) return path.join(home, file.slice(2));
    return path.resolve(cwd, file.startsWith("file://") ? fileURLToPath(file) : file);
  } catch {
    return null;
  }
}

/**
 * One session's sandbox. `verdict` answers for one tool call: `null` when the
 * sandbox has nothing to say, `{ block }` with the reason, or `{ ask, detail,
 * allows }`, with `options` when the answers are not just once and no. `plain`
 * beside any of these is what to approve instead, unasked, where the access mode
 * would not ask about the command itself.
 */
export function createSandbox(pi, {
  platform = process.platform,
  loadPi = () => import("@earendil-works/pi-coding-agent"),
  probe = startsSandbox,
  parentRoot = inherited("ORBIT_SANDBOX_ROOT"),
  parentAllow = inherited("ORBIT_SANDBOX_ALLOW"),
  ask = async () => undefined,
  proxy = startProxy,
  write = writeInSandbox,
} = {}) {
  const home = process.env.HOME || os.homedir();
  const supported = platform === "darwin";
  const approved = new Map();
  let scope = { root: null, gitDirs: [] };
  let cwd = "";
  let tmp = null;
  let userTemp = null;
  let approvals = createApprovals({ inherited: parentAllow });
  let registered = false;
  let broken = false;

  const isOn = () => supported && readSandboxEnabled();

  /**
   * The folders allowed beside the scope. One saved in another project may hold
   * this one, or have become part of what is protected.
   */
  const folders = (once = []) => [...new Set([...approvals.folders(), ...once])]
    .filter((folder) => folderRequest(folder, scope, { cwd, home, tmp }).path === folder);

  /** Fix what may be written before any command has run. */
  function start(ctx) {
    if (!supported) return undefined;
    cwd = ctx.cwd;
    scope = resolveScope(cwd, { home, parentRoot, agentDir: process.env.PI_CODING_AGENT_DIR });
    // Subagents get this process's environment.
    process.env.ORBIT_SANDBOX_ROOT = scope.root ?? NO_ROOT;
    const hand = (text) => { process.env.ORBIT_SANDBOX_ALLOW = text; };
    approvals = createApprovals({ inherited: parentAllow, onChange: hand });
    hand(approvals.export());
    return prepare(ctx);
  }

  /** Bring the sandbox up if it is on and not up yet. */
  async function prepare(ctx) {
    if (!isOn() || (registered && !broken)) return;
    if (!pi.getActiveTools().includes("bash")) return;
    try {
      userTemp ??= darwinTemp();
      tmp ??= fs.mkdtempSync(path.join(userTemp, "orbit-sandbox-"));
      if (!registered) {
        const sdk = await loadPi();
        registerBash(sdk);
        registerEdits(sdk);
        registered = true;
      }
      broken = !(await probe(buildProfile(scope, { tmp, userTemp })));
    } catch {
      broken = true;
    }
    if (ctx?.hasUI) ctx.ui.setStatus?.(STATUS, broken ? "unavailable" : undefined);
  }

  /**
   * pi writes some time after the guard has answered, and a command may be
   * running meanwhile, so its edit tools ask again as they write, and the write
   * itself happens in the sandbox. Those not in use now, as in Plan, are replaced
   * as well: they may be switched on later, and pi leaves them off until then.
   */
  function registerEdits(sdk) {
    const makers = { edit: sdk.createEditToolDefinition, write: sdk.createWriteToolDefinition };
    const active = pi.getActiveTools();
    const known = (pi.getAllTools() ?? []).filter((tool) => tool.sourceInfo);
    const others = known.filter((tool) => tool.sourceInfo.source !== "builtin");
    for (const [name, make] of Object.entries(makers)) {
      if (!active.includes(name) && !known.some((tool) => tool.name === name)) continue;
      if (others.some((tool) => tool.name === name)) continue;
      const plain = make(cwd);
      pi.registerTool({
        ...plain,
        execute: async (id, ...rest) => {
          const allowed = approved.get(id);
          approved.delete(id);
          const tool = isOn() ? make(cwd, { operations: checkedFiles(allowed) }) : plain;
          return tool.execute(id, ...rest);
        },
      });
    }
  }

  /** File access that stays inside, or at the one file the user allowed. */
  function checkedFiles(allowed) {
    const { readFile, access } = fs.promises;
    const check = (file, ok) => {
      const target = resolved(file);
      if (target === null || !(ok(target) || canWrite(scope, target, { tmp, folders: folders() }))) {
        throw new Error("Blocked: this file is outside the sandbox, or changed place after it was checked.");
      }
      return target;
    };
    const inside = async (target, content) => {
      if (broken) {
        // Nothing runs confined then, so nothing can move the folders meanwhile.
        if (content === undefined) await fs.promises.mkdir(target, { recursive: true });
        else await fs.promises.writeFile(target, content);
        return;
      }
      // The one file the user allowed, or what any command may write.
      const own = allowed !== undefined && (target === allowed || allowed.startsWith(`${target}/`));
      await write(own ? fileProfile(allowed) : buildProfile(scope, { tmp, userTemp, folders: folders() }), target, content);
    };
    return {
      access: (file) => access(file, constants.R_OK | constants.W_OK),
      readFile: (file) => readFile(file),
      mkdir: async (dir) => {
        if (fs.existsSync(dir)) return;
        await inside(check(dir, (target) => allowed?.startsWith(`${target}/`)));
      },
      writeFile: async (file, content) => inside(check(file, (found) => found === allowed), content),
    };
  }

  /**
   * Run `command` in the sandbox, asking `ctx`'s person about each new site.
   * `shown` is the command as the agent wrote it.
   */
  async function runConfined(run, { shown, ctx, once, shell }, command, dir, { onData, signal, timeout, env, ...options }) {
    const blocked = new Map();
    const over = new AbortController();
    const clock = startClock(timeout, () => over.abort());
    const sites = approvals.forCommand(async (site, withdrawn) => {
      const title = formatTitle(ASK_SITE, `${site} — ${oneLine(shown).slice(0, MAX_SHOWN)}`);
      clock?.pause();
      try {
        return await ask(ctx, title, LASTING_OPTIONS, withdrawn);
      } finally {
        clock?.resume();
      }
    });
    let way = null;
    try {
      way = await proxy({ allow: sites.allow, onBlocked: (site, local) => blocked.set(site, local) });
    } catch {
      // No proxy, no network: less than the person allowed, never more.
    }
    try {
      const port = way?.port ?? null;
      const profile = buildProfile(scope, { tmp, userTemp, port, folders: folders(once) });
      return await run(wrapCommand(profile, command, shell), dir, {
        ...options,
        onData,
        signal: AbortSignal.any([over.signal, ...(signal ? [signal] : [])]),
        timeout: clock ? undefined : timeout,
        env: commandEnv(env ?? process.env, tmp, port),
      });
    } catch (error) {
      if (over.signal.aborted && !signal?.aborted) throw new Error(`timeout:${timeout}`);
      throw error;
    } finally {
      clock?.stop();
      sites.end();
      way?.close();
      const notes = [...blocked].map(([site, local]) => {
        const why = local ? ", which is on this Mac or its network" : "";
        const who = local || ctx?.hasUI ? "" : ". The user can only be asked by the main agent's own commands.";
        return `[Orbit's sandbox blocked: ${site}${why}${who}]\n`;
      });
      if (notes.length > 0) onData(Buffer.from(`\n${notes.join("")}`));
    }
  }

  function registerBash(sdk) {
    const { shellPath, shellCommandPrefix: commandPrefix } = pi.getSettings?.() ?? {};
    const local = sdk.createLocalBashOperations({ shellPath });
    const outside = sdk.createBashToolDefinition(cwd, { shellPath, commandPrefix });
    const plainGit = sdk.createBashToolDefinition(cwd, {
      commandPrefix,
      operations: {
        exec: (command, dir, options) => local.exec(command, dir, { ...options, env: gitEnv(options?.env ?? process.env) }),
      },
    });
    // The line that starts the sandbox is written for bash, not for any shell.
    const starter = sdk.createLocalBashOperations();
    const inside = (call) => sdk.createBashToolDefinition(cwd, {
      commandPrefix,
      operations: { exec: (...run) => runConfined(starter.exec, { ...call, shell: shellPath }, ...run) },
    });
    pi.registerTool({
      ...outside,
      promptGuidelines: [...(outside.promptGuidelines ?? []), guideline(scope.root)],
      parameters: {
        ...outside.parameters,
        properties: {
          ...outside.parameters.properties,
          write: { type: "array", items: { type: "string" }, description: "Folders outside the project this command has to write. The user is asked first." },
          unsandboxed: { type: "boolean", description: "Run outside the sandbox. The user is asked first." },
          reason: { type: "string", description: "With write or unsandboxed: why, in one short sentence the user reads." },
        },
      },
      execute: async (id, { command, timeout, unsandboxed }, signal, onUpdate, ctx) => {
        const params = { command, timeout };
        const allowed = approved.get(id);
        approved.delete(id);
        if (!isOn()) return outside.execute(id, params, signal, onUpdate, ctx);
        if (allowed?.git !== undefined && allowed.git === command) {
          return plainGit.execute(id, params, signal, onUpdate, ctx);
        }
        if (!broken && unsandboxed !== true) {
          // Folders were asked for beside a command the user read.
          if (allowed?.folders && allowed.command !== command) {
            throw new Error("Blocked: this is not the command the user allowed to write there.");
          }
          return inside({ shown: command, ctx, once: allowed?.folders }).execute(id, params, signal, onUpdate, ctx);
        }
        // The guard asked about one command. Another extension may have changed
        // it since, or this call may never have been asked about.
        if (allowed !== command) {
          throw new Error("Blocked: this is not the command the user allowed outside the sandbox.");
        }
        return outside.execute(id, params, signal, onUpdate, ctx);
      },
    });
  }

  /** What to ask, or refuse, about the folders a command names. */
  function folderVerdict({ command, write, reason }) {
    if (!Array.isArray(write) || write.length > MAX_FOLDERS) return { block: "Blocked: write is a list of at most five folders." };
    const wanted = new Set();
    for (const text of write) {
      const { path: folder, block } = folderRequest(text, scope, { cwd, home, tmp });
      if (block) return { block: `Blocked: ${oneLine(String(text)).slice(0, MAX_REASON)} ${block}.` };
      if (folder && !canWrite(scope, folder, { tmp, folders: folders() })) wanted.add(folder);
    }
    if (wanted.size === 0) return null;
    if (typeof reason !== "string" || !reason.trim()) return { block: 'Blocked: say in "reason" why this has to write there.' };
    const list = [...wanted];
    return {
      ask: ASK_FOLDER,
      detail: `${list.map(oneLine).join(", ")} — ${oneLine(command)} — ${oneLine(reason).slice(0, MAX_REASON)}`,
      allows: { command, folders: list },
      options: LASTING_OPTIONS,
    };
  }

  function commandVerdict(input) {
    if (!registered && !broken) return { block: "Blocked: the sandbox was just turned on. It starts with the next message." };
    const { command, unsandboxed, write } = input;
    const question = commandQuestion(input);
    // Git that needs no network works inside, unless it signs with a key.
    const leaves = registered && (broken || unsandboxed === true || parseGit(command)?.network);
    if (!leaves || (write !== undefined && write !== null) || !isPlainGit(command, cwd)) return question;
    return { ...question, plain: { git: command } };
  }

  function commandQuestion({ command, unsandboxed, reason, write }) {
    const confined = !broken && unsandboxed !== true;
    if (confined && (write === undefined || write === null)) return null;
    const text = String(command ?? "");
    if (text.length > MAX_COMMAND) {
      return { block: "Blocked: this command is too long for the user to review. Put it in a script in the project and run that." };
    }
    if (confined) return folderVerdict({ command: text, write, reason });
    if (broken) return { ask: ASK_UNAVAILABLE, detail: oneLine(text), allows: command };
    if (typeof reason !== "string" || !reason.trim()) {
      return { block: 'Blocked: say in "reason" why this has to run outside the sandbox.' };
    }
    return { ask: ASK_EXIT, detail: `${oneLine(text)} — ${oneLine(reason).slice(0, MAX_REASON)}`, allows: command };
  }

  function editVerdict(tool, input) {
    const file = [input.path, input.file_path, input.filename].find((value) => typeof value === "string" && value !== "");
    if (file === undefined) return null;
    const target = editTarget(file, cwd, home);
    if (target !== null && canWrite(scope, target, { tmp, folders: folders() })) {
      // pi's edit also tries other spellings of a name it cannot find, and one
      // of those could be a link out of the project.
      if (tool !== "edit" || fs.existsSync(target)) return null;
      return { block: `Blocked: ${oneLine(file)} was not found. Use the file's exact name.` };
    }
    const place = target === null ? null : resolved(target);
    if (place === null) return { block: `Blocked: ${oneLine(file)} is a link that leads nowhere.` };
    const detail = place === target ? oneLine(file) : `${oneLine(file)} → ${oneLine(place)}`;
    return { ask: ASK_EDIT, detail, allows: place };
  }

  return {
    start,
    prepare,
    verdict(tool, kind, input) {
      if (!isOn()) return null;
      if (tool === "bash") return commandVerdict(input ?? {});
      return kind === "edit" ? editVerdict(tool, input ?? {}) : null;
    },
    /** The user allowed this one command, file or folder; `answer` says how long. */
    approve(id, allows, answer) {
      for (const folder of allows?.folders ?? []) approvals.remember("folders", folder, answer);
      approved.set(id, allows);
    },
    stop() {
      if (tmp !== null) fs.rmSync(tmp, { recursive: true, force: true });
      tmp = null;
      registered = false;
      approved.clear();
    },
  };
}
