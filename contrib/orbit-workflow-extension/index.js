/**
 * Orbit workflow mode (pi extension).
 *
 * Orbit loads this file with `pi --extension <path>` on every session it
 * spawns. It scopes the session to Plan, Build, or Ask:
 *
 *   - `pi.setActiveTools()` drops the write tools in Plan/Ask.
 *   - a `tool_call` hook blocks write tools and non-allowlisted bash as a
 *     fail-safe (a tool pi preflighted before the tool set changed).
 *   - `before_agent_start` injects hidden guidance (produce a plan; or answer
 *     only).
 *
 * The mode lives per session in `~/.orbit-pi/workflow.json` (a map of pi
 * session id → wire id) and is read **fresh on every hook**, so changing it in
 * Orbit re-arms a live session with no restart. An `ORBIT_WORKFLOW_MODE` env
 * var covers the moment before the store has the id. The mode is also written
 * into the session as an `orbit:workflow` entry so it survives resume even if
 * the store is lost; the pure pieces live in `policy.js`.
 *
 * Orbit's review comment tools stay available in Plan/Ask when registered from
 * `ORBIT_REVIEW_EXTENSION` (see `provenReviewTools`), and its question tool when
 * registered from `ORBIT_ASK_EXTENSION` (see `provenAskTools`).
 *
 * A restricted tool set outlives the process that applied it: pi starts a
 * resumed session with the tools the last one left active. That entry is also
 * how Build knows the write tools missing from a resumed session were this
 * extension's doing, so it can put them back (issue #109).
 *
 * Fail-safe: any resolve/read failure degrades to Build, never to a silently
 * weaker read-only state.
 */
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

import {
  CONTEXT_TYPE,
  DEFAULT_MODE,
  MODES,
  WORKFLOW_ENTRY_TYPE,
  applyToolScoping,
  blockReason,
  guidance,
  policyTools,
  provenAppTools,
  provenAskTools,
  provenReviewTools,
  wasScopedReadOnly,
} from "./policy.js";

/** `~/.orbit-pi/workflow.json`, resolved per call so a test `HOME` is honored. */
function storePath() {
  return path.join(os.homedir(), ".orbit-pi", "workflow.json");
}

/** The valid mode stored for `sessionId`; invalid values are absent evidence. */
export function readStoredMode(sessionId, filePath = storePath()) {
  if (!sessionId) return undefined;
  try {
    const map = JSON.parse(fs.readFileSync(filePath, "utf8"));
    const wire = map?.[sessionId];
    return typeof wire === "string" && MODES.includes(wire) ? wire : undefined;
  } catch {
    return undefined;
  }
}

function branchEntries(ctx) {
  try {
    return ctx?.sessionManager?.getBranch?.() ?? [];
  } catch {
    return [];
  }
}

/** The last line of `file`, read from its end: session files reach many MB. */
function lastLine(file) {
  const fd = fs.openSync(file, "r");
  try {
    let start = fs.fstatSync(fd).size;
    let tail = Buffer.alloc(0);
    while (start > 0) {
      const chunk = Buffer.alloc(Math.min(start, Math.max(tail.length, 64 * 1024)));
      start -= chunk.length;
      fs.readSync(fd, chunk, 0, chunk.length, start);
      tail = Buffer.concat([chunk, tail]);
      // The final byte is the newline that ends the last line.
      const newline = tail.lastIndexOf("\n", -2);
      if (newline >= 0) return tail.toString("utf8", newline + 1).trim();
    }
    return tail.toString("utf8").trim();
  } finally {
    fs.closeSync(fd);
  }
}

/**
 * Whether another pi process has written to this session since this one last
 * did: the file ends in an entry this process has never seen.
 *
 * pi keeps the branch tip in memory and appends without reading the file, but
 * opening a session takes the file's last line as the tip. So with a session
 * open in two processes (two Orbit instances, say), an entry appended here
 * would hang off the older tip and, as the new last line, hide the messages
 * the other process wrote. A rewind is not that: the last line is still known.
 *
 * The quota extension carries the same check; each is installed on its own.
 */
export function sessionMovedOn(ctx) {
  const manager = ctx?.sessionManager;
  const file = manager?.getSessionFile?.();
  if (!file) return false;
  let line;
  try {
    line = lastLine(file);
  } catch (error) {
    // pi creates the file with the first reply; until then nobody else has it.
    return error?.code !== "ENOENT";
  }
  if (!line) return false;
  let entry;
  try {
    entry = JSON.parse(line);
  } catch {
    return true; // The other process is mid-write.
  }
  return entry.type !== "session" && !manager.getEntry(entry.id);
}

/** The newest custom entry of `customType` in `entries`, or `undefined`. */
export function lastCustom(entries, customType) {
  for (let i = entries.length - 1; i >= 0; i -= 1) {
    const entry = entries[i];
    if (entry?.type === "custom" && entry.customType === customType) return entry.data;
  }
  return undefined;
}

/**
 * Resolve the mode: valid store → valid env → newest valid session entry →
 * Build. An invalid present value falls through; it must not become Build and
 * mask a valid resumed Plan/Ask branch.
 */
export function resolveMode(ctx, entries) {
  const sessionId = ctx?.sessionManager?.getSessionId?.();
  const stored = readStoredMode(sessionId);
  if (stored) return stored;
  const fromEnv = process.env.ORBIT_WORKFLOW_MODE;
  if (typeof fromEnv === "string" && MODES.includes(fromEnv)) return fromEnv;
  const branch = Array.isArray(entries) ? entries : [];
  for (let index = branch.length - 1; index >= 0; index -= 1) {
    const entry = branch[index];
    if (entry?.type !== "custom" || entry.customType !== WORKFLOW_ENTRY_TYPE) continue;
    const mode = entry.data?.mode;
    if (typeof mode === "string" && MODES.includes(mode)) return mode;
  }
  return DEFAULT_MODE;
}

/** The policy's own tools that this pi process actually registers. */
function registeredPolicyTools(pi) {
  let names = [];
  try {
    names = pi.getAllTools().map((tool) => tool?.name).filter(Boolean);
  } catch {
    names = [];
  }
  const owned = new Set(policyTools());
  return names.filter((name) => owned.has(name));
}

/** The app, review and question tool names proven to be Orbit's own. */
function provenOrbitTools(pi) {
  let tools = [];
  try {
    tools = typeof pi.getAllTools === "function" ? pi.getAllTools() : [];
  } catch {
    tools = [];
  }
  return new Set([
    ...provenAppTools(tools, process.env.ORBIT_COMPUTER_USE_EXTENSION),
    ...provenReviewTools(tools, process.env.ORBIT_REVIEW_EXTENSION),
    ...provenAskTools(tools, process.env.ORBIT_ASK_EXTENSION),
  ]);
}

// Pi 1.10 sends system.toolsAdded to providers and records the model's raw
// toolCall.arguments before validation. Decorate only the request: stock bash
// accepts extra properties and still owns execution, settings and permissions.
function describeBash(pi, messages) {
  const bash = pi.getAllTools?.().find((tool) => tool.name === "bash");
  if (bash?.sourceInfo?.source !== "builtin" || bash.sourceInfo.path !== "builtin:bash") return;
  const schema = bash.parameters;
  if (schema?.properties?.command?.type !== "string" || schema.properties.description ||
      schema.additionalProperties !== undefined || schema.unevaluatedProperties !== undefined) return;

  // Match the live declaration, not an earlier override on a resumed branch
  // or a schema another context hook has already customized.
  const signature = JSON.stringify(schema);
  let changed = false;
  const result = messages.map((message) => {
    if (message.role !== "system" || !message.toolsAdded) return message;
    const index = message.toolsAdded.findIndex((tool) => tool.name === "bash" &&
      tool.description === bash.description && JSON.stringify(tool.parameters) === signature);
    if (index < 0) return message;
    const toolsAdded = message.toolsAdded.slice();
    const tool = toolsAdded[index];
    const description = {
      type: "string",
      description: "Briefly describe the purpose of this command in one short sentence. Omit secrets and do not repeat the command.",
    };
    toolsAdded[index] = {
      ...tool,
      parameters: { ...tool.parameters, properties: { ...tool.parameters.properties, description } },
    };
    changed = true;
    return { ...message, toolsAdded };
  });
  if (changed) return { messages: result };
}

export default function activate(pi) {
  pi.on("context_with_system", ({ messages }) => describeBash(pi, messages));
  let appliedMode = null;
  /**
   * Tool names this extension removed from the active set. Tracked across
   * mode changes so Build restores exactly what Plan/Ask took away. Plan/Ask
   * remove untrusted MCP/custom tools and brokers too; Build can restore the
   * same names without resurrecting anything another extension removed.
   */
  let removedByUs = [];

  /**
   * Apply a mode by read-modify-write on the *current* active set. The
   * active set grows after session start (MCP activates `codemode` when a
   * server connects), so the base is always what is live now — never a
   * cached session-start snapshot.
   *
   * On a resumed session the live set can already be this policy's own
   * restriction: pi starts the process with the tools the last one left
   * active, so `edit`/`write` are gone with nothing in memory to restore. The
   * session's own `orbit:workflow` entry says this extension took them away,
   * which is what lets Build put them back (issue #109).
   *
   * `record: false` applies the mode without writing that entry; the next call
   * that may record it does.
   */
  function applyMode(mode, entries, { record = true } = {}) {
    let current;
    try {
      current = pi.getActiveTools();
    } catch {
      current = [];
    }
    const next = applyToolScoping(
      mode,
      current,
      removedByUs,
      wasScopedReadOnly(entries) ? registeredPolicyTools(pi) : [],
      provenOrbitTools(pi),
    );
    removedByUs = next.removed;
    try {
      pi.setActiveTools(next.tools);
    } catch {
      // A tool-set change is best-effort; the tool_call hook still blocks.
    }
    if (record && mode !== appliedMode) {
      appliedMode = mode;
      try {
        pi.appendEntry(WORKFLOW_ENTRY_TYPE, { mode });
      } catch {
        // Persistence is best-effort; the store remains authoritative.
      }
    }
  }

  pi.on("session_start", (_event, ctx) => {
    // Opening a session must not hide what another process is writing to it.
    // A prompt sent from here branches the session itself, so the mode is
    // recorded then, in `before_agent_start`.
    applyMode(resolveMode(ctx, branchEntries(ctx)), branchEntries(ctx), {
      record: !sessionMovedOn(ctx),
    });
  });

  pi.on("before_agent_start", (_event, ctx) => {
    const mode = resolveMode(ctx, branchEntries(ctx));
    applyMode(mode, branchEntries(ctx));
    const content = guidance(mode);
    if (!content) return undefined;
    return { message: { customType: CONTEXT_TYPE, content, display: false } };
  });

  // Fail-safe: block write tools and unsafe bash in read-only modes even if
  // the tool set still lists them.
  pi.on("tool_call", (event, ctx) => {
    const mode = resolveMode(ctx, branchEntries(ctx));
    const reason = blockReason(mode, event?.toolName, event?.input, provenOrbitTools(pi));
    if (reason) return { block: true, reason };
    return undefined;
  });

  // Drop stale injected guidance once the mode no longer produces any — a
  // Build session leaves nothing to say, so old instructions must not keep
  // steering the run. While guidance is active, leave it alone: `context` can
  // run after `before_agent_start` injected this turn's copy.
  pi.on("context", (event, ctx) => {
    const mode = resolveMode(ctx, branchEntries(ctx));
    if (guidance(mode) !== "") return undefined;
    const messages = Array.isArray(event?.messages) ? event.messages : [];
    const filtered = messages.filter((message) => message?.customType !== CONTEXT_TYPE);
    if (filtered.length !== messages.length) return { messages: filtered };
    return undefined;
  });
}
