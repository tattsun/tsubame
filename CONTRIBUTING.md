# Contributing

## Pull requests and CI

A pull request runs, by itself, only what every change needs. Any further
verification a change calls for is started by whoever works on it, on the
pull request's branch, and the run is linked in the pull request's
description. A reviewer may ask for a run that is missing.

### Automatic, on every pull request

About ten minutes, bounded by the Windows end-to-end job.

* `CI`: formatting, clippy, tests and docs on Linux, and the oldest supported
  Rust; build and tests on Windows, with the IPC round trip; the neural
  crates' tests, clippy with the runtime, and two short sentences typed
  through the engine host, on Linux and Windows; the dictionary-only
  benchmarks (AJIMEE-Bench and KNB dev accuracy, latency, display policies,
  learning, reverse lookup), under a minute, with their floors; the host's
  start-up against a reference timed on the runner, with a limit;
  cargo-deny.
* `Windows frontend`: the COM declarations against Microsoft's bindings;
  the package built, installed, typed through in real programs and
  uninstalled; the installed host's start-up, with a limit. It is the longest job (about ten minutes) and still runs
  on every change: it is the only test of what a user installs, through the
  real text services framework.
* `Fuzz`, only when the change touches the protocol code, the host or the
  dictionary import: one minute per target.

The neural lane's measurements, the live conversion study and longer fuzzing
do not run on pull requests. The job `neural lane through the engine host`
shows as skipped there.

### On demand: which change asks for which run

| If the change touches | Start, on the pull request's branch | Takes about |
| --- | --- | --- |
| Conversion quality (dictionary, lattice, ranking, the core's search, special conversions, learning) or the neural verifier (the model, how it is asked, the loop) | `gh workflow run ci.yml --ref <branch> -f measure=in-process` | 10 min |
| The engine host, the IPC protocol, or the inference process (`tsubame-infer`, how the host starts and confines it) | `gh workflow run ci.yml --ref <branch> -f measure=through-host` | 35 min |
| Both of the above, or you are not sure | `gh workflow run ci.yml --ref <branch> -f measure=both` | 35 min |
| The display policy (live conversion) or the typing simulation | `gh workflow run live-study.yml --ref <branch>` | 25 min |
| A decoder or parser: either IPC format, the neural lane's wire format, the host as a sandboxed application meets it, dictionary import | `gh workflow run fuzz.yml --ref <branch> -f targets="<targets>"` (the targets are in [fuzz/README.md](fuzz/README.md); ten minutes each unless `-f seconds=N`) | 13 min |
| How the Windows text service handles a key (`crates/tsubame-tsf`: the edit sessions, the candidate window, the list of suggestions, the timers) | `gh workflow run windows.yml --ref <branch> -f compare=main`: the whole Windows job, then keys timed through `main`'s DLL and the branch's, alternately on one runner ([docs/ci.md](docs/ci.md#key-handling-in-the-windows-text-service)) | 25 min |

Changes to documentation or to CI alone need none of these.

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
