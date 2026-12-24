# Built-in question tool: design

Approved 2026-12-25.

## Why

Orbit has a question panel above the composer, but nothing opens it unless the
person has separately installed and enabled a pi extension that registers a
question tool. Without one, an agent that needs a choice writes it as prose.
Every session should have the tool, with no change to pi's own settings.

## Goals

- `ask_user_question` in every local and SSH session.
- Works in Plan, Ask and Build, and in every access mode, with no approval first.
- A question tool the person already uses keeps working, with no conflict.

**Not goals:** turning Markdown lists into buttons, a Settings switch, questions
from subagents (they have no one to ask), changes to the panel.

**Limit:** the model still decides whether to call the tool.

## Approaches

1. **Our own small extension (picked).** Speaks the `select` / `input` exchange
   the panel already answers, and ships like Orbit's other extensions.
2. Vendor `@juicesharp/rpiv-ask-user-question`. Most of it is a terminal UI
   Orbit cannot show, and it brings dependencies.
3. Read options out of the reply's Markdown. That guesses what is a question,
   against hard rule 5.

## Design

- **Tool.** 1–4 questions, each with `question`, optional `header`, 2–6
  `options` (`label`, optional `description` and `preview`) and optional
  `multiSelect`. Blank or repeated questions and labels are an error the model
  can correct, since answers are matched by question text and label.
- **Exchange.** Per question, in order: `select` with numbered rows plus a last
  "Type something." row, then `input` if that row is chosen; or one `input`
  answered with `1,3` or typed text for multi-select (a typed number that could
  pass for a row is sent in quotes). This is the exchange
  `AskReplayState` replays.
- **Result.** The text `ask.rs` already reads: `User has answered your
  questions: "Q"="A". … You can now continue with the user's answers in mind.`,
  or `User declined to answer questions`. An empty answer reads `(no answer)`.
- **One at a time.** The tool runs sequentially, because Orbit tracks one
  questionnaire. Stopping the run dismisses the question.
- **When to use it.** The prompt guidelines say: for a decision the agent cannot
  make itself, and when a skill or instruction says to stop and wait for the
  user's choice; group questions into one call.
- **Duplicates.** Registered on `session_start`, and only when no
  `ask_user_question`, `ask_question` or `ask_user` tool exists.
- **Trust.** Orbit sets `ORBIT_ASK_EXTENSION` to the entry point (or `""`). The
  guard skips its prompt and the workflow extension keeps the tool in Plan / Ask
  only when pi reports that path as the tool's single source. Permission rules
  are checked first, as for the review tools.
- **Reach.** Loaded locally and through the SSH bundle; not forwarded to
  subagents.
