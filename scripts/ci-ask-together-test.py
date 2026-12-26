#!/usr/bin/env python3
"""When GitHub is asked to approve a release (docs/release-ci.md, "One
approval"), tried with a GitHub that is not there.

    python3 -I -B scripts/ci-ask-together-test.py

scripts/release-ask-together.sh, with stand-ins for `gh`, `sleep` and
`date`, whose clock only `sleep` moves on: it ends when the last job before
the signing of each part has ended, however it ended, and never fails, so
that neither part keeps the other from being signed. Needs bash and jq; asks
nothing outside this machine. Its cases run beside each other: some seconds.
"""

import concurrent.futures
import json
import os
import shutil
import subprocess
import sys
import tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
WINDOWS = "Windows: what was built"
MACOS = "macOS: a runner, found"
MINUTE = 60
NEVER = 10**9

# `gh api`: the run's jobs at this time of the clock, through the script's
# own --jq, or no answer.
GH = """#!/bin/bash
case "$*" in
    "api --paginate repos/owner/name/actions/runs/1/jobs?filter=latest&per_page=100 --jq "*) ;;
    *) echo "gh $*: not expected" >&2; exit 2 ;;
esac
read -r now < "$STAND_IN/clock"
echo "$now" >> "$STAND_IN/asked"
set -o pipefail
jq --argjson now "$now" 'if any(.silent[]; .[0] <= $now and $now < .[1]) then "HTTP 502\\n" | halt_error(1) else . end
    | {jobs: [.jobs[] | select(.listed <= $now)
    | if .ended <= $now then {name, status: "completed", conclusion} else {name, status: "in_progress", conclusion: null} end]}' \\
    "$STAND_IN/github" | jq -r "${!#}"
"""
SLEEP = """#!/bin/bash
read -r now < "$STAND_IN/clock"
echo $((now + $1)) > "$STAND_IN/clock"
"""
DATE = """#!/bin/bash
[ "$*" = +%s ] || exit 2
read -r now < "$STAND_IN/clock"
echo "$now"
"""

wrong = 0


def check(what, right, output=""):
    global wrong
    print(f"{'ok' if right else 'WRONG'}: {what}")
    if not right:
        wrong += 1
        print(output)


def job(name, ended, conclusion="success", listed=None):
    """A job that GitHub lists from `listed` on (a job that is skipped, from
    when it is) and that ends at `ended`, in seconds."""
    return {"name": name, "listed": ended if listed is None else listed, "ended": ended, "conclusion": conclusion}


def run(jobs, silent=(), windows="true", macos="true"):
    """How the script ended, after how many seconds of its clock, how often
    it asked, and what it said."""
    # Other jobs of the run: over already, one with a name that begins like
    # one waited for.
    others = [job("the inputs", 0), job(f"{WINDOWS} and signed", 0), job("a job (${{ matrix.runner }})", 0, "skipped")]
    work = tempfile.mkdtemp()
    try:
        os.mkdir(f"{work}/bin")
        for name, text in (("gh", GH), ("sleep", SLEEP), ("date", DATE)):
            with open(f"{work}/bin/{name}", "w") as file:
                file.write(text)
            os.chmod(f"{work}/bin/{name}", 0o755)
        for name, text in (("github", json.dumps({"jobs": others + jobs, "silent": silent})), ("clock", "0\n"), ("asked", "")):
            with open(f"{work}/{name}", "w") as file:
                file.write(text)
        done = subprocess.run(
            ["bash", f"{ROOT}/scripts/release-ask-together.sh", WINDOWS, MACOS],
            env={
                "PATH": f"{work}/bin:{os.environ['PATH']}", "STAND_IN": work, "GH_TOKEN": "none", "GITHUB_REPOSITORY": "owner/name",
                "GITHUB_RUN_ID": "1", "WINDOWS": windows, "MACOS": macos,
            },
            capture_output=True, text=True,
        )
        with open(f"{work}/clock") as clock, open(f"{work}/asked") as asked:
            return done.returncode, int(clock.read()), len(asked.read().split()), done.stdout + done.stderr
    finally:
        shutil.rmtree(work)


def main():
    # Each case: what it is, what run() gets, and between which two times of
    # the clock the script is to end; and whether it is to say that each part
    # asks by itself.
    at = 22 * MINUTE
    cases = [
        ("the Windows part alone: nothing is waited for", {"jobs": [], "macos": "false"}, 0, 0, False),
        ("the macOS part alone: nothing is waited for", {"jobs": [], "windows": "false"}, 0, 0, False),
    ]
    for what, jobs, last in (
        ("macOS ready last", [job(WINDOWS, at), job(MACOS, at + 11 * MINUTE)], at + 11 * MINUTE),
        ("macOS ready first", [job(WINDOWS, at), job(MACOS, 5 * MINUTE)], at),
        *(
            (f"macOS {conclusion}", [job(WINDOWS, at), job(MACOS, at + MINUTE, conclusion)], at + MINUTE)
            for conclusion in ("failure", "cancelled", "skipped", "timed_out")
        ),
        ("macOS skipped at once (no Team ID)", [job(WINDOWS, at), job(MACOS, 10, "skipped")], at),
        *(
            (f"Windows {conclusion}", [job(WINDOWS, at, conclusion), job(MACOS, at + MINUTE)], at + MINUTE)
            for conclusion in ("failure", "cancelled", "skipped")
        ),
        ("macOS's runner waited for", [job(WINDOWS, at), job(MACOS, at + 14 * MINUTE, listed=at)], at + 14 * MINUTE),
    ):
        cases.append((f"{what}: asked for when both parts have ended", {"jobs": jobs}, last, last + 20, False))
    cases.append((
        "GitHub silent for a while: asked again",
        {"jobs": [job(WINDOWS, at), job(MACOS, at + MINUTE)], "silent": [[0, 5 * MINUTE], [at - 30, at + 2 * MINUTE]]},
        at + 2 * MINUTE, at + 2 * MINUTE + 20, False,
    ))
    # What must not keep a part from being asked for.
    for what, jobs, silent, last in (
        ("macOS an hour behind", [job(WINDOWS, at), job(MACOS, NEVER, listed=0)], [], at + 60 * MINUTE),
        ("Windows an hour behind", [job(WINDOWS, NEVER), job(MACOS, at)], [], at + 60 * MINUTE),
        ("neither part ends", [], [], 240 * MINUTE),
        ("GitHub silent from the start", [], [[0, NEVER]], 10 * MINUTE),
        ("GitHub silent after the first part", [job(WINDOWS, at), job(MACOS, at + 5 * MINUTE)], [[at + MINUTE, NEVER]], at + 11 * MINUTE),
    ):
        cases.append((f"{what}: each part asks by itself", {"jobs": jobs, "silent": silent}, last - 20, last + 20, True))

    with concurrent.futures.ThreadPoolExecutor(min(8, os.cpu_count() or 1)) as pool:
        results = list(pool.map(lambda case: run(**case[1]), cases))
    for (what, given, first, last, by_itself), (code, after, asked, said) in zip(cases, results):
        warned = "::warning title=More than one approval::" in said
        one_part = given.get("windows", given.get("macos")) == "false"
        right = code == 0 and first <= after <= last and warned == by_itself and "::error" not in said and (asked == 0) == one_part
        check(what, right, f"{code} {after} {asked}\n{said}")
    return 1 if wrong else 0


if __name__ == "__main__":
    sys.exit(main())
