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

import {
  NO_ROOT,
  SANDBOX_EXEC,
  buildProfile,
  canWrite,
  readSandboxEnabled,
  resolveScope,
  resolved,
  wrapCommand,
} from "./sandbox.js";

/** What the approval bar is asked about. Kept in sync with `crate::dialog`. */
export const ASK_EXIT = "sandbox-exit";
export const ASK_UNAVAILABLE = "sandbox-unavailable";
export const ASK_EDIT = "outside-edit";

/** Longer commands cannot be read in the approval bar, so cannot be approved. */
const MAX_COMMAND = 2000;
const MAX_REASON = 300;

/** Tells Orbit's labels when the sandbox does not work. Kept in sync with
 * `SessionExecution::apply_event`. */
const STATUS = "orbit-sandbox";

const INHERITED = Symbol.for("orbit.sandbox.inherited-root");

/**
 * The folder the parent session was held to, or `""`. pi loads this extension
 * again whenever the session changes, in one process, and by then the variable
 * holds this session's own folder, so the first value is kept.
 */
export function inheritedRoot(env = process.env, memory = globalThis) {
  memory[INHERITED] ??= env.ORBIT_SANDBOX_ROOT ?? "";
  return memory[INHERITED];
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
  return `Commands run in a sandbox: they can write only to ${where}, and have no network. Git hooks, git config and .pi are read-only. If a command fails because of this, run it again with unsandboxed: true and a short reason; the user is asked. Do not work around it.`;
}

/**
 * One line, with nothing in it that could hide or reorder the rest: the person
 * approves what they read.
 */
function oneLine(text) {
  return text.trim()
    .replace(/\r?\n|\r/g, "⏎")
    .replace(/[\t\v\f ]+/g, " ")
    .replace(/[\p{Cc}\p{Cf}\p{Zl}\p{Zp}]/gu, (char) => `\\u{${char.codePointAt(0).toString(16)}}`);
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
 * sandbox has nothing to say, `{ block }` with the reason, or `{ ask, detail, allows }`.
 */
export function createSandbox(pi, {
  platform = process.platform,
  loadPi = () => import("@earendil-works/pi-coding-agent"),
  probe = startsSandbox,
  parentRoot = inheritedRoot(),
} = {}) {
  const home = process.env.HOME || os.homedir();
  const supported = platform === "darwin";
  const approved = new Map();
  let scope = { root: null, gitDirs: [] };
  let cwd = "";
  let tmp = null;
  let profile = null;
  let registered = false;
  let broken = false;

  const isOn = () => supported && readSandboxEnabled();

  /** Fix what may be written before any command has run. */
  function start(ctx) {
    if (!supported) return undefined;
    cwd = ctx.cwd;
    scope = resolveScope(cwd, { home, parentRoot });
    // Subagents get this process's environment.
    process.env.ORBIT_SANDBOX_ROOT = scope.root ?? NO_ROOT;
    return prepare(ctx);
  }

  /** Bring the sandbox up if it is on and not up yet. */
  async function prepare(ctx) {
    if (!isOn() || (registered && !broken)) return;
    if (!pi.getActiveTools().includes("bash")) return;
    try {
      const userTemp = darwinTemp();
      tmp ??= fs.mkdtempSync(path.join(userTemp, "orbit-sandbox-"));
      profile = buildProfile(scope, { tmp, userTemp, home });
      if (!registered) {
        const sdk = await loadPi();
        registerBash(sdk);
        registerEdits(sdk);
        registered = true;
      }
      broken = !(await probe(profile));
    } catch {
      broken = true;
    }
    if (ctx?.hasUI) ctx.ui.setStatus?.(STATUS, broken ? "unavailable" : undefined);
  }

  /**
   * pi writes some time after the guard has answered, and a command may be
   * running meanwhile, so its edit tools ask again as they write. The moment
   * between that and the write itself remains.
   */
  function registerEdits(sdk) {
    const makers = { edit: sdk.createEditToolDefinition, write: sdk.createWriteToolDefinition };
    const active = pi.getActiveTools();
    const others = (pi.getAllTools() ?? []).filter((tool) => tool.sourceInfo && tool.sourceInfo.source !== "builtin");
    for (const [name, make] of Object.entries(makers)) {
      if (!active.includes(name) || others.some((tool) => tool.name === name)) continue;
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
    const { open, mkdir, readFile, access } = fs.promises;
    const check = (file, ok) => {
      const target = resolved(file);
      if (target === null || !(ok(target) || canWrite(scope, target, { tmp, home }))) {
        throw new Error("Blocked: this file is outside the sandbox, or changed place after it was checked.");
      }
      return target;
    };
    return {
      access: (file) => access(file, constants.R_OK | constants.W_OK),
      readFile: (file) => readFile(file),
      mkdir: async (dir) => {
        if (fs.existsSync(dir)) return;
        await mkdir(check(dir, (target) => allowed?.startsWith(`${target}/`)), { recursive: true });
      },
      writeFile: async (file, content) => {
        const target = check(file, (found) => found === allowed);
        const { O_WRONLY, O_CREAT, O_TRUNC, O_NOFOLLOW } = constants;
        const handle = await open(target, O_WRONLY | O_CREAT | O_TRUNC | O_NOFOLLOW, 0o666);
        try {
          await handle.writeFile(content, "utf8");
        } finally {
          await handle.close();
        }
      },
    };
  }

  function registerBash(sdk) {
    const { shellPath, shellCommandPrefix: commandPrefix } = pi.getSettings?.() ?? {};
    const local = sdk.createLocalBashOperations({ shellPath });
    const outside = sdk.createBashToolDefinition(cwd, { shellPath, commandPrefix });
    const inside = sdk.createBashToolDefinition(cwd, {
      commandPrefix,
      operations: {
        exec: (command, dir, options) => local.exec(wrapCommand(profile, command), dir, {
          ...options,
          env: { ...(options.env ?? process.env), TMPDIR: tmp, TMP: tmp, TEMP: tmp, GOCACHE: path.join(tmp, "go-build") },
        }),
      },
    });
    pi.registerTool({
      ...outside,
      promptGuidelines: [...(outside.promptGuidelines ?? []), guideline(scope.root)],
      parameters: {
        ...outside.parameters,
        properties: {
          ...outside.parameters.properties,
          unsandboxed: { type: "boolean", description: "Run outside the sandbox. The user is asked first." },
          reason: { type: "string", description: "With unsandboxed: why, in one short sentence the user reads." },
        },
      },
      execute: async (id, { command, timeout, unsandboxed }, signal, onUpdate, ctx) => {
        const params = { command, timeout };
        const allowed = approved.get(id);
        approved.delete(id);
        if (!isOn()) return outside.execute(id, params, signal, onUpdate, ctx);
        if (!broken && unsandboxed !== true) return inside.execute(id, params, signal, onUpdate, ctx);
        // The guard asked about one command. Another extension may have changed
        // it since, or this call may never have been asked about.
        if (allowed !== command) {
          throw new Error("Blocked: this is not the command the user allowed outside the sandbox.");
        }
        return outside.execute(id, params, signal, onUpdate, ctx);
      },
    });
  }

  function commandVerdict({ command, unsandboxed, reason }) {
    if (!registered && !broken) return { block: "Blocked: the sandbox was just turned on. It starts with the next message." };
    if (!broken && unsandboxed !== true) return null;
    const text = String(command ?? "");
    if (text.length > MAX_COMMAND) {
      return { block: "Blocked: this command is too long for the user to review. Put it in a script in the project and run that." };
    }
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
    if (target !== null && canWrite(scope, target, { tmp, home })) {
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
    /** The user allowed this one command, or file, outside the sandbox once. */
    approve(id, allows) {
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
