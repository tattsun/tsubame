#!/usr/bin/env python3
"""Checks the rules the GitHub workflows keep (docs/ci.md, docs/release.md).

    python3 -I scripts/check-workflows.py [--self-test] [workflow files]

Without file arguments it reads every .github/workflows/*.yml and *.yaml,
and fails if there is none. Each rule here was a promise in the docs or a
review before it was a check:

* every action is pinned by a full commit hash (`owner/repo@<40 hex>`) or
  is a workflow of this repository (`./...`);
* every checkout keeps no credentials (`persist-credentials: false`);
* every workflow says what its token may do (a top-level `permissions:`),
  and never `write-all`;
* no workflow is started by `pull_request_target` or `workflow_run`, which
  run with the repository's rights on behalf of a pull request;
* a `run:` script (or a `script:` input) interpolates nothing but `matrix`
  values with `${{ }}`: anything else reaches it through `env:`, so that
  no text from a pull request, an input or a branch name becomes shell
  code;
* a step that downloads another run's artifact (`gh run download`, the
  API's `actions/artifacts/<id>/zip`, or the download action with a
  `run-id`) checks which repository that run's code came from
  (`head_repository`): a pull request from a fork can have a branch named
  like any of ours;
* in windows.yml, every step that restores or saves a cache (an
  `actions/cache` action, a known caching action, or a `cache:` input) is
  skipped with `without-caches`, by a condition that cannot be true
  without it; release.yml runs windows.yml with it, has no such step of
  its own, and keeps the signing action from restoring its tools from a
  cache, so that a release is built from nothing a cache could have put
  there;
* release.yml first checks that the commit is on main (a job `on-main`
  with `git merge-base --is-ancestor`), and the job that runs windows.yml
  needs it, so that nothing is built for a release from a commit no review
  merged.

Line-based on purpose (no YAML library on every runner): it reads the
files as they are written here, two spaces a level, keys unquoted. What it
cannot read the way it reads the rest, a flow mapping with a key it checks
(`- {uses: ...}`), is refused rather than skipped. `--self-test` runs the
checks on small examples of each mistake first.
"""

import pathlib
import re
import sys

PINNED = re.compile(r"^[A-Za-z0-9_.-]+/[A-Za-z0-9_./-]+@[0-9a-f]{40}$")
# Keys a flow mapping must not hide: the checks below read them.
CHECKED_KEYS = r"(uses|run|script|if|with|env|permissions|persist-credentials|cache|cache-dependencies|without-caches|on)"
FLOW_MAPPING = re.compile(r"\{(?:[^}]*?[\s,])?['\"]?" + CHECKED_KEYS + r"['\"]?\s*:")
# Actions that restore or save a cache whatever their inputs say.
CACHE_ACTION = re.compile(r"^(actions/cache(/[\w.-]+)?|swatinem/rust-cache|mozilla-actions/sccache-action)@", re.IGNORECASE)
TRIGGERS_REFUSED = re.compile(r"(?<![\w-])(pull_request_target|workflow_run)(?![\w-])")
BLOCK_SCALAR = re.compile(r"^[|>][0-9+-]*$")
EXPRESSION = re.compile(r"\$\{\{(.*?)\}\}")
# A context named in an expression: the first name of a dotted reference
# (`matrix.runner` names `matrix`, not `runner`).
CONTEXT = re.compile(r"(?<![\w.])(github|inputs|steps|needs|env|vars|secrets|runner|job|jobs|strategy|matrix)\b")


def indent(line):
    return len(line) - len(line.lstrip(" "))


def value(line, key):
    """The value of `key:` on this line (also after a list's `- `, and with
    the key quoted or a space before the colon), or None."""
    quoted = "(?:" + re.escape(key) + "|'" + re.escape(key) + "'|\"" + re.escape(key) + "\")"
    match = re.match(r"^\s*(?:-\s+)?" + quoted + r"\s*:(?:\s+(.*?))?\s*$", line)
    if not match:
        return None
    text = match.group(1) or ""
    if text.startswith("#"):
        text = ""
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


def scalar_end(lines, at):
    """The line after the value of the key on line `at`: its block scalar,
    or the plain or quoted scalar continued on more indented lines."""
    base = indent(lines[at])
    end = at + 1
    while end < len(lines) and (not lines[end].strip() or indent(lines[end]) > base):
        end += 1
    return end


def run_blocks(lines):
    """(line number of the key, line after the value, text) of every
    `run:` script and `script:` input (actions/github-script), whole, over
    as many lines as it takes."""
    i = 0
    while i < len(lines):
        line = lines[i]
        text = value(line, "run")
        if text is None:
            text = value(line, "script")
        if text is None:
            i += 1
            continue
        end = scalar_end(lines, i)
        if BLOCK_SCALAR.match(text):
            yield i, end, "\n".join(lines[i + 1 : end])
        else:
            yield i, end, "\n".join([line] + lines[i + 1 : end])
        i = end


def outside_scripts(lines):
    """The line numbers that are not inside a script, and not comments."""
    inside = set()
    for start, end, _ in run_blocks(lines):
        inside.update(range(start, end))
    return [n for n, line in enumerate(lines) if n not in inside and not line.lstrip().startswith("#")]


def is_cache_step(lines, start, end):
    """Whether the step on lines start..end restores or saves a cache."""
    for line in lines[start:end]:
        uses = value(line, "uses")
        if uses is not None and CACHE_ACTION.match(uses):
            return True
        cache = value(line, "cache")
        if cache is not None and cache.lower() not in ("", "false"):
            return True
    return False


def skipped_without_caches(condition):
    """Whether an `if:` cannot be true while `without-caches` is: the
    negated input is one of its `&&` terms, and nothing is `||`ed."""
    text = condition.strip()
    if text.startswith("${{") and text.endswith("}}"):
        text = text[3:-2]
    if "||" in text:
        return False
    return "!inputs.without-caches" in (term.strip() for term in text.split("&&"))


def check(name, text):
    """The rules broken in one workflow file, as messages."""
    lines = text.splitlines()
    problems = []
    if not any(re.match(r"^(permissions|'permissions'|\"permissions\")\s*:", line) for line in lines):
        problems.append(f"{name}: no top-level permissions:")
    for number in outside_scripts(lines):
        line = lines[number]
        where = f"{name}:{number + 1}"
        if FLOW_MAPPING.search(EXPRESSION.sub("", line)):
            problems.append(f"{where}: a flow mapping (`{{...}}`) with a key this check reads; write it as a block")
        if TRIGGERS_REFUSED.search(line.split(" #")[0]):
            problems.append(f"{where}: `pull_request_target` and `workflow_run` are not used here")
        if (value(line, "permissions") or "").lower() == "write-all":
            problems.append(f"{where}: `permissions: write-all`; name what the token may write")
    for number, line in enumerate(lines):
        uses = value(line, "uses")
        if uses is None:
            continue
        where = f"{name}:{number + 1}"
        if not (uses.startswith("./") or PINNED.match(uses)):
            problems.append(f"{where}: `{uses}` is not pinned by a full commit hash")
        start, end = step_bounds(lines, number)
        if uses.lower().startswith("actions/checkout@"):
            if not any(value(other, "persist-credentials") == "false" for other in lines[start:end]):
                problems.append(f"{where}: a checkout without persist-credentials: false")
        if uses.lower().startswith("actions/download-artifact@"):
            if any(value(other, "run-id") is not None for other in lines[start:end]):
                if not any("head_repository" in other for other in lines[start:end]):
                    problems.append(f"{where}: another run's artifact, without checking that run's head_repository")
    for number, _, script in run_blocks(lines):
        for expression in EXPRESSION.findall(script.replace("\n", " ")):
            contexts = set(CONTEXT.findall(expression))
            if contexts - {"matrix"}:
                problems.append(
                    f"{name}:{number + 1}: `${{{{{expression}}}}}` in a run script; pass it through env:"
                )
        if "${{" in EXPRESSION.sub("", script.replace("\n", " ")):
            problems.append(f"{name}:{number + 1}: an expression this check cannot read in a run script")
        if re.search(r"\bgh\s+run\s+download\b|\bactions/artifacts/\S*/zip\b", script):
            start, end = step_bounds(lines, number)
            if "head_repository" not in "\n".join(lines[start:end]):
                problems.append(f"{name}:{number + 1}: another run's artifact, without checking that run's head_repository")
    steps = sorted({step_bounds(lines, n) for n, line in enumerate(lines) if re.match(r"^\s*-\s", line)})
    if name.endswith("windows.yml"):
        for start, end in steps:
            if not is_cache_step(lines, start, end):
                continue
            conditions = [value(other, "if") or "" for other in lines[start:end]]
            if not any(skipped_without_caches(condition) for condition in conditions):
                problems.append(f"{name}:{start + 1}: a cache step that `without-caches` does not skip")
    if name.endswith("release.yml"):
        for start, end in steps:
            if is_cache_step(lines, start, end):
                problems.append(f"{name}:{start + 1}: a cache step in a release")
            for line in lines[start:end]:
                uses = value(line, "uses") or ""
                if uses.lower().startswith("azure/artifact-signing-action@") and not any(
                    value(other, "cache-dependencies") == "false" for other in lines[start:end]
                ):
                    problems.append(f"{name}:{start + 1}: the signing action without cache-dependencies: false")
        calls = [n for n, line in enumerate(lines) if value(line, "uses") == "./.github/workflows/windows.yml"]
        for number in calls:
            # The job's keys are at the indentation of `uses:`.
            body = lines[job_start(lines, number) : job_end(lines, number)]
            if not any(value(other, "without-caches") == "true" for other in body):
                problems.append(f"{name}:{number + 1}: windows.yml is called without `without-caches: true`")
            if not any("on-main" in re.split(r"[\s,\[\]]+", value(other, "needs") or "") for other in body):
                problems.append(f"{name}:{number + 1}: windows.yml is called before the commit is known to be on main")
        if not calls:
            problems.append(f"{name}: windows.yml is not called")
        on_main = [n for n, line in enumerate(lines) if re.match(r"^  on-main:\s*$", line)]
        checked = any(
            "merge-base --is-ancestor" in script and "origin/main" in script
            for start, _, script in run_blocks(lines)
            if on_main and start > on_main[0] and start < job_end(lines, on_main[0] + 1)
        )
        if not checked:
            problems.append(f"{name}: no job `on-main` checks that the commit is on main")
    return problems


def job_start(lines, at):
    """The line of the job's name, for a key of the job at line `at`."""
    base = indent(lines[at])
    start = at
    while start > 0 and (not lines[start].strip() or indent(lines[start]) >= base):
        start -= 1
    return start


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
    checkout = "      - uses: actions/checkout@0123456789abcdef0123456789abcdef01234567 # v1\n"
    script = '        run: |\n          echo "$REF ${{ matrix.os }}"\n'
    cases.update(
        {
            # Found by the second security review: each passed before.
            "quoted key": good.replace("      - uses: actions/checkout@0123456789abcdef0123456789abcdef01234567", '      - "uses": actions/checkout@v4'),
            "space before the colon": good.replace("      - uses: actions/checkout@0123456789abcdef0123456789abcdef01234567", "      - uses : actions/checkout@v4"),
            "flow mapping": good.replace(checkout + "        with:\n          persist-credentials: false\n", "      - {uses: actions/checkout@v4}\n"),
            "checkout spelled otherwise": good.replace("actions/checkout@", "Actions/Checkout@").replace("persist-credentials: false", "fetch-depth: 1"),
            "block scalar with an indentation indicator": good.replace(script, "        run: |2\n          echo ${{ github.head_ref }}\n"),
            "expression over two lines": good.replace(script, "        run: |\n          echo ${{\n            github.head_ref }}\n"),
            "plain scalar over two lines": good.replace(script, "        run: echo\n          ${{ github.head_ref }}\n"),
            "github-script": good.replace(script, "        uses: actions/github-script@0123456789abcdef0123456789abcdef01234567\n        with:\n          script: |\n            core.info('${{ github.head_ref }}')\n"),
            "write-all": good.replace("permissions:\n  contents: read\n", "permissions: write-all\n"),
            "write-all in a job": good.replace("  a:\n", "  a:\n    permissions: write-all\n"),
            "pull_request_target": good.replace("permissions:", "on:\n  pull_request_target:\npermissions:"),
            "workflow_run": good.replace("permissions:", "on: [push, workflow_run]\npermissions:"),
            "another run's artifact": good.replace(script, '        run: gh run download "$RUN" --name x\n'),
            "another run's artifact by the API": good.replace(script, '        run: gh api "repos/$R/actions/artifacts/$ID/zip" > a.zip\n'),
            "another run's artifact by curl": good.replace(script, '        run: curl -o a.zip "$API/actions/artifacts/$ID/zip"\n'),
            "another run's artifact by action": good.replace(script, "        uses: actions/download-artifact@0123456789abcdef0123456789abcdef01234567\n        with:\n          run-id: ${{ inputs.run }}\n"),
        }
    )
    for what, text in cases.items():
        assert check("bad.yml", text), f"self-test: {what} was not caught"
    checked_download = good.replace(script, '        run: |\n          gh api "repos/$R/actions/runs/$RUN" --jq .head_repository.full_name\n          gh run download "$RUN"\n')
    assert check("good.yml", checked_download) == [], check("good.yml", checked_download)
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
    also_gated = gated.replace("!inputs.without-caches", "!cancelled() && !inputs.without-caches")
    assert check("windows.yml", also_gated) == [], check("windows.yml", also_gated)
    caches = {
        "restore only": cache.replace("actions/cache@", "actions/cache/restore@"),
        "spelled otherwise": cache.replace("actions/cache@", "Actions/Cache@"),
        "rust-cache": cache.replace("actions/cache@", "Swatinem/rust-cache@"),
        "a cache: input": cache.replace("actions/cache@", "actions/setup-python@").replace("path: x", "cache: pip"),
        "a condition that is true anyway": gated.replace("!inputs.without-caches", "!inputs.without-caches || true"),
        "a condition that only mentions it": gated.replace("!inputs.without-caches", "!inputs.without-caches-not"),
    }
    for what, text in caches.items():
        assert check("windows.yml", text), f"self-test: a cache step ({what}) was not caught"
    on_main = """  on-main:
    steps:
      - uses: actions/checkout@0123456789abcdef0123456789abcdef01234567
        with:
          persist-credentials: false
      - run: |
          git fetch origin +refs/heads/main:refs/remotes/origin/main
          git merge-base --is-ancestor "$GITHUB_SHA" refs/remotes/origin/main
"""
    assert check("release.yml", cache.replace("jobs:\n", "jobs:\n" + on_main + "  test:\n    needs: on-main\n    uses: ./.github/workflows/windows.yml\n    with:\n      without-caches: true\n")), (
        "self-test: a cache step in release.yml was not caught"
    )
    signing = """permissions: {}
jobs:
""" + on_main + """  test:
    needs: on-main
    uses: ./.github/workflows/windows.yml
    with:
      without-caches: true
  sign:
    steps:
      - name: Sign
        uses: Azure/artifact-signing-action@0123456789abcdef0123456789abcdef01234567
        with:
          cache-dependencies: false
"""
    assert check("release.yml", signing) == [], check("release.yml", signing)
    assert check("release.yml", signing.replace("          cache-dependencies: false\n", "")), (
        "self-test: the signing action's own cache was not caught"
    )
    release = """permissions: {}
jobs:
""" + on_main + """  test:
    needs: on-main
    uses: ./.github/workflows/windows.yml
    permissions:
      contents: read
"""
    assert check("release.yml", release), "self-test: a release with caches was not caught"
    release_ok = release.replace("    permissions:\n      contents", "    with:\n      without-caches: true\n    permissions:\n      contents")
    assert check("release.yml", release_ok) == [], check("release.yml", release_ok)
    # Not checking that the commit is on main, or not before building.
    assert check("release.yml", release_ok.replace("    needs: on-main\n", "")), (
        "self-test: windows.yml called without needing on-main was not caught"
    )
    assert check("release.yml", release_ok.replace("--is-ancestor", "--octopus")), (
        "self-test: on-main without the ancestry check was not caught"
    )
    assert check("release.yml", release_ok.replace("  on-main:", "  later:").replace("needs: on-main", "needs: later")), (
        "self-test: a release without an on-main job was not caught"
    )
    print("self-test: every mistake is caught")


def main(arguments):
    if arguments[:1] == ["--self-test"]:
        self_test()
        arguments = arguments[1:]
    workflows = pathlib.Path(".github/workflows")
    paths = [pathlib.Path(a) for a in arguments] or sorted([*workflows.glob("*.yml"), *workflows.glob("*.yaml")])
    if not paths:
        # Run from the wrong directory, or the files renamed: not a pass.
        print("no workflow files found")
        return 1
    problems = []
    for path in paths:
        problems += check(path.name, path.read_text(encoding="utf-8"))
    for problem in problems:
        print(problem)
    print(f"{len(paths)} workflow(s), {len(problems)} problem(s)")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
