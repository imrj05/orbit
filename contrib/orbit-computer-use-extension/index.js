import { execFile } from "node:child_process";
import { closeSync, constants, fstatSync, openSync, readFileSync, readSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, isAbsolute, join, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { createRelay, RELAY_TOOLS } from "./relay.js";

const bundledEntry = join("Helpers", "Orbit Computer Use.app", "Contents", "Resources", "index.js");
const installHelp = "Repair or update Orbit, then restart the Orbit session.";
const prompts = {
  snapshot: "Choose a capture in Orbit Computer Use. The JPEG will be saved in the pi session and sent to the model provider. Share one snapshot?",
  record: "Choose what to record in Orbit Computer Use. The recording stays on this Mac; only its file path goes into the pi session and to the model provider. Record once?",
  buttons: "Choose a target in Orbit Computer Use. Its button labels will be saved in the pi session and sent to the model provider. Share those labels?",
  press: "In Orbit Computer Use you will choose the actual button to press. This can change the selected app. Continue for one press?",
};

// Opting in permits asking, not launching without consent. Do not surface parse/IO
// diagnostics: they may include private paths or the contents of the file.
function checkPermissions(home, op) {
  const invalid = () => new Error("Cannot verify computer-use permissions.");
  const disabled = () => new Error("Computer use is off. Enable it in Settings → Permissions.");
  if (!isAbsolute(home)) throw invalid();
  let bytes, fd;
  try {
    fd = openSync(join(home, ".orbit-pi", "computer-use-permissions.json"), constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK);
    const stat = fstatSync(fd);
    if (!stat.isFile() || stat.size < 1 || stat.size > 4096) throw invalid();
    const buf = Buffer.alloc(stat.size + 1);
    if (readSync(fd, buf, 0, buf.length, 0) !== stat.size) throw invalid();
    bytes = buf.subarray(0, stat.size);
  } catch (error) {
    if (fd === undefined && error.code === "ENOENT") throw disabled();
    throw invalid();
  } finally {
    if (fd !== undefined) closeSync(fd);
  }
  let policy;
  try {
    const raw = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(bytes);
    policy = JSON.parse(raw);
    // No legal key or value contains a colon and there are no nested objects.
    // JSON.parse collapses duplicate keys; require one separator per unique key.
    const keys = Object.keys(policy);
    if (raw.split(":").length !== keys.length + 1 ||
        keys.some(key => !["enabled", "blocked", "version", "autonomous"].includes(key))) throw invalid();
    // Commas: one between keys, one between array items. Catches duplicates and trailing commas.
    const commas = keys.length - 1 + Math.max(0, (policy.blocked?.length ?? 0) - 1) + Math.max(0, (policy.autonomous?.length ?? 0) - 1);
    if (raw.split(",").length !== commas + 1) throw invalid();
    if (Object.hasOwn(policy, "version") && policy.version !== 2) throw invalid();
    if (Object.hasOwn(policy, "autonomous") && (!Array.isArray(policy.autonomous) ||
        !policy.autonomous.every(cap => ["app", "screen", "clipboard"].includes(cap)))) throw invalid();
  } catch {
    throw invalid();
  }
  if (!policy || !Object.hasOwn(policy, "blocked") || !Array.isArray(policy.blocked) ||
      !policy.blocked.every(value => typeof value === "string" && Object.hasOwn(prompts, value))) throw invalid();
  if (Object.hasOwn(policy, "enabled") && typeof policy.enabled !== "boolean") throw invalid();
  if (!Object.hasOwn(policy, "enabled") || !policy.enabled) throw disabled();
  if (policy.blocked.includes(op)) throw new Error(`Computer use: ${op} is blocked.`);
}

function result(op, bytes) {
  if (op === "snapshot") {
    if (bytes.length < 4 || bytes.readUInt16BE(0) !== 0xffd8 || bytes.readUInt16BE(bytes.length - 2) !== 0xffd9) {
      throw new Error("Orbit Computer Use did not return a JPEG.");
    }
    return { content: [{ type: "image", mimeType: "image/jpeg", data: bytes.toString("base64") }], details: {} };
  }
  let text = "Pressed the button you selected.";
  if (op === "buttons" || op === "record") {
    text = new TextDecoder("utf-8", { fatal: true }).decode(bytes).replace(/\r?\n$/, "");
    if (op === "record" && (!text.startsWith("/") || /[\x00-\x1f\x7f]/u.test(text))) {
      throw new Error("Orbit Computer Use did not return a single local recording path.");
    }
    if (op === "buttons" && !text.trim()) text = "No labeled buttons found.";
  }
  return { content: [{ type: "text", text }], details: {} };
}

const WORKFLOW_MODES = ["plan", "build", "ask"];

// Same sources as the workflow extension: the per-session store, then the env,
// then the session's own entries, else Build. An unreadable or malformed store
// fails closed to Plan (a missing file or session is just "never set").
function workflowMode(home, env, ctx) {
  const fail = "plan";
  try {
    const sessionId = ctx?.sessionManager?.getSessionId?.();
    if (sessionId) {
      let map;
      try {
        map = JSON.parse(readFileSync(join(home, ".orbit-pi", "workflow.json"), "utf8"));
      } catch (error) {
        if (error?.code !== "ENOENT") return fail;
      }
      const wire = map?.[sessionId];
      if (WORKFLOW_MODES.includes(wire)) return wire;
    }
    if (WORKFLOW_MODES.includes(env.ORBIT_WORKFLOW_MODE)) return env.ORBIT_WORKFLOW_MODE;
    const entries = ctx?.sessionManager?.getBranch?.() ?? [];
    for (let i = entries.length - 1; i >= 0; i -= 1) {
      const e = entries[i];
      if (e?.type === "custom" && e.customType === "orbit:workflow" && WORKFLOW_MODES.includes(e.data?.mode)) return e.data.mode;
    }
    return "build";
  } catch {
    return fail;
  }
}

const levelOf = (apps) => apps.map((a) => `${a.name} (${a.level})`).join(", ");
// Why an app never reached the user's card. Not a denial: no one was asked.
const unavailableReasons = {
  blocked: "Orbit does not allow controlling it",
  unsupported_by_app: "not running",
};
const unavailableOf = (apps) => apps
  .filter((a) => typeof a?.name === "string")
  .map((a) => `${a.name} (${unavailableReasons[a.code] ?? "not available"})`).join(", ");
const coordText = "x and y are pixels within the latest app_screenshot image of that window; take a new screenshot after the window changes.";
const windowProp = { type: "integer", minimum: 0, description: "Window id from app_screenshot; defaults to the window last screenshotted." };

const relaySpecs = {
  request_access: {
    label: "Request access",
    description: "Ask the user to let you see and use one or more running Mac apps in this chat. Required before the other app tools. Names or bundle ids; the user allows or denies the whole request at once.",
    parameters: { apps: { type: "array", items: { type: "string", minLength: 1 }, minItems: 1, maxItems: 8, description: "App names or bundle ids." } },
    required: ["apps"],
    text(result) {
      const granted = Array.isArray(result?.granted) ? result.granted : [];
      const denied = Array.isArray(result?.denied) ? result.denied : [];
      const unavailable = Array.isArray(result?.unavailable) ? unavailableOf(result.unavailable) : "";
      const text = `Granted: ${granted.length ? levelOf(granted) : "none"}. Denied: ${denied.length ? denied.join(", ") : "none"}.`;
      return unavailable ? `${text} Not available: ${unavailable}.` : text;
    },
  },
  list_granted_applications: {
    label: "Granted apps",
    description: "List the apps the user has granted in this chat and the level of each.",
    parameters: {}, required: [],
    text(result) {
      const apps = Array.isArray(result?.apps) ? result.apps : [];
      return apps.length ? `Granted: ${levelOf(apps)}.` : "No applications are granted in this chat.";
    },
  },
  app_release: {
    label: "Release app",
    description: "Give up access to a granted app when you are done with it.",
    parameters: { app: { type: "string", minLength: 1, description: "App name or bundle id." } },
    required: ["app"],
    text(result, params) {
      return result?.released === false ? `${params.app} was not granted.` : `Released ${params.app}.`;
    },
  },
  app_screenshot: {
    label: "App screenshot",
    description: "Take a screenshot of one window of a granted app, without bringing it forward. Coordinates for app_click are pixels within this image.",
    parameters: { app: { type: "string", minLength: 1, description: "App name or bundle id." }, window: windowProp },
    required: ["app"],
    image: true,
  },
  app_click: {
    label: "App click",
    description: `Click in one window of a granted app, without bringing it forward. ${coordText}`,
    parameters: {
      app: { type: "string", minLength: 1, description: "App name or bundle id." },
      x: { type: "number", description: "Horizontal pixel within the latest app_screenshot of that window." },
      y: { type: "number", description: "Vertical pixel within the latest app_screenshot of that window." },
      window: windowProp,
    },
    required: ["app", "x", "y"],
    text(_result, params) {
      return `Clicked at (${params.x}, ${params.y}) in ${params.app}.`;
    },
  },
};

export default function activate(pi, { env = process.env, platform = process.platform, run = execFile, home = homedir(), connect } = {}) {
  if (platform !== "darwin" || env.ORBIT_SUBAGENT_DEPTH || env.SSH_CONNECTION || env.SSH_CLIENT) return;
  const entry = fileURLToPath(import.meta.url);
  const helper = entry.endsWith(sep + bundledEntry)
    ? join(dirname(entry), "..", "MacOS", "orbit-computer-use") : undefined;
  let generation;
  pi.on("session_start", () => {
    generation?.abort();
    generation = new AbortController();
  });
  pi.on("session_shutdown", () => generation?.abort());

  // Autonomous app tools: only when Orbit gave this process its relay socket.
  // Independent of the legacy helper path above.
  const socketPath = env.ORBIT_COMPUTER_USE_SOCKET;
  if (typeof socketPath === "string" && isAbsolute(socketPath)) {
    const relay = createRelay(socketPath, connect ? { connect } : undefined);
    pi.on("session_start", () => { try { relay.connect(); } catch { /* next call retries */ } });
    pi.on("session_shutdown", () => relay.close());
    for (const name of RELAY_TOOLS) {
      const spec = relaySpecs[name];
      pi.registerTool({
        name,
        label: spec.label,
        description: spec.description,
        exposure: "model-only",
        executionMode: "sequential",
        parameters: { type: "object", required: spec.required, additionalProperties: false, properties: spec.parameters },
        async execute(_id, params, callSignal, _onUpdate, ctx) {
          const sent = { ...(params ?? {}) };
          // The mode, not the model, caps what request_access may grant.
          if (name === "request_access") delete sent.maxLevel;
          if (name === "request_access" && workflowMode(home, env, ctx) !== "build") sent.maxLevel = "view";
          const signal = AbortSignal.any([generation?.signal, callSignal, ctx?.signal].filter(Boolean));
          const result = await relay.call(name, sent, signal);
          if (spec.image) {
            if (typeof result?.jpeg !== "string" || !result.jpeg) throw new Error("Computer use hit an internal error. Try again.");
            return {
              content: [{ type: "image", mimeType: "image/jpeg", data: result.jpeg }],
              details: { window: result.window, frame: result.frame },
            };
          }
          return { content: [{ type: "text", text: spec.text(result, sent) }], details: {} };
        },
      });
    }
  }

  pi.registerTool({
    name: "computer_use",
    label: "Computer use",
    description: "Ask the user to choose a snapshot, local recording, button list, or one button to press on this Mac. Ask for the exact intended button before a press.",
    exposure: "model-only",
    executionMode: "sequential",
    parameters: {
      type: "object", required: ["op"], additionalProperties: false,
      properties: { op: { type: "string", enum: Object.keys(prompts) } },
    },
    async execute(_id, params, callSignal, _onUpdate, ctx) {
      const op = params?.op;
      if (typeof op !== "string" || !Object.hasOwn(prompts, op) || Object.keys(params).length !== 1) {
        throw new Error("Specify only the computer_use operation (op).");
      }
      if (!generation || generation.signal.aborted) throw new Error("The session is no longer active.");
      checkPermissions(home, op);
      if (!ctx.hasUI || typeof ctx.ui?.confirm !== "function") throw new Error("Computer use requires an interactive confirmation.");
      if (!helper) throw new Error(installHelp);

      const signal = AbortSignal.any([generation.signal, callSignal, ctx.signal].filter(Boolean));
      const cancelled = () => new Error("Computer use was cancelled.");
      if (signal.aborted) throw cancelled();
      let child;
      let onAbort;
      const stopped = new Promise((_, reject) => {
        onAbort = () => {
          child?.kill("SIGTERM");
          reject(cancelled());
        };
        signal.addEventListener("abort", onAbort, { once: true });
      });
      try {
        const consent = await Promise.race([stopped, ctx.ui.confirm(`Computer use: ${op}`, prompts[op], { signal, timeout: 60_000 })]);
        if (signal.aborted || consent !== true) throw cancelled();
        const bytes = await Promise.race([stopped, new Promise((resolve, reject) => {
          checkPermissions(home, op);
          child = run(helper, [op], {
            shell: false, encoding: "buffer", killSignal: "SIGTERM",
            // The recorder stops at 30 seconds; allow time for selection and saving.
            timeout: op === "record" ? 180_000 : 60_000,
            maxBuffer: op === "snapshot" ? 256 * 1024 : 16 * 1024,
          }, (error, stdout, stderr) => {
            // execFile's error.message includes stderr. Only known, non-sensitive reasons may leave the Mac.
            if (!error) return resolve(stdout);
            const reason = stderr?.toString("utf8").trim();
            if (error.code === "ENOENT" || error.code === "EACCES") reject(new Error(installHelp));
            else if (error.code === "ERR_CHILD_PROCESS_STDIO_MAXBUFFER") reject(new Error("Computer use output exceeded the size limit."));
            else if (reason === "Cancelled." || reason === "Selection changed; request cancelled.") reject(cancelled());
            else if (["Snapshot requires macOS 14 or newer.", "Recording requires macOS 15 or newer.", "Accessibility permission is required.", "Screen Recording permission is required.", "Blocked in Orbit computer-use permissions."].includes(reason)) reject(new Error(reason));
            else reject(new Error("Orbit Computer Use did not complete the operation. Check permissions and window availability."));
          });
        })]);
        if (signal.aborted) throw cancelled();
        checkPermissions(home, op);
        return result(op, bytes);
      } finally {
        signal.removeEventListener("abort", onAbort);
      }
    },
  });
}
