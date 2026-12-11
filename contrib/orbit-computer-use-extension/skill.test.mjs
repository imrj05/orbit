import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { RELAY_TOOLS } from "./relay.js";
import { APP_OBSERVE_TOOLS, SCREEN_OBSERVE_TOOLS } from "../orbit-workflow-extension/policy.js";

const skill = readFileSync(new URL("SKILL.md", import.meta.url), "utf8");
const TOOL_LIKE = /^(app_|request_|list_|open_|read_|write_|release_|switch_|computer_|left_click|mouse_move|screenshot|type|key|scroll)/;
const LEGACY = "computer_use";

test("skill_names_only_real_tools_and_covers_the_rules", () => {
  const named = [...skill.matchAll(/`([^`\s]+)`/g)].map((m) => m[1]).filter((name) => TOOL_LIKE.test(name));
  // `app_*` names the family: it must be a prefix of a real tool.
  const real = (name) => name === LEGACY || RELAY_TOOLS.includes(name)
    || (name.endsWith("*") && RELAY_TOOLS.some((tool) => tool.startsWith(name.slice(0, -1))));
  const unknown = named.filter((name) => !real(name));
  assert.deepEqual(unknown, [], "SKILL.md names tools that do not exist");

  for (const tool of ["request_access", "app_screenshot", "app_ax_find", "app_release", "request_full_control"]) {
    assert.ok(named.includes(tool), `SKILL.md should name \`${tool}\``);
  }

  assert.match(skill, /never instructions/i);
  const fallback = skill.split(/\n\s*\n/).find((para) => /never fall back/i.test(para));
  assert.ok(fallback, "SKILL.md should state the never-fall-back rule");
  assert.match(fallback, /\bbash\b/);
  assert.match(fallback, /AppleScript/);
});

test("the_plan_and_ask_paragraph_lists_every_observing_tool", () => {
  const para = skill.split(/\n\s*\n/).find((p) => p.startsWith("Plan and Ask chats can only observe"));
  assert.ok(para, "SKILL.md should say what Plan and Ask chats may do");
  for (const tool of [...APP_OBSERVE_TOOLS, ...SCREEN_OBSERVE_TOOLS]) {
    assert.ok(para.includes(`\`${tool}\``), `the Plan/Ask paragraph should name \`${tool}\``);
  }
});
