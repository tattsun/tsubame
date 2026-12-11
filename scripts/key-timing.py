#!/usr/bin/env python3
"""Compares key handling times of two builds of the Windows text service.

Reads the output of `tsubame-tsf-probe timing` (one file per run; each run
labels its lines with the build it ran, `--label`) and prints, as Markdown,
for each kind of key: how many keys, and the 50th and 95th percentile of
the time the framework took to hand the key down (`ITfKeystrokeMgr`
`TestKeyDown` + `KeyDown`, measured by the probe from outside the DLL),
per build, pooled over all runs of that build. Then the same for how long
the thread was busy with messages after each key (painting, and drawing
the list if a build does that after the key), and each run's median, so
that the spread between runs of one build can be set against the
difference between the builds.

The baseline is the label given with --baseline (default: `base`), the
other label is compared with it. Only the standard library is used.

Usage:
    key-timing.py [--baseline <label>] <probe output>...
"""

import os
import re
import sys

KEY = re.compile(r"^timing: key\t(.*)$")
DIAGNOSTIC = re.compile(r"^\s+(time\.[a-z_]+\.(?:mean_us|samples)|count\.[a-z_]+)=(\d+)\s*$")
FIELDS = [
    "label", "kind", "mode", "round", "word", "n", "what", "consumed",
    "down", "up", "after", "listed_at_once", "listed",
]
# What each run's DLL said about itself, as far as both builds have it.
DIAGNOSTICS = [
    ("time.key_down.mean_us", "`key_down` mean (DLL), us"),
    ("time.window.mean_us", "drawing the window (DLL), mean us"),
    ("time.list_timer.mean_us", "the list's timer (DLL), mean us"),
    ("time.list_wait.mean_us", "list drawn after the key (DLL), mean us"),
    ("count.suggestions_shown", "lists drawn"),
    ("count.lists_repainted", "of them repainted in place"),
    ("count.lists_deferred", "keys that left the list to the timer"),
    ("count.list_timers", "timer went off"),
    ("count.lists_late", "lists a key drew itself, the timer being late"),
    ("time.edit.samples", "edit sessions"),
]


def percentile(values, per_mille):
    """Nearest rank, as the probe's own summary computes it."""
    if not values:
        return None
    ordered = sorted(values)
    rank = max(1, -(-len(ordered) * per_mille // 1000))
    return ordered[rank - 1]


def read(path):
    keys = []
    diagnostics = {}
    label = None
    with open(path, encoding="utf-8", errors="replace") as file:
        for line in file:
            line = line.rstrip("\r\n")
            match = KEY.match(line)
            if match:
                values = match.group(1).split("\t")
                if len(values) != len(FIELDS):
                    continue
                key = dict(zip(FIELDS, values))
                for name in ("down", "up", "after"):
                    key[name] = int(key[name])
                for name in ("consumed", "listed_at_once", "listed"):
                    key[name] = key[name] == "1"
                keys.append(key)
                label = key["label"]
                continue
            match = DIAGNOSTIC.match(line)
            if match:
                diagnostics[match.group(1)] = int(match.group(2))
    return label, keys, diagnostics


def kinds_of_key(keys):
    """The groups the comparison is made in: (title, predicate)."""
    return [
        ("letters, list on screen after the key",
         lambda k: k["mode"] == "paced" and k["what"] == "letter" and k["listed"]),
        ("letters, no list",
         lambda k: k["mode"] == "paced" and k["what"] == "letter" and not k["listed"]),
        ("Enter (commits, hides the list)",
         lambda k: k["mode"] == "paced" and k["what"] == "enter"),
        ("letters typed as a burst",
         lambda k: k["mode"] == "burst" and k["what"] == "letter"),
    ]


def fmt(value):
    return "–" if value is None else f"{value:,}"


def main(argv):
    baseline = "base"
    paths = []
    arguments = iter(argv)
    for argument in arguments:
        if argument == "--baseline":
            baseline = next(arguments, baseline)
        else:
            paths.append(argument)
    if not paths:
        print(__doc__, file=sys.stderr)
        return 2

    runs = []  # (label, file name, keys, diagnostics)
    for path in sorted(paths):
        label, keys, diagnostics = read(path)
        if label is None:
            print(f"{os.path.basename(path)}: no key lines", file=sys.stderr)
            continue
        runs.append((label, os.path.basename(path), keys, diagnostics))
    labels = []
    for label, *_ in runs:
        if label not in labels:
            labels.append(label)
    if baseline in labels:
        labels.remove(baseline)
        labels.insert(0, baseline)
    if len(labels) != 2:
        print(f"expected two builds, found {labels}", file=sys.stderr)
        return 1
    first, second = labels
    by_label = {label: [run for run in runs if run[0] == label] for label in labels}

    out = []
    out.append(f"### Time to hand a key to the text service: `{first}` and `{second}`")
    out.append("")
    out.append(
        f"{len(by_label[first])} runs of `{first}` and {len(by_label[second])} of `{second}`, "
        "alternating on one runner (in this order: "
        + ", ".join(f"{label}" for label, *_ in runs)
        + "). Times are in microseconds, measured by the probe around "
        "`ITfKeystrokeMgr::TestKeyDown` + `KeyDown`, pooled over the runs of each build. "
        "Percentiles are of single keys (nearest rank). The first word in each control "
        "and round is not counted."
    )
    for kind in ("richedit", "edit"):
        out.append("")
        out.append(f"**{kind}**")
        out.append("")
        out.append(
            f"| Keys | `{first}` n | p50 | p95 | `{second}` n | p50 | p95 | p50 difference | p95 difference |"
        )
        out.append("|---|---:|---:|---:|---:|---:|---:|---:|---:|")
        for title, wanted in kinds_of_key(None):
            row = [title]
            stats = []
            for label in labels:
                downs = [
                    key["down"]
                    for run in by_label[label]
                    for key in run[2]
                    if key["kind"] == kind and wanted(key)
                ]
                p50, p95 = percentile(downs, 500), percentile(downs, 950)
                stats.append((p50, p95))
                row += [fmt(len(downs)), fmt(p50), fmt(p95)]
            (a50, a95), (b50, b95) = stats
            for a, b in ((a50, b50), (a95, b95)):
                row.append("–" if a is None or b is None else f"{b - a:+,}")
            out.append("| " + " | ".join(row) + " |")

    out.append("")
    out.append(
        "**After the key.** How long the thread was busy with messages between a paced key "
        "and the next one (40 ms later by default): the application painting, and for a build "
        "that draws the list after the key, that drawing. Key handling plus this is all the "
        "work a key cost the application's thread."
    )
    out.append("")
    out.append(f"| Keys | `{first}` busy p50 | p95 | `{second}` busy p50 | p95 | `{first}` key + busy p50 | `{second}` key + busy p50 |")
    out.append("|---|---:|---:|---:|---:|---:|---:|")
    for kind in ("richedit", "edit"):
        for title, wanted in kinds_of_key(None)[:3]:
            row = [f"{kind}: {title}"]
            totals = []
            for label in labels:
                picked = [
                    key
                    for run in by_label[label]
                    for key in run[2]
                    if key["kind"] == kind and wanted(key)
                ]
                after = [key["after"] for key in picked]
                row += [fmt(percentile(after, 500)), fmt(percentile(after, 950))]
                totals.append(percentile([key["down"] + key["after"] for key in picked], 500))
            row += [fmt(total) for total in totals]
            out.append("| " + " | ".join(row) + " |")

    out.append("")
    out.append(
        "**Run by run.** The median key-down time of each run for letters that left the list "
        "on screen (rich edit and plain edit together), to show how much runs of one build "
        "differ from each other:"
    )
    out.append("")
    _, list_keys = kinds_of_key(None)[0]
    for label in labels:
        medians = []
        for run in by_label[label]:
            downs = [key["down"] for key in run[2] if list_keys(key)]
            medians.append(percentile(downs, 500))
        out.append(f"* `{label}`: " + ", ".join(fmt(value) for value in medians))

    out.append("")
    out.append("**What the DLL itself counted**, summed or averaged over each build's runs:")
    out.append("")
    out.append(f"| | `{first}` | `{second}` |")
    out.append("|---|---:|---:|")
    for name, title in DIAGNOSTICS:
        row = [title]
        for label in labels:
            values = [run[3][name] for run in by_label[label] if name in run[3]]
            if not values:
                row.append("–")
            elif name.endswith("mean_us"):
                row.append(fmt(round(sum(values) / len(values))))
            else:
                row.append(fmt(sum(values)))
        out.append("| " + " | ".join(row) + " |")

    unconsumed = sum(
        1 for run in runs for key in run[2] if key["what"] == "letter" and not key["consumed"]
    )
    if unconsumed:
        out.append("")
        out.append(f"{unconsumed} letter(s) were not consumed by the text service.")
    print("\n".join(out))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
