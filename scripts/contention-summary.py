#!/usr/bin/env python3
"""Summarises how the neural lane gave way to busy threads, per build.

Reads the output of `tsubame bench typing --through-host --loads ...`, one
file per run, each named `<label>-<anything>.txt` (the label is the build:
`base` for the version compared with, `this` for the branch). Prints, as
Markdown, for every number of busy threads and every build: each run's
share of keys whose verified result arrived before the next key, the work
the busy threads did while the verified connection was typed on as a share
of their work while the other one was, the time from a key to its verified
result, the longest verification of the run and the longest wait for the
inference process to stop. One line per run, so that the spread between
runs of one build can be set against the difference between the builds.
With `--start-beside`, also what the lane made of a start beside busy
threads and how soon verified results arrived once they had stopped.

Only the standard library is used.

Usage:
    contention-summary.py <bench output>...
"""

import os
import re
import sys

SECTION = re.compile(r"^paced: \d+ sentences, one key every \d+ ms, (.*)$")
CURRENT = re.compile(r"verified while still current: (\d+) \(([\d.]+)%\)")
ASKED = re.compile(r"keys that changed the kana: (\d+);")
TIMES = re.compile(r"key to verified result: p50 (.+?), p95 (.+?), max (.+)$")
WORK = re.compile(r"busy threads' work while typing on the verified connection: ([\d.]+)%")
CPU = re.compile(r"inference process ([\d.]+) ms, engine host ([\d.]+) ms")
LANE = re.compile(r"the lane: .*?(\d+) out of time; .*?now (.*)$")
LONGEST = re.compile(r"longest verification\s+([\d.]+) ms")
STOPPING = re.compile(r"stopping for a newer reading\s+at most ([\d.]+) ms")
MACHINE = re.compile(r"^machine\s+(.*)$")
BESIDE = re.compile(r"^started beside (\d+) busy threads")
BESIDE_LANE = re.compile(r"^  the lane after (.+?): (.*) \(one pass took ([\d.]+) ms\)$")
BESIDE_TYPED = re.compile(r"verified while still current: (\d+) of (\d+) \(([\d.]+)%\)")
BESIDE_FIRST = re.compile(r"^  first verified result:? (.+?)(?: after the busy threads stopped)?; the lane now (.*)$")


def busy(label):
    if label.startswith("nothing"):
        return 0
    match = re.match(r"(\d+) busy", label)
    return int(match.group(1)) if match else -1


def parse(path):
    run = {"loads": {}, "longest": None, "stopping": None, "machine": "", "beside": None}
    load = None
    beside = False
    with open(path, encoding="utf-8", errors="replace") as file:
        for line in file:
            line = line.rstrip("\n")
            if match := MACHINE.match(line):
                run["machine"] = match.group(1)
            if match := SECTION.match(line):
                load = busy(match.group(1))
                run["loads"][load] = {}
                continue
            if line and not line.startswith(" "):
                load = None
                beside = False
            if match := BESIDE.match(line):
                beside = True
                run["beside"] = {"busy": int(match.group(1))}
                continue
            if beside:
                if match := BESIDE_LANE.match(line):
                    run["beside"]["after"] = match.group(1)
                    run["beside"]["lane"] = match.group(2)
                    run["beside"]["pass_ms"] = float(match.group(3))
                elif match := BESIDE_TYPED.search(line):
                    run["beside"]["current"] = float(match.group(3))
                elif match := BESIDE_FIRST.match(line):
                    run["beside"]["first"] = match.group(1)
                    run["beside"]["state"] = match.group(2)
                continue
            if match := LONGEST.search(line):
                run["longest"] = float(match.group(1))
            if match := STOPPING.search(line):
                run["stopping"] = float(match.group(1))
            if load is None:
                continue
            row = run["loads"][load]
            if match := ASKED.search(line):
                row["asked"] = int(match.group(1))
            if match := CURRENT.search(line):
                row["current"] = float(match.group(2))
            if match := TIMES.search(line):
                row["p50"], row["p95"] = match.group(1), match.group(2)
            if match := WORK.search(line):
                row["work"] = float(match.group(1))
            if match := CPU.search(line):
                row["infer_ms"] = float(match.group(1))
            if match := LANE.search(line):
                row["timeouts"] = int(match.group(1))
                row["state"] = match.group(2)
    return run


def cell(value, form="{:.1f}"):
    return "–" if value is None else form.format(value)


def main(paths):
    runs = []
    for path in sorted(paths):
        label = os.path.basename(path).split("-", 1)[0]
        runs.append((label, os.path.basename(path), parse(path)))
    if not runs:
        print("no runs")
        return 1
    labels = sorted({label for label, _, _ in runs}, key=lambda l: (l != "base", l))
    loads = sorted({load for _, _, run in runs for load in run["loads"]})
    machines = sorted({run["machine"] for _, _, run in runs if run["machine"]})
    print("Machine: " + "; ".join(machines))
    print()
    print(
        "| Busy threads | Build | Run | Verified before the next key | "
        "Busy threads' work beside the lane | Key to verified, p50 / p95 | "
        "Out of time | Lane at the end | Inference process, ms per key |"
    )
    print("| --- | --- | --- | --- | --- | --- | --- | --- | --- |")
    for load in loads:
        for label in labels:
            for _, name, run in runs:
                if not name.startswith(label + "-") or load not in run["loads"]:
                    continue
                row = run["loads"][load]
                times = f"{row['p50']} / {row['p95']}" if "p50" in row else "none"
                print(
                    f"| {load} | {label} | {name} | {cell(row.get('current'), '{:.1f}%')} | "
                    f"{cell(row.get('work'), '{:.1f}%')} | {times} | "
                    f"{row.get('timeouts', '–')} | {row.get('state', '–')} | "
                    f"{cell(row.get('infer_ms'))} |"
                )
    print()
    print("| Build | Run | Longest verification, ms | Longest wait for the process to stop, ms |")
    print("| --- | --- | --- | --- |")
    for label in labels:
        for _, name, run in runs:
            if name.startswith(label + "-"):
                print(
                    f"| {label} | {name} | {cell(run['longest'])} | {cell(run['stopping'])} |"
                )
    besides = [(label, name, run["beside"]) for label, name, run in runs if run["beside"]]
    if besides:
        print()
        print(
            "| Started beside busy threads | Build | Run | Lane after start-up | "
            "One pass at start-up, ms | First verified result after they stopped | "
            "Verified before the next key, after | Lane at the end |"
        )
        print("| --- | --- | --- | --- | --- | --- | --- | --- |")
        for label in labels:
            for run_label, name, beside in besides:
                if run_label != label:
                    continue
                print(
                    f"| {beside['busy']} | {label} | {name} | {beside.get('lane', '–')} | "
                    f"{cell(beside.get('pass_ms'))} | {beside.get('first', '–')} | "
                    f"{cell(beside.get('current'), '{:.1f}%')} | {beside.get('state', '–')} |"
                )
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
