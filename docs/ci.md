# What CI runs, and when it fails

[CONTRIBUTING.md](../CONTRIBUTING.md) says which change asks for which run.
This page has the details: what each workflow runs on which event, the limits
that make a measuring run fail, and what those limits cannot see.

## Which workflow runs when

| Workflow | Pull request | Push to `main` | Every night (UTC) | By hand |
| --- | --- | --- | --- | --- |
| `Checks` (`checks.yml`) | everything ([below](#the-checks-a-merge-waits-for)) | everything, and saves its builds for pull requests | 17:29 | yes |
| `CI` (`ci.yml`) | the neural crates' tests on Linux | the same | 17:41, the same | yes |
| `Conversion quality` (`quality.yml`) | the dictionary lane's benchmarks, when the pull request changes what is measured | what no earlier run measured on the same inputs ([below](#when-the-measurements-run)); the held-out half of the evaluation set here only | 17:35, the same without the held-out half; everything after three days without a run | `-f measure=both`, `in-process` or `through-host`: that, whatever was measured before; `contention`, optionally with `-f compare=<ref>`: only typing beside busy threads ([below](#the-lane-beside-busy-threads)); `analysis`: the dev sets sentence by sentence, with one setting changed at a time, kept as an artifact, no limits |
| `Windows frontend` (`windows.yml`) | everything, unless nothing it tests changed or the same contents passed on `main` ([below](#what-windows-does-not-test-again)) | the same | 18:23, everything | everything; with `-f compare=<ref>` or `-f compare-live=true` also keys timed ([below](#key-handling-in-the-windows-text-service)); `-f repeat-delete=N` and `-f read-dump=<artifact number>` are for a program that stopped answering ([below](#a-program-that-stops-answering)) |
| `Live conversion study` (`live-study.yml`) | | when the display policy, the verifier or the simulation changes, unless a run measured the same inputs | 17:53, by the same rule | yes |
| `Fuzz` (`fuzz.yml`) | 60 s per target, up to four targets a job, when the protocol code, the host, the import or the updater changes | | 18:07, 600 s per target | `-f seconds=N -f targets="..."` |
| `macOS` (`macos.yml`) | | | 17:17 | yes; `-f only=frontend` or `settings`: only those jobs ([macos-frontend.md](macos-frontend.md)) |
| `macOS checks` (`macos-gate.yml`) | when `MACOS_CHECKS` is set and something the macOS jobs read changed: the macOS 26 jobs ([below](#the-macos-checks)) | when `MACOS_CHECKS` is set: all macOS jobs that have not passed with the same contents | 19:07, everything, when `MACOS_CHECKS` is `mac` or `trial` | `-f path=mac` or `hosted`, `-f fresh=true` |
| `Release` (`release.yml`) | | | | only: on `main` or a tag `v*` a trial or a release; on another branch a rehearsal with stand-in credentials ([release.md](release.md)) |
| `Pages` (`pages.yml`) | | when `site/` or the workflow changes: publishes the official site ([site.md](site.md)) | | yes, from `main` only |

GitHub starts the nightly runs when it has room, which can be hours later.

`ci.yml` runs the same job on every event. How well and how fast tsubame
converts is measured by `quality.yml`, and no merge waits for it.

### The checks a merge waits for

`checks.yml` has every check of the code that Linux can make, in three jobs:

| Job | What it runs |
| --- | --- |
| `tests (Linux)` | every test of the workspace, with those that need a second user, and the documentation's |
| `fmt, clippy (Linux, Windows, macOS)` | formatting; clippy for Linux, 64-bit and 32-bit Windows and macOS, which needs none of those systems because it links nothing |
| `rules, licenses, docs, oldest Rust` | the workflows' rules ([`scripts/check-workflows.py`](../scripts/check-workflows.py)) and the scripts' self-tests; the links between the documents and those of the site ([`scripts/check-links.py`](../scripts/check-links.py)); that the site's window shows what its recording holds ([`scripts/site-recording.py`](../scripts/site-recording.py)); that the Windows icon is what `scripts/make-icon.py` draws; the COM declarations against Microsoft's bindings; cargo-deny; that the engine host does not link the model's runtime; `cargo doc`; `cargo check` with the oldest supported Rust |

They are meant to end within a minute of a push. A job that `needs:` another
waits for a runner twice, so each of the three starts by itself and is itself
the check.

The tests run through [`scripts/ci-test.py`](../scripts/ci-test.py): the test
programs `cargo test` would run one after another, eight at a time, because
most of them wait more than they compute. A program that fails does not stop
the others. Two are treated apart: the inference worker's
(`crates/tsubame-ipc/tests/worker.rs`) looks at what every program of the
user has registered with the system, so it runs alone first; the neural
lane's (`crates/tsubame-host/tests/neural.rs`) runs its tests one after
another, so each gets a process of its own. A new test program needs nothing:
Cargo names it, and it is run.

Beside seven others, a test can wait its turn for hundreds of milliseconds.
So a test that expects an answer waits long for it (20 seconds in most), also
where the product has a short deadline for a user who is typing. A test of a
deadline has something in it that never answers, or tells the code the time.

`check-links.py` does not fetch external links. Run it before pushing a
change to the documents or the site: `python3 -I -B scripts/check-links.py`.
For the site there is one more, `scripts/site-recording.py --check`
([site.md](site.md#the-recordings)).

#### Build caches

These are `checks.yml`'s. A push to `main` builds from nothing and saves what
it built; a pull request restores the newest of those and saves nothing;
every other run of the workflow uses none. So no pull request can change what
`main` or another pull request builds from, and an error such a cache could
hide shows on `main`. `scripts/check-workflows.py` holds the steps to that. A
job of the same workflow deletes `main`'s older builds, so that they do not
push the models and the data out of the 10 GB GitHub keeps for the repository.
The other workflows keep downloads and the compiled llama.cpp in caches, on
`main` too; a release uses none ([release-ci.md](release-ci.md#caches)).

Cargo decides by file times what to build again, and a checkout makes every
file new. [`scripts/ci-build-cache.py`](../scripts/ci-build-cache.py) notes
the content of every file a build was made from, and gives the files that
still have that content an old time. Without the note everything is built.

The toolchain is not cached. When the runner's image already has the version
`rust-toolchain.toml` names, the three jobs use it
(`scripts/ci-install-rust.sh --from-image`). No other workflow does.

#### The ruleset

A ruleset on `main` requires three checks of a merge, the three jobs above by
their names:

- `tests (Linux)`
- `fmt, clippy (Linux, Windows, macOS)`
- `rules, licenses, docs, oldest Rust`

None of them has an `if:` or a `needs:`, because GitHub counts a check that
is skipped as passed. Each is a job's `name:` written without an expression,
because a skipped job reports its name as written and the check would never
come. `scripts/check-workflows.py` holds the jobs to both; renaming one means
changing the ruleset and the list in that script together. The commit status
`macOS` is not a job, and not in that list.

No merge waits for Windows: what fails there stands on `main`'s commit, and
on the next ones with the same contents, until it passes
([below](#what-windows-does-not-test-again)).

### Downloads

A release restores no cache, so it needs every server it takes something from
while it runs. Two things keep a server that is out of reach for a moment
from stopping it.

**What is built is not measured.** The builds of the Windows and macOS
packages call `scripts/fetch-data.sh --no-knbc`, and on macOS `--no-ajimee`
too: the evaluation data goes into no package. On Windows AJIMEE-Bench stays,
because the tests time the installed model with its sentences.

**What may pass is asked for again.** The fetching scripts and the steps that
download a tool use [`scripts/download.sh`](../scripts/download.sh):

| What happens | What it does |
|---|---|
| 408, 429, any 5xx; the host not found or not reached; a transfer that breaks off, or brings under 1,000 bytes a second for a minute | up to six tries, 5, 10, 20, 40 and 80 seconds apart, or as long as the server asks for (`Retry-After`) where that is longer |
| the waits of one script come to more than 600 seconds, or the server asks for more than is left | stops there |
| any other answer (404, 403), a certificate that does not check, a file that is too large | stops at once |
| other contents than the pinned SHA-256 | stops at once: the script that asked for the file checks it |

`curl --retry` does not do that: it counts no broken transfer, and in some
versions not a 429 over HTTP/2 either. `scripts/ci-download-test.py` tries
all of this against a local server. Not covered: rustup and Cargo, which ask
again by themselves, and `fetch-model.ps1` of the Windows package, which asks
once.

### Pull requests that change only documentation

A pull request that changes nothing but Markdown at the top of the repository
or under `docs/`, and the site (`site/`), has no code to build or test. The
first step of `ci.yml`'s job finds that out
([`scripts/ci-docs-only.py`](../scripts/ci-docs-only.py)) from the merge
GitHub makes of the pull request into its base, and the job's other steps are
left out. So is everything `windows.yml` builds and tests, for which
documentation does not count. `checks.yml` runs whole.

Anything else changed, a file deleted, or an answer the script cannot give,
and everything runs. The step runs on pull requests only: the merge into
`main` runs all of `ci.yml`. `scripts/check-workflows.py` keeps it that way.

## When the measurements run

Most merges change nothing the measurements depend on. `quality.yml`
therefore begins with the job `what to measure`
([`scripts/ci-measured.py`](../scripts/ci-measured.py)), and measures only
what is new.

**The fingerprint** of a commit is a hash over what a measurement can depend
on: the crates the measured programs are built from (found through
`Cargo.lock`), with the pins of llama.cpp and the model in them, and the
packages they use; `Cargo.toml` but its list of members; `.cargo/`; the
toolchain; the scripts that fetch the pinned data; the measuring scripts and
the limits; and `quality.yml`. Whole crates count: where it is not certain
that a file changes nothing, it is measured. The script's self-test fails if
one of these crates or the workflow names a file that is not in the
fingerprint. `python3 -I scripts/ci-measured.py fingerprint --list` prints it
all.

**What counts as measured** is a run of `quality.yml` in which the job `every
measurement passed` passed, on a commit with the same fingerprint, as
GitHub's API tells it; the fingerprint is computed again from that commit,
and nothing is read from a file, a cache or an artifact. Runs for pull
requests never count: their workflow is the pull request's own, and it may
come from a fork. A run that failed does not count, so what failed is
measured again by the next push.

| Event | What is measured |
|---|---|
| Push to `main` | what has no such run in the last seven days. After a run by hand on the branch before the merge, with the same inputs: the held-out half only |
| Every night | the same, but for the held-out half; everything if the last such run is older than three days, because the runner's image, with the C++ compiler that builds llama.cpp, changes without a commit |
| Pull request | the dictionary lane's benchmarks, if the fingerprint of the merge differs from the base's. The neural lane is measured by hand on the branch ([CONTRIBUTING.md](../CONTRIBUTING.md)) |
| By hand | what is asked for, always. Never the held-out half |

If the question cannot be answered (git, the API, a crate that is not where
its name says), everything the event can measure is measured, and the run's
page has a warning.

**If a limit trips by chance**, measure that one thing again, once: open the
job that measured it on the run's page and choose "Re-run job" (or `gh run
rerun --job <id>`). Only that measurement and `every measurement passed` run
again, and if they pass, the run is a record like any other. It has to be
within a day, while the programs are kept. "Re-run failed jobs" is not enough
where only `every measurement passed` failed: it would read the same figures
again.

The live conversion study follows the same rules, whole or not at all, with
`live-study.yml` in the place of `quality.yml`.

### The measuring jobs

One job builds the programs and the dictionary and hands them to the others
(an artifact, kept for a day), and each measurement is a job of its own
(`scripts/ci-measure.sh`). What holds for every change to them:

* **A timing has the runner to itself.** Only accuracy, which does not depend
  on speed, is measured side by side.
* **What is compared is measured on one runner**: the host and one process
  sentence by sentence; the lane and a connection without it beside the same
  busy threads; one, two and four inference threads.
* **Accuracy and learning are not split by sentence.** The inference process
  reuses what it computed for one reading for the next, which reaches the
  last digits of the scores: a set measured in parts gives a few sentences
  another first candidate. The same sentences in the same order give the same
  answers every time.
* **The held-out half is measured on pushes to `main` only, totals only**
  ([evaluation.md](evaluation.md)), with verification in a job of its own.
  It is not in the artifact. `scripts/check-workflows.py` fails CI if a step
  reads it on any other event or prints more than totals.

The job `results` checks every limit of the neural lane in one place, puts
what the jobs printed in its summary, and fails if a job that was to measure
did not pass.

## Runners

Every job of every workflow here runs on GitHub's hosted runners;
`scripts/check-workflows.py` refuses any other `runs-on`. The self-hosted
runners of [the macOS checks](#the-macos-checks) are not attached to this
repository.

GitHub limits how many jobs run at the same time ([its
limits](https://docs.github.com/en/actions/reference/limits)), so every run,
from every pull request, branch and `main`, shares the runners with the
others. A job beyond the limit waits until one ends, a job of a few seconds
like any other, and what needs it waits after it. So:

* what takes seconds is a step of a job that runs anyway, unless several jobs
  wait for its answer;
* the fuzzing of a pull request runs up to four targets in a job, one after
  the other, instead of a job per target;
* each job of the Windows tests belongs to a group (`concurrency:`) that runs
  one job at a time, over all pull requests and `main` together. There are
  two sets of six groups, so that two pull requests do not wait for each
  other; a run takes its turns in one of them, by its number. A release waits
  for nobody;
* the measurements of `quality.yml`, which nobody waits for, hold **four
  runners at most**, however many pushes come. The runs that measure take
  turns, the live conversion study among them. In a run, the matrix `measure`
  has three jobs at a time, and the fourth runner has the jobs of the group
  `quality-fourth`, one after the other. A run by hand of `contention` has
  four runners for itself.

A group that must drop nothing has `queue: max`, which lets up to 100 jobs
wait in order. By default GitHub keeps one waiting and cancels it when
another comes: its tests would never run. `scripts/check-workflows.py`
refuses a job's `concurrency:` that has neither `queue: max` nor, for a job
that is to be cancelled, `cancel-in-progress:`.

## The macOS checks

`macos.yml` holds the macOS jobs, on GitHub's runners: the tests of the
workspace, the neural lane, the frontend, the settings app and the testers'
package ([macos-frontend.md](macos-frontend.md)). It runs every night and by
hand, a release calls it, and so can `macos-gate.yml`. It does not run on
pushes and pull requests by itself: a macOS job that gets no hosted runner is
cancelled without a step having run, which says nothing about the code.

`macos-gate.yml` gives pushes to `main` and pull requests their macOS checks.
It can ask another repository, which has self-hosted macOS runners, to run
them, and take the result back as a commit status. No self-hosted runner is
attached to this repository, because a pull request from a fork can change a
workflow and would run its own code on that machine. For the same reason no
pull request from a fork is sent there: a maintainer reads it and pushes its
commits to a branch of this repository to have them tested. Three settings:

| Setting | What it says |
|---|---|
| variable `MACOS_CHECKS` | empty: nothing runs. `trial`: the self-hosted runners, reported as `macOS (self-hosted)`, for information. `mac`: the self-hosted runners, reported as `macOS` too; GitHub's runners (`macos.yml`) when those do not take the run. `hosted`: GitHub's runners, reported as `macOS`. `off`: nothing runs, and `macOS` is posted as passed, described as not checked |
| secret `MACOS_CI_REPOSITORY` | the repository, as `owner/name`, whose self-hosted runners take the jobs. Empty: nothing is asked there; with `mac` GitHub's runners do the work (at night, `macos.yml`'s own run), with `trial` nothing runs |
| secret `MACOS_CI_DISPATCH` | a token that may start, read and cancel workflow runs of that repository. Missing or expired: GitHub's runners with `mac`, nothing with `trial` |

The repository is a secret so that GitHub masks its name in the public logs.
`scripts/check-workflows.py` keeps the two secrets to one step of the gate.

**What runs.** A pull request gets the jobs on macOS 26, unless it changes
nothing the macOS jobs read; a push to `main` gets all of them. The
self-hosted runners check the commit out and run its own steps, the same
scripts `macos.yml` runs. A job that passed there within seven days on the
same contents is not asked for again
([`scripts/macos-ci-plan.py`](../scripts/macos-ci-plan.py)); every night all
of them are.

**The statuses.** `failure` means that a step failed, `error` that it could
not be tested, a step that had to be skipped among it: `macOS` does not pass
on steps that did not run. When a job on GitHub's runners got none in time,
the others still count: `macOS` is `failure` if one of them failed, and
`error` otherwise. The exceptions say so in its description: `off`,
and a pull request that changes nothing the macOS jobs read. A merge does not
wait for `macOS`: it is not one of the [required checks](#the-ruleset).

**The fallback.** When the self-hosted runners do not take a run in time, the
gate calls `macos.yml` instead (not at night, when `macos.yml` has a run of
its own). If they stop in the middle of a run, start it by hand:
`gh workflow run macos-gate.yml -f path=hosted`.

**The steps.** Each `scripts/macos-ci/<job>.sh` has a table of its steps with
their conditions, time limits and needs (`scripts/macos-ci/lib.sh` explains
the columns); `scripts/check-workflows.py` holds `macos.yml` to the tables.
To change a step, change its function, and its row when its condition or
limit changes. Many steps install, sign, load or remove things on the
machine, so on your own Mac run single steps (`scripts/macos-ci/<job>.sh
<step>`), not `all`, and not the step marked `trust` in the tables
(`release-sign`): the Mac goes on trusting certificates made for the test.

A release never depends on the self-hosted runners: `release.yml` calls
`macos.yml` on GitHub's ([release-ci.md](release-ci.md)).

## Limits

Every figure below is checked by a "Thresholds" step of `quality.yml`
([`scripts/ci-thresholds.py`](../scripts/ci-thresholds.py); `--list` prints
each limit with a figure CI recorded, for comparison), or by the measuring
step itself where the table says so. When one fails, an error annotation at
the top of the run's page names the measurement, the figure, the limit and
the distance between them, and the job's summary has a line such as
"2 of 12 thresholds FAILED". Some of the limits are also given to `tsubame
bench` (`--fail-under`), which stops the step at the failure itself; change
both together.

Accuracy and learning are measured without a time limit and do not depend on
the processor: a change either moves them or it does not. Latency varies from
runner to runner.

### Dictionary lane (`accuracy + latency benchmarks`, also on pull requests)

| Measurement | Limit | What it guards |
| --- | --- | --- |
| AJIMEE-Bench, top-1 | at least 53% | accuracy without a model |
| KNB corpus dev, top-1 | at least 46% | the same, on the larger set |
| KNB corpus dev, right up to spelling ([benchmarks.md](benchmarks.md)) | at least 71.5% | the same, with other spellings of the same words accepted |
| KNB corpus held-out, top-1 (`main` only) | at least 48% | that what was tuned on dev holds on text nobody looked at |
| Learning from commits, KNB dev: gain of learning + class | at least +2.5 points | that commits teach the dictionary lane something |
| Reverse lookup, KNB dev: readings exactly right | at least 82% | the start of reconversion |
| Suggestions, KNB dev: phrases offered before their last kana (checked by the step) | at least 22% | that suggestions come early enough to be of use |
| Host start-up: the fastest of five starts, divided by a reference timed on the runner | at most 1.3 | the time until the first conversion ([below](#the-hosts-start-up)) |
| User dictionary of made-up words: the expected output among the first ten | 100% | that a registered word is offered |
| The same: a registered word meant, top-1 | at least 61% | that a registered word comes first where it is meant |
| The same: ordinary sentences, top-1 | at least 85% | that a registered word does not take over other sentences |
| The same three, asked through the host as the candidate window asks | 100%, at least 61%, at least 85% | the same, phrase by phrase |
| KNB corpus dev: sentences whose first candidate changes when the made-up user dictionary is loaded | exactly 0 | the same, on a large set |

The floors on accuracy are just under the current figures and are meant to
be raised when the figures improve. The made-up user dictionary and its
readings (`crates/tsubame-cli/benchdata/user-words.tsv` and
`user-words.json`) are described in [user-data.md](user-data.md). They are
few, so one sentence that comes out wrong is enough to fail their limits.
The step prints every reading of the set with the place of the expected
output and the first candidate, and every KNB sentence whose first candidate
changed: look at those items and find what moved them. Do not lower a limit
to make the run pass.

### Neural lane in one process

| Measurement | Limit | What it guards |
| --- | --- | --- |
| AJIMEE-Bench with verification, top-1 | at least 78% | accuracy with the model |
| KNB dev with verification, top-1 | at least 53% | the same |
| KNB dev with verification, right up to spelling | at least 81% | the same |
| KNB held-out with verification, top-1 (`main` only) | at least 57% | that what was tuned on dev holds elsewhere |
| AJIMEE-Bench, oracle for a model, top-1 | at least 98% | how many sentences the lattice can write at all |
| KNB dev, oracle for a model, top-1 | at least 98.5% | the same |
| Typing, key to verified result, p95 of all keys | at most 120 ms | the model keeps up with a typist |
| Typing at one key every 120 ms: results that arrived while current | at least 95% | the same |
| KNB dev, unsure phrases as shipped: marks per 100 sentences | at most 12 | that the marks stay rare ([live-conversion.md](live-conversion.md)) |
| KNB dev, unsure phrases as shipped: marked phrases that are wrong | at least 35% | that a mark is worth looking at: under a tenth of all phrases are wrong |

### Neural lane through the engine host

| Measurement | Limit | What it guards |
| --- | --- | --- |
| Typing with the host's defaults, key to verified result, p95 of all keys | at most 120 ms | as in one process |
| The same, verified results that arrived | at least 99% | that the host loses none |
| One key every 120 ms, nothing else running: verified while current | at least 95% | as in one process |
| One key every 120 ms, three busy threads (one core free): verified while current | at least 50% | that the lane still helps beside other work |
| The same: the busy threads' work beside the lane, against beside a connection without it | at least 97% | that the lane takes little from other programs |
| AJIMEE-Bench through the host, top-1 | at least 78% | as in one process |
| KNB dev through the host, top-1; right up to spelling | at least 53%; at least 81% | as in one process |
| Sentences whose first candidate differs from one process (AJIMEE-Bench; KNB dev) | exactly 0 | that the host converts as the library does |
| Special conversions: readings whose list differs from one process | exactly 0 | the same, for dates, numbers and symbols |
| Special conversions: the expected candidate among the first ten | 100% | that each kind is offered |
| Learning with verification, KNB dev: gain of learning added to verification | at least +0.5 points | that learning still helps beside the model |
| Learning, lane off: the host's answers that differ from one process (without; with learning) | exactly 0 | that the host learns as the library does |
| Recovery from wrong commits: the reading chosen in hiragana, right again after one correction | IT sentences at least 89%, AJIMEE-Bench at least 84% | that one wrong choice does not stick ([learning.md](learning.md)) |
| The same: another candidate chosen | IT sentences at least 91%, AJIMEE-Bench at least 89% | the same |
| A wrong display corrected at once, right within one correction | AJIMEE-Bench at least 80%, KNB dev at least 50% | that a correction is learned |
| A wrong display committed as shown, right within one correction | AJIMEE-Bench at least 80%, KNB dev at least 48% | the same, after the commit |
| The same, KNB dev: pairs learned from the commit as shown | exactly 0 | that committing what was shown teaches nothing |

The sets behind the recovery limits are small, and typed in real time: the
number of wrong displays moves with the runner. The limits leave room for
about three sentences, and for one or two of the eight to ten wrong displays
of AJIMEE-Bench.

### How the latency limits were chosen, and what they cannot see

Latency depends on the processor the runner lands on: the p95 from a key to
its verified result is about 40 ms on the fastest and about 80 ms on the
slowest. The limit of 120 ms leaves room above the slowest, for noise and for
processors not seen yet.

So a slowdown is seen only when it is large: more than about 1.5 times on the
slowest runners, nearly 3 times on the fastest. Losing the reuse of the
model's cache, which makes the p95 more than 3 times longer, is seen on every
runner. A 20 to 30% slowdown is not seen at all. To measure a smaller
difference, run both versions on one machine, alternately
([benchmarks.md](benchmarks.md)). The shares of keys verified while still
current catch a lane that falls behind.

The runs with one and four inference threads, and with two and four busy
threads, have no limits: they show how the lane gives way, which varies far
more between runners.

### The host's start-up

The engine host converts nothing until it has verified the whole dictionary,
so its start is the time a user waits after logging in, or after the host was
restarted, before the first conversion. Two steps check it: "Host start-up"
in `accuracy + latency benchmarks` on Linux, limit 1.3, and "Start-up of the
installed host" in `Windows frontend`, limit 1.5, where starting a process
and reading a mapped file cost more. Both fail on every event they run on.

**How it is measured.** `tsubame bench ipc` starts the host five times, one
after the other, and just before each start it times a reference: one pass of
FNV-1a over 64 MiB in memory on each of three threads at once, as many
threads as the host verifies the dictionary on. It divides the fastest of the
five starts, from launch until the host converts, by the fastest of the five
references. The size of the reference is fixed. So the ratio, about 0.8 on
Linux and 1.0 on Windows, stays about the same from a fast runner to a slow
one, while a larger dictionary or more work before the first conversion
raises it on every runner. The reference uses as many threads as the start,
because a runner where another program (Windows Update, for one) takes a
processor or two slows the start much more than work on a single thread. The
fastest of each is taken because a shared machine can only slow them down.

The benchmark also prints how busy the runner was, and the Windows step what
else used the processor meanwhile.

**If it trips on an unrelated change.** If either step fails on a change that
does not touch the host's start, and passes when the job is run again, do not
raise the limit. Look at what the step printed beside the benchmark and find
out what slowed it. If it cannot be made reliable, move the step to the runs
on pushes to `main` and every night: a timing check that fails pull requests
for nothing costs more than it finds.

**What it cannot see:** a start that grows by less than about half on Windows
or two thirds on Linux; the time to load the user's own data (CI starts the
host with none); and, on a runner that other programs keep busy, still larger
changes, because the reference then slows down more than the start does.

### What the accuracy limits cannot see

The floors on accuracy with verification are several points under the
figures. A loss of less than that, about 100 of the 2,167 sentences of KNB
dev, is not seen; to judge a change to conversion quality, compare it with
the version before item by item (`--dump` and `--baseline`,
[evaluation.md](evaluation.md)).

### Key handling in the Windows text service

Started by hand: `gh workflow run windows.yml --ref <branch> -f
compare=main`. In addition to everything else, the job builds the text
service (`tsubame_tsf.dll`, 64-bit) of the version given, from that version's
own source and lock file, and times keys through both builds on the same
runner, with the same installed host: `tsubame-tsf-probe timing` runs twelve
times, in the order `base, this, this, base` three times over, each run a
process of its own at medium integrity. The probe makes sure of an engine
host of that level before it types: the one that is running, or one it
starts, since a job's earlier steps may leave none. `scripts/key-timing.py`
prints the comparison in the job's summary.

A run types twelve everyday words into a rich edit and a plain edit control,
twice each, at one key every 40 ms and again as bursts, with learning off. In
the rich edit control every key is handed to the framework the way an
application's message loop does (`ITfKeystrokeMgr::TestKeyDown` and
`KeyDown`), and the probe times that call: what the application waits for,
whatever the DLL does inside it. The plain edit control takes its keys
through IMM32; there each key goes into the input queue (`SendInput`) and the
probe times until its press and release have been handled, holding timers and
painting back. After each key the probe measures how long the thread was busy
with messages before the next one, where work that moved out of the key shows
up. The summary gives the 50th and 95th percentile per build, with the list
of suggestions on screen and without, then each run's own, and the difference
within each block of four neighbouring runs.

What it cannot show:

* **A difference smaller than the runs differ by.** Compare the difference
  between the builds with the spread among the runs of one build. Both builds
  drift together over a job; the blocks of four cancel a steady drift, not a
  jump.
* **Other machines.** One runner, one processor, one display at 100%.
* **Keys through the keyboard hook.** A key a user types reaches the text
  service through the framework's hook on the message loop, which the probe
  goes around in the rich edit control.
* **Other applications**, and how a person perceives the difference.

It has no limit and does not run on `main` or at night.

**Live conversion off and on**: `-f compare-live=true` (with or without
`compare`) makes the same twelve runs through this version's text service
only, in the order `off, on, on, off` three times over. It runs before a
model is installed; with a model the host also orders a verification after a
key, off the key's path. `compare=<ref>` alone swaps only the DLL: both
builds ask the installed host, which says whether live conversion is on.

### The lane beside busy threads

Started by hand: `gh workflow run quality.yml --ref <branch> -f
measure=contention -f compare=main` (or without `compare`). Only the job
`neural lane beside busy threads` runs, on two Linux and two Windows runners,
each with four logical cores. Each builds the branch's host and inference
program and, with `compare`, those of the version given, from that version's
own source, lock file and llama.cpp pin. It then runs `tsubame bench typing
--through-host --loads 0,2,3,4 --start-beside <cores>` four times, in the
order `base, this, this, base` (without `compare`, the branch twice), with
the branch's benchmark program in every run.

For each number of busy threads (of ordinary priority, counting the work they
get done), eight sentences are typed at one key every 120 ms, alternately on
a connection that gets verified results and on one that does not. The job's
summary (`scripts/contention-summary.py`) gives, for each run:

- the share of keys whose verified result arrived before the next key;
- the busy threads' work per second while the first connection was typed on,
  as a share of their work while the other was: 100% means that the lane took
  nothing from them;
- key to verified result, verifications that ran out of time, the longest
  verification, the longest wait for the inference process to stop, and on
  Linux its processor time per key;
- after a start beside as many busy threads as there are cores, how soon
  verified results arrived once those had stopped.

What it cannot show:

* **Laptops.** No runner runs on battery, slows its processor down to save
  power, or has cores of two kinds.
* **Other work.** The busy threads compute and hardly touch memory. A build
  or a video export also wants memory bandwidth and the disk.
* **A difference smaller than the runs differ by**, for which the two runs of
  one build on one runner are there.

It has no limits and does not run on `main` or at night. Two figures from it
are checked whenever typing through the engine host is measured
([above](#neural-lane-through-the-engine-host)).

### The Windows jobs

`Windows frontend` builds the package once and tests it in five parts at the
same time, each on a runner of its own made to look like a fresh Windows (no
Visual C++ runtime):

| Job | What it does |
|---|---|
| `build the package (Windows)` | The builds for x64, x86 and ARM64, the inference program, the dictionary, the package and its import check, the installer, and an earlier and a broken one for the tests. In a release also Clippy. |
| `type through it: ordinary programs, settings (Windows)` | Installs the package. The probe as an ordinary program; the settings program. |
| `failed installations, type through it: elevated, sandboxed, strict (Windows)` | The installations that must fail, then installs the package. The probe in an AppContainer, at low integrity, elevated (64-bit) and in strict mode (Control Flow Guard and shadow stacks); the diagnostics script; the host's start-up; the IPC round trip; on request, keys timed. |
| `type through it: elevated 32-bit programs, the model (Windows)` | Installs the package. The probe elevated, 32-bit; then the model, fetched as a tester does, and typing timed through the elevated programs' engine host. |
| `uninstalling, the installer (Windows)` | Installs the package. The probe at low integrity; the note of an application that runs an older version of the text service; the model, and the marks under what the model was unsure of or changed; then uninstalling while files are in use and the inference process runs, then the installer's tests. |
| `type through what the installer installed (Windows)` | Installs the earlier installer's package, upgrades it, and types through what that leaves; then private mode over another sign-in. |

Two more jobs need no package, and a release does not run them:

| Job | What it does |
|---|---|
| `build + tests (windows-latest)` | The signing scripts, end to end with keys made there; then every test of the workspace, eight test programs at a time as [on Linux](#the-checks-a-merge-waits-for). |
| `neural lane (windows-latest)` | The neural crates' tests with the model runtime and the model, and two sentences typed through both, in one process and through the engine host. |

A release has one more job, which compares the COM declarations with
Microsoft's bindings; on every other event `checks.yml` does that.

Each part tests the package exactly as uploaded, and one that fails does not
stop the others. "Re-run failed jobs" runs only the failed part again.
`scripts/check-workflows.py` fails CI when a step names a part that is not in
the matrix, and so would never run.

### What Windows does not test again

The first job of `Windows frontend`, `what Windows has left to test`, decides
what of the workflow runs
([`scripts/ci-windows-plan.py`](../scripts/ci-windows-plan.py)), for each of
three units: the package with all its tests, `build + tests
(windows-latest)`, and `neural lane (windows-latest)`. A unit is left out in
two cases only:

* a pull request changes none of its inputs against the base;
* `main` tested the same inputs in the last two days, and they passed the
  last time it did.

**The inputs** are every file of the commit but those the script lists as not
read; a file it does not know counts. Its self-test fails when something that
counts names a file that does not, or when a crate that a job builds does not
count. The runner's image is no file of the commit: the nightly run and the
two days are for its changes.

**What says that it passed** is GitHub's own record: the unit's jobs
succeeded in an earlier run of this workflow on `main`. No pull request's run
counts, whether of a fork or of a branch here, and the script works out the
inputs of the commit that run tested from the commit itself, so nothing a run
writes (a cache, an artifact, a status) can make a pass.

**When it cannot tell**, everything runs. Everything runs also every night
and when the workflow is started by hand. A release does not ask: it builds
and tests the package whole, and leaves out the two jobs that need no package
([above](#the-windows-jobs)). `scripts/check-workflows.py` holds the workflow
to that.

**A failure stays on `main`.** The last run that tested the contents decides:
after a failure or a cancelled run, every push with the same inputs tests
them again until they pass.

A push whose contents an earlier run on `main` is still testing waits for
that run, for an hour at most, and tests them itself if that one has not
passed by then. The pushes decide one after the other, so the waiting takes
one Linux runner at most. A pull request does not wait: it tests.

### The Windows evidence and summary

Each part of the Windows tests keeps what its steps print under `evidence/`
(the artifact `windows-probe-evidence-<part>`, kept for 30 days: `ordinary`,
`elevated`, `model`, `installer`, `installer-typing`) and copies parts of it
into its job's summary: the time spent in the text service per key, the
settings program's checks, the neural lane through the installed host.

The installer part's artifact also has the probe's photographs of the marks
under phrases the model was unsure of or changed (`marks-*.png`,
`probe-marks.txt`; [live-conversion.md](live-conversion.md)) and of the note
of an application that runs an older version of the text service than the
host (`older-*.png`, `probe-older*.txt`;
[windows-frontend.md](windows-frontend.md)). For that note a step installs a
text service built to say it is 0.1.0 (the variable
`TSUBAME_TSF_TEST_VERSION`, read only by `crates/tsubame-tsf/src/notice.rs`)
in place of the real one, and puts the real one back after.

These files are UTF-8 without a byte-order mark, and a step fails on one that
is not: `Tee-Object` in Windows PowerShell 5.1 writes UTF-16, in which `grep`
finds nothing. The top of `windows.yml` says how a PowerShell step writes
them.

### A program that stops answering

When the settings program does not ask its question within 10 seconds of the
Delete key in the list of spellings, the checker writes down what the program
is doing, with Windows' own functions only: the keyboard layout and focus of
the window's thread, and whether tsubame's text service is loaded; every
thread's stack and what Windows says it waits for (`<name>-hang-stacks.txt`);
and a dump of the program's threads (`<name>-hang.dmp`).

The dumps are of the settings program only (`tsubame-settings.exe`), as the
checker started it on GitHub's runner; no other program is dumped. A dump
holds each thread's registers and stack, the modules loaded, the handles and
the threads' times, not the heap and not the environment block. A stack can
hold text the program was handling. On that runner this is the text the tests
themselves type and teach; nobody types there. The dumps are in the part's
evidence, which can be downloaded for 30 days. The checker gives the program
only a few named variables of its environment
(`crates/tsubame-settings/src/bin/check/environment.rs`), none of the
runner's (`GITHUB_*`, `RUNNER_*`) and no token; `setup/environment` checks
that.

The settings program asks its questions in windows of its own
(`crates/tsubame-settings/src/win/question.rs`), not in Windows' task dialog:
the first task dialog of a process loads a part of the common controls on the
thread that asks, and on a busy machine that can keep the window from
answering for more than 40 seconds.

`-f repeat-delete=N` (`windows.yml`, by hand only) repeats the check around
the Delete key N times with tsubame, each time in a program started for it,
and then N times with Japanese taken out of the user's languages, so that the
text service is not loaded at all: the same keys with the plain US keyboard,
as a control. The job may then take up to 150 minutes. The files of an
attempt without a question are in `evidence/repeat-tsubame/` or
`evidence/repeat-us/`, with a dump for the first two of each.

`-f read-dump=<artifact number>` (`windows.yml`, by hand only) runs nothing
else. It reads the dumps in that evidence artifact of an earlier run of the
same workflow, from a branch of this repository, with Microsoft's debugger
(`cdb` of the Windows SDK on the runner) and symbol server
(`scripts/read-dump.ps1`). tsubame's own frames are named with the symbols of
the same build, which every run uploads as `tsubame-windows-symbols`. Nothing
of the run that is read is built or run: the job checks out only its own
script, so code from another branch never runs in the cache scope of the
branch it was started from. The debugger's text is kept as the artifact
`dump-reading`; the dumps and the symbols stay on the runner.

### UI Automation's handlers on the desktop

The check `richedit/access` registers three handlers on the desktop, as a
screen reader does (`crates/tsubame-tsf/src/bin/probe/uia.rs`). A
registration waits until every visible top-level window has answered UI
Automation, other programs' windows too, so a program that hangs beside the
test holds it up. The check allows it 10 seconds, not counting the time in
which a visible window of another program does not answer, and 60 seconds in
all. The probe's own windows and tsubame's never excuse a wait.
`richedit/access-watcher` says how long each call took and which windows did
not answer.

### Without limits

* The live conversion study (`live-study.yml`) prints tables that compare
  settings with each other. It fails only if converted text goes back to kana
  under any policy, which `tsubame bench typing` checks every time.
* The IPC round trip on Windows, the dictionary lane's latency, the start-up
  and memory of the host with the neural lane, the context benchmark, and the
  Windows package's typing through the installed host print figures without
  limits.
* Fuzzing fails on a crash, a timeout or memory beyond its limit
  ([fuzz/README.md](../fuzz/README.md)).
