# Built-in Question Tool Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Every Orbit session has an `ask_user_question` tool that opens the existing question panel.

**Architecture:** A bundled pi extension registers the tool and speaks the `select` / `input` exchange `ask.rs` already answers. The guard and workflow extensions trust it by entry point, as they do the review tools.

**Tech Stack:** pi extension API (plain ESM JavaScript), `node --test`, Rust.

**Spec:** `docs/superpowers/specs/2026-12-25-ask-extension-design.md`

## Global Constraints

- No new dependency; pi's settings are never written.
- 1–4 questions, 2–6 options.
- The panel and `ask.rs` parsing stay as they are.
- Commit by path: another session may be working in this checkout.

## Review Focus

- The person installed their own question tool: ours stays out (Task 1).
- The run is stopped while a question is open: the tool ends as declined (Task 1).
- Two questions with the same text: rejected with a reason (Task 1).
- A foreign tool named `ask_user_question` in Plan mode: still blocked (Task 2).
- `ORBIT_ASK_EXTENSION` inherited from Orbit's own environment: overwritten (Task 3).

### Task 1: The extension

**Files:** Create `contrib/orbit-ask-extension/{index.js,index.test.mjs,package.json}`

**Produces:** `export const ASK_TOOL = "ask_user_question"`; default `activate(pi)`.

- [ ] Write failing tests for: registration on `session_start` only when no question tool exists; option, typed, multi-select and empty answers and their exact result text; dismissal; the abort signal reaching each dialog; blank and repeated questions and labels rejected; no UI is an error.
- [ ] Run `node --test contrib/orbit-ask-extension/*.test.mjs`: FAIL.
- [ ] Implement, with `executionMode: "sequential"`.
- [ ] Run again: PASS.

### Task 2: Trust in the guard and workflow extensions

**Files:** Modify `contrib/orbit-{guard,workflow}-extension/{policy.js,index.js}` and their tests.

**Produces:** guard `isAskTool(toolName, tools, expectedPath)`; workflow `provenAskTools(tools, expectedPath)`.

- [ ] Write failing tests: our tool passes in supervised, Plan and Ask; the same name from another path is asked about or blocked; a deny rule still blocks ours.
- [ ] Implement with `registeredFrom` / `provenTools`. Run both suites: PASS.

### Task 3: Loading

**Files:** Modify `crates/orbit-pi/src/bundled_extensions.rs`, `contrib/orbit-remote-extension/{index.mjs,index.test.mjs}`

**Consumes:** `ORBIT_ASK_EXTENSION`, read by Task 2.

- [ ] Write failing tests: the extension is in `extension_paths()` and `remote_assets()` but not `guardrails_json()`; the variable is `""` when missing or relative; the remote entry registers the tool and clears the variable for subagents.
- [ ] Implement. Run `cargo test -p orbit-pi --bin orbit-pi bundled_extensions` and the remote suite: PASS.

### Task 4: Docs and a live check

- [ ] Update `INTENT.md`, `README.md`, `CHANGELOG.md`, `docs/agent-reference.md`.
- [ ] Run all four `node --test` suites, `cargo clippy -p orbit-pi --all-targets -- -D warnings`, `git diff --check`.
- [ ] Run a real `pi --mode rpc` with the bundled extensions, prompt it to ask, answer over RPC and check the result.
- [ ] Commit by path.
