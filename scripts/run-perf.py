#!/usr/bin/env python3
"""Measure Orbit's frame times, the same way every time.

    cargo build -p orbit-pi
    python3 scripts/run-perf.py --save before.json
    # make the change, build again
    python3 scripts/run-perf.py --compare before.json

Each run opens a debug build in a throwaway home folder, with a stand-in for
`pi` (`scripts/perf_fixture.py`), and drives four interactions: a streaming
reply, a transcript scroll, typing in the command palette and dragging the
sidebar divider (`crates/orbit-pi/src/app/perf_script.rs`). A run takes about
half a minute. Leave the window in front and the pointer outside it: macOS and
GPUI slow down a window that is not active, and those runs are refused.

The tables are Markdown, for a pull request or `docs/performance-baseline.md`.
"""
import argparse
import json
import os
import platform
import shlex
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
FIXTURE = ROOT / "scripts" / "perf_fixture.py"
SCENARIOS = {
    "stream": "Stream a reply",
    "scroll": "Scroll 10,000 messages",
    "palette": "Type in the palette",
    "divider": "Drag the sidebar divider",
}
RUN_TIMEOUT = 75
# Two sets of runs of one build differ by up to about 0.3 ms.
SMALLEST_CHANGE_MS = 1.0


def command(*argv: str) -> str:
    try:
        done = subprocess.run(argv, cwd=ROOT, capture_output=True, text=True, check=False)
    except FileNotFoundError:
        return ""
    return done.stdout.strip()


def machine() -> dict:
    """What the numbers depend on. No host or user name."""
    chip = command("sysctl", "-n", "machdep.cpu.brand_string") or platform.processor()
    mac = platform.mac_ver()[0]
    changed = bool(command("git", "status", "--porcelain", "--untracked-files=no"))
    return {
        "chip": chip or platform.machine(),
        "os": f"macOS {mac}" if mac else f"{platform.system()} {platform.release()}",
        "commit": command("git", "rev-parse", "--short=8", "HEAD") + (" + local changes" if changed else ""),
    }


def run_once(binary: Path, size: tuple[int, int]) -> list[dict]:
    with tempfile.TemporaryDirectory(prefix="orbit-perf-") as folder:
        home = Path(folder)
        agent = home / ".pi" / "agent"
        agent.mkdir(parents=True)
        state = home / ".orbit-pi"
        state.mkdir()
        project = home / "project"
        project.mkdir()
        # Orbit asks about every new workspace, in a dialog over the chat. The
        # fixture has no project settings, so the answer here is no.
        trust = {"version": 1, "decisions": {f"local:{project.resolve()}": False}}
        (state / "project-trust.json").write_text(json.dumps(trust))
        window = dict(x=60, y=60, width=size[0], height=size[1], maximized=False, fullscreen=False)
        (state / "window.json").write_text(json.dumps(window))
        pi = home / "pi"
        pi.write_text(f'#!/bin/sh\nexec {shlex.quote(sys.executable)} {shlex.quote(str(FIXTURE))} "$@"\n')
        pi.chmod(0o755)
        env = os.environ | {
            "HOME": str(home),
            "USERPROFILE": str(home),
            "PI_BIN": str(pi),
            "PI_CODING_AGENT_DIR": str(agent),
            "ORBIT_PERF_SCRIPT": "1",
        }
        env.pop("ORBIT_PERF", None)
        try:
            done = subprocess.run(
                [str(binary)], cwd=project, env=env, capture_output=True, text=True,
                timeout=RUN_TIMEOUT, check=False,
            )
        except subprocess.TimeoutExpired:
            raise SystemExit(f"The run did not finish in {RUN_TIMEOUT} seconds.") from None
        report = state / "perf.jsonl"
        rows = [json.loads(line) for line in report.read_text().splitlines()] if report.exists() else []
    if done.returncode != 0:
        raise SystemExit("The run failed:\n" + "\n".join(done.stderr.splitlines()[-8:]))
    missing = [name for name in SCENARIOS if name not in {row["label"] for row in rows}]
    if missing:
        raise SystemExit(f"The run recorded nothing for: {', '.join(missing)}. Is this a debug build?")
    inactive = [row["label"] for row in rows if row["inactive_frames"]]
    if inactive:
        raise SystemExit(
            f"Orbit's window was not in front during: {', '.join(inactive)}. "
            "Start again and leave it in front."
        )
    return rows


def missed_share(row: dict) -> float:
    return 100 * row["slow_frames"] / row["frames"]


def totals(runs: list[list[dict]]) -> dict:
    """The middle run for each number, with the spread of p95 across the runs."""
    result = {}
    for name in SCENARIOS:
        rows = [row for run in runs for row in run if row["label"] == name]
        middle = lambda key: statistics.median(row[key] for row in rows)  # noqa: E731
        keys = [row["latency_p95_ms"] for row in rows if row["latency_p95_ms"] is not None]
        result[name] = {
            "frames": middle("frames"),
            "p50": middle("p50_ms"),
            "p95": middle("p95_ms"),
            "p95_low": min(row["p95_ms"] for row in rows),
            "p95_high": max(row["p95_ms"] for row in rows),
            "worst": max(row["max_ms"] for row in rows),
            "missed": sum(row["slow_frames"] for row in rows),
            "of": sum(row["frames"] for row in rows),
            "missed_share": statistics.median(missed_share(row) for row in rows),
            "pause": max((row["longest_gap_ms"] or 0 for row in rows), default=0),
            "key_p95": statistics.median(keys) if keys else None,
        }
    return result


def table(result: dict) -> str:
    lines = [
        "| Interaction | p50 ms | p95 ms (range) | Worst ms | Missed / frames | Key to frame p95 ms | Longest pause ms |",
        "| --- | ---: | ---: | ---: | ---: | ---: | ---: |",
    ]
    for name, title in SCENARIOS.items():
        row = result[name]
        key = "—" if row["key_p95"] is None else f"{row['key_p95']:.1f}"
        pause = f"{row['pause']:.0f}" if row["pause"] else "—"
        lines.append(
            f"| {title} | {row['p50']:.2f} | {row['p95']:.2f} ({row['p95_low']:.2f}–{row['p95_high']:.2f}) "
            f"| {row['worst']:.1f} | {row['missed']} / {row['of']} | {key} | {pause} |"
        )
    return "\n".join(lines)


def comparison(before: dict, after: dict) -> str:
    """A change counts when the two sets of runs do not overlap and it is at least 1 ms."""
    lines = [
        "| Interaction | p95 before | p95 after | Change ms | Missed before | Missed after | Verdict |",
        "| --- | ---: | ---: | ---: | ---: | ---: | --- |",
    ]
    for name, title in SCENARIOS.items():
        old, new = before[name], after[name]
        if abs(new["p95"] - old["p95"]) < SMALLEST_CHANGE_MS:
            verdict = "no clear change"
        elif new["p95_low"] > old["p95_high"]:
            verdict = "slower"
        elif new["p95_high"] < old["p95_low"]:
            verdict = "faster"
        else:
            verdict = "no clear change"
        lines.append(
            f"| {title} | {old['p95']:.2f} | {new['p95']:.2f} | {new['p95'] - old['p95']:+.2f} "
            f"| {old['missed_share']:.1f}% | {new['missed_share']:.1f}% | {verdict} |"
        )
    return "\n".join(lines)


def self_test() -> int:
    def run(p95: float, slow: int) -> list[dict]:
        return [
            dict(label=name, frames=100, p50_ms=16.7, p95_ms=p95, max_ms=p95 + 1, slow_frames=slow,
                 longest_gap_ms=None, latency_p95_ms=None)
            for name in SCENARIOS
        ]

    before = totals([run(20.0, 0), run(20.4, 1), run(22.0, 2)])
    row = before["scroll"]
    assert (row["p95"], row["p95_low"], row["p95_high"]) == (20.4, 20.0, 22.0)
    assert (row["missed"], row["of"], row["missed_share"]) == (3, 300, 1.0)
    for p95, verdict in {
        (30.0, 30.5, 31.0): "slower",
        (17.0, 17.1, 17.2): "faster",
        (21.8, 22.5, 23.0): "no clear change",  # the runs overlap
        (22.1, 21.3, 21.2): "no clear change",
    }.items():
        assert comparison(before, totals([run(ms, 0) for ms in p95])).count(f"| {verdict} |") == 4, p95
    steady = totals([run(16.67, 0)])
    assert comparison(steady, totals([run(16.80, 0)])).count("| no clear change |") == 4
    assert "| — | — |" in table(before)
    print("run-perf: self-test passed")
    return 0


def window_size(text: str) -> tuple[int, int]:
    width, _, height = text.partition("x")
    return int(width), int(height)


def main() -> int:
    options = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    options.add_argument("--runs", type=int, default=3, help="how many times to repeat (default 3)")
    options.add_argument("--size", type=window_size, default=(1280, 800), help="window size, like 1280x800")
    options.add_argument("--binary", type=Path, default=ROOT / "target" / "debug" / "orbit-pi")
    options.add_argument("--save", type=Path, help="write the result here, to compare with later")
    options.add_argument("--compare", type=Path, help="a result saved earlier")
    options.add_argument("--self-test", action="store_true", help="check the arithmetic, without opening Orbit")
    args = options.parse_args()
    if args.self_test:
        return self_test()
    if args.runs < 1:
        options.error("--runs must be at least 1")
    if not args.binary.exists():
        options.error(f"{args.binary} does not exist: run `cargo build -p orbit-pi` first")

    before = json.loads(args.compare.read_text()) if args.compare else None
    size = f"{args.size[0]} × {args.size[1]}"
    if before and before["window"] != size:
        options.error(f"the saved result used a {before['window']} window, not {size}")
    runs = []
    for number in range(args.runs):
        print(f"Run {number + 1} of {args.runs}…", file=sys.stderr, flush=True)
        runs.append(run_once(args.binary.resolve(), args.size))
    saved = machine() | {
        "window": size,
        "runs": args.runs,
        "recorded": time.strftime("%Y-%m-%d"),
        "result": totals(runs),
    }
    print(f"{saved['chip']} · {saved['os']} · {size} window · {args.runs} run{'s' if args.runs > 1 else ''} · {saved['commit']} · {saved['recorded']}\n")
    print(table(saved["result"]))
    if before:
        print(f"\nCompared with {before['commit']} ({before['recorded']}, {before['runs']} runs):\n")
        print(comparison(before["result"], saved["result"]))
    if args.save:
        args.save.write_text(json.dumps(saved, indent=2) + "\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
