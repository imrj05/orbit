/**
 * Orbit's provider-quota bridge (pi extension).
 *
 * Orbit loads this file with `pi --extension <path>` on every session it
 * spawns. It fetches each configured provider's account quota through pi's
 * own credential resolution and appends one normalized snapshot as a custom
 * session entry (`orbit:quota`). Custom entries never enter the model's
 * context. Orbit reads them over RPC (`get_entries`, incremental `since`
 * cursor) and renders them in the top-bar quota pill/popover and
 * Settings → Providers — with no patching of pi and no settings writes.
 *
 * The snapshot payload matches `crates/orbit-rpc/docs/quota-rpc.md`:
 *   { providers: [ { provider, kind, plan?, windows[], balances[], … } ] }
 *
 * A snapshot is appended only when it changes (ignoring fetch timestamps), so
 * a quiet account does not grow session files, and never while another process
 * has moved the session on (`sessionMovedOn`). Quota endpoints rate-limit
 * aggressively, so refreshes are event-driven (session start, turn end) plus
 * a slow idle timer.
 */
import fs from "node:fs";

import {
  configureQuotaAuth,
  configureQuotaCache,
  OLLAMA_SESSION_KEY,
  ollamaCloudKey,
  quotaAdapters,
  quotaReports,
  quotaStoredAuth,
} from "./adapters.js";

/** Custom session-entry type Orbit reads. */
export const ENTRY_TYPE = "orbit:quota";

/** Records that the branch it sits on was chosen, so it is never "repaired". */
export const BRANCH_ENTRY_TYPE = "orbit:branch";

/** Offered only for a session with hidden messages; Orbit runs it on open. */
export const SHOW_LATEST_COMMAND = "orbit-show-latest";

/** Moves the open session to the entry given as its argument. pi's RPC has no
 *  command for that, so Orbit's session tree sends this one. */
export const GO_TO_COMMAND = "orbit-go-to";

/** Idle refresh cadence. Quota windows move slowly; endpoints rate-limit. */
const REFRESH_INTERVAL_MS = 5 * 60_000;

/** Minimum gap between turn-driven refreshes. */
const TURN_REFRESH_GAP_MS = 60_000;

/** Provider ids the bridge knows how to query; anything else configured is
 *  reported as generically unsupported, matching the `quota.list` patch. */
const KNOWN_PROVIDERS = Object.keys(quotaAdapters);

/** A snapshot's stable identity: `fetchedAt` changes on every fetch. */
function fingerprint(data) {
  return JSON.stringify(data, (key, value) =>
    key === "fetchedAt" ? undefined : value,
  );
}

/** A stale activation context is expected during session switches. */
function isStaleContext(error) {
  return String(error?.message ?? error).includes("This extension ctx is stale");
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
 * The workflow extension carries the same check; each is installed on its own.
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

/** Custom entries Orbit's own extensions append beside a conversation. */
const BOOKKEEPING = new Set([ENTRY_TYPE, "orbit:workflow"]);

/**
 * The newer conversation this session's tip leaves out, or `null`: where it
 * ends (`tip`), and whether the file proves it was hidden by accident.
 *
 * Before `sessionMovedOn`, an entry appended from an older tip could take over
 * a session that another process was still writing to. That is the one case
 * where the branch holds nothing but Orbit's bookkeeping past the point where
 * it leaves the newest message. Anything else there was put there on purpose.
 *
 * Going back with `/tree` used to leave the same shape. File order tells them
 * apart when the bookkeeping started before the newest message was written: two
 * processes were writing at once. When it only came after, the file cannot say,
 * and the person has to. A move made since is recorded (`BRANCH_ENTRY_TYPE`).
 */
function hiddenTip(manager) {
  const entries = manager?.getEntries?.() ?? [];
  const newest = entries.findLast((entry) => entry.type === "message");
  if (!newest) return null;
  const branch = manager.getBranch();
  const shared = new Set(manager.getBranch(newest.id).map((entry) => entry.id));
  const own = branch.filter((entry) => !shared.has(entry.id));
  if (shared.has(branch.at(-1)?.id) || branch.some((entry) => entry.id === newest.id)) return null;
  if (!own.every((entry) => entry.type === "custom" && BOOKKEEPING.has(entry.customType))) {
    return null;
  }
  // What followed the message (a title, a model change) belongs with it.
  let tip = newest;
  const following = new Set([newest.id]);
  for (const entry of entries.slice(entries.indexOf(newest) + 1)) {
    if (!following.has(entry.parentId)) continue;
    following.add(entry.id);
    tip = entry;
  }
  // pi moves to the parent of a user message, so an unanswered prompt with
  // nothing else hidden before it cannot be brought back.
  const unanswered = tip.type === "message" && tip.message?.role === "user";
  if (unanswered && branch.some((entry) => entry.id === tip.parentId)) return null;
  return { tip: tip.id, proven: entries.indexOf(own[0]) < entries.indexOf(newest) };
}

/**
 * The most recent background snapshot. pi awaits async lifecycle handlers, so
 * `session_start`/`turn_end` must NOT await the network fetch — doing so makes
 * every `switch_session` wait out the provider round-trips (measured ~2.5s
 * before this). The fetch runs detached; Orbit picks the entry up on its
 * `get_entries` poll. Tests await this to stay deterministic.
 */
let inflight = Promise.resolve();

export function pendingSnapshot() {
  return inflight;
}

export default async function activate(pi) {
  let ctx = null;
  let timer = null;
  let lastFingerprint = "";
  let lastSnapshotAt = 0;
  let stopped = false;

  // One cache for every session process: N open sessions must not ask a
  // provider N times as often (Anthropic answers that with 429).
  configureQuotaCache(true);
  configureQuotaAuth(async (providerId) => {
    const current = ctx;
    if (!current) return null;
    try {
      return (await current.modelRegistry?.getProviderAuth?.(providerId)) ?? null;
    } catch {
      return null;
    }
  });

  /** Every provider with a credential: the adapter set plus whatever else pi
   *  has registered, filtered by pi's own "configured" test. */
  async function configuredProviders(current) {
    const registered = new Set();
    try {
      for (const id of current.modelRegistry?.getRegisteredProviderIds?.() ?? []) {
        registered.add(id);
      }
    } catch {
      // Older pi without registry enumeration: the adapter set still works.
    }
    const ids = new Set([...KNOWN_PROVIDERS, ...registered]);
    let stored = {};
    try {
      stored = (await quotaStoredAuth()) ?? {};
    } catch {
      stored = {};
    }
    const out = [];
    for (const id of ids) {
      let configured = false;
      try {
        configured = current.modelRegistry?.hasConfiguredAuth?.({ provider: id }) === true;
      } catch {
        configured = false;
      }
      if (configured || stored[id] != null) out.push(id);
    }
    // A cookie-only Ollama Cloud setup stores the session under its own
    // non-provider key: pi sees no provider credential, so `hasConfiguredAuth`
    // would otherwise exclude it and the usage would never load. One adapter
    // id is enough — prefer the third-party provider's `ollama-cloud` when it
    // is registered, else the local endpoint's `ollama`.
    if (stored[OLLAMA_SESSION_KEY] != null) {
      const hasOllama = out.some((id) => id === "ollama" || id === "ollama-cloud");
      if (!hasOllama) out.push(registered.has("ollama-cloud") ? "ollama-cloud" : "ollama");
    }
    // The two Ollama ids reach the same account, and the adapter reads a key
    // stored under the sibling id as a fallback — so keep the sibling in the
    // snapshot too, or a key saved on one card would meter nothing on the
    // other. The local placeholder is never a cloud key, and the third-party
    // id is only worth adding when pi actually registers it.
    if (ollamaCloudKey(stored["ollama-cloud"]) && !out.includes("ollama")) {
      out.push("ollama");
    }
    if (
      ollamaCloudKey(stored["ollama"]) &&
      registered.has("ollama-cloud") &&
      !out.includes("ollama-cloud")
    ) {
      out.push("ollama-cloud");
    }
    return out;
  }

  async function snapshot() {
    if (stopped || !ctx) return;
    const current = ctx;
    try {
      const ids = await configuredProviders(current);
      if (ids.length === 0) return;
      const reports = await quotaReports(ids);
      if (stopped || ctx !== current) return;
      const data = { providers: reports, source: "orbit-quota-bridge" };
      lastSnapshotAt = Date.now();
      const next = fingerprint(data);
      if (next === lastFingerprint) return;
      // Not remembered as sent, so a later refresh records it once this
      // process has written to the session again.
      if (sessionMovedOn(current)) return;
      lastFingerprint = next;
      pi.appendEntry(ENTRY_TYPE, data);
    } catch (error) {
      // Never let a quota fetch break the session. Stale activation contexts
      // are expected while switching sessions; a real failure is worth a line.
      if (!isStaleContext(error)) {
        console.error(
          "[orbit-quota] snapshot failed:",
          error instanceof Error ? error.message : String(error),
        );
      }
    }
  }

  /** pi moves the tip in memory only, and reopens a file at its last line.
   *  Writing the choice down keeps it, with or without a quota to report. */
  function recordBranch(manager) {
    if (!stopped && !sessionMovedOn({ sessionManager: manager })) {
      pi.appendEntry(BRANCH_ENTRY_TYPE, {});
    }
  }

  /** Offer Orbit a way back to messages the opened session leaves out. Only a
   *  command may move the tip, and only an affected session gets one. */
  function offerLatest(event, manager) {
    // A reload keeps the tip this process already had.
    if (event?.reason === "reload" || !hiddenTip(manager)) return;
    let done = false;
    pi.registerCommand(SHOW_LATEST_COMMAND, {
      description: "Show the latest messages of this session",
      handler: async (_args, commandCtx) => {
        if (done || !commandCtx.isIdle()) return;
        const manager = commandCtx.sessionManager;
        let hidden = hiddenTip(manager);
        if (!hidden) return;
        done = true;
        if (!hidden.proven) {
          const show = await commandCtx.ui.confirm(
            "Show the newer messages in this session?",
            "This session has newer messages than the ones shown here. They may have been hidden by mistake, or you may have gone back to this point on purpose. Nothing is deleted either way.",
          );
          // A prompt sent while the question was open has settled it.
          hidden = stopped || !commandCtx.isIdle() ? null : hiddenTip(manager);
          if (!hidden) return;
          if (!show) return recordBranch(manager);
        }
        // `session_tree` records the move, so the next open starts here too.
        await commandCtx.navigateTree(hidden.tip);
        lastFingerprint = "";
        inflight = snapshot();
      },
    });
  }

  pi.registerCommand(GO_TO_COMMAND, {
    description: "Continue this session from another message",
    handler: async (args, commandCtx) => {
      const id = args.trim();
      if (!id || !commandCtx.isIdle()) return;
      // `session_tree` records the move, so the next open starts here too.
      await commandCtx.navigateTree(id);
      lastFingerprint = "";
      inflight = snapshot();
    },
  });

  pi.on("session_start", async (event, eventCtx) => {
    ctx = eventCtx;
    stopped = false;
    // A new session always gets a fresh snapshot, even if the values match
    // the previous one: the new session file has no entry yet.
    lastFingerprint = "";
    offerLatest(event, eventCtx.sessionManager);
    if (timer) clearInterval(timer);
    timer = setInterval(() => {
      inflight = snapshot();
    }, REFRESH_INTERVAL_MS);
    timer.unref?.();
    // Detached: never make pi wait on quota before it answers the RPC that
    // opened the session. The entry lands moments later for Orbit's poll.
    inflight = snapshot();
  });

  pi.on("session_tree", async (_event, eventCtx) => recordBranch(eventCtx.sessionManager));

  pi.on("session_shutdown", async () => {
    stopped = true;
    if (timer) clearInterval(timer);
    timer = null;
    ctx = null;
  });

  pi.on("turn_end", async (_event, eventCtx) => {
    ctx = eventCtx;
    if (Date.now() - lastSnapshotAt < TURN_REFRESH_GAP_MS) return;
    // Detached for the same reason as session_start: a turn must not wait on
    // provider quota before pi processes the next command.
    inflight = snapshot();
  });

  pi.on("model_select", async (_event, eventCtx) => {
    // A model switch can make another provider relevant; keep the context
    // fresh and let the next session-start/turn-end/timer snapshot include it.
    ctx = eventCtx;
  });
}
