#!/usr/bin/env python3
"""What the self-hosted macOS runners still have to test for a commit
(docs/ci.md, "The macOS checks").

    python3 -I -B scripts/macos-ci-plan.py --unaffected
    python3 -I -B scripts/macos-ci-plan.py --plan <commit> <jobs>
    python3 -I -B scripts/macos-ci-plan.py --self-test

The inputs of the macOS jobs are every file of the commit but those of
NOT_INPUTS: a file this script does not know counts. Two commits with the
same inputs give the same jobs the same work, whatever else differs.

--unaffected, in a pull request's checkout (GitHub's merge of its head into
its base, two parents, fetch-depth 2): prints `macos-unaffected=true` for
$GITHUB_OUTPUT when the pull request changes no input against its base as
it is now, otherwise `false`, and on stderr why.

--plan prints, as JSON, what macos-gate.sh asks and waits for. <jobs> is
`everything` (main) or `pull-request`.

    passed   {job: run}: its last result on the same inputs, in the last
             RECORD_DAYS days, is a pass, in that run of CI_REPOSITORY
    waiting  runs in progress on such a commit, with a job not passed yet
    ask      what is left, for the input `jobs` of its workflow ("" for
             nothing)
    stale    runs in progress that nobody needs any more

What says that a job passed is GitHub's own record of the runs of
CI_REPOSITORY, the repository with the self-hosted runners: a run of its main
branch, whose name says which commit it tested and which jobs it was asked
for, with a step `passed: <job>` that succeeded. The commit's inputs are
computed here, from the commit, and never taken from a run. The runners may
serve more than one copy of tsubame's repository, so a run may be of a commit
or a pull request that this one does not have: it is no pass and is not
waited for. In progress, on `main` or with the number of a pull request that
exists here, it is cancelled like any run that nobody needs.

The last result decides, whatever passed before it: a failure stands on every
commit with these inputs until the job passes. A job that ended without its
`passed:` step did not pass, whatever the reason (a step, the preparation, a
runner that was lost, a permission that was missing), and neither did one
that was cancelled in the middle: a step may have failed by then. One
cancelled before it began, or not ended yet, has no result, and the one before
it counts.

Environment of --plan: GH_TOKEN (CI_REPOSITORY's runs: MACOS_CI_DISPATCH),
STATUS_TOKEN (this repository's pull requests), CI_REPOSITORY, CI_WORKFLOW,
GITHUB_REPOSITORY, GITHUB_SERVER_URL.
"""

import contextlib
import datetime
import hashlib
import io
import json
import os
import pathlib
import re
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request

# What no macOS job reads. Each line is a promise; the self-test holds the
# scripts' to what the macOS jobs' own scripts name.
NOT_INPUTS = re.compile(
    r"^(?:"
    # Documentation and the site. The two pages of NAMED go into the
    # testers' package: that they are there counts, their text does not.
    r"[^/]+\.md|docs/.+|site/.+"
    # What only Windows builds or runs. packaging/windows/setup is a crate of
    # the workspace, and the build scripts of the others include hardening.rs
    # and icon/.
    r"|packaging/windows/(?!setup/|icon/|hardening\.rs$).+|(?:[^/]+/)*[^/]+\.ps1"
    # The other workflows. The self-hosted runners have one of their own;
    # macos.yml, whose steps are the same scripts, counts.
    r"|\.github/(?!workflows/macos\.yml$).+"
    # The fuzz targets (a workspace of their own), but not the seeds, which
    # the crates' tests read.
    r"|fuzz/(?!seeds/).+"
    r"|deny\.toml|\.gitignore"
    # Scripts of the other checks, of the gate, and generators.
    r"|scripts/(?:check-com-vtables|check-links|check-pe-imports|check-workflows|ci-ask-together-test|ci-build-cache"
    r"|ci-docs-only|ci-gh-stand-in|ci-measured|ci-test|ci-thresholds|ci-windows-plan|contention-summary"
    r"|gen-cp932-table|key-timing|macos-ci-plan|make-icon"
    r"|release-sbom)\.py"
    r"|scripts/(?:ci-cargo-deny|ci-measure|ci-owner-signing|ci-side-by-side|macos-gate)\.sh"
    r")$"
)
NAMED = {"docs/macos-frontend.md", "docs/macos-testing.md"}

# Each set of jobs, as CI_REPOSITORY's workflow knows it, and what it
# must have passed. `package` is the testers' package with the release build
# and its signing with stand-ins, which the frontend job makes on macOS 15 on
# main and on macOS 26 in a pull request; for a pull request either will do.
PULL_REQUEST = ["frontend-macos-26", "build-and-test-macos-26", "neural-macos-26", "settings-macos-26"]
EVERYTHING = PULL_REQUEST + ["frontend-macos-15", "settings-macos-15", "package-typed-macos-15", "package-typed-macos-26"]
JOBS = {"pull-request": PULL_REQUEST, "everything": EVERYTHING}

# A pass this old no longer counts: the runners' environment changes too.
# (The nightly run tests everything whatever passed before.)
RECORD_DAYS = 7

# CI_REPOSITORY's names of its jobs: `<job>[, <job>...] (<runner>)`, with the
# name of the called workflow's job behind it.
CI_JOB = re.compile(r"^([a-z-]+(?:, [a-z-]+)*) \((macos-[0-9]+)\)(?: / [a-z]+)?$")
TITLE = re.compile(r"^tsubame (?:main|#([0-9]+)) at ([0-9a-f]{40}): ([a-z0-9 -]+), (by hand|asked by [0-9]+)(, nightly)?$")


def git(*arguments, folder=None):
    return subprocess.run(["git", *arguments], cwd=folder, capture_output=True, text=True, check=True).stdout


def inputs(listing):
    """The inputs in the output of `git ls-tree -r`, a line each."""
    found = []
    for line in listing.splitlines():
        path = line.split("\t", 1)[1]
        if path in NAMED:
            found.append(path)
        elif not NOT_INPUTS.match(path):
            found.append(line)
    return found


def fingerprint(listing):
    return hashlib.sha256("\n".join(inputs(listing)).encode()).hexdigest()


def unaffected():
    try:
        parents = git("rev-list", "--parents", "-n", "1", "HEAD").split()
        if len(parents) != 3:
            return False, "HEAD is not the merge of a pull request into its base"
        base, head = (set(inputs(git("ls-tree", "-r", commit))) for commit in ("HEAD^1", "HEAD"))
    except (OSError, subprocess.CalledProcessError) as error:
        return False, f"git failed: {error}"
    changed = sorted({line.split("\t")[-1] for line in base ^ head})
    if changed:
        return False, f"{len(changed)} input(s) of the macOS jobs changed: {', '.join(changed[:10])}{', ...' if len(changed) > 10 else ''}"
    return True, "no input of the macOS jobs changed"


class Commits:
    """The fingerprints of commits, from their trees alone, in a repository
    of its own (no file is fetched, and the checkout stays as it is)."""

    def __init__(self, url, folder):
        self.url, self.folder, self.known = url, folder, {}
        git("init", "-q", "--bare", folder)

    def fetch(self, commits):
        command = ["fetch", "-q", "--no-tags", "--depth=1", "--filter=blob:none", self.url]
        commits = sorted(set(commits) - set(self.known))
        if not commits:
            return
        try:
            git(*command, *commits, folder=self.folder)
        except subprocess.CalledProcessError:
            # One that is gone fails them all.
            for commit in commits:
                try:
                    git(*command, commit, folder=self.folder)
                except subprocess.CalledProcessError:
                    self.known[commit] = None

    def __getitem__(self, commit):
        """None for a commit that is not there: it is like no other."""
        if commit not in self.known:
            try:
                self.known[commit] = fingerprint(git("ls-tree", "-r", commit, folder=self.folder))
            except subprocess.CalledProcessError:
                self.known[commit] = None
        return self.known[commit]


def ask_for(jobs, passed):
    """What is left of <jobs>, as the workflow's input `jobs`."""
    want = JOBS[jobs]
    left = {job for job in want if job not in passed}
    if jobs == "pull-request":
        if not {"package-macos-26", "package-macos-15"} & set(passed):
            left.add("frontend-macos-26")
    else:
        # package-typed takes the package made in its own run.
        if "package-macos-15" not in passed or any(job.startswith("package-typed-") for job in left):
            left.add("frontend-macos-15")
    if len(left) == len(want):
        return jobs
    return " ".join(job for job in want if job in left)


def asked_for(asked):
    """The jobs of a run asked for <asked>, as CI_REPOSITORY's workflow knows
    them, and the package its frontend job makes."""
    jobs = set(JOBS.get(asked, asked.split()))
    if any(job.startswith("package-typed-") for job in jobs):
        jobs.add("frontend-macos-15")
    for runner in ("macos-15", "macos-26"):
        if f"frontend-{runner}" in jobs:
            return jobs | {f"package-{runner}"}
    return jobs


def result_on(ci_job, job):
    """What one of CI_REPOSITORY's jobs, which runs one of ours or several, says of
    <job>: (whether it passed, when), or None when it has no result."""
    steps = {step["name"]: step for step in ci_job.get("steps") or []}
    mark = steps.get(f"passed: {job}", {})
    if mark.get("conclusion") == "success":
        return True, mark.get("completed_at") or ci_job["completed_at"]
    name = job.rsplit("-macos-", 1)[0]
    step = steps.get("frontend" if name == "package" else name, {})
    if ci_job["status"] != "completed":
        # Its step has ended, and so has the mark's turn.
        ended = step.get("conclusion") not in (None, "skipped") and mark.get("conclusion") is not None
        return (False, step["completed_at"]) if ended else None
    if ci_job["conclusion"] == "cancelled" and step.get("conclusion") in (None, "skipped") and step.get("status") != "in_progress":
        return None
    return False, ci_job["completed_at"]


def results(run, asked, ci_jobs):
    """({job: (whether it passed, when)} for each job of a run that has a
    result, whether a runner has begun one). ci_jobs: the run's jobs, of every
    attempt, as GitHub's API lists them."""
    found, seen, started = {}, set(), False
    wanted = asked_for(asked)
    for ci_job in ci_jobs:
        # Not one for GitHub's runners. (A job left out of a run has no labels.)
        name = CI_JOB.match(ci_job["name"])
        if not name or not ci_job["labels"] or any(label.startswith("ubuntu-") for label in ci_job["labels"]):
            continue
        if ci_job["status"] != "queued" and ci_job.get("runner_name"):
            started = True
        here = {f"{job}-{name[2]}" for job in name[1].split(", ")}
        if f"frontend-{name[2]}" in here:
            here.add(f"package-{name[2]}")
        for job in here & wanted:
            seen.add(job)
            result = result_on(ci_job, job)
            if result:
                found[job] = newest(found.get(job), result)
    if run["status"] == "completed" and run["conclusion"] != "cancelled":
        # Asked for, and not even begun: the run could not be prepared.
        for job in wanted - seen:
            found[job] = (False, run["updated_at"])
    return found, started


def newest(one, other):
    """The later of two results (whether it passed, when, ...); of two at the
    same time, the one that did not pass."""
    if one is None or other is None:
        return one or other
    return max(one, other, key=lambda result: (result[1], not result[0]))


def plan(commit, jobs, runs, ci_jobs, fingerprints, main, pull, below):
    """runs: CI_REPOSITORY's, newest first, as GitHub's API lists them.
    ci_jobs(run id): its jobs, likewise. main: the head of main.
    pull(number): (its state, merged, its head), or None for one this
    repository does not have. below(commit, head): whether the branch still
    has the commit, or was rewritten without it."""
    mine = fingerprints[commit]
    last, open_runs, stale = {}, [], []
    for run in runs:
        name = TITLE.match(run["display_title"])
        if not name or run["head_branch"] != "main":
            continue
        number, tested, asked, asker, nightly = name.groups()
        in_progress = run["status"] != "completed"
        same = mine is not None and fingerprints[tested] == mine
        here = {}
        if same:
            here = results(run, asked, ci_jobs(run["id"]))[0]
            for job, (ok, when) in here.items():
                last[job] = newest(last.get(job), (ok, when, run["id"]))
        if not in_progress or (number and pull(number) is None):
            continue
        # Whose newest commit is it for?
        wanted, taken = main, True
        if number:
            state, merged, head = pull(number)
            wanted = main if merged else head if state == "open" else None
            # The runners take a pull request's head and what is below it. The
            # jobs of a commit that a rebase replaced are refused, also when
            # the new one has the same contents: nothing to wait for.
            taken = wanted is not None and (tested == head or below(tested, head))
        if asker != "by hand" and not nightly:
            needed = taken and (tested == wanted or fingerprints[wanted] is None or fingerprints[tested] == fingerprints[wanted])
            # A run of main that has begun goes on: cancelled for every
            # newer commit, main would have no result while merges go on.
            if not needed and not (not number and results(run, asked, ci_jobs(run["id"]))[1]):
                stale.append(run["id"])
                continue
        if same and taken:
            open_runs.append((run["id"], asked_for(asked) - set(here)))
    if jobs == "pull-request":
        # Either package will do: the last one made, on whichever macOS.
        packages = [job for job in ("package-macos-26", "package-macos-15") if job in last]
        if packages and not newest(*[last.get(job) for job in ("package-macos-26", "package-macos-15")])[0]:
            for job in packages:
                del last[job]
    passed = {job: run for job, (ok, _, run) in last.items() if ok}
    ask = ask_for(jobs, passed)
    left = set(JOBS.get(ask, ask.split()))
    waiting = [run for run, undecided in open_runs if left & undecided]
    return {"passed": {job: run for job, run in passed.items() if job in JOBS[jobs]}, "waiting": waiting, "ask": ask, "stale": stale}


def limited(status, headers, now):
    """How many seconds to wait before the API is asked again, if its answer
    was a refusal for the limit of calls (as in macos-gate.sh)."""
    if status not in (403, 429):
        return None
    if headers.get("retry-after"):
        return int(headers["retry-after"]) + 5
    if headers.get("x-ratelimit-remaining") == "0" and headers.get("x-ratelimit-reset"):
        return max(int(headers["x-ratelimit-reset"]) - int(now), 0) + 5
    return 65 if status == 429 else None


def api(url, token, patience=4000):
    request = urllib.request.Request(
        f"https://api.github.com/{url}",
        headers={"Authorization": f"Bearer {token}", "Accept": "application/vnd.github+json", "X-GitHub-Api-Version": "2022-11-28"},
    )
    while True:
        try:
            with urllib.request.urlopen(request, timeout=30) as answer:
                return json.load(answer)
        except urllib.error.HTTPError as error:
            pause = limited(error.code, error.headers, time.time())
            if pause is None or pause > patience:
                raise
        print(f"GitHub's API takes no more calls for now: asked again in {pause} s", file=sys.stderr, flush=True)
        time.sleep(pause)
        patience -= pause


def main_plan(commit, jobs):
    ci, workflow, here = (os.environ[name] for name in ("CI_REPOSITORY", "CI_WORKFLOW", "GITHUB_REPOSITORY"))
    dispatch, own = os.environ["GH_TOKEN"], os.environ["STATUS_TOKEN"]
    since = (datetime.datetime.now(datetime.timezone.utc) - datetime.timedelta(days=RECORD_DAYS)).strftime("%Y-%m-%dT%H:%M:%SZ")
    runs = api(f"repos/{ci}/actions/workflows/{workflow}/runs?branch=main&event=workflow_dispatch&per_page=100&created=%3E%3D{since}", dispatch)["workflow_runs"]
    head = api(f"repos/{here}/git/ref/heads/main", own)["object"]["sha"]
    seen, pulls = {}, {}

    def ci_jobs(run):
        if run not in seen:
            seen[run] = api(f"repos/{ci}/actions/runs/{run}/jobs?filter=all&per_page=100", dispatch)["jobs"]
        return seen[run]

    def pull(number):
        if number not in pulls:
            try:
                answer = api(f"repos/{here}/pulls/{number}", own)
                pulls[number] = (answer["state"], answer["merged"], answer["head"]["sha"])
            except urllib.error.HTTPError as error:
                if error.code != 404:
                    raise
                pulls[number] = None
        return pulls[number]

    def below(tested, top):
        # As CI_REPOSITORY asks it before it runs anything of a commit.
        try:
            return api(f"repos/{here}/compare/{tested}...{top}?per_page=1", own)["status"] == "ahead"
        except urllib.error.HTTPError as error:
            if error.code != 404:
                raise
            return False

    with tempfile.TemporaryDirectory() as folder:
        fingerprints = Commits(f"{os.environ.get('GITHUB_SERVER_URL', 'https://github.com')}/{here}", folder)
        names = [(run, TITLE.match(run["display_title"])) for run in runs]
        pulled = [pull(name[1]) for run, name in names if name and name[1] and run["status"] != "completed"]
        fingerprints.fetch([commit, head, *(its[2] for its in pulled if its), *(name[2] for _, name in names if name)])
        print(json.dumps(plan(commit, jobs, runs, ci_jobs, fingerprints, head, pull, below)))


def self_test_commits():
    """Commits this repository does not have, beside one it has: each is told
    apart from every other, and nothing fails."""
    with tempfile.TemporaryDirectory() as folder:
        here = os.path.join(folder, "here")
        git("init", "-q", here)
        for text in ("one", "two"):
            with open(os.path.join(here, "Cargo.lock"), "w", encoding="utf-8") as file:
                file.write(text)
            git("add", "Cargo.lock", folder=here)
            git("-c", "user.name=x", "-c", "user.email=x@example.com", "-c", "commit.gpgsign=false", "commit", "-q", "-m", text, folder=here)
        first, last = git("rev-list", "--reverse", "HEAD", folder=here).split()
        strange = [format(number, "040x") for number in (1, 2)]
        prints = Commits(pathlib.Path(here).as_uri(), os.path.join(folder, "asked"))
        prints.fetch([first, *strange, last])
        assert prints[strange[0]] is None and prints[strange[1]] is None, "self-test: a commit that is not there has contents"
        assert prints[first] and prints[last] and prints[first] != prints[last], "self-test: a commit was lost beside one that is not there"

        # --plan whole, with answers made here: all that CI_REPOSITORY has run
        # is of commits and pull requests of another repository.
        def answer(url, token, patience=0):
            if "/runs?" in url:
                titles = [(f"tsubame #7 at {strange[0]}: pull-request, asked by 1", "completed"), (f"tsubame #7 at {strange[0]}: pull-request, asked by 2", "queued"),
                          (f"tsubame main at {strange[1]}: everything, asked by 3", "completed")]
                return {"workflow_runs": [{"id": number, "display_title": title, "status": status, "conclusion": "success", "head_branch": "main", "updated_at": "2026-01-01T00:00:00Z"}
                                          for number, (title, status) in enumerate(titles, 1)]}
            if url.endswith("/git/ref/heads/main"):
                return {"object": {"sha": last}}
            raise urllib.error.HTTPError(url, 404, "Not Found", {}, None)

        kept, said = (dict(os.environ), globals()["api"]), io.StringIO()
        os.environ.update(CI_REPOSITORY="someone/checks", CI_WORKFLOW="macos.yml", GITHUB_REPOSITORY="here", GH_TOKEN="x", STATUS_TOKEN="x",
                          GITHUB_SERVER_URL=pathlib.Path(folder).as_uri())
        try:
            globals()["api"] = answer
            with contextlib.redirect_stdout(said):
                main_plan(last, "everything")
        finally:
            globals()["api"] = kept[1]
            os.environ.clear()
            os.environ.update(kept[0])
        assert json.loads(said.getvalue()) == {"passed": {}, "waiting": [], "ask": "everything", "stale": []}, f"self-test: --plan with another repository's runs: {said.getvalue()}"


def self_test():
    self_test_commits()
    # What counts.
    line = "100644 blob {0}\t{1}".format
    base = [line("a", "Cargo.lock"), line("b", "README.md"), line("c", "docs/macos-testing.md"), line("d", "crates/x/README.md")]
    same = [line("a", "Cargo.lock"), line("e", "README.md"), line("f", "docs/macos-testing.md"), line("d", "crates/x/README.md"), line("0", "docs/new.md")]
    assert fingerprint("\n".join(base)) == fingerprint("\n".join(same)), "self-test: documentation counted"
    assert fingerprint("\n".join(base)) != fingerprint("\n".join(base[:2] + base[3:])), "self-test: a page of the package that is gone did not count"
    for path in [
        "Cargo.lock", "Cargo.toml", "rust-toolchain.toml", ".cargo/config.toml", ".gitattributes", "LICENSE-MIT", "THIRD_PARTY_NOTICES",
        "crates/tsubame-core/src/lib.rs", "crates/tsubame-tsf/src/lib.rs", "crates/tsubame-infer/README.md",
        "fuzz/seeds/update_address/long-relative", "packaging/github-known-hosts", "packaging/macos/ci-typing.sh", "packaging/update/owner.pub",
        "packaging/windows/hardening.rs", "packaging/windows/icon/resource.rs", "packaging/windows/setup/src/lib.rs",
        "scripts/macos-ci/lib.sh", "scripts/fetch-model.sh", "scripts/release-manifest.py", "scripts/something-new.py",
        ".github/workflows/macos.yml", "a-new-folder/file",
    ]:
        assert not NOT_INPUTS.match(path), f"self-test: {path} did not count"
    for path in [
        "README.md", "docs/ci.md", "docs/sub/picture.png", "site/index.html", "packaging/windows/installer/x.wxs", "scripts/read-dump.ps1",
        ".github/workflows/windows.yml", ".github/workflows/macos-gate.yml", "fuzz/Cargo.lock", "scripts/check-links.py", "scripts/macos-gate.sh",
    ]:
        assert NOT_INPUTS.match(path), f"self-test: {path} counted"
    # No script left out is one the macOS jobs run (a comment may name it).
    root = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")
    left_out = [name for name in os.listdir(os.path.join(root, "scripts")) if NOT_INPUTS.match(f"scripts/{name}")]
    assert len(left_out) > 10, "self-test: the scripts left out were not found"
    for folder in ("scripts/macos-ci", "packaging/macos"):
        for name in sorted(os.listdir(os.path.join(root, folder))):
            if not name.endswith((".sh", ".py")):
                continue
            with open(os.path.join(root, folder, name), encoding="utf-8") as file:
                for number, text in enumerate(file, 1):
                    if not text.lstrip().startswith("#"):
                        for script in left_out:
                            assert script not in text, f"{folder}/{name}:{number}: runs scripts/{script}, which scripts/macos-ci-plan.py does not count as an input of the macOS jobs"

    # What is left to ask.
    every = {job: 1 for job in EVERYTHING}
    assert ask_for("everything", {}) == "everything"
    assert ask_for("pull-request", {}) == "pull-request"
    assert ask_for("everything", {**every, "package-macos-15": 1}) == ""
    assert ask_for("everything", every) == "frontend-macos-15", "self-test: the package was not asked for"
    pulled = {**{job: 1 for job in PULL_REQUEST}, "package-macos-26": 1}
    assert ask_for("pull-request", pulled) == ""
    assert ask_for("everything", pulled) == "frontend-macos-15 settings-macos-15 package-typed-macos-15 package-typed-macos-26"
    assert ask_for("pull-request", {job: 1 for job in PULL_REQUEST}) == "frontend-macos-26"
    typed = {**every, "package-macos-15": 1}
    del typed["package-typed-macos-26"]
    assert ask_for("everything", typed) == "frontend-macos-15 package-typed-macos-26", "self-test: package-typed without the job that makes its package"

    # The plan. Commits are letters, with the inputs of `contents`.
    contents = {"a": "1", "b": "1", "c": "2", "m": "1", "n": "3", "gone": None}
    commit = {name: format(number, "040x") for number, name in enumerate(contents)}
    prints = {commit[name]: value for name, value in contents.items()}
    pull = {"5": ("open", False, commit["b"]), "6": ("closed", True, commit["a"]), "7": ("closed", False, commit["a"]), "8": ("open", False, commit["gone"])}

    def run(number, what, at, jobs="pull-request", asker="asked by 1", status="completed", branch="main", conclusion="success"):
        title = f"tsubame {what} at {commit[at]}: {jobs}, {asker}"
        ended = conclusion if status == "completed" else None
        return {"id": number, "display_title": title, "status": status, "conclusion": ended, "head_branch": branch, "updated_at": "2026-12-20T00:59:00Z"}

    def ci_job(names, runner, at, outcomes=None, conclusion="success", status="completed", began=True):
        """A job of CI_REPOSITORY as the API lists it, over at <at> past midnight.
        outcomes: of its jobs' steps; passed (the default), made (passed, with
        the package), None for one that did not end, or the step's
        conclusion."""
        when, steps = f"2026-12-20T00:{at:02}:00Z", []
        for name in ["build-and-test", "neural", "frontend", "settings", "package-typed"]:
            outcome = "skipped" if name not in names else (outcomes or {}).get(name, "passed" if began else None)
            ended = "success" if outcome in ("passed", "made") else outcome
            marks = [name, "package"] if name == "frontend" else [name]
            steps.append({"name": name, "status": "completed" if ended else "in_progress" if outcomes and name in outcomes else "pending", "conclusion": ended, "completed_at": ended and when})
            for mark in marks:
                good = outcome == "made" or outcome == "passed" and mark != "package"
                steps.append({"name": f"passed: {mark}-{runner}", "status": "completed" if ended else "pending", "conclusion": ended and ("success" if good else "skipped"), "completed_at": ended and when})
        return {
            "name": f"{', '.join(names)} ({runner}) / job", "labels": [f"self-{runner}"], "status": status, "runner_name": "x" if began else None,
            "conclusion": conclusion if status == "completed" else None, "completed_at": when if status == "completed" else None, "steps": steps if began else [],
        }

    short = ["build-and-test", "neural", "settings"]

    def tested(at, make="macos-26", every=False, **changed):
        """The jobs of a run in which all passed, but for `changed`:
        {the first of our jobs in it and its macOS: ci_job()'s arguments}."""
        kinds = [(["frontend"], "26"), (short, "26")] + ([(["frontend"], "15"), (["settings"], "15"), (["package-typed"], "15"), (["package-typed"], "26")] if every else [])
        found = []
        for names, runner in kinds:
            usual = {"outcomes": {"frontend": "made"}} if names == ["frontend"] and make.endswith(runner) else {}
            found.append(ci_job(names, f"macos-{runner}", at, **{**usual, **changed.get(f"{names[0].replace('-', '_')}_{runner}", {})}))
        return found

    def planned(runs, ci_jobs, at="m", jobs="everything", main="m", below=lambda tested, head: True):
        return plan(commit[at], jobs, runs, lambda number: ci_jobs.get(number, []), prints, commit[main], pull.get, below)

    done = {1: tested(5)}
    rest = "frontend-macos-15 settings-macos-15 package-typed-macos-15 package-typed-macos-26"
    assert planned([run(1, "#6", "a")], done)["ask"] == rest, "self-test: a pull request's pass was not used for the same contents"
    assert planned([run(1, "#6", "c")], done)["ask"] == "everything", "self-test: a pass of other contents was used"
    assert planned([run(1, "#6", "a", branch="mine")], done)["ask"] == "everything", "self-test: a pass from another branch of CI_REPOSITORY was used"
    assert planned([run(1, "#6", "gone")], done, at="gone")["ask"] == "everything", "self-test: a commit that is not there was taken for another"
    odd = run(1, "#6", "a")
    odd["display_title"] = f"tsubame #6 at {commit['a']}"
    assert planned([odd], done)["ask"] == "everything", "self-test: a run named otherwise was used"

    # The last result decides. Run 1 is a run of main in which every job
    # passed; run 2 came after it.
    whole = tested(5, make="macos-15", every=True)
    first = run(1, "main", "a", jobs="everything")
    bad = {"conclusion": "failure"}
    stopped = {"conclusion": "cancelled"}
    typed = "frontend-macos-15 package-typed-macos-15"
    ran = lambda **changed: tested(20, make="macos-15", every=True, **changed)  # noqa: E731
    waits = [{**one, "status": "queued", "conclusion": None, "completed_at": None, "runner_name": None, "steps": []} for one in ran()]
    assert planned([first], {1: whole})["ask"] == "", "self-test: a run that passed was not used"
    for what, second, want in [
        ("passed again", ran(), ""),
        ("a job failed", ran(settings_15={**bad, "outcomes": {"settings": "failure"}}), "settings-macos-15"),
        ("one of the jobs in one of CI_REPOSITORY's failed", ran(build_and_test_26={**bad, "outcomes": {"neural": "failure"}}), "neural-macos-26"),
        ("every job failed", [ci_job(names, runner, 20, {name: "failure" for name in names}, "failure") for names, runner in
            [(["frontend"], "macos-26"), (short, "macos-26"), (["frontend"], "macos-15"), (["settings"], "macos-15"), (["package-typed"], "macos-15"), (["package-typed"], "macos-26")]], "everything"),
        ("the preparation failed", ran(settings_15={**bad, "outcomes": {"settings": "skipped"}}), "settings-macos-15"),
        ("the runner was lost before the job", ran(settings_15={**bad, "outcomes": {"settings": None}}), "settings-macos-15"),
        ("the runner was lost, and says nothing", [one if "settings (macos-15)" not in one["name"] else {**one, **bad, "steps": []} for one in ran()], "settings-macos-15"),
        ("a permission was missing", ran(settings_15={"outcomes": {"settings": "success"}}), "settings-macos-15"),
        ("no package was made", ran(frontend_15={"outcomes": {"frontend": "passed"}}), "frontend-macos-15"),
        ("the package's job failed", ran(frontend_15={**bad, "outcomes": {"frontend": "failure"}}), "frontend-macos-15"),
        ("package-typed failed", ran(package_typed_15={**bad, "outcomes": {"package-typed": "failure"}}), typed),
        ("a job was not in the run", [one for one in ran() if "settings (macos-15)" not in one["name"]], "settings-macos-15"),
        ("the run had no jobs", [], "everything"),
    ]:
        for order in (1, -1):
            got = planned([run(2, "main", "b", jobs="everything", asker="asked by 1, nightly", conclusion="failure"), first][::order], {1: whole, 2: second})
            assert got["ask"] == want, f"self-test: after a run that passed, one in which {what}: asked for {got['ask']!r}, not {want!r}"
            assert not set(got["passed"]) & set(JOBS.get(want, want.split())) - {"frontend-macos-15"}, f"self-test: {what}, and said to have passed"
    # Stopped or not ended: no result, unless the job had begun when the run was
    # cancelled.
    for what, status, second, want, waiting in [
        ("cancelled before it began", "completed", [{**one, "status": "completed", "completed_at": "2026-12-20T00:20:00Z", **stopped} for one in waits], "", []),
        ("cancelled between two jobs of one", "completed", ran(build_and_test_26={**stopped, "outcomes": {"neural": "skipped", "settings": "skipped"}}), "", []),
        ("cancelled in the middle of a job", "completed", ran(build_and_test_26={**stopped, "outcomes": {"neural": "cancelled", "settings": "skipped"}}), "neural-macos-26", []),
        ("cancelled after a job failed", "completed", ran(build_and_test_26={**stopped, "outcomes": {"build-and-test": "failure", "neural": "skipped", "settings": "skipped"}}), "build-and-test-macos-26", []),
        ("cancelled without a job", "completed", [], "", []),
        ("waiting", "queued", waits, "", []),
        ("at work", "in_progress", ran(build_and_test_26={"status": "in_progress", "outcomes": {"neural": None, "settings": None}}), "", []),
        ("at work, with a failure already", "in_progress", ran(build_and_test_26={"status": "in_progress", "outcomes": {"build-and-test": "failure", "neural": None, "settings": None}}), "build-and-test-macos-26", []),
    ]:
        got = planned([run(2, "main", "b", jobs="everything", status=status, conclusion="cancelled"), first], {1: whole, 2: second})
        assert (got["ask"], got["waiting"]) == (want, waiting), f"self-test: after a run that passed, one {what}: {got}"
    # A failure stands until a pass, also behind a run that says nothing of the
    # job; and what counts is when a job ended, not when its run was asked for.
    failed = tested(20, make="macos-15", every=True, settings_15={**bad, "outcomes": {"settings": "failure"}})
    again = [ci_job(["settings"], "macos-15", 30)]
    three = [run(3, "main", "a", jobs="settings-macos-15"), run(2, "main", "b", jobs="everything", conclusion="failure"), first]
    assert planned(three, {1: whole, 2: failed, 3: again})["ask"] == "", "self-test: a pass after a failure was not used"
    three[0] = run(3, "#6", "a", jobs="frontend-macos-26")
    assert planned(three, {1: whole, 2: failed, 3: [ci_job(["frontend"], "macos-26", 30, {"frontend": "made"})]})["ask"] == "settings-macos-15", "self-test: a failure was forgotten behind a run without the job"
    late = [run(2, "main", "b", jobs="settings-macos-15"), run(1, "main", "a", jobs="everything", conclusion="failure")]
    assert planned(late, {1: whole + [ci_job(["settings"], "macos-15", 40, {"settings": "failure"}, "failure")], 2: again})["ask"] == "settings-macos-15", "self-test: a later attempt of an older run was not the last result"
    assert planned(late, {1: failed + [ci_job(["settings"], "macos-15", 40)], 2: [ci_job(["settings"], "macos-15", 30, {"settings": "failure"}, "failure")]})["ask"] == "", "self-test: a later attempt that passed was not the last result"
    # A pull request takes either package, but the last one made.
    ours = [run(2, "#5", "b", conclusion="failure"), first]
    assert planned(ours[1:], {1: whole}, jobs="pull-request")["ask"] == "", "self-test: main's package was not taken for a pull request"
    assert planned(ours, {1: whole, 2: tested(20, make="none")}, jobs="pull-request")["ask"] == "frontend-macos-26", "self-test: an older package was taken after one that was not made"
    assert planned([run(1, "#6", "a", jobs="frontend-macos-26 settings-macos-26")], {1: [ci_job(["frontend"], "macos-26", 5, {"frontend": "made"})]}, jobs="pull-request")["ask"] == "build-and-test-macos-26 neural-macos-26 settings-macos-26"

    # In progress: waited for with the same contents, cancelled without need.
    now = {"status": "in_progress"}
    queued = {1: [{**one, "status": "queued", "conclusion": None, "runner_name": None, "steps": []} for one in tested(5)]}
    assert planned([run(1, "#6", "a", **now)], queued)["waiting"] == [1]
    assert planned([run(1, "#6", "a", **now)], done)["waiting"] == [], "self-test: a run with nothing left was waited for"
    halfway = {1: tested(5, build_and_test_26={"status": "in_progress", "outcomes": {"build-and-test": "failure", "neural": "passed", "settings": "passed"}})}
    assert planned([run(1, "#6", "a", **now)], halfway, jobs="pull-request") == {"passed": {job: 1 for job in PULL_REQUEST if not job.startswith("build")}, "waiting": [], "ask": "build-and-test-macos-26", "stale": []}, (
        "self-test: a run was waited for whose job had failed already")
    assert planned([run(1, "#5", "a", **now)], {})["stale"] == [], "self-test: a run whose contents are the newer commit's was cancelled"
    assert planned([run(1, "#5", "c", **now)], {})["stale"] == [1], "self-test: a superseded commit's run was kept"
    # A branch rewritten with the same contents: `a`, replaced by `b`.
    gone = {"below": lambda tested, head: False}
    got = planned([run(1, "#5", "a", **now)], queued, jobs="pull-request", at="b", **gone)
    assert (got["stale"], got["waiting"], got["ask"]) == ([1], [], "pull-request"), f"self-test: the run of a commit that was replaced was waited for: {got}"
    got = planned([run(1, "#5", "a", asker="by hand", **now)], queued, jobs="pull-request", at="b", **gone)
    assert (got["stale"], got["waiting"]) == ([], []), f"self-test: a run by hand of a commit that was replaced: {got}"
    got = planned([run(1, "#5", "b", **now)], queued, jobs="pull-request", at="b", **gone)
    assert (got["stale"], got["waiting"]) == ([], [1]), f"self-test: the head's own run was not waited for: {got}"
    assert planned([run(1, "#6", "a", **now)], queued, **gone)["waiting"] == [1], "self-test: a merged head's run was not waited for"
    assert planned([run(1, "#5", "a")], done, at="b", jobs="pull-request", **gone)["passed"], "self-test: what passed before the commit was replaced was not used"
    assert planned([run(1, "#5", "c", asker="by hand", **now)], {})["stale"] == [], "self-test: a run by hand was cancelled"
    assert planned([run(1, "#6", "a", **now)], {}, at="n", main="n")["stale"] == [1], "self-test: a merged commit's run was kept when main has other contents"
    assert planned([run(1, "#7", "a", **now)], {})["stale"] == [1], "self-test: a closed pull request's run was kept"
    assert planned([run(1, "#8", "a", **now)], {})["stale"] == [], "self-test: a run was cancelled for a head that could not be read"
    old = run(1, "main", "c", jobs="everything", **now)
    assert planned([old], {1: waits})["stale"] == [1], "self-test: an older commit of main that had not begun was kept"
    assert planned([old], {1: ran(settings_15={"status": "in_progress", "outcomes": {"settings": None}})})["stale"] == [], "self-test: a run of main that had begun was cancelled"
    assert planned([run(1, "main", "c", asker="asked by 1, nightly", **now)], {})["stale"] == [], "self-test: the nightly run was cancelled"
    # Runs of commits and pull requests that this repository does not have
    # (#9 is none; `gone` has no contents) are no record of a pass, are not
    # waited for, and do not stop the plan, whether they have ended or not.
    foreign = [run(1, "#9", "gone"), run(2, "main", "gone", jobs="everything"), run(3, "#9", "gone", **now), run(4, "main", "gone", jobs="everything", asker="asked by 1, nightly", **now)]
    got = planned(foreign, {number: tested(5, every=True) for number in (1, 2, 3, 4)})
    assert got == {"passed": {}, "waiting": [], "ask": "everything", "stale": []}, f"self-test: runs of another repository's commits: {got}"
    got = planned([*foreign, run(5, "#6", "a")], {number: tested(5) for number in (1, 2, 3, 4, 5)})
    assert got["ask"] == rest, f"self-test: a pass was lost among runs of another repository's commits: {got}"
    assert planned([run(1, "#5", "gone", **now)], {}, below=lambda tested, head: False)["waiting"] == [], "self-test: a run was waited for whose commit is not in the pull request of its number"
    waiting = [run(6, "main", "gone", jobs="everything", **now), run(7, "#5", "gone", **now), run(8, "#9", "gone", **now)]
    got = planned(waiting, {6: waits}, below=lambda tested, head: False)
    assert (got["stale"], got["waiting"]) == ([6, 7], []), f"self-test: which runs of another repository's commits are cancelled: {got}"
    # What is no job of the self-hosted runners says nothing.
    hosted = {**ci_job(["settings"], "macos-15", 5), "labels": ["ubuntu-latest"]}
    assert planned([run(1, "main", "a", jobs="settings-macos-15", **now)], {1: [hosted]})["passed"] == {}, "self-test: a job on GitHub's runners was read as a self-hosted one's"
    # Refused for the limit of calls, and for anything else.
    assert limited(403, {"x-ratelimit-remaining": "0", "x-ratelimit-reset": "160"}, 100) == 65
    assert limited(403, {"x-ratelimit-remaining": "0", "x-ratelimit-reset": "60"}, 100) == 5
    assert limited(429, {"retry-after": "30"}, 100) == 35
    assert limited(403, {"x-ratelimit-remaining": "9", "x-ratelimit-reset": "160"}, 100) is None, "self-test: a token without the right was waited for"
    assert limited(401, {"x-ratelimit-remaining": "0", "x-ratelimit-reset": "160"}, 100) is None
    print("self-test: what the self-hosted runners tested before is told apart from the rest")


if __name__ == "__main__":
    arguments = sys.argv[1:]
    if arguments == ["--self-test"]:
        self_test()
    elif arguments == ["--unaffected"]:
        answer, why = unaffected()
        print(f"macos-unaffected: {str(answer).lower()} ({why})", file=sys.stderr)
        print(f"macos-unaffected={str(answer).lower()}")
    elif len(arguments) == 3 and arguments[0] == "--plan" and re.fullmatch(r"[0-9a-f]{40}", arguments[1]) and arguments[2] in JOBS:
        main_plan(arguments[1], arguments[2])
    else:
        sys.exit("usage: scripts/macos-ci-plan.py --unaffected | --plan <commit> everything|pull-request | --self-test")
