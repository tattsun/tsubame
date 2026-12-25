# Contributing

How to build tsubame and run it from source is in
[docs/development.md](docs/development.md); every document is listed in
[docs/README.md](docs/README.md). The top-level README is for people who
use tsubame, in Japanese ([English](README.en.md)): design notes and
measurements go into `docs/`. A vulnerability is reported as
[SECURITY.md](SECURITY.md) says, not in an issue or a pull request.

## Pull requests and CI

A pull request runs, by itself, only what every change needs. Any further
verification a change calls for is started by whoever works on it, on the
pull request's branch, and the run is linked in the pull request's
description. A reviewer may ask for a run that is missing.

### Automatic, on every pull request

About half an hour, most of it the Windows end-to-end job.

* `Checks`, about a minute: formatting; clippy for Linux, Windows and
  macOS; every test on Linux; docs; the oldest supported Rust; cargo-deny;
  the workflows' rules; the links between the Markdown files and those of
  the site (`scripts/check-links.py`, which you can run before pushing); the
  Windows icon against the mark it is drawn from (`scripts/make-icon.py
  --check`); the COM declarations against Microsoft's bindings
  (`scripts/ci-com-declarations.sh`).
* `CI`: the neural crates' tests, clippy with the runtime, and two short
  sentences typed through the engine host, on Linux.
* `Conversion quality`, only when the change touches something the
  measurements depend on ([docs/ci.md](docs/ci.md#when-the-measurements-run)):
  the dictionary-only benchmarks with their floors, and the host's start-up
  with a limit. It is not a required check, so look at it yourself.
* `Windows frontend`: every test on Windows; the package built, every file
  of it checked for its imports and its hardening, installed, typed through
  in real programs and uninstalled. It is the only test of what a user
  installs, through the real text services framework.
* `Fuzz`, only when the change touches the protocol code, the host, the
  dictionary import, the updater or a fuzz target: one minute per target.
* `macOS checks`, where the repository has them switched on and the change
  touches what the macOS jobs read; not for a pull request from a fork
  ([docs/ci.md](docs/ci.md#the-macos-checks)).

For a pull request that changes only Markdown at the top or under `docs/`, or
the site, `Checks` runs whole, and `CI` and `Windows frontend` build and test
nothing ([docs/ci.md](docs/ci.md#pull-requests-that-change-only-documentation)).

### On demand: which change asks for which run

| If the change touches | Start, on the pull request's branch | Takes about |
| --- | --- | --- |
| Conversion quality (dictionary, lattice, ranking, the core's search, special conversions, learning) or the neural verifier (the model, how it is asked, the loop) | `gh workflow run quality.yml --ref <branch> -f measure=in-process` | 10 min |
| The engine host, the IPC protocol, or the inference process (`tsubame-infer`, how the host starts and confines it) | `gh workflow run quality.yml --ref <branch> -f measure=through-host` | 25 min |
| Both of the above, or you are not sure | `gh workflow run quality.yml --ref <branch> -f measure=both` | 25 min |
| How the neural lane shares the processor with other work (the inference process's threads and priority, when a verification is given up, when the lane rests) | `gh workflow run quality.yml --ref <branch> -f measure=contention -f compare=main`: typing beside busy threads with `main`'s host and the branch's, alternately on one runner ([docs/ci.md](docs/ci.md#the-lane-beside-busy-threads)) | 40 min (25 without `compare`) |
| Where conversions go wrong, sentence by sentence (before planning accuracy work, or to read a change's fixed and broken sentences) | `gh workflow run quality.yml --ref <branch> -f measure=analysis`: the dev sets with the model, one line per sentence, then one setting changed at a time; the files are the artifact `accuracy-analysis` | 75 min |
| The display policy (live conversion) or the typing simulation | `gh workflow run live-study.yml --ref <branch>` | 15 min |
| A decoder or parser: either IPC format, the neural lane's wire format, the host as a sandboxed application meets it, dictionary import | `gh workflow run fuzz.yml --ref <branch> -f targets="<targets>"` (the targets are in [fuzz/README.md](fuzz/README.md); ten minutes each unless `-f seconds=N`) | 13 min |
| How the Windows text service handles a key (`crates/tsubame-tsf`: the edit sessions, the candidate window, the list of suggestions, the timers) | `gh workflow run windows.yml --ref <branch> -f compare=main`: the whole Windows job, then keys timed through `main`'s DLL and the branch's, alternately on one runner ([docs/ci.md](docs/ci.md#key-handling-in-the-windows-text-service)) | 25 min |
| What live conversion costs a key on Windows (its default, the policy's work in the host, the DLL's live path) | `gh workflow run windows.yml --ref <branch> -f compare-live=true`: the same, through the branch's DLL with live conversion off and on | 25 min |

Changes to documentation, to the site (`site/`) or to CI alone need none of
these. Starting a run takes write access to the repository it runs in: with a
pull request from a fork, start it in the fork, or ask for it in the pull
request.

Start the run on the head you ask to be merged, and again after a push that
changes what it measures. Then find its address and put it into the pull
request's description, under "On-demand runs", with what it showed (passed,
or which threshold failed and why that is acceptable). A run that has not
finished yet may be linked as such.

```sh
gh run list --workflow quality.yml --branch <branch> --event workflow_dispatch \
    --limit 1 --json url,status,conclusion
```

### When to merge `main` into a pull request

A pull request's checks run on the pull request merged with `main` as `main`
was at the push. Merging `main` in starts all of them again, on runners every
pull request shares. So merge `main` in only when the pull request conflicts
with it, when something that landed touches the same files or the same
numbers (a protocol message or version, a limit), and once just before the
pull request is merged, not every time `main` moves.

### On `main` and every night

A push to `main` that changed something the measurements depend on is
measured whole, unless a run already did it on the same inputs; every night
whatever is not measured yet. The measurements have limits, and a run that
crosses one fails and says at the top of its page which limit and by how
much. [docs/ci.md](docs/ci.md#limits) lists the limits and what they cannot
see. A new limit goes into `scripts/ci-thresholds.py` and into the table
there.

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
  group, not at the end of the list. Refer to an item by its bold title; if a
  link is needed, put `<a id="...">` at the start of the item, after `1. `.
* **[THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES).** Sections have no numbers
  and are sorted by name, as is the contents list. A new section goes where
  its name sorts, with its own fields (source, version, `Stored:` saying
  whether it is in the repository or which script downloads it). Refer to a
  section by its name.
* **`scripts/ci-thresholds.py`.** A new limit goes at the end of its job's
  group in `CHECKS`, and its row at the end of its job's table in
  [docs/ci.md](docs/ci.md).
