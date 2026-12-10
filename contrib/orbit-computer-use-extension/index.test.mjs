import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { pathToFileURL } from "node:url";
import { after, test } from "node:test";

const suiteDir = realpathSync(mkdtempSync(join(tmpdir(), "orbit-computer-use-")));
after(() => rmSync(suiteDir, { recursive: true, force: true }));
async function copyExtension(contents) {
  const resources = join(contents, "Resources");
  mkdirSync(resources, { recursive: true });
  for (const name of ["index.js", "relay.js", "package.json", "SKILL.md"]) {
    copyFileSync(new URL(name, import.meta.url), join(resources, name));
  }
  return (await import(pathToFileURL(join(resources, "index.js")).href)).default;
}
const nested = join("Helpers", "Orbit Computer Use.app", "Contents");
const contents = join(suiteDir, "Moved #1", "Orbit Pi Alpha.app", "Contents", nested);
const helper = join(contents, "MacOS", "orbit-computer-use");
const packaged = await copyExtension(contents);
const disabledMessage = "Computer use is off. Enable it in Settings → Permissions.";
const jpeg = Buffer.from([0xff, 0xd8, 0x88, 0xff, 0xd9]); // opaque fixture, no screen access
function fixture({ output = Buffer.from(""), run, env = {}, platform = "darwin", activate = packaged } = {}) {
  const home = mkdtempSync(join(suiteDir, "home-"));
  mkdirSync(join(home, ".orbit-pi"));
  const policy = join(home, ".orbit-pi", "computer-use-permissions.json");
  writeFileSync(policy, JSON.stringify({ enabled: true, blocked: [] }));
  let tool;
  const events = {}, launches = [], prompts = [];
  activate({ registerTool(value) { tool = value; }, on(k, fn) { events[k] = fn; } }, {
    env, platform, home,
    run(...args) {
      launches.push(args);
      if (run) return run(...args);
      args.at(-1)(null, output);
    },
  });
  events.session_start?.();
  const ctx = { hasUI: true, ui: { confirm(...args) { prompts.push(args); return true; } } };
  const call = (params, signal) => tool.execute("id", params, signal, undefined, ctx);
  return { tool, call, events, launches, prompts, ctx, policy };
}

test("only local macOS main sessions register a sequential model-only tool", () => {
  const { tool, events } = fixture();
  assert.equal(tool.name, "computer_use");
  assert.equal(tool.exposure, "model-only");
  assert.equal(tool.executionMode, "sequential");
  assert.deepEqual(Object.keys(tool.parameters.properties), ["op"]);
  assert.equal(tool.parameters.additionalProperties, false);
  assert.equal(events.resources_discover, undefined);
  for (const options of [{ platform: "linux" }, { env: { ORBIT_SUBAGENT_DEPTH: "1" } }, { env: { SSH_CONNECTION: "host" } }]) {
    assert.equal(fixture(options).tool, undefined);
  }
});

test("fresh consent on each snapshot, returning the raw JPEG as an image only", async () => {
  const f = fixture({ output: jpeg });
  for (let n = 1; n <= 2; n++) {
    const response = await f.call({ op: "snapshot" });
    assert.deepEqual(response.content, [{ type: "image", mimeType: "image/jpeg", data: jpeg.toString("base64") }]);
    assert.equal(f.prompts.length, n);
    assert.match(f.prompts[n - 1][1], /pi session.*model provider/);
    const [bin, argv, options] = f.launches[n - 1];
    assert.equal(bin, helper);
    assert.deepEqual(argv, ["snapshot"]);
    assert.equal(options.shell, false);
    assert.ok(options.timeout > 0 && options.maxBuffer > 0);
  }
});

test("record returns only a path, buttons only labels, press no native output", async () => {
  for (const [op, output, text] of [
    ["record", "/tmp/local movie.mov\n", "/tmp/local movie.mov"],
    ["buttons", "Save\nCancel\n", "Save\nCancel"],
    ["press", "private button label", "Pressed the button you selected."],
  ]) {
    const f = fixture({ output: Buffer.from(output) });
    assert.deepEqual((await f.call({ op })).content, [{ type: "text", text }]);
    assert.deepEqual(f.launches[0][1], [op]);
    if (op === "buttons" || op === "record") assert.match(f.prompts[0][1], /pi session.*model provider/);
    assert.ok(f.launches[0][2].timeout > 0 && f.launches[0][2].timeout <= 180_000);
  }
  for (const [op, output] of [["snapshot", "not jpeg"], ["record", "relative.mov"], ["record", "/ok.mov\nextra"]]) {
    await assert.rejects(fixture({ output: Buffer.from(output) }).call({ op }), /did not return/);
  }
});

test("no fallback launch for invalid arguments, missing helper, absent UI, or refusal", async () => {
  const f = fixture();
  for (const params of [{}, { op: "toString" }, { op: "enable" }, { op: "snapshot", enabled: true }, { op: "press", button: "OK" }, { op: "snapshot", helper: "/tmp/alt" }]) {
    await assert.rejects(f.call(params), /only/);
  }
  f.ctx.hasUI = false;
  await assert.rejects(f.call({ op: "buttons" }), /interactive/);
  f.ctx.hasUI = true;
  f.ctx.ui = {};
  await assert.rejects(f.call({ op: "buttons" }), /interactive/);
  for (const answer of [false, undefined, "yes"]) {
    f.ctx.ui.confirm = () => answer;
    await assert.rejects(f.call({ op: "press" }), /cancelled/);
  }
  assert.equal(f.launches.length, 0);
  for (const code of ["ENOENT", "EACCES"]) {
    const missing = fixture({ run: (...args) => args.at(-1)({ code }) });
    await assert.rejects(missing.call({ op: "snapshot" }), /Repair or update Orbit/);
    assert.equal(missing.launches.length, 1);
  }
});

test("standalone and lookalike layouts never prompt or launch, even with the old helper env", async () => {
  for (const dir of ["Applications/Orbit Computer Use.app/Contents", "NotHelpers/Orbit Computer Use.app/Contents", "Helpers/Other.app/Contents"]) {
    const activate = await copyExtension(join(suiteDir, dir));
    const f = fixture({ activate, env: { ORBIT_COMPUTER_USE_HELPER: "/Applications/Orbit Computer Use.app/Contents/MacOS/orbit-computer-use" } });
    await assert.rejects(f.call({ op: "press" }), /Repair or update Orbit/);
    assert.equal(f.prompts.length, 0);
    assert.equal(f.launches.length, 0);
  }
});

test("Cargo OUT_DIR layout runs only the adjacent fake helper, ignoring helper env", { skip: process.platform === "win32" }, async () => {
  const contents = join(suiteDir, "build", "out", nested);
  const activate = await copyExtension(contents);
  const bin = join(contents, "MacOS", "orbit-computer-use");
  mkdirSync(dirname(bin));
  writeFileSync(bin, '#!/bin/sh\nprintf "fixture %s\\n" "$1"\n', { mode: 0o755 });
  const f = fixture({ activate, env: { ORBIT_COMPUTER_USE_HELPER: "/tmp/other" }, run: execFile });
  assert.deepEqual((await f.call({ op: "buttons" })).content, [{ type: "text", text: "fixture buttons" }]);
  assert.equal(f.launches[0][0], bin);
});

test("missing, disabled and legacy policies cannot prompt or launch any operation", async () => {
  const f = fixture();
  rmSync(f.policy);
  for (const policy of [undefined, { enabled: false, blocked: [] }, { blocked: ["press"] }]) {
    if (policy) writeFileSync(f.policy, JSON.stringify(policy));
    for (const op of ["snapshot", "record", "buttons", "press"]) {
      await assert.rejects(f.call({ op }), { message: disabledMessage });
    }
  }
  assert.equal(f.prompts.length, 0);
  assert.equal(f.launches.length, 0);
});

test("a block is specific to its operation and precedes consent", async () => {
  const f = fixture({ output: jpeg });
  for (const op of ["snapshot", "buttons", "press", "record"]) {
    writeFileSync(f.policy, JSON.stringify({ enabled: true, blocked: [op] }));
    await assert.rejects(f.call({ op }), { message: `Computer use: ${op} is blocked.` });
  }
  assert.equal(f.prompts.length, 0);
  assert.equal(f.launches.length, 0);
  await f.call({ op: "snapshot" }); // only record is blocked now
  assert.equal(f.prompts.length, 1);
  assert.equal(f.launches.length, 1);
});

test("v2 policy keeps legacy ops working", async () => {
  const f = fixture({ output: jpeg });
  writeFileSync(f.policy, '{"version":2,"enabled":true,"blocked":["press"],"autonomous":["app"]}');
  await f.call({ op: "snapshot" });
  await assert.rejects(f.call({ op: "press" }), { message: "Computer use: press is blocked." });
  for (const raw of ['{"version":2,"enabled":true,"blocked":[],"autonomous":["x"]}', '{"version":1,"enabled":true,"blocked":[]}',
    '{"version":2,"enabled":true,"blocked":[],"autonomous":"app"}']) {
    writeFileSync(f.policy, raw);
    await assert.rejects(f.call({ op: "snapshot" }), { message: "Cannot verify computer-use permissions." });
  }
});

test("malformed or unreadable policy never prompts or launches", async () => {
  const f = fixture();
  const invalid = { message: "Cannot verify computer-use permissions." };
  for (const raw of ["{private", "null", "[]", "{}", '{"blocked":"press"}', '{"blocked":[1]}', '{"blocked":["future"]}', '{"blocked":["press"],"blocked":[]}', '{"blocked":[],"extra":1}',
    '{"enabled":true}', '{"enabled":"true","blocked":[]}', '{"enabled":null,"blocked":[]}',
    '{"enabled":false,"enabled":true,"blocked":[]}', '{"enabled":true,"blocked":["press"],"blocked":[]}', ' '.repeat(4097)]) {
    writeFileSync(f.policy, raw);
    await assert.rejects(f.call({ op: "press" }), invalid);
  }
  rmSync(f.policy);
  mkdirSync(f.policy); // deterministic read failure even under root
  await assert.rejects(f.call({ op: "press" }), invalid);
  assert.equal(f.prompts.length, 0);
  assert.equal(f.launches.length, 0);
});

test("a policy change during approval prevents launch; during capture it withholds output", async () => {
  for (const phase of ["approval", "capture"]) {
    for (const [change, message] of [
      [path => writeFileSync(path, '{"enabled":false,"blocked":[]}'), disabledMessage],
      [path => rmSync(path), disabledMessage],
      [path => writeFileSync(path, '{"enabled":true,"blocked":["buttons"]}'), "Computer use: buttons is blocked."],
      [path => writeFileSync(path, "private invalid JSON"), "Cannot verify computer-use permissions."],
      [path => { rmSync(path); mkdirSync(path); }, "Cannot verify computer-use permissions."],
    ]) {
      const started = Promise.withResolvers(), release = Promise.withResolvers();
      const f = fixture({ run(...args) { started.resolve(args.at(-1)); } });
      if (phase === "approval") f.ctx.ui.confirm = () => { started.resolve(); return release.promise; };
      const call = f.call({ op: "buttons" });
      const callback = await started.promise;
      change(f.policy);
      if (phase === "approval") release.resolve(true);
      else callback(null, Buffer.from("private labels"));
      await assert.rejects(call, { message });
      assert.equal(f.launches.length, phase === "approval" ? 0 : 1);
    }
  }
});

test("an aborted call or replaced session cannot reuse a late confirmation", async () => {
  for (const stop of ["abort", "session_shutdown", "session_start"]) {
    const f = fixture(), controller = new AbortController();
    const pending = Promise.withResolvers();
    f.ctx.ui.confirm = (_title, _message, { signal }) => {
      assert.equal(signal.aborted, false);
      return pending.promise; // simulate a UI that ignores abort
    };
    const call = f.call({ op: "press" }, controller.signal);
    if (stop === "abort") controller.abort(); else f.events[stop]();
    await assert.rejects(call, /cancelled/);
    pending.resolve(true);
    await Promise.resolve();
    assert.equal(f.launches.length, 0);
    if (stop === "session_shutdown") await assert.rejects(f.call({ op: "press" }), /no longer active/);
  }
});

test("abort or shutdown kills the running recorder and drops any late output", async () => {
  for (const shutdown of [true, false]) {
    const started = Promise.withResolvers(), killed = [];
    const f = fixture({ run(...args) { started.resolve(args.at(-1)); return { kill: sig => killed.push(sig) }; } });
    const controller = new AbortController();
    const call = f.call({ op: "record" }, controller.signal);
    const callback = await started.promise;
    if (shutdown) f.events.session_shutdown(); else controller.abort();
    await assert.rejects(call, /cancelled/);
    assert.deepEqual(killed, ["SIGTERM"]);
    callback(null, Buffer.from("/private/movie.mov"));
  }
});

test("native cancellation is distinct from unavailable; arbitrary diagnostics stay private", async () => {
  for (const [diagnostic, message] of [
    ["Cancelled.\n", "Computer use was cancelled."],
    ["Accessibility permission is required.", "Accessibility permission is required."],
    ["Screen Recording permission is required.", "Screen Recording permission is required."],
    ["private label", "Orbit Computer Use did not complete the operation. Check permissions and window availability."],
  ]) {
    const f = fixture({ run(...args) { args.at(-1)({ code: 1 }, jpeg, Buffer.from(diagnostic)); } });
    await assert.rejects(f.call({ op: "snapshot" }), { message });
  }
});

test("execFile bounds either stream of a fake helper without revealing partial output", async () => {
  for (const stream of ["stdout", "stderr"]) {
    const f = fixture({ run(_bin, _argv, options, cb) {
      return execFile(process.execPath, ["-e", `process.${stream}.write('private'.repeat(3000))`], options, cb);
    } });
    await assert.rejects(f.call({ op: "buttons" }), { message: "Computer use output exceeded the size limit." });
  }
});

// ---- relay tools ----
import net from "node:net";
import { createRelay, RELAY_TOOLS } from "./relay.js";

async function relayServer(handler) {
  const dir = mkdtempSync(join(suiteDir, "sock-"));
  const path = join(dir, "r.sock");
  const sockets = [];
  const server = net.createServer((s) => {
    sockets.push(s);
    let buf = "";
    s.on("data", (d) => {
      buf += d;
      let i;
      while ((i = buf.indexOf("\n")) >= 0) {
        const msg = JSON.parse(buf.slice(0, i));
        buf = buf.slice(i + 1);
        handler(msg, s);
      }
    });
    s.on("error", () => {});
  });
  await new Promise((r) => server.listen(path, r));
  return { path, server, sockets, close: () => { for (const s of sockets) s.destroy(); server.close(); } };
}
const reply = (s, o) => s.write(JSON.stringify(o) + "\n");

test("relay round-trips over a real unix socket", async () => {
  const srv = await relayServer((m, s) => reply(s, { id: m.id, result: { apps: [] } }));
  const relay = createRelay(srv.path);
  assert.deepEqual(await relay.call("list_granted_applications", {}), { apps: [] });
  relay.close(); srv.close();
});

test("relay maps error codes to model text and unknown codes to internal", async () => {
  const srv = await relayServer((m, s) => reply(s, { id: m.id, error: m.tool === "app_click" ? "window_gone" : "weird" }));
  const relay = createRelay(srv.path);
  await assert.rejects(relay.call("app_click", {}), /The window changed or closed\. Take a new screenshot\./);
  await assert.rejects(relay.call("app_release", {}), /Computer use hit an internal error\. Try again\./);
  relay.close(); srv.close();
});

test("relay abort sends cancel and rejects", async () => {
  const seen = [];
  let gotRequest;
  const requested = new Promise((r) => { gotRequest = r; });
  const srv = await relayServer((m) => { seen.push(m); if (m.id) gotRequest(); });
  const relay = createRelay(srv.path);
  const ac = new AbortController();
  const p = relay.call("request_access", { apps: ["TextEdit"] }, ac.signal);
  await requested;
  ac.abort();
  await assert.rejects(p, /Computer use was cancelled\./);
  await new Promise((r) => setTimeout(r, 50));
  assert.deepEqual(seen[1], { cancel: seen[0].id });
  relay.close(); srv.close();
});

test("relay socket close rejects pending and the next call reconnects", async () => {
  let n = 0;
  const srv = await relayServer((m, s) => {
    n += 1;
    if (n === 1) s.destroy(); else reply(s, { id: m.id, result: { ok: true } });
  });
  const relay = createRelay(srv.path);
  await assert.rejects(relay.call("app_release", {}), /Computer use stopped\./);
  assert.deepEqual(await relay.call("app_release", {}), { ok: true });
  relay.close(); srv.close();
});

function relayFixture({ env, mode, handler }) {
  const home = mkdtempSync(join(suiteDir, "home-"));
  mkdirSync(join(home, ".orbit-pi"));
  if (mode) {
    writeFileSync(join(home, ".orbit-pi", "workflow.json"), mode === "corrupt" ? "{nope" : JSON.stringify({ s1: mode }));
  }
  const tools = {}, events = {};
  packaged({ registerTool(t) { tools[t.name] = t; }, on(k, fn) { (events[k] ??= []).push(fn); } }, { env, platform: "darwin", home });
  for (const fn of events.session_start ?? []) fn();
  const ctx = { hasUI: true, sessionManager: { getSessionId: () => "s1", getBranch: () => [] } };
  return { home, tools, events, ctx, run: (name, params) => tools[name].execute("id", params, undefined, undefined, ctx) };
}

test("no socket env: relay tools are not registered and computer_use still is", () => {
  const { tools } = relayFixture({ env: {} });
  assert.deepEqual(Object.keys(tools), ["computer_use"]);
});

test("socket env registers every relay tool with strict schemas alongside computer_use", async () => {
  const srv = await relayServer(() => {});
  const { tools, events } = relayFixture({ env: { ORBIT_COMPUTER_USE_SOCKET: srv.path } });
  assert.deepEqual(Object.keys(tools).sort(), ["computer_use", ...RELAY_TOOLS].sort());
  for (const name of RELAY_TOOLS) assert.equal(tools[name].parameters.additionalProperties, false);
  assert.match(tools.app_click.description, /pixels in the latest app_screenshot/);
  for (const fn of events.session_shutdown) fn();
  srv.close();
});

test("relay tools format results; the screenshot is an image", async () => {
  const srv = await relayServer((m, s) => {
    const result = {
      request_access: m.params?.apps?.[0] === "Later"
        ? { granted: [], denied: [], unavailable: [{ name: "Ghost", code: "unsupported_by_app" }, { name: "Keychain Access", code: "blocked" }, { name: "Notes", code: "in_use", chat: "Fix the README" }] }
        : { granted: [{ name: "TextEdit", bundle: "b", level: "full" }], denied: ["Nope"], unavailable: [] },
      app_screenshot: { window: 7, frame: [0, 0, 100, 50], size: [200, 100], jpeg: "QUJD", app: "TextEdit" },
      app_click: {},
    }[m.tool];
    reply(s, { id: m.id, result });
  });
  const { run, events } = relayFixture({ env: { ORBIT_COMPUTER_USE_SOCKET: srv.path }, mode: "build" });
  assert.equal((await run("request_access", { apps: ["TextEdit"] })).content[0].text, "Granted: TextEdit (full). Denied: Nope.");
  assert.equal((await run("request_access", { apps: ["Later"] })).content[0].text,
    "Granted: none. Denied: none. Not available: Ghost (no app by that name or bundle id was found), Keychain Access (Orbit does not allow controlling it), Notes (being controlled by another chat: “Fix the README”).");
  const shot = await run("app_screenshot", { app: "TextEdit" });
  assert.deepEqual(shot.content[0], { type: "image", mimeType: "image/jpeg", data: "QUJD" });
  assert.deepEqual(shot.details, { window: 7, frame: [0, 0, 100, 50], size: [200, 100] });
  assert.equal((await run("app_click", { app: "TextEdit", x: 3, y: 4 })).content[0].text, "Clicked at (3, 4) in TextEdit.");
  for (const fn of events.session_shutdown) fn();
  srv.close();
});

test("request_access carries maxLevel view in plan/ask and on an unreadable store, never in build", async () => {
  const seen = [];
  const srv = await relayServer((m, s) => { seen.push(m.params); reply(s, { id: m.id, result: { granted: [], denied: [] } }); });
  for (const [mode, expected] of [["plan", "view"], ["ask", "view"], ["corrupt", "view"], ["build", undefined]]) {
    const { run, events } = relayFixture({ env: { ORBIT_COMPUTER_USE_SOCKET: srv.path }, mode });
    // The model cannot raise or set the cap itself.
    await run("request_access", { apps: ["A"], maxLevel: "full" });
    assert.equal(seen.at(-1).maxLevel, expected, mode);
    for (const fn of events.session_shutdown) fn();
  }
  srv.close();
});

// ---- milestone 2: every app tool ----
import { ERROR_TEXT } from "./relay.js";

const M2_TOOLS = [
  "list_apps", "open_application", "app_list_windows", "app_zoom", "app_ax_find", "app_type",
  "app_key", "app_scroll", "app_drag", "app_menu", "app_focus", "app_batch",
];

test("RELAY_TOOLS lists every app tool, and no schema mentions a pid", async () => {
  for (const name of M2_TOOLS) assert.ok(RELAY_TOOLS.includes(name), name);
  const srv = await relayServer(() => {});
  const { tools, events } = relayFixture({ env: { ORBIT_COMPUTER_USE_SOCKET: srv.path } });
  for (const name of RELAY_TOOLS) {
    assert.ok(tools[name], name);
    assert.doesNotMatch(JSON.stringify(tools[name].parameters), /pid/i, name);
  }
  for (const fn of events.session_shutdown) fn();
  srv.close();
});

test("schemas carry the host's limits as JSON-schema bounds", async () => {
  const srv = await relayServer(() => {});
  const { tools, events } = relayFixture({ env: { ORBIT_COMPUTER_USE_SOCKET: srv.path } });
  const p = (name) => tools[name].parameters.properties;
  assert.equal(p("app_type").text.maxLength, 2000);
  assert.equal(p("app_type").text.minLength, 1);
  assert.deepEqual([p("app_key").repeat.minimum, p("app_key").repeat.maximum], [1, 50]);
  assert.deepEqual([p("app_batch").steps.minItems, p("app_batch").steps.maxItems], [1, 20]);
  assert.equal(p("app_ax_find").query.maxLength, 200);
  assert.deepEqual([p("app_menu").path.minItems, p("app_menu").path.maxItems, p("app_menu").path.items.maxLength], [1, 6, 128]);
  assert.deepEqual(p("app_click").button.enum, ["left", "right"]);
  assert.deepEqual(p("app_click").count.enum, [1, 2]);
  assert.deepEqual([p("app_zoom").region.minItems, p("app_zoom").region.maxItems], [4, 4]);
  assert.deepEqual(tools.app_click.parameters.required, ["app"]);
  assert.deepEqual(tools.app_scroll.parameters.required, ["app", "x", "y", "dx", "dy"]);
  assert.deepEqual(tools.app_drag.parameters.required, ["app", "from", "to"]);
  assert.deepEqual(tools.list_apps.parameters.required, []);
  const steps = p("app_batch").steps.items.properties.tool.enum;
  for (const banned of ["app_batch", "app_release", "request_access", "list_apps", "open_application"]) assert.ok(!steps.includes(banned), banned);
  assert.match(tools.app_scroll.description, /positive dy scrolls down/i);
  assert.match(tools.app_scroll.description, /positive dx scrolls right/i);
  assert.match(tools.app_focus.description, /front/);
  assert.match(tools.app_focus.description, /keyboard focus from the user/);
  for (const name of ["app_key", "app_type", "app_focus"]) assert.match(tools[name].description, /app_screenshot first/, name);
  assert.match(tools.open_application.description, /app_screenshot/);
  assert.match(tools.app_batch.description, /20/);
  assert.match(tools.app_batch.description, /stops at the first error/);
  assert.match(tools.app_ax_find.description, /app_click/);
  for (const fn of events.session_shutdown) fn();
  srv.close();
});

function m2Server(results, seen = []) {
  return relayServer((m, s) => {
    seen.push(m);
    const r = typeof results === "function" ? results(m) : results[m.tool];
    reply(s, r?.error ? { id: m.id, error: r.error } : { id: m.id, result: r });
  });
}

test("app_screenshot and app_zoom return the image plus a text block with window id and size", async () => {
  const srv = await m2Server({
    app_screenshot: { window: 7, frame: [0, 0, 100, 50], size: [200, 100], jpeg: "QUJD", app: "TextEdit" },
    app_zoom: { jpeg: "Wlpa", size: [400, 300], app: "TextEdit" },
  });
  const { run, events } = relayFixture({ env: { ORBIT_COMPUTER_USE_SOCKET: srv.path }, mode: "build" });
  const shot = await run("app_screenshot", { app: "textedit" });
  assert.deepEqual(shot.content, [
    { type: "image", mimeType: "image/jpeg", data: "QUJD" },
    { type: "text", text: "TextEdit window 7, 200×100 px. Coordinates for app_* tools are pixels in this image." },
  ]);
  const zoom = await run("app_zoom", { app: "textedit", region: [0, 0, 20, 10] });
  assert.deepEqual(zoom.content, [
    { type: "image", mimeType: "image/jpeg", data: "Wlpa" },
    { type: "text", text: "TextEdit window 7, 400×300 px. This zoom is for reading only; use app_screenshot coordinates to act." },
  ]);
  for (const fn of events.session_shutdown) fn();
  srv.close();
});

test("plain app tools forward params unchanged and describe results without pids", async () => {
  const seen = [];
  const srv = await m2Server({
    list_apps: { apps: [{ name: "Notes", bundle: "com.apple.Notes", running: false }, { name: "TextEdit", bundle: "com.apple.TextEdit", running: true }] },
    open_application: { app: "Notes", launched: true },
    app_list_windows: { app: "Notes", windows: [{ window: 3, title: "Inbox", frame: [0, 0, 10, 10], onscreen: true }] },
    app_ax_find: { elements: [{ element: "4:12", role: "AXButton", label: "Save", frame: [10, 20, 30, 40] }] },
    app_click: { method: "ax" },
    app_type: { method: "event" },
    app_key: {}, app_scroll: {}, app_drag: {}, app_menu: {}, app_focus: {},
  }, seen);
  const { run, events } = relayFixture({ env: { ORBIT_COMPUTER_USE_SOCKET: srv.path }, mode: "build" });
  const text = async (name, params) => (await run(name, params)).content[0].text;
  assert.equal(await text("list_apps", {}), "Running: TextEdit (com.apple.TextEdit). Not running: Notes (com.apple.Notes).");
  assert.match(await text("open_application", { app: "Notes" }), /^Opened Notes\. Call app_screenshot/);
  assert.match(await text("app_list_windows", { app: "Notes" }), /window 3: "Inbox"/);
  assert.match(await text("app_ax_find", { app: "Notes", query: "Save" }), /4:12 AXButton "Save" at \[10, 20, 30, 40\]/);
  const params = {
    app_click: { app: "Notes", element: "4:12", button: "right", count: 2, modifiers: ["cmd"], window: 3 },
    app_type: { app: "Notes", text: "hi", element: "4:12" },
    app_key: { app: "Notes", keys: "cmd+s return", repeat: 2 },
    app_scroll: { app: "Notes", x: 5, y: 6, dx: 0, dy: 120 },
    app_drag: { app: "Notes", from: [1, 2], to: [3, 4] },
    app_menu: { app: "Notes", path: ["File", "New Note"] },
    app_focus: { app: "Notes" },
  };
  for (const [name, p] of Object.entries(params)) {
    assert.ok(typeof (await text(name, p)) === "string", name);
    assert.deepEqual(seen.at(-1).params, p, name);
  }
  for (const fn of events.session_shutdown) fn();
  srv.close();
});

test("app_type over 2000 UTF-16 units and app_key over 16 combos fail before the relay", async () => {
  const seen = [];
  const srv = await m2Server({ app_type: {}, app_key: {} }, seen);
  const { run, events } = relayFixture({ env: { ORBIT_COMPUTER_USE_SOCKET: srv.path }, mode: "build" });
  await assert.rejects(run("app_type", { app: "A", text: "😀".repeat(1001) }), /2000/);
  await assert.rejects(run("app_key", { app: "A", keys: Array(17).fill("a").join(" ") }), /16/);
  await assert.rejects(run("app_ax_find", { app: "A", query: "é".repeat(101) }), /200 bytes/);
  await assert.rejects(run("app_menu", { app: "A", path: ["é".repeat(65)] }), /128 bytes/);
  assert.equal(seen.length, 0);
  for (const fn of events.session_shutdown) fn();
  srv.close();
});

test("app_batch lists each step, passes error codes through, and ends with the last image", async () => {
  const seen = [];
  const srv = await m2Server((m) => (m.params.steps[1].tool === "app_type"
    ? { steps: [{ tool: "app_key", ok: true, result: {} }, { tool: "app_type", ok: false, error: "not_granted" }], stopped_at: 1 }
    : { steps: [{ tool: "app_key", ok: true, result: {} }, { tool: "app_screenshot", ok: true, result: { window: 7, frame: [0, 0, 1, 1], size: [200, 100], app: "TextEdit" } }], last_image: "QUJD" }), seen);
  const { run, events } = relayFixture({ env: { ORBIT_COMPUTER_USE_SOCKET: srv.path }, mode: "build" });
  const failed = await run("app_batch", { app: "TextEdit", steps: [{ tool: "app_key", params: { keys: "cmd+a" } }, { tool: "app_type", params: { text: "x" } }] });
  assert.deepEqual(failed.content, [{ type: "text", text: `1. app_key ok\n2. app_type not_granted: ${ERROR_TEXT.not_granted}\nStopped at step 2; later steps did not run.` }]);
  assert.deepEqual(seen.at(-1).params.steps[0], { tool: "app_key", params: { keys: "cmd+a" } });
  const shot = await run("app_batch", { app: "TextEdit", steps: [{ tool: "app_key", params: { keys: "cmd+a" } }, { tool: "app_screenshot" }] });
  assert.deepEqual(shot.content, [
    { type: "text", text: "1. app_key ok\n2. app_screenshot ok" },
    { type: "image", mimeType: "image/jpeg", data: "QUJD" },
    { type: "text", text: "TextEdit window 7, 200×100 px. Coordinates for app_* tools are pixels in this image." },
  ]);
  for (const fn of events.session_shutdown) fn();
  srv.close();
});

test("app_batch refuses an early image step and bad step params before the relay", async () => {
  const seen = [];
  const srv = await m2Server({}, seen);
  const { run, events } = relayFixture({ env: { ORBIT_COMPUTER_USE_SOCKET: srv.path }, mode: "build" });
  await assert.rejects(run("app_batch", { app: "A", steps: [{ tool: "app_screenshot" }, { tool: "app_key", params: { keys: "a" } }] }), /only be the last step/);
  await assert.rejects(run("app_batch", { app: "A", steps: [{ tool: "app_key", params: { keys: "a", pid: 3 } }] }), /Step 1 \(app_key\): unknown parameter pid/);
  await assert.rejects(run("app_batch", { app: "A", steps: [{ tool: "app_scroll", params: { x: 1, y: 2 } }] }), /Step 1 \(app_scroll\): missing dx/);
  await assert.rejects(run("app_batch", { app: "A", steps: [{ tool: "app_type", params: { text: "😀".repeat(1001) } }] }), /Step 1 \(app_type\).*2000/);
  assert.equal(seen.length, 0);
  for (const fn of events.session_shutdown) fn();
  srv.close();
});

test("fix round 1: click target check, batch zoom window, keys bound, typed count", async () => {
  const seen = [];
  const srv = await m2Server((m) => ({
    app_click: {},
    app_type: { method: "event" },
    app_key: {},
    app_screenshot: { window: 9, frame: [0, 0, 1, 1], size: [10, 10], jpeg: "QUJD", app: "TextEdit" },
    app_batch: { steps: [{ tool: "app_zoom", ok: true, result: { size: [40, 30], app: "TextEdit" } }], last_image: "Wlpa" },
  }[m.tool]), seen);
  const { run, tools, events } = relayFixture({ env: { ORBIT_COMPUTER_USE_SOCKET: srv.path }, mode: "build" });
  await assert.rejects(run("app_click", { app: "A", x: 1, y: 2, element: "1:2" }), /either x and y, or element/);
  await assert.rejects(run("app_click", { app: "A" }), /either x and y, or element/);
  await assert.rejects(run("app_click", { app: "A", x: 1 }), /either x and y, or element/);
  assert.equal(seen.length, 0);
  assert.equal(tools.app_key.parameters.properties.keys.maxLength, undefined);
  assert.equal((await run("app_type", { app: "TextEdit", text: "😀a" })).content[0].text, "Typed 2 characters in TextEdit.");
  await run("app_screenshot", { app: "TextEdit" });
  const zoom = await run("app_batch", { app: "TextEdit", steps: [{ tool: "app_zoom", params: { region: [0, 0, 4, 3] } }] });
  assert.match(zoom.content.at(-1).text, /^TextEdit window 9, 40×30 px\. This zoom is for reading only/);
  const explicit = await run("app_batch", { app: "TextEdit", steps: [{ tool: "app_zoom", params: { region: [0, 0, 4, 3], window: 5 } }] });
  assert.match(explicit.content.at(-1).text, /^TextEdit window 5,/);
  for (const fn of events.session_shutdown) fn();
  srv.close();
});

// ---- milestone 4: full-screen control and the clipboard ----
const M4_TOOLS = [
  "request_full_control", "release_full_control", "screenshot", "left_click", "type", "key",
  "scroll", "mouse_move", "computer_batch", "switch_display", "read_clipboard", "write_clipboard",
];
const SCREEN_OFF = "Full-screen control is off. The person can enable it in Settings → Permissions.";
const CLIPBOARD_OFF = "Clipboard access is off. The person can enable it in Settings → Permissions.";

function m4Server(results, seen = []) {
  return relayServer((m, s) => {
    seen.push(m);
    const r = typeof results === "function" ? results(m) : results[m.tool];
    if (r?.error) reply(s, { id: m.id, error: r.error, ...(r.message ? { message: r.message } : {}) });
    else reply(s, { id: m.id, result: r ?? {} });
  });
}

function m4Fixture(srvPath, { mode = "build" } = {}) {
  return relayFixture({ env: { ORBIT_COMPUTER_USE_SOCKET: srvPath }, mode });
}

test("RELAY_TOOLS gains every full-control and clipboard tool, registered with strict schemas", async () => {
  for (const name of M4_TOOLS) assert.ok(RELAY_TOOLS.includes(name), name);
  const srv = await relayServer(() => {});
  const { tools, events } = relayFixture({ env: { ORBIT_COMPUTER_USE_SOCKET: srv.path } });
  for (const name of M4_TOOLS) {
    assert.ok(tools[name], name);
    assert.equal(tools[name].parameters.additionalProperties, false, name);
    assert.equal(tools[name].exposure, "model-only", name);
  }
  for (const fn of events.session_shutdown) fn();
  srv.close();
});

test("full-control schemas match the host's params and limits", async () => {
  const srv = await relayServer(() => {});
  const { tools, events } = relayFixture({ env: { ORBIT_COMPUTER_USE_SOCKET: srv.path } });
  const p = (name) => tools[name].parameters.properties;
  const req = (name) => tools[name].parameters.required;
  assert.deepEqual(req("left_click"), ["x", "y"]);
  assert.deepEqual(p("left_click").button.enum, ["left", "right"]);
  assert.deepEqual(p("left_click").count.enum, [1, 2]);
  assert.deepEqual(Object.keys(p("request_full_control")), []);
  assert.deepEqual(Object.keys(p("release_full_control")), []);
  assert.deepEqual(Object.keys(p("screenshot")), ["display"]);
  assert.deepEqual(req("screenshot"), []);
  assert.deepEqual(req("switch_display"), ["display"]);
  assert.deepEqual([p("type").text.minLength, p("type").text.maxLength], [1, 2000]);
  assert.deepEqual([p("key").repeat.minimum, p("key").repeat.maximum], [1, 50]);
  assert.deepEqual(req("scroll"), ["x", "y", "dx", "dy"]);
  assert.deepEqual([p("scroll").dx.minimum, p("scroll").dx.maximum, p("scroll").dy.minimum, p("scroll").dy.maximum], [-2000, 2000, -2000, 2000]);
  assert.deepEqual(req("mouse_move"), ["x", "y"]);
  assert.deepEqual([p("computer_batch").steps.minItems, p("computer_batch").steps.maxItems], [1, 20]);
  assert.deepEqual(p("computer_batch").steps.items.properties.tool.enum, ["screenshot", "left_click", "type", "key", "scroll", "mouse_move"]);
  assert.deepEqual(Object.keys(p("read_clipboard")), []);
  assert.equal(p("write_clipboard").text.maxLength, 100000);
  assert.match(tools.request_full_control.description, /real mouse and keyboard/);
  assert.match(tools.request_full_control.description, /app_\*/);
  for (const name of ["left_click", "type", "key", "scroll", "mouse_move", "computer_batch"]) {
    assert.match(tools[name].description, /screenshot/, name);
  }
  assert.match(tools.type.description, /secret|password/i);
  assert.match(tools.switch_display.description, /screenshot/);
  for (const fn of events.session_shutdown) fn();
  srv.close();
});

test("full-control limits the schema cannot express fail before the relay", async () => {
  const seen = [];
  const srv = await m4Server({}, seen);
  const { run, events } = m4Fixture(srv.path);
  await assert.rejects(run("type", { text: "😀".repeat(1001) }), /2000/);
  await assert.rejects(run("key", { keys: Array(17).fill("a").join(" ") }), /16/);
  await assert.rejects(run("write_clipboard", { text: "😀".repeat(50001) }), /100000|100 000/);
  await assert.rejects(run("computer_batch", { steps: [{ tool: "screenshot" }, { tool: "key", params: { keys: "a" } }] }), /only be the last step/);
  await assert.rejects(run("computer_batch", { steps: [{ tool: "left_click", params: { x: 1 } }] }), /Step 1 \(left_click\): missing y/);
  await assert.rejects(run("computer_batch", { steps: [{ tool: "key", params: { keys: "a", app: "X" } }] }), /unknown parameter app/);
  assert.equal(seen.length, 0);
  for (const fn of events.session_shutdown) fn();
  srv.close();
});

test("full-control tools forward params and describe replies; screenshot is an image", async () => {
  const seen = [];
  const srv = await m4Server({
    request_full_control: { granted: true, display: 1, shortcut: true },
    screenshot: { jpeg: "QUJD", size: [1600, 1000], frame: [0, 0, 1440, 900], display: 1 },
    switch_display: { display: 2 },
    read_clipboard: { text: "hello" },
  }, seen);
  const { run, events } = m4Fixture(srv.path);
  const text = async (name, params) => (await run(name, params)).content[0].text;
  assert.match(await text("request_full_control", {}), /display 1/);
  assert.match(await text("request_full_control", {}), /Esc twice/);
  const shot = await run("screenshot", {});
  assert.deepEqual(shot.content, [
    { type: "image", mimeType: "image/jpeg", data: "QUJD" },
    { type: "text", text: "Display 1, 1600×1000 px. Coordinates for left_click, scroll and mouse_move are pixels in this image." },
  ]);
  assert.deepEqual(shot.details, { display: 1, frame: [0, 0, 1440, 900], size: [1600, 1000] });
  const params = {
    left_click: { x: 800, y: 500, button: "right", count: 2, modifiers: ["cmd"] },
    type: { text: "hi" },
    key: { keys: "cmd+s", repeat: 2 },
    scroll: { x: 1, y: 2, dx: 0, dy: 300 },
    mouse_move: { x: 3, y: 4 },
    write_clipboard: { text: "copy me" },
    release_full_control: {},
  };
  for (const [name, p] of Object.entries(params)) {
    assert.equal(typeof (await text(name, p)), "string", name);
    assert.deepEqual(seen.at(-1), { id: seen.at(-1).id, tool: name, params: p }, name);
  }
  assert.match(await text("switch_display", { display: 2 }), /Display 2.*screenshot/);
  assert.match(await text("read_clipboard", {}), /hello/);
  for (const fn of events.session_shutdown) fn();
  srv.close();
});

test("a denied full-control card reads as a no", async () => {
  const srv = await m4Server({ request_full_control: { granted: false } });
  const { run, events } = m4Fixture(srv.path);
  assert.match((await run("request_full_control", {})).content[0].text, /did not allow/);
  for (const fn of events.session_shutdown) fn();
  srv.close();
});

test("a host message replaces the code's text; paused and in_use keep theirs", async () => {
  const srv = await m4Server((m) => ({
    left_click: { error: "blocked", message: "Typing was refused because the pointer is over X." },
    type: { error: "paused" },
    request_full_control: { error: "in_use", message: "Full control is held by another chat: “Fix the README”." },
    key: { error: "in_use" },
  }[m.tool]));
  const { run, events } = m4Fixture(srv.path);
  await assert.rejects(run("left_click", { x: 1, y: 2 }), { message: "Typing was refused because the pointer is over X." });
  await assert.rejects(run("type", { text: "x" }), { message: ERROR_TEXT.paused });
  await assert.rejects(run("request_full_control", {}), { message: "Full control is held by another chat: “Fix the README”." });
  await assert.rejects(run("key", { keys: "a" }), { message: ERROR_TEXT.in_use });
  for (const fn of events.session_shutdown) fn();
  srv.close();
});

const COMPUTER_USE_OFF = "Computer use is off. The person can enable it in Settings → Permissions.";
const writePolicy = (home, policy) => writeFileSync(join(home, ".orbit-pi", "computer-use-permissions.json"), JSON.stringify(policy));

test("a bare blocked with computer use off as a whole says so, not the capability", async () => {
  const srv = await m4Server(() => ({ error: "blocked" }));
  const f = m4Fixture(srv.path);
  // No permissions file, then the master switch off.
  for (const policy of [undefined, { version: 2, enabled: false, blocked: [], autonomous: ["screen", "clipboard"] }]) {
    if (policy) writePolicy(f.home, policy);
    await assert.rejects(f.run("request_full_control", {}), { message: COMPUTER_USE_OFF });
    await assert.rejects(f.run("read_clipboard", {}), { message: COMPUTER_USE_OFF });
  }
  for (const fn of f.events.session_shutdown) fn();
  srv.close();
});

test("a bare blocked with the capability off names the capability", async () => {
  const srv = await m4Server(() => ({ error: "blocked" }));
  const { run, events, home } = m4Fixture(srv.path);
  writePolicy(home, { version: 2, enabled: true, blocked: [], autonomous: ["app"] });
  await assert.rejects(run("request_full_control", {}), { message: SCREEN_OFF });
  await assert.rejects(run("left_click", { x: 1, y: 2 }), { message: SCREEN_OFF });
  await assert.rejects(run("read_clipboard", {}), { message: CLIPBOARD_OFF });
  await assert.rejects(run("write_clipboard", { text: "x" }), { message: CLIPBOARD_OFF });
  for (const fn of events.session_shutdown) fn();
  srv.close();
});

test("a bare blocked with the capability on keeps the generic text", async () => {
  const srv = await m4Server(() => ({ error: "blocked" }));
  const f = m4Fixture(srv.path);
  const home = f.home;
  writeFileSync(join(home, ".orbit-pi", "computer-use-permissions.json"),
    JSON.stringify({ version: 2, enabled: true, blocked: [], autonomous: ["screen", "clipboard"] }));
  await assert.rejects(f.run("left_click", { x: 1, y: 2 }), { message: ERROR_TEXT.blocked });
  await assert.rejects(f.run("read_clipboard", {}), { message: ERROR_TEXT.blocked });
  for (const fn of f.events.session_shutdown) fn();
  srv.close();
});

test("computer_batch lists steps with host messages and ends with the display image", async () => {
  const srv = await m4Server((m) => (m.params.steps.length === 2
    ? { steps: [{ tool: "key", ok: true, result: {} }, { tool: "type", ok: false, error: "blocked", message: "Typing was refused." }], stopped_at: 1 }
    : { steps: [{ tool: "left_click", ok: true, result: {} }, { tool: "type", ok: true, result: {} }, { tool: "screenshot", ok: true, result: { size: [1600, 1000], frame: [0, 0, 1440, 900], display: 1 } }], last_image: "QUJD" }));
  const { run, events } = m4Fixture(srv.path);
  const failed = await run("computer_batch", { steps: [{ tool: "key", params: { keys: "a" } }, { tool: "type", params: { text: "x" } }] });
  assert.deepEqual(failed.content, [{ type: "text", text: "1. key ok\n2. type blocked: Typing was refused.\nStopped at step 2; later steps did not run." }]);
  const shot = await run("computer_batch", { steps: [{ tool: "left_click", params: { x: 1, y: 2 } }, { tool: "type", params: { text: "x" } }, { tool: "screenshot" }] });
  assert.deepEqual(shot.content, [
    { type: "text", text: "1. left_click ok\n2. type ok\n3. screenshot ok" },
    { type: "image", mimeType: "image/jpeg", data: "QUJD" },
    { type: "text", text: "Display 1, 1600×1000 px. Coordinates for left_click, scroll and mouse_move are pixels in this image." },
  ]);
  for (const fn of events.session_shutdown) fn();
  srv.close();
});

test("plan and ask refuse acting under full control and writing the clipboard, but observe", async () => {
  for (const mode of ["plan", "ask", "corrupt"]) {
    const seen = [];
    const srv = await m4Server({
      screenshot: { jpeg: "QUJD", size: [10, 10], frame: [0, 0, 10, 10], display: 1 },
      read_clipboard: { text: "" },
    }, seen);
    const { run, events } = m4Fixture(srv.path, { mode });
    for (const [name, p] of [["request_full_control", {}], ["left_click", { x: 1, y: 2 }], ["write_clipboard", { text: "x" }],
      ["type", { text: "x" }], ["computer_batch", { steps: [{ tool: "key", params: { keys: "a" } }] }], ["switch_display", { display: 2 }]]) {
      await assert.rejects(run(name, p), { message: "Switch to Build to act on apps." }, `${mode} ${name}`);
    }
    assert.equal(seen.length, 0, mode);
    await run("screenshot", {});
    assert.match((await run("read_clipboard", {})).content[0].text, /no text/);
    await run("release_full_control", {});
    assert.deepEqual(seen.map((m) => m.tool), ["screenshot", "read_clipboard", "release_full_control"], mode);
    for (const fn of events.session_shutdown) fn();
    srv.close();
  }
});

test("request_full_control lists the displays with their ids", async () => {
  const srv = await m4Server({ request_full_control: { granted: true, display: 1, shortcut: false, displays: [
    { display: 1, frame: [0, 0, 1440, 900], main: true }, { display: 2, frame: [1440, 0, 1920, 1080], main: false }] } });
  const { run, events } = m4Fixture(srv.path);
  assert.equal((await run("request_full_control", {})).content[0].text,
    "Full-screen control is on (display 1). Displays: 1 ([0, 0, 1440, 900], main), 2 ([1440, 0, 1920, 1080]). Take a screenshot before acting.");
  for (const fn of events.session_shutdown) fn();
  srv.close();
});

test("a bare blocked batch step names the capability when it is off, else the generic text", async () => {
  const srv = await m4Server({ computer_batch: { steps: [{ tool: "left_click", ok: false, error: "blocked" }], stopped_at: 0 } });
  const f = m4Fixture(srv.path);
  const steps = { steps: [{ tool: "left_click", params: { x: 1, y: 2 } }] };
  writePolicy(f.home, { version: 2, enabled: true, blocked: [], autonomous: ["app"] });
  assert.equal((await f.run("computer_batch", steps)).content[0].text,
    `1. left_click blocked: ${SCREEN_OFF}\nStopped at step 1; later steps did not run.`);
  writePolicy(f.home, { version: 2, enabled: true, blocked: [], autonomous: ["screen"] });
  assert.equal((await f.run("computer_batch", steps)).content[0].text,
    `1. left_click blocked: ${ERROR_TEXT.blocked}\nStopped at step 1; later steps did not run.`);
  for (const fn of f.events.session_shutdown) fn();
  srv.close();
});

test("no session id, or a store that is not an object, reads as Plan", async () => {
  const seen = [];
  const srv = await m4Server({ request_access: { granted: [], denied: [] } }, seen);
  const noId = relayFixture({ env: { ORBIT_COMPUTER_USE_SOCKET: srv.path }, mode: "build" });
  const ctx = { hasUI: true, sessionManager: { getSessionId: () => undefined, getBranch: () => [] } };
  await assert.rejects(noId.tools.left_click.execute("id", { x: 1, y: 2 }, undefined, undefined, ctx), { message: "Switch to Build to act on apps." });
  await noId.tools.request_access.execute("id", { apps: ["A"] }, undefined, undefined, ctx);
  assert.equal(seen.at(-1).params.maxLevel, "view");
  for (const store of ["[]", "null", "\"build\"", "3"]) {
    const f = relayFixture({ env: { ORBIT_COMPUTER_USE_SOCKET: srv.path }, mode: "build" });
    writeFileSync(join(f.home, ".orbit-pi", "workflow.json"), store);
    await assert.rejects(f.run("left_click", { x: 1, y: 2 }), { message: "Switch to Build to act on apps." }, store);
    for (const fn of f.events.session_shutdown) fn();
  }
  // A missing store, or no entry for this session, is still Build.
  const missing = relayFixture({ env: { ORBIT_COMPUTER_USE_SOCKET: srv.path } });
  await missing.run("request_access", { apps: ["A"] });
  assert.equal(seen.at(-1).params.maxLevel, undefined);
  for (const fn of [...noId.events.session_shutdown, ...missing.events.session_shutdown]) fn();
  srv.close();
});
