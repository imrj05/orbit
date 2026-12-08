import { execFile } from "node:child_process";
import { closeSync, constants, fstatSync, openSync, readSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, isAbsolute, join, sep } from "node:path";
import { fileURLToPath } from "node:url";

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

export default function activate(pi, { env = process.env, platform = process.platform, run = execFile, home = homedir() } = {}) {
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
