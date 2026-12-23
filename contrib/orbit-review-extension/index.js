/**
 * Orbit review comments (pi extension).
 *
 * Orbit loads this file with `pi --extension <path>`. It gives the agent four
 * tools over the comment threads on lines of code (tools.js), and Orbit the
 * `/orbit-review-state` command for Resolve and Reopen, which pi runs without
 * starting a turn. Threads are derived from the session (threads.js); there is
 * no second store.
 */

import { registerTools } from "./tools.js";

export default function activate(pi, overrides = {}) {
	const threads = registerTools(pi, overrides);

	pi.registerCommand("orbit-review-state", {
		description: "Resolve or reopen a review comment thread",
		handler: async (args, ctx) => {
			const state = parseState(args);
			if (!state || !threads(ctx).some((thread) => thread.id === state.thread)) return;
			pi.appendEntry("orbit:review", { v: 1, thread: state.thread, resolved: state.resolved });
		},
	});
}

/** `{"thread":"r…","resolved":true}`, or `null`. */
function parseState(args) {
	try {
		const state = JSON.parse(args);
		return typeof state?.thread === "string" && typeof state.resolved === "boolean" ? state : null;
	} catch {
		return null;
	}
}
