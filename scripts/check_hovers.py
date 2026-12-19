#!/usr/bin/env python3
"""Fail if a control's hover or press swaps on one frame instead of fading.

The design system's motion contract says every hover and press fades
(`DESIGN.md` §Motion System). GPUI's own `.hover(…)` and `.active(…)` styles
have no notion of time, so a call site that uses one snaps beside neighbours
that do not. The fading layer is the only place allowed to call them, for
Reduce Motion, where an instant swap is the point:

* a control that already carries its resting look: `.lift(&theme, Lift::…)`,
  then `.pressed_state(…)` or `.pressed()`;
* a control whose two ends the caller names: `motion::hover` / `motion::fade`.

* a child that answers its parent's hover, such as an icon in a button or an
  action hidden in a row: `motion::follow_group`, never `.group_hover(…)`.

Run from the repo root:

    python3 scripts/check_hovers.py

Exit status 1 on a violation.
"""
import os
import re
import sys

ROOT = "crates/orbit-pi/src"
# The layer itself: its Reduce Motion path.
LAYER = "motion/"

# A style closure (`.hover(|s| …)`, `.active(move |s| …)`), on one line or
# wrapped. `.active(true)` on a tab or a chip is a setter, not a style.
SNAP = re.compile(r"\.(hover|active)\(\s*(?:move\s+)?\||\.(group_hover|group_active)\(")
TEST_MOD = re.compile(r"^[ \t]*#\[cfg\(test\)\]\s*\n[ \t]*mod\s+\w+\s*\{", re.M)
COMMENT = re.compile(r"^[ \t]*//.*$", re.M)


def blank(text, start, end):
    """Erase a span but keep its newlines, so line numbers stay true."""
    return text[:start] + re.sub(r"[^\n]", " ", text[start:end]) + text[end:]


def without_tests(text):
    """Blank each inline `#[cfg(test)] mod … { … }` body, brace-matched."""
    at = 0
    while m := TEST_MOD.search(text, at):
        depth, i = 1, m.end()
        while i < len(text) and depth:
            depth += {"{": 1, "}": -1}.get(text[i], 0)
            i += 1
        text = blank(text, m.start(), i)
        at = i
    return text


def main():
    found = 0
    for base, _, files in os.walk(ROOT):
        for name in sorted(files):
            path = os.path.join(base, name)
            rel = os.path.relpath(path, ROOT).replace(os.sep, "/")
            if not name.endswith(".rs") or name.endswith("_tests.rs"):
                continue
            if rel.startswith(LAYER):
                continue
            with open(path, encoding="utf-8") as f:
                text = f.read()
            text = COMMENT.sub("", text)
            text = without_tests(text)
            for m in SNAP.finditer(text):
                line = text.count("\n", 0, m.start()) + 1
                print(
                    f"{path}:{line}: `.{m[1] or m[2]}(…)` swaps on one frame — "
                    "use `.lift(…)`, `motion::hover` / `motion::fade` or `motion::follow_group`"
                )
                found += 1
    print(f"hover check: {found} one-frame hovers or presses")
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
