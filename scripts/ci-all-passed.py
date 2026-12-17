#!/usr/bin/env python3
"""Passes only if every job a gate job needs passed (windows.yml's
`frontend`, the check pull requests wait for).

    NEEDS='${{ toJSON(needs) }}' python3 -I -B scripts/ci-all-passed.py
    python3 -I -B scripts/ci-all-passed.py --self-test

Reads the `needs` context as JSON from the environment variable NEEDS and
prints each job's result. Fails if one is anything but `success` (failed,
cancelled or skipped), and if there is none at all: an empty or unreadable
context is a mistake in the workflow, not a pass.
"""

import json
import os
import sys


def verdict(text):
    """(passed, lines to print) for the `needs` context as JSON text."""
    try:
        needs = json.loads(text or "")
    except ValueError:
        return False, ["the needs context is not JSON"]
    if not isinstance(needs, dict) or not needs:
        return False, ["no job to check: the gate needs nothing"]
    lines = []
    passed = True
    for job, about in sorted(needs.items()):
        result = about.get("result") if isinstance(about, dict) else None
        lines.append(f"{job}: {result}")
        if result != "success":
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
    print("self-test: every failure is caught")


def main(arguments):
    if arguments[:1] == ["--self-test"]:
        self_test()
        return 0
    passed, lines = verdict(os.environ.get("NEEDS"))
    for line in lines:
        print(line)
    if not passed:
        print("::error::not every job this check stands for passed")
        return 1
    print("every job this check stands for passed")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
