#!/usr/bin/env node
/**
 * Behaviour tests for the Orbit quota bridge extension entry.
 *
 * Run: node --test contrib/orbit-quota-extension/
 *
 * Drives the extension the way pi does — `activate(pi)`, then lifecycle
 * events — with a fake `pi` object and a stubbed `fetch`, so the whole path
 * from "session starts" to "normalized entry appended" is covered offline.
 */

import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test, { beforeEach } from "node:test";

import { resetQuotaRuntime } from "./adapters.js";
import activate, { BRANCH_ENTRY_TYPE, ENTRY_TYPE, GO_TO_COMMAND, SHOW_LATEST_COMMAND, pendingSnapshot } from "./index.js";

beforeEach(() => resetQuotaRuntime());

function fakePi() {
  const handlers = new Map();
  const entries = [];
  const commands = new Map();
  return {
    entries,
    commands,
    registerCommand: (name, command) => commands.set(name, command),
    on(event, handler) {
      handlers.set(event, handler);
    },
    appendEntry(type, data) {
      entries.push({ type, data });
    },
    fire(event, ctx, payload) {
      const handler = handlers.get(event);
      assert.ok(handler, `no handler for ${event}`);
      return handler({ type: event, ...payload }, ctx);
    },
  };
}

/** A pi-like activation context exposing one configured provider. */
function fakeCtx(providerIds, registeredIds = providerIds) {
  return {
    modelRegistry: {
      getRegisteredProviderIds: () => registeredIds,
      hasConfiguredAuth: (model) => providerIds.includes(model.provider),
      getProviderAuth: async () => ({ auth: { apiKey: "test-key" } }),
    },
  };
}

/** Point `$HOME` at a temp dir containing `auth.json`, run `fn`, restore. */
async function withHome(auth, fn) {
  const dir = fs.mkdtempSync(path.join(process.env.TMPDIR || "/tmp", "orbit-bridge-"));
  fs.mkdirSync(path.join(dir, ".pi", "agent"), { recursive: true });
  fs.writeFileSync(path.join(dir, ".pi", "agent", "auth.json"), JSON.stringify(auth));
  const prev = process.env.HOME;
  process.env.HOME = dir;
  resetQuotaRuntime();
  try {
    return await fn();
  } finally {
    process.env.HOME = prev;
    resetQuotaRuntime();
    fs.rmSync(dir, { recursive: true, force: true });
  }
}

function deepseekFetch(body) {
  return async (url) => ({
    ok: true,
    status: 200,
    redirected: false,
    url,
    text: async () => JSON.stringify(body),
  });
}

test("session start appends one normalized snapshot for configured providers", async () => {
  await withHome({ deepseek: { type: "api_key", key: "test-key" } }, async () => {
    globalThis.fetch = deepseekFetch({
      is_available: true,
      balance_infos: [{ currency: "USD", total_balance: "12.50" }],
    });
    const pi = fakePi();
    await activate(pi);
    await pi.fire("session_start", fakeCtx(["deepseek"]));
    // session_start detaches the fetch; wait for the background snapshot.
    await pendingSnapshot();

    assert.equal(pi.entries.length, 1);
    const entry = pi.entries[0];
    assert.equal(entry.type, ENTRY_TYPE);
    assert.equal(entry.data.providers.length, 1);
    const report = entry.data.providers[0];
    assert.equal(report.provider, "deepseek");
    assert.equal(report.kind, "balance");
    assert.equal(report.balances[0].amount, 12.5);
    assert.ok(Number.isFinite(report.fetchedAt), "fetch time recorded");

    await pi.fire("session_shutdown");
  });
});

test("an unconfigured account appends nothing", async () => {
  await withHome({}, async () => {
    const pi = fakePi();
    await activate(pi);
    await pi.fire("session_start", fakeCtx([]));
    await pendingSnapshot();
    assert.equal(pi.entries.length, 0);
    await pi.fire("session_shutdown");
  });
});

test("a session-only Ollama Cloud setup still snapshots usage", async () => {
  await withHome(
    {
      "ollama-cloud-session": {
        type: "ollama_cloud_session",
        session: "__Secure-session=abc123",
      },
    },
    async () => {
      globalThis.fetch = async (url) => ({
        ok: true,
        status: 200,
        redirected: false,
        url,
        text: async () =>
          '<h2>Cloud Usage</h2> (Pro) <div aria-label="Session usage 30% used"></div>',
      });
      const pi = fakePi();
      await activate(pi);
      await pi.fire("session_start", fakeCtx([]));
      await pendingSnapshot();
      assert.equal(pi.entries.length, 1);
      const report = pi.entries[0].data.providers.find(
        (provider) => provider.provider === "ollama",
      );
      assert.ok(report, "the session alone configures the ollama adapter");
      assert.equal(report.windows.find((w) => w.id === "session").usedPercent, 30);
      await pi.fire("session_shutdown");
    },
  );
});

/** Both Ollama endpoints return the live meters; `sent` records the bearer. */
function ollamaFetch(sent) {
  return async (url, init) => {
    if (sent) sent.push((init && init.headers && init.headers.Authorization) || "");
    const body = String(url).includes("/api/balance")
      ? { included: { session: { remaining_percent: 90, resets_at: "2026-10-30T11:00:00Z" } } }
      : {};
    return { ok: true, status: 200, redirected: false, url, text: async () => JSON.stringify(body) };
  };
}

/** Provider ids in the single snapshot the extension appended. */
function snapshotProviders(pi) {
  assert.equal(pi.entries.length, 1);
  return pi.entries[0].data.providers.map((provider) => provider.provider).sort();
}

test("a key under ollama-cloud also snapshots the local ollama id", async () => {
  await withHome({ "ollama-cloud": { type: "api_key", key: "real-cloud-key" } }, async () => {
    globalThis.fetch = ollamaFetch();
    const pi = fakePi();
    await activate(pi);
    await pi.fire("session_start", fakeCtx(["ollama-cloud"]));
    await pendingSnapshot();
    // `ollama` is not configured in pi; the adapter's sibling-key fallback
    // still meters it, so the local card must be in the snapshot too.
    assert.deepEqual(snapshotProviders(pi), ["ollama", "ollama-cloud"]);
    for (const report of pi.entries[0].data.providers) {
      assert.equal(report.windows.find((w) => w.id === "session").usedPercent, 10);
    }
    await pi.fire("session_shutdown");
  });
});

test("a key under ollama also snapshots a registered ollama-cloud id", async () => {
  await withHome({ ollama: { type: "api_key", key: "real-cloud-key" } }, async () => {
    globalThis.fetch = ollamaFetch();
    const pi = fakePi();
    await activate(pi);
    // Registered but not separately configured: only the sibling rule adds it.
    await pi.fire("session_start", fakeCtx(["ollama"], ["ollama", "ollama-cloud"]));
    await pendingSnapshot();
    assert.deepEqual(snapshotProviders(pi), ["ollama", "ollama-cloud"]);
    await pi.fire("session_shutdown");
  });
});

test("the local placeholder key never pulls in the cloud id", async () => {
  await withHome({ ollama: { type: "api_key", key: "ollama" } }, async () => {
    const sent = [];
    globalThis.fetch = ollamaFetch(sent);
    const pi = fakePi();
    await activate(pi);
    await pi.fire("session_start", fakeCtx(["ollama"], ["ollama", "ollama-cloud"]));
    await pendingSnapshot();
    assert.deepEqual(snapshotProviders(pi), ["ollama"]);
    assert.equal(pi.entries[0].data.providers[0].kind, "unsupported");
    assert.deepEqual(sent, [], "no request carried the placeholder");
    await pi.fire("session_shutdown");
  });
});

test("a turn end inside the refresh gap does not append again", async () => {
  await withHome({ deepseek: { type: "api_key", key: "test-key" } }, async () => {
    let calls = 0;
    globalThis.fetch = async (url) => {
      calls += 1;
      return deepseekFetch({
        is_available: true,
        balance_infos: [{ currency: "USD", total_balance: "12.50" }],
      })(url);
    };
    const pi = fakePi();
    await activate(pi);
    await pi.fire("session_start", fakeCtx(["deepseek"]));
    await pendingSnapshot();
    await pi.fire("turn_end", fakeCtx(["deepseek"]));
    await pendingSnapshot();
    assert.equal(pi.entries.length, 1, "no duplicate entry");
    assert.equal(calls, 1, "no duplicate fetch inside the per-provider TTL");
    await pi.fire("session_shutdown");
  });
});

test("a stale activation context never throws out of the extension", async () => {
  await withHome({}, async () => {
    const pi = fakePi();
    await activate(pi);
    const stale = {
      get modelRegistry() {
        throw new Error("This extension ctx is stale");
      },
    };
    await pi.fire("session_start", stale);
    await pendingSnapshot();
    assert.equal(pi.entries.length, 0);
    await pi.fire("session_shutdown");
  });
});

/**
 * pi's session manager, reduced to what decides the tree: the leaf lives in
 * memory, appends go to the end of the file without reading it, and opening a
 * file makes its last line the leaf.
 */
function openSession(file) {
  const entries = fs.readFileSync(file, "utf8").trim().split("\n").map(JSON.parse)
    .filter((entry) => entry.type !== "session");
  const byId = new Map(entries.map((entry) => [entry.id, entry]));
  let leafId = entries.at(-1)?.id ?? null;
  return {
    getSessionFile: () => file,
    getEntry: (id) => byId.get(id),
    append(entry) {
      const id = `e${fs.readFileSync(file, "utf8").split("\n").length}`;
      const full = { ...entry, id, parentId: leafId };
      byId.set(id, full);
      leafId = id;
      fs.appendFileSync(file, `${JSON.stringify(full)}\n`);
      return id;
    },
    rewindTo(id) {
      leafId = id;
    },
    getEntries: () => [...byId.values()],
    getBranch(from = leafId) {
      const out = [];
      for (let entry = byId.get(from); entry; entry = byId.get(entry.parentId)) out.unshift(entry);
      return out;
    },
  };
}

const message = (role, text) => ({ type: "message", message: { role, content: text } });
const texts = (session) =>
  session.getBranch().filter((e) => e.type === "message").map((e) => e.message.content);
const quotaEntries = (session) => session.getBranch().filter((e) => e.customType === ENTRY_TYPE);

/** A session file holding a run that is still going, and a changing balance. */
async function withSharedSession(fn) {
  await withHome({ deepseek: { type: "api_key", key: "test-key" } }, async () => {
    const file = path.join(process.env.HOME, "session.jsonl");
    fs.writeFileSync(file, '{"type":"session","id":"s1"}\n');
    const first = openSession(file);
    first.append(message("user", "question"));
    let balance = 10;
    globalThis.fetch = async (url) => {
      balance += 1;
      return deepseekFetch({
        is_available: true,
        balance_infos: [{ currency: "USD", total_balance: String(balance) }],
      })(url);
    };
    const bridge = async (session) => {
      const pi = fakePi();
      pi.appendEntry = (customType, data) => session.append({ type: "custom", customType, data });
      await activate(pi);
      return { pi, ctx: { ...fakeCtx(["deepseek"]), sessionManager: session } };
    };
    await fn({ file, first, bridge });
  });
}

test("an idle refresh never hides an answer another process wrote", async (t) => {
  t.mock.timers.enable({ apis: ["setInterval", "Date"], now: Date.now() });
  await withSharedSession(async ({ file, first, bridge }) => {
    // A second process opens the session while the first is still running.
    const second = openSession(file);
    const { pi, ctx } = await bridge(second);
    await pi.fire("session_start", ctx);
    await pendingSnapshot();
    assert.equal(quotaEntries(second).length, 1);

    first.append(message("assistant", "final answer"));
    t.mock.timers.tick(5 * 60_000);
    await pendingSnapshot();

    assert.deepEqual(texts(openSession(file)), ["question", "final answer"]);

    // Once this process owns the tail again, the reading it held back lands.
    second.append(message("user", "follow-up"));
    t.mock.timers.tick(5 * 60_000);
    await pendingSnapshot();
    assert.equal(quotaEntries(second).length, 2);
    await pi.fire("session_shutdown");
  });
});

test("an answer written while the first snapshot is fetched stays on the branch", async () => {
  await withSharedSession(async ({ file, first, bridge }) => {
    const { pi, ctx } = await bridge(openSession(file));
    const answer = "long answer ✓ ".repeat(20_000);
    const fetched = globalThis.fetch;
    globalThis.fetch = async (url) => {
      first.append(message("assistant", answer));
      return fetched(url);
    };
    await pi.fire("session_start", ctx);
    await pendingSnapshot();
    // Compared by length: a failure must not print the whole answer.
    assert.deepEqual(texts(openSession(file)).map((text) => text.length), [8, answer.length]);
    await pi.fire("session_shutdown");
  });
});

test("a rewound session still records quota on its own branch", async () => {
  await withSharedSession(async ({ file, first, bridge }) => {
    const answer = first.append(message("assistant", "answer"));
    first.append(message("user", "abandoned"));
    first.rewindTo(answer);
    const { pi, ctx } = await bridge(first);
    await pi.fire("session_start", ctx);
    await pendingSnapshot();
    assert.deepEqual(texts(openSession(file)), ["question", "answer"]);
    assert.equal(quotaEntries(first).length, 1);
    await pi.fire("session_shutdown");
  });
});

test("a session pi has not written yet still records quota", async () => {
  await withSharedSession(async ({ file, bridge }) => {
    fs.rmSync(file);
    const { pi, ctx } = await bridge({
      getSessionFile: () => file,
      getEntry: () => undefined,
      append: (entry) => (ctx.appended = entry),
    });
    await pi.fire("session_start", ctx);
    await pendingSnapshot();
    assert.equal(ctx.appended?.customType, ENTRY_TYPE);
    await pi.fire("session_shutdown");
  });
});

/** Open `file` the way Orbit does: start the bridge, then run the recovery
 *  command if the bridge asked for it. Returns whether it did. */
async function openInOrbit(file, bridge, { payload = { reason: "resume" }, answer, signedOut } = {}) {
  const session = openSession(file);
  const { pi, ctx } = await bridge(session);
  if (signedOut) Object.assign(ctx, fakeCtx([]));
  await pi.fire("session_start", ctx, payload);
  await pendingSnapshot();
  const command = pi.commands.get(SHOW_LATEST_COMMAND);
  const navigated = [];
  let asked = 0;
  await command?.handler("", {
    ...ctx,
    isIdle: () => true,
    ui: {
      confirm: async () => {
        asked += 1;
        return answer;
      },
    },
    navigateTree: async (id) => {
      // pi leaves a user message for the composer and stops at its parent.
      const entry = session.getEntry(id);
      const target = entry.message?.role === "user" ? entry.parentId : id;
      navigated.push(target);
      session.rewindTo(target);
      await pi.fire("session_tree", ctx);
      return { cancelled: false };
    },
  });
  await pendingSnapshot();
  await pi.fire("session_shutdown");
  return { session, offered: Boolean(command), navigated, asked };
}

const custom = (customType) => ({ type: "custom", customType, data: {} });

test("a session an older Orbit forked shows its final answer when opened", async () => {
  await withSharedSession(async ({ file, first, bridge }) => {
    const stale = openSession(file);
    stale.append(custom("orbit:workflow"));
    first.append(message("assistant", "final answer"));
    first.append({ type: "session_info", name: "Title" });
    stale.append(custom(ENTRY_TYPE));
    assert.deepEqual(texts(openSession(file)), ["question"], "the answer starts out hidden");
    const before = fs.readFileSync(file, "utf8");

    const { session, offered, asked } = await openInOrbit(file, bridge);
    assert.ok(offered);
    assert.equal(asked, 0, "the file shows two processes were writing");
    assert.deepEqual(texts(session), ["question", "final answer"]);
    assert.ok(session.getBranch().some((entry) => entry.type === "session_info"));

    // Nothing already in the file changed, and the next open needs no repair.
    assert.ok(fs.readFileSync(file, "utf8").startsWith(before));
    const again = await openInOrbit(file, bridge);
    assert.equal(again.offered, false);
    assert.deepEqual(texts(again.session), ["question", "final answer"]);
  });
});

test("going back to an earlier answer is kept when the session is reopened", async () => {
  await withSharedSession(async ({ file, first, bridge }) => {
    const chosen = first.append(message("assistant", "chosen"));
    first.append(message("user", "left behind"));
    first.append(message("assistant", "left behind too"));
    const { pi, ctx } = await bridge(first);
    await pi.fire("session_start", ctx);
    await pendingSnapshot();
    first.rewindTo(chosen);
    await pi.fire("session_tree", ctx);
    first.append(custom(ENTRY_TYPE));
    await pi.fire("session_shutdown");

    const { session, offered } = await openInOrbit(file, bridge);
    assert.equal(offered, false);
    assert.deepEqual(texts(session), ["question", "chosen"]);
  });
});

test("a tree move never hides what another process wrote", async () => {
  await withSharedSession(async ({ file, first, bridge }) => {
    const second = openSession(file);
    const { pi, ctx } = await bridge(second);
    await pi.fire("session_start", ctx);
    await pendingSnapshot();
    first.append(message("assistant", "final answer"));
    await pi.fire("session_tree", ctx);
    assert.deepEqual(texts(openSession(file)), ["question", "final answer"]);
    await pi.fire("session_shutdown");
  });
});

test("a branch the file cannot explain is only moved when the person says so", async () => {
  for (const answer of [true, false]) {
    await withSharedSession(async ({ file, first, bridge }) => {
      // Written by an Orbit that did not record the move yet.
      const chosen = first.append(message("assistant", "earlier"));
      first.append(message("user", "next"));
      first.append(message("assistant", "later"));
      first.rewindTo(chosen);
      first.append(custom(ENTRY_TYPE));

      const expected = answer
        ? ["question", "earlier", "next", "later"]
        : ["question", "earlier"];
      const { session, asked } = await openInOrbit(file, bridge, { answer });
      assert.equal(asked, 1);
      assert.deepEqual(texts(session), expected);

      const again = await openInOrbit(file, bridge, { answer });
      assert.equal(again.offered, false, "the answer is remembered");
      assert.deepEqual(texts(again.session), expected);
    });
  }
});

test("a repair is kept when no provider is signed in", async () => {
  await withSharedSession(async ({ file, first, bridge }) => {
    const stale = openSession(file);
    stale.append(custom("orbit:workflow"));
    first.append(message("assistant", "final answer"));
    stale.append(custom(ENTRY_TYPE));
    // `withSharedSession` stores a key; this session has none.
    fs.rmSync(path.join(process.env.HOME, ".pi", "agent", "auth.json"), { force: true });

    const { session } = await openInOrbit(file, bridge, { signedOut: true });
    assert.equal(session.getBranch().at(-1).customType, BRANCH_ENTRY_TYPE);
    const again = await openInOrbit(file, bridge, { signedOut: true });
    assert.equal(again.offered, false);
    assert.deepEqual(texts(again.session), ["question", "final answer"]);
  });
});

test("recovery leaves sessions alone whose branch was chosen", async () => {
  const cases = {
    "nothing hidden": ({ first }) => first.append(message("assistant", "answer")),
    "a conversation on the newer branch": ({ first, file }) => {
      const other = openSession(file);
      first.append(message("assistant", "hidden"));
      other.append(message("assistant", "chosen"));
      first.append(message("user", "hidden again"));
      other.append(custom(ENTRY_TYPE));
    },
    "a branch summary": ({ first, file }) => {
      const other = openSession(file);
      first.append(message("assistant", "left behind"));
      other.append({ type: "branch_summary", summary: "why" });
      other.append(custom(ENTRY_TYPE));
    },
    "another extension's entry": ({ first, file }) => {
      const other = openSession(file);
      first.append(message("assistant", "left behind"));
      other.append(custom("someone:else"));
    },
    "only an unanswered prompt": ({ first, file }) => {
      const other = openSession(file);
      first.append(message("user", "unanswered"));
      other.append(custom(ENTRY_TYPE));
    },
  };
  for (const [name, arrange] of Object.entries(cases)) {
    await withSharedSession(async (shared) => {
      arrange(shared);
      const { offered } = await openInOrbit(shared.file, shared.bridge);
      assert.equal(offered, false, name);
    });
  }
});

test("an extension reload does not move the branch", async () => {
  await withSharedSession(async ({ file, first, bridge }) => {
    const stale = openSession(file);
    first.append(message("assistant", "answer"));
    stale.append(custom(ENTRY_TYPE));
    const { offered } = await openInOrbit(file, bridge, { payload: { reason: "reload" } });
    assert.equal(offered, false);
  });
});

test("recovery runs once and never during a run", async () => {
  await withSharedSession(async ({ file, first, bridge }) => {
    const stale = openSession(file);
    first.append(message("assistant", "answer"));
    stale.append(custom(ENTRY_TYPE));
    const session = openSession(file);
    const { pi, ctx } = await bridge(session);
    await pi.fire("session_start", ctx, { reason: "resume" });
    await pendingSnapshot();
    const moves = [];
    let idle = false;
    const command = pi.commands.get(SHOW_LATEST_COMMAND);
    const run = () => command.handler("", {
      ...ctx,
      isIdle: () => idle,
      ui: { confirm: async () => true },
      navigateTree: async (id) => moves.push(id),
    });
    await run();
    assert.equal(moves.length, 0);
    idle = true;
    await run();
    await run();
    assert.equal(moves.length, 1);
    await pendingSnapshot();
    await pi.fire("session_shutdown");
  });
});

test("the go-to command moves an idle session and nothing else", async () => {
  await withHome({}, async () => {
    const pi = fakePi();
    activate(pi);
    const command = pi.commands.get(GO_TO_COMMAND);
    assert.ok(command, "available before the session starts");
    const moves = [];
    let idle = true;
    const ctx = {
      ...fakeCtx([]),
      isIdle: () => idle,
      navigateTree: async (id) => {
        moves.push(id);
        return { cancelled: false };
      },
    };
    await command.handler(" entry-1 ", ctx);
    await command.handler("", ctx);
    idle = false;
    await command.handler("entry-2", ctx);
    await pendingSnapshot();
    assert.deepEqual(moves, ["entry-1"]);
  });
});
