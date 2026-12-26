#!/usr/bin/env python3
"""What windows.yml still has to test for a commit (docs/ci.md, "What
Windows does not test again").

    python3 -I -B scripts/ci-windows-plan.py --plan
    python3 -I -B scripts/ci-windows-plan.py --self-test

--plan, in a checkout of the commit with fetch-depth 2, prints `<unit>=true`
or `<unit>=false` for $GITHUB_OUTPUT, for each unit of UNITS (jobs that run
or are left out together), and on stderr and in the run's summary why. The
workflow reads an answer as `!= 'false'`: a job runs unless this script said
that it need not.

A unit need not run when

* the event is a pull request that changes none of the unit's inputs against
  its base as it is now (HEAD is GitHub's merge of the two), or
* main tested the same inputs, and passed the last time it did, within
  RECORD_DAYS days. A push to main waits for an older run of main in progress
  on the same inputs. If the last one failed or was cancelled, whatever
  passed before it, the unit runs: a failure stands on every commit of main
  with these inputs until they pass.

A nightly run and one started by hand test everything, and so does a run
that this script cannot decide about (GitHub's API or git failed).

The inputs of a unit are every file of the commit but those its jobs are
known not to read (NOT_INPUTS and the unit's own list): a file this script
does not know counts. The runner's image is no file: RECORD_DAYS and the
nightly run are for its changes.

What says that a unit passed is GitHub's own record of this workflow's runs
on main: the unit's jobs succeeded in it. No pull request's run counts, of a
fork or of this repository. The API says which commit a run is of, and the
inputs are computed here, from that commit. Nothing is read that a run
wrote: no cache, no artifact.

Environment of --plan: GITHUB_EVENT_NAME, GITHUB_REPOSITORY, GITHUB_RUN_ID,
GITHUB_SERVER_URL, GITHUB_STEP_SUMMARY, GH_TOKEN (`actions: read`).
"""

import datetime
import fnmatch
import hashlib
import json
import os
import re
import subprocess
import sys
import tempfile
import time
import urllib.request

# What no job of windows.yml with a unit reads. Each line is a promise; the
# self-test holds the scripts' to what the workflow and its scripts name.
NOT_INPUTS = (
    # Documentation and the site (but see NAMED).
    r"[^/]+\.md|docs/.+|site/.+|packaging/release-notes/.+"
    # What only macOS builds or runs (a test on every system reads ids.sh).
    r"|packaging/macos/(?!ids\.sh$).+|scripts/macos-ci/.+|scripts/(?:macos-gate|sign-macos|release-[a-z-]*macos[a-z-]*|release-stand-in-apple)\.sh"
    r"|scripts/check-macho-imports\.py"
    # The other workflows. A step reads the oldest version a release updates
    # from in release.yml.
    r"|\.github/(?!workflows/(?:windows|release)\.yml$).+"
    # The fuzz targets, a workspace of their own, but not the seeds, which
    # the crates' tests read.
    r"|fuzz/(?!seeds/).+"
    r"|deny\.toml|\.gitignore"
    # Scripts of the other checks, of the plan, and generators.
    r"|scripts/(?:check-com-vtables|check-links|check-workflows|ci-build-cache|ci-docs-only|ci-measured"
    r"|ci-ask-together-test|ci-download-test|ci-macos-manifest-test|ci-thresholds|ci-windows-plan|contention-summary|gen-cp932-table|macos-ci-plan|make-icon|release-sbom)\.py"
    r"|scripts/(?:ci-cargo-deny|ci-measure)\.sh"
)
# These go into the package: that they are there counts, their text does not.
NAMED = {"docs/windows-testing.md", "docs/windows-frontend.md"}

# What none but the package's jobs read, and what none but the tests of the
# signing and the release scripts do.
PACKAGING = (
    r"packaging/windows/(?!setup/|icon/|hardening\.rs$).+"
    r"|scripts/(?:build-installer|ci-installer-checks|ci-installer-failures|read-dump|release-verify-authenticode)\.ps1"
    r"|scripts/(?:ci-side-by-side|fetch-data)\.sh|scripts/key-timing\.py"
)
SIGNING = (
    r"scripts/(?:release-[a-z-]+|sign-[a-z-]+|ci-owner-signing)\.sh|scripts/ci-gh-stand-in\.py"
    r"|packaging/update/.+|packaging/github-known-hosts|packaging/windows/signpath\.xml"
)

# The one file of a crate's tests that a crate's source names, for its own
# tests: it counts wherever the source does.
NAMED_TEST = r"common/sealing\.rs$"

# Each unit: what else its jobs do not read, and its jobs, all of which
# succeed when it passed. The first is the one the plan leaves out; the
# others need it.
UNITS = {
    # The package, the installer and everything typed through them. Built
    # without the crates' tests (one step takes the test dictionary) and the
    # macOS programs (their manifests are the workspace's). Every .ps1
    # counts: a step parses them all.
    "package": (
        rf"crates/[^/]+/tests/(?!fixtures/|{NAMED_TEST}).+"
        r"|crates/tsubame-(?:imk|settings-macos|update-macos)/(?!Cargo\.toml$).+"
        r"|scripts/ci-test\.py|" + SIGNING,
        (
            "build the package (Windows)",
            "type through it: ordinary programs, settings (Windows)",
            "failed installations, type through it: elevated, sandboxed, strict (Windows)",
            "type through it: elevated 32-bit programs, the model (Windows)",
            "uninstalling, the installer (Windows)",
            "type through what the installer installed (Windows)",
        ),
    ),
    # Every test of the workspace, and the scripts a maintainer signs with.
    "code": (
        PACKAGING + r"|scripts/(?:download|fetch-llama|fetch-model)\.sh|scripts/check-pe-imports\.py",
        ("build + tests (windows-latest)",),
    ),
    # The neural crates' tests with the model runtime, and the command-line
    # tool and the host built with it.
    "neural": (
        r"crates/tsubame-(?:tsf|look|settings|update|imk|settings-macos|update-macos)/(?!Cargo\.toml$).+"
        rf"|crates/tsubame-(?:frontend|host|ipc)/tests/(?!{NAMED_TEST}).+"
        r"|packaging/windows/setup/(?!Cargo\.toml$).+|(?:[^/]+/)*[^/]+\.ps1"
        r"|\.github/workflows/release\.yml"
        r"|scripts/ci-test\.py|scripts/release-manifest\.py|" + PACKAGING + "|" + SIGNING,
        ("neural lane (windows-latest)",),
    ),
}

# A pass this old no longer counts: the runners' images change too. The
# nightly run tests everything and is the next pass; two days outlast one
# night that GitHub left out.
RECORD_DAYS = 2
# How long a push to main waits for a run in progress, and how often it looks.
WAIT_MINUTES = 60
LOOK_SECONDS = 60
# How many runs are looked at, pull requests' included, and how many commits
# are fetched at a time.
RUNS = 300
BATCH = 25

WORKFLOW = "windows.yml"
# Its job that runs this script.
PLAN = "what Windows has left to test"
BRANCH = "main"
RECORDS = ("push", "schedule", "workflow_dispatch")


def say(text):
    print(text, file=sys.stderr, flush=True)


def git(*arguments, folder=None):
    return subprocess.run(["git", *arguments], cwd=folder, capture_output=True, text=True, check=True).stdout


def inputs(listing, unit):
    """The unit's inputs in the output of `git ls-tree -r`, a line each."""
    left_out = re.compile(f"^(?:{NOT_INPUTS}|{UNITS[unit][0]})$")
    found = []
    for line in listing.splitlines():
        path = line.split("\t", 1)[1]
        if path in NAMED:
            found.append(path)
        elif not left_out.match(path):
            found.append(line)
    return found


def fingerprints(listing):
    """{unit: the hash of its inputs}"""
    return {unit: hashlib.sha256("\n".join(inputs(listing, unit)).encode()).hexdigest() for unit in UNITS}


def unaffected(base, head):
    """{unit: why} for the units none of whose inputs differ between the two
    listings; says what changed for the others."""
    found = {}
    for unit in UNITS:
        changed = sorted({line.split("\t")[-1] for line in set(inputs(base, unit)) ^ set(inputs(head, unit))})
        if changed:
            say(f"{unit}: {len(changed)} input(s) changed: {', '.join(changed[:10])}{', ...' if len(changed) > 10 else ''}")
        else:
            found[unit] = "the pull request changes nothing it is made of or tested with"
    return found


class Commits:
    """The fingerprints of commits, from their trees alone, in a repository
    of its own (no file is fetched, and the checkout stays as it is). A
    commit that cannot be read is an error, and then everything runs: what
    main last said of these contents may be its run."""

    def __init__(self, url, folder):
        self.url, self.folder, self.known = url, folder, {}
        git("init", "-q", "--bare", folder)

    def fetch(self, commits):
        left = sorted(set(commits) - set(self.known))
        if left:
            git("fetch", "-q", "--no-tags", "--depth=1", "--filter=blob:none", self.url, *left, folder=self.folder)
            self.known.update({commit: fingerprints(git("ls-tree", "-r", commit, folder=self.folder)) for commit in left})

    def __getitem__(self, commit):
        return self.known[commit]


def is_record(run, repository):
    """Whether it is a run of this repository's main. (A fork's branch can
    be called main too: its runs here are a pull request's.)"""
    return run["event"] in RECORDS and run["head_branch"] == BRANCH and (run["head_repository"] or {}).get("full_name") == repository


def result(unit, run, jobs):
    """What a run with these jobs says of the unit: 'passed', 'failed',
    'running', or None if it left the unit out."""
    results = {name: {job["conclusion"] if job["status"] == "completed" else None for job in jobs if job["name"] == name} for name in UNITS[unit][1]}
    every = set().union(*results.values())
    if results[UNITS[unit][1][0]] == {"skipped"} and every == {"skipped"} and run["conclusion"] != "cancelled":
        return None  # (a matrix that is skipped does not report its jobs' names)
    if every == {"success"} and all(results.values()):
        return "passed"
    if run["status"] == "completed" or every - {"success", None}:
        return "failed"
    return "running"


def has_decided(jobs):
    """Whether the plan of a run with these jobs has ended."""
    return any(job["name"] == PLAN and job["status"] == "completed" for job in jobs)


def look(want, runs, commits, repository, jobs_of, own_run):
    """{unit: (what the last run of main that tested it says, that run)} for
    the units of `want` ({unit: hash of its inputs}) whose inputs a run of
    `runs` had. Of the runs in progress only those count whose own plan has
    ended: they wait for no other run. The plans of the pushes to main take
    turns, so one that has not ended comes after the one that asks, and will
    wait for it, whichever was pushed first."""
    found = {}
    runs = sorted((run for run in runs if run["id"] != own_run and is_record(run, repository)), key=lambda run: (run["run_started_at"], run["id"]), reverse=True)
    for start in range(0, len(runs), BATCH):
        some = runs[start : start + BATCH]
        commits.fetch([run["head_sha"] for run in some])
        for run in some:
            prints = commits[run["head_sha"]]
            for unit in [unit for unit in want if unit not in found and prints[unit] == want[unit]]:
                jobs = jobs_of(run)
                says = result(unit, run, jobs)
                if says and (says != "running" or has_decided(jobs)):
                    found[unit] = (says, run)
        if set(found) == set(want):
            break
    return found


def api(path):
    request = urllib.request.Request(
        f"https://api.github.com/repos/{os.environ['GITHUB_REPOSITORY']}/{path}",
        headers={"Authorization": f"Bearer {os.environ['GH_TOKEN']}", "Accept": "application/vnd.github+json", "X-GitHub-Api-Version": "2022-11-28"},
    )
    with urllib.request.urlopen(request, timeout=30) as answer:
        return json.load(answer)


def recent_runs():
    """This workflow's runs of the last RECORD_DAYS days. They are asked for
    without a filter, and told apart here."""
    since = (datetime.datetime.now(datetime.timezone.utc) - datetime.timedelta(days=RECORD_DAYS)).strftime("%Y-%m-%dT%H:%M:%SZ")
    found = []
    for page in range(1, RUNS // 100 + 1):
        some = api(f"actions/workflows/{WORKFLOW}/runs?per_page=100&page={page}")["workflow_runs"]
        found += some
        if len(some) < 100 or some[-1]["created_at"] < since:
            break
    return [run for run in found if run["run_started_at"] >= since]


class Jobs:
    """The jobs of runs. Those of a run that has ended are asked for once:
    GitHub allows a repository's workflows 1,000 requests an hour in all."""

    def __init__(self, ask=api):
        self.ask, self.known = ask, {}

    def __call__(self, run):
        attempt = (run["id"], run["run_attempt"])
        if attempt in self.known:
            return self.known[attempt]
        jobs = self.ask(f"actions/runs/{run['id']}/jobs?filter=latest&per_page=100")["jobs"]
        if run["status"] == "completed":
            self.known[attempt] = jobs
        return jobs


def decide(event):
    """{unit: why it need not run}"""
    if event not in ("pull_request", "push"):
        say(f"{event}: everything")
        return {}
    head = git("ls-tree", "-r", "HEAD")
    found = {}
    if event == "pull_request":
        if len(git("rev-list", "--parents", "-n", "1", "HEAD").split()) != 3:
            say("HEAD is not the merge of a pull request into its base: everything")
            return {}
        found = unaffected(git("ls-tree", "-r", "HEAD^1"), head)
    want = {unit: value for unit, value in fingerprints(head).items() if unit not in found}
    repository, own_run = os.environ["GITHUB_REPOSITORY"], int(os.environ["GITHUB_RUN_ID"])
    until = time.monotonic() + WAIT_MINUTES * 60
    with tempfile.TemporaryDirectory() as folder:
        jobs_of = Jobs()
        commits = Commits(f"{os.environ.get('GITHUB_SERVER_URL', 'https://github.com')}/{repository}", folder)
        while want:
            last = look(want, recent_runs(), commits, repository, jobs_of, own_run)
            for unit, (says, run) in last.items():
                if says == "passed":
                    found[unit] = f"it passed with the same contents in {run['html_url']}"
                    del want[unit]
                elif says == "failed":
                    say(f"{unit}: did not pass the last time main had these contents, in {run['html_url']}")
                    del want[unit]
            running = {unit: run["html_url"] for unit, (says, run) in last.items() if says == "running"}
            if event != "push" or not running:
                break
            if time.monotonic() > until:
                say(f"waited {WAIT_MINUTES} minutes: main tests the rest itself")
                break
            say("; ".join(f"{unit}: waiting for {url}" for unit, url in running.items()))
            time.sleep(LOOK_SECONDS)
    return found


def answer():
    """What decide() says; nothing is left out if it failed."""
    try:
        return decide(os.environ["GITHUB_EVENT_NAME"])
    except Exception as error:  # noqa: BLE001 -- whatever it is, everything runs
        say(f"::warning::everything runs, because the plan failed: {type(error).__name__}: {error} {getattr(error, 'stderr', '') or ''}")
        return {}


def plan():
    found = answer()
    lines = []
    for unit in UNITS:
        print(f"{unit}={'false' if unit in found else 'true'}")
        lines.append(f"* `{unit}`: " + (f"not tested again, {found[unit]}" if unit in found else "tested in this run"))
        say(lines[-1])
    if os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as summary:
            summary.write("### What Windows tests for this commit\n" + "\n".join(lines) + "\n")


def self_test_inputs():
    line = "100644 blob {0}\t{1}".format
    base = [line("a", "Cargo.lock"), line("b", "README.md"), line("c", "docs/windows-testing.md"), line("d", "crates/x/README.md")]
    same = [line("a", "Cargo.lock"), line("e", "README.md"), line("f", "docs/windows-testing.md"), line("d", "crates/x/README.md"), line("0", "docs/new.md")]
    assert fingerprints("\n".join(base)) == fingerprints("\n".join(same)), "self-test: documentation counted"
    assert fingerprints("\n".join(base)) != fingerprints("\n".join(base[:2] + base[3:])), "self-test: a page of the package that is gone did not count"
    assert set(unaffected("\n".join(base), "\n".join(same))) == set(UNITS) and not unaffected("\n".join(base), "\n".join(base[1:]))

    def counts(path, unit="package"):
        return bool(inputs(line("a", path), unit))

    for path in [
        "Cargo.lock", "Cargo.toml", "rust-toolchain.toml", ".cargo/config.toml", ".gitattributes", "LICENSE-MIT", "THIRD_PARTY_NOTICES",
        "crates/tsubame-core/src/lib.rs", "crates/tsubame-tsf/src/lib.rs", "crates/tsubame-infer/README.md", "crates/tsubame-infer/llama.cpp.lock",
        "crates/tsubame-imk/Cargo.toml", "crates/tsubame-neural/models.lock", "packaging/windows/install.ps1", "packaging/windows/installer/tsubame.wxs",
        "packaging/windows/README.txt", "packaging/windows/setup/src/lib.rs", "scripts/fetch-data.sh", "scripts/ci-installer-checks.ps1",
        "scripts/release-manifest.py", "scripts/ci-side-by-side.sh", "scripts/something-new.py", "scripts/sign-ci-key.ps1",
        ".github/workflows/windows.yml", ".github/workflows/release.yml", "a-new-folder/file",
    ]:
        assert counts(path), f"self-test: {path} did not count"
    for path in [
        "README.md", "docs/ci.md", "docs/sub/picture.png", "site/index.html", "packaging/macos/ci-typing.sh", "scripts/macos-ci/lib.sh",
        "scripts/macos-gate.sh", "scripts/release-sign-macos.sh", ".github/workflows/checks.yml", ".github/workflows/macos.yml", "fuzz/Cargo.lock",
        "deny.toml", "scripts/check-links.py", "crates/tsubame-core/tests/end_to_end.rs", "crates/tsubame-imk/src/menu.rs",
    ]:
        assert not counts(path), f"self-test: {path} counted"


def named_paths(path, text):
    """The files and folders of the repository a Rust source names."""
    folder, crate = os.path.dirname(path), re.match(r"(?:crates/[^/]+|packaging/windows/setup)(?=/)", path)
    found = re.findall(r"include(?:_str|_bytes)?!\(\s*\"([^\"]+)\"|#\[path = \"([^\"]+)\"\]", text)
    names = [os.path.normpath(os.path.join(folder, one or other)) for one, other in found]
    if crate:
        names += [os.path.normpath(os.path.join(crate[0], name)) for name in re.findall(r"\.join\(\s*\"(\.\./[^\"]+)\"", text)]
    return names


def crates_of(text, manifests):
    """The folders of the crates a job builds or tests, and of those they
    depend on."""
    wanted = set(manifests) if "--workspace" in text else set(re.findall(r"-p (tsubame-[a-z-]+)", text))
    left = list(wanted)
    while left:
        for name in re.findall(r"(?m)^(tsubame-[a-z-]+)(?:\.workspace)? *=", manifests[left.pop()][1]):
            if name in manifests and name not in wanted:
                wanted.add(name)
                left.append(name)
    return {manifests[name][0] for name in wanted}


def self_test_promises():
    """What is left out is named by nothing that counts."""
    files = git("ls-files").splitlines()
    listing = "\n".join(f"100644 blob a\t{path}" for path in files)

    def read(path):
        with open(path, encoding="utf-8") as file:
            return file.read()

    manifests = {}
    for path in files:
        if path.endswith("/Cargo.toml") and not path.startswith("fuzz/"):
            text = read(path)
            manifests[re.search(r'(?m)^name = "([^"]+)"', text)[1]] = (os.path.dirname(path), text)
    blocks = re.split(r"(?m)^  ([a-z][a-z-]*):$", read(f".github/workflows/{WORKFLOW}").split("\njobs:\n", 1)[1])
    jobs = dict(zip(blocks[1::2], blocks[2::2]))
    # A job belongs to the unit its `if:` asks about, or to that of the job
    # it needs; the plan and two others to none.
    asks = {job: re.search(r"needs\.plan\.outputs\.([a-z]+) != 'false'", text) for job, text in jobs.items()}
    unit_of = {job: found[1] for job, found in asks.items() if found}
    for job, text in jobs.items():
        needs = re.search(r"(?m)^    needs: ([a-z-]+)$", text)
        if job not in unit_of and needs and needs[1] in unit_of:
            unit_of[job] = unit_of[needs[1]]
    assert set(unit_of.values()) == set(UNITS), f"self-test: the units windows.yml asks about are {sorted(set(unit_of.values()))}"
    assert f"    name: {PLAN}\n" in jobs["plan"], f"self-test: `plan` is not called {PLAN}"
    assert set(jobs) - set(unit_of) == {"plan", "com-declarations", "read-dump"}, f"self-test: jobs of no unit: {sorted(set(jobs) - set(unit_of))}"

    for unit in UNITS:
        names = []
        for job in (job for job in jobs if unit_of.get(job) == unit):
            name = re.search(r"(?m)^    name: (.+)$", jobs[job])[1]
            titles = re.findall(r'(?m)^            title: "(.+)"$', jobs[job]) if "${{ matrix.title }}" in name else [""]
            names += [name.replace("${{ matrix.title }}", title) for title in titles]
        assert names == list(UNITS[unit][1]), f"self-test: the jobs of `{unit}` in windows.yml are {names}"
        promise = f"which scripts/ci-windows-plan.py does not count for `{unit}`"
        counted = {line.split("\t")[-1] for line in inputs(listing, unit)}
        left_out = [path for path in files if path not in counted]
        scripts = [path for path in files if path.startswith("scripts/") or path.endswith((".ps1", ".sh"))]
        assert len(scripts) > 50 and len(left_out) > 50 and len(counted) > 100, "self-test: the files were not told apart"
        # What the jobs run, and what that runs, a comment aside. (The
        # Python scripts among them open what they are given, and their
        # texts name more than that.)
        texts = [(f"windows.yml, job {job}", text) for job, text in jobs.items() if unit_of.get(job) == unit]
        run = set()
        while texts:
            where, text = texts.pop()
            for number, code in enumerate(text.splitlines(), 1):
                if code.lstrip().startswith("#"):
                    continue
                for script in scripts:
                    if script not in run and re.search(rf"(?<![\w-]){re.escape(os.path.basename(script))}(?!\w)", code):
                        assert script in counted, f"{where}:{number}: names {script}, {promise}"
                        run.add(script)
                        texts.append((script, "" if script.endswith(".py") else read(script)))
                for name in re.findall(r"(?:crates|packaging|fuzz)/[\w./*-]*\w", code.replace("\\", "/")):
                    missing = [path for path in left_out if fnmatch.fnmatchcase(path, name) or path.startswith(f"{name}/")]
                    assert not missing, f"{where}:{number}: names {name}, and so {missing[0]}, {promise}"
        assert run, f"self-test: no script that the jobs of `{unit}` run was found"
        # The sources of the crates the jobs build, and the files those name.
        built = set().union(*(crates_of(text, manifests) for job, text in jobs.items() if unit_of.get(job) == unit))
        assert len(built) > 3, "self-test: the crates were not found"
        for path in left_out:
            crate = next((folder for folder in built if path.startswith(f"{folder}/")), None)
            assert crate is None or path.startswith(f"{crate}/tests/") or crate.endswith("-macos"), f"{path} is of a crate that is built, {promise}"
        checked = 0
        for path in (path for path in counted if path.endswith(".rs")):
            for name in named_paths(path, read(path)):
                checked += 1
                missing = [other for other in left_out if other == name or other.startswith(f"{name}/")]
                assert not missing, f"{path}: names {missing[0]}, {promise}"
        assert checked > 10, "self-test: the files the sources name were not found"


def self_test_records():
    here, unit = "o/r", "package"
    build, *parts = UNITS[unit][1]
    assert len(parts) == 5
    # The contents of commits. `m` is the commit asked about, `n` another
    # with its contents.
    known = {"m": "1", "n": "1", "c": "2"}

    class Known(dict):
        def fetch(self, commits):
            assert len(commits) <= BATCH

    commits = Known((name, dict.fromkeys(UNITS, value)) for name, value in known.items())

    def job(name, conclusion):
        return {"name": name, "status": "completed" if conclusion else "in_progress", "conclusion": conclusion}

    def tested(*conclusions):
        """A build that passed, and its parts: as said, the rest passed."""
        return [job(PLAN, "success"), job(build, "success"), *(job(part, how) for part, how in zip(parts, [*conclusions, *["success"] * 5]))]

    passed = [*tested(), job("another", "failure")]
    failed = tested("failure")
    going = tested("success", None)
    nothing = [job(build, "skipped"), job("${{ matrix.title }} (Windows)", "skipped"), job("another", "success")]
    now = {"status": "in_progress", "conclusion": None}

    def run(at, commit, jobs, **other):
        return {
            "id": at, "run_started_at": f"2026-01-01T00:{at:02}:00Z", "status": "completed", "conclusion": "success", "head_sha": commit,
            "event": "push", "head_branch": "main", "head_repository": {"full_name": here}, "jobs": jobs, **other,
        }

    def looked(*runs, own=50):
        says, one = look({unit: "1"}, list(runs), commits, here, lambda run: run["jobs"], own).get(unit, (None, None))
        return says and (says, one["id"])

    for what, got, expected in [
        ("a pass", looked(run(1, "n", passed)), ("passed", 1)),
        ("a nightly run's pass", looked(run(1, "n", passed, event="schedule")), ("passed", 1)),
        ("a pass behind a run of other contents", looked(run(2, "c", failed), run(1, "n", passed)), ("passed", 1)),
        ("a pass behind many runs", looked(*(run(at, "c", passed) for at in range(2, 49)), run(1, "n", passed)), ("passed", 1)),
        ("a pass behind runs that left the unit out", looked(run(3, "m", nothing), run(2, "n", nothing), run(1, "n", passed)), ("passed", 1)),
        ("a pass after a failure", looked(run(2, "n", passed), run(1, "n", failed)), ("passed", 2)),
        ("a failure after a pass", looked(run(2, "n", failed, conclusion="failure"), run(1, "n", passed)), ("failed", 2)),
        ("the same in another order", looked(run(1, "n", passed), run(2, "n", failed, conclusion="failure")), ("failed", 2)),
        ("a failure behind a run that left the unit out", looked(run(3, "m", nothing), run(2, "n", failed), run(1, "n", passed)), ("failed", 2)),
        ("an old run that failed when it was run again", looked(run(2, "n", passed), run(1, "n", failed, run_started_at="2026-01-01T00:03:00Z")), ("failed", 1)),
        ("a cancelled run after a pass", looked(run(2, "n", tested("success", "cancelled")), run(1, "n", passed)), ("failed", 2)),
        ("a run cancelled before it tested", looked(run(2, "n", nothing, conclusion="cancelled"), run(1, "n", passed)), ("failed", 2)),
        ("a failed build", looked(run(1, "n", [job(build, "failure"), job("${{ matrix.title }} (Windows)", "skipped")])), ("failed", 1)),
        ("a failed build whose tests passed", looked(run(1, "n", [job(build, "failure"), *tested()[2:]])), ("failed", 1)),
        ("a build that passed without its tests", looked(run(1, "n", [job(build, "success"), job("${{ matrix.title }} (Windows)", "skipped")])), ("failed", 1)),
        ("a build alone", looked(run(1, "n", [job(build, "success")])), ("failed", 1)),
        ("a run without one of the parts", looked(run(1, "n", tested()[:-1])), ("failed", 1)),
        ("a last part that failed", looked(run(1, "n", tested(*["success"] * 4, "failure"))), ("failed", 1)),
        ("a run without jobs", looked(run(1, "n", [])), ("failed", 1)),
        ("a job of the name that passed beside one that failed", looked(run(1, "n", [*passed, job(parts[0], "failure")])), ("failed", 1)),
        ("a run in progress", looked(run(1, "n", going, **now)), ("running", 1)),
        ("a run in progress whose plan did not succeed", looked(run(1, "n", [job(PLAN, "failure"), *going[1:]], **now)), ("running", 1)),
        ("a run in progress that has decided and has no other jobs yet", looked(run(1, "n", going[:1], **now)), ("running", 1)),
        ("a run in progress that waits for the one that asks to decide", looked(run(1, "n", [job(PLAN, None)], **now)), None),
        ("a run in progress without jobs yet", looked(run(1, "n", [], **now)), None),
        ("a run in progress without jobs yet after a pass", looked(run(2, "n", [], **now), run(1, "n", passed)), ("passed", 1)),
        ("a run in progress after a pass", looked(run(2, "n", going, **now), run(1, "n", passed)), ("running", 2)),
        ("what passed in a run in progress", looked(run(1, "n", passed, **now)), ("passed", 1)),
        ("what failed in a run in progress", looked(run(1, "n", failed, **now)), ("failed", 1)),
        ("a newer run in progress that decided first", looked(run(51, "n", going, **now)), ("running", 51)),
        ("a newer run in progress that waits for the one that asks to decide", looked(run(51, "n", [job(PLAN, None)], **now)), None),
        ("such a one before a pass", looked(run(51, "n", [job(PLAN, None)], **now), run(1, "n", passed)), ("passed", 1)),
        ("the run that asks", looked(run(50, "m", passed, **now)), None),
        ("a run of other contents", looked(run(1, "c", passed)), None),
        ("a pull request's run", looked(run(1, "n", passed, event="pull_request", head_branch="topic")), None),
        ("a pull request's run from a branch called main", looked(run(1, "n", passed, event="pull_request")), None),
        ("a fork's pull request from its main", looked(run(1, "n", passed, event="pull_request", head_repository={"full_name": "fork/r"})), None),
        ("a pull request's run with the base's rights", looked(run(1, "n", passed, event="pull_request_target")), None),
        ("a run by hand on another branch", looked(run(1, "n", passed, event="workflow_dispatch", head_branch="topic")), None),
        ("a run of a repository that is gone", looked(run(1, "n", passed, head_repository=None)), None),
        ("a pull request's pass after a failure of main", looked(run(2, "n", passed, event="pull_request"), run(1, "n", failed)), ("failed", 1)),
    ]:
        assert got == expected, f"self-test: {what}: {got}, not {expected}"
    with tempfile.TemporaryDirectory() as folder:
        unread = Commits(folder, folder)
        try:
            unread.fetch(["0" * 40])
        except subprocess.CalledProcessError:
            pass
        else:
            raise AssertionError("self-test: a commit that is not there was read")
    asked = []
    jobs_of = Jobs(lambda path: asked.append(path) or {"jobs": passed})
    for status, times in (("in_progress", 2), ("completed", 1)):
        asked.clear()
        assert [jobs_of({"id": 1, "run_attempt": 1, "status": status}) for _ in range(2)] == [passed, passed] and len(asked) == times, f"self-test: a run {status} was asked about {len(asked)} times"


def self_test_turns():
    """Pushes to main whose runs overlap, over hours of a clock of its own:
    decide() as it is, for each run in the order the plans get their turn,
    against what the runs before it have done by then. The jobs take their
    turns in the two sets of groups, by the run's number, as in
    windows.yml."""
    names = ("say", "git", "recent_runs", "Commits", "Jobs", "time")
    kept, kept_environment = {name: globals()[name] for name in names}, dict(os.environ)
    here = "o/r"
    unit_groups = {"package": ("build", "1", "2", "3", "4", "5"), "code": ("2",), "neural": ("4",)}

    class World:
        def __init__(self, pushes):
            self.now, self.free, self.runs = 0, {}, []
            for at, (second, number, contents, passes) in enumerate(pushes, 1):
                self.runs.append({"id": at, "number": number, "at": second, "contents": contents, "passes": passes, "jobs": None, "tested": None})

        def monotonic(self):
            return self.now

        def sleep(self, seconds):
            self.now += seconds

        def jobs(self, run):
            run = self.runs[run["id"] - 1]
            if run["jobs"] is None:
                return [{"name": PLAN, "status": "queued", "conclusion": None}]
            return [
                {"name": name, "status": "completed" if end <= self.now else "in_progress" if start <= self.now else "queued", "conclusion": how if end <= self.now else None}
                for name, start, end, how in run["jobs"]
            ]

        def recent(self):
            some = []
            for run in self.runs:
                if run["at"] <= self.now:
                    done = run["jobs"] is not None and all(job["status"] == "completed" for job in self.jobs(run))
                    some.append({
                        "id": run["id"], "run_attempt": 1, "run_started_at": f"{run['at']:06}", "status": "completed" if done else "in_progress",
                        "conclusion": ("success" if run["passes"] else "failure") if done else None, "head_sha": run["contents"], "event": "push",
                        "head_branch": BRANCH, "head_repository": {"full_name": here}, "html_url": f"run {run['id']}",
                    })
            return some

        def turn(self, run, group, ready, seconds):
            group = (run["number"] % 2, group)
            start = max(ready, self.free.get(group, 0))
            self.free[group] = start + seconds
            return start, start + seconds

        def play(self, order=None):
            """Every run decides, in this order, and does what it decided."""
            for run in [self.runs[at - 1] for at in order or range(1, len(self.runs) + 1)]:
                self.now = max(self.now, run["at"])
                os.environ.update(GITHUB_RUN_ID=str(run["id"]))
                self.asks = run
                left_out = decide("push")
                run["decided"], run["tested"], run["jobs"] = self.now, set(UNITS) - set(left_out), [(PLAN, run["at"], self.now, "success")]
                for unit, (first, *rest) in unit_groups.items():
                    names = UNITS[unit][1]
                    if unit in left_out:
                        run["jobs"].append((names[0], self.now, self.now, "skipped"))
                        continue
                    start, end = self.turn(run, first, self.now, 300)
                    run["jobs"].append((names[0], start, end, "success" if rest or run["passes"] else "failure"))
                    for name, group in zip(names[1:], rest):
                        run["jobs"].append((name, *self.turn(run, group, end, 340), "success" if run["passes"] else "failure"))
                run["began"] = min((start for _, start, _, how in run["jobs"][1:] if how != "skipped"), default=None)
                run["ended"] = max(end for _, _, end, _ in run["jobs"])
            return self.runs

    def played(*pushes, order=None):
        world = World(pushes)
        globals().update(
            say=lambda text: None, git=lambda *arguments, folder=None: f"100644 blob {world.asks['contents']}\tCargo.lock",
            recent_runs=world.recent, time=world, Jobs=lambda: world.jobs,
            Commits=lambda *_: type("Known", (dict,), {"fetch": lambda self, commits: self.update({commit: fingerprints(f"100644 blob {commit}\tCargo.lock") for commit in commits})})(),
        )
        return world.play(order)

    try:
        os.environ.update(GITHUB_REPOSITORY=here)
        everything = set(UNITS)
        # Whichever sets the two runs have: the same one (numbers 2 and 4),
        # or one each.
        for numbers in ((2, 3), (3, 4), (2, 4), (3, 5)):
            for order in ((1, 2), (2, 1)):
                what = f"two pushes at once with the same contents, numbers {numbers}, plans in the order {order}"
                one, two = (sorted(played((0, numbers[0], "a", True), (0, numbers[1], "a", True), order=order), key=lambda run: order.index(run["id"])))
                assert one["tested"] == everything and not two["tested"], f"self-test: {what}: tested {one['tested']} and {two['tested']}"
                assert one["ended"] <= two["decided"] < one["ended"] + 2 * LOOK_SECONDS, f"self-test: {what}: the second decided at {two['decided']}, the first ended at {one['ended']}"
                one, two = (sorted(played((0, numbers[0], "a", False), (0, numbers[1], "a", False), order=order), key=lambda run: order.index(run["id"])))
                assert one["tested"] == two["tested"] == everything, f"self-test: {what}, which fail: the second did not test them again"
        one, two = played((0, 2, "a", True), (0, 3, "b", True))
        assert one["began"] == two["began"] == 0 and one["ended"] == two["ended"], "self-test: two runs with a set each waited for each other"
        one, two = played((0, 2, "a", True), (0, 4, "b", True))
        assert one["tested"] == two["tested"] == everything and one["ended"] < two["ended"], "self-test: two runs in one set did not take turns"
        # The first `b` waits for its turn behind `a` while the other set is
        # free: the second `b` still waits for it, and tests nothing.
        _, one, two = played((0, 2, "a", True), (10, 4, "b", True), (20, 5, "b", True))
        assert one["tested"] == everything and not two["tested"], "self-test: contents were tested in the free set while a run waited to test them"
        runs = played((0, 2, "a", True), (10, 3, "b", True), (20, 5, "a", True), (30, 6, "b", True), (40, 7, "c", False), (50, 8, "c", True), (60, 9, "a", True))
        assert [bool(run["tested"]) for run in runs] == [True, True, False, False, True, True, False], f"self-test: of seven pushes were tested {[run['id'] for run in runs if run['tested']]}"
    finally:
        globals().update(kept)
        os.environ.clear()
        os.environ.update(kept_environment)


def self_test_decisions():
    """What each event leaves out, by what main's last run says, with the
    API, git and the clock replaced."""
    names = ("say", "git", "recent_runs", "look", "Commits", "time")
    kept = {name: globals()[name] for name in names}
    listing = "100644 blob a\tCargo.lock"
    kept_environment = dict(os.environ)

    class Clock:
        now = 0

        def monotonic(self):
            return self.now

        def sleep(self, seconds):
            self.now += seconds

    def decided(event, *answers, base=listing, parents=2):
        answers = list(answers)

        def looks(want, *_):
            says = answers.pop(0) if len(answers) > 1 else answers[0]
            if isinstance(says, Exception):
                raise says
            return {unit: (says, {"html_url": "a run"}) for unit in want} if says else {}

        globals().update(
            say=lambda text: None,
            git=lambda *arguments, folder=None: "a " + "b " * parents if arguments[0] == "rev-list" else base if arguments[-1] == "HEAD^1" else listing,
            recent_runs=list, look=looks, Commits=lambda *_: None, time=Clock(),
        )
        os.environ.update(GITHUB_EVENT_NAME=event, GITHUB_REPOSITORY="o/r", GITHUB_RUN_ID="1", GITHUB_STEP_SUMMARY="")
        found = answer()
        assert found in ({}, dict.fromkeys(UNITS, found.get("package"))), "self-test: the units were told apart"
        return bool(found)

    try:
        other = "100644 blob b\tCargo.lock"
        for what, got, expected in [
            ("a push whose contents passed", decided("push", "passed"), True),
            ("a push whose contents failed", decided("push", "failed"), False),
            ("a push whose contents nothing tested", decided("push", None), False),
            ("a push that waited for a pass", decided("push", "running", "running", "passed"), True),
            ("a push that waited for a failure", decided("push", "running", "failed"), False),
            ("a push that waited too long", decided("push", "running"), False),
            ("a push when GitHub does not answer", decided("push", OSError("no answer")), False),
            ("a push when GitHub stops answering", decided("push", "running", KeyError("workflow_runs")), False),
            ("a pull request that changes no input", decided("pull_request", None), True),
            ("a pull request that changes an input", decided("pull_request", None, base=other), False),
            ("a pull request back to what passed", decided("pull_request", "passed", base=other), True),
            ("a pull request back to what failed", decided("pull_request", "failed", base=other), False),
            ("a pull request back to what main is testing", decided("pull_request", "running", base=other), False),
            ("a pull request that is no merge", decided("pull_request", "passed", parents=1), False),
            ("the nightly run", decided("schedule", "passed"), False),
            ("a run by hand", decided("workflow_dispatch", "passed"), False),
            ("another event", decided("pull_request_target", "passed"), False),
        ]:
            assert got == expected, f"self-test: {what} was {'left out' if got else 'tested'}"
    finally:
        globals().update(kept)
        os.environ.clear()
        os.environ.update(kept_environment)


def self_test():
    self_test_inputs()
    self_test_promises()
    self_test_records()
    self_test_decisions()
    self_test_turns()
    print("self-test: what Windows tested before is told apart from the rest")


if __name__ == "__main__":
    if sys.argv[1:] == ["--self-test"]:
        self_test()
    elif sys.argv[1:] == ["--plan"]:
        plan()
    else:
        sys.exit("usage: scripts/ci-windows-plan.py --plan | --self-test")
