# Building and running tsubame from source

How to build the engine, convert from the command line, add the neural
lane, keep your own words, and use the core as a library. For trying the
input methods, see [windows-testing.md](windows-testing.md) and
[macos-testing.md](macos-testing.md); for pull requests and CI,
[CONTRIBUTING.md](../CONTRIBUTING.md) and [ci.md](ci.md). How the parts fit
together is in [architecture.md](architecture.md).

## Quick start

Requirements: a Rust toolchain (the version in `rust-toolchain.toml` is
installed automatically by rustup; the minimum supported version is 1.88),
plus `bash`, `curl`, `tar` with `bzip2`, and `unzip` (or a `tar` that reads
zip archives, as macOS's does) for the data script.

```sh
# 1. Download Mozc's dictionary data, Japan Post's postal codes, the lists of
#    names, and what the benchmarks use, AJIMEE-Bench and the KNB corpus
#    (about 110 MB, checksummed; --no-ajimee --no-knbc leaves the last two out).
scripts/fetch-data.sh

# 2. Compile the dictionary (a few seconds; writes data/tsubame.dic, about 78 MB).
#    Postal codes are found in data/postal and included; --no-postal leaves them out.
#    So are the lists of names in data/names (docs/names.md); --no-names leaves them out.
cargo run --release -p tsubame-cli -- dict build --mozc data/mozc --output data/tsubame.dic

# 3. Convert something.
cargo run --release -p tsubame-cli -- convert きょうはいいてんきですね
cargo run --release -p tsubame-cli -- convert --romaji -n 3 toukyoutokkyokyokakyoku
cargo run --release -p tsubame-cli -- convert --prefix 今日は良 きょうはいいてんきですね

# 4. Numbers, dates, symbols: the candidates no dictionary lists.
cargo run --release -p tsubame-cli -- convert -n 8 100えん きょう やじるし
```

`tsubame help` lists every command and option. Neither the downloaded data nor
the compiled dictionary is stored in this repository; see
[Third-party data](supply-chain.md#third-party-data).

### With the neural lane

The steps above need only Rust. The neural lane also needs CMake (3.16 or
newer), a C++17 compiler and `git`, because llama.cpp is compiled from source:

```sh
# 5. Fetch the pinned llama.cpp source (42 MB) and the pinned model (74 MB), both checksummed.
scripts/fetch-llama.sh
scripts/fetch-model.sh

# 6. Build with the lane compiled in (compiles llama.cpp: a few minutes the first time).
cargo build --release -p tsubame-cli --features neural

# 7. The model reads the draft and corrects it.
target/release/tsubame convert --neural かれはしょうじょうをうったえた
target/release/tsubame convert --neural --context 入賞して、 かれはしょうじょうをうけとった

# 8. The same through the engine host: build the inference program and the host,
#    start the host, and ask it what its neural lane is doing.
cargo build --release -p tsubame-infer --features llama
cargo build --release -p tsubame-host
target/release/tsubame-host serve --dict data/tsubame.dic --model data/models/zenz-v3.2-small.gguf &
target/release/tsubame-host status
```

By default llama.cpp is compiled for the CPU of the machine that builds it.
Set `TSUBAME_LLAMA_CPU=baseline` for a build that runs on any x86-64 machine;
[`tsubame-infer`'s README](../crates/tsubame-infer/README.md) has the details.

### Your own words

The user dictionary and what tsubame learns from your choices are kept by
the engine host, so these commands talk to a running host
(`target/release/tsubame-host serve --dict data/tsubame.dic`; see
[Engine host](architecture.md#engine-host)):

```sh
# Bring a dictionary over from Microsoft IME (user dictionary tool →
# ツール → 一覧の出力), Google Japanese Input or Mozc (Dictionary Tool →
# 管理 → 選択した辞書をエクスポート). UTF-8, UTF-16 and Shift_JIS are read.
target/release/tsubame userdict import exported.txt --dry-run   # look first
target/release/tsubame userdict import exported.txt
target/release/tsubame userdict add つばめ 燕 --pos 名詞
target/release/tsubame userdict list
target/release/tsubame learning status     # also: on, off, clear
target/release/tsubame settings set private on   # private mode: keeps nothing more, until off (or you sign out; on Linux and macOS, or the host restarts)
```

`import` reports the encoding it found and what it did with every part of
speech that does not map cleanly. [user-data.md](user-data.md) has the
table, where the files are and how to delete them.

The keys are Microsoft IME's (Kotoeri's on macOS) unless the user chooses
otherwise. The host keeps that choice and the other settings, and the
frontends read them from there:

```sh
target/release/tsubame keys preset atok            # or kotoeri, ms-ime
target/release/tsubame keys import keymap.txt      # a keymap exported from Google Japanese Input, over the preset
target/release/tsubame settings set input.method kana   # the kana printed on a Japanese keyboard; romaji is the default
target/release/tsubame romaji import romaji.txt   # a romaji table exported from Google Japanese Input
target/release/tsubame settings                    # every setting, its value and what it takes
```

The settings window of an installed tsubame has most of this too.

### Building faster while you work

`--release` optimizes the whole program again after any edit. While you
work on a change, build with the `quick` profile instead (`Cargo.toml`):

```sh
cargo build --profile quick -p tsubame-cli -p tsubame-host
target/quick/tsubame bench accuracy --data data/ajimee/evaluation_items.json
```

It has the same optimizations without the link-time ones. The benchmarks
that count results (accuracy, learning, suggestions, reverse lookup) print
the same figures as with `--release`. Timings do not: compare latency,
start-up and key timings only between `--release` builds, and quote the ones
CI prints ([ci.md](ci.md)).

### The packages people install

They are built on the system they are for, from what the sections above
fetch and build:

* **Windows** (`dist\tsubame-windows` and the MSI). The job *build the
  package* of [`windows.yml`](../.github/workflows/windows.yml) is the recipe:
  its steps "Build everything" and "Stage the package" put the programs, the
  text services, the dictionary and the licences into the folder, which
  `install.ps1` in it installs, and
  [`build-installer.ps1`](../scripts/build-installer.ps1) makes the MSI from
  that folder ([installer.md](installer.md)).
* **macOS** (`tsubame.app` and the `.pkg`).
  [`build-bundle.sh`](../packaging/macos/build-bundle.sh) builds the bundle,
  `sign-bundle.sh` signs it ad hoc, `install.sh` installs it for a try, and
  [`build-pkg.sh`](../packaging/macos/build-pkg.sh) makes the installer
  package from it. The steps `bundle` and `pkg` of
  [`scripts/macos-ci/frontend.sh`](../scripts/macos-ci/frontend.sh) call
  them ([macos-frontend.md](macos-frontend.md#the-bundle),
  [macos-installer.md](macos-installer.md)).

### As a library

```rust
use std::sync::Arc;
use tsubame_core::{Composer, Dictionary, Request, Session};

let dict = Arc::new(Dictionary::open("data/tsubame.dic")?);
let mut composer = Composer::new();
let mut session = Session::new(dict);

for key in "kyouha".chars() {
    composer.push(key);
    // Called on every keystroke; only the new part of the reading is searched.
    let candidates = session.convert(&Request::new(&composer.reading()));
    println!("{}", candidates[0].text);
}
```

`Request` and `Candidate` are plain data with no borrowed engine state, so the
same calls can sit behind a process boundary, as they do in the engine host.
