# What CI runs, and when it fails

[CONTRIBUTING.md](../CONTRIBUTING.md) has the rule and which change asks for
which run. This page has the details: what each workflow runs on which
event, the limits that make a measuring run fail, what those limits were set
from, and what they cannot see.

## Which workflow runs when

| Workflow | Pull request | Push to `main` | Every night (UTC) | By hand |
| --- | --- | --- | --- | --- |
| `CI` (`ci.yml`) | checks every change needs (below) | everything, with the held-out half of the evaluation set | 17:41, everything except the held-out half | `-f measure=in-process`, `through-host` or `both`; `-f measure=contention`, optionally with `-f compare=<ref>`: only typing beside busy threads ([below](#the-lane-beside-busy-threads)); `-f measure=analysis`: the dev sets sentence by sentence, with one setting changed at a time, kept as an artifact, no limits ([accuracy-analysis.md](accuracy-analysis.md#how-it-is-measured)) |
| `Windows frontend` (`windows.yml`) | everything | everything | | `-f compare=<ref>`: everything, then keys timed through `<ref>`'s text service and this one's, alternately ([below](#key-handling-in-the-windows-text-service)); `-f compare-live=true`: the same through this one with live conversion off and on; `-f repeat-delete=N`: everything, then the Delete key in the settings' list of spellings N times with tsubame and N times with the US keyboard ([below](#a-program-that-stops-answering)); `-f read-dump=<artifact number>`: instead of everything, the dumps in an earlier run's evidence read with Microsoft's debugger (same place) |
| `Live conversion study` (`live-study.yml`) | | when the display policy, the verifier or the simulation changes | 17:53 | yes |
| `Fuzz` (`fuzz.yml`) | 60 s per target, up to four targets a job, when the protocol code, the host or the import changes | | 18:07, 600 s per target | `-f seconds=N -f targets="..."` |
| `macOS` (`macos.yml`) | | | 17:17 | yes; `-f only=frontend`: only the macOS frontend's jobs ([macos-frontend.md](macos-frontend.md#what-ci-checks)) |
| `Release` (`release.yml`) | | | | only: on `main` or a tag `v*` a trial or a release, signed after the owner's approval; on another branch a rehearsal with stand-in credentials ([release.md](release.md)) |
| `MSIX experiment` (`msix-experiment.yml`) | | | | yes, only ([msix.md](msix.md)) |
| `Pages` (`pages.yml`) | | when `site/` or the workflow changes: publishes the official site ([site.md](site.md)) | | yes, from `main` only |

The nightly runs start between 17:00 and 18:30 UTC and take at most about 40
minutes (the job through the engine host), so their results are there well
before the morning check at 22:00 UTC (07:00 in Japan).

`macos.yml` is the only place where the workspace's tests and the neural
lane's run on macOS. Its test steps therefore run every test binary even
after one has failed (`--no-fail-fast`). Without that, from 2026-12-11 on,
one failing binary in the frontend kept the tests of the host, the IPC
layer, the settings and every crate after them from running on macOS at
all (TSU-71).

In `ci.yml`, a pull request gets every job, except that the job
`neural lane (ubuntu-latest)` stops after its tests, smoke runs and clippy,
and `neural lane through the engine host` is skipped. Everything else is the
same on every event. The measurements the two neural jobs skip on pull
requests are, in one process: accuracy with verification on AJIMEE-Bench and
KNB dev, the oracle (what the lattice allows), the held-out half (on `main`
only) and the typing simulation; through the host: typing (start-up, memory,
key to verified result, contention, one and four inference threads),
accuracy and special conversions against one process, learning with
verification, and recovery from wrong commits
([learning.md](learning.md#wrong-commits)). They are run, unchanged, on the
other events.

The Linux job `fmt, clippy, tests (Linux)` also checks the links between
the Markdown files on every event ([`scripts/check-links.py`](../scripts/check-links.py),
about a second): every relative link must name a file or directory in the
repository, and every `#anchor` on a Markdown file one of its headings (as
GitHub makes their ids) or an `<a id>`. External links are not fetched, so
a page elsewhere that moves does not fail a pull request; links in code
are skipped. The same script checks the official site (`site/`): its
relative links stay inside `site/` and resolve, none starts at the
server's root, nothing a page loads comes from anywhere else, and every
page has its Content-Security-Policy ([site.md](site.md)). Run it before
pushing a change to the documents or the site:
`python3 -I -B scripts/check-links.py`. The same job checks that the
Windows icon, `packaging/windows/icon/tsubame.ico`, is what
`scripts/make-icon.py` draws from the site's mark and holds nothing else
(`--check`, under a second;
[windows-frontend.md](windows-frontend.md#the-icon)).

### Pull requests that change only documentation

A pull request that changes nothing but Markdown at the top of the
repository or under `docs/`, and the site (`site/`), has no code to build
or test. A first job in `ci.yml` and in `windows.yml`, `what the pull
request changes`, finds that out
([`scripts/ci-docs-only.py`](../scripts/ci-docs-only.py)): it compares the
merge GitHub makes of the pull request into its base with the base. For
such a pull request the Windows package's build, its tests and their last
check ([below](#the-windows-jobs)), `build + tests (windows-latest)`, the
neural crates' jobs, the dictionary benchmarks and cargo-deny are
skipped, and `fmt, clippy, tests (Linux)` runs only the workflow rules,
the links between the documents and the site, and the icon. GitHub counts
a skipped job as passed for the checks a merge requires, so the pull
request is ready once its few short jobs have had a runner. In the test
pull request (#140) they ran 20 seconds in all; on a full queue the run
took 10 minutes, the rest waiting for runners.

Anything else changed, a file deleted (the Windows package copies two
pages of `docs/` into itself), or an answer the script cannot give, and
everything runs. The job runs on pull requests only, so a push to `main`,
a nightly run, a run by hand and a release's call of `windows.yml` run
everything as before. `scripts/check-workflows.py` keeps it that way: the
answer is only ever read so that an empty one runs everything, and every
job that waits for it still runs when it is skipped. Since the merge into
`main` runs everything, a page that broke something the skipped jobs
would have seen shows there.

The ruleset `Default Branch` requires four checks of a merge into `main`:
`fmt, clippy, tests (Linux)`, `build + tests (windows-latest)`, `build,
install, type through it (Windows)` and `licenses + advisories
(cargo-deny)`. Each is a job's `name:` written without an expression. A
job that its `if:` skips reports its name as written: when it was `build
+ tests (${{ matrix.os }})`, the skipped job of a test pull request (#140)
reported that, and the check the ruleset waits for would never have
come. `scripts/check-workflows.py` fails CI if a required check is not a
job's `name:` as written; renaming one means changing the ruleset and the
list in that script together.

## Runners

Every run of every workflow here, from every pull request, branch and
`main`, shares the runners GitHub gives this repository: 20 Linux and
Windows jobs at a time, and five macOS jobs among them. A job beyond that
waits until one ends. From 2026-12-10 to 2026-12-17 all 20 were busy for
about seven hours in all, jobs were waiting during about fourteen hours, and
the longest wait for a runner was 104 minutes (the job data of the
repository's Actions runs; the busiest hours were when several pull
requests were pushed and merged one after another). So a workflow that
starts many jobs at once makes every other pull request wait for its
checks. The fuzzing of a pull request therefore runs its targets in jobs
of up to four, one after the other in each job, instead of one job per
target: eleven targets had started eleven jobs at once, more than half
of the runners, for a minute of fuzzing each.

## Limits

Every figure below is checked by the "Thresholds" step of its job
(`scripts/ci-thresholds.py`). When one fails, the step fails, an error
annotation names the measurement, the figure, the limit and the distance
between them (the annotations are listed at the top of the run's page, and
by `gh api repos/<owner>/<repo>/check-runs/<job id>/annotations`), and the
job's summary starts with a line such as "2 of 12 thresholds FAILED"
followed by the same sentences. A run with all limits met says
"All 12 thresholds met". Some of the limits are also given to `tsubame
bench` (`--fail-under`), which stops the step at the failure itself; they
are the same numbers.

The figures were recorded in 32 runs of `ci.yml` between 2026-12-10 20:51
and 2026-12-11 00:23 UTC (pull requests and `main`), on hosted runners with
four logical cores that reported seven processors: AMD EPYC 7763, 9V45 and
9V74, Intel Xeon 6973P-C, 6975P-C, Platinum 8370C and Platinum 8573C.
Accuracy and learning figures were identical in all 32: they do not depend
on the processor (accuracy and learning are measured without a time limit).
Only the latency figures vary.

### Dictionary lane (`accuracy + latency benchmarks`, also on pull requests)

| Measurement | Limit | Recorded | Margin |
| --- | --- | --- | --- |
| AJIMEE-Bench, top-1 | at least 53% | 54.0% | 1 point (2 of 200 sentences) |
| KNB corpus dev, top-1 | at least 46% | 46.5% | 0.5 points (10 of 2,167) |
| KNB corpus held-out, top-1 (`main` only) | at least 48% | 49.9% at the set's first run ([benchmarks.md](benchmarks.md#accuracy-on-the-larger-evaluation-set)) | 1.9 points (36 of 1,901) |
| Learning from commits, KNB dev: gain of learning + class | at least +2.5 points | +3.14 | 0.64 points (14 sentences) |
| Reverse lookup, KNB dev: readings exactly right | at least 82% | 85.3% | 3.3 points |
| KNB corpus dev, right up to spelling ([benchmarks.md](benchmarks.md#right-up-to-spelling)) | at least 71.5% | 72.4% (1,569; 1,567 before TSU-124) | 0.9 points (19 of 2,167) |
| Host start-up: the fastest of five starts until the host converts, divided by a reference timed on the runner just before each start (three threads at once) | at most 1.3 | 1.00 to 1.02 | 0.28 (27% over the highest) |
| User dictionary of made-up words: the expected output among the first ten | 100% | 100% (33 of 33) | none |
| The same: a registered word meant, top-1 | at least 61% | 61.5% (8 of 13) | none: one sentence fails it |
| The same: ordinary sentences, top-1 | at least 85% | 85.0% (17 of 20) | none: one sentence fails it |
| The same readings as the candidate window asks for them, through the host: the expected output among the first ten of a phrase's list | 100% | 100% (33 of 33) | none |
| The same, as the window asks: a registered word meant, top-1 | at least 61% | 61.5% (8 of 13) | none: one sentence fails it |
| The same, as the window asks: ordinary sentences, top-1 | at least 85% | 85.0% (17 of 20) | none: one sentence fails it |
| KNB corpus dev: sentences whose first candidate changes when the made-up user dictionary is loaded | exactly 0 | 0 | none |

The first six and the last seven are deterministic: a change either moves
them or it does not. Four of them (the made-up set asked for the
whole-reading list, and the KNB check) were set on a development machine
when the set was added (TSU-48), from the figures of that change; `main`
before it had 97% among the first ten (`乞うた` was not) and 7 of 13
registered words first. The three "as the window asks" were added after
paging (TSU-47), from that change's figures: `tsubame bench accuracy
--window` asks a host for the reading's phrases and then for each phrase's
list in turn, as the Windows candidate window does, and every registered
word of the set stood where it stands in the whole-reading list. The made-up dictionary and its readings
(`crates/tsubame-cli/benchdata/user-words.tsv` and `user-words.json`) are
described in [user-data.md](user-data.md), "Where a user's word stands".
When one of these seven trips, the order of candidates changed for users
with registered words: either a registered word fell back where it is
meant, or a user's word took over an ordinary sentence. The step prints
every reading of the set with the place of the expected output and the
first candidate, both ways (the window's lines start with `window:`), and every KNB sentence whose first candidate changed;
look at those items and find what moved them. Do not lower a limit to make
the run pass. Raise a floor when the figures improve. Floors just under the current figure are meant to be raised when the
figure improves. The held-out floor was set from the figure recorded in the
README (now [benchmarks.md](benchmarks.md)) when the set was introduced, not from a later run: its later figures
were not looked at (see [evaluation.md](evaluation.md)). The start-up limit
is a ratio of two times taken on the same runner; it is explained below.
Latency of the dictionary lane has no limit.

The floors on "right up to spelling" (TSU-116) hold the figures of the
change that added the score ([run
50122389940](https://github.com/tattsun/tsubame/actions/runs/50122389940),
`-f measure=both`; the same in one process and through the host). The one on the dictionary lane has
0.8 points of room, more than top-1's 0.5, because the rule reads the
lattice too: a change of costs can move the path it compares a reference
on as well as the output. The ones with verification have about the room
top-1 has there. AJIMEE-Bench has no such floor: its items list several
spellings already, and its top-1 is the figure to compare. The held-out
half prints the score on `main` and has no floor on it.

### Neural lane in one process (`neural lane (ubuntu-latest)`)

| Measurement | Limit | Recorded | Margin |
| --- | --- | --- | --- |
| AJIMEE-Bench with verification, top-1 | at least 78% | 87.0% (174; 173 before TSU-124) | 9 points (18 sentences) |
| KNB dev with verification, top-1 | at least 53% | 57.8% (1,252; 1,250 before TSU-124, 1,244 before TSU-117) | 4.8 points (103 sentences) |
| KNB held-out with verification, top-1 (`main` only) | at least 57% | 61.1% at its first run ([benchmarks.md](benchmarks.md#accuracy-with-the-neural-lane)) | 4.1 points (78 sentences) |
| AJIMEE-Bench, oracle for a model, top-1 | at least 98% | 99.5% (199; 198 before TSU-124) | 1.5 points (3 sentences) |
| KNB dev, oracle for a model, top-1 | at least 98.5% | 99.4% (2,153; 2,148 before TSU-124) | 0.9 points (18 sentences) |
| Typing, key to verified result, p95 of all 1,682 keys | at most 120 ms | 41.8 to 83.4 ms | 44% over the slowest run |
| Typing at one key every 120 ms: results that arrived while current | at least 95% | 98.1 to 100% | 3 points |
| KNB dev, unsure phrases as shipped: marks per 100 sentences | at most 12 | 8.4 ([live-conversion.md](live-conversion.md#unsure-phrases)) | 3.6 marks per 100 sentences (about 78 marks) |
| KNB dev, unsure phrases as shipped: marked phrases that are wrong | at least 35% | 43.6% (79 of 181) | 8.6 points (about 16 of 181 marks) |
| KNB dev with verification, right up to spelling ([benchmarks.md](benchmarks.md#right-up-to-spelling)) | at least 81% | 85.4% (1,851; 1,849 before TSU-124, 1,845 before TSU-117) | 4.4 points (95 sentences) |

### Neural lane through the engine host (`neural lane through the engine host`)

| Measurement | Limit | Recorded | Margin |
| --- | --- | --- | --- |
| Typing with the host's defaults, key to verified result, p95 of all 1,814 results | at most 120 ms | 40.8 to 78.6 ms | 53% over the slowest run |
| The same, verified results that arrived | at least 99% | 100% | 1 point |
| One key every 120 ms, nothing else running: verified while current | at least 95% | 99.7 to 100% | 4.7 points |
| One key every 120 ms, three busy threads (one core free): verified while current | at least 50% | 78.3 to 98.0% (before TSU-32: 4.7 to 11.5%) | 28.3 points |
| The same: the busy threads' work beside the lane, against beside a connection without it | at least 97% | 99.3 to 99.9% (before TSU-32: 96.1 to 97.6%) | 2.3 points |
| AJIMEE-Bench through the host, top-1 | at least 78% | 87.0% | as in one process |
| KNB dev through the host, top-1 | at least 53% | 57.8% | as in one process |
| KNB dev through the host, right up to spelling | at least 81% | 85.4% | as in one process |
| Sentences whose first candidate differs from one process (AJIMEE-Bench; KNB dev) | exactly 0 | 0 | none |
| Special conversions: readings whose list differs from one process | exactly 0 | 0 | none |
| Special conversions: the expected candidate among the first ten | 100% | 100% | none |
| Learning with verification, KNB dev: gain of learning added to verification | at least +0.5 points | +1.25 (82 fixed, 55 broken) | 0.75 points (16 sentences) |
| Learning, lane off: the host's answers that differ from one process (without; with learning) | exactly 0 | 0 | none |
| Recovery from wrong commits, IT sentences: the reading chosen in hiragana, right again after one correction | at least 89% | 100% (28 of 28) | 11 points (3 sentences) |
| The same, AJIMEE-Bench | at least 84% | 92.1% (35 of 38) | 8.1 points (3 sentences) |
| Recovery from wrong commits, IT sentences: another candidate chosen, right again after one correction | at least 91% | 100% (37 of 37) | 9 points (3 sentences) |
| The same, AJIMEE-Bench | at least 89% | 95.8% (46 of 48) | 6.8 points (3 sentences) |
| Recovery from wrong commits, AJIMEE-Bench: a wrong display corrected at once, right within one correction | at least 80% | 80 to 100% (8 of 10 to 8 of 8) | none on 8 of 10; 1 sentence on 8 or 9 |
| The same, KNB dev | at least 50% | 60.7% (17 of 28) | 10.7 points (3 sentences) |
| Recovery from wrong commits, AJIMEE-Bench: a wrong display committed as shown, right within one correction | at least 80% | 90% (9 of 10) | 10 points (1 sentence) |
| The same, KNB dev | at least 48% | 62.1% (18 of 29) | 14.1 points (4 sentences) |
| The same, KNB dev: pairs learned from the commit as shown (mean) | exactly 0 | 0 | none |

The limits on [recovery from wrong commits](learning.md#wrong-commits)
were set from the runs of the changes of TSU-94 that moved them: a wrong
display corrected at once from the first run of the benchmark (EPYC 7763);
one committed as shown from the change that it teaches nothing (Xeon
6973P-C); both choices from the change that stops the carry before a word
kept from the model (EPYC 9V74), which made one correction enough after a
choice in hiragana. The two on KNB dev were lowered when a lesson began to
hold against the model only after the user chose it (TSU-94): they hold
the figures of that change ([run
49975633701](https://github.com/tattsun/tsubame/actions/runs/49975633701),
17 of 28 and 18 of 29 on a Xeon 6975P-C) and those of the same rule under
the next change ([run
49975637730](https://github.com/tattsun/tsubame/actions/runs/49975637730),
15 of 27 and 15 of 28 on an EPYC 7763; that change alone left these
figures as they were). Each has room for about three sentences; the sets of
eight to ten wrong displays on AJIMEE-Bench (their number moves with what
is displayed wrong) have room for one, and two of ten for the one
corrected at once. They say whether a correction is still learned after a
choice the user changed their mind about.

The one on a wrong display corrected at once on AJIMEE-Bench was lowered
from 87% to 80% after four red runs on `main` in a row, each 8 of 10: [run
50018749293](https://github.com/tattsun/tsubame/actions/runs/50018749293),
[50039644208](https://github.com/tattsun/tsubame/actions/runs/50039644208)
and [50050801286](https://github.com/tattsun/tsubame/actions/runs/50050801286)
on an EPYC 9V45, [50051057413](https://github.com/tattsun/tsubame/actions/runs/50051057413)
on a Xeon 6975P-C. Two sentences took the room:

* Sentence 437 (「最新の上開放を勝ち取った」) was displayed wrong in all
  14 runs of TSU-94 and `main` looked at, and needed two corrections in
  12 of them.
* Sentence 1129 (「…を「夜駆け」という」) is displayed wrong with nothing
  learned in some runs and right in others. Displayed wrong, it was right
  after one correction in [run
  49988691603](https://github.com/tattsun/tsubame/actions/runs/49988691603)
  (EPYC 9V45) and [run
  50063922917](https://github.com/tattsun/tsubame/actions/runs/50063922917)
  (Xeon 6975P-C), and not after three in the four red runs, on the same
  processors. The dictionary cannot write `駆け` for `がけ`, so the
  correction leaves no lesson (0 in every run) and only the model writes
  the sentence right. Since TSU-124 the lane also admits `駆け` after `夜`
  where the draft has `ヨガ` for `よが`
  ([gaps in the lattice](accuracy-analysis.md#gaps-in-the-lattice)), and
  the check was 9 of 10 in that pull request's run 50199326062 (EPYC
  9V45).

At 80% a set of ten has room for both; a third sentence that is not
right after one correction still turns it red. The one committed as shown
was 8 of 10 against its limit of 80% in the three red runs on the EPYC
9V45, with the same two sentences against it.

The two limits on the marks of [unsure
phrases](live-conversion.md#unsure-phrases) keep them rare and worth
looking at. The owner asked for about one mark in ten sentences or fewer;
the ceiling of 12 leaves room for runs on other processors. With 181 marks the share that is wrong is known to
about ±7 points: the floor of 35% lies that far under the recorded 43.6%
and still four times above the share of all phrases that are wrong
(8.8%), so marks that no longer follow the model's hesitations trip it.

### How the latency limits were chosen, and what they cannot see

Latency depends on the processor the runner lands on, and differs between
runs on the same processor model. In the 32 runs, the p95 from a key to its
verified result in one process was 41.8 to 44.9 ms on the EPYC 9V45, 58.2
to 72.2 ms on the EPYC 9V74, 61.5 to 66.1 ms on the Xeon 6975P-C, 69.4 to
74.5 ms on the EPYC 7763, 70.9 to 74.8 ms on the Xeon Platinum 8573C, and
83.4 ms in the one run on a Xeon Platinum 8370C, the slowest seen. Through
the host it was 40.8 to 49.2 ms on the EPYC 9V45, 70.7 to 73.9 ms on the
EPYC 7763, 71.2 to 74.3 ms on the Xeon Platinum 8573C, and 60.4 to 78.6 ms
on the EPYC 9V74, whose slowest run is the slowest seen. The limit of
120 ms is 44% above the slowest run in one process and 53% above it through
the host, for processors slower than any seen so far and for noise.

So a slowdown is seen only when it is large: on the slowest runners, more
than about 1.5 times; on the fastest (EPYC 9V45, p95 about 43 ms), nearly 3
times. Losing the reuse of the model's cache, which makes the p95 3.3 to
3.7 times longer in the benchmark's own comparison (on its first 15
sentences), would be seen on every runner. A 20 to 30% slowdown is not seen
at all: it is within what the runners differ by. To measure a smaller
difference, run both versions on one machine, alternately, as the latency
sections of [benchmarks.md](benchmarks.md#latency-with-the-users-data) describe. The shares of keys verified while still current
at one key every 120 ms catch a lane that falls behind (they were 98 to
100%; at three busy threads beside the lane they dropped to 4.7 to 11.5%
until TSU-32, and are 78.3 to 98.0% since).

With three busy threads, two figures have limits since TSU-32: the share
of keys verified in time (at least 50%, the aim set then for a machine with
one core free) and the busy threads' work beside the lane (at least 97% of
their work beside a connection without it; before, the lane left them 96.1
to 97.6%, which this would catch some of the time). The runs with one and
four inference threads, and with two and four busy threads, have no
limits: they show how the lane gives way, which varies far more between
runners (with every core busy, 3.4 to 13.6% of keys verified in time on
Linux and 46.1 to 75.6% on Windows, in the runs of TSU-32).

### The host's start-up

The engine host converts nothing until it has verified the whole dictionary
([benchmarks.md](benchmarks.md#host-start-up)), so its start is the time a user waits after
logging in, or after the host was restarted, before the first conversion.
Two steps check it against a limit: "Host start-up" in `accuracy + latency
benchmarks` on Linux, limit 1.3, and "Start-up of the installed host" in
`Windows frontend`, limit 1.5. Each is five starts of the host with the full
dictionary, which the job has built anyway, and takes about two seconds.
Where a start over the limit fails:

| Step | Pull request | Push to `main` | Every night | By hand |
| --- | --- | --- | --- | --- |
| Linux, limit 1.3 | fails | fails | fails | fails |
| Windows, limit 1.5 | fails (it only warned from PR #43 until the change below) | fails | (no nightly run) | fails |

**How it is measured.** `tsubame bench ipc` starts the host five times, one
after the other, and just before each start it times a reference: one pass
of FNV-1a over 64 MiB in memory on each of three threads at once, as many
threads as the host verifies the dictionary on, from the moment the first
begins until the last ends. It divides the fastest of the five starts, from
launch until the host converts, by the fastest of the five references. The
reference is the kind of work the start waits for (the dictionary's
checksum, the longest of the parts the host verifies at the same time, is
FNV-1a too) and its size is fixed, so the ratio stays about the same from a
fast runner to a slow one, while a larger dictionary or more work before the
first conversion raises it on every runner. On as many threads as the start,
and just before each one, it is slowed with the start when other programs
take processors away (below). The fastest of each is taken because the
shared machine can only slow them down, not speed them up.

After the verdict the benchmark prints two more lines:

* One thread alone, the fastest of five passes before the starts, and the
  fastest start against it: how the start was judged until December 2026.
  "The fastest reference took N times that" says how busy the runner was:
  0.98 to 1.01 on an idle runner, more when other programs took processors.
* The dictionary's parts one after the other and the index of the search by
  beginning of reading, in the benchmark's own process, on a mapping of the
  file of its own: what a host that verified the parts in turn, as before
  PR #32, would wait for at least (a host also has a process to start), in
  times the reference, and whether that is over the limit.

The Windows step then prints the engine hosts already running, the free
memory, whether the antivirus service (`MsMpEng`) ran and how much processor
time it used, and the eight processes that used the most processor time
meanwhile, with the services that run in each.

**If it trips on an unrelated change.** If either step fails on a change
that does not touch the host's start, and passes when the job is run again,
do not raise the limit. Look at what the step printed beside the benchmark
(above) and at the ratio against one thread alone, record the run on the
issue that tracks the check, and find out what slowed it. If it cannot be
made reliable, move the step to the runs on pushes to `main` and every
night, where the other measurements are: a timing check that fails pull
requests for nothing costs more than it finds.

**What tripped the Windows step in December 2026 (TSU-54).** Until then the
reference ran on one thread, before the starts. On December 11, 2026 the
Windows step went over its limit on changes that did not touch the host's
start: 1.53 and 1.58 in two runs started by hand on PR #40's branch
(48720665467, 48724425633), 1.64 in PR #42's run (48737632516); and after
the step began to print what ran beside it (PR #43), in 6 of 42 runs, at
1.50 to 1.64, among them the runs on `main` for the merges of PR #48
(48772337043) and PR #53 (48781983246). Three more of the 42 measured 1.32
to 1.40. From that day the Windows step only warned on pull requests.

In each of the nine runs at 1.32 or more that printed the processes, one
service host process (`svchost`) used 1.7 to 2.8 s of processor time during
the 1.0 to 1.6 s of the benchmark, about two of the runner's four logical
processors, the `System` process 250 to 360 ms (15 to 60 otherwise), and the
free memory was 1 to 2 GiB lower than in the other runs. None of the other
33 runs had such a process. Every part of the start took longer by about the
same factor; on `AMD64 Family 25 Model 1`, medians of the slow runs against
the others: the checksum 129 against 92 ms, the reverse index 83 against 49,
the entries 55 against 33, launch until the host accepted 11.6 against 7.9
ms; the one-thread reference 86.8 against 83.8 ms. One thread had a
processor to itself; the start's three did not. Seven of the nine were on
runner image 20261207.648 (of 17 runs on it), two on 20261111.635 (of 25).
The step then read the processes by the counters' names (`svchost#57`),
which can change while it runs, so a figure could have been a process's
whole life; the time of `System`, the free memory and the starts themselves
agree with the load. It now reads them by process identifier. Once the step
printed the services, a run started by hand named the busy one: `wuauserv`,
Windows Update (3.2 s of processor time in 2.5 s). Another showed the
Windows servicing worker (`TiWorker`), less busy. The antivirus service was
running in every run that printed it and used 0 ms of processor time during
the benchmark; no installer process was among the busy ones (the package is
installed about eight minutes before the step). One run at 1.28 had no busy
process; its five starts measured 1.28 to 1.71.

**How often it trips now.** Each run below judged the same five starts both
ways: against the fastest of the references on three threads (the check)
and against one thread alone (how it was judged before). In the runs started
by hand on the change's branch, the step also measured again with one and
two threads kept busy beside the references and the starts (`bench ipc
--start-load N`), as another program would.

| Windows runs, December 11, 2026 | Runs | Over 1.5 against one thread | Over 1.5 against three threads (the check) | Range, one thread | Range, three threads |
| --- | --- | --- | --- | --- | --- |
| Started by hand on the change (20) and its pull request's run (1) | 21 | 1 (1.53) | 0 | 1.18 to 1.53 | 1.09 to 1.26 |
| of these, with nothing else busy | 12 | 0 | 0 | 1.18 to 1.24 | 1.18 to 1.23 |
| of these, with another process over 0.5 s of processor time (Windows Update in 4, the servicing worker or other services in 5) | 9 | 1 | 0 | 1.23 to 1.53 | 1.09 to 1.26 |
| The first 6 again, with one busy thread beside it | 6 | 1 (1.79) | 0 | 1.19 to 1.79 | 1.09 to 1.27 |
| The first 6 again, with two busy threads beside it | 6 | 2 (1.87, 2.45) | 0 | 1.28 to 2.45 | 1.00 to 1.27 |
| For comparison, the runs before the change (one thread only), above | 49 | 9 | | 1.16 to 1.64 | |

On an idle runner three threads took 0.99 to 1.01 times one thread; with
another process busy, up to 1.32, and with two threads added, up to 2.11. So
the step fails on pull requests again: in these 33 measurements the check
never came closer to its limit than 1.27, while the old way of judging went
over it four times. The runs are 48787425808 to 48787525752 (the first six)
and 48790814232 to 48791108017 (the rest); two of the latter failed in
another step (the probe's `browser/edge`), not this one.

What the three-thread reference gives up: when processors are taken away,
the ratio can read lower than on an idle runner (down to 1.00, against 1.18
to 1.23), because three equal threads need more processor time than the
start, whose other lanes end before the checksum. A host that verified the
parts one after the other was at 1.87 to 2.55 times the reference in these
runs without added threads, and at 1.48 to 2.51 with them: in the one run
where Windows Update was busy and two threads were added, at 1.48, under the
limit. On a runner that busy the check could miss the host of before PR #32;
on the others it catches it, so a regression of that size fails within a
push or two.

The figures were recorded in three runs of each job in the pull request that
set the limits (December 2026), each the fastest of five starts, then
against one thread: on Linux 1.00 to 1.02, on an Intel Xeon 6975P-C, an
Intel Xeon Platinum 8573C and an AMD EPYC 7763; on Windows, the installed
host, 1.19 to 1.24, on processors that reported themselves as `AMD64 Family
25 Model 1` and `AMD64 Family 26 Model 2`. The limits are 27% (Linux) and
21% (Windows) above the highest. On an idle runner the three-thread
reference takes as long as one thread (0.98 to 1.01 times, in 12 Windows
runs and 3 Linux runs), so the figures and the limits hold for it unchanged:
the Windows runs above measured 1.18 to 1.23 when nothing else was busy, and
the Linux job 1.02 in three runs (on an Intel Xeon 6975P-C, an AMD EPYC 9V45
and an Intel Xeon Platinum 8573C), where a host that verified the parts in
turn was at 1.82 to 1.98. The host before PR #32 verified the parts one
after the other and would have been at about 1.7 (Linux) and 2.1 (Windows).

What it cannot see: a start that grows by less than the margin, about a
fifth on Windows and a quarter on Linux; the time to load the user's own
data (CI starts the host with none, so a large user dictionary or learning
file is not measured); and, on a runner that other programs keep busy, a
loss of parallelism in the host's start (above). On Windows the limit is
checked by the step itself, not by `scripts/ci-thresholds.py`: the benchmark
ends with a sentence that gives the ratio and the limit, and the step turns
it into a failure with an annotation that gives the ratio and the limit.

### What the accuracy limits cannot see

The floors on accuracy with verification are several points under the
figures (4.4 on KNB dev, 8.5 on AJIMEE-Bench), set when the figures varied
by a few sentences between processors; in the 32 runs above they did not
vary at all. A loss of less than the margin, 95 sentences on KNB dev, is not
seen; to judge a change to conversion quality, compare it with the version
before item by item (`--dump` and `--baseline`, [evaluation.md](evaluation.md)).

### Key handling in the Windows text service

Started by hand: `gh workflow run windows.yml --ref <branch> -f
compare=main`. The job does everything it does on a pull request. In
addition it builds the text service (`tsubame_tsf.dll`, 64-bit) of the
version given, from that version's own source and lock file, and, after
the host's start-up has been timed and before a model is installed, times
keys through both builds on the same runner, with the same installed host:
`tsubame-tsf-probe timing` runs twelve times, in the order
`base, this, this, base` three times over, each run a process of its own at
medium integrity. The installed DLL is swapped between runs by renaming.
The step then stops the engine host its runs started.
`scripts/key-timing.py` prints the comparison in the job's summary.

A run types twelve everyday words into a rich edit and a plain edit control,
twice each, at one key every 40 ms and again as bursts, with learning off.
In the rich edit control every key is handed to the framework the way an
application's message loop does (`ITfKeystrokeMgr::TestKeyDown` and
`KeyDown`), and the probe times that call: what the application waits for,
whatever the DLL does inside it, measured the same way for any build, so
an old DLL without the newer diagnostics can be compared too. The plain
edit control takes its keys through IMM32, where the framework does not
take keys handed to it that way; there each key goes into the input queue
(`SendInput`) and the probe times until its press and release have been
handled, holding timers and painting back. After each key the probe
measures how long the thread was busy with messages before the next one;
work that moved out of the key (drawing the list of suggestions) shows up
there. The keys are grouped by whether the list was on screen after them,
and the summary gives the 50th and 95th percentile of each group per build,
pooled over the six runs of each, then each run's own percentiles, and the
difference between the builds within each block of four neighbouring runs.

What it cannot show:

* **A difference smaller than the runs differ by.** The tables of each
  run's percentiles are there to judge that: compare the difference between
  the builds with the spread among the runs of one build. Both builds drift
  together over a job (in the first runs of this kind, the median key grew
  by a third to a half from the first runs to the last); the blocks of four
  neighbouring runs cancel a steady drift, not a jump. Alternating the
  builds keeps a slow stretch of the shared runner from landing on one
  build only; it does not make the runner quiet.
* **Other machines.** One runner, one processor, one display at 100%.
* **Keys through the keyboard hook.** A key a user types reaches the text
  service through the framework's hook on the application's message loop;
  in the rich edit control the probe calls the same keystroke manager
  directly. What the text service does is the same; the framework's own
  path to it is not measured there. In the plain edit control it is, along
  with the input queue and the control's own handling of the key.
* **Other applications**, and how a person perceives the difference.

It has no limit and does not run on `main` or at night: it compares two
versions, which only a change to the text service needs.

**Live conversion off and on**: `gh workflow run windows.yml --ref <branch>
-f compare-live=true` (with or without `compare`). The same twelve runs,
through this version's text service only, in the order `off, on, on, off`
three times over: the probe switches live conversion off or on for each run
as the user would (`timing --live`) and puts the setting back after, and
`key-timing.py --baseline off` prints the comparison. Live conversion is on
by default, so this is what it costs a user who never opens the settings.
It runs before a model is installed, as on every user's machine until the
installer brings one: with a model the host also orders a verification
after a key, off the key's path. Note that `compare=<ref>` alone swaps only
the DLL: both builds then ask the installed host, which says whether live
conversion is on, so both type with the same setting.

### The lane beside busy threads

Started by hand: `gh workflow run ci.yml --ref <branch> -f
measure=contention -f compare=main` (or without `compare`). Only the job
`neural lane beside busy threads` runs, on two Linux and two Windows
runners, each with four logical cores. Each builds the branch's host and
inference program and, with `compare`, those of the version given, from
that version's own source, lock file and llama.cpp pin. It then runs
`tsubame bench typing --through-host --loads 0,2,3,4 --start-beside <cores>`
four times, in the order `base, this, this, base` (without `compare`, the
branch twice). The benchmark program is the branch's in every run, so both
versions are measured the same way. `scripts/contention-summary.py` writes
one line per run and number of busy threads into the job's summary, and the
outputs are kept as the artifact `contention-<os>-<runner>`.

For each number of busy threads (threads of ordinary priority that count
the work they get done), eight sentences are typed at one key every
120 ms, alternately, sentence by sentence, on a connection that gets
verified results and on one that does not. The summary gives:
- the share of keys whose verified result arrived before the next key;
- the busy threads' work per second while the first connection was typed
  on, as a share of their work while the other was: what the lane took
  from them, 100% being nothing;
- key to verified result, verifications that ran out of time, and the
  lane's state at the end;
- on Linux, the inference process's processor time per key.

Over the run, it gives the longest verification and the longest wait for
the inference process to stop for a newer reading. Last, the host is
started once more beside as many busy threads as there are cores, which
stop once the lane has started: what the lane said then, how long after the
threads stopped the first verified result arrived, and the share verified
in the sentences typed after.

What it cannot show:

* **Laptops.** No runner runs on battery, slows its processor down to save
  power, or has cores of two kinds. How the lane fares on such a machine,
  and whether Windows's efficiency mode would help there, nobody has
  measured.
* **Other work.** The busy threads compute and hardly touch memory. A build
  or a video export also wants memory bandwidth and the disk, and its
  threads come and go.
* **A difference smaller than the runs differ by.** The two runs of one
  build on one runner are there to judge that. The busy threads' share of
  work varied by about two points between runs of one build.

It has no limits and does not run on `main` or at night. Two figures from
it are checked on every run of the job through the engine host
([above](#neural-lane-through-the-engine-host-neural-lane-through-the-engine-host)).

### The Windows jobs

`Windows frontend` builds the package once and tests it in three parts at
the same time, each on a runner of its own made to look like a fresh
Windows (no Visual C++ runtime):

| Job | What it does |
|---|---|
| `build the package (Windows)` | Clippy, the builds (x64, x86, ARM64, the inference program), the dictionary, the package and its import check, the installer. Uploads the package, its symbols, the installer, and what the tests take besides them (`windows-test-inputs`, kept for a day). |
| `type through it: ordinary and sandboxed programs, settings (Windows)` | Installs the package. The probe as an ordinary program, in an AppContainer, at low integrity and in strict mode (Control Flow Guard and shadow stacks, TSU-100); the diagnostics script; the settings program; the host's start-up. |
| `type through it: elevated programs, failed installations (Windows)` | The installations that must fail, then installs the package. The probe elevated, 64-bit and 32-bit; on request, keys timed against another version or with live conversion off and on. |
| `the model, then the installer (Windows)` | Installs the package. The probe at low integrity, which starts the ordinary programs' engine host, and the elevated programs' host started as the text service starts it: the model steps use both, as they used the hosts the probe runs before them left when this was one job. The note of an application that runs an older version of the text service (TSU-96); the model; then uninstalling, then the installer's tests. As in the one job, install.ps1's installation is uninstalled while its files are in use, with the model installed and its inference process running, which the uninstallation must remove and stop. |
| `build, install, type through it (Windows)` | Passes only if all of the above passed (`scripts/ci-all-passed.py`). This is the check pull requests wait for. Skipped with them for a pull request that changes only documentation ([above](#pull-requests-that-change-only-documentation)). |

Each part runs the steps it is named in, in the order they had in the one
job, on the package exactly as uploaded. A part that fails does not stop
the others. "Re-run failed jobs" runs only the failed part and the last
check again, on the package of the earlier attempt.

The last check runs even when a part failed (`!cancelled()`): a check that
is skipped counts as passed, and a pull request could then be merged with
a failed part. `scripts/check-workflows.py` fails CI if it would be
skipped, or if a job needs a job it stands for and it does not need that
job too. It needs `changes` to see a documentation-only pull request, and
`changes` is skipped on every other event, so the script may find that
one job skipped (`--may-be-skipped changes`) and no other.

This was one job until it was split, 30.1 minutes in run 49981591959
(`main`, 2026-12-17): 6.2 for the build, 23.7 for the tests one after the
other. Split (run 49995141459, a pull request on 2026-12-17), the build
ran 5.2 minutes and the parts 6.3 (ordinary), 7.9 (elevated) and 12.3
(the model and the installer), each with 13 to 16 seconds before its
first test for the checkout and the downloads; the last check, a few
seconds. So 17.6 minutes of running from the start of the build to the
last check, against 30. The tests of TSU-96, added afterwards, take about
a minute more in the installer part and 20 seconds in the build. The
four jobs ran 31.8 runner minutes, against 30.1 for the one.

When every runner is busy, the parts wait for runners again after the
build ([Runners](#runners)). In that run the build waited 9.4 minutes
and the parts 7.0 to 11.4 minutes more, so push to done took 38.5
minutes, about what the one job would have taken after the same first
wait. The split saves time when runners are free, and on every re-run:
"Re-run failed jobs" on one part ran that part again for 6.2 minutes and
the last check for 9 seconds, on the package the first attempt had
uploaded, instead of the whole job's 30 minutes.

A release runs the same jobs: `release.yml` calls the whole workflow.

### The Windows evidence and summary

Each part of the Windows tests keeps what its steps print under
`evidence/` (the artifact `windows-probe-evidence-ordinary`, `-elevated` or
`-installer`) and copies parts of it into its job's summary:
- the time spent in the text service per key, from the probe's runs;
- the settings program's checks;
- the neural lane through the installed host.

The installer part's artifact also has the probe's photographs of the
mark under a phrase the model was unsure of and of the line under one it
changed, in the probe's own controls, Edge and Notepad, and of the changed
phrase's list with the model's star in light, dark and high contrast
(`marks-*.png`, with what the probe found in `probe-marks.txt`; see
[live-conversion.md](live-conversion.md#unsure-phrases) and
[#changed-phrases](live-conversion.md#changed-phrases)). They are not in
the summary.

It also has the note of an application that runs an older version of the
text service than the host (TSU-96, [windows-frontend.md](windows-frontend.md#candidate-window)):
the step "An application that runs an older version says so under its
first list" installs a text service built to say it is 0.1.0 (the
variable `TSUBAME_TSF_TEST_VERSION`, read only by
`crates/tsubame-tsf/src/notice.rs`) in place of the real one, and the
probe's `older` checks the note's text, its help text and the
notification a screen reader hears, that it stays while light and dark
are switched and that the next list has none (`older-*.png`,
`probe-older.txt`, `probe-older-high-contrast.txt`). The real file is put
back after. The settings program's 更新 page with the applications it
names is photographed in the installer's upgrade
([installer.md](installer.md#what-ci-checks)).

These files are UTF-8 without a byte-order mark. The step "Text under
evidence is UTF-8" fails on one that is not, and the top of `windows.yml`
says how a PowerShell step writes them.

Until 2026-12-11 the PowerShell steps wrote these files with `Tee-Object`,
which in Windows PowerShell 5.1 writes UTF-16. In the summary:
- the two neural-lane sections showed every character separated by a
  replacement mark;
- the per-key section had been empty since the job was added: its `grep`
  found nothing in UTF-16.

### A program that stops answering

Five times in about 55 runs (2026-12-15 and 16, TSU-81), the settings
program stopped answering after the checker pressed Delete in the list of
spellings: no question came within 10 s, and for the next 40 s the program
read no message. The checker writes down what such a program was doing, in
the run itself and with Windows' own functions only:
- the keyboard layout and focus of the window's thread, and whether
  tsubame's text service was loaded in the program;
- every thread's stack and what Windows says it waits for (its wait chain),
  in `<name>-hang-stacks.txt`;
- a dump of the program's threads, `<name>-hang.dmp`, to open in a
  debugger. It holds each thread's registers and stack, the modules
  loaded, the handles and the threads' times, and nothing else of the
  program's memory: not its heap, and not its environment block. It stays
  in the run's evidence (`windows-probe-evidence-ordinary`), kept for 30 days like
  the rest, which anyone can download.

The first of these with a dump (run 49710932753, attempt 1, read with
`-f read-dump`, below) showed the cause. The question was then Windows'
task dialog (`TaskDialogIndirect`), and the first task dialog of a process
starts a part of the common controls, DirectUI, once for the whole process
on the thread that asks. About 10 s after Delete the window thread was in
`comctl32!DirectUI::RegisterStandardControls`, called from
`InitProcessWorker`, `CCDuiInitProcess` and `CTaskDialog::Show`; at the
dump, 43 s after Delete, still in the same start-up, at the first
instruction of a constructor called from `DirectUI::BehaviorEngine::Create`.
It had used 0.7 s of processor time in the program's 46 s, so it was
waiting, most likely for code to be read from the disk: Windows Update's
installer (`TiWorker`) was using a processor core of the runner two minutes
later. Below the task
dialog the stack was the list's key notification and tsubame's handler of
it; no other thread of the program was doing anything. Each attempt of
`-f repeat-delete` has a program of its own, so that start-up ran every
time, but always after the run's first question: the code it reads was in
memory by then, which would be why none of them stopped. The questions are
now windows of the program's own (`crates/tsubame-settings/src/win/question.rs`),
which need nothing the program's other windows have not loaded. Its unit
tests answer a question with each button, Escape and Enter, and check that
it has only the program's controls (no `DirectUIHWND`);
`learned-spellings/question-window` checks the same of the installed
program, with the question's text, and the look passes photograph the
question in each look (`settings-learned-confirm*`).

Every run also notes, in `learned-spellings/question`, how long the question
took after Delete and how many times Home was pressed before the list said
a row was chosen. Until the questions were the program's own windows, this
was the run's first task dialog: in 9 passing runs it took 71 to 756 ms.
Before this was measured, the logs showed that in 5 of 50 passing runs,
Home and the question together took 3.5 to 10.2 s instead of under 1.3 s.
The later questions of `-f repeat-delete` came within 120 ms (TSU-81).

The settings program the checker drives gets only a few named variables of
the checker's environment, which on CI is the workflow step's
(`crates/tsubame-settings/src/bin/check/environment.rs`). These are where
Windows is, `LOCALAPPDATA`, where temporary files go, and where to write a
note of a crash. Nothing of the runner's (`GITHUB_*`, `RUNNER_*`) and no
token can be in its memory. `setup/environment` starts the checker itself
the same way and fails if it gets any other variable. A note names the
variables that were left out, without their values.

`-f repeat-delete=N` (`windows.yml`, by hand only) runs, after the usual
checks, what the check of that list does around the Delete key N times. Each
attempt uses a program started for it. The first N attempts run with tsubame
selected for the program's thread. For the next N, Japanese is taken out of
the user's languages and put back afterwards, so the text service is not
loaded at all. That way a hang with the text service and one without it can
be told apart. Asking the window for the US keyboard did not switch it. The job
may then take up to 150 minutes. Every attempt's line says how long the
question took and which keyboard layout the thread had. The files of an
attempt without a question are in `evidence/repeat-tsubame/` or
`evidence/repeat-us/`, with a dump for the first two of each.

`-f read-dump=<artifact number>` (`windows.yml`, by hand only) runs nothing
else. It reads the dumps in that evidence artifact
(`windows-probe-evidence-<part>`, or `windows-probe-evidence` from before
the tests were split) of an earlier run of the same workflow, from a
branch of this repository, with
Microsoft's debugger (`cdb` of the Windows SDK on the runner) and symbol
server (`scripts/read-dump.ps1`). tsubame's own frames are named with the
symbols of the same build: every Windows run uploads the PDBs of its x64
programs as `tsubame-windows-symbols`, beside the package and not in it,
and the debugger takes them only where they match the files that ran. A
run of a commit from before that upload (PR #106) has none, and its
tsubame frames stay module and offset. Nothing of the run that is read is built or run: the job
checks out only its own script, so code from another branch never runs in
the cache scope of the branch it was started from (CodeQL's cache
poisoning check). What it reads is in the run's artifact `dump-reading`
and summary: the modules, the threads' times (`!runaway`), every thread's
stack, the window thread's registers, stack memory and code around each
frame, the handles, Windows' own analysis of a hang, and the checker's
stack of the window thread named with the symbols. The dumps and the
symbols themselves stay on the runner.

### UI Automation's handlers on the desktop

Four times from 2026-12-15 to 17, `richedit/access` failed with "the
handlers were not registered in time" (TSU-87): the release run
49654880654 attempt 2, run 49785359819 attempt 1 (#119), run 49808966730
attempt 1 (#107) and run 50075911745 attempt 1 (#149). Three were in the
32-bit elevated pass and one in the 64-bit ordinary pass. Each came right
after the display's scale change (`candidate-window-scale-change`), 10.8
to 32 s after it, and each re-run passed. The check's own UI Automation
client (`crates/tsubame-tsf/src/bin/probe/uia.rs`) registers three
handlers on the desktop, as a screen reader does, on a thread of its own,
and had 10 s for it. The log could not say which call was slow or what
it waited for.

What was found, measured by an AI agent on a Windows test machine:
- Registering a handler on the desktop waits until every visible
  top-level window has answered UI Automation, other programs' windows
  too. A visible window of another program whose thread had stopped
  handling messages held the first `AddAutomationEventHandler` for 82 s,
  until that program ended. A hidden one held nothing, and
  `GetRootElement` waited for neither.
- With a window of another program that, again and again, stopped
  answering for 6 to 25 s and then answered for 2 to 8 s, 8 of 30 runs
  (a new 32-bit elevated probe each) failed as on CI, the watcher's
  thread ending 10.6 to 19.4 s after it started.
- The first watcher of a 32-bit probe also loads the 32-bit
  UIAutomationCore.dll, which was not in memory. In run
  50086704212 (an experiment branch that changed the scale and then
  registered, 20 times in one 32-bit elevated probe), making the client
  and finding the desktop took 1.0 s the first time and under 1 ms after
  it, and the first registration 0.41 s against 0.04 s. No window failed
  to answer after any of the 20 scale changes.

What held up the four failing runs is not known. A window of another
program, or the first use of the 32-bit DLL on a busy disk (as the first
task dialog [above](#a-program-that-stops-answering)), would look the
same in their logs. The next slow registration will say which.

The watcher now has 10 s for the registration calls, counted from when
the desktop's element exists, and the time in which a visible window of
another program does not answer `WM_NULL` within 250 ms is not counted;
60 s in all, however long it is kept waiting. Making the client and
finding the desktop run none of tsubame's code, so they count only
against the 60 s. The probe's own windows and tsubame's (window classes
`Tsubame…`, programs `tsubame…`) never excuse a wait, and nothing is
excused while one of them does not answer either. A message that the
probe's thread took long over, which would hold the registration up as
well, is judged after it returns. Every pass notes `richedit/access-watcher`:
how long each call took, the windows that did not answer and for how
long, and the longest message on the probe's thread meanwhile; a
failure says the same. On the test machine, under the same neighbour,
30 of 30 runs passed, 26 of them after waiting for it (6.2 s in the
median, at most 16.3 s). With the file cache emptied before each run
and no neighbour, 20 of 20 passed before and after (the registration
took 0.39 s in the median before and 0.38 s after, at most 2.0 and
1.9 s). With the probe's thread held for 15 s by one message, the check
still failed and named the probe's window, also while a window of
another program was silent at the same time.

### Without limits

* The live conversion study (`live-study.yml`) prints tables that compare
  settings with each other. It fails only if converted text goes back to
  kana under any policy, which `tsubame bench typing` checks every time.
* The IPC round trip on Windows, the dictionary lane's latency, the start-up
  and memory of the host with the neural lane, the context benchmark, and
  the Windows package's typing through the installed host print figures
  without limits.
* Fuzzing fails on a crash, a timeout or memory beyond its limit.
