#!/usr/bin/env python3
"""What the conversion measurements (quality.yml) still have to measure
(docs/ci.md, "When the measurements run").

    python3 -I -B scripts/ci-measured.py fingerprint [<commit>] [--list]
    python3 -I -B scripts/ci-measured.py plan      # for $GITHUB_OUTPUT
    python3 -I -B scripts/ci-measured.py plan-study   # the same for live-study.yml
    python3 -I -B scripts/ci-measured.py verdict   # the job `results`
    python3 -I -B scripts/ci-measured.py --self-test

**The fingerprint** of a commit is a hash over everything in it that a
measurement can depend on: the crates the measured programs are built from
(found through Cargo.lock from PROGRAMS, so a new dependency is in by
itself) with the pins of llama.cpp, the model and the readings in them, the
packages of Cargo.lock those crates use, Cargo.toml but its list of
members, and FILES: the toolchain, the scripts that fetch the pinned data,
the measuring scripts, the limits and the workflow itself. Two commits with
one fingerprint measure the same; a file nobody thought of is caught by
the self-test, which looks for what the crates and the workflow name.

**The record** that a fingerprint was measured is the run that did it, as
GitHub tells it: a successful run of quality.yml of this repository,
started by a push, by the clock or by hand, whose job COMPLETE passed. No
file, cache or artifact is trusted. The fingerprint of the commit it ran
on is computed here, from the commit; it contains quality.yml and this
script, so an equal one means that run was made of these same jobs. A run
for a pull request never counts (its workflow is the pull request's own,
and it may come from a fork), and nobody without the right to push to this
repository can start any other kind.

**The plan**: a push and a night measure what has no such record younger
than MAX_AGE; a pull request measures the dictionary lane if it changes
the fingerprint against its base; a run by hand measures what it was asked
to. Whatever goes wrong here (git, the API, a file that is not where it
was) means: measure. The live conversion study (live-study.yml) is
measured whole or not at all, by the same rules, with that workflow in the
place of quality.yml.
"""

import datetime
import hashlib
import json
import os
import re
import subprocess
import sys
import tomllib

# The programs measured, by package.
PROGRAMS = ("tsubame-cli", "tsubame-host", "tsubame-infer")
WORKFLOW = ".github/workflows/quality.yml"
STUDY_WORKFLOW = ".github/workflows/live-study.yml"
# What the measurements depend on outside the crates.
FILES = (
    ".cargo",
    ".gitattributes",
    "rust-toolchain.toml",
    # Compiled into the programs, or into their tests, from outside.
    "packaging/windows/hardening.rs",
    "packaging/windows/icon/resource.rs",
    "packaging/macos/ids.sh",
    "scripts/ci-install-rust.sh",
    "scripts/ci-measure.sh",
    "scripts/ci-measured.py",
    "scripts/ci-thresholds.py",
    "scripts/contention-summary.py",
    # Not download.sh, which these three use: how often they ask for a file
    # changes nothing measured, and they check the SHA-256 of what comes.
    "scripts/fetch-data.sh",
    "scripts/fetch-llama.sh",
    "scripts/fetch-model.sh",
)
# The names of the jobs that are the record (quality.yml).
COMPLETE = "every measurement passed"
HELDOUT = "held-out half, totals only (main only)"
# … and of live-study.yml.
STUDY = ("display policies and heuristics, measured", "the dead-end rule on whole sentences, measured")
# How old a record may be. A night measures everything again after three
# days without a run, whatever changed: the runner image, with its C++
# compiler, changes every week or two without a commit here. A push has
# longer, so that one that changes nothing measured starts nothing; it
# would only reach seven days if the nights had stopped.
MAX_AGE = {"push": datetime.timedelta(days=7), "schedule": datetime.timedelta(days=3)}
RECORDED_EVENTS = ("push", "schedule", "workflow_dispatch")


def git(*arguments):
    return subprocess.run(["git", *arguments], capture_output=True, text=True, check=True).stdout


def packages(lock, roots=PROGRAMS):
    """The packages of a parsed Cargo.lock that `roots` are built from,
    themselves included, for every system and with every feature."""
    by_name = {}
    for package in lock["package"]:
        by_name.setdefault(package["name"], []).append(package)
    found = {}
    waiting = [package for root in roots for package in by_name[root]]
    while waiting:
        package = waiting.pop()
        key = (package["name"], package["version"], package.get("source", ""))
        if key in found:
            continue
        found[key] = package
        for dependency in package.get("dependencies", []):
            # `name`, `name version` or `name version (source)`.
            name, *rest = dependency.split(" ")
            matching = [p for p in by_name[name] if not rest or p["version"] == rest[0]]
            if not matching:
                raise ValueError(f"Cargo.lock names {dependency}, which is not in it")
            waiting += matching
    return [found[key] for key in sorted(found)]


def manifest(text):
    """The workspace's Cargo.toml without its lists of members: a crate
    added beside the measured ones changes nothing in them."""
    parsed = tomllib.loads(text)
    for key in ("members", "exclude"):
        parsed.get("workspace", {}).pop(key, None)
    return parsed


def inputs(commit, workflow=WORKFLOW):
    """Everything the fingerprint is made of, one line each."""
    show = lambda path: git("show", f"{commit}:{path}")  # noqa: E731
    used = packages(tomllib.loads(show("Cargo.lock")))
    crates = [f"crates/{package['name']}" for package in used if "source" not in package]
    lines = []
    for path in (*crates, *FILES, workflow):
        tree = git("ls-tree", "-r", "--full-tree", commit, "--", path).splitlines()
        if not tree and path in crates:
            raise ValueError(f"no {path} in {commit}: a crate that is not where its name says")
        lines += tree or [f"absent {path}"]
    lines += [json.dumps(package, sort_keys=True) for package in used]
    lines.append(json.dumps(manifest(show("Cargo.toml")), sort_keys=True))
    return lines


def fingerprint(commit, workflow=WORKFLOW):
    return hashlib.sha256("\n".join(inputs(commit, workflow)).encode()).hexdigest()


# ----- the record -------------------------------------------------------------


def api(path):
    """One answer of GitHub's API, by the gh of the runner."""
    return json.loads(subprocess.run(["gh", "api", path], capture_output=True, text=True, check=True).stdout)


def runs_of(repository, since, ask=api, workflow=WORKFLOW):
    """The successful runs that can be a record, the newest first."""
    runs = []
    for event in RECORDED_EVENTS:
        answer = ask(
            f"repos/{repository}/actions/workflows/{workflow.rsplit('/', 1)[1]}/runs"
            f"?event={event}&status=success&created=%3E%3D{since:%Y-%m-%dT%H:%M:%SZ}&per_page=100"
        )
        for run in answer["workflow_runs"]:
            if (
                run["event"] == event
                and run["conclusion"] == "success"
                and run["head_repository"] is not None
                and run["head_repository"]["id"] == run["repository"]["id"]
            ):
                runs.append(run)
    return sorted(runs, key=lambda run: run["created_at"], reverse=True)


def record(repository, wanted, mine, since, ask=api, of=fingerprint, workflow=WORKFLOW):
    """For each job name of `wanted`, the newest run since `since` in which
    it passed on a commit with the fingerprint `mine`, if there is one."""
    found = {}
    known = {}
    for run in runs_of(repository, since, ask, workflow):
        commit = run["head_sha"]
        if commit not in known:
            try:
                known[commit] = of(commit, workflow)
            except (OSError, ValueError, KeyError, subprocess.CalledProcessError):
                # A commit this clone does not have (of a branch that is
                # gone), or one without a file the fingerprint needs: not a
                # record.
                known[commit] = None
        if known[commit] != mine:
            continue
        jobs = ask(f"repos/{repository}/actions/runs/{run['id']}/jobs?per_page=100")["jobs"]
        passed = {job["name"] for job in jobs if job["conclusion"] == "success"}
        for name in wanted:
            if name in passed:
                found.setdefault(name, run)
        if len(found) == len(wanted):
            break
    return found


# ----- the plan ---------------------------------------------------------------

# What quality.yml reads: whether to run the dictionary lane's benchmarks,
# the neural lane's measurements in one process and through the host, the
# held-out half; and whether that is everything (the name of `results`).
EVERYTHING = {"benchmarks": True, "in-process": True, "through-host": True, "held-out": False, "complete": True}
NOTHING = dict.fromkeys(EVERYTHING, False)


def by_hand(measure):
    """What a run by hand asked for. Never the held-out half."""
    if measure in ("", "both"):
        return dict(EVERYTHING)
    if measure in ("in-process", "through-host"):
        return {**NOTHING, "benchmarks": measure == "in-process", measure: True}
    # contention and analysis are jobs of their own.
    return dict(NOTHING)


def by_record(on_main, found):
    """What a push or a night has to measure, from the record."""
    # The held-out half is measured on pushes to main and nowhere else.
    held_out = on_main and HELDOUT not in found
    if COMPLETE in found:
        # The dictionary lane's benchmarks hold a part of the held-out half.
        return {**NOTHING, "benchmarks": held_out, "held-out": held_out}
    return {**EVERYTHING, "held-out": held_out}


def plan(environment, ask=api, of=fingerprint, now=None):
    """(what to measure, why) for this run."""
    event = environment.get("GITHUB_EVENT_NAME", "")
    if event == "workflow_dispatch":
        measure = environment.get("MEASURE", "")
        return by_hand(measure), f"asked for by hand: {measure or 'both'}"
    if event == "pull_request":
        parents = git("rev-list", "--parents", "-n", "1", "HEAD").split()
        if len(parents) != 3:
            return {**NOTHING, "benchmarks": True}, "HEAD is not the merge of a pull request into its base"
        changed = of("HEAD", WORKFLOW) != of(parents[1], WORKFLOW)
        return {**NOTHING, "benchmarks": changed}, (
            "the pull request changes what is measured" if changed else "the pull request changes nothing measured"
        )
    on_main = event == "push" and environment.get("GITHUB_REF") == "refs/heads/main"
    wanted = [COMPLETE, *([HELDOUT] if on_main else [])]
    found, why = measured(environment, wanted, WORKFLOW, ask, of, now)
    return by_record(on_main, found), why


def measured(environment, wanted, workflow, ask, of, now):
    """(the jobs of `wanted` that have a record, what to say about it)."""
    event = environment["GITHUB_EVENT_NAME"]
    now = now or datetime.datetime.now(datetime.timezone.utc)
    mine = of("HEAD", workflow)
    found = record(environment["GITHUB_REPOSITORY"], wanted, mine, now - MAX_AGE[event], ask, of, workflow)
    why = [f"fingerprint {mine[:16]}"]
    for name in wanted:
        run = found.get(name)
        why.append(
            f"\"{name}\": " + (f"{run['html_url']} ({run['event']}, {run['created_at']})" if run
                               else f"no run on this fingerprint in the last {MAX_AGE[event].days} days")
        )
    return found, "; ".join(why)


def plan_study(environment, ask=api, of=fingerprint, now=None):
    """(what to measure, why) for a run of live-study.yml."""
    if environment.get("GITHUB_EVENT_NAME") == "workflow_dispatch":
        return {"study": True}, "asked for by hand"
    found, why = measured(environment, STUDY, STUDY_WORKFLOW, ask, of, now)
    return {"study": len(found) < len(STUDY)}, why


def in_doubt(environment):
    """What to measure when it cannot be told what is left."""
    event = environment.get("GITHUB_EVENT_NAME", "")
    on_main = event == "push" and environment.get("GITHUB_REF") == "refs/heads/main"
    return {**NOTHING, "benchmarks": True} if event == "pull_request" else {**EVERYTHING, "held-out": on_main}


def print_plan(plan, otherwise):
    try:
        answer, why = plan(os.environ)
    except Exception as error:  # noqa: BLE001 - whatever it is, measure
        answer = otherwise
        detail = (getattr(error, "stderr", "") or "").strip()
        why = f"could not tell, so everything is measured: {type(error).__name__}: {error} {detail}".strip()
        print(f"::warning title=What to measure::{why}".replace("\n", " "), file=sys.stderr)
    for name, wanted in answer.items():
        print(f"{name}={str(wanted).lower()}")
    asked = [name for name, wanted in answer.items() if wanted and name != "complete"]
    text = f"To measure: {', '.join(asked) or 'nothing'} ({why})"
    print(text, file=sys.stderr)
    if os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as summary:
            summary.write(text + "\n")
    return 0


# ----- the verdict --------------------------------------------------------------


def verdict(needs):
    """(passed, lines) for the `needs` context of the job `results`: every
    job the plan asked for passed, and no other ran."""
    told = needs.get("plan") or {}
    wanted = {name: text == "true" for name, text in (told.get("outputs") or {}).items()}
    through_host = wanted.get("through-host", True)
    neural = wanted.get("in-process", True) or through_host
    held_out = wanted.get("held-out", True)
    expected = {
        "plan": True,
        "benchmarks": wanted.get("benchmarks", True),
        "build": neural or held_out,
        "measure": neural,
        "heldout": held_out,
        "measure-last": through_host,
    }
    lines = []
    passed = set(needs) == set(expected)
    if not passed:
        lines.append(f"the jobs are {sorted(needs)}, where {sorted(expected)} are known")
    for job, runs in expected.items():
        result = (needs.get(job) or {}).get("result")
        right = result == ("success" if runs else "skipped")
        lines.append(f"{job}: {result}" + ("" if right else f", where {'success' if runs else 'skipped'} is needed"))
        passed = passed and right
    return passed, lines


def print_verdict():
    try:
        passed, lines = verdict(json.loads(os.environ.get("NEEDS", "")))
    except (ValueError, AttributeError) as error:
        passed, lines = False, [f"the needs context cannot be read: {error}"]
    print("\n".join(lines))
    return 0 if passed else 1


# ----- the self-test --------------------------------------------------------------


def self_test_lock():
    lock = tomllib.loads("""
[[package]]
name = "tsubame-cli"
version = "1"
dependencies = ["core", "both 2"]
[[package]]
name = "core"
version = "1"
dependencies = ["leaf"]
[[package]]
name = "both"
version = "1"
source = "registry"
dependencies = ["unused"]
[[package]]
name = "both"
version = "2"
source = "registry"
[[package]]
name = "leaf"
version = "1"
source = "registry"
dependencies = ["core"]
[[package]]
name = "unused"
version = "1"
""")
    names = [(package["name"], package["version"]) for package in packages(lock, ("tsubame-cli",))]
    assert names == [("both", "2"), ("core", "1"), ("leaf", "1"), ("tsubame-cli", "1")], names
    assert manifest('[workspace]\nmembers = ["a"]\n[profile.release]\nlto = "thin"\n') == manifest(
        '[workspace]\nmembers = ["a", "b"]\nexclude = ["fuzz"]\n[profile.release]\nlto = "thin"\n'
    )
    assert manifest('[profile.release]\nlto = "thin"\n') != manifest('[profile.release]\nlto = false\n')


def self_test_record():
    repository, fork = {"id": 1}, {"id": 2}
    now = datetime.datetime(2026, 12, 23, tzinfo=datetime.timezone.utc)

    def run(number, event="push", commit="same", home=repository, conclusion="success"):
        return {
            "id": number, "event": event, "head_sha": commit, "head_repository": home, "repository": repository,
            "conclusion": conclusion, "created_at": f"2026-12-{number:02}T00:00:00Z", "html_url": f"run {number}",
        }

    def asked(runs, jobs):
        def ask(path):
            if "/jobs" in path:
                number = int(re.search(r"/runs/(\d+)/jobs", path)[1])
                return {"jobs": [{"name": name, "conclusion": result} for name, result in jobs[number]]}
            # GitHub filters by event; an answer that did not is refused.
            return {"workflow_runs": runs}
        return ask

    everything = [(COMPLETE, "success"), (HELDOUT, "success")]
    of = lambda commit, workflow: {"same": "f", "HEAD": "f", "other": "g"}[commit] + workflow  # noqa: E731
    push = {"GITHUB_EVENT_NAME": "push", "GITHUB_REF": "refs/heads/main", "GITHUB_REPOSITORY": "o/r"}
    night = {"GITHUB_EVENT_NAME": "schedule", "GITHUB_REF": "refs/heads/main", "GITHUB_REPOSITORY": "o/r"}

    def answer(environment, runs, jobs):
        return plan(environment, asked(runs, jobs), of, now)[0]

    full = {**EVERYTHING, "held-out": True}
    assert answer(push, [], {}) == full, "nothing measured yet"
    assert answer(push, [run(1)], {1: everything}) == NOTHING, "measured by a push"
    assert answer(night, [run(1)], {1: everything}) == NOTHING, "a night after a push"
    # A run by hand on a branch before the merge: only the held-out half is left.
    dispatched = [run(1, "workflow_dispatch")]
    left = {**NOTHING, "benchmarks": True, "held-out": True}
    assert answer(push, dispatched, {1: [(COMPLETE, "success"), (HELDOUT, "skipped")]}) == left
    assert answer(night, dispatched, {1: [(COMPLETE, "success"), (HELDOUT, "skipped")]}) == NOTHING
    for what, runs, jobs in (
        ("another fingerprint", [run(1, commit="other")], {1: everything}),
        ("a commit this clone does not have", [run(1, commit="unknown")], {1: everything}),
        ("a pull request's run", [run(1, "pull_request")], {1: everything}),
        ("a fork's run", [run(1, home=fork)], {1: everything}),
        ("a run of a deleted fork", [run(1, home=None)], {1: everything}),
        ("a run that failed", [run(1, conclusion="failure")], {1: everything}),
        ("a run that measured nothing", [run(1)], {1: [("what to measure", "success"), (COMPLETE, "skipped")]}),
        ("a run by hand of one part", [run(1, "workflow_dispatch")], {1: [("the measurements asked for passed", "success")]}),
    ):
        assert answer(push, runs, jobs) == full, f"self-test: {what} was taken for a record"
        assert answer(night, runs, jobs) == EVERYTHING, f"self-test: {what} was taken for a record at night"
    # An older run is found behind newer ones that measured nothing.
    assert answer(push, [run(3), run(2), run(1)], {3: [], 2: [(HELDOUT, "success")], 1: [(COMPLETE, "success")]}) == NOTHING
    since = []
    plan(night, lambda path: since.append(path) or {"workflow_runs": []}, of, now)
    assert all("created=%3E%3D2026-12-20T00:00:00Z" in path for path in since) and len(since) == 3, since

    for measure in ("both", "in-process", "through-host", "contention", "analysis"):
        assert not by_hand(measure)["held-out"], "self-test: a run by hand measures the held-out half"
        assert by_hand(measure)["complete"] == (measure == "both")
    assert answer({**push, "GITHUB_REF": "refs/heads/branch"}, [], {}) == EVERYTHING, "the held-out half off main"
    assert not any(by_hand("contention").values()) and by_hand("through-host")["through-host"]

    def study(environment, *arguments):
        return plan_study(environment, asked(*arguments), of, now)[0]["study"]

    passed = [(name, "success") for name in STUDY]
    for environment in (push, night):
        assert study(environment, [], {}) and not study(environment, [run(1)], {1: passed})
        assert study(environment, [run(1)], {1: passed[:1]}), "half of the study was taken for all of it"
        assert study(environment, [run(1)], {1: everything}), "quality.yml was taken for the study"
    assert study({**night, "GITHUB_EVENT_NAME": "workflow_dispatch"}, [run(1)], {1: passed}), "asked for by hand"


def self_test_verdict():
    def needs(**results):
        outputs = {name: str(wanted).lower() for name, wanted in results.pop("outputs").items()}
        return {"plan": {"result": "success", "outputs": outputs}, **{job: {"result": r} for job, r in results.items()}}

    night = needs(outputs=EVERYTHING, benchmarks="success", build="success", measure="success", heldout="skipped", **{"measure-last": "success"})
    push = needs(outputs={**EVERYTHING, "held-out": True}, benchmarks="success", build="success", measure="success", heldout="success", **{"measure-last": "success"})
    rest = needs(outputs={**NOTHING, "benchmarks": True, "held-out": True}, benchmarks="success", build="success", measure="skipped", heldout="success", **{"measure-last": "skipped"})
    for good in (night, push, rest):
        assert verdict(good)[0], verdict(good)
    for what, bad in {
        "a failed measurement": {**night, "measure": {"result": "failure"}},
        "a skipped measurement": {**night, "measure": {"result": "skipped"}},
        "a failure on the fourth runner": {**night, "measure-last": {"result": "failure"}},
        "a skipped held-out half": {**push, "heldout": {"result": "skipped"}},
        "a held-out half nobody asked for": {**night, "heldout": {"result": "success"}},
        "a cancelled build": {**push, "build": {"result": "cancelled"}},
        "a plan that failed": {**push, "plan": {"result": "failure", "outputs": {}}},
        "a job it does not know": {**push, "more": {"result": "success"}},
        "a job that is gone": {job: about for job, about in push.items() if job != "measure"},
    }.items():
        assert not verdict(bad)[0], f"self-test: {what} passed"


def outside(crate, sources):
    """The files outside `crate` that its sources compile in, by path."""
    found = set()
    for path, text in sources:
        for named in re.findall(r'(?:include_str!\(|include_bytes!\(|include!\(|#\[path\s*=)\s*"([^"]+)"', text):
            target = os.path.normpath(os.path.join(os.path.dirname(path), named))
            if not target.startswith(crate + "/"):
                found.add(target)
    return found


def self_test_covered():
    """The fingerprint covers what the measured crates and the workflow
    name, in this checkout."""
    assert outside("crates/a", [("crates/a/build.rs", '#[path = "../../packaging/x.rs"]\ninclude_str!("b.tsv")')]) == {"packaging/x.rs"}
    with open("Cargo.lock", "rb") as file:
        crates = [f"crates/{package['name']}" for package in packages(tomllib.load(file)) if "source" not in package]
    named = set()
    for crate in crates:
        assert os.path.isfile(f"{crate}/Cargo.toml"), f"no {crate}"
        for directory, _, files in os.walk(crate):
            sources = [os.path.join(directory, name) for name in files if name.endswith(".rs")]
            named |= outside(crate, [(path, open(path, encoding="utf-8").read()) for path in sources])
    workflow = open(WORKFLOW, encoding="utf-8").read()
    study = open(STUDY_WORKFLOW, encoding="utf-8").read()
    for text in (workflow, study, open("scripts/ci-measure.sh", encoding="utf-8").read()):
        # What it runs, not what its comments point to.
        text = "\n".join(line for line in text.splitlines() if not line.lstrip().startswith("#"))
        named |= set(re.findall(r"(?<![\w.-])(?:scripts|crates|packaging)/[\w./-]*\w", text))
    covered = (*crates, *FILES)
    missing = sorted(path for path in named if not any(path == known or path.startswith(known + "/") for known in covered))
    assert not missing, f"not in the fingerprint (FILES in scripts/ci-measured.py): {missing}"
    for name in (COMPLETE, HELDOUT):
        assert name in workflow, f"no job of {WORKFLOW} is called \"{name}\""
    for name in STUDY:
        assert f"what: {name}\n" in study, f"no job of {STUDY_WORKFLOW} is called \"{name}\""
    handed_over = [step for step in workflow.split("\n      - ") if "actions/upload-artifact@" in step and "name: quality-" in step]
    assert len(handed_over) == 3, f"{len(handed_over)} steps hand something over, where 3 are known"
    for step in handed_over:
        assert "\n          overwrite: true" in step, f"a re-run would leave the old result beside its own: {step.splitlines()[0]}"
    for output in EVERYTHING:
        assert f"steps.plan.outputs.{output} " in workflow, f"{WORKFLOW} does not pass on `{output}`"


def main(arguments):
    if arguments == ["--self-test"]:
        self_test_lock()
        self_test_record()
        self_test_verdict()
        self_test_covered()
        print("self-test: the fingerprint covers what is measured, and only a full run of our own is a record")
        return 0
    if arguments[:1] == ["fingerprint"]:
        rest = [argument for argument in arguments[1:] if argument != "--list"]
        commit = rest[0] if rest else "HEAD"
        if "--list" in arguments:
            print("\n".join(inputs(commit)))
        print(fingerprint(commit))
        return 0
    if arguments == ["plan"]:
        return print_plan(plan, in_doubt(os.environ))
    if arguments == ["plan-study"]:
        return print_plan(plan_study, {"study": True})
    if arguments == ["verdict"]:
        return print_verdict()
    print(__doc__.split("\n\n")[1], file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
