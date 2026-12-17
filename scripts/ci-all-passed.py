#!/usr/bin/env python3
"""Passes only if every job a gate job needs passed (windows.yml's
`frontend`, the check pull requests wait for).

    NEEDS='${{ toJSON(needs) }}' python3 -I -B scripts/ci-all-passed.py [--may-be-skipped <job>]...
    python3 -I -B scripts/ci-all-passed.py --self-test

Reads the `needs` context as JSON from the environment variable NEEDS and
prints each job's result. Fails if one is anything but `success` (failed,
cancelled or skipped), and if there is none at all: an empty or unreadable
context is a mistake in the workflow, not a pass. A job named with
`--may-be-skipped` may also have been skipped: `changes`, which runs on
pull requests only (scripts/check-workflows.py allows no other kind). It
must still have passed when it ran.
"""

import json
import os
import sys


def verdict(text, may_skip=()):
    """(passed, lines to print) for the `needs` context as JSON text."""
    try:
        needs = json.loads(text or "")
    except ValueError:
        return False, ["the needs context is not JSON"]
    if not isinstance(needs, dict) or not needs:
        return False, ["no job to check: the gate needs nothing"]
    lines = []
    passed = True
    for job in may_skip:
        if job not in needs:
            lines.append(f"{job}: named as one that may be skipped, but the gate does not need it")
            passed = False
    for job, about in sorted(needs.items()):
        result = about.get("result") if isinstance(about, dict) else None
        allowed = ("success", "skipped") if job in may_skip else ("success",)
        lines.append(f"{job}: {result}" + (" (may be skipped)" if job in may_skip else ""))
        if result not in allowed:
            passed = False
    return passed, lines


def self_test():
    good = '{"package": {"result": "success", "outputs": {"package": "true"}}, "tests": {"result": "success", "outputs": {}}}'
    assert verdict(good)[0], verdict(good)
    for what, text in {
        "a failed part": good.replace('"tests": {"result": "success"', '"tests": {"result": "failure"'),
        "a skipped part": good.replace('"tests": {"result": "success"', '"tests": {"result": "skipped"'),
        "a cancelled build": good.replace('"package": {"result": "success"', '"package": {"result": "cancelled"'),
        "no result": '{"tests": {"outputs": {}}}',
        "nothing needed": "{}",
        "an empty variable": "",
        "not JSON": "success",
        "a list": "[]",
    }.items():
        assert not verdict(text)[0], f"self-test: {what} passed"
    changes = good.replace("{", '{"changes": {"result": "skipped", "outputs": {}}, ', 1)
    assert verdict(changes, ("changes",))[0], verdict(changes, ("changes",))
    assert verdict(changes.replace('"changes": {"result": "skipped"', '"changes": {"result": "success"'), ("changes",))[0]
    for what, (text, may_skip) in {
        "a skipped job not named": (changes, ()),
        "a failed job that may be skipped": (changes.replace('"changes": {"result": "skipped"', '"changes": {"result": "failure"'), ("changes",)),
        "a cancelled job that may be skipped": (changes.replace('"changes": {"result": "skipped"', '"changes": {"result": "cancelled"'), ("changes",)),
        "a skipped part beside it": (changes.replace('"tests": {"result": "success"', '"tests": {"result": "skipped"'), ("changes",)),
        "a job named that the gate does not need": (good, ("changes",)),
    }.items():
        assert not verdict(text, may_skip)[0], f"self-test: {what} passed"
    print("self-test: every failure is caught")


def main(arguments):
    if arguments[:1] == ["--self-test"]:
        self_test()
        return 0
    may_skip = []
    while arguments:
        if arguments[0] == "--may-be-skipped" and len(arguments) > 1:
            may_skip.append(arguments[1])
            arguments = arguments[2:]
        else:
            print(f"::error::ci-all-passed.py: unknown argument {arguments[0]!r}")
            return 1
    passed, lines = verdict(os.environ.get("NEEDS"), tuple(may_skip))
    for line in lines:
        print(line)
    if not passed:
        print("::error::not every job this check stands for passed")
        return 1
    print("every job this check stands for passed")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
