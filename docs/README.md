# tsubame's documents

Every document in `docs/`, and the other notes in the repository, with one
line each. The top-level [README](../README.md) (in Japanese;
[English](../README.en.md)) and the [official site](https://tattsun.github.io/tsubame/)
(in Japanese) are for people who want to use tsubame. The documents here
are in English.

## Using tsubame

- [The official site](https://tattsun.github.io/tsubame/) (in Japanese):
  what tsubame is, the download, installing, privacy, updates, feedback and
  licences. Its source is `site/` ([site.md](site.md)).
- [windows-testing.md](windows-testing.md): trying a build of tsubame on
  Windows: what you will be warned about, installing, what to try, what to
  report, diagnostics, and how to get out if input stops working.
- [macos-testing.md](macos-testing.md): trying a CI build of the macOS
  input method by hand: installing it, what to try, and how to get out if
  input stops working.
- [parity.md](parity.md): feature by feature against Microsoft IME, Google
  Japanese Input and macOS's input method: what tsubame lacks, by priority,
  with sources; the platform rules for distributing an input method; what
  to build next.
- [roadmap.md](roadmap.md): the engine's milestones, and where the engine
  stood at milestone 2.

## How it works

- [architecture.md](architecture.md): the goals, the two lanes (dictionary
  and language model), what is where in the repository, the engine host,
  and how the dictionary lane and the neural lane work inside.
- [macos-frontend.md](macos-frontend.md): the macOS input method, in
  progress: its two layers (a Rust core and a thin InputMethodKit layer),
  its input modes, the engine host as a launchd agent, how the sandboxed
  input method reaches it, what each process may do, the bundle, the
  proposed minimum version and processors, what CI checks.
- [windows-frontend.md](windows-frontend.md): the Windows text service:
  keys and documents, the candidate window, input modes, kana input, the
  settings program, sandboxed applications, ARM64, what has been verified.
- [candidate-list.md](candidate-list.md): what a list of candidates
  holds: the host's candidates, then the block of forms with labels (all
  hiragana, all katakana, full-width and half-width letters, capitalised,
  lowercase); ↑ to it, duplicates, kana input, learning, how each frontend
  shows the labels.
- [romaji.md](romaji.md): romaji input: the table, and how the composer
  decides a run of one key (`www` is laughter, `ｗｗｗ`, not `っっw`), with
  a user's own table too.
- [live-conversion.md](live-conversion.md): live conversion: what is shown
  while the user types and when it may change; the rules, settings and
  presets, and how they were measured.
- [special-conversions.md](special-conversions.md): number forms, dates and
  times, eras, the calculator, symbols, 顔文字, emoji and postal codes:
  every trigger, where their candidates go, the data behind them.
- [suggestions.md](suggestions.md): suggestions while typing: what other
  input methods do, what tsubame does, the input history, speed and
  quality.
- [reconversion.md](reconversion.md): reconversion (再変換) of committed
  text: what the user does, reverse lookup and how well it reads, what is
  learned and kept.
- [learning.md](learning.md): learning from commits: what is remembered,
  why that, how it was measured, its limits.
- [ipc-protocol.md](ipc-protocol.md): the protocol between a frontend and
  the engine host, versions 1 to 8.
- [benchmarks.md](benchmarks.md): accuracy, learning, reverse lookup,
  latency, the host's start-up and the neural lane, as measured, with the
  runs they came from and how to read them.
- [evaluation.md](evaluation.md): the evaluation sets: sources, derivation,
  baseline, error analysis, limits of the measure.
- [accuracy-analysis.md](accuracy-analysis.md): where conversions with
  verification still go wrong, by cause, on the dev sets; what each cause
  could gain; how to run the per-sentence analysis.

## Security and privacy

- [user-data.md](user-data.md): the user dictionary, learning, input
  history and settings: where they live, who can read them, how to delete
  them; secure input, private mode, sandboxed applications, crash reports;
  importing another input method's dictionary.
- [ipc-security.md](ipc-security.md): who may talk to the engine host and
  why, the inference process's sandbox, sandboxed applications, what is
  tested on which system, and the known gaps.
- [supply-chain.md](supply-chain.md): dependencies and how they are
  pinned, where `unsafe` code is, what touches the network, and the
  third-party data with its licences.
- [security-review-2026-12-12.md](security-review-2026-12-12.md): a review
  of the whole repository and the fixes that followed (by an AI model).
- [security-review-2026-12-12-round2.md](security-review-2026-12-12-round2.md):
  a second, independent review and its fixes (by an AI model).
- [security-review-2026-12-16-macos.md](security-review-2026-12-16-macos.md):
  a review of the macOS input method before it was merged, and where each
  finding was fixed (by an AI model).
- [SECURITY.md](../SECURITY.md): how to report a vulnerability.

## Development and CI

- [development.md](development.md): building from source, the command-line
  tool, the neural lane, the user's words from the command line, the core
  as a library.
- [CONTRIBUTING.md](../CONTRIBUTING.md): what a pull request runs, which
  change asks for which measurement, and how shared files take entries
  without conflicts.
- [ci.md](ci.md): what each workflow runs and when, the limits that make a
  run fail and how they were set, what they cannot see.
- [fuzz/README.md](../fuzz/README.md): the fuzz targets and how to run them.
- [crates/tsubame-neural/README.md](../crates/tsubame-neural/README.md):
  the neural lane's crate.
- [crates/tsubame-infer/README.md](../crates/tsubame-infer/README.md): the
  inference process and how to build it with llama.cpp.
- [crates/tsubame-core/tests/fixtures/mozc-mini/README.md](../crates/tsubame-core/tests/fixtures/mozc-mini/README.md):
  the tiny hand-written dictionary the tests use.

## Release

- [installer.md](installer.md): the Windows installer (MSI): its pages,
  what it does in order, upgrades while tsubame is in use, uninstalling,
  what runs elevated.
- [macos-installer.md](macos-installer.md): the macOS installer package
  and the uninstaller package: what they put where, their scripts, what
  CI checks.
- [updater.md](updater.md): automatic updates: what the updater contacts
  and sends, how a release is authenticated, how to switch it off.
- [release.md](release.md): how a release is built, published, checked and
  (later) signed.
- [release-ci.md](release-ci.md): the design (TSU-121, not built yet) for
  finishing releases in CI with one approval: the jobs and what each
  holds, Windows published before macOS, the CI key for the update
  manifest, SignPath.
- [msix.md](msix.md): why tsubame cannot be an MSIX package.
- [site.md](site.md): the official site: what it promises (nothing loaded
  from anywhere else, one small script of its own that sends nothing), its
  look, the download buttons that pick the visitor's installer, how
  `pages.yml` publishes it, what to change on a release, and how GitHub
  Pages is switched on.
- [THIRD_PARTY_NOTICES](../THIRD_PARTY_NOTICES): the licences and notices of
  the data and code tsubame uses.
