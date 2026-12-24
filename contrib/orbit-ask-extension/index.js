/**
 * Orbit questions (pi extension).
 *
 * Orbit loads this file with `pi --extension <path>`. It gives the agent
 * `ask_user_question`, which Orbit shows as a panel above the composer.
 *
 * The panel (crates/orbit-pi/src/ask.rs) reads the questions from the call's
 * arguments, then answers the dialogs below one by one, so three things are a
 * contract with it: the argument names, the order of the dialogs, and the
 * wording of the result. `@juicesharp/rpiv-ask-user-question` speaks the same
 * one, and stays in charge when the person has it (see `QUESTION_TOOLS`).
 */

export const ASK_TOOL = "ask_user_question";

/** Every name Orbit's panel answers to (`is_ask_tool` in ask.rs). */
const QUESTION_TOOLS = [ASK_TOOL, "ask_question", "ask_user"];

const MAX_QUESTIONS = 4;
const MIN_OPTIONS = 2;
const MAX_OPTIONS = 6;

const DECLINED = "User declined to answer questions";
const NO_ANSWER = "(no answer)";

const PARAMETERS = {
	type: "object",
	required: ["questions"],
	properties: {
		questions: {
			type: "array",
			minItems: 1,
			maxItems: MAX_QUESTIONS,
			description: "The questions to ask, together.",
			items: {
				type: "object",
				required: ["question", "options"],
				properties: {
					question: { type: "string", description: "The full question, ending with a question mark." },
					header: { type: "string", description: "A label of one or two words, such as Format." },
					multiSelect: { type: "boolean", description: "Whether several options may be chosen. Default false." },
					options: {
						type: "array",
						minItems: MIN_OPTIONS,
						maxItems: MAX_OPTIONS,
						items: {
							type: "object",
							required: ["label"],
							properties: {
								label: { type: "string", description: "The choice, in one to five words." },
								description: { type: "string", description: "What choosing it means." },
								preview: { type: "string", description: "Markdown to compare, such as a mockup or code. Single choice only." },
							},
						},
					},
				},
			},
		},
	},
};

export default function activate(pi) {
	// Extensions the person installed have loaded by now, so theirs wins and pi
	// reports no conflict. This also runs again when the session changes.
	pi.on("session_start", () => {
		const names = pi.getAllTools().map((tool) => tool?.name);
		if (QUESTION_TOOLS.some((name) => names.includes(name))) return;
		pi.registerTool({
			name: ASK_TOOL,
			label: "Ask",
			description: `Ask the user up to ${MAX_QUESTIONS} questions with ${MIN_OPTIONS} to ${MAX_OPTIONS} options each, and wait for the answers. The user can always type their own answer instead, so never add an "Other" option. Put the option you recommend first and end its label with "(Recommended)".`,
			promptSnippet: "Ask the user to choose between options, and wait for the answer",
			promptGuidelines: [
				`Use ${ASK_TOOL} instead of listing choices in your reply when you need a decision only the user can make, and whenever a skill or instruction says to stop and wait for the user's choice or approval.`,
				`Ask related questions in one ${ASK_TOOL} call. Do not use it for what you can find out yourself or settle with a sensible default.`,
			],
			parameters: PARAMETERS,
			// Orbit follows one questionnaire at a time.
			executionMode: "sequential",
			async execute(_id, { questions }, signal, _onUpdate, ctx) {
				if (!ctx?.hasUI) throw new Error("There is no one to ask here. Put the question in your reply instead.");
				const problem = invalid(questions);
				if (problem) throw new Error(problem);
				const segments = [];
				for (const question of questions) {
					const answer = await askOne(ctx.ui, question, { signal });
					if (answer === undefined) return result(DECLINED);
					segments.push(`"${question.question}"="${answer.trim() || NO_ANSWER}".`);
				}
				return result(`User has answered your questions: ${segments.join(" ")} You can now continue with the user's answers in mind.`);
			},
		});
	});
}

function result(text) {
	return { content: [{ type: "text", text }], details: {} };
}

/** Why Orbit could not show these questions or match their answers, if so. */
function invalid(questions) {
	if (!Array.isArray(questions) || questions.length < 1 || questions.length > MAX_QUESTIONS) {
		return `Ask 1 to ${MAX_QUESTIONS} questions in one call.`;
	}
	const asked = new Set();
	for (const { question, options } of questions) {
		if (typeof question !== "string" || !question.trim()) return "Every question needs text.";
		if (asked.has(question)) return `"${question}" is asked twice. Word each question differently.`;
		asked.add(question);
		if (!Array.isArray(options) || options.length < MIN_OPTIONS || options.length > MAX_OPTIONS) {
			return `"${question}" needs ${MIN_OPTIONS} to ${MAX_OPTIONS} options.`;
		}
		const labels = options.map((option) => option?.label);
		if (labels.some((label) => typeof label !== "string" || !label.trim()) || new Set(labels).size < labels.length) {
			return `Every option of "${question}" needs its own label.`;
		}
	}
	return undefined;
}

/** One question's answer as text, or `undefined` when it was dismissed. */
async function askOne(ui, { question, header, options, multiSelect }, dialog) {
	const title = header ? `[${header}] ${question}` : question;
	const rows = options.map(({ label, description }, ix) =>
		`${ix + 1}. ${label}${description ? ` — ${description}` : ""}`);

	if (multiSelect) {
		const typed = await ui.input(`${title}\n\n${rows.join("\n")}`, "1,3", dialog);
		if (typeof typed !== "string") return undefined;
		const picks = typed.split(/[,\s]+/).filter(Boolean);
		// Anything but numbers of options is an answer in the user's own words.
		if (!picks.every((pick) => /^\d+$/.test(pick) && options[pick - 1])) return typed;
		return [...new Set(picks.map((pick) => options[pick - 1].label))].join(", ");
	}

	const chosen = await ui.select(title, [...rows, `${rows.length + 1}. Type something.`], dialog);
	// Orbit answers with the row's number and a label in its own language.
	const row = Number.parseInt(chosen, 10);
	if (row === rows.length + 1) return ui.input(title, "", dialog);
	return options[row - 1]?.label;
}
