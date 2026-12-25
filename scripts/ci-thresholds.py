#!/usr/bin/env python3
"""Checks the limits of CI's measurements and says plainly which one failed.

Run by the "Thresholds" steps of .github/workflows/quality.yml, in the
directory where the measurements wrote their output (the `tee` files):

    python3 -I scripts/ci-thresholds.py benchmarks|neural|neural-heldout|neural-host [--all]
    python3 -I scripts/ci-thresholds.py --list      # every limit, as Markdown

For each limit whose output file exists it reads the figure, compares it with
the limit, and writes a table to the job's summary that starts with one line
saying whether every limit was met. Each limit that failed also becomes an
error annotation (shown at the top of the run's page and returned by the
checks API) that names the measurement, the figure, the limit and the
distance between them. A file that is missing means the step did not run
(the held-out set off `main`, or a step after one that failed): reported,
not failed. With --all it fails: where every measurement of the group was to
run, a limit nobody looked at (a file renamed in one place) must not pass. A
file without the figure (a step that stopped half-way, or output whose
format changed) fails.

Some limits are also given to `tsubame bench` itself (`--fail-under`), which
makes the measuring step fail where it happens; they are repeated here so
that the failure is reported in words. Change both together. docs/ci.md says
what each limit guards, and what the limits cannot see.
"""

import os
import re
import sys

ACCURACY = r"^top-1 accuracy\s+([\d.]+)%\s+\((\d+/\d+)\)"


def accuracy(file, what, floor, recorded):
    return {
        "file": file,
        "what": what,
        "pattern": ACCURACY,
        "kind": "min",
        "limit": floor,
        "unit": "%",
        "recorded": recorded,
    }


SPELLING = r"^right up to spelling\s+([\d.]+)%\s+\((\d+/\d+)\)"


def spelling(file, what, floor, recorded):
    """As `accuracy`, for the score that accepts other spellings of the same
    words (docs/benchmarks.md, "Right up to spelling")."""
    return dict(accuracy(file, what, floor, recorded), pattern=SPELLING)


# Per job: (output file, what is measured, pattern whose first group is the
# figure, "min" / "max" / "equal", limit, unit, what CI recorded before).
# A new limit goes at the end of its job's group, so that two pull requests
# adding limits to different jobs never edit the same lines.
CHECKS = {
    "benchmarks": [
        accuracy("accuracy.txt", "AJIMEE-Bench, dictionary lane", 53, "54.0%"),
        accuracy("accuracy-knbc-dev.txt", "KNB corpus dev, dictionary lane", 46, "46.5%"),
        accuracy("accuracy-knbc-heldout.txt", "KNB corpus held-out, dictionary lane (main only)",
                 48, "49.9% (docs/benchmarks.md)"),
        {
            "file": "learning-knbc-dev.txt",
            "what": "Learning from commits, KNB corpus dev: gain of learning + class",
            "pattern": r"^learning \+ class\s+[\d.]+% \(\d+/\d+\)\s+\d+\s+\d+\s+([+-][\d.]+)",
            "kind": "min",
            "limit": 2.5,
            "unit": " points",
            "recorded": "+3.2 points",
        },
        {
            "file": "reverse-knbc-dev.txt",
            "what": "Reverse lookup, KNB corpus dev: readings exactly right",
            "pattern": r"^\s*exact reading\s+([\d.]+)%",
            "kind": "min",
            "limit": 82,
            "unit": "%",
            "recorded": "85.3%",
        },
        {
            "file": "start-up.txt",
            "what": "Host start-up: fastest of five starts until converting, in times the reference pass",
            "pattern": r"fastest start until converting: ([\d.]+) times the reference",
            "kind": "max",
            "limit": 1.3,
            "unit": "",
            "recorded": "0.77",
        },
        {
            "file": "user-words.txt",
            "what": "User dictionary of made-up words: the expected output among the first ten",
            "pattern": r"^top-10 accuracy\s+([\d.]+)%",
            "kind": "min",
            "limit": 100,
            "unit": "%",
            "recorded": "100%",
        },
        {
            "file": "user-words.txt",
            "what": "User dictionary of made-up words: a registered word meant, top-1",
            "pattern": r"^\s+registered word meant\s+([\d.]+)%",
            "kind": "min",
            "limit": 61,
            "unit": "%",
            "recorded": "61.5% (8 of 13)",
        },
        {
            "file": "user-words.txt",
            "what": "User dictionary of made-up words: ordinary sentences, top-1",
            "pattern": r"^\s+ordinary sentence\s+([\d.]+)%",
            "kind": "min",
            "limit": 85,
            "unit": "%",
            "recorded": "85.0% (17 of 20)",
        },
        {
            "file": "user-words-window.txt",
            "what": "The same, as the candidate window asks through the host: the expected output among the first ten",
            "pattern": r"^top-10 accuracy\s+([\d.]+)%",
            "kind": "min",
            "limit": 100,
            "unit": "%",
            "recorded": "100%",
        },
        {
            "file": "user-words-window.txt",
            "what": "The same, as the candidate window asks: a registered word meant, top-1",
            "pattern": r"^\s+registered word meant\s+([\d.]+)%",
            "kind": "min",
            "limit": 61,
            "unit": "%",
            "recorded": "61.5% (8 of 13)",
        },
        {
            "file": "user-words-window.txt",
            "what": "The same, as the candidate window asks: ordinary sentences, top-1",
            "pattern": r"^\s+ordinary sentence\s+([\d.]+)%",
            "kind": "min",
            "limit": 85,
            "unit": "%",
            "recorded": "85.0% (17 of 20)",
        },
        {
            "file": "user-words-knbc-dev.txt",
            "what": "KNB corpus dev: first candidates changed by loading the made-up user dictionary",
            "pattern": r"^sentences whose first candidate differs with the user dictionary: (\d+)",
            "kind": "equal",
            "limit": 0,
            "unit": "",
            "recorded": "0",
        },
        spelling("accuracy-knbc-dev.txt", "KNB corpus dev, dictionary lane, right up to spelling",
                 71.5, "72.4%"),
    ],
    "neural": [
        accuracy("neural-ajimee.txt", "AJIMEE-Bench, with verification", 78, "87.5%"),
        accuracy("neural-knbc-dev.txt", "KNB corpus dev, with verification", 53, "57.7%"),
        accuracy("neural-oracle-ajimee.txt", "AJIMEE-Bench, oracle for a model (what the lattice allows)",
                 98, "99.5%"),
        accuracy("neural-oracle-knbc-dev.txt", "KNB corpus dev, oracle for a model (what the lattice allows)",
                 98.5, "99.3%"),
        {
            "file": "neural-typing.txt",
            "what": "Typing in one process: key to verified result, p95 of all keys",
            "pattern": r"time from a key to its verified result.*?\n\s+all\s+\d+\s+\S+ \S+\s+(\S+ \S+)",
            "kind": "max",
            "limit": 120,
            "unit": " ms",
            "recorded": "41.8 to 83.4 ms",
        },
        {
            "file": "neural-typing.txt",
            "what": "Typing in one process, one key every 120 ms: results that arrived while current",
            "pattern": r"verified results: \d+ requested, \d+ arrived while still current \(([\d.]+)%\)",
            "kind": "min",
            "limit": 95,
            "unit": "%",
            "recorded": "98.1 to 100%",
        },
        {
            "file": "neural-knbc-dev.txt",
            "what": "Unsure phrases as shipped, KNB corpus dev: marks per 100 sentences",
            "pattern": r"^  default\s+([\d.]+)",
            "kind": "max",
            "limit": 12,
            "unit": "",
            "recorded": "8.3",
        },
        {
            "file": "neural-knbc-dev.txt",
            "what": "Unsure phrases as shipped, KNB corpus dev: marked phrases that are wrong",
            "pattern": r"^  default\s+[\d.]+\s+[\d.]+%\s+\d+\s+([\d.]+)%",
            "kind": "min",
            "limit": 35,
            "unit": "%",
            "recorded": "43.3%",
        },
        spelling("neural-knbc-dev.txt", "KNB corpus dev, with verification, right up to spelling",
                 81, "85.4%"),
    ],
    "neural-heldout": [
        accuracy("neural-knbc-heldout.txt", "KNB corpus held-out, with verification (main only)",
                 57, "61.1% (docs/benchmarks.md)"),
    ],
    "neural-host": [
        {
            "file": "host-typing.txt",
            "what": "Typing through the host (its defaults): key to verified result, p95 of all keys",
            "pattern": r"key to verified result, through the host.*?\n\s+all\s+\d+\s+\S+ \S+\s+(\S+ \S+)",
            "kind": "max",
            "limit": 120,
            "unit": " ms",
            "recorded": "40.8 to 78.6 ms",
        },
        {
            "file": "host-typing.txt",
            "what": "Typing through the host, each key waiting: verified results that arrived",
            "pattern": r"verified results that arrived: \d+ \(([\d.]+)%\)",
            "kind": "min",
            "limit": 99,
            "unit": "%",
            "recorded": "100%",
        },
        {
            "file": "host-typing.txt",
            "what": "Typing through the host, one key every 120 ms, nothing else running: verified while current",
            "pattern": r"one key every 120 ms, nothing else running\n.*?verified while still current: \d+ \(([\d.]+)%\)",
            "kind": "min",
            "limit": 95,
            "unit": "%",
            "recorded": "99.7 to 100%",
        },
        {
            "file": "host-typing.txt",
            "what": "Typing through the host, one key every 120 ms, 3 busy threads (cores - 1): verified while current",
            "pattern": r"one key every 120 ms, 3 busy threads beside it\n.*?verified while still current: \d+ \(([\d.]+)%\)",
            "kind": "min",
            "limit": 50,
            "unit": "%",
            "recorded": "78.3 to 98.0%",
        },
        {
            "file": "host-typing.txt",
            "what": "Typing through the host, 3 busy threads: their work beside the lane, against beside a connection without it",
            "pattern": r"one key every 120 ms, 3 busy threads beside it\n.*?busy threads' work while typing on the verified connection: ([\d.]+)%",
            "kind": "min",
            "limit": 97,
            "unit": "%",
            "recorded": "99.3 to 99.9%",
        },
        accuracy("host-accuracy-ajimee.txt", "AJIMEE-Bench, through the host", 78, "87.5%"),
        accuracy("host-accuracy-dev.txt", "KNB corpus dev, through the host", 53, "57.7%"),
        {
            "file": "host-accuracy-ajimee.txt",
            "what": "AJIMEE-Bench: items whose first candidate differs, host against one process",
            "pattern": r"^items whose first candidate differs between the two: (\d+)",
            "kind": "equal",
            "limit": 0,
            "unit": "",
            "recorded": "0",
        },
        {
            "file": "host-accuracy-dev.txt",
            "what": "KNB corpus dev: items whose first candidate differs, host against one process",
            "pattern": r"^items whose first candidate differs between the two: (\d+)",
            "kind": "equal",
            "limit": 0,
            "unit": "",
            "recorded": "0",
        },
        {
            "file": "host-accuracy-special.txt",
            "what": "Special conversions: readings whose candidate list differs, host against one process",
            "pattern": r"^readings whose list of candidates differs between the two: (\d+)",
            "kind": "equal",
            "limit": 0,
            "unit": "",
            "recorded": "0",
        },
        {
            "file": "host-accuracy-special.txt",
            "what": "Special conversions through the host: the expected candidate among the first ten",
            "pattern": r"^top-10 accuracy\s+([\d.]+)%",
            "kind": "min",
            "limit": 100,
            "unit": "%",
            "recorded": "100%",
        },
        {
            "file": "host-learning.txt",
            "what": "Learning through the host, KNB corpus dev: gain of learning added to verification",
            "pattern": r"^learning added to verification\s+\d+\s+\d+\s+([+-][\d.]+)",
            "kind": "min",
            "limit": 0.5,
            "unit": " points",
            "recorded": "+1.9 points",
        },
        {
            "file": "host-learning.txt",
            "what": "Learning through the host, lane off: answers that differ from one process (without learning)",
            "pattern": r"lane off: (\d+) of \d+ differ without learning, \d+ with",
            "kind": "equal",
            "limit": 0,
            "unit": "",
            "recorded": "0",
        },
        {
            "file": "host-learning.txt",
            "what": "Learning through the host, lane off: answers that differ from one process (with learning)",
            "pattern": r"lane off: \d+ of \d+ differ without learning, (\d+) with",
            "kind": "equal",
            "limit": 0,
            "unit": "",
            "recorded": "0",
        },
        {
            "file": "host-recovery-it.txt",
            "what": "Recovery from wrong commits, IT sentences: the reading chosen in hiragana, right again after one correction",
            "pattern": r"^hiragana: [^\n]*right again after one correction in \d+ of \d+ \(([\d.]+)%\)",
            "kind": "min",
            "limit": 89,
            "unit": "%",
            "recorded": "100% (28 of 28)",
        },
        {
            "file": "host-recovery-ajimee.txt",
            "what": "Recovery from wrong commits, AJIMEE-Bench: the reading chosen in hiragana, right again after one correction",
            "pattern": r"^hiragana: [^\n]*right again after one correction in \d+ of \d+ \(([\d.]+)%\)",
            "kind": "min",
            "limit": 84,
            "unit": "%",
            "recorded": "92.1% (35 of 38)",
        },
        {
            "file": "host-recovery-it.txt",
            "what": "Recovery from wrong commits, IT sentences: another candidate chosen, right again after one correction",
            "pattern": r"^candidate: [^\n]*right again after one correction in \d+ of \d+ \(([\d.]+)%\)",
            "kind": "min",
            "limit": 91,
            "unit": "%",
            "recorded": "100% (37 of 37)",
        },
        {
            "file": "host-recovery-ajimee.txt",
            "what": "Recovery from wrong commits, AJIMEE-Bench: another candidate chosen, right again after one correction",
            "pattern": r"^candidate: [^\n]*right again after one correction in \d+ of \d+ \(([\d.]+)%\)",
            "kind": "min",
            "limit": 89,
            "unit": "%",
            "recorded": "95.8% (46 of 48)",
        },
        {
            "file": "host-recovery-ajimee.txt",
            "what": "Recovery from wrong commits, AJIMEE-Bench: a wrong display corrected at once, right within one correction",
            "pattern": r"^corrected: right within one correction in \d+ of \d+ \(([\d.]+)%\)",
            "kind": "min",
            # Eight to ten sentences are displayed wrong: room for one or two.
            "limit": 80,
            "unit": "%",
            "recorded": "80 to 100% (8 of 10 to 8 of 8)",
        },
        {
            "file": "host-recovery-dev.txt",
            "what": "Recovery from wrong commits, KNB corpus dev: a wrong display corrected at once, right within one correction",
            "pattern": r"^corrected: right within one correction in \d+ of \d+ \(([\d.]+)%\)",
            "kind": "min",
            "limit": 50,
            "unit": "%",
            "recorded": "60.7% (17 of 28)",
        },
        {
            "file": "host-recovery-ajimee.txt",
            "what": "Recovery from wrong commits, AJIMEE-Bench: a wrong display committed as shown, right within one correction",
            "pattern": r"^committed as shown: right within one correction in \d+ of \d+ \(([\d.]+)%\)",
            "kind": "min",
            "limit": 80,
            "unit": "%",
            "recorded": "90% (9 of 10)",
        },
        {
            "file": "host-recovery-dev.txt",
            "what": "Recovery from wrong commits, KNB corpus dev: a wrong display committed as shown, right within one correction",
            "pattern": r"^committed as shown: right within one correction in \d+ of \d+ \(([\d.]+)%\)",
            "kind": "min",
            "limit": 48,
            "unit": "%",
            "recorded": "62.1% (18 of 29)",
        },
        {
            "file": "host-recovery-dev.txt",
            "what": "Recovery from wrong commits, KNB corpus dev: pairs learned from a wrong display committed as shown",
            "pattern": r"^committed as shown, then corrected\s+\d+\s+\d+\s+\d+\s+\d+\s+\d+\s+\d+\s+([\d.]+)",
            "kind": "equal",
            "limit": 0,
            "unit": "",
            "recorded": "0",
        },
        spelling("host-accuracy-dev.txt", "KNB corpus dev, through the host, right up to spelling",
                 81, "85.4%"),
    ],
}

UNITS = {"ns": 1e-6, "µs": 1e-3, "us": 1e-3, "ms": 1.0, "s": 1000.0}


def number(text, unit):
    """A figure as printed; durations are converted to `unit`."""
    parts = text.split()
    if len(parts) == 2:
        value, printed = parts
        return float(value) * UNITS[printed] / UNITS[unit.strip()]
    return float(text)


def fmt(value, unit):
    if unit.strip() == "ms":
        return f"{value:.1f}{unit}"
    if unit == "%":
        return f"{value:g}%"
    if unit == " points":
        return f"{value:+.2f}{unit}"
    return f"{value:g}{unit}"


def check(c, all_ran=False):
    """(status, figure, message): status is ok, FAILED or not run."""
    if not os.path.exists(c["file"]):
        return "FAILED" if all_ran else "not run", "", f"{c['file']} was not written: the step did not run"
    with open(c["file"], encoding="utf-8", errors="replace") as f:
        text = f.read()
    m = re.search(c["pattern"], text, re.M | re.S)
    if not m:
        return ("FAILED", "unreadable",
                f"no figure in {c['file']}: the step stopped before printing it, "
                f"or what it prints has changed (scripts/ci-thresholds.py)")
    try:
        value = number(m.group(1), c["unit"])
    except (ValueError, KeyError):
        return "FAILED", m.group(1), f"cannot read '{m.group(1)}' in {c['file']} as a number"
    limit, unit = c["limit"], c["unit"]
    figure = fmt(value, unit)
    if c["kind"] == "min" and value < limit:
        gap = limit - value
        return "FAILED", figure, (
            f"{figure}, below the floor of {fmt(limit, unit)} by {gap:.2f}{' points' if unit == '%' else unit}")
    if c["kind"] == "max" and value > limit:
        gap = value - limit
        return "FAILED", figure, (
            f"{figure}, over the limit of {fmt(limit, unit)} by {fmt(gap, unit)} ({100 * gap / limit:.0f}%)")
    if c["kind"] == "equal" and value != limit:
        return "FAILED", figure, f"{figure}, where {fmt(limit, unit)} is required"
    return "ok", figure, ""


def limit_text(c):
    sign = {"min": "at least", "max": "at most", "equal": "exactly"}[c["kind"]]
    return f"{sign} {fmt(c['limit'], c['unit'])}"


def escape(text, prop=False):
    """For an annotation's message, or with `prop` its title (workflow command syntax)."""
    text = text.replace("%", "%25").replace("\r", "%0D").replace("\n", "%0A")
    return text.replace(":", "%3A").replace(",", "%2C") if prop else text


def main(argv):
    if argv[1:] == ["--list"]:
        for job, checks in CHECKS.items():
            print(f"\n{job}\n\n| Measurement | Limit | Recorded |\n| --- | --- | --- |")
            for c in checks:
                print(f"| {c['what']} | {limit_text(c)} | {c['recorded']} |")
        return 0
    if len(argv) < 2 or argv[1] not in CHECKS or argv[2:] not in ([], ["--all"]):
        print(f"usage: {argv[0]} {'|'.join(CHECKS)} [--all] | --list", file=sys.stderr)
        return 2
    rows = [(c, *check(c, "--all" in argv)) for c in CHECKS[argv[1]]]
    failed = [r for r in rows if r[1] == "FAILED"]
    checked = [r for r in rows if r[1] != "not run"]
    for c, status, figure, message in rows:
        print(f"{status:8} {c['what']}: {figure or '-'} (limit: {limit_text(c)})")
        if status == "FAILED":
            print(f"::error title={escape('Threshold failed: ' + c['what'], True)}::{escape(message)}")
    if failed:
        head = f"**{len(failed)} of {len(checked)} thresholds FAILED**"
        lines = [head, ""] + [f"* **{c['what']}**: {message}" for c, _, _, message in failed]
    else:
        lines = [f"**All {len(checked)} thresholds met** ({len(rows) - len(checked)} not run)"]
    lines += ["", "| | Measurement | Figure | Limit |", "| --- | --- | --- | --- |"]
    for c, status, figure, _ in rows:
        lines.append(f"| {status} | {c['what']} | {figure or '-'} | {limit_text(c)} |")
    summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if summary:
        with open(summary, "a", encoding="utf-8") as f:
            f.write("### Thresholds\n\n" + "\n".join(lines) + "\n\n")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
