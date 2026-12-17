# Contributing

How to build tsubame and run it from source is in
[docs/development.md](docs/development.md); every document is listed in
[docs/README.md](docs/README.md). The top-level README is for people who
use tsubame, in Japanese ([English](README.en.md)): design notes and
measurements go into `docs/`.

## Pull requests and CI

A pull request runs, by itself, only what every change needs. Any further
verification a change calls for is started by whoever works on it, on the
pull request's branch, and the run is linked in the pull request's
description. A reviewer may ask for a run that is missing.

### Automatic, on every pull request

About half an hour, bounded by the Windows end-to-end job (28 minutes in
the median from 2026-12-12 to 2026-12-17, plus any wait for a runner:
[docs/ci.md](docs/ci.md#runners)).

* `CI`: formatting, clippy, tests and docs on Linux, and the oldest supported
  Rust; the links between the Markdown files and their `#anchors`, and
  the official site's (`scripts/check-links.py`, which you can run before
  pushing); the Windows icon against the mark it is drawn from
  (`scripts/make-icon.py --check`); build and tests on Windows, with the IPC round trip; the neural
  crates' tests, clippy with the runtime, and two short sentences typed
  through the engine host, on Linux and Windows; the dictionary-only
  benchmarks (AJIMEE-Bench and KNB dev accuracy, latency, display policies,
  learning, reverse lookup), under a minute, with their floors; the host's
  start-up against a reference timed on the runner, with a limit;
  cargo-deny.
* `Windows frontend`: the COM declarations against Microsoft's bindings;
  the package built, every file of it checked for its imports and its
  hardening (Control Flow Guard, shadow stack compatibility, imports from
  System32 only), installed, typed through in real programs (one of them
  started in strict mode) and uninstalled; the installed host's start-up,
  with a limit (it only warned
  on pull requests for a while, when Windows Update on the runner pushed it
  over on changes that did not touch the host: docs/ci.md, "The host's
  start-up"). It is the longest job (about half an hour, most of it typing
  through the installed text service in five kinds of program) and still runs
  on every change: it is the only test of what a user installs, through the
  real text services framework.
* `Fuzz`, only when the change touches the protocol code, the host or the
  dictionary import: one minute per target, up to four targets a job.

The neural lane's measurements, the live conversion study and longer fuzzing
do not run on pull requests. The job `neural lane through the engine host`
shows as skipped there.

### On demand: which change asks for which run

| If the change touches | Start, on the pull request's branch | Takes about |
| --- | --- | --- |
| Conversion quality (dictionary, lattice, ranking, the core's search, special conversions, learning) or the neural verifier (the model, how it is asked, the loop) | `gh workflow run ci.yml --ref <branch> -f measure=in-process` | 10 min |
| The engine host, the IPC protocol, or the inference process (`tsubame-infer`, how the host starts and confines it) | `gh workflow run ci.yml --ref <branch> -f measure=through-host` | 35 min |
| Both of the above, or you are not sure | `gh workflow run ci.yml --ref <branch> -f measure=both` | 35 min |
| How the neural lane shares the processor with other work (the inference process's threads and priority, when a verification is given up, when the lane rests) | `gh workflow run ci.yml --ref <branch> -f measure=contention -f compare=main`: typing beside 0, 2, 3 and 4 busy threads with `main`'s host and the branch's, alternately on one runner, two Linux and two Windows runners ([docs/ci.md](docs/ci.md#the-lane-beside-busy-threads)) | 40 min (25 without `compare`) |
| Where conversions go wrong, sentence by sentence (before planning accuracy work, or to read a change's fixed and broken sentences) | `gh workflow run ci.yml --ref <branch> -f measure=analysis`: the dev sets with the model, one line per sentence, then one setting changed at a time; the files are the artifact `accuracy-analysis` ([docs/accuracy-analysis.md](docs/accuracy-analysis.md)) | 75 min |
| The display policy (live conversion) or the typing simulation | `gh workflow run live-study.yml --ref <branch>` | 25 min |
| A decoder or parser: either IPC format, the neural lane's wire format, the host as a sandboxed application meets it, dictionary import | `gh workflow run fuzz.yml --ref <branch> -f targets="<targets>"` (the targets are in [fuzz/README.md](fuzz/README.md); ten minutes each unless `-f seconds=N`) | 13 min |
| How the Windows text service handles a key (`crates/tsubame-tsf`: the edit sessions, the candidate window, the list of suggestions, the timers) | `gh workflow run windows.yml --ref <branch> -f compare=main`: the whole Windows job, then keys timed through `main`'s DLL and the branch's, alternately on one runner ([docs/ci.md](docs/ci.md#key-handling-in-the-windows-text-service)) | 25 min |
| What live conversion costs a key on Windows (its default, the policy's work in the host, the DLL's live path) | `gh workflow run windows.yml --ref <branch> -f compare-live=true`: the same, through the branch's DLL with live conversion off and on | 25 min |

Changes to documentation, to the site (`site/`) or to CI alone need none
of these. A pull request that changes only Markdown at the top or under
`docs/`, and the site, does not even build: its automatic checks are the
links, the site and the icon, under half a minute of work once runners
are free ([docs/ci.md](docs/ci.md#pull-requests-that-change-only-documentation)).

Start the run on the head you ask to be merged, and again after a push that
changes what it measures. Then find its address and put it into the pull
request's description, under "On-demand runs", with what it showed (passed,
or which threshold failed and why that is acceptable):

```sh
gh run list --workflow ci.yml --branch <branch> --event workflow_dispatch \
    --limit 1 --json url,status,conclusion
```

A run that has not finished yet may be linked as such. A dispatched `ci.yml`
run also repeats the automatic jobs; they are not skipped there, so that a
check never reports "skipped" for a commit on which it failed.

### When to merge `main` into a pull request

A pull request's checks already run on the pull request merged with
`main` as `main` was at the push. Merging `main` in starts all of them
again, the half-hour Windows job included, on runners every pull request
shares. So merge `main` in only when the pull request conflicts with it,
when something that landed touches the same files or the same numbers (a
protocol message or version, a limit), and once just before the pull
request is merged, so that its last green checks include the `main` it
lands on. Not every time `main` moves: from 2026-12-12 to 2026-12-17, more
than half of the pull requests' Windows runs were on such merges.

### On `main` and every night

The same measurements run on every push to `main` (the held-out half of the
evaluation set only there) and every night, so that a regression nobody
asked to measure is seen within a day. Every measurement in those runs has
a limit, and a run that crosses one fails and says, at the top of its page,
which limit and by how much. [docs/ci.md](docs/ci.md) lists the limits, how
they were set, and what they cannot see.

A new measurement with a limit goes into `scripts/ci-thresholds.py` and the
table in [docs/ci.md](docs/ci.md), so that its failure is reported the same
way.

## Shared files: adding an entry without a conflict

Several files collect entries from many pull requests. They are laid out so
that two pull requests adding *different* entries edit different lines, and
nothing has to be renumbered:

* **Fuzz targets.** The `Fuzz` workflow runs every file in
  `fuzz/fuzz_targets/`; there is no list to edit. Add the file, its
  `[[bin]]` in `fuzz/Cargo.toml`, seeds in `fuzz/seeds/<name>/`, and its row
  in the table of [fuzz/README.md](fuzz/README.md), the `[[bin]]` and the row
  where the name sorts.
* **[docs/README.md](docs/README.md).** A new document gets one line in
  its group, at the end of the group.
* **[docs/windows-testing.md](docs/windows-testing.md).** Every item is
  written `1.` (Markdown numbers them). Add a new item at the end of its
  group (*The mode*, *Typing*, *Places*, ...), not at the end of the list.
  Refer to an item by its bold title; if a link is needed, put
  `<a id="...">` at the start of the item, after `1. `.
* **[THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES).** Sections have no numbers
  and are sorted by name, as is the contents list. A new section goes where
  its name sorts, with its own fields (source, version, `Stored:` saying
  whether it is in the repository or which script downloads it). Refer to a
  section by its name.
* **[docs/parity.md](docs/parity.md).** Its last section, "Keeping this
  document true", has the rules: source keys are names (`M-mode-per-thread`),
  never the next number, sorted in their table; long explanations of the
  tsubame column go into a note under the table; "The short version"
  changes only when a status mark changes; "What to build next" refers to
  items by link, never by number.
* **`scripts/ci-thresholds.py`.** A new limit goes at the end of its job's
  group in `CHECKS`, and its row at the end of its job's table in
  [docs/ci.md](docs/ci.md).
