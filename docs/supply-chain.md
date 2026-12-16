# Supply chain and third-party data

What tsubame depends on, how it is fetched and pinned, where `unsafe` code
is, and the data it is built from with their licences. The notices
themselves are in [THIRD_PARTY_NOTICES](../THIRD_PARTY_NOTICES). (These
sections were the top-level README until December 2026.)

## Dependencies and supply chain

* The core depends on one crate, [`memmap2`](https://crates.io/crates/memmap2),
  for portable memory mapping (it pulls in `libc` on Unix). The CLI adds
  nothing: argument parsing, the JSON reader for the benchmark file, and the
  benchmark statistics are small modules in this repository.
* The IPC transport calls the operating system directly: through `libc` on
  Unix and through [`windows-sys`](https://crates.io/crates/windows-sys),
  Microsoft's own bindings (with its companion `windows-link`), on Windows.
  There is no async runtime and no serialization framework; the codec is a
  few hundred lines in this repository. `Cargo.lock` has four third-party
  packages: `memmap2`, `libc`, `windows-sys`, `windows-link`. The neural
  lane did not add any, and neither did the user dictionary and learning:
  their files are plain text read and written by code in this repository.
  Special conversions did not either: date arithmetic, era names, number
  formatting and the calculator are written here, and the local time is read
  with one call to the operating system (`localtime_r`, `GetLocalTime`)
  through the two crates above.
* **llama.cpp** is the one large dependency, and it is not a crate. It is
  compiled from source at one pinned commit, only when the `neural` feature
  is asked for; no prebuilt binary is downloaded or linked. The source is
  fetched by `scripts/fetch-llama.sh`, limited to the paths that are compiled,
  and checked against a SHA-256 in
  [`llama.cpp.lock`](../crates/tsubame-infer/llama.cpp.lock); the build refuses
  a tree that was not verified, and never downloads. Of llama.cpp only the
  `llama` and `ggml` libraries are built: not its server, tools, HTTP client
  or `common` library.
* The binding is hand-written and small on purpose: a C++ shim of about 350
  lines with a C interface of 17 functions is the only code that calls
  llama.cpp, and Rust declares those functions by hand. The alternative, a
  binding crate, would have added `bindgen`, `cmake`, `cc` and their trees to
  `Cargo.lock`, tied the llama.cpp revision to the crate's releases, and
  exposed all of llama.cpp's API where a handful of calls are needed. The
  cost is that moving to a newer llama.cpp means reading its header diff and
  adjusting the shim by hand.
* `tsubame-core` contains no C or C++ and does not depend on the neural
  crate. Without the feature the whole workspace is Rust. With it, the C++
  is in one program, `tsubame-infer`; the engine host never links it, and
  CI fails if the host's dependency tree contains that crate.
* Model files are pinned by SHA-256 in
  [`models.lock`](../crates/tsubame-neural/models.lock). The inference process
  hashes a model through the same file handle the runtime then reads from
  (the host opens the file and hands it over), and refuses
  to load a file whose hash is not the pinned one. The SHA-256 is a small
  module in this repository, tested against the standard vectors.
* `unsafe` is confined to these places: the call that maps the dictionary
  file (all reads from the map are bounds-checked); the local time from
  the operating system (`tsubame-ipc/src/clock.rs`); the transport's calls
  into the operating system in `tsubame-ipc/src/transport`, each with a
  comment saying why it is sound; the Windows half of the private data
  directory (`tsubame-ipc/src/store/windows.rs`: owner and access-control
  list); the code that starts the inference process and takes its rights
  away (`tsubame-ipc/src/worker`: the AppContainer, mitigation policies
  and job object on Windows, the sandbox profile on macOS, Landlock and
  seccomp on Linux);
  the module that calls the llama.cpp
  shim (`tsubame-infer/src/llama.rs`; the rest of that crate denies
  `unsafe`); the Windows text service, the settings program's Win32 layer
  (`tsubame-settings/src/win`, and its checker) and the installer's
  custom actions (`packaging/windows/setup`), which are `unsafe` where the
  Windows API requires it. The protocol, the clients, the host and the
  frontend state machine contain none. (The Windows access-control tests
  also call the system directly, to start processes at a lower integrity
  level.)
* The Windows text service declares the COM interfaces it needs by hand
  over `windows-sys` instead of pulling in the `windows` crate and its
  procedural macros (sixteen more packages); the declarations are checked
  mechanically against Microsoft's own in CI. The reasoning is in
  [`docs/windows-frontend.md`](windows-frontend.md).
* The fuzzing runtime is a development tool with its own lockfile under
  `fuzz/`; it is not a dependency of any tsubame crate.
* Nothing in the engine, the engine host, the text service or the
  inference process performs network access, with or without the neural
  lane. The one program of tsubame that does is the updater,
  `tsubame-update.exe`, which asks this repository's GitHub Releases for a
  signed manifest once a day when the machine's answer to automatic
  updates is yes ([updater.md](updater.md)); CI fails any other program in
  the package that imports a networking DLL. Data, llama.cpp and models
  are fetched by separate scripts (shell,
  and one PowerShell script in the Windows package for the model),
  from pinned revisions, and verified against recorded SHA-256 checksums.
* CI runs `cargo-deny` (licenses, advisories, duplicate versions, crate
  sources), uses only standard GitHub-hosted runners, pins actions by commit,
  and runs with a read-only token and no secrets, so it is safe for pull
  requests from forks.
* Every pull request gets, in about ten minutes, the checks every change
  needs: formatting, lint and tests on Linux and Windows, the neural crates'
  tests and a run through the engine host, the dictionary-only benchmarks,
  cargo-deny, and the Windows package installed and typed through. The
  neural lane's measurements, the live conversion study and longer fuzzing
  run on pushes to `main`, every night, and on a pull request's branch when
  its author starts them; [CONTRIBUTING.md](../CONTRIBUTING.md) says which
  change asks for which, and [`docs/ci.md`](ci.md) has the limits that
  make those runs fail and say why.
* Pull requests and pushes to `main` are built and tested on Linux and
  Windows. The macOS jobs (build and tests, the IPC measurement, the neural
  lane's tests and smoke run) run every night and on demand instead, in
  `.github/workflows/macos.yml`: hosted macOS runners were often not
  available, and every pull request waited for jobs that never started.
  The transport, the data directory and the macOS input method (work in
  progress since December 2026, TSU-8) have macOS-only code, so a change
  that breaks it is seen the next night, not on its pull request. The plan
  was to bring macOS back to pull-request CI when work on the macOS
  frontend started; for now its pull requests link an on-demand run of the
  `frontend` job instead, a proposal for the owner to confirm
  ([macos-frontend.md](macos-frontend.md#proposed-decisions)).

## Third-party data

tsubame does not redistribute dictionary or benchmark data. The script fetches:

* **Mozc's open-source dictionary** (`src/data/dictionary_oss` of
  [google/mozc](https://github.com/google/mozc)), BSD-3-Clause, built largely
  on IPAdic (NAIST/ICOT notices) and the Okinawa Dictionary (public domain).
  A dictionary compiled from it is a derivative work: distribute
  [`THIRD_PARTY_NOTICES`](../THIRD_PARTY_NOTICES) with it.
* **Mozc's tables of symbols, emoticons and emoji** with their readings
  (`src/data/symbol`, `emoticon`, `emoji` of the same repository, same
  license), compiled into the dictionary. The emoji table's names and
  versions are Unicode's; the Unicode license notice is reproduced too.
* **AJIMEE-Bench** evaluation data, CC BY-SA 3.0, used only as benchmark input.
* **The KNB corpus** (Kyoto University and NTT Blog Corpus 1.0), BSD-3-Clause,
  from which `tsubame bench derive` builds the larger evaluation set.

It also fetches **Japan Post's postal code file** (`utf_ken_all.csv`, the
edition of 2026-11-30), which `tsubame dict build` compiles into the
dictionary (2.5 MiB) so that a postal code offers its address;
`--no-postal` on either command leaves it out. Japan Post publishes this
data under no named license; it says that it does not assert copyright in it
and that it may be distributed freely, and tsubame relies on that statement
as Mozc does. The file changes every month and **tsubame has no way to
update a dictionary**, so the addresses are those of the edition that was
built in, which `tsubame dict info` shows. Both points are set out in
[`docs/special-conversions.md`](special-conversions.md#data).

For the neural lane, two more scripts fetch:

* **llama.cpp** ([ggml-org/llama.cpp](https://github.com/ggml-org/llama.cpp)),
  MIT, as source. It is linked into binaries built with the neural lane:
  distribute its notices with such a binary. The Windows test package
  contains one (`tsubame-infer.exe`) and the notices with it.
* **zenz-v3.2-small** by Miwa-Keita, CC BY-SA 4.0: the model weights, read as
  data at run time. Never committed here and not part of any binary. A
  release's installer contains the file unchanged, with the licence's
  notice on its first page and in `THIRD_PARTY_NOTICES`; the CI packages of
  pull requests and `main` do not ([installer.md](installer.md#installing)).

The dictionaries used by the tests are tiny and hand-written for this project.

No code was taken from other input methods.
