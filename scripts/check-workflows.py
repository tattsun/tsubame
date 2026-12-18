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
  (`head_repository`, outside a comment): a pull request from a fork can
  have a branch named like any of ours;
* in windows.yml and macos.yml, every step that restores or saves a cache
  (an `actions/cache` action, a known caching action, or a `cache:` input)
  is skipped with `without-caches`, by a condition that cannot be true
  without it; release.yml runs both with it, calls no other workflow, has
  no such step of its own, and keeps the signing action from restoring its
  tools from a cache, so that a release is built from nothing a cache
  could have put there;
* release.yml first checks that the commit is on main (a job `on-main`
  with `git merge-base --is-ancestor`, in its script or in the repository
  script it runs), and every other job needs it, itself or through the
  jobs it needs, so that nothing is signed or published from a commit no
  review merged;
* the layout of release.yml (docs/release-ci.md, "What check-workflows.py
  enforces"):
  - it is started by `workflow_dispatch` only, and its top-level
    permissions write nothing;
  - only its jobs `windows-sign` and `macos-sign` name an environment,
    the literal `release`, with an `if:` that has
    `needs.on-main.outputs.signs == 'true'` as an `&&` term and no `||`;
  - a secret appears only in those two jobs, by name (`secrets.NAME`),
    only in a step's `env:` (or SignPath's `api-token:`), and no call
    passes `secrets: inherit`; windows.yml and macos.yml name no
    environment and no secret. Every expression is read whole, also over
    several lines, and so are `if:` conditions;
  - the two signing jobs use no action but checkout, download-artifact,
    upload-artifact and SignPath's, and are granted `contents: read` and
    `attestations: read`, nothing else;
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
* every job's key is one this check reads (plain or quoted, alone on its
  line), so that no job escapes the rules above;
* a job that calls a workflow of this repository (`uses:
  ./.github/workflows/...`) grants its token, scope by scope, at least
  what the called workflow asks for: its top-level `permissions:`, and
  each of its jobs' own (or the top-level ones, for a job without).
  GitHub refuses to start a run in which a called job asks for more than
  its caller grants, even a job whose `if:` would skip it, and checks this
  before any job starts. Pull requests never run release.yml, so before
  this check only a tag showed it: the first tag run of v0.3.0 did not
  start, because windows.yml's `read-dump` job asks for `actions: read`.
  A grant or a request this check cannot read (a flow mapping), and a
  called workflow it cannot find, are refused;
* a pull request that changes only documentation skips nothing on any
  other event, and skips nothing when that cannot be told (docs/ci.md,
  "Pull requests that change only documentation"): the job `changes`
  that tells it runs on pull requests only; its output `docs-only` is
  only ever read as `needs.changes.outputs.docs-only != 'true'`, an `&&`
  term of its expression with no `||` (so an empty output, from a skipped
  or failed `changes`, runs everything); every job that needs `changes`
  says `!cancelled()` or `always()` in its `if:` (otherwise GitHub skips
  it whenever `changes` is skipped: on every push, schedule and release);
  and release.yml does not use it at all;
* every check the ruleset requires of a merge into main (REQUIRED_CHECKS
  below, docs/ci.md) is the `name:` of a job as written, without an
  expression: a job that its `if:` skips reports that name unexpanded
  (`build + tests (${{ matrix.os }})`), and the check the ruleset waits
  for would never be reported;
* a gate, a job that runs scripts/ci-all-passed.py and so stands for the
  jobs it needs in the checks a pull request waits for (windows.yml's
  `frontend`, which the ruleset requires), runs when one of them failed:
  its `if:` has a `!cancelled()` or `always()` term and no `||`, because a
  check that is skipped counts as passed. It hands them to the script as
  `NEEDS: ${{ toJSON(needs) }}`, and needs every job that needs one of
  them, all the way down, so that a part added later cannot escape it. A
  job it lets the script find skipped (`--may-be-skipped <job>`) is one it
  needs and one that runs on pull requests only (`changes`), which every
  other event skips.

Line-based on purpose (no YAML library on every runner): it reads the
files as they are written here, two spaces a level, keys unquoted. What it
cannot read the way it reads the rest, a flow mapping with a key it checks
(`- {uses: ...}`), is refused rather than skipped. `--self-test` runs the
checks on small examples of each mistake first.
"""

import fnmatch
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
SIGNING_JOBS = ("windows-sign", "macos-sign")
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
# release (the first security review's O2). packaging/macos/build-pkg.sh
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

    for number, expression in secret_uses(lines):
        line = lines[number]
        job = owner(number)
        where = f"{name}:{number + 1}"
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
            if granted != (0, {"contents": 1, "attestations": 1}):
                problems.append(f"{where}: `{job}` is granted other than `contents: read` and `attestations: read`")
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
        if job in SIGNING_JOBS or job in PUBLISHING_JOBS or "-attest-" in job:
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


GATE_SCRIPT = "scripts/ci-all-passed.py"
# The script run as a gate (not its self-test).
GATE_RUN = re.compile(re.escape(GATE_SCRIPT) + r"(?!\s+--self-test)")


def runs_on_failure(condition):
    """Whether a job's `if:` lets it run when a job it needs failed: one of
    its `&&` terms is `!cancelled()` or `always()`, and nothing is `||`ed.
    Without either, GitHub adds `success()` to the condition."""
    text = (condition or "").strip()
    if text.startswith("${{") and text.endswith("}}"):
        text = text[3:-2]
    if "||" in text:
        return False
    return any(term.strip() in ("!cancelled()", "always()") for term in text.split("&&"))


def check_gates(name, text):
    """The rules of a gate (the docstring at the top)."""
    lines = text.split("\n")
    found = jobs(lines)
    graph = {job: needs_of(lines, start, end) or [] for job, (start, end) in found.items()}
    problems = []
    for job, (start, end) in found.items():
        if not any(GATE_RUN.search(script) for _, _, script in run_blocks(lines[start:end])):
            continue
        needs = needs_of(lines, start, end)
        if not needs:
            problems.append(f"{name}:{start + 1}: gate `{job}` needs no job (or its `needs:` cannot be read): it stands for nothing")
            continue
        at = key_of_job(lines, start, end, "if")
        if at is None or not runs_on_failure(value(lines[at], "if")):
            problems.append(
                f"{name}:{start + 1}: gate `{job}` is skipped when a job it needs fails, and a skipped check counts as passed:"
                " its `if:` needs a `!cancelled()` or `always()` term, and no `||`"
            )
        if not any(re.match(r"^\s+NEEDS:\s*\$\{\{\s*toJSON\(needs\)\s*\}\}\s*$", line) for line in lines[start:end]):
            problems.append(f"{name}:{start + 1}: gate `{job}` does not hand `NEEDS: ${{{{ toJSON(needs) }}}}` to {GATE_SCRIPT}")
        for script in (script for _, _, script in run_blocks(lines[start:end]) if GATE_RUN.search(script)):
            for skipped in re.findall(r"--may-be-skipped\s+(\S+)", script):
                other = found.get(skipped)
                condition = key_of_job(lines, *other, "if") if other else None
                if skipped not in needs or condition is None or bare(value(lines[condition], "if")) != "github.event_name == 'pull_request'":
                    problems.append(
                        f"{name}:{start + 1}: gate `{job}` lets `{skipped}` be skipped, which is not a job it needs that runs on pull requests only"
                    )
        covered = set(needs)
        changed = True
        while changed:
            changed = False
            for other, theirs in graph.items():
                if other != job and other not in covered and covered & set(theirs):
                    problems.append(
                        f"{name}:{found[other][0] + 1}: job `{other}` needs `{sorted(covered & set(theirs))[0]}`,"
                        f" which gate `{job}` stands for, and the gate does not need it"
                    )
                    covered.add(other)
                    changed = True
    return problems


def self_test_gates():
    gate = """name: x
permissions:
  contents: read
jobs:
  build:
    runs-on: windows-latest
    steps:
      - run: make
  tests:
    needs: build
    runs-on: windows-latest
    steps:
      - run: make test
  gate:
    name: the required check
    needs: [build, tests]
    if: ${{ !cancelled() && inputs.read-dump == '' }}
    runs-on: ubuntu-latest
    steps:
      - name: every part passed
        env:
          NEEDS: ${{ toJSON(needs) }}
        run: python3 -I -B scripts/ci-all-passed.py
"""
    assert check("gate.yml", gate) == [], check("gate.yml", gate)
    assert check_gates("gate.yml", gate) == [], check_gates("gate.yml", gate)
    also = gate.replace("!cancelled() && inputs.read-dump == ''", "always()").replace("needs: [build, tests]", "needs:\n      - build\n      - tests")
    assert check_gates("gate.yml", also) == [], check_gates("gate.yml", also)
    tested = gate.replace("      - run: make\n", "      - run: python3 -I scripts/ci-all-passed.py --self-test\n")
    pull = gate.replace("jobs:\n", "jobs:\n  changes:\n    if: ${{ github.event_name == 'pull_request' }}\n    steps:\n      - run: true\n").replace(
        "needs: [build, tests]", "needs: [changes, build, tests]"
    ).replace("scripts/ci-all-passed.py\n", "scripts/ci-all-passed.py --may-be-skipped changes\n")
    assert check_gates("gate.yml", pull) == [], check_gates("gate.yml", pull)
    assert check_gates("gate.yml", pull.replace("github.event_name == 'pull_request'", "github.event_name != 'schedule'")), (
        "self-test: a gate letting a job be skipped that runs on more than pull requests was not caught"
    )
    assert check_gates("gate.yml", tested) == [], check_gates("gate.yml", tested)
    bad = {
        "skipped when a part fails, without an `if:`": gate.replace("    if: ${{ !cancelled() && inputs.read-dump == '' }}\n", ""),
        "skipped when a part fails, by its `if:`": gate.replace("!cancelled() && ", ""),
        "run when a part fails only sometimes": gate.replace("!cancelled() && inputs.read-dump == ''", "!cancelled() || inputs.read-dump == ''"),
        "a part it does not stand for": gate.replace("needs: [build, tests]", "needs: [build]"),
        "a part added later": gate.replace("  gate:\n", "  more:\n    needs: tests\n    runs-on: windows-latest\n    steps:\n      - run: make more\n  gate:\n"),
        "nothing to stand for": gate.replace("    needs: [build, tests]\n", ""),
        "another context handed over": gate.replace("toJSON(needs)", "toJSON(jobs)"),
        "a part let be skipped": gate.replace("scripts/ci-all-passed.py\n", "scripts/ci-all-passed.py --may-be-skipped tests\n"),
        "a job let be skipped that it does not need": gate.replace("scripts/ci-all-passed.py\n", "scripts/ci-all-passed.py --may-be-skipped other\n"),
    }
    for what, text in bad.items():
        assert check_gates("gate.yml", text), f"self-test: a gate ({what}) was not caught"
    print("self-test: every mistake of a gate is caught")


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


DOCS_ONLY_READ = "needs.changes.outputs.docs-only != 'true'"
# The checks the ruleset `Default Branch` requires of a merge into main
# (docs/ci.md, "Pull requests that change only documentation").
REQUIRED_CHECKS = (
    "fmt, clippy, tests (Linux)",
    "build + tests (windows-latest)",
    "build, install, type through it (Windows)",
    "licenses + advisories (cargo-deny)",
)


def check_required(files, required=REQUIRED_CHECKS):
    """Each required check is some job's `name:` as written."""
    names = set()
    for text in files.values():
        lines = text.splitlines()
        for job, (start, end) in jobs(lines).items():
            at = key_of_job(lines, start, end, "name")
            if at is not None:
                names.add(value(lines[at], "name"))
    return [
        f"required check `{check}` is no job's `name:` as written: a skipped job reports its name unexpanded, and a renamed one reports another"
        for check in required
        if check not in names
    ]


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
        defined = value(line, "docs-only")
        if defined is not None:
            # The output's own definition: only what the script said.
            if not re.fullmatch(r"\$\{\{\s*steps\.[\w-]+\.outputs\.docs-only\s*\}\}", defined):
                problems.append(f"{name}:{number + 1}: `docs-only` is not the output of the step that runs scripts/ci-docs-only.py")
            continue
        for expression in EXPRESSION.findall(line) or [line.split(":", 1)[-1]]:
            terms = [term.strip() for term in expression.split("&&")]
            if "||" in expression or any("docs-only" in term and term != DOCS_ONLY_READ for term in terms):
                problems.append(f"{name}:{number + 1}: `docs-only` read otherwise than as an `&&` term `{DOCS_ONLY_READ}`")
    for job, (start, end) in jobs(lines).items():
        at = key_of_job(lines, start, end, "needs")
        needs = value(lines[at], "needs") if at is not None else ""
        if job == "changes":
            condition = key_of_job(lines, start, end, "if")
            if condition is None or bare(value(lines[condition], "if")) != "github.event_name == 'pull_request'":
                problems.append(f"{name}:{start + 1}: job `changes` runs on more than pull requests")
            if not any("scripts/ci-docs-only.py" in script for first, _, script in run_blocks(lines) if start < first < end):
                problems.append(f"{name}:{start + 1}: job `changes` does not run scripts/ci-docs-only.py")
        listed = at is not None and (
            "changes" in re.split(r"[\s,\[\]'\"]+", needs)
            or any(re.match(r"^\s*-\s+changes\s*(?:#.*)?$", other) for other in lines[at + 1 : scalar_end(lines, at)])
        )
        if listed:
            condition = key_of_job(lines, start, end, "if")
            terms = [term.strip() for term in bare(value(lines[condition], "if")).split("&&")] if condition is not None else []
            if "||" in "".join(terms) or not ({"!cancelled()", "always()"} & set(terms)):
                problems.append(f"{name}:{start + 1}: job `{job}` needs `changes` without `!cancelled()` in its `if:`; it would be skipped on every other event")
    return problems


def self_test_docs_only():
    good = """permissions:
  contents: read
jobs:
  changes:
    if: ${{ github.event_name == 'pull_request' }}
    outputs:
      docs-only: ${{ steps.files.outputs.docs-only }}
    steps:
      - id: files
        run: python3 -I -B scripts/ci-docs-only.py >> "$GITHUB_OUTPUT"
  lint:
    needs: changes
    if: ${{ !cancelled() }}
    env:
      CODE: ${{ needs.changes.outputs.docs-only != 'true' }}
    steps:
      - if: env.CODE == 'true'
        run: cargo test
  build:
    needs: [changes, lint]
    if: ${{ !cancelled() && needs.changes.outputs.docs-only != 'true' }}
    steps:
      - run: cargo build
"""
    assert check_docs_only("ci.yml", good) == [], check_docs_only("ci.yml", good)
    read = "needs.changes.outputs.docs-only != 'true'"
    bad = {
        "an empty output read as documentation only": good.replace(read, "needs.changes.outputs.docs-only == 'false'", 1),
        "the read negated": good.replace("!cancelled() && " + read, "!cancelled() && !(" + read + ")"),
        "an `||` beside it": good.replace("!cancelled() && " + read, "!cancelled() && " + read + " || true"),
        "changes on every event": good.replace("    if: ${{ github.event_name == 'pull_request' }}\n", ""),
        "changes on pushes too": good.replace("github.event_name == 'pull_request'", "github.event_name != 'schedule'"),
        "a job that needs changes without !cancelled()": good.replace("    if: ${{ !cancelled() }}\n", ""),
        "a job that needs changes in a list, without it": good.replace("!cancelled() && " + read, read),
        "a constant for an answer": good.replace("${{ steps.files.outputs.docs-only }}", "${{ 'true' }}"),
        "another script for an answer": good.replace("scripts/ci-docs-only.py", "scripts/other.py"),
        "a block list of needs, without it": good.replace("    needs: [changes, lint]\n    if: ${{ !cancelled() && ", "    needs:\n      - lint\n      - changes\n    if: ${{ "),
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
        # Found by the security review of #157 and #158: each passed before.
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
        # The macOS part signs in CI (TSU-121): what its scripts run, also
        # those of packaging/, must be no program of the bundle.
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
    # A call grants what the called workflow asks for. The first tag run of
    # v0.3.0 did not start: windows.yml's read-dump job, skipped there,
    # asked for `actions: read`, and release.yml granted `contents: read`.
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
        self_test_gates()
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
        problems += check_gates(name, text)

    def find(uses):
        # A called workflow not named on the command line, from this clone.
        path = pathlib.Path(uses)
        return path.read_text(encoding="utf-8") if path.is_file() else None

    problems += check_calls(files, find)
    for name, text in files.items():
        problems += check_docs_only(name, text)
    problems += check_required(files)
    for problem in problems:
        print(problem)
    print(f"{len(paths)} workflow(s), {len(problems)} problem(s)")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
