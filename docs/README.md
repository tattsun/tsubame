# tsubame's documents

Every document in `docs/`, and the other notes in the repository, with one
line each. The top-level [README](../README.md) (in Japanese;
[English](../README.en.md)) and the [official site](https://tattsun.github.io/tsubame/)
(in Japanese) are for people who want to use tsubame. The documents here
are in English.

## Trying a build

- [windows-testing.md](windows-testing.md): trying a build on Windows: what
  you will be warned about, installing, what to try, what to report,
  diagnostics, and how to get out if input stops working.
- [macos-testing.md](macos-testing.md): the same for the macOS input method.

## How it works

- [architecture.md](architecture.md): the goals, the two lanes (dictionary
  and language model), what is where in the repository, the engine host,
  and how the two lanes work inside.
- [windows-frontend.md](windows-frontend.md): the Windows text service:
  keys and documents, the candidate window, input modes, kana input, key
  tables, the settings program, sandboxed applications.
- [macos-frontend.md](macos-frontend.md): the macOS input method: a Rust core
  and a thin InputMethodKit layer, its input modes, the engine host as a
  launchd agent, what each process may do, the bundle.
- [ipc-protocol.md](ipc-protocol.md): the protocol between a frontend and
  the engine host.
- [romaji.md](romaji.md): romaji input: the table, how a run of one key ends
  (`www` is laughter, `ｗｗｗ`), a user's own table.
- [live-conversion.md](live-conversion.md): live conversion: what is shown
  while the user types and when it may change; the rules, settings and
  presets.
- [candidate-list.md](candidate-list.md): what a list of candidates holds:
  the host's candidates, then the block of forms (all hiragana, all katakana,
  full-width and half-width letters, capitalised, lowercase).
- [special-conversions.md](special-conversions.md): number forms, dates and
  times, eras, the calculator, symbols, 顔文字, emoji and postal codes:
  every trigger, where their candidates go, the data behind them.
- [suggestions.md](suggestions.md): suggestions while typing, and the input
  history they come from.
- [reconversion.md](reconversion.md): reconversion (再変換) of committed
  text: what the user does, how the reading is found, what is learned and
  kept.
- [learning.md](learning.md): learning from commits: what is remembered, how
  it changes conversion, its limits.
- [names.md](names.md): the names added to Mozc's dictionary: the lists and
  their licences, which rows become words, their classes and costs, and how a
  list is updated.

## How well it works

- [benchmarks.md](benchmarks.md): accuracy, learning, reverse lookup,
  latency, the host's start-up and the neural lane, as measured, and how to
  read the figures.
- [evaluation.md](evaluation.md): the evaluation sets and the rules for using
  them, how to read the report, where conversions go wrong, limits of the
  measure.

## Security and privacy

- [user-data.md](user-data.md): the user dictionary, learning, input
  history and settings: where they live, who can read them, how to delete
  them; secure input, private mode, sandboxed applications, crash reports;
  importing another input method's dictionary.
- [ipc-security.md](ipc-security.md): who may talk to the engine host and
  why, the inference process's sandbox, sandboxed applications, and the
  limits of all this.
- [supply-chain.md](supply-chain.md): dependencies and how they are
  pinned, where `unsafe` code is, what touches the network, and the
  third-party data with its licences.
- [SECURITY.md](../SECURITY.md): how to report a vulnerability.

## Development and CI

- [development.md](development.md): building from source, the command-line
  tool, the neural lane, the user's words from the command line, the core
  as a library.
- [CONTRIBUTING.md](../CONTRIBUTING.md): what a pull request runs, and which
  change asks for which measurement.
- [ci.md](ci.md): what each workflow runs and when, the limits that make a
  run fail, what they cannot see.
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
- [release.md](release.md): how a release is built, published and checked.
- [release-ci.md](release-ci.md): how CI makes and publishes a release: the
  jobs and what each holds.
- [site.md](site.md): the official site: what it promises (nothing loaded
  from anywhere else), how it is written, its look, the recordings of
  tsubame at work, what to change on a release.
- [THIRD_PARTY_NOTICES](../THIRD_PARTY_NOTICES): the licences and notices of
  the data and code tsubame uses.
