import assert from "node:assert/strict";
import { test } from "node:test";
import { ERROR_TEXT, errorMessage } from "./relay.js";

// Same order as `ErrorCode` in crates/orbit-pi/src/computer_use/wire.rs.
const RUST_ORDER = [
  "not_granted", "window_gone", "permission_screen", "permission_ax", "permission_events",
  "blocked", "unsupported_by_app", "not_running", "paused", "in_use", "timeout", "cancelled", "internal",
];

test("error table matches the Rust order", () => {
  assert.deepEqual(Object.keys(ERROR_TEXT), RUST_ORDER);
});

test("not_running maps to its text", () => {
  assert.equal(errorMessage("not_running"), "The app is not running. Call open_application first.");
});

test("paused and in_use map to their texts", () => {
  assert.equal(errorMessage("paused"), "The person moved the mouse, so control is paused. Wait until they press Resume.");
  assert.equal(errorMessage("in_use"), "Another chat is controlling this. Ask the person to stop it there first.");
});
