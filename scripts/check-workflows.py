#!/usr/bin/env python3
"""Checks the rules the GitHub workflows keep (docs/ci.md, docs/release.md).

    python3 -I scripts/check-workflows.py [--self-test] [workflow files]

Without file arguments it reads every .github/workflows/*.yml. Each rule
here was a promise in the docs or a review before it was a check:

* every action is pinned by a full commit hash (`owner/repo@<40 hex>`) or
  is a workflow of this repository (`./...`);
* every checkout keeps no credentials (`persist-credentials: false`);
* every workflow says what its token may do (a top-level `permissions:`);
* a `run:` script interpolates nothing but `matrix` values with `${{ }}`:
  anything else reaches it through `env:`, so that no text from a pull
  request, an input or a branch name becomes shell code;
* in windows.yml, every cache step is skipped with `without-caches`, and
  release.yml runs windows.yml with it, so that a release is built from
  nothing a cache could have put there.

Line-based on purpose (no YAML library on every runner): it reads the
files as they are written here, two spaces a level. `--self-test` runs the
checks on small examples of each mistake first.
"""

import pathlib
import re
import sys

PINNED = re.compile(r"^[A-Za-z0-9_.-]+/[A-Za-z0-9_./-]+@[0-9a-f]{40}$")
EXPRESSION = re.compile(r"\$\{\{(.*?)\}\}")
# A context named in an expression: the first name of a dotted reference
# (`matrix.runner` names `matrix`, not `runner`).
CONTEXT = re.compile(r"(?<![\w.])(github|inputs|steps|needs|env|vars|secrets|runner|job|jobs|strategy|matrix)\b")


def indent(line):
    return len(line) - len(line.lstrip(" "))


def value(line, key):
    """The value of `key:` on this line (also after a list's `- `), or None."""
    match = re.match(r"^\s*(?:-\s+)?" + re.escape(key) + r":\s*(.*?)\s*$", line)
    if not match:
        return None
    text = match.group(1)
    if " #" in text:
        text = text[: text.index(" #")].rstrip()
    return text.strip("'\"")


def step_bounds(lines, at):
    """The first and last line of the list item (step) holding line `at`."""
    start = at
    while start > 0 and not re.match(r"^\s*-\s", lines[start]):
        start -= 1
    dash = indent(lines[start])
    end = start + 1
    while end < len(lines):
        line = lines[end]
        if line.strip() and not line.lstrip().startswith("#") and indent(line) <= dash:
            break
        end += 1
    return start, end


def run_blocks(lines):
    """(line number, text) of every line of every `run:` script."""
    i = 0
    while i < len(lines):
        line = lines[i]
        text = value(line, "run")
        if text is None:
            i += 1
            continue
        if text in ("|", ">", "|-", ">-", "|+", ">+"):
            base = indent(line)
            i += 1
            while i < len(lines) and (not lines[i].strip() or indent(lines[i]) > base):
                yield i, lines[i]
                i += 1
        else:
            yield i, line
            i += 1


def check(name, text):
    """The rules broken in one workflow file, as messages."""
    lines = text.splitlines()
    problems = []
    if not any(re.match(r"^permissions:", line) for line in lines):
        problems.append(f"{name}: no top-level permissions:")
    for number, line in enumerate(lines):
        uses = value(line, "uses")
        if uses is None:
            continue
        where = f"{name}:{number + 1}"
        if not (uses.startswith("./") or PINNED.match(uses)):
            problems.append(f"{where}: `{uses}` is not pinned by a full commit hash")
        if uses.startswith("actions/checkout@"):
            start, end = step_bounds(lines, number)
            if not any(value(other, "persist-credentials") == "false" for other in lines[start:end]):
                problems.append(f"{where}: a checkout without persist-credentials: false")
    for number, line in run_blocks(lines):
        for expression in EXPRESSION.findall(line):
            contexts = set(CONTEXT.findall(expression))
            if contexts - {"matrix"}:
                problems.append(
                    f"{name}:{number + 1}: `${{{{{expression}}}}}` in a run script; pass it through env:"
                )
    if name.endswith("windows.yml"):
        for number, line in enumerate(lines):
            uses = value(line, "uses")
            if uses is None or not uses.startswith("actions/cache@"):
                continue
            start, end = step_bounds(lines, number)
            conditions = [value(other, "if") or "" for other in lines[start:end]]
            if not any("!inputs.without-caches" in condition for condition in conditions):
                problems.append(f"{name}:{number + 1}: a cache step that `without-caches` does not skip")
    if name.endswith("release.yml"):
        calls = [n for n, line in enumerate(lines) if value(line, "uses") == "./.github/workflows/windows.yml"]
        for number in calls:
            # The job's keys are at the indentation of `uses:`.
            body = lines[number : job_end(lines, number)]
            if not any(value(other, "without-caches") == "true" for other in body):
                problems.append(f"{name}:{number + 1}: windows.yml is called without `without-caches: true`")
        if not calls:
            problems.append(f"{name}: windows.yml is not called")
    return problems


def job_end(lines, at):
    """The line after the job whose `uses:` is at line `at`."""
    base = indent(lines[at])
    end = at + 1
    while end < len(lines) and (not lines[end].strip() or indent(lines[end]) >= base):
        end += 1
    return end


def self_test():
    good = """name: x
permissions:
  contents: read
jobs:
  a:
    steps:
      - uses: actions/checkout@0123456789abcdef0123456789abcdef01234567 # v1
        with:
          persist-credentials: false
      - name: script
        env:
          REF: ${{ github.head_ref }}
        run: |
          echo "$REF ${{ matrix.os }}"
"""
    assert check("good.yml", good) == [], check("good.yml", good)
    cases = {
        "not pinned": good.replace("@0123456789abcdef0123456789abcdef01234567", "@v4"),
        "credentials": good.replace("persist-credentials: false", "fetch-depth: 1"),
        "permissions": good.replace("permissions:\n  contents: read\n", ""),
        "interpolation": good.replace("$REF ${{ matrix.os }}", "${{ github.head_ref }}"),
        "interpolation beside matrix": good.replace("$REF ${{ matrix.os }}", "${{ matrix.os }} ${{ steps.a.outputs.b }}"),
        "inline run": good.replace('run: |\n          echo "$REF ${{ matrix.os }}"', "run: echo ${{ inputs.x }}"),
    }
    for what, text in cases.items():
        assert check("bad.yml", text), f"self-test: {what} was not caught"
    cache = """permissions: {}
jobs:
  a:
    steps:
      - name: Cache
        uses: actions/cache@0123456789abcdef0123456789abcdef01234567
        with:
          path: x
"""
    assert check("windows.yml", cache), "self-test: an ungated cache step was not caught"
    gated = cache.replace("        uses: actions/cache", "        if: ${{ !inputs.without-caches }}\n        uses: actions/cache")
    assert check("windows.yml", gated) == [], check("windows.yml", gated)
    release = """permissions: {}
jobs:
  test:
    uses: ./.github/workflows/windows.yml
    permissions:
      contents: read
"""
    assert check("release.yml", release), "self-test: a release with caches was not caught"
    release_ok = release.replace("    permissions:\n      contents", "    with:\n      without-caches: true\n    permissions:\n      contents")
    assert check("release.yml", release_ok) == [], check("release.yml", release_ok)
    print("self-test: every mistake is caught")


def main(arguments):
    if arguments[:1] == ["--self-test"]:
        self_test()
        arguments = arguments[1:]
    paths = [pathlib.Path(a) for a in arguments] or sorted(pathlib.Path(".github/workflows").glob("*.yml"))
    problems = []
    for path in paths:
        problems += check(path.name, path.read_text(encoding="utf-8"))
    for problem in problems:
        print(problem)
    print(f"{len(paths)} workflow(s), {len(problems)} problem(s)")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
