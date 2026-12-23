import assert from "node:assert/strict";
import { test } from "node:test";

import {
  aliasProvider,
  customAccountConfig,
  parseAccounts,
  parseCustomProviders,
} from "./aliases.js";

test("parseAccounts keeps well-formed aliases only", () => {
  const text = JSON.stringify({
    version: 2,
    profiles: {
      "account-a": { provider: "openai-codex", label: " Work ", alias: "openai-codex~work" },
      "account-b": { provider: "openai-codex", label: "Dup", alias: "openai-codex~work" },
      "account-c": { provider: "anthropic", label: "Wrong", alias: "openai-codex~x" },
      "account-d": { provider: "anthropic", label: "Bad", alias: "anthropic~../x" },
      "account-e": { provider: "anthropic", label: "   ", alias: "anthropic~blank" },
      "account-f": { provider: "anthropic", label: "Old" },
    },
  });
  assert.deepEqual(parseAccounts(text), [
    { provider: "openai-codex", label: "Work", alias: "openai-codex~work" },
  ]);
  assert.deepEqual(parseAccounts("not json"), []);
  assert.deepEqual(parseAccounts("{}"), []);
});

test("aliasProvider renames models and streams them as the base", () => {
  const seen = [];
  const base = {
    id: "p",
    name: "Provider",
    auth: { oauth: {} },
    getModels: () => [{ id: "m", provider: "p" }],
    stream: (model) => seen.push(["stream", model.provider]),
    streamSimple: (model) => seen.push(["simple", model.provider]),
    filterModels: (models) => models.filter((m) => m.provider === "p"),
  };
  const alias = aliasProvider(base, { provider: "p", label: "Work", alias: "p~work" });
  assert.equal(alias.id, "p~work");
  assert.equal(alias.name, "Provider · Work");
  assert.equal(alias.auth, base.auth);
  assert.deepEqual(alias.getModels(), [{ id: "m", provider: "p~work" }]);
  assert.deepEqual(alias.filterModels(alias.getModels()), [{ id: "m", provider: "p~work" }]);
  alias.stream({ id: "m", provider: "p~work" });
  alias.streamSimple({ id: "m", provider: "p~work" });
  assert.deepEqual(seen, [["stream", "p"], ["simple", "p"]]);
  assert.equal(alias.refreshModels, undefined);
  assert.equal(alias.getAllModels, undefined);
});

test("parseAccounts accepts the ids models.json allows", () => {
  const text = JSON.stringify({
    profiles: { a: { provider: "My/LLM.v2", label: "Work", alias: "My/LLM.v2~work" } },
  });
  assert.equal(parseAccounts(text)[0].alias, "My/LLM.v2~work");
});

test("parseCustomProviders reads what pi reads", () => {
  const text = `\uFEFF{
    // my gateway
    "providers": { "gw": { "baseUrl": "https://x.example/v1", }, "bad": 1, },
  }`;
  assert.deepEqual([...parseCustomProviders(text)], [["gw", { baseUrl: "https://x.example/v1" }]]);
  assert.equal(parseCustomProviders("nope").size, 0);
  assert.equal(parseCustomProviders("{}").size, 0);
});

test("customAccountConfig copies the provider but never its key", () => {
  const config = {
    baseUrl: "https://x.example/v1",
    api: "openai-completions",
    apiKey: "default-secret",
    authHeader: true,
    headers: { "x-team": "a" },
    models: [{ id: "m", headers: { "x-model": "1", "x-both": "entry" } }, { id: "n" }],
    modelOverrides: { m: { headers: { "x-both": "override" } } },
  };
  const composed = {
    name: "Gateway",
    getModels: () => [
      { id: "m", provider: "gw", contextWindow: 128000 },
      { id: "n", provider: "gw", contextWindow: 9 },
    ],
  };
  const result = customAccountConfig(config, composed, { label: "Work", alias: "gw~work" });
  assert.equal(result.name, "Gateway · Work");
  assert.equal(result.authHeader, true);
  assert.deepEqual(result.headers, { "x-team": "a" });
  assert.deepEqual(result.models, [
    { id: "m", contextWindow: 128000, headers: { "x-model": "1", "x-both": "override" } },
    { id: "n", contextWindow: 9 },
  ]);
  assert.equal("apiKey" in result, false);
  assert.equal(JSON.stringify(result).includes("default-secret"), false);
});
