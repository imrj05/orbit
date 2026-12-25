/**
 * Orbit's access-mode guard (pi extension).
 *
 * Orbit loads this file with `pi --extension <path>` on every session it
 * spawns. It hooks pi's `tool_call` event — which runs after a tool call is
 * proposed and can block it — and, for any mutating call the active access
 * mode does not auto-approve, asks the user through `ctx.ui.select()`. In RPC
 * mode that becomes an `extension_ui_request`; Orbit renders it as an inline
 * bar above the composer and answers it over stdin.
 *
 * The offered options are Allow once / Always allow this tool / Deny, except
 * for tools whose risk depends on their arguments (`bash`, MCP tools, custom
 * extension tools): those get Allow once / Deny only, because "always allow
 * bash" would hand over every future command rather than the one on screen.
 * "Always allow" is recorded per mode in `~/.orbit-pi/access-allow.json`. The
 * mode lives in `~/.orbit-pi/access.json` and is read fresh on every tool
 * call, so a change in Orbit re-arms live sessions with no restart. See
 * `policy.js` for the decision table.
 *
 * Settings → Permissions writes `~/.orbit-pi/access-rules.json`, which is the
 * finer-grained half: a rule can allow, ask or deny one tool family for one
 * scope (every session, main sessions, or a named subagent) when the call's
 * command / path / URL matches a glob. It is read fresh here on every call, and
 * a `deny` rule blocks without prompting — the model is told which rule matched
 * rather than being asked to approve around it.
 *
 * Orbit's own `computer_use` tool is not asked about here: it confirms every
 * call itself, in pi and again in its native helper. Only the registration
 * from the entry point Orbit names in `ORBIT_COMPUTER_USE_EXTENSION` counts
 * (see `isSelfGated`); a rule can still ask or deny it.
 *
 * Orbit's review comment tools are not asked about either, on the same terms:
 * only the registration from `ORBIT_REVIEW_EXTENSION` (see `isReviewTool`).
 * `review_comment` quotes a file, so a rule on reading that file covers it too.
 * Nor is its question tool, from `ORBIT_ASK_EXTENSION` (see `isAskTool`).
 *
 * With the sandbox on (`~/.orbit-pi/sandbox.json`, macOS), commands run confined
 * and leaving it is asked about here in every mode, Full access included, as is
 * an edit outside the project, or a site a command connects to. No rule allows
 * these in advance; a `deny` rule still refuses the command. See `sandbox-tool.js`.
 * Everyday git is the exception (`plain-git.js`): it leaves unasked wherever the
 * mode or a rule lets the command itself run.
 *
 * Fail-safe: if no UI is available to confirm (print/json mode) or the prompt
 * throws/returns nothing, the call is blocked rather than allowed.
 */
import {
  OPTION_ALLOW_ONCE,
  OPTION_ALWAYS_ALLOW,
  OPTION_DENY,
  WITHDRAWN,
  addToAllowlist,
  ceilingAllows,
  ceilingBlockReason,
  classify,
  commentedPaths,
  confirmOptions,
  decide,
  formatTitle,
  grantable,
  isAskTool,
  isReviewTool,
  isSelfGated,
  matchText,
  readAllowlist,
  readMode,
  readRules,
  ruleDecision,
  summarize,
} from "./policy.js";
import { createSandbox } from "./sandbox-tool.js";

/**
 * Prompts are serialized: pi can preflight several sibling tool calls from one
 * assistant message, and Orbit renders one approval at a time. Chaining the
 * prompts guarantees each is answered before the next is shown, instead of a
 * second request arriving while the first is open and being auto-cancelled.
 */
let promptChain = Promise.resolve();

function serializePrompt(run) {
  const result = promptChain.then(run, run);
  // Keep the chain alive regardless of how the individual prompt settles.
  promptChain = result.then(
    () => undefined,
    () => undefined,
  );
  return result;
}

/** pi's tool registry with provenance; an older or failing pi grants nothing. */
function registeredTools(pi) {
  try {
    return typeof pi.getAllTools === "function" ? pi.getAllTools() : [];
  } catch {
    return [];
  }
}

/**
 * Ask in Orbit's approval bar; no answer reads as no. `signal` says that nobody
 * waits for the answer any more, which takes the question away.
 */
async function ask(ctx, title, options, signal) {
  if (!ctx?.hasUI) return undefined;
  try {
    return await serializePrompt(async () => {
      if (signal?.aborted) return undefined;
      const withdraw = () => ctx.ui.setStatus?.(WITHDRAWN, title);
      signal?.addEventListener("abort", withdraw, { once: true });
      try {
        return await ctx.ui.select(title, options, { signal });
      } finally {
        signal?.removeEventListener("abort", withdraw);
      }
    });
  } catch {
    return undefined;
  }
}

export default function activate(pi, options) {
  const sandbox = createSandbox(pi, { ...options, ask });
  pi.on("session_start", (_event, ctx) => sandbox.start(ctx));
  pi.on("before_agent_start", (_event, ctx) => sandbox.prepare(ctx));
  pi.on("session_shutdown", () => sandbox.stop());

  pi.on("tool_call", async (event, ctx) => {
    const mode = readMode();
    const tool = String(event.toolName ?? "");

    // A child session carries the ceiling its agent's tool list implies. This
    // runs before any prompt: a tier is not something the user can approve
    // away, and a json-mode child has nobody to ask anyway. It also runs before
    // a rule, so no rule can widen a child past what its agent may use.
    const ceiling = process.env.ORBIT_SUBAGENT_CEILING;
    if (ceiling && !ceilingAllows(ceiling, tool)) {
      const agent = process.env.ORBIT_SUBAGENT_AGENT ?? "";
      return { block: true, reason: ceilingBlockReason(ceiling, tool, agent) };
    }

    const rules = readRules();
    if (rules === null) {
      return { block: true, reason: "Blocked: Orbit permission rules are unreadable or invalid. Repair access-rules.json before running tools." };
    }
    const tools = registeredTools(pi);
    const agent = process.env.ORBIT_SUBAGENT_AGENT ?? null;

    // Before the mode: the sandbox is what makes Full access safe to leave
    // running, so what crosses it is asked about there too.
    const kind = classify(tool);
    const crossing = sandbox.verdict(tool, kind, event.input);
    if (crossing) {
      if (ruleDecision(rules, agent, tool, kind, event.input) === "deny") {
        return { block: true, reason: `Blocked by an Orbit permission rule: ${tool} ${matchText(tool, event.input)}` };
      }
      if (crossing.plain && decide(mode, tool, readAllowlist(mode), { rules, agent, input: event.input }) === "allow") {
        sandbox.approve(event.toolCallId, crossing.plain);
        return;
      }
    }
    if (crossing?.block || crossing?.ask) {
      if (crossing.block) return { block: true, reason: crossing.block };
      if (!ctx?.hasUI) {
        return { block: true, reason: "Blocked: this needs the user's approval to go outside the sandbox, and there is no one to ask here" };
      }
      const title = formatTitle(crossing.ask, crossing.detail);
      const answers = crossing.options ?? [OPTION_ALLOW_ONCE, OPTION_DENY];
      const answer = await ask(ctx, title, answers);
      if (answer === OPTION_DENY || !answers.includes(answer)) return { block: true, reason: "Denied in Orbit" };
      sandbox.approve(event.toolCallId, crossing.allows, answer);
      return;
    }

    const readPaths = commentedPaths(tool, event.input, ctx?.cwd);
    const decision = decide(mode, tool, readAllowlist(mode), {
      rules,
      agent,
      readPaths,
      input: event.input,
      selfGated: isSelfGated(tool, tools, process.env.ORBIT_COMPUTER_USE_EXTENSION)
        || isReviewTool(tool, tools, process.env.ORBIT_REVIEW_EXTENSION)
        || isAskTool(tool, tools, process.env.ORBIT_ASK_EXTENSION),
    });
    if (decision === "allow") return;

    // A rule that denies is not a prompt: it is the user's answer already
    // given, so it blocks with the reason the model can act on.
    if (decision === "deny") {
      const unread = readPaths.length > 0
        && ruleDecision(rules, agent, "read", "read", null, readPaths) === "deny";
      const call = unread ? `read ${readPaths[0]}` : `${tool} ${matchText(tool, event.input)}`;
      return { block: true, reason: `Blocked by an Orbit permission rule: ${call}` };
    }

    // No UI (print / json mode): there is no way to ask, so deny rather than
    // silently run a mutating tool the current mode wants confirmed.
    if (!ctx?.hasUI) {
      return { block: true, reason: "Blocked: Orbit has no UI to confirm this action" };
    }

    const title = formatTitle(tool, summarize(tool, event.input));
    const choice = await ask(ctx, title, confirmOptions(tool));

    if (choice === OPTION_ALWAYS_ALLOW && grantable(tool)) {
      addToAllowlist(mode, tool);
      return;
    }
    if (choice === OPTION_ALLOW_ONCE) return;
    return { block: true, reason: "Denied in Orbit" };
  });
}
