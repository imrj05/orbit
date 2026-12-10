import { randomUUID } from "node:crypto";
import net from "node:net";

/** The tools Orbit's relay serves. Orbit (Rust) enforces grants; this side only forwards. */
export const RELAY_TOOLS = [
  "request_access", "list_granted_applications", "app_release", "list_apps", "open_application",
  "app_screenshot", "app_list_windows", "app_zoom", "app_ax_find", "app_click", "app_type", "app_key",
  "app_scroll", "app_drag", "app_menu", "app_focus", "app_batch",
];

// One table, same order as `ErrorCode` in crates/orbit-pi/src/computer_use/wire.rs.
// Orbit sends only the code; the model-facing text is owned here.
export const ERROR_TEXT = {
  not_granted: "This app is not granted for this chat. Call request_access first.",
  window_gone: "The window changed or closed. Take a new screenshot.",
  permission_screen: "Orbit's computer-use helper lacks Screen Recording permission. The user can grant it in Settings → Permissions.",
  permission_ax: "Orbit's computer-use helper lacks Accessibility permission. The user can grant it in Settings → Permissions.",
  permission_events: "Orbit's computer-use helper cannot post input events. The user can grant Accessibility permission in Settings → Permissions.",
  blocked: "Computer use is off, the Mac is locked, or Orbit does not allow this app or action. The user can change the settings in Settings → Permissions.",
  unsupported_by_app: "This app does not support that action. Try a different approach.",
  not_running: "The app is not running. Call open_application first.",
  paused: "The person moved the mouse, so control is paused. Wait until they press Resume.",
  in_use: "Another chat is controlling this. Ask the person to stop it there first.",
  timeout: "The action timed out. Take a new screenshot and retry if needed.",
  cancelled: "The action was cancelled.",
  internal: "Computer use hit an internal error. Try again.",
};

export function errorMessage(code) {
  return Object.hasOwn(ERROR_TEXT, code) ? ERROR_TEXT[code] : ERROR_TEXT.internal;
}

const STOPPED = "Computer use stopped.";
const CANCELLED = "Computer use was cancelled.";

/**
 * One multiplexed connection to Orbit's per-session socket. Connects lazily
 * (or via `connect()`), and again on the first call after the socket closed.
 */
export function createRelay(socketPath, { connect = net.createConnection } = {}) {
  let socket;
  const pending = new Map();

  function failAll(message) {
    const calls = [...pending.values()];
    pending.clear();
    for (const call of calls) call.reject(new Error(message));
  }

  function onLine(line) {
    let reply;
    try { reply = JSON.parse(line); } catch { return; }
    const call = typeof reply?.id === "string" ? pending.get(reply.id) : undefined;
    if (!call) return; // late reply to a cancelled call, or noise
    pending.delete(reply.id);
    if (typeof reply.error === "string") call.reject(new Error(errorMessage(reply.error)));
    else if (reply.error !== undefined) call.reject(new Error(errorMessage("internal")));
    else call.resolve(reply.result ?? {});
  }

  function open() {
    if (socket && !socket.destroyed) return socket;
    const mine = connect(socketPath);
    socket = mine;
    let buffered = "";
    mine.setEncoding?.("utf8");
    mine.on("data", (chunk) => {
      if (socket !== mine) return;
      buffered += chunk;
      let at;
      while ((at = buffered.indexOf("\n")) >= 0) {
        const line = buffered.slice(0, at).replace(/\r$/, "");
        buffered = buffered.slice(at + 1);
        if (line) onLine(line);
      }
    });
    const gone = () => {
      if (socket === mine) {
        socket = undefined;
        failAll(STOPPED);
      }
    };
    mine.on("error", gone);
    mine.on("close", gone);
    return mine;
  }

  function send(sock, message) {
    try { sock.write(JSON.stringify(message) + "\n"); } catch { /* close handler fails the calls */ }
  }

  return {
    connect() { open(); },
    call(tool, params, signal) {
      if (signal?.aborted) return Promise.reject(new Error(CANCELLED));
      const sock = open();
      const id = randomUUID();
      return new Promise((resolve, reject) => {
        const onAbort = () => {
          if (!pending.delete(id)) return;
          send(sock, { cancel: id });
          reject(new Error(CANCELLED));
        };
        const done = (fn) => (value) => {
          signal?.removeEventListener("abort", onAbort);
          fn(value);
        };
        pending.set(id, { resolve: done(resolve), reject: done(reject) });
        signal?.addEventListener("abort", onAbort, { once: true });
        send(sock, { id, tool, params: params ?? {} });
      });
    },
    close() {
      const sock = socket;
      socket = undefined;
      failAll(STOPPED);
      sock?.destroy();
    },
  };
}
