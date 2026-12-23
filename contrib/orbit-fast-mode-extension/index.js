/**
 * Orbit's fast mode.
 *
 * OpenAI serves some models faster for a higher rate. pi has no switch for it,
 * so this extension adds the setting to the request when the user turned fast
 * mode on for the session. Off is the default, and anything unreadable is off:
 * the setting costs more, so it is never sent on a guess.
 *
 * The sessions live in `~/.orbit-pi/fast-mode.json` (`{ "<session id>": true }`),
 * written by Orbit and read here on every request, so the switch takes effect on
 * the next request without a restart. A subagent has a session of its own and
 * stays at the standard speed.
 *
 * `models.json` lists the models with a fast rate, and how many times the
 * standard usage each one takes. Orbit embeds the same file to decide when to
 * show the switch and what it says. Sources, read 2026-12-23:
 * - `openai-codex`: https://learn.chatgpt.com/docs/pricing (included usage)
 * - `openai`: https://developers.openai.com/api/docs/pricing?latest-pricing=fast
 */

import fs from "node:fs";
import os from "node:os";
import path from "node:path";

/** `fast` is the newer name, but pi's Codex pricing only knows this one. */
const FAST_TIER = "priority";

const MODELS = JSON.parse(fs.readFileSync(new URL("./models.json", import.meta.url), "utf8"));

/** Resolved per call so a test `HOME` is honored. */
function storePath() {
  return path.join(os.homedir(), ".orbit-pi", "fast-mode.json");
}

export function isFastSession(sessionId, filePath = storePath()) {
  if (!sessionId) return false;
  try {
    const sessions = JSON.parse(fs.readFileSync(filePath, "utf8"));
    return Object.hasOwn(sessions, sessionId) && sessions[sessionId] === true;
  } catch {
    return false;
  }
}

/** An extra account is `<provider>~<slug>` and has its provider's models. */
export function supportsFast(model) {
  const provider = String(model?.provider ?? "").split("~", 1)[0];
  return Object.hasOwn(MODELS, provider) && Object.hasOwn(MODELS[provider], model.id);
}

/** The cost at the fast rate: twice the standard price, as in pi's own table. */
function atFastRate(cost) {
  const [input, output, cacheRead, cacheWrite] = [
    cost.input,
    cost.output,
    cost.cacheRead,
    cost.cacheWrite,
  ].map((part) => (part ?? 0) * 2);
  return { ...cost, input, output, cacheRead, cacheWrite, total: input + output + cacheRead + cacheWrite };
}

export default function activate(pi) {
  /** The fast request in flight, with the tier OpenAI reported for it. */
  let request;

  pi.on("before_provider_request", (event, ctx) => {
    request = undefined;
    if (!supportsFast(ctx?.model)) return undefined;
    if (!isFastSession(ctx.sessionManager?.getSessionId?.())) return undefined;
    request = { api: ctx.model.api, tier: undefined };
    return { ...event.payload, service_tier: FAST_TIER };
  });

  pi.on("provider_stream_event", (event) => {
    const tier = request && event.data?.response?.service_tier;
    if (typeof tier === "string") request.tier = tier;
  });

  // Codex answers "default" for a request it served fast. pi allows for that
  // when it set the tier itself, but cannot see one added here, so it would show
  // half the cost. Elsewhere the answer is the tier that was billed, and pi has
  // already priced it.
  pi.on("message_end", (event) => {
    const { message } = event;
    if (message?.role !== "assistant" || !request) return undefined;
    const { api, tier } = request;
    request = undefined;
    if (api !== "openai-codex-responses" || tier === FAST_TIER || !message.usage?.cost) {
      return undefined;
    }
    return {
      message: { ...message, usage: { ...message.usage, cost: atFastRate(message.usage.cost) } },
    };
  });
}
