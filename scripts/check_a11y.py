#!/usr/bin/env python3
"""Fail if an icon-only control has no name for a screen reader.

Text names itself: GPUI reports what a control shows. A control that shows only
a glyph needs a name, and `.tip(…)` gives it one along with the tooltip
(`.aria_label(…)` where a tooltip would be wrong). This looks at every
`IconButton`, `icon_button_frame` and `quiet_icon_button`, from the constructor
to the end of its statement — or of its block, when it is kept in a variable.

Switches and dialogs need no check: their constructors take the name.
`app/a11y_tests.rs` reads the real tree and covers the rest.

Run from the repo root:

    python3 scripts/check_a11y.py

Exit status 1 on a violation.
"""
import os
import re
import sys

from check_hovers import COMMENT, ROOT, without_tests

ICON_ONLY = re.compile(r"\b(IconButton::(?:new|glyph)|icon_button_frame|quiet_icon_button)\(")
NAMED = re.compile(r"\.(tip|labelled_tip|aria_label)\(")
BOUND = re.compile(r"\blet\s+(?:mut\s+)?\w+(?:\s*:\s*[^=;]+)?\s*=\s*[^;]*$")
# The frames' own definitions, and the components built on them.
LAYER = {"ui/button.rs", "ui/chrome.rs"}


def end_of(text, start, whole_block):
    """Where the expression at `start` ends: its `;` or enclosing bracket.

    A bracket closed by `};` ends a branch of `let x = if … { … };`, and what
    follows may still name `x`.
    """
    depth = 0
    for i in range(start, len(text)):
        c = text[i]
        if c in "([{":
            depth += 1
        elif c in ")]}":
            depth -= 1
            if depth < 0 and c == "}" and text[i + 1 :].lstrip().startswith(";"):
                whole_block = True
            elif depth < 0 and (not whole_block or c == "}"):
                return i
            depth = max(depth, 0)
        elif c == ";" and depth == 0 and not whole_block:
            return i
    return len(text)


def main():
    found = 0
    for base, _, files in os.walk(ROOT):
        for name in sorted(files):
            path = os.path.join(base, name)
            rel = os.path.relpath(path, ROOT).replace(os.sep, "/")
            if not name.endswith(".rs") or name.endswith("_tests.rs") or rel in LAYER:
                continue
            with open(path, encoding="utf-8") as f:
                text = without_tests(COMMENT.sub("", f.read()))
            for m in ICON_ONLY.finditer(text):
                statement = max(text.rfind(c, 0, m.start()) for c in ";{}")
                bound = BOUND.search(text[statement + 1 : m.start()])
                if NAMED.search(text, m.start(), end_of(text, m.start(), bool(bound))):
                    continue
                line = text.count("\n", 0, m.start()) + 1
                print(f"{path}:{line}: `{m[1]}` has no name — give it `.tip(…)`")
                found += 1
    print(f"accessibility check: {found} unnamed icon-only controls")
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
