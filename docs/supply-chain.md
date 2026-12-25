# Supply chain and third-party data

What tsubame depends on, how it is fetched and pinned, where `unsafe` code
is, and the data it is built from with their licences. The notices
themselves are in [THIRD_PARTY_NOTICES](../THIRD_PARTY_NOTICES).

## Dependencies and supply chain

* **Crates.** `Cargo.lock` has four third-party packages:
  [`memmap2`](https://crates.io/crates/memmap2) (memory mapping, for the
  dictionary), `libc` on Unix, and Microsoft's
  [`windows-sys`](https://crates.io/crates/windows-sys) with its companion
  `windows-link` on Windows. Everything else is written here: argument
  parsing, JSON, the IPC codec, SHA-256 (tested against the standard
  vectors), dates and numbers, the files of the user's data. There is no
  async runtime and no serialization framework.
* **llama.cpp** is the one large dependency, and it is not a crate. It is
  compiled from source at one pinned commit, only when the `neural` feature
  is asked for; no prebuilt binary is downloaded or linked.
  `scripts/fetch-llama.sh` fetches the paths that the build needs and checks
  them against a SHA-256 in
  [`llama.cpp.lock`](../crates/tsubame-infer/llama.cpp.lock); the build
  refuses a tree that was not verified, and never downloads. Only the
  `llama` and `ggml` libraries are built, not the server, the tools, the
  HTTP client or the `common` library.
* **The binding to llama.cpp** is a small C++ shim with a C interface, which
  Rust declares by hand. A binding crate would add `bindgen`, `cmake` and
  their trees to `Cargo.lock`, tie the llama.cpp revision to the crate's
  releases, and expose all of llama.cpp's API. The cost: moving to a newer
  llama.cpp means reading its header diff and adjusting the shim.
* **The C++ is in one process.** Without the feature the whole workspace is
  Rust, but for the Swift layers on macOS. With it, only `tsubame-infer`
  (and the command-line tool, for measuring) links llama.cpp; the engine
  host never does, and CI fails if its dependency tree contains that crate.
* **Model files** are pinned by SHA-256 in
  [`models.lock`](../crates/tsubame-neural/models.lock). The inference
  process hashes a model through the same file handle it then loads it
  from, and refuses a file with another hash.
* **`unsafe`** is where the operating system or C is called, and denied or
  forbidden elsewhere (`forbid(unsafe_code)` in the host, the frontend's
  state machine, the settings' common part, the command-line tool and the
  updater's checks). It is in: the mapping of the dictionary file (reads
  from the map are bounds-checked); `tsubame-ipc`'s transport, data
  directory, clock, and the code that confines the processes; the call of
  the llama.cpp shim (`tsubame-infer/src/llama.rs`); the Windows text
  service, the settings program's Win32 layer, the installer's custom
  actions; the updater's system layers; and the C interfaces between Rust
  and Swift on macOS.
* **The COM interfaces** the Windows text service needs are declared by
  hand over `windows-sys`, instead of taking the `windows` crate and its
  procedural macros. CI compares the declarations with Microsoft's own
  ([windows-frontend.md](windows-frontend.md)).
* **The fuzzing runtime** is a development tool with its own lockfile under
  `fuzz/`, not a dependency of any tsubame crate.
* **The network.** Only the updater uses it: where automatic updates are on,
  it asks this repository's releases for a signed manifest once a day
  ([updater.md](updater.md)). The input method, the engine host, the
  inference process and the settings have no network code: CI fails when a
  program other than the updater imports a networking library
  (`check-pe-imports.py`, `check-macho-imports.py`). Data, llama.cpp and
  models are fetched by separate scripts, from pinned revisions, and
  verified against recorded SHA-256 sums.
* **CI** pins actions by commit and checks licences, advisories, duplicate
  versions and crate sources with `cargo-deny` (its own release, pinned by
  SHA-256). A pull request from a fork gets a read-only token and no secrets.
  What each workflow runs, and where, is in [ci.md](ci.md); how a release is
  signed is in [release-ci.md](release-ci.md).

## Third-party data

This repository contains nobody else's dictionary, benchmark or model data
but tables derived from their files (Mozc's keymaps, code page 932, the kana
layouts), which [THIRD_PARTY_NOTICES](../THIRD_PARTY_NOTICES) lists. The
tests' dictionaries and the readings in `crates/tsubame-cli/benchdata` were
written for tsubame. `scripts/fetch-data.sh` fetches:

* **Mozc's open-source dictionary** (`src/data/dictionary_oss` of
  [google/mozc](https://github.com/google/mozc)), BSD-3-Clause, built largely
  on IPAdic (NAIST/ICOT notices) and the Okinawa Dictionary (public domain).
  A dictionary compiled from it is a derivative work: distribute
  [`THIRD_PARTY_NOTICES`](../THIRD_PARTY_NOTICES) with it.
* **Mozc's tables** of symbols, emoticons, emoji and single kanji with their
  readings, under the same licence, compiled into the dictionary. The emoji
  table's names and versions are Unicode's, whose notice is reproduced too.
* **Japan Post's postal code file** (`utf_ken_all.csv`, the edition of
  2026-11-30), compiled into the dictionary so that a postal code offers its
  address; `--no-postal` leaves it out. Japan Post does not assert copyright
  in it and allows free distribution. The file changes every month;
  tsubame's dictionary changes only with a new version of tsubame, so the
  addresses are those of the edition that version was built with
  ([special-conversions.md](special-conversions.md#data)).
* **Four lists of names**: a table made from **Wikidata** (CC0),
  **buimei-dict** (CC0), **otaku-game-ime-dict** (CC0) and
  **VTuberDictionary** (MIT). `--no-names` leaves them out. The Wikidata
  table is an asset of a release of this repository that holds only data
  ([release.md](release.md#data-releases)); the others are pinned commits of
  their authors' repositories. All are read as text
  ([names.md](names.md)).
* **AJIMEE-Bench**, CC BY-SA 3.0, and **the KNB corpus** (Kyoto University
  and NTT Blog Corpus 1.0), BSD-3-Clause: benchmark input only, in no
  dictionary and no package.

For the neural lane, two more scripts fetch:

* **llama.cpp** ([ggml-org/llama.cpp](https://github.com/ggml-org/llama.cpp)),
  MIT, as source (`scripts/fetch-llama.sh`): distribute its notices with a
  binary built with the neural lane.
* **zenz-v3.2-small** by Miwa-Keita, CC BY-SA 4.0
  (`scripts/fetch-model.sh`): the model weights, read as data at run time.
  They are not part of any binary. A release's installers contain the file
  unchanged, with the licence's notice, and so does the macOS package that CI
  builds for trying tsubame by hand; the Windows packages CI builds do not
  ([installer.md](installer.md)).

No code was taken from other input methods. The ATOK and Kotoeri key tables
are Mozc's, translated.
