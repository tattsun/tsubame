#!/usr/bin/env python3
"""Runs what `cargo test` runs, several test programs at a time.

    python3 -I -B scripts/ci-test.py [--jobs N] [--alone PACKAGE/TARGET]...
                                     [--first PACKAGE/TARGET]...
                                     [--split PACKAGE/TARGET]... [--no-doc]
                                     [-- <arguments for cargo test>]
    python3 -I -B scripts/ci-test.py --self-test

`cargo test` runs one test program after another, and most of this
workspace's wait for something (a host that starts, a time limit) more than
they compute. This builds them with `cargo test --no-run` and runs every one
that Cargo names, `--jobs` at a time (default: the processors), each in its
package's directory as Cargo does. `cargo test --doc`, the documentation
tests, which `cargo test` runs last, is one of those that run at a time.
Nothing is left out and nothing is run twice: a program that Cargo built as
a test is run, whatever its name, and one that fails stops no other (as with
`--no-fail-fast`).

A program's output is printed when it has ended, in one piece; those that
failed are printed again at the end. `--first` starts a program before the
others: the longest, which would otherwise be waited for alone. `--alone`
runs one while nothing else runs, before all others: a test that looks at
what every program of the user shares, and would find what another test
program has there for a moment. `--split` runs each test of a program that
runs them one after another in a process of its own, before the others: it
names its tests with `--list`, and each process must have run exactly one.
"""

import json
import os
import re
import subprocess
import sys
import threading
import time

LISTED = re.compile(r"^(\S+): test$", re.MULTILINE)
RAN = re.compile(r"^test \S+ \.\.\. (ok|FAILED|ignored)", re.MULTILINE)
DOCUMENTATION = "the documentation tests"
RESULT = re.compile(r"^test result: .*?(\d+) passed; (\d+) failed; (\d+) ignored", re.MULTILINE)


def programs(lines):
    """The test programs in Cargo's JSON messages: (name, command, directory)."""
    found = []
    for line in lines:
        if not line.startswith("{"):
            continue
        message = json.loads(line)
        if message.get("reason") != "compiler-artifact" or not message.get("executable"):
            continue
        if not message["profile"]["test"]:
            continue
        directory = os.path.dirname(message["manifest_path"])
        target = message["target"]
        # A library and a program of one package may share a name.
        kind = target["kind"][0]
        name = target["name"] if kind == "test" else f"{target['name']} ({'bin' if kind == 'bin' else 'lib'})"
        found.append((f"{os.path.basename(directory)}/{name}", [message["executable"]], directory))
    return found


def by_test(entry):
    """One entry for each test the program lists. A program that lists none
    is an error: its tests would silently not run."""
    name, command, directory = entry
    listed = subprocess.run([*command, "--list"], cwd=directory, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE)
    tests = LISTED.findall(listed.stdout.decode("utf-8", "replace"))
    if listed.returncode or not tests or len(set(tests)) != len(tests):
        raise SystemExit(f"error: {name} --list did not name its tests (exit code {listed.returncode})")
    return [(f"{name}: {test}", [*command, "--exact", test], directory) for test in tests]


def in_order(found, alone, first):
    """(the programs in `alone`, the others with those in `first` at the
    front), each in the order named. A name that is no test program is an
    error: a renamed one would silently lose its place."""
    missing = [name for name in [*alone, *first] if name not in [entry[0] for entry in found]]
    if missing:
        raise SystemExit(f"error: no such test program: {', '.join(missing)}")
    apart = sorted((entry for entry in found if entry[0] in alone), key=lambda entry: alone.index(entry[0]))
    others = [entry for entry in found if entry[0] not in alone]
    return apart, sorted(others, key=lambda entry: first.index(entry[0]) if entry[0] in first else len(first))


def run_all(found, jobs, report):
    """Runs every program, `jobs` at a time; calls report(name, code, output, seconds)."""
    waiting = list(found)
    lock = threading.Lock()

    def worker():
        while True:
            with lock:
                if not waiting:
                    return
                name, command, directory = waiting.pop(0)
            started = time.monotonic()
            try:
                done = subprocess.run(command, cwd=directory, stdin=subprocess.DEVNULL,
                                      stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
                code, output = done.returncode, done.stdout.decode("utf-8", "replace")
            except OSError as error:
                code, output = -1, f"could not be started: {error}\n"
            if "--exact" in command and len(RAN.findall(output)) != 1:
                code, output = code or -1, output + "error: this process was to run one test\n"
            with lock:
                report(name, code, output, time.monotonic() - started)

    threads = [threading.Thread(target=worker) for _ in range(jobs)]
    for thread in threads:
        thread.start()
    for thread in threads:
        thread.join()


def main(arguments):
    jobs, alone, first, split, doc, cargo = os.cpu_count() or 1, [], [], [], True, []
    while arguments:
        argument = arguments.pop(0)
        if argument == "--":
            cargo, arguments = arguments, []
        elif argument == "--jobs":
            jobs = int(arguments.pop(0))
        elif argument == "--alone":
            alone.append(arguments.pop(0))
        elif argument == "--first":
            first.append(arguments.pop(0))
        elif argument == "--split":
            split.append(arguments.pop(0))
        elif argument == "--no-doc":
            doc = False
        else:
            raise SystemExit(__doc__)
    # The runner's console is not UTF-8 on Windows; the tests' output is.
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")

    built = subprocess.run(["cargo", "test", "--no-run", "--message-format=json-render-diagnostics", *cargo],
                           stdout=subprocess.PIPE)
    if built.returncode:
        return built.returncode
    found = programs(built.stdout.decode("utf-8").splitlines())
    if not found:
        print("error: Cargo named no test program", file=sys.stderr)
        return 1
    apart, others = in_order(found, alone, [*split, *first])
    others = [part for entry in others for part in (by_test(entry) if entry[0] in split else [entry])]
    if doc:
        # The documentation tests: beside the programs, and first, because
        # compiling them takes long. Cargo runs none of the programs, so
        # nothing waits for its lock.
        others.insert(0, (DOCUMENTATION, ["cargo", "test", "--doc", "--no-fail-fast", *cargo], os.getcwd()))

    failed, passed, ignored, longest = [], 0, 0, []

    def report(name, code, output, seconds):
        nonlocal passed, ignored
        for result in RESULT.finditer(output):
            passed += int(result[1])
            ignored += int(result[3])
        longest.append((seconds, name))
        print(f"::group::{name}: {'ok' if code == 0 else f'FAILED (exit code {code})'}, {seconds:.1f} s")
        print(output.rstrip("\n"))
        print("::endgroup::", flush=True)
        if code:
            failed.append((name, code, output))

    started = time.monotonic()
    run_all(apart, 1, report)
    run_all(others, jobs, report)
    print(f"{len(found)} test programs{' and the documentation tests' if doc else ''} in "
          f"{len(apart) + len(others)} processes, {jobs} at a time, in "
          f"{time.monotonic() - started:.1f} s: {passed} tests passed, {ignored} ignored, "
          f"{len(failed)} processes failed; the longest: "
          + ", ".join(f"{name} {seconds:.1f} s" for seconds, name in sorted(longest, reverse=True)[:5]), flush=True)
    for name, code, output in failed:
        print(f"\n---- {name} (exit code {code}) ----\n{output}", flush=True)
        print(f"::error::{name} failed (exit code {code})", flush=True)
    return 1 if failed else 0


def self_test():
    def artifact(kind, name, test=True, executable="/x"):
        return json.dumps({
            "reason": "compiler-artifact", "manifest_path": "/w/crates/a/Cargo.toml", "executable": executable,
            "target": {"kind": [kind], "name": name}, "profile": {"test": test},
        })

    lines = [
        artifact("lib", "a"), artifact("bin", "a"), artifact("test", "slow"), artifact("cdylib", "c"),
        artifact("bin", "tool", test=False), artifact("lib", "b", executable=None),
        '{"reason":"build-finished","success":true}', "not JSON",
    ]
    names = [entry[0] for entry in programs(lines)]
    assert names == ["a/a (lib)", "a/a (bin)", "a/slow", "a/c (lib)"], names
    assert all(entry[2] == "/w/crates/a" for entry in programs(lines))
    ordered = [[entry[0] for entry in part] for part in in_order(programs(lines), ["a/a (bin)"], ["a/slow"])]
    assert ordered == [["a/a (bin)"], ["a/slow", "a/a (lib)", "a/c (lib)"]], ordered
    for alone, first in ([], ["a/gone"]), (["a/gone"], []):
        try:
            in_order(programs(lines), alone, first)
        except SystemExit:
            continue
        raise AssertionError("a name that is no test program was accepted")
    # Every program is run, also after one that failed or cannot start.
    here = os.getcwd()
    seen = {}
    run_all([("missing", [os.path.join(here, "no-such-program")], here), ("python", [sys.executable], here)] * 3, 2,
            lambda name, code, output, seconds: seen.setdefault(name, []).append(code))
    assert seen == {"missing": [-1] * 3, "python": [0] * 3}, seen
    # A program that is split runs each test it lists, once, and a process
    # that ran none fails.
    stand_in = ("import sys\n"
                "tests = sys.argv[1].split(',')\n"
                "if '--list' in sys.argv: print(*[f'{test}: test' for test in tests], sep='\\n')\n"
                "else: print(*[f'test {test} ... ok' for test in tests if test == sys.argv[-1] != 'gone'], sep='\\n')\n")
    parts = by_test(("p/slow", [sys.executable, "-I", "-c", stand_in, "one,gone"], here))
    assert [part[0] for part in parts] == ["p/slow: one", "p/slow: gone"], parts
    seen = {}
    run_all(parts, 2, lambda name, code, output, seconds: seen.setdefault(name, code))
    assert seen == {"p/slow: one": 0, "p/slow: gone": -1}, seen
    try:
        by_test(("p/slow", [sys.executable, "-I", "-c", "print('no tests')"], here))
    except SystemExit:
        pass
    else:
        raise AssertionError("a program that lists no test was split")
    assert RESULT.search("test result: ok. 9 passed; 0 failed; 1 ignored; 0 measured").groups() == ("9", "0", "1")
    print("ci-test.py: self-test passed")
    return 0


if __name__ == "__main__":
    sys.exit(self_test() if sys.argv[1:] == ["--self-test"] else main(sys.argv[1:]))
