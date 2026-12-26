#!/usr/bin/env python3
"""Checks the rules the GitHub workflows keep (docs/ci.md, docs/release.md).

    python3 -I scripts/check-workflows.py [--self-test] [workflow files]

Without file arguments it reads every .github/workflows/*.yml and *.yaml,
and fails if there is none. The rules:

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
  (`head_repository`, outside a comment): a pull request from a fork can
  have a branch named like any of ours;
* in windows.yml and macos.yml, every step that restores or saves a cache
  (an `actions/cache` action, a known caching action, or a `cache:` input)
  is skipped with `without-caches`, by a condition that cannot be true
  without it; release.yml runs both with it, calls no other workflow and
  has no such step of its own, so that a release is built from nothing a
  cache could have put there;
* in a job whose matrix names parts (`part:`, windows.yml's tests), every
  part a condition names is one of them, so that no step belongs to a part
  that never runs;
* a job's own `concurrency:` (a limit on the runners a workflow takes, in
  one group for every run) says `queue: max`: without it GitHub cancels
  the job that waits in the group when a third comes, and its tests never
  run. One that is to be cancelled says so (`cancel-in-progress:`);
* in checks.yml, whose build caches hold what Cargo built (docs/ci.md,
  "Build caches"), a cache is restored on pull requests only and saved on
  a push only, which is a push to main: its own result never rests on a
  cache, and no pull request changes what another run builds from;
* release.yml first checks that the commit is on main (a job `on-main`
  with `git merge-base --is-ancestor`, in its script or in the repository
  script it runs), and every other job needs it, itself or through the
  jobs it needs, so that nothing is signed or published from a commit
  that was not merged;
* the layout of release.yml (docs/release-ci.md, "What check-workflows.py
  enforces"):
  - it is started by `workflow_dispatch` only, and its top-level
    permissions write nothing;
  - only its jobs `windows-sign`, `macos-sign` and `macos-manifest` name
    an environment, the literal `release`, with an `if:` that has
    `needs.on-main.outputs.signs == 'true'` as an `&&` term and no `||`;
  - a secret appears only in those jobs, by name (`secrets.NAME`), only
    in a step's `env:` (or SignPath's `api-token:`), and no call passes
    `secrets: inherit`; windows.yml and macos.yml name no environment and
    no secret. Every expression is read whole, also over several lines,
    and so are `if:` conditions;
  - no job names both the CI key (`UPDATE_CI_KEY`) and an Apple
    credential (`APPLE_…`): `macos-sign` signs and notarizes, and
    `macos-manifest` signs the macOS update manifest. `macos-manifest`
    needs exactly what `macos-sign` needs, so that the two wait for the
    approval together and one approval covers both;
  - every signing job needs `ask-together`, which ends when both parts are
    ready, so that one approval covers them all. It needs `on-main` alone
    and names the two jobs it waits for (TOGETHER_FOR) by their `name:`:
    a part that failed does not skip the other's signing, and a part that
    is run again does not run the other's jobs again. It has no `if:`
    (skipped, it would skip the signing), is granted `contents: read` and
    `actions: read`, uses no action but checkout and runs only what the
    allowlist below names; and neither job it waits for needs it, directly
    or through others;
  - the signing jobs use no action but checkout, download-artifact,
    upload-artifact and SignPath's, and are granted `contents: read` and
    `attestations: read`, nothing else; `macos-manifest`, which waits
    for `macos-sign`'s artifact, `contents: read` and `actions: read`;
  - the signing jobs, the attest jobs (`*-attest-*`) and the publishing
    jobs run only what an allowlist names: a few commands (`set`, `cd`,
    `printf`, `echo`, `sha256sum`, `cmp`, `tr`) and the release scripts
    (RELEASE_SCRIPTS), with no command substitution, backticks or
    here-documents; no build tool appears in those scripts or the shell
    scripts they run (of scripts/ or packaging/, named by their path, by
    `$root/...` or by `$here/...`, also sourced), and none of those runs a
    program but by its name: not through a variable, nor by a path (into
    a bundle's Contents/MacOS/, an .exe, any other), unless it is a script
    of the repository;
  - `id-token: write` is granted only to the attest jobs, which use no
    action but download-artifact and attest, and to the call of
    macos.yml;
  - `contents: write` only to `windows-publish` and `macos-attach`, whose
    `if:` has `needs.on-main.outputs.mode == 'release'` as an `&&` term at
    its top level, and which need a signing job, directly or through
    others;
  - no Windows job needs a macOS job, directly or through others;
  - the stand-ins (`<signing job>-standin`) run only in a rehearsal
    (`needs.on-main.outputs.mode == 'rehearsal'`, an `&&` term, no `||`),
    with no environment and no secret, and run the signing job's
    `scripts/release-sign-*.sh`;
  - `macos-package`, `macos-sign` and `macos-sign-standin` ask for one
    plain runner label: the signing makes the installer package again
    around the signed bundle and compares it with the unsigned one
    (compare-pkg.py), so one macOS's tools make both. macos.yml has the
    testers' package made on that label in a run of every job
    (`TSUBAME_MACOS_PACKAGE_RUNNER`), so that package-typed tries a
    package built as a release is;
  - a signing job on a macOS runner needs a job `<signing job>-runner` on
    the same label, which needs what the signing job needs (but
    `ask-together`, which waits for it), is granted
    nothing (`permissions: {}`), uses no action, runs only what the
    allowlist above names, and has `needs.on-main.outputs.signs == 'true'`
    as an `&&` term of its `if:`, with no `||`. GitHub asks for an
    environment's approval before it looks for the job's runner: this job
    finds one first, so that nobody is asked while GitHub has none to
    give;
* the updaters' crates and the macOS packages' own files (the scripts they
  run as root, what they tell Installer) are release files whole (MARKED):
  scripts/release-mode.sh's `critical` has each folder with `/*`, so that
  the approval's marker also covers a file added there later;
* every job's key is one this check reads (plain or quoted, alone on its
  line), so that no job escapes the rules above;
* a job that calls a workflow of this repository (`uses:
  ./.github/workflows/...`) grants its token, scope by scope, at least
  what the called workflow asks for: its top-level `permissions:`, and
  each of its jobs' own (or the top-level ones, for a job without).
  GitHub refuses to start a run in which a called job asks for more than
  its caller grants, even a job whose `if:` would skip it, and checks this
  before any job starts. Pull requests never run release.yml, so without
  this check only a release would show it. A grant or a request this check
  cannot read (a flow mapping), and a called workflow it cannot find, are
  refused;
* a pull request that changes only documentation skips nothing on any
  other event, and skips nothing when that cannot be told (docs/ci.md,
  "Pull requests that change only documentation"): the step `files` that
  tells it runs on pull requests only, and prints what
  scripts/ci-docs-only.py said; its output `docs-only` is only ever read by
  steps of the same job, as `steps.files.outputs.docs-only != 'true'`, an
  `&&` term of its expression with no `||` (so an empty output, where the
  step was skipped, runs everything); and release.yml does not use it at
  all;
* windows.yml leaves out only what its job `plan` said need not run
  (scripts/ci-windows-plan.py; docs/ci.md, "What Windows does not test
  again"): an output of `plan` is what the script printed and is only ever
  read as `needs.plan.outputs.<unit> != 'false'`, an `&&` term with no `||`;
  `plan` is not run in a release (`!inputs.without-caches`), which tests
  the package whole; every job that needs it says `!cancelled()` or `always()`;
  and the workflow runs every night, when the script leaves out nothing;
* every check the ruleset requires of a merge into main (REQUIRED_CHECKS
  below, docs/ci.md) is the `name:` of a job as written, without an
  expression: a job that its `if:` skips reports that name unexpanded
  (`build + tests (${{ matrix.os }})`), and the check the ruleset waits
  for would never be reported. It has no `if:` and no `needs:`: a check
  that is skipped counts as passed;
* every job asks for a GitHub-hosted runner: a `runs-on` names hosted
  labels (`ubuntu-*`, `windows-*`, `macos-<version>` with `-large`,
  `-xlarge` or `-intel`), plainly, as a list, or as `${{ matrix.<key> }}`
  whose every value in the job does (a list, or the double-quoted strings
  of an expression); `self-hosted`, any other self-hosted label, a runner
  group and labels this check cannot read are refused (docs/ci.md, "The
  macOS checks": a fork's pull request can change what a workflow runs, so
  no self-hosted runner takes jobs from here);
* the two secrets that ask for the macOS checks on self-hosted runners, the
  token `MACOS_CI_DISPATCH` and the name of the repository that has the
  runners, `MACOS_CI_REPOSITORY`, appear only in macos-gate.yml, each alone
  in its expression, in the `env:` of one step of the job `ask`, whose `if:`
  has `(github.event_name != 'pull_request' ||
  github.event.pull_request.head.repo.full_name == github.repository)` as
  a top-level `&&` term: never for a fork's pull request. macos-gate.yml
  names no environment and no other secret, and passes none on. That
  repository is written in no workflow and is no variable, whose value the
  public logs would show; without it scripts/macos-gate.sh asks nothing
  there, and with it prints and posts neither its name nor the numbers of
  its runs (`--self-test` runs it);
* the held-out half of the evaluation set (docs/evaluation.md) is measured
  on pushes to main only, and only its totals are printed: a step that
  names its file runs under `github.event_name == 'push' && github.ref ==
  'refs/heads/main'`, `&&` terms at the top level of its own `if:` or its
  job's, with `--summary` and nothing that writes sentences (`rm` may name
  it anywhere), and no shell script of scripts/ names it;
* quality.yml reads what its job `plan` found to be left to measure as
  `!= 'false'`, so that a plan that failed measures everything, but for
  `complete`, which makes the run a record and is read as `== 'true'`
  (scripts/ci-measured.py);
* macos.yml's steps are those of the tables in scripts/macos-ci/<job>.sh,
  which self-hosted runners run whole: each job's script steps in the
  table's order, under the table's names, `if:` conditions and time
  limits, with an `id:` on every step another waits for; any other `run:`
  in macos.yml is one line that only writes $GITHUB_OUTPUT.

Line-based on purpose (no YAML library on every runner): it reads the
files as they are written here, two spaces a level, keys unquoted. What it
cannot read the way it reads the rest, a flow mapping with a key it checks
(`- {uses: ...}`), is refused rather than skipped. `--self-test` runs the
checks on small examples of each mistake first.
"""

import fnmatch
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile

PINNED = re.compile(r"^[A-Za-z0-9_.-]+/[A-Za-z0-9_./-]+@[0-9a-f]{40}$")
# Keys a flow mapping must not hide: the checks below read them.
CHECKED_KEYS = r"(uses|run|script|if|with|env|permissions|persist-credentials|cache|cache-dependencies|without-caches|on)"
FLOW_MAPPING = re.compile(r"\{(?:[^}]*?[\s,])?['\"]?" + CHECKED_KEYS + r"['\"]?\s*:")
# Actions that restore or save a cache whatever their inputs say.
CACHE_ACTION = re.compile(r"^(actions/cache(/[\w.-]+)?|swatinem/rust-cache|mozilla-actions/sccache-action)@", re.IGNORECASE)
TRIGGERS_REFUSED = re.compile(r"(?<![\w-])(pull_request_target|workflow_run)(?![\w-])")
BLOCK_SCALAR = re.compile(r"^[|>][0-9+-]*$")
EXPRESSION = re.compile(r"\$\{\{(.*?)\}\}")
TOP_PERMISSIONS = re.compile(r"^(permissions|'permissions'|\"permissions\")\s*:")
# What a token may do in one scope, from least to most.
LEVELS = {"none": 0, "read": 1, "write": 2}
# A context named in an expression: the first name of a dotted reference
# (`matrix.runner` names `matrix`, not `runner`).
CONTEXT = re.compile(r"(?<![\w.])(github|inputs|steps|needs|env|vars|secrets|runner|job|jobs|strategy|matrix)\b")
# The workflows release.yml runs: their cache steps must be skipped in a
# release. A call of any other is refused.
RELEASE_CALLED = ("windows.yml", "macos.yml")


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


def check(name, text, read=lambda path: None):
    """The rules broken in one workflow file, as messages. `read` gives a
    repository script's text by its path, or None."""
    lines = text.splitlines()
    problems = []
    if not any(TOP_PERMISSIONS.match(line) for line in lines):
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
                if not any("head_repository" in code(other) for other in lines[start:end]):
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
            if "head_repository" not in "\n".join(code(other) for other in lines[start:end]):
                problems.append(f"{name}:{number + 1}: another run's artifact, without checking that run's head_repository")
    for number in unreadable_job_keys(lines):
        problems.append(f"{name}:{number + 1}: a job key this check cannot read; write `<id>:` alone on its line")
    steps = sorted({step_bounds(lines, n) for n, line in enumerate(lines) if re.match(r"^\s*-\s", line)})
    if name.endswith(RELEASE_CALLED):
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
                # Azure's signing action, should one be used, takes its tools
                # from a cache unless told not to.
                if uses.lower().startswith("azure/artifact-signing-action@") and not any(
                    value(other, "cache-dependencies") == "false" for other in lines[start:end]
                ):
                    problems.append(f"{name}:{start + 1}: the signing action without cache-dependencies: false")
        calls = [n for n, line in enumerate(lines) if (value(line, "uses") or "").startswith("./")]
        called = set()
        for number in calls:
            workflow = pathlib.PurePosixPath(value(lines[number], "uses")).name
            called.add(workflow)
            if workflow not in RELEASE_CALLED:
                problems.append(f"{name}:{number + 1}: {workflow} is called, and nothing checks its cache steps")
            # The job's keys are at the indentation of `uses:`.
            body = lines[job_start(lines, number) : job_end(lines, number)]
            if not any(value(other, "without-caches") == "true" for other in body):
                problems.append(f"{name}:{number + 1}: {workflow} is called without `without-caches: true`")
        for workflow in RELEASE_CALLED:
            if workflow not in called:
                problems.append(f"{name}: {workflow} is not called")
        problems += before_on_main(name, lines)
        on_main = [n for n, line in enumerate(lines) if re.match(r"^  on-main:\s*$", line)]
        checked = any(
            "merge-base --is-ancestor" in text and "origin/main" in text
            for start, _, script in run_blocks(lines)
            if on_main and start > on_main[0] and start < job_end(lines, on_main[0] + 1)
            for text in [script, *(read(path) or "" for path in SCRIPT.findall(script))]
        )
        if not checked:
            problems.append(f"{name}: no job `on-main` checks that the commit is on main")
        problems += check_release_layout(name, lines, read)
    if name.endswith(RELEASE_CALLED):
        for number in outside_scripts(lines):
            if value(lines[number], "environment") is not None:
                problems.append(f"{name}:{number + 1}: an environment in a workflow release.yml calls")
        for number, _ in secret_uses(lines):
            problems.append(f"{name}:{number + 1}: a secret in a workflow release.yml calls")
        for number, line in enumerate(lines):
            if value(code(line), "secrets") is not None:
                problems.append(f"{name}:{number + 1}: a secret in a workflow release.yml calls")
    return problems


# A repository script a `run:` names; and one a shell script runs: at the
# start of a command, also as "$root/scripts/x.sh" (not one it only names
# in a message).
SCRIPT = re.compile(r"(?<![\w.-])(scripts/[A-Za-z0-9_.-]+\.sh)\b")
CALLED = re.compile(
    r"(?:^|[;&|]|\$\(|\bthen\b|\bdo\b|\bexec\b)\s*(?:[A-Za-z_][A-Za-z0-9_]*=\S*\s+)*"
    r"[\"']?(?:\$\{?\w+\}?/)?(scripts/[A-Za-z0-9_.-]+\.sh)\b"
)
SIGNING_JOBS = ("windows-sign", "macos-sign", "macos-manifest")
# What each signing job's token is granted, exactly (1 read, 2 write).
SIGNING_GRANTS = {
    "windows-sign": {"contents": 1, "attestations": 1},
    "macos-sign": {"contents": 1, "attestations": 1},
    # It finds macos-sign's state and artifact in this run.
    "macos-manifest": {"contents": 1, "actions": 1},
}
# The job every signing job needs, so that GitHub asks for all of them at
# once, and the last job of each part before its signing, which it waits for
# (scripts/release-ask-together.sh).
TOGETHER = "ask-together"
TOGETHER_FOR = ("windows-attest-built", "macos-sign-runner")
TOGETHER_SCRIPT = "scripts/release-ask-together.sh"
# The secrets no one job may hold together: the CI key that signs the
# update manifests, and the Apple credentials that sign and notarize.
CI_KEY_SECRET = "UPDATE_CI_KEY"
APPLE_SECRET = re.compile(r"^APPLE_")
# The macOS jobs that make the installer package, or make it again around
# the signed bundle and compare it with that one (compare-pkg.py): on one
# runner label, so that one macOS's pkgbuild and productbuild make both.
PACKAGE_JOBS = ("macos-package", "macos-sign", "macos-sign-standin")
PUBLISHING_JOBS = ("windows-publish", "macos-attach")
SIGNS = "needs.on-main.outputs.signs == 'true'"
REHEARSAL = "needs.on-main.outputs.mode == 'rehearsal'"
RELEASE = "needs.on-main.outputs.mode == 'release'"
SIGNING_USES = (
    "actions/checkout@",
    "actions/download-artifact@",
    "actions/upload-artifact@",
    "signpath/github-action-submit-signing-request@",
)
ATTEST_USES = ("actions/download-artifact@", "actions/attest@")
# What builds: never in a job that holds a release credential or writes a
# release. packaging/macos/build-pkg.sh
# is not one: it puts a bundle into an installer package (pkgbuild,
# productbuild), which signing needs, and compiles nothing. What runs a
# program that was built is found by how it is run (`runs_by_path`).
BUILDS = re.compile(
    r"(?<![\w./-])(cargo|rustup|rustc|ci-install-rust\.sh|swift|swiftc|xcodebuild|clang|cc|gcc|make|cmake|"
    r"dotnet|wix|npm|npx|pip3?|brew|(?:scripts|packaging/[a-z]+)/(?:build-(?!pkg\.sh)|fetch-)[A-Za-z0-9_.-]+)(?![\w-])"
)
# A repository script a shell script runs or sources by its path: of
# scripts/ or packaging/<folder>/, plain or after one variable (`$root/`),
# or next to itself (`$here/`).
REPOSITORY_SCRIPT = re.compile(r"^(?:\$\{?\w+\}?/)?((?:scripts|packaging/[a-z]+)/[A-Za-z0-9_.-]+\.(?:sh|py))$")
HERE_SCRIPT = re.compile(r"^\$\{?here\}?/([A-Za-z0-9_.-]+\.(?:sh|py))$")
# Paths of the system's own programs, which a script may run by path.
SYSTEM_PATHS = ("/usr/", "/bin/", "/sbin/", "/System/")
# Words before a command's name, and commands whose words are no
# command's.
BEFORE_COMMAND = {"if", "then", "else", "elif", "do", "while", "until", "!", "exec", "command", "time", "{", "}",
                  "fi", "done", "esac", "in"}
NOT_A_COMMAND = {"for", "select", "function", "case", "[[", "]]"}
SECRET = re.compile(r"(?<![\w.-])secrets\b")


def code(line):
    """A line without its comment (roughly: a ` #` ends the code)."""
    if line.lstrip().startswith("#"):
        return ""
    return line.split(" #")[0]


def top_terms(condition):
    """The `&&` terms at the top level of an `if:` (outside brackets), or
    None if a `||` is at the top level, where it could make any term
    needless."""
    text = condition.strip()
    if text.startswith("${{") and text.endswith("}}"):
        text = text[3:-2]
    found, depth, current, i = [], 0, "", 0
    while i < len(text):
        if text[i] == "(":
            depth += 1
        elif text[i] == ")":
            depth -= 1
        if depth == 0 and text.startswith("&&", i):
            found.append(current.strip())
            current, i = "", i + 2
            continue
        if depth == 0 and text.startswith("||", i):
            return None
        current += text[i]
        i += 1
    found.append(current.strip())
    return found


def only_and(condition):
    """The `&&` terms of an `if:` with no `||` anywhere, or None."""
    if "||" in condition:
        return None
    return [term.strip("() ") for term in (top_terms(condition) or [])]


def job_condition(lines, start, end):
    """The job's own `if:`, folded onto one line."""
    at = key_of_job(lines, start, end, "if")
    if at is None:
        return ""
    text = value(lines[at], "if")
    if BLOCK_SCALAR.match(text):
        text = " ".join(line.strip() for line in lines[at + 1 : scalar_end(lines, at)])
    return text


def closing(text, i, opening="(", closing_=")"):
    """The index of the bracket that closes the one at `i`, outside quotes,
    or len(text)."""
    depth, quote = 0, None
    while i < len(text):
        c = text[i]
        if quote:
            if c == "\\" and quote == '"':
                i += 1
            elif c == quote:
                quote = None
        elif c in "'\"":
            quote = c
        elif c == opening:
            depth += 1
        elif c == closing_:
            depth -= 1
            if depth == 0:
                return i
        i += 1
    return len(text)


def shell_commands(script):
    """The simple commands of a shell script, each a list of its words, also
    those in command substitutions (`$(...)`, backticks), but not the
    patterns of a `case` nor the bodies of here-documents. A lint's reading
    of shell, not a shell's: it follows what the repository's scripts
    write."""
    found = []

    def parse(text):
        words, word, quote, i = [], "", None, 0
        heredocs, patterns = [], False

        def end_word():
            nonlocal word
            if word:
                words.append(word)
            word = ""

        def end_command(pattern=False):
            nonlocal patterns
            end_word()
            if words and not (pattern and patterns):
                found.append(list(words))
                if words[0] == "case":
                    patterns = True
                elif words[0] == "esac":
                    patterns = False
            elif pattern:
                patterns = False
            words.clear()

        while i < len(text):
            c = text[i]
            if quote == "'":
                word += c
                quote = None if c == "'" else quote
            elif text.startswith("$((", i):
                word += "0"
                i = closing(text, i + 1)
            elif c == "(" and re.search(r"(?:^|[^\w])[A-Za-z_][A-Za-z0-9_]*\+?=$", word):
                # An array's assignment: words, not commands.
                end = closing(text, i)
                word += text[i : end + 1]
                i = end
            elif text.startswith("$(", i):
                end = closing(text, i + 1)
                parse(text[i + 2 : end])
                word += "$SUBSTITUTION"
                i = end
            elif c == "`":
                end = text.find("`", i + 1)
                end = len(text) if end < 0 else end
                parse(text[i + 1 : end])
                word += "$SUBSTITUTION"
                i = end
            elif quote == '"':
                if c == "\\" and i + 1 < len(text):
                    word += text[i : i + 2]
                    i += 1
                else:
                    word += c
                    quote = None if c == '"' else quote
            elif c == "\\" and text.startswith("\\\n", i):
                end_word()
                i += 1
            elif c == "\\" and i + 1 < len(text):
                word += text[i : i + 2]
                i += 1
            elif c in "'\"":
                word += c
                quote = c
            elif c == "#" and not word:
                while i < len(text) and text[i] != "\n":
                    i += 1
                continue
            elif text.startswith("<<", i) and not text.startswith("<<<", i):
                match = re.match(r"<<-?\s*(['\"]?)([A-Za-z0-9_]+)\1", text[i:])
                if match:
                    heredocs.append(match[2])
                    i += match.end()
                    continue
                word += c
            elif text.startswith(";;", i):
                end_command()
                patterns = True
                i += 1
            elif c == ")":
                end_command(pattern=True)
            elif c in ";&|(\n":
                end_command()
                if c == "\n":
                    while heredocs:
                        delimiter = heredocs.pop(0)
                        while i + 1 < len(text):
                            line_end = text.find("\n", i + 1)
                            line_end = len(text) if line_end < 0 else line_end
                            line = text[i + 1 : line_end]
                            i = line_end
                            if line.strip() == delimiter:
                                break
            elif c in " \t":
                end_word()
            else:
                word += c
            i += 1
        end_command()

    parse(script)
    return found


def command_words(words):
    """The command's name and its arguments, past assignments and the words
    that come before a name (`if`, `then`, `!`, ...); none for a command
    whose words name no command (`for`, `case`, ...)."""
    while words and (words[0] in BEFORE_COMMAND or re.match(r"^[A-Za-z_][A-Za-z0-9_]*=", words[0])):
        words = words[1:]
    if not words or words[0] in NOT_A_COMMAND:
        return []
    return words


def scripts_run(path, words):
    """The repository's scripts a command runs or sources (by its path, as
    `sh <path>`, `. <path>`), as paths in the repository; None for a script
    it runs that this check cannot find."""
    words = command_words(words)
    if not words:
        return []
    if words[0] in (".", "source", "sh", "bash", "python3", "python") and len(words) > 1:
        args = [w for w in words[1:] if not w.startswith("-")]
        target = args[0].strip("'\"") if args else ""
    else:
        target = words[0].strip("'\"")
    match = REPOSITORY_SCRIPT.match(target)
    if match:
        return [match[1]]
    match = HERE_SCRIPT.match(target)
    if match and path:
        return [f"{path.rsplit('/', 1)[0]}/{match[1]}"]
    if target.startswith("$") and target.endswith((".sh", ".py")):
        return None
    return []


def runs_by_path(words):
    """Why a command runs a program by a variable or a path, which may be a
    program that was built, or None."""
    words = command_words(words)
    if not words:
        return None
    name = words[0].strip("'\"")
    if "Contents/MacOS/" in name or name.endswith(".exe"):
        return f"runs `{words[0]}`, a program of the files it was given"
    if name.startswith("$"):
        # A script by a variable: followed, or one this check cannot find
        # (scripts_run says so).
        if name.endswith((".sh", ".py")):
            return None
        return f"runs `{words[0]}`: a program by a variable"
    if "/" in name and not name.startswith(SYSTEM_PATHS) and not REPOSITORY_SCRIPT.match(name):
        return f"runs `{words[0]}`: a program by its path"
    return None


def builds(lines, start, end, read, reached=None):
    """(line, what, where) of every build tool the job's scripts name, and
    the repository's shell scripts those run (outside comments), and of
    every program those scripts run by a variable or a path. The scripts
    it reads go into `reached`, if given, with the line of the job's
    script that leads to them."""
    found = []
    for n, _, script in run_blocks(lines):
        if not start < n < end:
            continue
        todo, seen = [(as_run(lines, n, script), "its script", None)], set()
        while todo:
            text, where, path = todo.pop()
            for line in text.splitlines():
                match = BUILDS.search(code(line))
                if match:
                    found.append((n, f"`{match[0]}`", where))
            if path is not None and path.endswith(".py"):
                continue
            for words in shell_commands(text):
                if path is not None:
                    why = runs_by_path(words)
                    if why:
                        found.append((n, why, where))
                called = scripts_run(path, words)
                if called is None:
                    found.append((n, f"runs `{command_words(words)[0]}`, a script this check cannot find", where))
                    continue
                for script_path in called:
                    if script_path not in seen:
                        seen.add(script_path)
                        if reached is not None:
                            reached.setdefault(script_path, n)
                        todo.append((read(script_path) or "", script_path, script_path))
    return found


def release_file_patterns(read):
    """The patterns of scripts/release-mode.sh's `critical`: what on-main
    counts as a release file (bash `case` patterns), or None if this check
    cannot read them."""
    text = read("scripts/release-mode.sh")
    if text is None:
        return None
    match = re.search(r'^critical\(\) \{\s*case "\$1" in\s*(.*?)\) return 0 ;;', text, re.S | re.M)
    if not match:
        return None
    return [part.strip().strip("\\").strip() for part in match[1].replace("\\\n", " ").split("|")]


# What a user's computer relies on when it updates, besides what the
# approved jobs run: the updaters (tsubame-update holds the checks both
# systems share), and the macOS packages' own files: the scripts they run
# as root, and what they tell Installer. Every file below these folders is
# a release file, also one added later.
MARKED = ("crates/tsubame-update", "crates/tsubame-update-macos", "packaging/macos/pkg")


def check_marked(read, is_folder, folders=MARKED):
    """The folders whose files scripts/release-mode.sh's `critical` must count
    as release files, whatever they are called. `is_folder(path)`: whether
    this clone has the folder, so that a move takes the list along."""
    patterns = release_file_patterns(read)
    if patterns is None:
        return ["scripts/release-mode.sh: `critical` cannot be read"]
    problems = []
    for folder in folders:
        if not is_folder(folder):
            problems.append(f"{folder}/ is gone: say in MARKED (scripts/check-workflows.py) where its files are now")
        elif f"{folder}/*" not in patterns:
            problems.append(f"scripts/release-mode.sh: `critical` does not count every file of {folder}/ as a release file (`{folder}/*`)")
    return problems


# What a job that signs, attests or publishes may run: these commands, and
# these scripts of the repository, which the rules above read in turn. An
# allowlist: anything else is refused, whatever it is.
ALLOWED_COMMANDS = ("set", "cd", "printf", "echo", "sha256sum", "cmp", "tr")
RELEASE_SCRIPTS = (
    "scripts/release-provenance.sh",
    "scripts/release-sign-windows.sh",
    "scripts/release-tag.sh",
    "scripts/release-publish-windows.sh",
    "scripts/release-attach-macos.sh",
    "scripts/release-check-macos.sh",
    "scripts/release-keychain-macos.sh",
    "scripts/release-sign-macos.sh",
    "scripts/release-sign-macos-manifest.sh",
    "scripts/release-wait-macos-signed.sh",
    TOGETHER_SCRIPT,
)


def secret_uses(lines):
    """(line, expression) of every expression that names `secrets`, outside
    comments, also one written over several lines (from the line it starts
    on), and of every `if:` written without `${{ }}` that does."""
    text = "\n".join(code(line) for line in lines)
    found = []
    for match in re.finditer(r"\$\{\{(.*?)\}\}", text, re.S):
        if SECRET.search(match[1]):
            found.append((text.count("\n", 0, match.start()), match[1]))
    for number, line in enumerate(lines):
        condition = value(code(line), "if")
        if condition and "${{" not in condition and SECRET.search(condition):
            found.append((number, condition))
    return sorted(found)


def commands(script):
    """The simple commands of a shell script, each a list of its words
    (quotes kept), split at unquoted `;`, `&`, `|`, brackets and line ends;
    or None if it has what this check does not follow: command
    substitution, backticks, here-documents, process substitution."""
    found, words, word, quote, i = [], [], "", None, 0

    def end_word():
        nonlocal word
        if word:
            words.append(word)
        word = ""

    def end_command():
        end_word()
        if words:
            found.append(list(words))
        words.clear()

    while i < len(script):
        c = script[i]
        if quote == "'":
            word += c
            quote = None if c == "'" else quote
        elif c == "`" or script.startswith("$(", i) or script.startswith("<(", i) or script.startswith(">(", i):
            return None
        elif quote == '"':
            if c == "\\" and i + 1 < len(script):
                word += script[i : i + 2]
                i += 1
            else:
                word += c
                quote = None if c == '"' else quote
        elif c == "\\" and script.startswith("\\\n", i):
            end_word()
            i += 1
        elif c == "\\" and i + 1 < len(script):
            word += script[i : i + 2]
            i += 1
        elif c in "'\"":
            word += c
            quote = c
        elif c == "#" and not word:
            while i < len(script) and script[i] != "\n":
                i += 1
            continue
        elif script.startswith("<<", i):
            return None
        elif c in ";&|()\n":
            end_command()
        elif c in " \t":
            end_word()
        else:
            word += c
        i += 1
    if quote:
        return None
    end_command()
    return found


def as_run(lines, n, script):
    """The script of the `run:` at line n as the shell gets it: a plain
    scalar as written (value() takes quotes off its ends), continued on the
    lines after it; a folded one on one line."""
    indicator = value(lines[n], "run") or value(lines[n], "script") or ""
    if not BLOCK_SCALAR.match(indicator):
        raw = re.sub(r"^\s*(?:-\s+)?['\"]?(?:run|script)['\"]?\s*:\s*", "", lines[n])
        return " ".join([raw, *script.split("\n")[1:]])
    if indicator.startswith(">"):
        return " ".join(script.split("\n"))
    return script


def not_allowed(lines, start, end):
    """(line, why) of what the `run:` scripts of a job (lines start..end)
    run that is not allowed ([`ALLOWED_COMMANDS`], [`RELEASE_SCRIPTS`])."""
    found = []
    for n, _, script in run_blocks(lines):
        if not start < n < end:
            continue
        parsed = commands(as_run(lines, n, script))
        if parsed is None:
            found.append((n, "runs a script this check cannot follow (command substitution, backticks or a here-document)"))
            continue
        for words in parsed:
            while words and re.match(r"^[A-Za-z_][A-Za-z0-9_]*=", words[0]):
                words = words[1:]
            if not words or words[0] in ("{", "}"):
                continue
            command = words[0].strip("'\"")
            if command not in ALLOWED_COMMANDS and command not in RELEASE_SCRIPTS:
                found.append((n, f"runs `{words[0]}`: a job that signs, attests or publishes runs only {', '.join(ALLOWED_COMMANDS)} and the release scripts"))
    return found


def check_release_layout(name, lines, read):
    """The rules of release.yml's layout (see the top of this file)."""
    problems = []
    found = jobs(lines)
    graph = {job: needs_of(lines, start, end) or [] for job, (start, end) in found.items()}
    on = next((n for n, line in enumerate(lines) if re.match(r"^on\s*:", line)), None)
    triggers = []
    if on is not None:
        text = value(lines[on], "on")
        if text:
            triggers = [text]
        else:
            triggers = [
                line.split(":")[0].strip()
                for line in lines[on + 1 : scalar_end(lines, on)]
                if re.match(r"^  [A-Za-z_]+\s*:", line)
            ]
    if triggers != ["workflow_dispatch"]:
        problems.append(f"{name}: started by {triggers or 'nothing'}; only by workflow_dispatch")
    top = top_permissions(lines)
    granted = permissions_at(lines, top) if top is not None else None
    if top is not None and (granted is None or granted[0] > 1 or any(level > 1 for level in granted[1].values())):
        problems.append(f"{name}:{top + 1}: the top-level permissions write; grant writing to the jobs that need it")
    for number, line in enumerate(lines):
        if value(line, "secrets") == "inherit":
            problems.append(f"{name}:{number + 1}: `secrets: inherit`")

    def owner(n):
        return next((job for job, (start, end) in found.items() if start <= n < end), None)

    held = {}
    for number, expression in secret_uses(lines):
        line = lines[number]
        job = owner(number)
        where = f"{name}:{number + 1}"
        held.setdefault(job, set()).update(re.findall(r"(?<![\w.-])secrets\.([A-Za-z_][A-Za-z0-9_]*)", expression))
        if job not in SIGNING_JOBS:
            problems.append(f"{where}: a secret {f'in `{job}`' if job else 'outside the jobs'}; only {' and '.join(SIGNING_JOBS)} have secrets")
            continue
        if re.search(r"(?<![\w.-])secrets\b(?!\.[A-Za-z_])", expression):
            problems.append(f"{where}: every secret at once; name the one the step needs (`secrets.NAME`)")
        key = re.match(r"^\s*([A-Za-z0-9_-]+)\s*:", line)
        parent = next((m for m in range(number - 1, -1, -1) if code(lines[m]).strip() and indent(lines[m]) < indent(line)), 0)
        in_step_env = value(lines[parent], "env") == "" and indent(lines[parent]) >= 8
        if not key or not (in_step_env or key[1] == "api-token"):
            problems.append(f"{where}: a secret outside a step's `env:`")

    for job, names in held.items():
        if CI_KEY_SECRET in names and any(APPLE_SECRET.match(secret) for secret in names):
            problems.append(
                f"{name}:{found[job][0] + 1 if job in found else 1}: `{job}` holds both the CI key and an Apple credential;"
                " macos-sign signs and notarizes, macos-manifest signs the manifest"
            )
    if "macos-manifest" in found and "macos-sign" in found and set(graph["macos-manifest"]) != set(graph["macos-sign"]):
        problems.append(
            f"{name}:{found['macos-manifest'][0] + 1}: `macos-manifest` needs {', '.join(sorted(graph['macos-manifest'])) or 'nothing'};"
            f" it needs what `macos-sign` needs ({', '.join(sorted(graph['macos-sign']))}), so that one approval covers both"
        )

    def reaches(job, targets, seen=()):
        return any(other in targets or (other not in seen and reaches(other, targets, (*seen, job))) for other in graph.get(job, []))

    macos = {job for job in found if job.startswith("macos")}
    patterns = release_file_patterns(read)
    for job, (start, end) in found.items():
        where = f"{name}:{start + 1}"
        condition = job_condition(lines, start, end)
        environment = key_of_job(lines, start, end, "environment")
        at = key_of_job(lines, start, end, "permissions")
        granted = permissions_at(lines, at) if at is not None else (0, {})
        scopes = granted[1] if granted else {}
        uses = [(n, value(lines[n], "uses")) for n in range(start, end) if value(lines[n], "uses") is not None]
        if job in SIGNING_JOBS:
            if environment is None or value(lines[environment], "environment") != "release":
                problems.append(f"{where}: `{job}` is not in the environment `release`")
            if SIGNS not in (only_and(condition) or []):
                problems.append(f"{where}: `{job}` runs without `{SIGNS}` as an `&&` term of its `if:`, with no `||`")
            if granted != (0, SIGNING_GRANTS[job]):
                problems.append(
                    f"{where}: `{job}` is granted other than {' and '.join(f'`{scope}: read`' for scope in SIGNING_GRANTS[job])}"
                )
            for n, action in uses:
                if not action.lower().startswith(SIGNING_USES):
                    problems.append(f"{name}:{n + 1}: `{job}` uses `{action}`; a job that signs only downloads, checks and signs")
            standin = f"{job}-standin"
            if standin in found:
                signers = {path for _, _, script in run_blocks(lines[start:end]) for path in SCRIPT.findall(script) if "/release-sign-" in path}
                its = {path for _, _, script in run_blocks(lines[slice(*found[standin])]) for path in SCRIPT.findall(script)}
                for path in sorted(signers - its):
                    problems.append(f"{name}:{found[standin][0] + 1}: the stand-in `{standin}` does not run {path}, as `{job}` does")
        elif environment is not None:
            problems.append(f"{where}: `{job}` names an environment; only {' and '.join(SIGNING_JOBS)} do")
        if job in SIGNING_JOBS or job in PUBLISHING_JOBS or "-attest-" in job or job == TOGETHER:
            for n, why in not_allowed(lines, start, end):
                problems.append(f"{name}:{n + 1}: `{job}` {why}")
            reached = {}
            for n, what, where in builds(lines, start, end, read, reached):
                problems.append(f"{name}:{n + 1}: `{job}`: {what} ({where}); it builds nothing and runs nothing built")
            if patterns is None and reached:
                problems.append(f"{where}: `{job}` runs scripts, and scripts/release-mode.sh's `critical` cannot be read")
            for path, n in sorted(reached.items()):
                if patterns and not any(fnmatch.fnmatchcase(path, pattern) for pattern in patterns):
                    problems.append(
                        f"{name}:{n + 1}: `{job}` runs {path}, which scripts/release-mode.sh's `critical` does not count as a release file"
                    )
        if scopes.get("id-token") == 2 and not (
            "-attest-" in job or any(action == "./.github/workflows/macos.yml" for _, action in uses)
        ):
            problems.append(f"{where}: `{job}` is granted `id-token: write`; only the attest jobs and the call of macos.yml are")
        if "-attest-" in job:
            for n, action in uses:
                if not action.lower().startswith(ATTEST_USES):
                    problems.append(f"{name}:{n + 1}: the attest job `{job}` uses `{action}`")
        if scopes.get("contents") == 2:
            if job not in PUBLISHING_JOBS:
                problems.append(f"{where}: `{job}` is granted `contents: write`; only {' and '.join(PUBLISHING_JOBS)} are")
            elif RELEASE not in (top_terms(condition) or []):
                problems.append(f"{where}: `{job}` can run outside a release: its `if:` needs `{RELEASE}` as an `&&` term")
            elif not reaches(job, SIGNING_JOBS):
                problems.append(f"{where}: `{job}` does not need a signing job")
        if job.endswith("-standin") and REHEARSAL not in (only_and(condition) or []):
            problems.append(f"{where}: the stand-in `{job}` can run outside a rehearsal: its `if:` needs `{REHEARSAL}` as an `&&` term, with no `||`")
        if not job.startswith("macos") and reaches(job, macos):
            problems.append(f"{where}: `{job}` waits for a macOS job; Windows never waits for macOS")

    problems += check_together(name, lines, found, graph, reaches)

    def label_of(job):
        start, end = found[job]
        at = key_of_job(lines, start, end, "runs-on")
        return value(lines[at], "runs-on") if at is not None else None

    labels = {}
    for job in PACKAGE_JOBS:
        # A job without `runs-on` (or `uses`) is one GitHub refuses to run.
        if job not in found or label_of(job) is None:
            continue
        label = label_of(job)
        if not HOSTED_LABEL.match(label):
            problems.append(f"{name}:{found[job][0] + 1}: `{job}` runs on `{label}`; the jobs that make the installer package name one plain label")
        else:
            labels[job] = label
    if len(set(labels.values())) > 1:
        problems.append(
            f"{name}: {', '.join(f'`{job}` runs on `{label}`' for job, label in labels.items())}: the installer package is made"
            " again around the signed bundle and compared with the unsigned one, so they run on one label"
        )
    # GitHub asks for an environment's approval before it looks for the
    # job's runner: a signing job on a macOS runner is asked for only after
    # a job of its own that holds nothing has had a runner of that label.
    for job in SIGNING_JOBS:
        label = label_of(job) if job in found else None
        if not label or not label.startswith("macos-"):
            continue
        ready, where = f"{job}-runner", f"{name}:{found[job][0] + 1}"
        if ready not in found:
            problems.append(f"{where}: `{job}` runs on `{label}` with no job `{ready}` that finds such a runner before the approval")
            continue
        start, end = found[ready]
        ready_where = f"{name}:{start + 1}"
        before = set(graph[job]) - {ready, TOGETHER}
        if ready not in graph[job]:
            problems.append(f"{where}: `{job}` does not need `{ready}`")
        if label_of(ready) != label:
            problems.append(f"{ready_where}: `{ready}` runs on `{label_of(ready)}`, not on `{label}` as `{job}` does")
        if set(graph[ready]) != before:
            problems.append(
                f"{ready_where}: `{ready}` needs {', '.join(sorted(graph[ready])) or 'nothing'}; it needs what `{job}` needs"
                f" ({', '.join(sorted(before))}), so that it looks for a runner when `{job}` is about to be asked for"
            )
        at = key_of_job(lines, start, end, "permissions")
        if at is None or permissions_at(lines, at) != (0, {}):
            problems.append(f"{ready_where}: `{ready}` is granted something; it holds nothing (`permissions: {{}}`)")
        for n in range(start, end):
            if value(code(lines[n]), "uses") is not None:
                problems.append(f"{name}:{n + 1}: `{ready}` uses `{value(code(lines[n]), 'uses')}`; it only gets a runner")
        if SIGNS not in (only_and(job_condition(lines, start, end)) or []):
            problems.append(f"{ready_where}: `{ready}` runs without `{SIGNS}` as an `&&` term of its `if:`, with no `||`")
        for n, why in not_allowed(lines, start, end):
            problems.append(f"{name}:{n + 1}: `{ready}` {why}")
    return problems


def check_together(name, lines, found, graph, reaches):
    """One approval for both parts: the job TOGETHER, in a release.yml that
    signs both (see the top of this file)."""
    if TOGETHER not in found:
        if {"windows-sign", "macos-sign"} <= set(found):
            return [f"{name}: no job `{TOGETHER}`: each part would ask for an approval of its own"]
        return []
    start, end = found[TOGETHER]
    where = f"{name}:{start + 1}"
    problems = [
        f"{name}:{found[job][0] + 1}: `{job}` does not need `{TOGETHER}`, so that it asks for an approval of its own"
        for job in SIGNING_JOBS
        if job in found and TOGETHER not in graph[job]
    ]
    if graph[TOGETHER] != ["on-main"]:
        problems.append(
            f"{where}: `{TOGETHER}` needs {', '.join(graph[TOGETHER]) or 'nothing'}; it needs `on-main` alone, or one part's"
            " failure, or running it again, reaches the other part"
        )
    if key_of_job(lines, start, end, "if") is not None:
        problems.append(f"{where}: `{TOGETHER}` has an `if:`; skipped, it would skip the signing jobs")
    at = key_of_job(lines, start, end, "permissions")
    if at is None or permissions_at(lines, at) != (0, {"contents": 1, "actions": 1}):
        problems.append(f"{where}: `{TOGETHER}` is granted other than `contents: read` and `actions: read`")
    for n in range(start, end):
        action = value(code(lines[n]), "uses")
        if action is not None and not action.lower().startswith("actions/checkout@"):
            problems.append(f"{name}:{n + 1}: `{TOGETHER}` uses `{action}`; it only waits")
    names = []
    for job in TOGETHER_FOR:
        if job not in found:
            problems.append(f"{where}: `{TOGETHER}` waits for `{job}`, which is not there")
            continue
        if reaches(job, {TOGETHER}):
            problems.append(f"{name}:{found[job][0] + 1}: `{job}` needs `{TOGETHER}`, which waits for it")
        at = key_of_job(lines, *found[job], "name")
        names.append(value(lines[at], "name") if at is not None else job)
    runs = [
        [word.strip("'\"") for word in words]
        for n, _, script in run_blocks(lines)
        if start < n < end
        for words in commands(as_run(lines, n, script)) or []
    ]
    if [TOGETHER_SCRIPT, *names] not in runs:
        problems.append(f"{where}: `{TOGETHER}` does not run `{TOGETHER_SCRIPT}` with the names of the jobs it waits for ({'; '.join(names)})")
    return problems


def needs_of(lines, start, end):
    """The jobs a job (lines start..end) needs, or None if this check cannot
    read its `needs:`: one name, a list in brackets, or a block list."""
    at = key_of_job(lines, start, end, "needs")
    if at is None:
        return []
    text = value(lines[at], "needs")
    if text:
        if text.startswith("["):
            if not text.endswith("]"):
                return None
            text = text[1:-1]
        names = [n.strip().strip("'\"") for n in text.split(",")] if text.strip() else []
    else:
        names = []
        for line in lines[at + 1 : scalar_end(lines, at)]:
            if not line.strip() or line.lstrip().startswith("#"):
                continue
            match = re.match(r"^\s*-\s+([A-Za-z0-9_-]+)\s*(?:#.*)?$", line)
            if not match:
                return None
            names.append(match[1])
    if not all(re.fullmatch(r"[A-Za-z0-9_-]+", n) for n in names):
        return None
    return names


def before_on_main(name, lines):
    """The jobs of a release workflow that can start before `on-main` has
    passed: neither they nor any job they need, all the way down, needs
    it."""
    found = jobs(lines)
    graph = {}
    problems = []
    for job, (start, end) in found.items():
        needs = needs_of(lines, start, end)
        if needs is None:
            problems.append(f"{name}:{start + 1}: the `needs:` of job `{job}` cannot be read; write a name, a list in brackets or a block list")
            needs = []
        graph[job] = needs
    if "on-main" not in graph:
        return problems

    def reaches(job, seen):
        if job == "on-main":
            return True
        if job in seen or job not in graph:
            return False
        return any(reaches(other, seen | {job}) for other in graph[job])

    for job, (start, _) in found.items():
        if job != "on-main" and not reaches(job, frozenset()):
            problems.append(f"{name}:{start + 1}: job `{job}` can start before `on-main` has checked that the commit is on main")
    return problems


def permissions_at(lines, at):
    """What the `permissions:` key on line `at` grants or asks for: (the
    level of every scope it does not name, {scope: level}), or None if
    this check cannot read it. A block that names scopes leaves the others
    at none, as GitHub does."""
    text = value(lines[at], "permissions")
    if text in ("read-all", "write-all"):
        return LEVELS[text[: -len("-all")]], {}
    if text == "{}":
        return 0, {}
    if text:
        return None
    scopes = {}
    for line in lines[at + 1 : scalar_end(lines, at)]:
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        match = re.match(r"^\s*([a-z-]+)\s*:\s*(read|write|none)\s*(?:#.*)?$", line)
        if not match:
            return None
        scopes[match[1]] = LEVELS[match[2]]
    return 0, scopes


# A job's key, two spaces in: plain, or quoted.
JOB_KEY = re.compile(r"""^  (?:"([^"\n]+)"|'([^'\n]+)'|([A-Za-z0-9_-]+))\s*:\s*(?:#.*)?$""")


def jobs_block(lines):
    """The first line of the top-level `jobs:` block's contents and the line
    after it, or None."""
    top = [n for n, line in enumerate(lines) if re.match(r"^(?:jobs|'jobs'|\"jobs\")\s*:\s*(?:#.*)?$", line)]
    if not top:
        return None
    end = top[0] + 1
    while end < len(lines) and (not lines[end].strip() or lines[end].lstrip().startswith("#") or indent(lines[end]) > 0):
        end += 1
    return top[0] + 1, end


def jobs(lines):
    """{job id: (line of its key, line after the job)} of the top-level
    `jobs:` block, job keys two spaces in, plain or quoted."""
    block = jobs_block(lines)
    if block is None:
        return {}
    start, end = block
    keys = [n for n in range(start, end) if JOB_KEY.match(lines[n])]
    ids = [next(group for group in JOB_KEY.match(lines[n]).groups() if group is not None) for n in keys]
    return {ids[i]: (n, (keys[i + 1] if i + 1 < len(keys) else end)) for i, n in enumerate(keys)}


def unreadable_job_keys(lines):
    """The lines two spaces into the `jobs:` block that are not a job's key
    this check reads (a job written as a flow mapping, say)."""
    block = jobs_block(lines)
    if block is None:
        return []
    return [
        n
        for n in range(*block)
        if indent(lines[n]) == 2 and code(lines[n]).strip() and not JOB_KEY.match(lines[n])
    ]


def key_of_job(lines, start, end, key):
    """The line of the job's own `key:` (four spaces in), or None."""
    for n in range(start + 1, end):
        if indent(lines[n]) == 4 and value(lines[n], key) is not None:
            return n
    return None


def short_of(granted, asked):
    """The scopes `asked` wants more of than `granted` gives, as text."""
    words = {level: word for word, level in LEVELS.items()}
    short = []
    for scope in sorted(set(granted[1]) | set(asked[1])):
        wanted, given = asked[1].get(scope, asked[0]), granted[1].get(scope, granted[0])
        if wanted > given:
            short.append(f"`{scope}: {words[wanted]}` (granted: {words[given]})")
    if asked[0] > granted[0]:
        short.append(f"every other scope at {words[asked[0]]} (granted: {words[granted[0]]})")
    return short


def top_permissions(lines):
    """The line of the top-level `permissions:`, or None."""
    return next((n for n, line in enumerate(lines) if TOP_PERMISSIONS.match(line)), None)


def check_calls(files, find=None):
    """The calls of a workflow of this repository whose calling job grants
    less than the called workflow asks for. `files`: {file name: text};
    `find(path)`: the text of a called workflow that is not among them, or
    None."""
    problems = []

    def read(name, lines, at):
        found = permissions_at(lines, at)
        if found is None:
            problems.append(f"{name}:{at + 1}: permissions this check cannot read; write them as a block")
        return found

    for name, text in sorted(files.items()):
        lines = text.splitlines()
        for job, (start, end) in jobs(lines).items():
            at = key_of_job(lines, start, end, "uses")
            uses = value(lines[at], "uses") if at is not None else ""
            if not uses.startswith("./"):
                continue
            where = f"{name}:{at + 1}"
            called = pathlib.PurePosixPath(uses).name
            callee = files.get(called)
            if callee is None and find is not None:
                callee = find(uses)
            if callee is None:
                problems.append(f"{where}: job `{job}` calls {uses}, which this check could not read")
                continue
            # What the calling job grants: its own permissions, or else its
            # workflow's (none at all is reported by check()).
            own = key_of_job(lines, start, end, "permissions")
            if own is None:
                own = top_permissions(lines)
            granted = read(name, lines, own) if own is not None else None
            if granted is None:
                continue
            called_lines = callee.splitlines()
            asks = []
            if top_permissions(called_lines) is not None:
                asks.append(("its top-level permissions ask", top_permissions(called_lines)))
            for other, (other_start, other_end) in jobs(called_lines).items():
                other_own = key_of_job(called_lines, other_start, other_end, "permissions")
                if other_own is not None:
                    asks.append((f"its job `{other}` asks", other_own))
            for who, line in asks:
                asked = read(called, called_lines, line)
                for scope in short_of(granted, asked) if asked else []:
                    problems.append(
                        f"{where}: job `{job}` calls {called}, and {who} for {scope}; "
                        "GitHub will not start the run: grant it in the calling job's permissions"
                    )
    return list(dict.fromkeys(problems))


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


DOCS_ONLY_STEP = 'python3 -I -B scripts/ci-docs-only.py >> "$GITHUB_OUTPUT"'
DOCS_ONLY_READ = "steps.files.outputs.docs-only != 'true'"
# The checks the ruleset for main requires of a merge (docs/ci.md, "The
# ruleset"), all of checks.yml.
REQUIRED_CHECKS = (
    "tests (Linux)",
    "fmt, clippy (Linux, Windows, macOS)",
    "rules, licenses, docs, oldest Rust",
)


def check_required(files, required=REQUIRED_CHECKS):
    """Each required check is some job's `name:` as written, and a job that
    is never skipped."""
    names = set()
    problems = []
    for file, text in files.items():
        lines = text.splitlines()
        for job, (start, end) in jobs(lines).items():
            at = key_of_job(lines, start, end, "name")
            if at is None:
                continue
            names.add(value(lines[at], "name"))
            for key in ("if", "needs"):
                if value(lines[at], "name") in required and key_of_job(lines, start, end, key) is not None:
                    problems.append(f"{file}:{start + 1}: required check `{value(lines[at], 'name')}` has a `{key}:`; a check that is skipped counts as passed")
    return problems + [
        f"required check `{check}` is no job's `name:` as written: a skipped job reports its name unexpanded, and a renamed one reports another"
        for check in required
        if check not in names
    ]


PART_NAMED = re.compile(r"matrix\.part\s*[=!]=\s*'([^']*)'|startsWith\(matrix\.part,\s*'([^']*)'\)|fromJSON\('(\[[^']*\])'\),\s*matrix\.part\)")


def check_parts(name, text):
    """The parts a job's conditions name are in its matrix, each once."""
    lines = text.splitlines()
    problems = []
    for job, (start, end) in jobs(lines).items():
        parts = [value(lines[n], "part") for n in range(start, end) if value(lines[n], "part") and indent(lines[n]) > 6]
        if not parts:
            continue
        where = f"{name}:{start + 1}: job `{job}`"
        if len(set(parts)) != len(parts):
            problems.append(f"{where} names a part twice")
        body = "\n".join(lines[start:end])
        for exact, beginning, several in PART_NAMED.findall(body):
            named = re.findall(r'"([^"]*)"', several) if several else [exact or beginning]
            for part in named:
                if not any(known == part or (beginning and known.startswith(part)) for known in parts):
                    problems.append(f"{where} has a condition on the part `{part}`, which its matrix does not list: the step never runs")
    return problems


def check_queues(name, text):
    """A job that waits for its turn in a group is not cancelled there
    unless it says so."""
    lines = text.splitlines()
    problems = []
    for job, (start, end) in jobs(lines).items():
        at = key_of_job(lines, start, end, "concurrency")
        if at is None:
            continue
        says = {key: value(line, key) for line in lines[at + 1 : scalar_end(lines, at)] for key in ("queue", "cancel-in-progress")
                if value(line, key) is not None}
        if says.get("queue") != "max" and "cancel-in-progress" not in says:
            problems.append(f"{name}:{at + 1}: job `{job}` has a `concurrency:` with neither `queue: max` nor `cancel-in-progress:`: the job that waits is cancelled when another comes")
    return problems


def self_test_parts():
    good = """name: x
jobs:
  tests:
    runs-on: windows-latest
    strategy:
      matrix:
        include:
          - part: ordinary
          - part: settings
          - part: installer
          - part: installer-typing
    steps:
      - if: ${{ matrix.part == 'ordinary' }}
        run: probe
      - if: ${{ startsWith(matrix.part, 'installer') && contains(fromJSON('["settings", "installer"]'), matrix.part) }}
        run: install
"""
    assert check_parts("x.yml", good) == [], check_parts("x.yml", good)
    for what, broken in {
        "a step of a part that is gone": good.replace("          - part: settings\n", "          - part: other\n"),
        "a misspelled part": good.replace("matrix.part == 'ordinary'", "matrix.part == 'ordinry'"),
        "a misspelled beginning": good.replace("startsWith(matrix.part, 'installer')", "startsWith(matrix.part, 'instaler')"),
        "a part named twice": good.replace("part: installer-typing", "part: installer"),
    }.items():
        assert broken != good, f"self-test: {what} changes nothing"
        assert check_parts("x.yml", broken), f"self-test: {what} passed"
    queued = good.replace("    strategy:\n", "    concurrency:\n      group: slot-1\n      queue: max\n    strategy:\n")
    assert check_queues("x.yml", queued) == [], check_queues("x.yml", queued)
    assert check_queues("x.yml", good) == [], check_queues("x.yml", good)
    replaced = queued.replace("queue: max", "cancel-in-progress: true")
    assert check_queues("x.yml", replaced) == [], check_queues("x.yml", replaced)
    for what, broken in {
        "a job cancelled while it waits": queued.replace("      queue: max\n", ""),
        "the default written out": queued.replace("queue: max", "queue: single"),
        "a group in one line": queued.replace("    concurrency:\n      group: slot-1\n      queue: max\n", "    concurrency: slot-1\n"),
    }.items():
        assert broken != queued, f"self-test: {what} changes nothing"
        assert check_queues("x.yml", broken), f"self-test: {what} passed"
    print("self-test: every mistake with a job's parts and its turn is caught")


def check_build_caches(name, text):
    """checks.yml restores a cache on pull requests only, and saves one on
    a push to main only."""
    if name != "checks.yml":
        return []
    lines = text.splitlines()
    problems = []
    on = next((n for n, line in enumerate(lines) if value(line, "push") is not None and indent(line) == 2), None)
    if on is None or value(lines[on + 1], "branches") != "[main]":
        problems.append(f"{name}: `push:` is not of `branches: [main]` alone, so another branch could save a build")
    for start, end in sorted({step_bounds(lines, n) for n in outside_scripts(lines) if value(lines[n], "uses") is not None or value(lines[n], "cache") is not None}):
        if not is_cache_step(lines, start, end):
            continue
        uses = next((value(line, "uses") for line in lines[start:end] if value(line, "uses") is not None), "")
        event = {"actions/cache/restore": "pull_request", "actions/cache/save": "push"}.get(uses.split("@")[0].lower())
        if event is None:
            problems.append(f"{name}:{start + 1}: a cache step that is neither actions/cache/restore nor actions/cache/save, so it could do both")
        elif [value(line, "if") for line in lines[start:end] if value(line, "if") is not None] != ["${{ github.event_name == 'EVENT' }}".replace("EVENT", event)]:
            problems.append(f"{name}:{start + 1}: a cache step whose `if:` is not `github.event_name == '{event}'` alone")
    return problems


def self_test_build_caches():
    good = """name: Checks
on:
  push:
    branches: [main]
  pull_request:
jobs:
  tests:
    runs-on: ubuntu-24.04
    steps:
      - name: Restore
        if: ${{ github.event_name == 'pull_request' }}
        uses: actions/cache/restore@55cc8345863c7cc4c66a329aec7e433d2d1c52a9 # v6
        with:
          path: target
      - run: make
      - name: Save
        if: ${{ github.event_name == 'push' }}
        uses: actions/cache/save@55cc8345863c7cc4c66a329aec7e433d2d1c52a9 # v6
        with:
          path: target
"""
    assert check_build_caches("checks.yml", good) == [], check_build_caches("checks.yml", good)
    for what, broken in {
        "a build saved by a pull request": good.replace("github.event_name == 'push'", "github.event_name == 'pull_request'"),
        "a build saved whatever the event": good.replace("        if: ${{ github.event_name == 'push' }}\n", ""),
        "a build restored on main": good.replace("'pull_request' }}", "'pull_request' || true }}"),
        "an action that restores and saves": good.replace("actions/cache/restore@", "actions/cache@"),
        "another branch's build saved": good.replace("[main]", "[main, other]"),
        "every branch's build saved": good.replace("    branches: [main]\n", ""),
    }.items():
        assert broken != good, f"self-test: {what} changes nothing"
        assert check_build_caches("checks.yml", broken), f"self-test: {what} passed"
    print("self-test: every mistake with a build cache is caught")


# GitHub's hosted runner images: every job of this repository asks for one
# of these and for nothing else, so that none ever lands on a self-hosted
# runner (docs/ci.md, "The macOS checks").
HOSTED_LABEL = re.compile(
    r"^(?:ubuntu-(?:latest|\d+\.\d+)(?:-arm)?"
    r"|windows-(?:latest|\d+)(?:-arm)?"
    r"|macos-(?:latest|\d+)(?:-(?:large|xlarge|intel))?)$"
)


def labels_of(text):
    """The runner labels a `runs-on:` or matrix value names: a plain label,
    a list (`[a, b]`), or the double-quoted strings of an expression
    (`${{ fromJSON(... '["a", "b"]' ...) }}`); None when it names none this
    check can read."""
    text = text.strip()
    if "${{" in text:
        found = re.findall(r'"([^"]+)"', text)
        return found or None
    if text.startswith("["):
        if not text.endswith("]"):
            return None
        return [item.strip().strip("'\"") for item in text[1:-1].split(",") if item.strip()]
    return [text.strip("'\"")] if text else None


def check_runners(name, text):
    """Every job asks for a GitHub-hosted runner: its `runs-on:` names hosted
    labels, or `${{ matrix.<key> }}` whose every value in the job does."""
    lines = text.splitlines()
    problems = []
    for job, (start, end) in jobs(lines).items():
        at = key_of_job(lines, start, end, "runs-on")
        if at is None:
            continue
        where = f"{name}:{at + 1}"
        asked = value(lines[at], "runs-on")
        matrix = re.fullmatch(r"\$\{\{\s*matrix\.([\w-]+)\s*\}\}", asked)
        if matrix:
            values = [n for n in range(start, end) if n != at and indent(lines[n]) > 4 and value(code(lines[n]), matrix[1]) is not None]
            if not values:
                problems.append(f"{where}: job `{job}` runs on `matrix.{matrix[1]}`, which its matrix does not list")
            labels = []
            for n in values:
                own = value(code(lines[n]), matrix[1])
                if own == "":
                    # A block list on the lines below.
                    own = "[" + ", ".join(value(f"x: {line.strip()[1:].strip()}", "x") for line in lines[n + 1 : scalar_end(lines, n)] if line.strip().startswith("-")) + "]"
                found = labels_of(own)
                if found is None:
                    problems.append(f"{name}:{n + 1}: runner labels this check cannot read: `{own}`")
                else:
                    labels += found
        else:
            labels = labels_of(asked)
            if labels is None:
                problems.append(f"{where}: a `runs-on:` this check cannot read; name a hosted runner")
                continue
        for label in labels:
            if not HOSTED_LABEL.match(label):
                problems.append(f"{where}: job `{job}` asks for `{label}`, which is not a GitHub-hosted runner; nothing here runs on a self-hosted one")
    return problems


# The token that starts runs on the self-hosted macOS runners of another
# repository, and that repository's name (docs/ci.md, "The macOS checks").
# Only one step of macos-gate.yml's job `ask` gets them, in its `env:`, and
# only on a push, by hand, or for a pull request from a branch of this
# repository: never for a fork's. The name is a secret so that GitHub masks
# it in the logs, which are public.
DISPATCH_SECRET = "MACOS_CI_DISPATCH"
CI_REPOSITORY_SECRET = "MACOS_CI_REPOSITORY"
GATE_SECRETS = (DISPATCH_SECRET, CI_REPOSITORY_SECRET)
CI_REPOSITORY = "${{ secrets." + CI_REPOSITORY_SECRET + " }}"
GATE_WORKFLOW = "macos-gate.yml"
SAME_REPOSITORY = "(github.event_name != 'pull_request' || github.event.pull_request.head.repo.full_name == github.repository)"


def check_dispatch(name, text):
    """The rules of the gate's two secrets, broken in one workflow file."""
    lines = text.splitlines()
    problems = []
    gate = name.endswith(GATE_WORKFLOW)
    holders = set()
    for number, expression in secret_uses(lines):
        where = f"{name}:{number + 1}"
        secret = next((secret for secret in GATE_SECRETS if secret in expression), None)
        if secret is None:
            if gate:
                problems.append(f"{where}: a secret other than {' and '.join(GATE_SECRETS)} in {GATE_WORKFLOW}")
            continue
        if not gate:
            problems.append(f"{where}: {secret} outside {GATE_WORKFLOW}")
            continue
        if not re.fullmatch(r"\s*secrets\." + secret + r"\s*", expression):
            problems.append(f"{where}: {secret} in an expression; name it alone")
        parent = next((n for n in range(number - 1, -1, -1) if code(lines[n]).strip() and indent(lines[n]) < indent(lines[number])), None)
        if parent is None or value(lines[parent], "env") != "" or indent(lines[parent]) < 8:
            problems.append(f"{where}: {secret} outside a step's `env:`")
        else:
            holders.add(step_bounds(lines, parent))
        owner = next((job for job, (start, end) in jobs(lines).items() if start < number < end), None)
        if owner != "ask":
            problems.append(f"{where}: {secret} in job `{owner}`; only `ask` dispatches")
            continue
        start, end = jobs(lines)["ask"]
        terms = top_terms(job_condition(lines, start, end)) or []
        if SAME_REPOSITORY not in terms:
            problems.append(f"{where}: job `ask`'s `if:` lacks `{SAME_REPOSITORY}` as an `&&` term: a fork's pull request must never dispatch")
    if len(holders) > 1:
        problems.append(f"{name}: {' and '.join(GATE_SECRETS)} in {len(holders)} steps; one step dispatches")
    for expression in re.findall(r"\$\{\{(.*?)\}\}", "\n".join(code(line) for line in lines), re.S):
        if re.search(r"(?<!secrets\.)\b" + CI_REPOSITORY_SECRET + r"\b", expression):
            problems.append(f"{name}: {CI_REPOSITORY_SECRET} read as something other than a secret: the public logs would show it")
    if gate:
        asked = [value(code(line), "CI_REPOSITORY") for line in lines if value(code(line), "CI_REPOSITORY") is not None]
        if asked != [CI_REPOSITORY]:
            problems.append(f"{name}: CI_REPOSITORY is {asked or 'not set'}; it is set once, to `{CI_REPOSITORY}`: the repository asked is written nowhere here")
        for number in outside_scripts(lines):
            if value(lines[number], "environment") is not None:
                problems.append(f"{name}:{number + 1}: an environment in {GATE_WORKFLOW}")
            if value(code(lines[number]), "secrets") is not None:
                problems.append(f"{name}:{number + 1}: secrets passed on from {GATE_WORKFLOW}")
    return problems


# macos.yml's steps and the tables of scripts/macos-ci/<job>.sh, which the
# self-hosted runners run whole (scripts/macos-ci/lib.sh): the same steps, in the
# same order, under the same conditions and limits.
MACOS_CI_RUN = re.compile(r"^scripts/macos-ci/([a-z0-9-]+)\.sh ([a-z0-9-]+)$")
# The variable of macos.yml's frontend job that names the runner that makes
# the testers' package (`package-after:<id>` in the tables).
PACKAGE_RUNNER = "TSUBAME_MACOS_PACKAGE_RUNNER"
MACOS_CI_WHEN = {
    "success": "",
    "failure-too": "success() || failure()",
    "always": "always()",
}


def macos_ci_condition(when):
    """The `if:` (bare) that a table's <when> stands for, or None."""
    if when in MACOS_CI_WHEN:
        return MACOS_CI_WHEN[when]
    after = re.fullmatch(r"(package-)?after:([a-z0-9-]+)", when)
    if not after:
        return None
    package = f"matrix.runner == env.{PACKAGE_RUNNER} && " if after[1] else ""
    return f"!cancelled() && {package}steps.{after[2]}.outcome == 'success'"


def macos_ci_table(text):
    """The rows (id, when, minutes, needs, name) of a job script's STEPS, or
    None if it has none this check can read."""
    found = re.search(r"^STEPS='\n(.*?)^'$", text or "", re.S | re.M)
    if not found:
        return None
    rows = []
    for line in found[1].replace("'\"'\"'", "'").splitlines():
        parts = line.split(None, 4)
        if not parts:
            continue
        if len(parts) != 5 or parts[3] not in ("-", "gui", "trust") or not re.fullmatch(r"-|\d+", parts[2]):
            return None
        rows.append(tuple(parts))
    return rows


def check_macos_ci(name, text, read):
    """macos.yml held to the tables of scripts/macos-ci/<job>.sh."""
    if not name.endswith("macos.yml") or name.endswith(GATE_WORKFLOW):
        return []
    lines = text.splitlines()
    problems = []
    for job, (start, end) in jobs(lines).items():
        steps = sorted({step_bounds(lines, n) for n in range(start, end) if re.match(r"^      -\s", lines[n])})
        called = []
        for first, last in steps:
            body = lines[first:last]
            run = next((value(line, "run") for line in body if value(line, "run") is not None), None)
            if run is None:
                continue
            match = MACOS_CI_RUN.match(run)
            if match:
                field = lambda key: next((value(line, key) for line in body if value(line, key) is not None), None)
                called.append((first, match[1], match[2], field("name"), bare(field("if") or ""), field("timeout-minutes"), field("id")))
            elif not re.fullmatch(r'echo "[^"`$]*(?:\$\{\w+:-\w+\}[^"`$]*)*" >> "\$GITHUB_OUTPUT"?', run):
                problems.append(f"{name}:{first + 1}: a `run:` that is not a step of scripts/macos-ci/: the self-hosted runners would not run it")
        if not called:
            continue
        scripts = {script for _, script, *_ in called}
        if len(scripts) != 1:
            problems.append(f"{name}:{start + 1}: job `{job}` runs steps of several scripts: {', '.join(sorted(scripts))}")
            continue
        path = f"scripts/macos-ci/{scripts.pop()}.sh"
        rows = macos_ci_table(read(path))
        if rows is None:
            problems.append(f"{name}:{start + 1}: {path} has no table of steps this check can read")
            continue
        if [row[0] for row in rows] != [step for _, _, step, *_ in called]:
            problems.append(
                f"{name}:{start + 1}: job `{job}` runs {', '.join(step for _, _, step, *_ in called)};"
                f" {path}'s table has {', '.join(row[0] for row in rows)}"
            )
            continue
        ids = {own for *_, own in called if own}
        for (first, _, step, title, condition, limit, _), (_, when, minutes, _, row_name) in zip(called, rows):
            where = f"{name}:{first + 1}"
            if title != row_name:
                problems.append(f"{where}: step `{step}` is named `{title}` here and `{row_name}` in {path}")
            expected = macos_ci_condition(when)
            if expected is None:
                problems.append(f"{where}: {path}: step `{step}` has a condition this check does not know: {when}")
            elif " ".join(condition.split()) not in ({expected, "success()"} if not expected else {expected}):
                problems.append(f"{where}: step `{step}`'s `if:` is `{condition}`; {path} says {when}, which is `{expected}`")
            if expected and "steps." in expected:
                needed = re.search(r"steps\.([a-z0-9-]+)\.", expected)[1]
                if needed not in ids:
                    problems.append(f"{where}: step `{step}` waits for step `{needed}`, which has no `id: {needed}` here")
            if minutes == "-":
                if limit is not None:
                    problems.append(f"{where}: step `{step}` has a time limit here and none in {path}")
            elif limit is None or not (limit == minutes or re.search(r"\|\|\s*" + minutes + r"\s*\}\}$", limit)):
                problems.append(f"{where}: step `{step}`'s time limit is `{limit}` here and {minutes} in {path}")
    return problems


def check_package_runner(files, find=None):
    """macos.yml makes the testers' package, in a run of every job, on the
    runner label release.yml's `macos-package` builds a release on, so that
    package-typed tries a package built as a release is. `files`: {file
    name: text}; `find(path)`: a workflow not among them, or None."""
    def text_of(file):
        return files.get(file) or (find(f".github/workflows/{file}") if find else None)

    release, macos = text_of("release.yml"), text_of("macos.yml")
    if not release or not macos:
        return []
    lines = release.splitlines()
    found = jobs(lines)
    if "macos-package" not in found:
        return []
    at = key_of_job(lines, *found["macos-package"], "runs-on")
    label = value(lines[at], "runs-on") if at is not None else None
    settings = [value(code(line), PACKAGE_RUNNER) for line in macos.splitlines() if value(code(line), PACKAGE_RUNNER) is not None]
    every = re.fullmatch(r"\$\{\{\s*inputs\.newest-only\s*&&\s*'[^']+'\s*\|\|\s*'([^']+)'\s*\}\}", settings[0]) if len(settings) == 1 else None
    if every is None:
        return [f"macos.yml: {PACKAGE_RUNNER} is not set once, as `${{{{ inputs.newest-only && '<label>' || '<label>' }}}}`"]
    if every[1] != label:
        return [
            f"macos.yml: {PACKAGE_RUNNER} has the testers' package made on `{every[1]}`, and release.yml's macos-package"
            f" builds a release on `{label}`: package-typed would not try a package built as a release is"
        ]
    return []


def self_test_runners_and_dispatch():
    good = """permissions:
  contents: read
jobs:
  a:
    runs-on: ubuntu-latest
  b:
    strategy:
      matrix:
        os: [macos-15, windows-latest]
    runs-on: ${{ matrix.os }}
  c:
    strategy:
      matrix:
        runner: ${{ fromJSON(inputs.newest-only && '["macos-26"]' || '["macos-15", "macos-26"]') }}
    runs-on: ${{ matrix.runner }}
"""
    assert check_runners("x.yml", good) == [], check_runners("x.yml", good)
    bad = {
        "self-hosted": good.replace("runs-on: ubuntu-latest", "runs-on: self-hosted"),
        "a list with self-hosted": good.replace("runs-on: ubuntu-latest", "runs-on: [self-hosted, macOS, ARM64]"),
        "a self-hosted label": good.replace("runs-on: ubuntu-latest", "runs-on: my-mac"),
        "a self-hosted label in a matrix": good.replace("[macos-15, windows-latest]", "[macos-15, my-mac]"),
        "a self-hosted label in an expression": good.replace('\'["macos-26"]\'', '\'["my-mac"]\''),
        "a runner group": good.replace("runs-on: ubuntu-latest", "runs-on:\n      group: mac"),
        "labels from an input": good.replace("runs-on: ubuntu-latest", "runs-on: ${{ inputs.runner }}"),
        "a matrix key that is not there": good.replace("runs-on: ${{ matrix.os }}", "runs-on: ${{ matrix.machine }}"),
    }
    for what, text in bad.items():
        assert check_runners("x.yml", text), f"self-test: a runner ({what}) was not caught"
    gate = """permissions:
  contents: read
jobs:
  ask:
    if: ${{ (github.event_name != 'pull_request' || github.event.pull_request.head.repo.full_name == github.repository) && vars.MACOS_CHECKS != '' }}
    runs-on: ubuntu-latest
    steps:
      - name: dispatch
        env:
          CI_REPOSITORY: ${{ secrets.MACOS_CI_REPOSITORY }}
          GH_TOKEN: ${{ secrets.MACOS_CI_DISPATCH }}
        run: gh workflow run x
"""
    repository = "          CI_REPOSITORY: ${{ secrets.MACOS_CI_REPOSITORY }}\n"
    assert check_dispatch("macos-gate.yml", gate) == [], check_dispatch("macos-gate.yml", gate)
    bad = {
        "in another workflow": ("ci.yml", gate),
        "for a fork's pull request": ("macos-gate.yml", gate.replace("(github.event_name != 'pull_request' || github.event.pull_request.head.repo.full_name == github.repository) && ", "")),
        "the guard behind an or": ("macos-gate.yml", gate.replace(") && vars", ") || vars")),
        "in another job": ("macos-gate.yml", gate.replace("  ask:", "  hosted:")),
        "in the job's env": ("macos-gate.yml", gate.replace("    runs-on: ubuntu-latest\n", "    runs-on: ubuntu-latest\n    env:\n      T: ${{ secrets.MACOS_CI_DISPATCH }}\n")),
        "in a run script": ("macos-gate.yml", gate.replace("run: gh workflow run x", "run: echo ${{ secrets.MACOS_CI_DISPATCH }}")),
        "another secret in the gate": ("macos-gate.yml", gate.replace("MACOS_CI_DISPATCH", "ANOTHER_TOKEN")),
        "an environment in the gate": ("macos-gate.yml", gate.replace("    runs-on: ubuntu-latest\n", "    runs-on: ubuntu-latest\n    environment: release\n")),
        "a repository written in the gate": ("macos-gate.yml", gate.replace("${{ secrets.MACOS_CI_REPOSITORY }}", "someone/checks")),
        "a repository to fall back on": ("macos-gate.yml", gate.replace("secrets.MACOS_CI_REPOSITORY }}", "secrets.MACOS_CI_REPOSITORY || 'someone/checks' }}")),
        "another repository in a step": ("macos-gate.yml", gate.replace("        env:\n", "        env:\n          CI_REPOSITORY: someone/checks\n")),
        "no repository": ("macos-gate.yml", gate.replace(repository, "")),
        "the repository's name from a variable": ("macos-gate.yml", gate.replace("secrets.MACOS_CI_REPOSITORY", "vars.MACOS_CI_REPOSITORY")),
        "the repository's name from a variable, in another workflow": ("ci.yml", good + "env:\n  WHERE: ${{ vars.MACOS_CI_REPOSITORY }}\n"),
        "the repository's name in another workflow": ("ci.yml", good + "env:\n  WHERE: ${{ secrets.MACOS_CI_REPOSITORY }}\n"),
        "the repository's name for the whole workflow": ("macos-gate.yml", gate.replace(repository, "").replace("jobs:\n", "env:\n  CI_REPOSITORY: ${{ secrets.MACOS_CI_REPOSITORY }}\njobs:\n")),
        "the repository's name in the job's env": ("macos-gate.yml", gate.replace(repository, "").replace("    runs-on: ubuntu-latest\n", "    runs-on: ubuntu-latest\n    env:\n      CI_REPOSITORY: ${{ secrets.MACOS_CI_REPOSITORY }}\n")),
        "the repository's name in another step": ("macos-gate.yml", gate.replace(repository, "") + "      - name: another\n        env:\n" + repository + "        run: x\n"),
        "the repository's name in another job": ("macos-gate.yml", gate.replace(repository, "") + "  result:\n    runs-on: ubuntu-latest\n    steps:\n      - name: post\n        env:\n" + repository + "        run: x\n"),
        "secrets passed on": ("macos-gate.yml", gate + "  hosted:\n    uses: ./.github/workflows/macos.yml\n    secrets: inherit\n"),
    }
    for what, (file, text) in bad.items():
        assert check_dispatch(file, text), f"self-test: the dispatch token ({what}) was not caught"
    script = """#!/bin/bash
STEPS='
toolchain success      -  -   Install the pinned toolchain
bundle    failure-too  -  -   The bundle
typing    after:bundle 12 gui Typing'"'"'s test
'
"""
    workflow = """permissions:
  contents: read
jobs:
  frontend:
    runs-on: macos-15
    steps:
      - uses: actions/checkout@0123456789abcdef0123456789abcdef01234567 # v1
        with:
          persist-credentials: false
      - name: Install the pinned toolchain
        run: scripts/macos-ci/frontend.sh toolchain
      - name: Identify the runner image
        id: image
        run: echo "id=${ImageOS:-unknown}-${ImageVersion:-unknown}" >> "$GITHUB_OUTPUT"
      - name: The bundle
        id: bundle
        if: success() || failure()
        run: scripts/macos-ci/frontend.sh bundle
      - name: Typing's test
        if: ${{ !cancelled() && steps.bundle.outcome == 'success' }}
        timeout-minutes: ${{ inputs.terminal_rounds > 0 && 25 || 12 }}
        run: scripts/macos-ci/frontend.sh typing
"""
    read = lambda path: script if path == "scripts/macos-ci/frontend.sh" else None
    assert check_macos_ci("macos.yml", workflow, read) == [], check_macos_ci("macos.yml", workflow, read)
    bad = {
        "a step missing": workflow.replace("      - name: Install the pinned toolchain\n        run: scripts/macos-ci/frontend.sh toolchain\n", ""),
        "steps out of order": workflow.replace("frontend.sh toolchain", "frontend.sh TEMP").replace("frontend.sh bundle", "frontend.sh toolchain").replace("frontend.sh TEMP", "frontend.sh bundle"),
        "another condition": workflow.replace("        if: success() || failure()\n", ""),
        "another name": workflow.replace("- name: The bundle", "- name: The bundle, built"),
        "another limit": workflow.replace("|| 12 }}", "|| 15 }}"),
        "a limit the table lacks": workflow.replace("        id: bundle\n", "        id: bundle\n        timeout-minutes: 5\n"),
        "the id waited for, missing": workflow.replace("        id: bundle\n", ""),
        "a step of its own": workflow.replace("        run: scripts/macos-ci/frontend.sh toolchain\n", "        run: scripts/ci-install-rust.sh\n"),
        "a table it cannot find": workflow.replace("frontend.sh", "front.sh"),
    }
    for what, text in bad.items():
        assert check_macos_ci("macos.yml", text, read), f"self-test: macos.yml against the tables ({what}) was not caught"
    print("self-test: hosted runners, the dispatch token and the macOS steps are held")


def self_test_gate():
    """scripts/macos-gate.sh asks nothing of a repository it is not told, and
    posts what it then does; of one it is told, nothing public has the name or
    the numbers of its runs. A `curl` of its own answers it: it notes the
    addresses and the statuses, and knows no other server."""
    bash = shutil.which("bash")
    if os.name == "nt" or not bash or not shutil.which("jq"):
        print("self-test: scripts/macos-gate.sh not tried (it needs bash and jq)")
        return
    script = pathlib.Path(__file__).resolve().parent / "macos-gate.sh"
    with tempfile.TemporaryDirectory() as folder:
        folder = pathlib.Path(folder)
        (folder / "bin").mkdir()
        curl = folder / "bin" / "curl"
        curl.write_text('#!/bin/bash\nfor word; do case $word in https://*) echo "$word" >> "$CALLS" ;; esac; done\n'
                        'case "$*" in *"--data @-"*) status=$(cat); jq -r \'.state + " " + .description\' <<< "$status" >> "$POSTED"\n'
                        '  jq -r .target_url <<< "$status" >> "$LINKED" ;; *) [ -z "${ANSWERS:-}" ] || "$ANSWERS" "$@" ;; esac\nexit 0\n', encoding="utf-8")
        curl.chmod(0o755)
        # The self-hosted runners' repository, where a test has it answer: the
        # plan ($PLANS, a line each time it is asked for), and its API ($TAKEN:
        # the state of its jobs; $STATE: of its runs). Its runs have numbers
        # from 900001 on. Nothing waits.
        there = folder / "there"
        there.mkdir()
        for name, text in {
            "answers": 'case "$*" in *cancel*) ;; */dispatches*) echo \'{"workflow_run_id": 900001}\' ;; */jobs*) echo "{\\"jobs\\": [{\\"status\\": \\"$TAKEN\\", \\"labels\\": [\\"mac\\"]}]}" ;;\n'
                       '  *runs?per_page*) echo \'{"workflow_runs": []}\' ;; *) echo "{\\"status\\": \\"$STATE\\"}" ;; esac\n',
            "python3": 'head -n 1 "$PLANS"; if [ "$(wc -l < "$PLANS")" -gt 1 ]; then tail -n +2 "$PLANS" > "$PLANS.left"; mv "$PLANS.left" "$PLANS"; fi\n',
            "sleep": "",
        }.items():
            (there / name).write_text(f"#!/bin/bash\n{text}", encoding="utf-8")
            (there / name).chmod(0o755)

        def gate(command, **changed):
            for name in ("output", "calls", "posted", "linked", "summary"):
                (folder / name).write_text("", encoding="utf-8")
            environment = {
                "PATH": f"{folder / 'bin'}{os.pathsep}{os.environ['PATH']}", "GITHUB_OUTPUT": str(folder / "output"), "CALLS": str(folder / "calls"),
                "POSTED": str(folder / "posted"), "RUNNER_TEMP": str(folder), "GITHUB_REPOSITORY": "someone/tsubame", "GITHUB_RUN_ID": "7", "COMMIT": "a" * 40,
                "PULL_REQUEST": "", "JOBS": "everything", "GH_TOKEN": "x", "STATUS_TOKEN": "x", "CI_REPOSITORY": "", "CI_WORKFLOW": "macos.yml",
                "IDLE_MINUTES": "0", "BUSY_MINUTES": "0", "LINKED": str(folder / "linked"),
                "GITHUB_STEP_SUMMARY": str(folder / "summary"), **changed,
            }
            done = subprocess.run([bash, str(script), command], env=environment, cwd=script.parent.parent, capture_output=True, text=True, timeout=60)
            assert done.returncode == 0, f"self-test: macos-gate.sh {command} with {changed} failed: {done.stdout}{done.stderr}"
            output, calls, posted, linked, summary = ((folder / name).read_text(encoding="utf-8") for name in ("output", "calls", "posted", "linked", "summary"))
            public = done.stdout + done.stderr + output + posted + linked + summary
            assert "someone/che" not in public and "90000" not in public, f"self-test: macos-gate.sh {command} with {changed} tells of the self-hosted runners' repository: {public}"
            assert set(linked.split()) <= {"https://github.com/someone/tsubame/actions/runs/7"}, f"self-test: macos-gate.sh {command} with {changed} links elsewhere: {linked}"
            return [text.split("\n")[:-1] for text in (output, calls, posted)]

        def answered(*plans, taken="in_progress", state="completed", **changed):
            """`ask` with a repository that answers: `gate`'s output and
            statuses, and what it asked that repository to do."""
            lines = [json.dumps({"passed": {}, "waiting": [], "ask": "everything", "stale": [], **plan}) for plan in plans]
            (folder / "plans").write_text("\n".join(lines) + "\n", encoding="utf-8")
            path = os.pathsep.join([str(there), str(folder / "bin"), os.environ["PATH"]])
            output, calls, posted = gate("ask", **{"PATH": path, "ANSWERS": str(there / "answers"), "PLANS": str(folder / "plans"), "TAKEN": taken, "STATE": state,
                                                   "CI_REPOSITORY": "someone/checks", "SWITCH": "mac", **changed})
            done = [call.split("/actions/")[1] for call in calls if call.endswith(("/dispatches", "/cancel"))]
            return output, posted, done

        own = "https://api.github.com/repos/someone/tsubame/statuses/" + "a" * 40
        on_github = "pending GitHub's macOS runners (run 7)"
        for repository in ("", "checks", "https://example.com/someone/checks", "someone/checks/../../other", "someone/che cks"):
            for switch, path, calls, posted in (("mac", "hosted", [own], [on_github]), ("trial", "none", [], []), ("", "none", [], []), ("hosted", "hosted", [own], [on_github]), ("off", "off", [], [])):
                got = gate("ask", SWITCH=switch, CI_REPOSITORY=repository)
                assert got == [[f"path={path}"], calls, posted], f"self-test: MACOS_CHECKS={switch} with the repository {repository!r}: {got}"
            for what in ("CLOSED", "UNAFFECTED", "NIGHTLY"):
                got = gate("ask", SWITCH="mac", CI_REPOSITORY=repository, **{what: "true"})
                assert got[1:] == [[], []], f"self-test: {what} with the repository {repository!r}: {got}"
        got = gate("result", SWITCH="mac", PATH_TAKEN="hosted", HOSTED="success", ASK="success")
        assert got[2] == ["success passed on GitHub's macOS runners"], f"self-test: the result of GitHub's runners was not posted: {got}"
        # Their result when not every job ran: `abandoned`, whatever the
        # others did. A job that failed is told; nothing but `success` passes.
        jobs_of = there / "jobs"
        jobs_of.write_text('#!/bin/bash\ncase "$*" in */actions/runs/7/jobs*) printf %s "$RAN" ;; esac\n', encoding="utf-8")
        jobs_of.chmod(0o755)

        def result(hosted, *ran):
            """What `result` posts when the called workflow's result is
            `hosted` and its jobs ended as `ran` (none: no answer)."""
            ran = json.dumps({"jobs": [{"name": f"job {number}", "conclusion": conclusion} for number, conclusion in enumerate(ran)]}) if ran else ""
            return gate("result", SWITCH="mac", PATH_TAKEN="hosted", HOSTED=hosted, ASK="success", ANSWERS=str(jobs_of), RAN=ran)[2]

        failed, others = ["failure failed on GitHub's macOS runners"], ("success", "skipped", "cancelled", None)
        for hosted, left in (("abandoned", ["error GitHub's macOS runners did not run every job (abandoned)"]), ("cancelled", [])):
            for ran, want in ((("failure", *others), failed), ((*others, "timed_out"), failed), (others, left), (("success",), left), ((), left)):
                got = result(hosted, *ran)
                assert got == want, f"self-test: the hosted jobs' result {hosted}, their conclusions {ran}: posted {got}, not {want}"
        for hosted in ("skipped", "timed_out", "something new", ""):
            for ran in (("success",), ("failure",), ()):
                got = result(hosted, *ran)
                assert got and not got[0].startswith("success"), f"self-test: the hosted jobs' result {hosted!r} was posted as {got}"
        assert result("failure", "success") == failed, "self-test: a hosted run that failed was not posted as failed"
        # With one, it is asked, and only it. (No answer here: GitHub's runners.)
        got = gate("ask", SWITCH="mac", CI_REPOSITORY="someone/checks", FRESH="true")
        assert got[0] == ["path=hosted"] and got[1][1].startswith("https://api.github.com/repos/someone/checks/actions/workflows/macos.yml/dispatches"), f"self-test: the repository named was not asked: {got}"
        assert got[2][0] == "pending asked the self-hosted runners (run 7)", f"self-test: the words its repository looks for before it posts `macOS`: {got[2]}"
        # What it says of a repository that answers, on every path.
        asked, there_first = "pending asked the self-hosted runners (run 7)", "workflows/macos.yml/dispatches"
        some = {"passed": {"settings-macos-26": 900002}, "ask": "frontend-macos-26", "stale": [900003]}
        for what, got, want in [
            ("one that takes the run", answered(some), (["path=mac"], [asked], ["runs/900003/cancel", there_first])),
            ("one that does not take it", answered(some, taken="queued"),
             (["path=hosted"], [asked, f"{on_github}: the self-hosted runners did not answer"], ["runs/900003/cancel", there_first, "runs/900001/cancel"])),
            ("the switch at trial", answered(some, SWITCH="trial"), (["path=trial"], [], ["runs/900003/cancel", there_first])),
            ("a run of the same contents that passes", answered({"waiting": [900004]}, {"passed": {"settings-macos-26": 900004}, "ask": ""}),
             (["path=passed"], ["pending waiting for a self-hosted run of the same contents (run 7)", "success passed on the self-hosted runners before with the same contents"], [])),
            ("a run of the same contents that does not end", answered({"waiting": [900004]}, state="in_progress"),
             (["path=hosted"], ["pending waiting for a self-hosted run of the same contents (run 7)", f"{on_github}: the self-hosted runners did not answer"], [])),
            ("a pull request that was closed", answered(some, CLOSED="true"), (["path=closed"], [], ["runs/900003/cancel"])),
            # The repository without the token: it cannot be asked.
            ("no token", answered(some, GH_TOKEN=""), (["path=hosted"], [f"{on_github}: the self-hosted runners cannot be asked"], [])),
            ("no token, and the switch at trial", answered(some, GH_TOKEN="", SWITCH="trial"), (["path=none"], [], [])),
        ]:
            assert got == want, f"self-test: the gate, with {what}: {got}, not {want}"
    print("self-test: the gate asks the repository the secret names, tells nobody which, and asks none without it")


def self_test_release_mode():
    """scripts/release-mode.sh in a repository of its own, from the first
    release (no release, no tag) to the next. A `gh` of its own says which
    release was published last."""
    bash, git = shutil.which("bash"), shutil.which("git")
    if os.name == "nt" or not bash or not git:
        print("self-test: scripts/release-mode.sh not tried (it needs bash and git)")
        return
    script = pathlib.Path(__file__).resolve().parent / "release-mode.sh"
    with tempfile.TemporaryDirectory() as folder:
        folder = pathlib.Path(folder)
        clone = folder / "clone"
        gh = folder / "bin" / "gh"
        gh.parent.mkdir()
        gh.write_text('#!/bin/bash\ncase "$LATEST" in "") echo "release not found" >&2; exit 1 ;; HTTP*) echo "$LATEST" >&2; exit 1 ;; *) echo "$LATEST" ;; esac\n', encoding="utf-8")
        gh.chmod(0o755)
        environment = {"PATH": f"{gh.parent}{os.pathsep}{os.environ['PATH']}", "HOME": str(folder), "GIT_CONFIG_NOSYSTEM": "1"}

        def run_git(*words):
            return subprocess.run([git, "-C", str(clone), "-c", "user.name=someone", "-c", "user.email=someone@example.com", *words],
                                  env=environment, check=True, capture_output=True, text=True).stdout.strip()

        def commit(version, **files):
            files = {"Cargo.toml": f'[workspace.package]\nversion = "{version}"\n', f"packaging/release-notes/{version}.md": "Notes\n", **files}
            for name, text in files.items():
                (clone / name).parent.mkdir(parents=True, exist_ok=True)
                (clone / name).write_text(text, encoding="utf-8")
            run_git("add", "-A")
            run_git("commit", "-q", "-m", version)
            return run_git("rev-parse", "HEAD")

        def mode(version, commit, latest="", publish="true", marker="false", ref="refs/heads/main"):
            output = folder / "output"
            output.write_text("", encoding="utf-8")
            done = subprocess.run([bash, str(script)], cwd=clone, capture_output=True, text=True, timeout=60, env={
                **environment, "VERSION": version, "COMMIT": commit, "PART": "both", "PUBLISH": publish, "OWNER_SIGNS": "false", "RELEASE_FILES_CHANGED": marker,
                "GITHUB_REF": ref, "GITHUB_SHA": commit, "GITHUB_OUTPUT": str(output), "GITHUB_STEP_SUMMARY": str(folder / "summary"), "LATEST": latest})
            if done.returncode:
                return done.stdout + done.stderr
            return dict(line.split("=", 1) for line in output.read_text(encoding="utf-8").splitlines())

        def expect(what, got, **wanted):
            assert isinstance(got, dict) and {name: got.get(name.replace("_", "-")) for name in wanted} == wanted, f"self-test: {what}: {got}"

        def stops(what, got, words):
            assert isinstance(got, str) and words in got, f"self-test: {what} should have stopped with {words!r}: {got}"

        clone.mkdir()
        run_git("init", "-q", "-b", "main")
        run_git("remote", "add", "origin", str(clone))
        first = commit("1.0.0", **{
            ".github/workflows/release.yml": 'env:\n  SIGNING: "off"\n', "packaging/update/ci-key.json": '{\n  "key": "ssh-rsa AAAA",\n}\n',
            "crates/tsubame-update/src/keys.rs": 'pub const SIGNING: &str = "one";\n'})
        expect("the first release", mode("1.0.0", first, marker="true"), mode="release", tag_exists="false", latest="", ci_signs="true", owner_signs="false", release_files_changed="true")
        expect("a trial of the first release", mode("1.0.0", first, publish="false", marker="true"), mode="trial", latest="", ci_signs="true", owner_signs="false")
        expect("a rehearsal of the first release", mode("1.0.0", first, publish="false", marker="true", ref="refs/heads/try"), mode="rehearsal", signs="false")
        stops("the first release without the marker", mode("1.0.0", first), "-f release-files-changed=true")
        stops("GitHub not answering", mode("1.0.0", first, marker="true", latest="HTTP 502"), "did not say which release")
        run_git("tag", "data-1", first)
        stops("a release of data as the latest", mode("1.0.0", first, marker="true", latest="data-1"), "must be a pre-release")
        run_git("tag", "v1.0.0", first)
        expect("the first release, finished on its tag", mode("1.0.0", first, marker="true", ref="refs/tags/v1.0.0"), mode="release", tag_exists="true", latest="")
        second = commit("1.0.1")
        expect("the second release", mode("1.0.1", second, latest="v1.0.0"), mode="release", latest="1.0.0", ci_signs="true", owner_signs="false", release_files_changed="false")
        stops("a marker that means nothing", mode("1.0.1", second, latest="v1.0.0", marker="true"), "no release file changed")
        third = commit("1.0.2", **{"crates/tsubame-update/src/keys.rs": 'pub const SIGNING: &str = "two";\n'})
        stops("changed keys without the marker", mode("1.0.2", third, latest="v1.0.0"), "-f release-files-changed=true")
        expect("changed keys", mode("1.0.2", third, latest="v1.0.0", marker="true"), mode="release", ci_signs="false", owner_signs="true")
    print("self-test: the first release and the next run as they should")


def self_test_package_runners():
    """The macOS jobs of release.yml that make the installer package on one
    label, a runner before the approval, and the testers' package made where
    a release is."""
    release = """on:
  workflow_dispatch:
permissions:
  contents: read
jobs:
  on-main:
    runs-on: ubuntu-latest
    steps:
      - run: echo
  macos-package:
    needs: on-main
    runs-on: macos-15
    steps:
      - run: echo
  macos-sign-runner:
    needs: [on-main, macos-package]
    if: ${{ needs.on-main.outputs.signs == 'true' && needs.on-main.outputs.macos == 'true' }}
    runs-on: macos-15
    permissions: {}
    steps:
      - run: echo "a runner ($ImageVersion)"
  macos-sign:
    needs: [on-main, macos-package, macos-sign-runner]
    if: ${{ needs.on-main.outputs.signs == 'true' && needs.on-main.outputs.macos == 'true' }}
    environment: release
    runs-on: macos-15
    permissions:
      contents: read
      attestations: read
    steps:
      - run: echo
  macos-sign-standin:
    needs: [on-main, macos-package]
    if: ${{ needs.on-main.outputs.mode == 'rehearsal' }}
    runs-on: macos-15
    steps:
      - run: echo
"""
    def layout(text):
        return check_release_layout("release.yml", text.splitlines(), lambda path: None)

    assert layout(release) == [], layout(release)
    ready = "  macos-sign-runner:\n    needs: [on-main, macos-package]\n"
    ready_if = "    if: ${{ needs.on-main.outputs.signs == 'true' && needs.on-main.outputs.macos == 'true' }}\n    runs-on: macos-15\n    permissions: {}\n"
    bad = {
        "the package made on another macOS": release.replace("    needs: on-main\n    runs-on: macos-15\n", "    needs: on-main\n    runs-on: macos-26\n"),
        "the stand-in on another macOS": release.replace("'rehearsal' }}\n    runs-on: macos-15\n", "'rehearsal' }}\n    runs-on: macos-26\n"),
        "the package's label from a matrix": release.replace("    needs: on-main\n    runs-on: macos-15\n", "    needs: on-main\n    runs-on: ${{ matrix.runner }}\n"),
        "no job that finds a runner": release.replace(ready + ready_if + "    steps:\n      - run: echo \"a runner ($ImageVersion)\"\n", "").replace(", macos-sign-runner]", "]"),
        "signing that does not wait for it": release.replace("[on-main, macos-package, macos-sign-runner]", "[on-main, macos-package]"),
        "a runner of another label": release.replace(ready_if, ready_if.replace("macos-15", "macos-26")),
        "a runner found too early": release.replace(ready, "  macos-sign-runner:\n    needs: on-main\n"),
        "a runner job with a token": release.replace(ready_if, ready_if.replace("permissions: {}", "permissions:\n      contents: read")),
        "a runner job with the default token": release.replace(ready_if, ready_if.replace("    permissions: {}\n", "")),
        "a runner job with a checkout": release.replace("      - run: echo \"a runner ($ImageVersion)\"\n", "      - uses: actions/checkout@0123456789abcdef0123456789abcdef01234567\n        with:\n          persist-credentials: false\n"),
        "a runner job that builds": release.replace("      - run: echo \"a runner ($ImageVersion)\"\n", "      - run: cargo build\n"),
        "a runner job in a rehearsal too": release.replace(ready_if, ready_if.replace("needs.on-main.outputs.signs == 'true' && ", "")),
        "a runner job with ||": release.replace(ready_if, ready_if.replace("'true' && needs.on-main.outputs.macos", "'true' || needs.on-main.outputs.macos")),
        "a runner job with the environment": release.replace(ready_if, ready_if + "    environment: release\n"),
        "a runner job with a secret": release.replace("      - run: echo \"a runner ($ImageVersion)\"\n", "      - env:\n          K: ${{ secrets.K }}\n        run: echo\n"),
    }
    for what, text in bad.items():
        assert text != release, what
        assert layout(text), f"self-test: {what} was not caught"
    macos = """jobs:
  frontend:
    env:
      TSUBAME_MACOS_PACKAGE_RUNNER: ${{ inputs.newest-only && 'macos-26' || 'macos-15' }}
"""
    assert check_package_runner({"release.yml": release, "macos.yml": macos}) == [], check_package_runner({"release.yml": release, "macos.yml": macos})
    for what, text in {
        "the testers' package made elsewhere": macos.replace("|| 'macos-15'", "|| 'macos-26'"),
        "the variable missing": macos.replace("TSUBAME_MACOS_PACKAGE_RUNNER", "OTHER"),
        "the variable set twice": macos + "  settings:\n    env:\n      TSUBAME_MACOS_PACKAGE_RUNNER: ${{ inputs.newest-only && 'macos-26' || 'macos-15' }}\n",
        "the variable set otherwise": macos.replace("${{ inputs.newest-only && 'macos-26' || 'macos-15' }}", "macos-15"),
    }.items():
        assert check_package_runner({"release.yml": release, "macos.yml": text}), f"self-test: {what} was not caught"
    assert macos_ci_condition("package-after:bundle") == (
        "!cancelled() && matrix.runner == env.TSUBAME_MACOS_PACKAGE_RUNNER && steps.bundle.outcome == 'success'"
    )
    print("self-test: the installer package's runners and the runner before the approval are held")


def self_test_manifest_job():
    """macos-manifest: the CI key apart from the Apple credentials, and
    asked for with macos-sign, so that one approval covers both."""
    release = """on:
  workflow_dispatch:
permissions:
  contents: read
jobs:
  on-main:
    runs-on: ubuntu-latest
    steps:
      - run: echo
  macos-package:
    needs: on-main
    runs-on: macos-15
    steps:
      - run: echo
  macos-sign-runner:
    needs: [on-main, macos-package]
    if: ${{ needs.on-main.outputs.signs == 'true' }}
    runs-on: macos-15
    permissions: {}
    steps:
      - run: echo
  macos-sign:
    needs: [on-main, macos-package, macos-sign-runner]
    if: ${{ needs.on-main.outputs.signs == 'true' }}
    environment: release
    runs-on: macos-15
    permissions:
      contents: read
      attestations: read
    steps:
      - name: sign
        env:
          APPLE_NOTARY_KEY: ${{ secrets.APPLE_NOTARY_KEY }}
        run: scripts/release-sign-macos.sh
  macos-manifest:
    needs: [on-main, macos-package, macos-sign-runner]
    if: ${{ needs.on-main.outputs.signs == 'true' && needs.on-main.outputs.ci-signs == 'true' }}
    environment: release
    runs-on: ubuntu-latest
    permissions:
      contents: read
      actions: read
    steps:
      - name: wait
        env:
          GH_TOKEN: ${{ github.token }}
        run: >-
          scripts/release-wait-macos-signed.sh "macOS: signed" macos-signed
      - name: manifest
        env:
          UPDATE_CI_KEY: ${{ secrets.UPDATE_CI_KEY }}
        run: scripts/release-sign-macos-manifest.sh
"""
    def read(path):
        # release-mode.sh's `critical`, which the scripts the jobs run must be in.
        return "critical() {\n    case \"$1\" in\n        scripts/release-*) return 0 ;;\n    esac\n" if path == "scripts/release-mode.sh" else None

    def layout(text):
        return check_release_layout("release.yml", text.splitlines(), read)

    assert layout(release) == [], layout(release)
    manifest_needs = "  macos-manifest:\n    needs: [on-main, macos-package, macos-sign-runner]\n"
    bad = {
        "the CI key beside the Apple credentials": release.replace(
            "          APPLE_NOTARY_KEY: ${{ secrets.APPLE_NOTARY_KEY }}\n",
            "          APPLE_NOTARY_KEY: ${{ secrets.APPLE_NOTARY_KEY }}\n          UPDATE_CI_KEY: ${{ secrets.UPDATE_CI_KEY }}\n",
        ),
        "an Apple credential beside the CI key": release.replace(
            "          UPDATE_CI_KEY: ${{ secrets.UPDATE_CI_KEY }}\n",
            "          UPDATE_CI_KEY: ${{ secrets.UPDATE_CI_KEY }}\n          APPLE_NOTARY_KEY: ${{ secrets.APPLE_NOTARY_KEY }}\n",
        ),
        "the manifest asked for after the signing (a second approval)": release.replace(
            manifest_needs, "  macos-manifest:\n    needs: [on-main, macos-sign]\n"
        ),
        "the manifest asked for before the runner": release.replace(
            manifest_needs, "  macos-manifest:\n    needs: [on-main, macos-package]\n"
        ),
        "the manifest outside the environment": release.replace(
            "    environment: release\n    runs-on: ubuntu-latest\n", "    runs-on: ubuntu-latest\n"
        ),
        "the manifest in a rehearsal too": release.replace(
            "    if: ${{ needs.on-main.outputs.signs == 'true' && needs.on-main.outputs.ci-signs == 'true' }}\n",
            "    if: ${{ needs.on-main.outputs.ci-signs == 'true' }}\n",
        ),
        "the manifest's token writing": release.replace("      contents: read\n      actions: read\n", "      contents: read\n      actions: write\n"),
        "the manifest's token with attestations": release.replace(
            "      contents: read\n      actions: read\n", "      contents: read\n      actions: read\n      attestations: read\n"
        ),
        "the manifest job running something else": release.replace(
            'scripts/release-wait-macos-signed.sh "macOS: signed" macos-signed', "curl https://example.com"
        ),
    }
    for what, text in bad.items():
        assert text != release, what
        assert layout(text), f"self-test: {what} was not caught"
    print("self-test: the CI key and the Apple credentials are apart, and one approval covers both")


def self_test_together():
    """ask-together: every signing job asked for at once, and neither part
    in the other's way."""
    release = """on:
  workflow_dispatch:
permissions:
  contents: read
jobs:
  on-main:
    runs-on: ubuntu-latest
    steps:
      - run: echo
  ask-together:
    needs: on-main
    runs-on: ubuntu-latest
    permissions:
      contents: read
      actions: read
    steps:
      - uses: actions/checkout@0123456789abcdef0123456789abcdef01234567
        with:
          persist-credentials: false
      - env:
          GH_TOKEN: ${{ github.token }}
        run: >-
          scripts/release-ask-together.sh "Windows: what was built"
          "macOS: a runner, found"
  windows-attest-built:
    name: "Windows: what was built"
    needs: on-main
    if: ${{ needs.on-main.outputs.signs == 'true' }}
    steps:
      - run: echo
  windows-sign:
    needs: [on-main, windows-attest-built, ask-together]
    if: ${{ needs.on-main.outputs.signs == 'true' }}
    environment: release
    permissions:
      contents: read
      attestations: read
    steps:
      - run: echo
  macos-sign-runner:
    name: "macOS: a runner, found"
    needs: on-main
    if: ${{ needs.on-main.outputs.signs == 'true' }}
    runs-on: macos-15
    permissions: {}
    steps:
      - run: echo
  macos-sign:
    needs: [on-main, macos-sign-runner, ask-together]
    if: ${{ needs.on-main.outputs.signs == 'true' }}
    environment: release
    runs-on: macos-15
    permissions:
      contents: read
      attestations: read
    steps:
      - run: echo
"""
    def read(path):
        return {
            "scripts/release-mode.sh": "critical() {\n    case \"$1\" in\n        scripts/release-*) return 0 ;;\n    esac\n",
            TOGETHER_SCRIPT: "set -e\nsleep 20\n",
        }.get(path)

    def layout(text):
        return check_release_layout("release.yml", text.splitlines(), read)

    assert layout(release) == [], layout(release)
    begin, end = release.index("  ask-together:\n"), release.index("  windows-attest-built:\n")
    job = release[begin:end]
    for what, text in {
        "no job that waits for both parts": release.replace(job, "").replace(", ask-together]", "]"),
        "Windows signed without it": release.replace("windows-attest-built, ask-together]", "windows-attest-built]"),
        "macOS signed without it": release.replace("macos-sign-runner, ask-together]", "macos-sign-runner]"),
        "it needs the macOS part": release.replace(job, job.replace("needs: on-main", "needs: [on-main, macos-sign-runner]")),
        "it needs the Windows part": release.replace(job, job.replace("needs: on-main", "needs: [on-main, windows-attest-built]")),
        "it may be skipped": release.replace(job, job.replace("    needs: on-main\n", "    needs: on-main\n    if: ${{ needs.on-main.outputs.signs == 'true' }}\n")),
        "it is in the environment": release.replace(job, job.replace("    needs: on-main\n", "    needs: on-main\n    environment: release\n")),
        "it has a secret": release.replace(job, job.replace("github.token", "secrets.KEY")),
        "it may write": release.replace(job, job.replace("actions: read", "actions: write")),
        "it has the default token": release.replace(job, job.replace("    permissions:\n      contents: read\n      actions: read\n", "")),
        "it uses another action": release.replace(job, job.replace("actions/checkout@", "actions/setup-node@")),
        "it runs something else": release.replace(job, job.replace("scripts/release-ask-together.sh", "scripts/wait.sh")),
        "it builds": release.replace(job, job + "      - run: cargo build\n"),
        "a job it waits for has another name": release.replace('    name: "macOS: a runner, found"\n', '    name: "macOS: a runner"\n'),
        "a job it waits for has no name": release.replace('    name: "Windows: what was built"\n', ""),
        "it names one job alone": release.replace('\n          "macOS: a runner, found"', ""),
        "a job it waits for is gone": release.replace("windows-attest-built", "windows-attest-made"),
        "a job it waits for needs it": release.replace(
            '    name: "macOS: a runner, found"\n    needs: on-main\n', '    name: "macOS: a runner, found"\n    needs: [on-main, ask-together]\n'
        ),
        "a job it waits for needs it through another": release.replace(
            '    name: "Windows: what was built"\n    needs: on-main\n', '    name: "Windows: what was built"\n    needs: [on-main, notes]\n'
        ) + "  notes:\n    needs: [on-main, ask-together]\n    steps:\n      - run: echo\n",
    }.items():
        assert text != release, what
        assert layout(text), f"self-test: {what} was not caught"
    print("self-test: both parts are asked for at once, and neither is in the other's way")


def self_test_marked():
    listed = "critical() {\n    case \"$1\" in\n        scripts/release-* | a/one/* | \\\n            a/two/*) return 0 ;;\n    esac\n"

    def marked(text, folders=("a/one", "a/two")):
        return check_marked({"scripts/release-mode.sh": text}.get, folders.__contains__, ("a/one", "a/two"))

    assert marked(listed) == [], marked(listed)
    for what, text in {
        "a folder that is not listed": listed.replace(" | \\\n            a/two/*", ""),
        "one file of a folder": listed.replace("a/two/*", "a/two/keys.rs"),
        "the files of one kind": listed.replace("a/two/*", "a/two/*.rs"),
        "a list that cannot be read": listed.replace("critical()", "is_critical()"),
    }.items():
        assert text != listed and len(marked(text)) == 1, f"self-test: {what} was not caught"
    assert len(marked(listed, ("a/one",))) == 1, "self-test: a folder that is gone was not caught"
    print("self-test: the updaters and the packages' own files are release files")


def bare(condition):
    """An `if:` without its `${{ }}`."""
    text = condition.strip()
    if text.startswith("${{") and text.endswith("}}"):
        text = text[3:-2]
    return text.strip()


def check_docs_only(name, text):
    """The rules of the skip for pull requests that change only
    documentation, broken in one workflow file, as messages."""
    lines = text.splitlines()
    problems = []
    if name.endswith("release.yml"):
        if "docs-only" in text:
            problems.append(f"{name}: a release reads `docs-only`; a release skips nothing")
        return problems
    for number in outside_scripts(lines):
        line = lines[number]
        if "docs-only" not in line:
            continue
        for expression in EXPRESSION.findall(line) or [line.split(":", 1)[-1]]:
            terms = [term.strip() for term in expression.split("&&")]
            if "||" in expression or any("docs-only" in term and term != DOCS_ONLY_READ for term in terms):
                problems.append(f"{name}:{number + 1}: `docs-only` read otherwise than as an `&&` term `{DOCS_ONLY_READ}`")
    for job, (start, end) in jobs(lines).items():
        if not any("docs-only" in lines[number] for number in outside_scripts(lines) if start < number < end):
            continue
        found = [number for number in range(start, end) if re.fullmatch(r"\s*(?:-\s+)?id: files", lines[number])]
        step = lines[slice(*step_bounds(lines, found[0]))] if len(found) == 1 else []
        if f"run: {DOCS_ONLY_STEP}" not in [line.strip().removeprefix("- ") for line in step]:
            problems.append(f"{name}:{start + 1}: job `{job}` reads `docs-only` without one step `files` that runs `{DOCS_ONLY_STEP}`")
        elif "github.event_name == 'pull_request'" not in [bare(value(line, "if")) for line in step if value(line, "if") is not None]:
            problems.append(f"{name}:{found[0] + 1}: the step `files` runs on more than pull requests")
    return problems


# The evaluation set's held-out half, and where it may be measured.
HELD_OUT = "heldout.json"
ON_MAIN = ("github.event_name == 'push'", "github.ref == 'refs/heads/main'")
SENTENCES = re.compile(r"--(dump|failures|explain|baseline|trace)\b")


def names_held_out(script):
    """Whether a script reads the held-out half (`rm` may name it)."""
    return any(HELD_OUT in line and not re.match(r"\s*(?:-\s+)?(?:run:\s*)?rm\s", line) for line in map(code, script.split("\n")))


def check_held_out(name, text):
    """The held-out half: on pushes to main only, totals only."""
    lines = text.splitlines()
    problems = []
    found = jobs(lines)
    for number, _, script in run_blocks(lines):
        if not names_held_out(script):
            continue
        where = f"{name}:{number + 1}"
        start, end = step_bounds(lines, number)
        own = next((value(line, "if") for line in lines[start:end] if value(line, "if") is not None), "")
        its_job = next((job_condition(lines, *at) for at in found.values() if at[0] < number < at[1]), "")
        # value() takes a last quote for one around the whole value.
        terms = {term.rstrip("'") for condition in (own, its_job) for term in top_terms(condition) or []}
        if not {term.rstrip("'") for term in ON_MAIN} <= terms:
            problems.append(f"{where}: the held-out half on more than pushes to main; its step or its job needs `if: {' && '.join(ON_MAIN)}`")
        if "--summary" not in script or SENTENCES.search(script):
            problems.append(f"{where}: more than the totals of the held-out half: `--summary`, and nothing that writes sentences")
    if name.endswith("quality.yml"):
        for number, line in enumerate(lines):
            for expression in EXPRESSION.findall(code(line)) or [code(line)]:
                for read in re.finditer(r"needs\.plan\.outputs(?:\.([\w-]+)|\[[^\]]*\])\s*(==|!=)?\s*('[^']*')?", expression):
                    wanted = ("==", "'true'") if read[1] == "complete" else ("!=", "'false'")
                    if (read[2], read[3]) != wanted:
                        problems.append(f"{name}:{number + 1}: `{read[0].strip()}`: an output of `plan` is read as `{' '.join(wanted)}`")
    return problems


def self_test_held_out():
    good = """jobs:
  heldout:
    if: github.event_name == 'push' && github.ref == 'refs/heads/main' && !cancelled() && needs.plan.outputs.held-out != 'false'
    steps:
      - run: |
          tsubame bench accuracy --data data/eval/knbc-heldout.json \\
            --summary
  other:
    name: ${{ needs.plan.outputs.complete == 'true' && 'a' || 'b' }}
    if: ${{ !cancelled() && needs.plan.outputs.host != 'false' }}
    steps:
      - run: rm -f data/eval/knbc-heldout.json
      - name: in a step
        if: github.event_name == 'push' && github.ref == 'refs/heads/main'
        run: tsubame bench accuracy --data data/eval/knbc-heldout.json --summary
"""
    assert check_held_out("quality.yml", good) == [], check_held_out("quality.yml", good)
    bad = {
        "on every push": good.replace(" && github.ref == 'refs/heads/main' && !", " && !"),
        "by hand too": good.replace("if: github.event_name == 'push' && github.ref", "if: github.ref"),
        "or something else": good.replace("github.ref == 'refs/heads/main'\n", "github.ref == 'refs/heads/main' || true\n"),
        "sentence by sentence": good.replace("--summary\n  other", "--summary --dump items.tsv\n  other"),
        "with its report": good.replace("heldout.json --summary", "heldout.json"),
        "a plan that failed measures nothing": good.replace("outputs.host != 'false'", "outputs.host == 'true'"),
        "a plan that failed is a record": good.replace("complete == 'true'", "complete != 'false'"),
        "an output read bare": good.replace("outputs.host != 'false'", "outputs.host"),
    }
    for what, text in bad.items():
        assert text != good and check_held_out("quality.yml", text), f"self-test: the held-out half ({what}) was not caught"
    assert names_held_out("x --data knbc-heldout.json") and not names_held_out("# knbc-heldout.json\nrm -f knbc-heldout.json")
    print("self-test: the held-out half stays on main, and the measuring plan fails towards measuring")


PLAN_READ = re.compile(r"needs\.plan\.outputs\.[\w-]+ != 'false'")
# windows.yml's two sets of groups: which one a run takes its turns in, and
# how its jobs name it. Without `|| 'a'`, the runs whose plan failed would
# share a third set.
SLOTS_OF_RUN = "slots: ${{ (" + " || ".join(f"endsWith(github.run_number, '{digit}')" for digit in (1, 3, 5, 7, 9)) + ") && 'b' || 'a' }}"
SLOTS_OF_PLAN = "${{ needs.plan.outputs.slots || 'a' }}"
SLOTS_OF_PACKAGE = "${{ needs.package.outputs.slots }}"


def check_windows_plan(name, text):
    """What windows.yml leaves out, only `plan` said need not run; and what
    fails in it fails the run, which is all that shows it: no merge waits
    for it, and no job stands for the others."""
    if name != "windows.yml":
        return []
    lines = text.splitlines()
    problems = []
    found = jobs(lines)
    if "plan" not in found:
        return [f"{name}: no job `plan`"]
    start, end = found["plan"]
    if "!inputs.without-caches" not in (top_terms(job_condition(lines, start, end)) or []):
        problems.append(f"{name}:{start + 1}: job `plan` runs in a release; its `if:` needs a `!inputs.without-caches` term")
    if not any("scripts/ci-windows-plan.py --plan" in script for first, _, script in run_blocks(lines) if start < first < end):
        problems.append(f"{name}:{start + 1}: job `plan` does not run scripts/ci-windows-plan.py")
    at = key_of_job(lines, start, end, "outputs")
    for number in range(at + 1, scalar_end(lines, at)) if at is not None else ():
        if code(lines[number]).strip() and lines[number].strip() != SLOTS_OF_RUN and not re.fullmatch(r"\s+([\w-]+): \$\{\{ steps\.plan\.outputs\.\1 \}\}", lines[number]):
            problems.append(f"{name}:{number + 1}: an output of `plan` that is not the script's own of that name")
    if not any(value(line, "schedule") is not None and indent(line) == 2 for line in lines):
        problems.append(f"{name}: no `schedule:`: nothing tests everything whatever passed before")
    for job, bounds in found.items():
        needs = needs_of(lines, *bounds) or []
        if not {"plan", "package"} & set(needs):
            continue
        at = key_of_job(lines, *bounds, "concurrency")
        group = next((value(line, "group") for line in lines[at + 1 : scalar_end(lines, at)] if value(line, "group") is not None), "") if at is not None else ""
        if not group.startswith(tuple(f"windows-{slots}-" for slots, need in ((SLOTS_OF_PLAN, "plan"), (SLOTS_OF_PACKAGE, "package")) if need in needs)):
            problems.append(f"{name}:{bounds[0] + 1}: job `{job}` takes its turn in no group of the run's set (`group: windows-{SLOTS_OF_PLAN}-...`)")
    if "package" in found and SLOTS_OF_PACKAGE in text and not any(line.strip() == f"slots: {SLOTS_OF_PLAN}" for line in lines[slice(*found["package"])]):
        problems.append(f"{name}: job `package` does not hand on the run's set of groups")
    for number, line in enumerate(lines):
        for expression in EXPRESSION.findall(code(line)) or [code(line)]:
            terms = top_terms(expression)
            if expression.strip() == SLOTS_OF_PLAN[3:-2].strip() and (value(line, "slots") is not None or value(line, "group") is not None):
                continue
            if "needs.plan" in expression and (terms is None or any("needs.plan" in term and not PLAN_READ.fullmatch(term.rstrip(") ").lstrip("( ")) for term in terms)):
                problems.append(f"{name}:{number + 1}: an output of `plan` read otherwise than as an `&&` term `needs.plan.outputs.<unit> != 'false'`")
    for number, line in enumerate(lines):
        if value(line, "continue-on-error") is not None:
            problems.append(f"{name}:{number + 1}: `continue-on-error`: no merge waits for Windows, so what fails there must fail the run")
    for job, bounds in found.items():
        if "plan" in (needs_of(lines, *bounds) or []) and not {"!cancelled()", "always()"} & set(top_terms(job_condition(lines, *bounds)) or []):
            problems.append(f"{name}:{bounds[0] + 1}: job `{job}` needs `plan` without `!cancelled()` in its `if:`; a release would skip it")
    return problems


def self_test_windows_plan():
    good = """on:
  schedule:
    - cron: "1 1 * * *"
jobs:
  plan:
    if: ${{ !inputs.without-caches && inputs.read-dump == '' }}
    outputs:
      package: ${{ steps.plan.outputs.package }}
      # A comment.
      SLOTS_OF_RUN
    steps:
      - id: plan
        run: python3 -I -B scripts/ci-windows-plan.py --plan >> "$GITHUB_OUTPUT"
  package:
    needs: plan
    if: ${{ !cancelled() && needs.plan.outputs.package != 'false' }}
    concurrency:
      group: windows-${{ needs.plan.outputs.slots || 'a' }}-build
      queue: max
    outputs:
      slots: ${{ needs.plan.outputs.slots || 'a' }}
    steps:
      - run: make
  tests:
    needs: package
    concurrency:
      group: windows-${{ needs.package.outputs.slots }}-${{ matrix.slot }}
      queue: max
    steps:
      - run: make test
""".replace("SLOTS_OF_RUN", SLOTS_OF_RUN)
    assert check_windows_plan("windows.yml", good) == [], check_windows_plan("windows.yml", good)
    for what, broken in {
        "no plan": good.replace("  plan:\n", "  other:\n"),
        "a release that asks the plan": good.replace("!inputs.without-caches && ", ""),
        "a release that may ask the plan": good.replace("without-caches && inputs", "without-caches || inputs"),
        "another script": good.replace("ci-windows-plan.py --plan", "ci-windows-plan.py --self-test"),
        "an answer of its own": good.replace("${{ steps.plan.outputs.package }}", "'false'"),
        "another unit's answer": good.replace("steps.plan.outputs.package", "steps.plan.outputs.tests"),
        "a silent plan that tests nothing": good.replace("package != 'false'", "package == 'true'"),
        "an answer that is one of two": good.replace("!cancelled() && needs", "!cancelled() || needs"),
        "an answer read bare": good.replace("package != 'false'", "package"),
        "a job skipped with the plan": good.replace("!cancelled() && needs", "needs"),
        "no nightly run": good.replace("  schedule:\n", "  other:\n"),
        "a job that may fail": good.replace("    needs: plan\n", "    needs: plan\n    continue-on-error: true\n"),
        "a third set of groups": good.replace("&& 'b' || 'a' }}", "&& 'b' || github.run_id }}"),
        "a set of its own when the plan fails": good.replace("windows-${{ needs.plan.outputs.slots || 'a' }}-build", "windows-${{ needs.plan.outputs.slots }}-build"),
        "a build outside the sets": good.replace("windows-${{ needs.plan.outputs.slots || 'a' }}-build", "windows-build"),
        "tests outside the sets": good.replace("windows-${{ needs.package.outputs.slots }}-", "windows-"),
        "tests that wait for no turn": good.replace("    concurrency:\n      group: windows-${{ needs.package.outputs.slots }}-${{ matrix.slot }}\n      queue: max\n", ""),
        "tests that are not told the set": good.replace("    outputs:\n      slots: ${{ needs.plan.outputs.slots || 'a' }}\n", ""),
        "a set read to leave something out": good.replace("needs.plan.outputs.package != 'false' }}", "needs.plan.outputs.slots || 'a' }}"),
        "a step that may fail": good.replace("      - run: make\n", "      - run: make\n        continue-on-error: true\n"),
    }.items():
        assert broken != good, f"self-test: {what} changes nothing"
        assert check_windows_plan("windows.yml", broken), f"self-test: {what} passed"
    print("self-test: every mistake with what Windows does not test again is caught")


def self_test_docs_only():
    good = """permissions:
  contents: read
jobs:
  build:
    steps:
      - uses: actions/checkout@0
      - name: Files changed against the base
        id: files
        if: ${{ github.event_name == 'pull_request' }}
        run: python3 -I -B scripts/ci-docs-only.py >> "$GITHUB_OUTPUT"
      - if: ${{ steps.files.outputs.docs-only != 'true' }}
        run: cargo build
      - if: ${{ always() && steps.files.outputs.docs-only != 'true' }}
        run: cat summary
"""
    assert check_docs_only("ci.yml", good) == [], check_docs_only("ci.yml", good)
    read = "steps.files.outputs.docs-only != 'true'"
    bad = {
        "an empty output read as documentation only": good.replace(read, "steps.files.outputs.docs-only == 'false'", 1),
        "the read negated": good.replace("always() && " + read, "always() && !(" + read + ")"),
        "an `||` beside it": good.replace("always() && " + read, "always() && " + read + " || true"),
        "the step on every event": good.replace("        if: ${{ github.event_name == 'pull_request' }}\n", ""),
        "the step on pushes too": good.replace("github.event_name == 'pull_request'", "github.event_name != 'schedule'"),
        "another step's answer": good.replace("steps.files.outputs", "steps.other.outputs", 1),
        "another job's answer": good.replace("steps.files.outputs", "needs.changes.outputs", 1),
        "no step that answers": good.replace("        id: files\n", ""),
        "a constant for an answer": good.replace("python3 -I -B scripts/ci-docs-only.py", "echo docs-only=true"),
        "another script for an answer": good.replace("scripts/ci-docs-only.py", "scripts/other.py"),
        "another question to the script": good.replace("ci-docs-only.py", "ci-docs-only.py --macos"),
    }
    for what, text in bad.items():
        assert check_docs_only("ci.yml", text), f"self-test: {what} was not caught"
    assert check_docs_only("release.yml", "jobs:\n  a:\n    if: ${{ needs.changes.outputs.docs-only != 'true' }}\n"), (
        "self-test: a release reading docs-only was not caught"
    )
    named = {"ci.yml": "jobs:\n  build:\n    name: build + tests (windows-latest)\n    runs-on: windows-latest\n"}
    assert check_required(named, ("build + tests (windows-latest)",)) == []
    for what, text in {
        "a name with an expression": named["ci.yml"].replace("(windows-latest)", "(${{ matrix.os }})"),
        "a renamed job": named["ci.yml"].replace("build + tests", "build and tests"),
        "a job without a name": named["ci.yml"].replace("    name: build + tests (windows-latest)\n", ""),
        "a job that can be skipped": named["ci.yml"].replace("    runs-on:", "    if: ${{ github.event_name == 'push' }}\n    runs-on:"),
        "a job skipped with another": named["ci.yml"].replace("    runs-on:", "    needs: changes\n    runs-on:"),
    }.items():
        assert check_required({"ci.yml": text}, ("build + tests (windows-latest)",)), f"self-test: a required check ({what}) was not caught"
    print("self-test: every mistake of the documentation-only skip is caught")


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
            # The same mistakes, and others, in less usual words.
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
    calls = (
        "  test:\n    needs: on-main\n    uses: ./.github/workflows/windows.yml\n    with:\n      without-caches: true\n"
        "  test-macos:\n    needs: on-main\n    uses: ./.github/workflows/macos.yml\n    with:\n      without-caches: true\n"
    )
    dispatch = "on:\n  workflow_dispatch:\n"
    cached_release = dispatch + cache.replace("jobs:\n", "jobs:\n" + on_main + calls).replace("  a:\n", "  a:\n    needs: test\n")
    assert [p.split(": ", 1)[1] for p in check("release.yml", cached_release)] == ["a cache step in a release"], (
        "self-test: a cache step in release.yml was not caught", check("release.yml", cached_release)
    )
    assert check("macos.yml", cache), "self-test: an ungated cache step in macos.yml was not caught"
    signing = dispatch + """permissions: {}
jobs:
""" + on_main + calls + """  sign:
    needs: [test, test-macos]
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
    release = dispatch + """permissions: {}
jobs:
""" + on_main + """  test:
    needs: on-main
    uses: ./.github/workflows/windows.yml
    permissions:
      contents: read
  test-macos:
    needs: on-main
    uses: ./.github/workflows/macos.yml
    with:
      without-caches: true
  release:
    needs:
      - test
      # A comment in the list.
      - test-macos
    steps:
      - run: echo
  draft:
    needs: [release]
    steps:
      - run: echo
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
    # Every job needs on-main, itself or through what it needs.
    for what, text in {
        "a job that needs nothing": release_ok.replace("  draft:\n    needs: [release]\n", "  draft:\n"),
        "a job that needs only a job that needs nothing": release_ok.replace("      - test-macos\n", "      - other\n") + "  other:\n    steps:\n      - run: echo\n",
        "a call that needs nothing": release_ok.replace("  test-macos:\n    needs: on-main\n", "  test-macos:\n"),
        "needs it cannot read": release_ok.replace("needs: [release]", "needs: ${{ fromJSON('[]') }}"),
        "macos.yml not called": release_ok.replace("./.github/workflows/macos.yml", "./.github/workflows/windows.yml"),
        "another workflow called": release_ok.replace("./.github/workflows/macos.yml", "./.github/workflows/ci.yml"),
        "macos.yml called with caches": release_ok.replace("    with:\n      without-caches: true\n  release:", "  release:"),
    }.items():
        assert check("release.yml", text), f"self-test: {what} was not caught"
    # The layout of release.yml: who holds the secrets, who may write, who
    # waits for whom (docs/release-ci.md, "What check-workflows.py
    # enforces"). Each case below is one mistake in this example.
    pin = "@0123456789abcdef0123456789abcdef01234567"
    layout = (
        """on:
  workflow_dispatch:
    inputs:
      version:
        type: string
permissions:
  contents: read
jobs:
"""
        + on_main
        + calls.replace("  test:", "  windows-test:").replace("  test-macos:", "  macos-test:")
        + f"""  windows-package:
    needs: [on-main, windows-test]
    steps:
      - run: cargo build --release
  windows-attest-built:
    needs: [on-main, windows-package]
    if: ${{{{ needs.on-main.outputs.signs == 'true' }}}}
    permissions:
      id-token: write
      attestations: write
    steps:
      - uses: actions/download-artifact{pin}
      - run: sha256sum -c want
      - uses: actions/attest{pin}
  windows-sign:
    needs: [on-main, windows-package, windows-attest-built]
    if: ${{{{ needs.on-main.outputs.signs == 'true' && needs.on-main.outputs.windows == 'true' }}}}
    environment: release
    permissions:
      contents: read
      attestations: read
    steps:
      - uses: actions/checkout{pin}
        with:
          persist-credentials: false
      - uses: actions/download-artifact{pin}
      - name: Sign
        env:
          KEY: ${{{{ secrets.KEY }}}}
        run: scripts/release-sign-windows.sh --built built
  windows-sign-standin:
    needs: [on-main, windows-package]
    if: ${{{{ needs.on-main.outputs.mode == 'rehearsal' && needs.on-main.outputs.windows == 'true' }}}}
    steps:
      - run: |
          scripts/release-stand-in-keys.sh keys stand-in
          KEY="$(cat keys/ci)" scripts/release-sign-windows.sh --built built --stand-in stand-in
  windows-publish:
    needs: [on-main, windows-sign]
    if: >-
      ${{{{ !cancelled() && needs.on-main.outputs.mode == 'release'
      && (needs.windows-sign.result == 'success' || needs.windows-sign.result == 'skipped') }}}}
    permissions:
      contents: write
    steps:
      - run: scripts/release-publish-windows.sh signed
  macos-package:
    needs: [on-main, macos-test]
    steps:
      - run: cargo build --release
  macos-attach:
    needs: [on-main, macos-package, windows-publish]
    if: ${{{{ needs.on-main.outputs.mode == 'release' && needs.windows-publish.result == 'success' }}}}
    permissions:
      contents: write
    steps:
      - run: scripts/release-attach-macos.sh built
"""
    )
    scripts = {
        "scripts/release-sign-windows.sh": "set -e\n# cargo, in a comment\nssh-keygen -Y sign  # not cargo either\n",
        "scripts/release-publish-windows.sh": 'gh release create "$TAG"\n',
        "scripts/release-attach-macos.sh": 'gh release upload "$TAG" || fail "signed by hand (scripts/sign-macos.sh)"\n',
        "scripts/sign-macos.sh": "codesign Contents/MacOS/x\n",
        "scripts/release-mode.sh": (
            'critical() {\n    case "$1" in\n        .github/workflows/* | scripts/release-* | \\\n'
            "            packaging/macos/build-pkg.sh | packaging/macos/ids.sh | packaging/macos/agent.sh) return 0 ;;\n"
            "    esac\n    return 1\n}\n"
        ),
    }
    assert release_file_patterns(scripts.get) == [
        ".github/workflows/*", "scripts/release-*", "packaging/macos/build-pkg.sh", "packaging/macos/ids.sh", "packaging/macos/agent.sh"
    ], release_file_patterns(scripts.get)
    assert check("release.yml", layout, scripts.get) == [], check("release.yml", layout, scripts.get)
    sign_step = "      - name: Sign\n        env:\n          KEY: ${{ secrets.KEY }}\n"
    sign_job = "    environment: release\n    permissions:\n      contents: read\n      attestations: read\n"
    publish = "    permissions:\n      contents: write\n    steps:\n      - run: scripts/release-publish-windows.sh signed\n"
    for what, (text, read) in {
        "started by a push too": (layout.replace("  workflow_dispatch:\n", "  push:\n  workflow_dispatch:\n", 1), None),
        "started by a push alone": (layout.replace("on:\n  workflow_dispatch:\n    inputs:\n      version:\n        type: string\n", "on: push\n"), None),
        "the top level writes": (layout.replace("permissions:\n  contents: read\njobs:", "permissions:\n  contents: write\njobs:"), None),
        "an environment elsewhere": (layout.replace(publish, "    environment: release\n" + publish), None),
        "an environment in a stand-in": (layout.replace("  windows-sign-standin:\n", "  windows-sign-standin:\n    environment: release\n"), None),
        "an environment by expression": (layout.replace(sign_job, sign_job.replace("release", "${{ inputs.version }}", 1)), None),
        "another environment": (layout.replace(sign_job, sign_job.replace("release", "release-2", 1)), None),
        "an environment as a mapping": (layout.replace(sign_job, sign_job.replace("release", "\n      name: release", 1)), None),
        "a signing job without the signs term": (layout.replace("needs.on-main.outputs.signs == 'true' && needs.on-main.outputs.windows", "needs.on-main.outputs.windows"), None),
        "the signs term with ||": (layout.replace("'true' && needs.on-main.outputs.windows == 'true'", "'true' || needs.on-main.outputs.windows == 'true'"), None),
        "the signs term negated": (layout.replace("needs.on-main.outputs.signs == 'true' && needs.on-main.outputs.windows", "!(needs.on-main.outputs.signs == 'true') && needs.on-main.outputs.windows"), None),
        "a secret elsewhere": (layout.replace("      - run: scripts/release-publish-windows.sh signed\n", "      - env:\n          T: ${{ secrets.KEY }}\n        run: scripts/release-publish-windows.sh signed\n"), None),
        "a secret in a stand-in": (layout.replace('KEY="$(cat keys/ci)"', "KEY=x").replace("  windows-sign-standin:\n", "  windows-sign-standin:\n    env:\n      KEY: ${{ secrets.KEY }}\n"), None),
        "a secret at the top level": (layout.replace("jobs:\n", "env:\n  KEY: ${{ secrets.KEY }}\njobs:\n", 1), None),
        "a secret in the signing job's env": (layout.replace(sign_job, sign_job + "    env:\n      KEY: ${{ secrets.KEY }}\n"), None),
        "a secret given to an action": (layout.replace("        with:\n          persist-credentials: false\n      - uses: actions/download", "        with:\n          persist-credentials: false\n          token: ${{ secrets.KEY }}\n      - uses: actions/download"), None),
        "every secret, as JSON": (layout.replace("${{ secrets.KEY }}", "${{ toJSON(secrets) }}"), None),
        "a secret by index": (layout.replace("${{ secrets.KEY }}", "${{ secrets['KEY'] }}"), None),
        "secrets: inherit": (layout.replace("    uses: ./.github/workflows/windows.yml\n", "    uses: ./.github/workflows/windows.yml\n    secrets: inherit\n"), None),
        "a signing job that uses another action": (layout.replace(sign_step, f"      - uses: actions/setup-node{pin}\n" + sign_step), None),
        "a signing job granted more": (layout.replace(sign_job, sign_job + "      id-token: write\n"), None),
        "a signing job granted to write": (layout.replace(sign_job, sign_job.replace("contents: read", "contents: write")), None),
        "a signing job granted the default": (layout.replace(sign_job, "    environment: release\n"), None),
        "a signing job that builds": (layout.replace("        run: scripts/release-sign-windows.sh --built built\n", "        run: |\n          cargo build -p tsubame-update\n          scripts/release-sign-windows.sh --built built\n"), None),
        "a signing job that runs what it downloaded": (layout.replace("        run: scripts/release-sign-windows.sh --built built\n", "        run: built/tsubame-update.exe verify-release built\n"), None),
        "a signing job's script that builds": (layout, {**scripts, "scripts/release-sign-windows.sh": "set -e\ncargo run -p tsubame-cli\n"}.get),
        "a script the signing job's script runs that builds": (layout, {**scripts, "scripts/release-sign-windows.sh": 'set -e\n"$root/scripts/release-x.sh" a\n', "scripts/release-x.sh": "make all\n"}.get),
        "id-token elsewhere": (layout.replace("  windows-package:\n    needs: [on-main, windows-test]\n", "  windows-package:\n    needs: [on-main, windows-test]\n    permissions:\n      id-token: write\n"), None),
        "an attest job that uses another action": (layout.replace("      - run: sha256sum -c want\n", f"      - uses: actions/setup-python{pin}\n"), None),
        "an attest job that builds": (layout.replace("      - run: sha256sum -c want\n", "      - run: cargo build\n"), None),
        "contents: write elsewhere": (layout.replace("  windows-package:\n    needs: [on-main, windows-test]\n", "  windows-package:\n    needs: [on-main, windows-test]\n    permissions:\n      contents: write\n"), None),
        "publishing outside a release": (layout.replace("!cancelled() && needs.on-main.outputs.mode == 'release'\n      && ", "!cancelled()\n      && "), None),
        "publishing with || at the top": (layout.replace("needs.on-main.outputs.mode == 'release'\n      && (", "needs.on-main.outputs.mode == 'release'\n      || ("), None),
        "publishing in a trial too": (layout.replace("needs.on-main.outputs.mode == 'release'\n", "(needs.on-main.outputs.mode == 'release' || needs.on-main.outputs.mode == 'trial')\n"), None),
        "publishing without a signing job": (layout.replace("  windows-publish:\n    needs: [on-main, windows-sign]\n", "  windows-publish:\n    needs: [on-main, windows-package]\n"), None),
        "a publishing job that builds": (layout.replace("      - run: scripts/release-publish-windows.sh signed\n", "      - run: npm publish\n"), None),
        "a publishing job's script that runs what was built": (layout, {**scripts, "scripts/release-publish-windows.sh": "./signed/tsubame-update.exe\n"}.get),
        "Windows waits for macOS": (layout.replace("  windows-publish:\n    needs: [on-main, windows-sign]\n", "  windows-publish:\n    needs: [on-main, windows-sign, macos-package]\n"), None),
        "Windows waits for macOS through another job": (
            layout.replace("  windows-publish:\n    needs: [on-main, windows-sign]\n", "  windows-publish:\n    needs: [on-main, windows-sign, notes]\n")
            + "  notes:\n    needs: [on-main, macos-test]\n    steps:\n      - run: echo\n",
            None,
        ),
        "a stand-in outside a rehearsal": (layout.replace("needs.on-main.outputs.mode == 'rehearsal' && ", ""), None),
        "a stand-in with ||": (layout.replace("'rehearsal' && needs.on-main", "'rehearsal' || needs.on-main"), None),
        "a stand-in that signs otherwise": (layout.replace('KEY="$(cat keys/ci)" scripts/release-sign-windows.sh', "ssh-keygen -Y sign -f keys/ci"), None),
        # The same mistakes, and others, in less usual words.
        "a quoted job id": (layout.replace("  windows-package:\n    needs: [on-main, windows-test]\n", '  "windows-package":\n    needs: [on-main, windows-test]\n    permissions:\n      contents: write\n'), None),
        "a quoted signing job id, outside the environment": (layout.replace("  windows-sign:\n", "  'windows-sign':\n").replace(sign_job, sign_job.replace("    environment: release\n", "")), None),
        "a job key with an anchor": (layout + "  other: &other\n    permissions:\n      contents: write\n", None),
        "a signing job that runs another program": (layout.replace("        run: scripts/release-sign-windows.sh --built built\n", "        run: python3 -I sign.py\n"), None),
        "a signing job that runs a program by a variable": (layout.replace("        run: scripts/release-sign-windows.sh --built built\n", '        run: |\n          tool=built/tsubame-update\n          "$tool" verify\n'), None),
        "a signing job with command substitution": (layout.replace("        run: scripts/release-sign-windows.sh --built built\n", '        run: echo "$(cargo build)"\n'), None),
        "a signing job with a shell inside": (layout.replace("        run: scripts/release-sign-windows.sh --built built\n", "        run: bash -c 'cargo build'\n"), None),
        "a signing job with a here-document": (layout.replace("        run: scripts/release-sign-windows.sh --built built\n", "        run: |\n          sh <<EOF\n          cargo build\n          EOF\n"), None),
        "an attest job that runs another program": (layout.replace("      - run: sha256sum -c want\n", "      - run: python3 check.py\n"), None),
        "a secret over two lines elsewhere": (layout.replace("      - run: scripts/release-publish-windows.sh signed\n", "      - env:\n          T: ${{\n            secrets.KEY }}\n        run: scripts/release-publish-windows.sh signed\n"), None),
        "a secret over two lines at the top level": (layout.replace("jobs:\n", "env:\n  KEY: ${{\n    secrets.KEY\n  }}\njobs:\n", 1), None),
        "a secret in a condition": (layout.replace("      - run: scripts/release-publish-windows.sh signed\n", "      - if: secrets.KEY != ''\n        run: scripts/release-publish-windows.sh signed\n"), None),
        # The macOS part signs in CI: what its scripts run, also those of
        # packaging/, must be no program of the bundle.
        **{
            f"a signing job's script that {what}": (layout, {**scripts, **files}.get)
            for what, files in {
                "runs the bundle's host by a variable, in a script of packaging/": {
                    "scripts/release-sign-windows.sh": 'set -e\n"$root/packaging/macos/sign-x.sh" app\n',
                    "packaging/macos/sign-x.sh": 'host="$1/Contents/MacOS/tsubame-host"\nbuilt=$("$host" signing | sed -n 1p)\n',
                },
                "runs a program of the bundle by its path": {
                    "scripts/release-sign-windows.sh": '"$app/Contents/MacOS/tsubame-host" signing\n',
                },
                "runs a program by its path, in a script next to another": {
                    "scripts/release-sign-windows.sh": 'packaging/macos/a.sh\n',
                    "packaging/macos/a.sh": '"$here/b.sh" x\n',
                    "packaging/macos/b.sh": 'built/tsubame-host signing\n',
                },
                "sources a script that builds": {
                    "scripts/release-sign-windows.sh": 'packaging/macos/a.sh\n',
                    "packaging/macos/a.sh": '. "$here/env.sh"\n',
                    "packaging/macos/env.sh": 'cargo build --release\n',
                },
                "runs a script this check cannot find": {
                    "scripts/release-sign-windows.sh": '"$macos/sign-bundle.sh" app\n',
                },
                "runs a program by a variable in a function": {
                    "scripts/release-sign-windows.sh": 'check() {\n  if "$1" --version; then echo ok; fi\n}\n',
                },
                # The approval's marker must cover what the approved jobs
                # run.
                "runs a script that is not a release file": {
                    "scripts/release-sign-windows.sh": '"$root/packaging/macos/check.sh" app\n',
                    "packaging/macos/check.sh": 'echo "fine"\n',
                },
                "runs scripts while the release files cannot be read": {
                    "scripts/release-mode.sh": "# critical() is gone\n",
                },
            }.items()
        },
    }.items():
        assert check("release.yml", text, read or scripts.get), f"self-test: {what} was not caught"
    # What only looks like running a program: an array's words, a case's
    # patterns, a message, a here-document's body, the system's programs,
    # build-pkg.sh (which packages, and compiles nothing), a repository
    # script by `$root/` or next to itself.
    lookalikes = {
        **scripts,
        "scripts/release-sign-windows.sh": (
            'files=("$msi" "$sbom")\nfiles+=("$statement")\ncase "$1" in\n  "$wanted") echo yes ;;\n  *) fail "no $host" ;;\nesac\n'
            'echo "the host: $app/Contents/MacOS/tsubame-host"\ncat > x <<EOF\n"$host" signing\nEOF\n'
            '/usr/libexec/PlistBuddy -c "Print :X" "$plist"\nn=$((n + 1))\n"$root/packaging/macos/build-pkg.sh" "$app" out.pkg\n'
            'python3 -I -B "$root/scripts/release-manifest.py" --output m\n'
        ),
        "packaging/macos/build-pkg.sh": '. "$here/ids.sh"\n"$here/agent.sh" plist x\npkgbuild --root r out.pkg\n',
        "packaging/macos/ids.sh": "TSUBAME_PKG_ID=x\n",
        "packaging/macos/agent.sh": 'printf "%s" "$1"\n',
    }
    assert check("release.yml", layout, lookalikes.get) == [], check("release.yml", layout, lookalikes.get)
    over_two_lines = layout.replace("KEY: ${{ secrets.KEY }}", "KEY: ${{\n            secrets.KEY }}")
    assert over_two_lines != layout
    assert check("release.yml", over_two_lines, scripts.get) == [], check("release.yml", over_two_lines, scripts.get)
    for what, text in {
        "a secret by index": gated.replace("          path: x\n", "          path: x\n          key: ${{ secrets['KEY'] }}\n"),
        "a secret over two lines": gated.replace("          path: x\n", "          path: x\n          key: ${{\n            secrets.KEY }}\n"),
        "every secret": gated.replace("          path: x\n", "          path: x\n          key: ${{ toJSON(secrets) }}\n"),
    }.items():
        assert check("windows.yml", text), f"self-test: {what} in windows.yml was not caught"
    for what, text in {
        "the artifact's head_repository in a comment": good.replace(script, f"        uses: actions/download-artifact{pin}\n        with:\n          run-id: ${{{{ inputs.run }}}}\n          # head_repository: checked elsewhere\n"),
        "the run's head_repository in a comment": good.replace(script, '        run: |\n          # head_repository: checked elsewhere\n          gh run download "$RUN"\n'),
    }.items():
        assert check("bad.yml", text), f"self-test: {what} was not caught"
    assert check("windows.yml", cache.replace("    steps:\n", "    environment: release\n    steps:\n")), (
        "self-test: an environment in windows.yml was not caught"
    )
    assert check("macos.yml", gated.replace("          path: x\n", "          path: x\n          key: ${{ secrets.KEY }}\n")), (
        "self-test: a secret in macos.yml was not caught"
    )
    # A call grants what the called workflow asks for, also for a job that is
    # skipped: GitHub does not start the run otherwise.
    caller = """permissions:
  contents: read
jobs:
  test:
    uses: ./.github/workflows/called.yml
    permissions:
      contents: read
      actions: read
"""
    called = """permissions:
  contents: read
jobs:
  build:
    runs-on: x
    steps:
      - uses: actions/checkout@0123456789abcdef0123456789abcdef01234567
        with:
          persist-credentials: false
  by-hand:
    if: ${{ inputs.x != '' }}
    permissions:
      contents: read
      # A comment between the scopes.
      actions: read
"""
    own = "    permissions:\n      contents: read\n      actions: read\n"
    good_calls = {
        "as asked": (caller, called),
        "more than asked": (caller.replace("      contents: read\n      actions", "      contents: write\n      actions"), called),
        "by the caller's top-level permissions": (
            caller.replace(own, "").replace("permissions:\n  contents: read\njobs", "permissions:\n  contents: read\n  actions: read\njobs"),
            called,
        ),
    }
    for what, (a, b) in good_calls.items():
        assert check_calls({"caller.yml": a, "called.yml": b}) == [], (what, check_calls({"caller.yml": a, "called.yml": b}))
    bad_calls = {
        "a skipped job asking for a scope the call does not grant": (caller.replace("      actions: read\n", ""), called),
        "a job asking to write what the call grants to read": (caller, called.replace("      actions: read\n", "      actions: write\n")),
        "top-level permissions asking for more": (caller, called.replace("  contents: read\njobs", "  contents: write\njobs")),
        "the caller's top-level permissions, short": (caller.replace(own, ""), called),
        "read-all asked": (caller, called.replace("    permissions:\n      contents: read\n      # A comment between the scopes.\n      actions: read\n", "    permissions: read-all\n")),
        "a grant this check cannot read": (caller.replace(own, "    permissions: {contents: read, actions: read}\n"), called),
        "a called workflow it cannot find": (caller.replace("called.yml", "missing.yml"), called),
    }
    for what, (a, b) in bad_calls.items():
        assert check_calls({"caller.yml": a, "called.yml": b}), f"self-test: a call ({what}) was not caught"
    print("self-test: every mistake is caught")


def main(arguments):
    if arguments[:1] == ["--self-test"]:
        self_test()
        self_test_docs_only()
        self_test_held_out()
        self_test_windows_plan()
        self_test_runners_and_dispatch()
        self_test_gate()
        self_test_release_mode()
        self_test_package_runners()
        self_test_manifest_job()
        self_test_together()
        self_test_build_caches()
        self_test_parts()
        self_test_marked()
        # What the self-hosted runners test again (macos-gate.yml's).
        subprocess.run([sys.executable, "-I", "-B", "scripts/macos-ci-plan.py", "--self-test"], check=True)
        arguments = arguments[1:]
    workflows = pathlib.Path(".github/workflows")
    paths = [pathlib.Path(a) for a in arguments] or sorted([*workflows.glob("*.yml"), *workflows.glob("*.yaml")])
    if not paths:
        # Run from the wrong directory, or the files renamed: not a pass.
        print("no workflow files found")
        return 1
    problems = []
    files = {path.name: path.read_text(encoding="utf-8") for path in paths}

    def script(path):
        # A repository script a workflow runs, from this clone.
        file = pathlib.Path(path)
        return file.read_text(encoding="utf-8") if file.is_file() else None

    for name, text in files.items():
        problems += check(name, text, script)
        problems += check_runners(name, text)
        problems += check_build_caches(name, text)
        problems += check_parts(name, text)
        problems += check_queues(name, text)
        problems += check_dispatch(name, text)
        problems += check_macos_ci(name, text, script)

    def find(uses):
        # A called workflow not named on the command line, from this clone.
        path = pathlib.Path(uses)
        return path.read_text(encoding="utf-8") if path.is_file() else None

    problems += check_calls(files, find)
    problems += check_package_runner(files, find)
    for name, text in files.items():
        problems += check_docs_only(name, text)
        problems += check_held_out(name, text)
        problems += check_windows_plan(name, text)
    for path in sorted(pathlib.Path("scripts").rglob("*.sh")):
        if names_held_out(path.read_text(encoding="utf-8")):
            problems.append(f"{path}: a script names the held-out half; it is measured by a step of a workflow, where this check sees when")
    problems += check_required(files)
    problems += check_marked(script, lambda folder: pathlib.Path(folder).is_dir())
    for problem in problems:
        print(problem)
    print(f"{len(paths)} workflow(s), {len(problems)} problem(s)")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
