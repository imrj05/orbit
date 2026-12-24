#!/usr/bin/env node
/**
 * Behaviour tests for the Orbit fast mode extension.
 *
 * Run: node --test contrib/orbit-fast-mode-extension/index.test.mjs
 *
 * Drives the extension the way pi does, through the three hooks it registers.
 */

import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test, { beforeEach } from "node:test";

import activate from "./index.js";

const CODEX = { provider: "openai-codex", id: "gpt-6.2-sol", api: "openai-codex-responses" };
const API = { provider: "openai", id: "gpt-6.2-sol", api: "openai-responses" };

let store;
let hooks;

beforeEach(() => {
  const home = fs.mkdtempSync(path.join(os.tmpdir(), "orbit-fast-mode-"));
  fs.mkdirSync(path.join(home, ".orbit-pi"));
  process.env.HOME = home;
  process.env.USERPROFILE = home;
  store = path.join(home, ".orbit-pi", "fast-mode.json");
  hooks = {};
  activate({ on: (name, handler) => (hooks[name] = handler) });
});

function turnOn(...ids) {
  fs.writeFileSync(store, JSON.stringify(Object.fromEntries(ids.map((id) => [id, true]))));
}

function send(model, sessionId = "s1") {
  const payload = { model: model.id, input: [] };
  const ctx = { model, sessionManager: { getSessionId: () => sessionId } };
  return hooks.before_provider_request({ payload }, ctx);
}

function finish(tier, role = "assistant") {
  if (tier) hooks.provider_stream_event({ data: { response: { service_tier: tier } } });
  const cost = { input: 1, output: 2, cacheRead: 0.5, cacheWrite: 0, total: 3.5 };
  return hooks.message_end({ message: { role, usage: { output: 9, cost } } })?.message.usage;
}

test("a session that never turned it on is left alone", () => {
  assert.equal(send(CODEX), undefined);
  turnOn("another");
  assert.equal(send(CODEX), undefined);
  assert.equal(finish("default"), undefined);
});

test("the request keeps its fields and gains the tier", () => {
  turnOn("s1");
  assert.deepEqual(send(CODEX), { model: "gpt-6.2-sol", input: [], service_tier: "priority" });
  assert.equal(send(API).service_tier, "priority");
});

test("the switch applies to the next request without a restart", () => {
  turnOn("s1");
  assert.ok(send(CODEX));
  turnOn();
  assert.equal(send(CODEX), undefined);
});

test("an extra account has its provider's models", () => {
  turnOn("s1");
  assert.ok(send({ ...CODEX, provider: "openai-codex~work" }));
});

test("other providers and models without a fast rate are never touched", () => {
  turnOn("s1");
  assert.equal(send({ ...CODEX, provider: "openrouter" }), undefined);
  assert.equal(send({ ...CODEX, provider: "anthropic", id: "claude-opus-5-6" }), undefined);
  // Fast on the API, but not in the Codex table.
  assert.equal(send({ ...CODEX, id: "gpt-5.6-sol" }), undefined);
  assert.ok(send({ ...API, id: "gpt-5.6-sol" }));
  assert.equal(send({ ...CODEX, id: "toString" }), undefined);
  assert.equal(hooks.before_provider_request({ payload: {} }, {}), undefined);
});

test("an unreadable or odd store is off", () => {
  for (const body of ["{", "null", "[]", '{"s1":"true"}', '{"s1":1}', '{"s1":false}']) {
    fs.writeFileSync(store, body);
    assert.equal(send(CODEX), undefined, body);
  }
  turnOn("s1");
  assert.equal(send(CODEX, ""), undefined);
  assert.equal(send(CODEX, "constructor"), undefined);
});

test("Codex's cost is shown at the fast rate, once", () => {
  turnOn("s1");
  send(CODEX);
  assert.deepEqual(finish("default"), {
    output: 9,
    cost: { input: 2, output: 4, cacheRead: 1, cacheWrite: 0, total: 7 },
  });
  // No new fast request: the next message is not scaled.
  assert.equal(finish("default"), undefined);
  // pi has already priced a reply that names the tier.
  send(CODEX);
  assert.equal(finish("priority"), undefined);
});

test("the API's own answer is trusted, so a downgraded reply stays at standard", () => {
  turnOn("s1");
  send(API);
  assert.equal(finish("default"), undefined);
});

test("a tool result between request and reply does not use up the request", () => {
  turnOn("s1");
  send(CODEX);
  assert.equal(finish(undefined, "toolResult"), undefined);
  assert.equal(finish("default").cost.total, 7);
});
