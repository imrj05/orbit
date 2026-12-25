#!/usr/bin/env node
/**
 * What sandboxed commands were allowed, and for how long.
 *
 * Run: node --test contrib/orbit-guard-extension/approvals.test.mjs
 */

import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test, { afterEach, beforeEach } from "node:test";

import { createApprovals, readSaved, save } from "./approvals.js";
import { LASTING_OPTIONS, OPTION_ALLOW_CHAT, OPTION_ALLOW_ONCE, OPTION_ALWAYS, OPTION_DENY } from "./policy.js";

let dir;
let file;
let asked;
let answer;

beforeEach(() => {
  dir = fs.realpathSync.native(fs.mkdtempSync(path.join(os.tmpdir(), "orbit-approvals-")));
  file = path.join(dir, "store", "sandbox-allow.json");
  asked = [];
  answer = OPTION_ALLOW_ONCE;
});

afterEach(() => fs.rmSync(dir, { recursive: true, force: true }));

const askSite = async (site) => {
  asked.push(site);
  return answer;
};

const empty = { sites: [], folders: [], damaged: false };

test("the answers come in the order the bar shows them", () => {
  assert.deepEqual(LASTING_OPTIONS, ["Allow once", "Allow for this chat", "Always allow", "Deny"]);
});

test("what is saved can be read, and only by its owner", () => {
  assert.deepEqual(readSaved(file), empty);
  assert.equal(save("sites", "a.com", file), true);
  assert.equal(save("folders", "/x/y", file), true);
  assert.equal(save("sites", "a.com", file), true);
  assert.deepEqual(readSaved(file), { sites: ["a.com"], folders: ["/x/y"], damaged: false });
  assert.equal(fs.statSync(file).mode & 0o777, 0o600);
  assert.deepEqual(fs.readdirSync(path.dirname(file)), ["sandbox-allow.json"]);
});

test("a damaged file allows nothing and is left for its owner", () => {
  fs.mkdirSync(path.dirname(file));
  for (const text of ["{broken", "[]", "null", '{"sites":"a.com"}', '{"sites":["a.com",7]}', '{"sites":["a.com"],"folders":{}}']) {
    fs.writeFileSync(file, text);
    assert.deepEqual(readSaved(file), { ...empty, damaged: true }, text);
    assert.equal(save("sites", "b.com", file), false);
    assert.equal(fs.readFileSync(file, "utf8"), text);
  }
  fs.writeFileSync(file, "{}");
  assert.deepEqual(readSaved(file), empty, "a file with nothing in it is not damaged");
});

test("each answer lasts as long as it says", async () => {
  const chat = createApprovals({ file });
  const ask = async (approvals = chat) => {
    const command = approvals.forCommand(askSite);
    const allowed = [await command.allow("a.com"), await command.allow("a.com")];
    command.end();
    assert.equal(allowed[0], allowed[1], "one command gets one answer");
    return allowed[0];
  };
  assert.equal(await ask(), true);
  assert.equal(await ask(), true);
  assert.equal(asked.length, 2, "once is for one command");
  for (const no of [OPTION_DENY, undefined, "something else"]) {
    answer = no;
    assert.equal(await ask(), false);
  }
  assert.equal(asked.length, 5, "a refusal is for one command too");
  answer = OPTION_ALLOW_CHAT;
  await ask();
  answer = OPTION_DENY;
  assert.equal(await ask(), true);
  assert.equal(asked.length, 6);
  assert.deepEqual(readSaved(file), empty);
  assert.equal(await ask(createApprovals({ file })), false, "another chat was not told");
  answer = OPTION_ALWAYS;
  await ask(createApprovals({ file }));
  answer = OPTION_DENY;
  assert.equal(await ask(createApprovals({ file })), true);
  assert.deepEqual(readSaved(file).sites, ["a.com"]);
});

test("removing a saved answer counts from the next connection", async () => {
  save("sites", "a.com", file);
  save("folders", dir, file);
  const chat = createApprovals({ file });
  const command = chat.forCommand(askSite);
  answer = OPTION_DENY;
  assert.equal(await command.allow("a.com"), true);
  assert.deepEqual(chat.folders(), [dir]);
  fs.writeFileSync(file, "{}");
  assert.equal(await command.allow("a.com"), false);
  assert.deepEqual(chat.folders(), []);
});

test("always, removed, is not kept by the chat that gave it", async () => {
  const chat = createApprovals({ file });
  answer = OPTION_ALWAYS;
  await chat.forCommand(askSite).allow("a.com");
  fs.writeFileSync(file, "{}");
  assert.equal(chat.allowed("sites", "a.com"), false);
  const command = chat.forCommand(askSite);
  await command.allow("b.com");
  fs.writeFileSync(file, "{}");
  answer = OPTION_DENY;
  assert.equal(await command.allow("b.com"), false, "nor by the command it was given to");
});

test("always counts for the chat when it cannot be saved", async () => {
  fs.mkdirSync(path.dirname(file));
  fs.writeFileSync(file, "{broken");
  const chat = createApprovals({ file });
  answer = OPTION_ALWAYS;
  assert.equal(await chat.forCommand(askSite).allow("a.com"), true);
  assert.equal(chat.allowed("sites", "a.com"), true);
});

test("many connections to one site share a question", async () => {
  const command = createApprovals({ file }).forCommand(askSite);
  const all = await Promise.all(Array.from({ length: 10 }, () => command.allow("a.com")));
  assert.ok(all.every(Boolean));
  assert.equal(asked.length, 1);
});

test("the end of a command ends its question", async () => {
  let signal;
  const command = createApprovals({ file }).forCommand((_site, given) => {
    signal = given;
    return new Promise(() => {});
  });
  const waiting = Promise.all([command.allow("a.com"), command.allow("a.com")]);
  await Promise.resolve();
  command.end();
  assert.deepEqual(await waiting, [false, false]);
  assert.ok(signal.aborted);
  assert.equal(await command.allow("b.com"), false, "nothing is asked for a command that is over");
});

test("a question that fails reads as no", async () => {
  const command = createApprovals({ file }).forCommand(async () => { throw new Error("gone"); });
  assert.equal(await command.allow("a.com"), false);
});

test("a folder answered for the chat is there for later commands", () => {
  const chat = createApprovals({ file });
  chat.remember("folders", dir, OPTION_ALLOW_ONCE);
  assert.deepEqual(chat.folders(), []);
  chat.remember("folders", dir, OPTION_ALLOW_CHAT);
  assert.deepEqual(chat.folders(), [dir]);
  assert.equal(chat.allowed("folders", dir), true);
  chat.remember("folders", path.join(dir, "gone"), OPTION_ALWAYS);
  assert.deepEqual(chat.folders(), [dir], "one that is not there cannot be opened");
  // Someone put a link where the allowed folder was.
  fs.mkdirSync(path.join(dir, "a"));
  chat.remember("folders", path.join(dir, "a"), OPTION_ALLOW_CHAT);
  fs.renameSync(path.join(dir, "a"), path.join(dir, "b"));
  fs.symlinkSync("/", path.join(dir, "a"));
  assert.deepEqual(chat.folders(), [dir]);
});

test("a subagent starts with what the chat had allowed", () => {
  const chat = createApprovals({ file });
  chat.remember("sites", "a.com", OPTION_ALLOW_CHAT);
  const child = createApprovals({ file, inherited: chat.export() });
  assert.equal(child.allowed("sites", "a.com"), true);
  assert.equal(child.allowed("sites", "b.com"), false);
  assert.equal(child.export(), chat.export(), "and hands it on");
  for (const damaged of ["", "{broken", '{"sites":"a.com"}', '{"sites":[1]}']) {
    assert.equal(createApprovals({ file, inherited: damaged }).allowed("sites", "a.com"), false, damaged);
  }
});
