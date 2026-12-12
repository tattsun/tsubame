# tsubame

A Japanese input method (IME) for macOS and Windows with a Rust core.

**Status: milestone 2.** The platform-independent engine exists and is
benchmarked. Milestone 1 built the dictionary lane: romaji composition, a
memory-mapped dictionary, and a lattice/Viterbi kana-kanji converter with
N-best, prefix-constrained search and an incremental per-keystroke API; and
the engine host, the process that frontends will talk to, with its IPC
protocol, on Linux, macOS and Windows. Milestone 2 adds the neural lane: a
small local language model, run through llama.cpp, verifies each draft and
corrects it through constraints on the lattice. It also adds what makes an
input method the user's own: a user dictionary (with import from Microsoft
IME, Google Japanese Input and Mozc), learning from what the user commits, and editing
a conversion phrase by phrase. The engine host runs the neural lane too:
the model lives in a separate process with reduced rights, and its results
are pushed to frontends that ask for them. A first Windows frontend exists
as a test build ([`docs/windows-testing.md`](docs/windows-testing.md)); it
has not been used by a person yet, and there is no macOS frontend. What you
can run everywhere is the command-line tool, the engine host and the
benchmarks.

## Goals

In priority order:

1. **Latency that feels instant.** A keystroke must never wait on anything
   slow.
2. **Accuracy on par with the best open neural kana-kanji converters.**
3. **Code and a supply chain you can audit.** Few, well-known dependencies;
   pinned and checksummed data; no network access at run time.

## Two lanes

Neural converters are accurate but take tens of milliseconds per inference;
dictionary converters answer in microseconds but pick the wrong homophone
about half the time. tsubame runs both, in two lanes, so that the display is
never blocked by the model:

```text
 keystroke
     │
     ▼
 ┌──────────────────────────── sync lane (tsubame-core) ─────────────────────┐
 │ romaji → kana → dictionary lattice → Viterbi → draft shown immediately    │
 └───────────────┬───────────────────────────────────────────▲───────────────┘
                 │ draft                                      │ "the result must
                 ▼                                            │  start with …"
 ┌──────────────────────────── async lane (tsubame-neural) ──┴───────────────┐
 │ small local language model reads the draft in one forward pass;           │
 │ where it disagrees, it sends back a prefix constraint; the lattice is     │
 │ searched again under that constraint and the display is patched           │
 └───────────────────────────────────────────────────────────────────────────┘
```

The async lane follows the *Zenzai* approach described by the azooKey project
([article, in Japanese](https://zenn.dev/azookey/articles/ea15bacf81521e)): the
model does not generate text freely, it *verifies* the dictionary lane's draft
and corrects it through constraints, so every result is still a path through
the dictionary lattice. The model is a small GPT-2-class network
([zenz-v3.2-small](https://huggingface.co/Miwa-Keita/zenz-v3.2-small-gguf),
about 95M parameters, a 74 MB file) run locally through llama.cpp. It is
swappable, and it is optional: the engine builds and works without it.

The two lanes meet in one call of the core,
[`Session::candidates_with_prefix`](crates/tsubame-core/src/convert/mod.rs),
which searches only the paths whose text starts with a given string. Every
result of the async lane is tagged with the revision of the reading it was
computed for, so a result that arrives after the next keystroke is recognised
by comparing two numbers.

Two sources of different speed mean that text on screen can change after it
was shown. What is shown, and when, is decided in one place, the display
policy ([`tsubame_core::live`](crates/tsubame-core/src/live/mod.rs)): by
default a word is converted when the next one is begun, and appears as the
model read it, so that what has been shown rarely changes again.
[`docs/live-conversion.md`](docs/live-conversion.md) has the rules, the
presets and the measurements. The engine host runs it for a frontend that
asks (protocol version 7) unless the user has switched it off
(`tsubame live off`, or the settings window's 入力 page; on by default, and
never in sandboxed or elevated programs), and the Windows frontend shows
what it says. Without the model, which no package includes yet, the same
rules convert from the dictionary alone.

In the engine host the async lane is split in two once more: the loop and
the lattice stay in the host, and the model answers its questions from a
process of its own that is allowed nothing but computation
([The neural lane in the host](#the-neural-lane-in-the-host)).

## What is in the repository

| Path | Contents |
| --- | --- |
| `crates/tsubame-core` | The engine as a library: no UI, no OS assumptions, no network. |
| `crates/tsubame-neural` | The neural lane, Rust only: the verification loop, its worker thread, model pinning, and the messages by which the loop asks a model in another process. [Its README](crates/tsubame-neural/README.md). |
| `crates/tsubame-infer` | The `tsubame-infer` binary: the inference process. llama.cpp is compiled into this program only (behind its `llama` feature); the engine host starts it with reduced rights and never links it. [Its README](crates/tsubame-infer/README.md) covers the build. |
| `crates/tsubame-cli` | The `tsubame` binary: convert text, build dictionaries, run benchmarks. Its `benchdata/` holds 25 readings for the special conversions and what each must offer, written for tsubame. |
| `crates/tsubame-ipc` | The IPC protocol, the local transport with its access checks, and the client a frontend uses. |
| `crates/tsubame-host` | The `tsubame-host` binary: the long-running engine process, with the neural lane in it. |
| `crates/tsubame-frontend` | What a frontend does with a key, independent of the platform: the composition state machine, tested through a real host on every platform. |
| `crates/tsubame-tsf` | The Windows frontend: a Text Services Framework DLL that translates between Windows and the state machine. First milestone; installed and typed with by one person on one machine so far, see [`docs/windows-frontend.md`](docs/windows-frontend.md). |
| `crates/tsubame-settings` | The settings program (`tsubame-settings.exe`): the settings window, the romaji and key table windows, word registration, the dictionary tool and the import of another IME's dictionary, Win32 dialogs drawn in the look of Windows 11's Settings, over a model that has no UI and its own tests. The text service starts it from the input indicator's menu and Ctrl+F7; [`docs/windows-frontend.md`](docs/windows-frontend.md#the-settings-program). |
| `packaging/windows` | Install, uninstall and diagnostics scripts for Windows test builds; [`docs/windows-testing.md`](docs/windows-testing.md) says how to try one. |
| `docs/ipc-protocol.md`, `docs/ipc-security.md` | The protocol specification, and who may connect and why. |
| `docs/special-conversions.md` | [Special conversions](docs/special-conversions.md): number forms, dates and times, eras, the calculator, symbols, 顔文字, emoji and postal codes; every trigger, the rules for where their candidates go, the data behind them, and what is left out. |
| `docs/user-data.md`, `docs/learning.md` | The user dictionary, the learning data and the settings: where they live, who can read them, how to delete them; what is learned from commits and how that was measured. |
| `fuzz` | Fuzz targets for the IPC decoders and for the messages between the host and the inference process (a separate Cargo workspace). |
| `scripts/fetch-data.sh` | Downloads dictionary and benchmark data at pinned commits, and Japan Post's postal code file at a pinned edition, with checksums. |
| `scripts/fetch-llama.sh`, `scripts/fetch-model.sh` | Download the pinned llama.cpp source and the pinned model, with checksums. Only needed for the neural lane. |
| `docs/evaluation.md` | The evaluation sets: sources, derivation, baseline, error analysis. |
| `docs/reconversion.md` | Reconversion (再変換) of committed text: what the user does, what Microsoft IME and Google Japanese Input do, reverse lookup and how well it reads, what is learned and kept. |
| `docs/suggestions.md` | Suggestions while typing: what Microsoft IME and Google Japanese Input do, what tsubame does, the input history, the settings, speed and quality measured. |
| `docs/live-conversion.md` | Live conversion: what is shown while the user types and when it may change. The rules, the settings and presets, how they were measured, what is open. |
| `docs/parity.md` | [Feature comparison](docs/parity.md) with Microsoft IME, Google Japanese Input and macOS's input method: what tsubame lacks, by priority, with sources; the platform rules for distributing an input method; what to build next. |
| `THIRD_PARTY_NOTICES` | Licenses and notices of the data and crates tsubame uses. |

Inside the core:

* **`romaji`**: an incremental state machine fed one key at a time (pending
  consonants, `n`/`nn`, small tsu, backspace), driven entirely by a rule table
  that can be replaced or extended
  ([default table](crates/tsubame-core/src/romaji_default.tsv)); a user's
  table is read in Google Japanese Input's format, with bounds.
* **`dict`**: a compiled binary dictionary that is memory-mapped and read in
  place, and the builder that produces it. Sources are pluggable through the
  `DictionarySource` trait; Mozc's open-source dictionary is the first one.
* **`convert`**: lattice construction and Viterbi search over the mapped
  dictionary, exact N-best, prefix constraints, and a `Session` that reuses
  work between keystrokes, splits a conversion into phrases whose
  boundaries and spellings can be changed, learns from commits, and
  suggests what the user may be about to type.
* **`rewrite`**: the stage after the search that adds the candidates a
  dictionary cannot hold (`１００円` and `百円` for `100えん`, the date for
  `きょう`, `→` for `やじるし`, the answer to `1+1=`) without changing the
  first candidate or the order of the others
  ([`docs/special-conversions.md`](docs/special-conversions.md)).
* **`user`**: the user dictionary, what was learned, and the input history
  that suggestions come from. The first two are merged into the lattice
  next to the system dictionary's words.
* **`reverse`**: from written text back to its reading, for reconversion:
  a lattice over the text with the same dictionaries and costs, the
  converter's roles swapped
  ([`docs/reconversion.md`](docs/reconversion.md)).
* **`live`**: the display policy of live conversion: a state machine that is
  given keys, drafts, verifications as they arrive, manual choices and the
  time, and says which words are shown converted
  ([`docs/live-conversion.md`](docs/live-conversion.md)).

## Quick start

Requirements: a Rust toolchain (the version in `rust-toolchain.toml` is
installed automatically by rustup; the minimum supported version is 1.88),
plus `bash` and `curl` for the data script.

```sh
# 1. Download Mozc's dictionary data, Japan Post's postal codes and AJIMEE-Bench
#    (about 115 MB, checksummed).
scripts/fetch-data.sh

# 2. Compile the dictionary (a few seconds; writes data/tsubame.dic, about 59 MB).
#    Postal codes are found in data/postal and included; --no-postal leaves them out.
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
[Third-party data](#third-party-data).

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
[`tsubame-infer`'s README](crates/tsubame-infer/README.md) has the details.

### Your own words

The user dictionary and what tsubame learns from your choices are kept by
the engine host, so these commands talk to a running host
(`target/release/tsubame-host serve --dict data/tsubame.dic`; see
[Engine host](#engine-host)):

```sh
# Bring a dictionary over from Microsoft IME (user dictionary tool →
# ツール → 一覧の出力), Google Japanese Input or Mozc (Dictionary Tool →
# 管理 → 選択した辞書をエクスポート). UTF-8, UTF-16 and Shift_JIS are read.
target/release/tsubame userdict import exported.txt --dry-run   # look first
target/release/tsubame userdict import exported.txt
target/release/tsubame userdict add つばめ 燕 --pos 名詞
target/release/tsubame userdict list
target/release/tsubame learning status     # also: on, off, clear
target/release/tsubame settings set private on   # private mode: nothing kept anywhere, until off
```

On Windows the same is in a window: the settings program, opened from the
input indicator's right-click menu or the Start menu, has the learning and
private-mode switches, the key preset, a dictionary tool, word registration
(also Ctrl+F7, with the selected text filled in) and the import.

`import` reports the encoding it found and what it did with every part
of speech that does not map cleanly: Microsoft IME's names are given
Google Japanese Input's (`さ変名詞` becomes `名詞サ変`); verbs and adjectives are registered in the form written and their
other forms are not generated; `サジェストのみ` is kept but not used; names
tsubame does not know are kept and treated as nouns.
[`docs/user-data.md`](docs/user-data.md) has the table, where the files are
and how to delete them.

The keys are Microsoft IME's unless the user chooses otherwise; the host
keeps that choice too, and the Windows text service reads it from there:

```sh
target/release/tsubame keys preset atok            # or kotoeri; ms-ime is the default
target/release/tsubame keys import keymap.txt      # a keymap exported from Google Japanese Input, over the preset
target/release/tsubame settings set input.method kana   # the kana printed on a Japanese keyboard; romaji is the default
target/release/tsubame romaji import romaji.txt   # a romaji table exported from Google Japanese Input
target/release/tsubame settings                    # every setting, its value and what it takes
```

On Windows these are in the settings window too: the input method on
its 全般 page with a window for the romaji table, the key preset on キー操作
with a window for the user's own key table (each reads a file, says what
it holds before anything changes, writes the table in use to a file, and
goes back to the built-in one), and the suggestions on サジェスト.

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
same calls can sit behind a process boundary, which is where frontends use
them from.

## Engine host

Frontends do not link the engine. One `tsubame-host` process per user and
login session owns the dictionary, and frontends talk to it over a local
channel: a Unix domain socket on macOS and Linux, a named pipe on Windows.
An input method is loaded into every application the user types in; this
keeps what is loaded there small, lets all applications share one dictionary
and (later) one model, and means a fault in the engine cannot take an
application down.

```sh
cargo build --release
target/release/tsubame-host serve --dict data/tsubame.dic   # in one terminal
target/release/tsubame-host status                          # in another
```

(On Windows the host has no console window, so that starting it in the
background shows nothing; its output appears when redirected, for example
`tsubame-host status | more`.)

* **Protocol.** Versioned, length-prefixed binary messages: keys or a reading
  in, the composition and candidates out, commit, cancel, left context,
  settings; and, since version 2, phrases (文節) with movable boundaries, the
  user dictionary, the learning switches and secure input. A version 1
  frontend keeps working. The host can also push *updates*, better candidates for a reading
  it has already answered, tagged with the revision of the reading they
  belong to; a frontend drops an update if the user has typed on. That is
  how the neural lane's results arrive (below). Version 3 adds one request,
  the state of that lane; version 4 reconversion of text in the document;
  version 5 the user's settings, kept by the host
  ([user-data.md](docs/user-data.md#settings)); version 6 suggestions while
  typing ([suggestions.md](docs/suggestions.md)); version 7 live conversion,
  in which the host runs the display policy and says what to show
  ([live-conversion.md](docs/live-conversion.md#in-the-engine-host));
  version 8 a phrase's candidate list in pages, so that a list goes on
  past the 64 one reply carries.
  Specification: [`docs/ipc-protocol.md`](docs/ipc-protocol.md).
* **Who may connect.** Only processes of the same user in the same login
  session, checked by both ends: a private directory plus kernel peer
  credentials on Unix; an explicit security descriptor, integrity labels and
  token checks on Windows. An endpoint somebody else created first is
  detected and refused, never used. There is no TCP and no other network code.
  On Windows, elevated applications get a host of their own, and sandboxed
  ones (Store applications, the Start menu's search, Settings, low-integrity
  processes) reach the user's host through a second, untrusted endpoint
  where they may convert and commit and nothing else: their commits teach
  nothing, and the user's data can be neither read as lists nor changed.
  [`docs/ipc-security.md`](docs/ipc-security.md) has the reasoning, what is
  tested on which OS, and the known gaps.
* **Hostile input.** Every message is bounded and strictly validated, every
  wait has a deadline, and the decoders are fuzzed ([`fuzz/`](fuzz/README.md)).
* **Failure.** A frontend never waits on the host: client calls have
  deadlines, a host that dies is reported at once, and the client reconnects
  in the background and can restart the host. The host verifies the whole
  dictionary (checksum and internal references) before it answers its first
  conversion, so a damaged file means "no conversion", not a crash while
  typing.
* **The user's data.** The host keeps the user dictionary and what it
  learned from commits, in memory and in one directory that only the user
  can read (mode `0700`/`0600` on Unix, a protected single-entry
  access-control list on Windows; both checked at every start). A commit
  of a candidate that was not the first one makes it the first next time;
  deleting what was just committed takes the lesson back; learning can be
  switched off and cleared. Writes happen on a thread of their own,
  atomically, and never delay a keystroke; a damaged file is set aside and
  costs the user data, not the host. A frontend marks *secure input* (a
  password field) on its connection, and nothing typed there is learned or
  stored. [`docs/user-data.md`](docs/user-data.md).
* **Privacy.** The host has no log statement that can carry typed or
  converted text, in any build. No network code. The installer excludes
  tsubame's programs from Windows' crash reports
  ([`docs/user-data.md`](docs/user-data.md#crash-reports)).

`tsubame-ipc` is the crate a frontend uses (`Client`, `Supervisor`).

### The neural lane in the host

The host verifies conversions with the model, for frontends that ask for
updates, and stays what it was for those that do not.

* **Two answers.** A key is answered by the dictionary, as before, in the
  same time as before. The model then reads that draft, and the host pushes
  one update for the reading: the verified conversion first. A frontend that
  asks for candidates later gets the verified conversion first too, once
  there is one, and the dictionary's draft until then. What a frontend does
  with it is the frontend's decision; the Windows frontend uses it for a
  conversion the user has not touched.
* **The model is in another process.** `tsubame-infer` is started by the
  host with a private pipe and the model file, already open, and nothing
  else. It can compute and answer; it has no dictionary, no user data and
  no way to open a file, and on macOS and Linux no way to reach the
  network. (On Windows two of those have gaps, which
  [`docs/ipc-security.md`](docs/ipc-security.md#the-inference-process)
  spells out.) The verification loop and the lattice stay in the host, so
  whatever that process answers, the result is a conversion the dictionary
  could have produced.
* **It may fail.** If the inference process crashes, hangs or is killed,
  conversion goes on with the dictionary and the host starts another, with
  growing pauses. Without a model file, with a file that is not the pinned
  one or on a processor too old for the program, the host converts with the
  dictionary alone and says which it is (`tsubame-host status`); none of
  them is an error. The host never
  downloads a model: `scripts/fetch-model.sh` and, in the Windows package,
  `fetch-model.ps1` do, when a person runs them.
* **It yields.** The inference threads run at lowered priority, on half the
  processors and at most four, and on fewer when they do not all get to
  run: the process times its own passes and computes with as many threads
  as are fastest at the moment, down to one. A verification gets 500 ms;
  it is given up when the reading changes, and a pass that would end after
  that is not started. When verifications keep running out of time (the
  machine is busy with something else), or the pass at start-up already
  does not fit, the lane rests a few seconds and tries again: a slow or
  busy machine gets fewer verified conversions, not none for good.
* **It forgets nothing the user taught.** The loop reads the same lattice
  as the connection: the user's dictionary and what they taught are in it,
  a word the user corrected away from is not brought back, and a correction
  of a *verified* conversion is learned as one.
* **Secure input.** Nothing typed in a place marked secure is given to the
  inference process, and neither process logs anything typed.

[Through the engine host](#through-the-engine-host) has the measurements.

## Benchmarks

Both benchmarks run from the CLI and in CI on every pull request. The latency
benchmark also times keystrokes through the engine host if `tsubame-host` has
been built (`cargo build --release` builds both).
The neural lane's benchmarks need the build and the model from
[With the neural lane](#with-the-neural-lane); CI runs them on pushes to
`main`, every night, and on a pull request's branch when it is asked to
([CONTRIBUTING.md](CONTRIBUTING.md)), and fails them at the limits listed in
[`docs/ci.md`](docs/ci.md).

```sh
cargo build --release
target/release/tsubame bench accuracy --data data/ajimee/evaluation_items.json
target/release/tsubame bench latency  --data data/ajimee/evaluation_items.json
```

### Accuracy

[AJIMEE-Bench](https://github.com/azooKey/AJIMEE-Bench) (`JWTD_v2/v1`, 200
items, half of them with left context). An item is correct when the best
candidate is exactly one of the accepted outputs.

| Engine | Top-1 accuracy | Top-10 | Mean CER |
| --- | --- | --- | --- |
| tsubame, dictionary lane only (Mozc OSS dictionary) | **54.0%** (108/200) | 85.5% (171/200) | 6.41% |

Things to keep in mind when reading this number:

* With 200 items the 95% confidence interval is about ±7 points. Small
  differences on this benchmark are noise.
* Figures that other projects report for dictionary-only conversion on this
  benchmark are roughly 45–51%, and around 85% with neural verification. Those
  were not reproduced here and the setups differ (dictionary version, number
  handling, rewriting steps), so treat them as orientation, not a ranking.
* The left context is not used for scoring yet. Three simple ways of using it
  (guessing the class of the word before the cursor) were measured and all
  made the context half of the benchmark slightly worse, so none was kept.
  Accuracy is 51% on the items with context and 57% on those without.
* The top-10 figure is the share of items whose accepted output appears among
  the first ten candidates: the room a reranker of that list would have. The
  neural lane is not limited to the list (see
  [Accuracy with the neural lane](#accuracy-with-the-neural-lane)).
* CI fails if top-1 accuracy drops below 53%.

### Accuracy on the larger evaluation set

AJIMEE-Bench is the number to compare with other input methods; it is too
small to develop against. For that there is a set of 4,068 sentences derived
from the [KNB corpus](https://nlp.ist.i.kyoto-u.ac.jp/kuntt/) (blog articles
with hand-checked readings, BSD-3-Clause), split by author into a dev half for
tuning and a held-out half for confirming:

```sh
target/release/tsubame bench derive --knbc data/knbc/KNBC_v1.0_090925_utf8/corpus1 --output data/eval
target/release/tsubame bench accuracy --data data/eval/knbc-dev.json
```

| Set | Items | Top-1 accuracy (95% interval) | Top-10 | Mean CER |
| --- | --- | --- | --- | --- |
| KNB dev | 2,167 | **46.5%** (44.4–48.6) | 76.3% | 6.27% |
| KNB held-out | 1,901 | **49.9%** (47.6–52.1) | 81.2% | 5.49% |

Same engine and dictionary as above. The report also breaks results down by
length, topic and content, sorts failures into kinds, and compares two runs
item by item (`--dump`, `--baseline`), which is how a one-point change is
told from noise. About a third of the failures are homophones that need the
sentence to decide; more than half differ from what the author wrote only in
spelling (`色々` for `いろいろ`), which no engine can fully match.
[`docs/evaluation.md`](docs/evaluation.md) has the sources that were
considered, the derivation rules, the error analysis and the limits of the
measure. CI fails if dev accuracy drops below 46%.

### Accuracy with the neural lane

The same two sets with `zenz-v3.2-small` verifying every draft, at the default
settings, each sentence converted at once. Numbers are from the
`neural lane (ubuntu-latest)` job of the pull request that introduced the
lane (CPU only; llama.cpp built for `x86-64-v3`); the held-out row is from
the run on `main` after that pull request was merged.

| Set | Dictionary lane | With verification (95% interval) | Fixed / broken | Mean CER |
| --- | --- | --- | --- | --- |
| AJIMEE-Bench (200) | 54.0% | **86.5%** (81.1–90.6) | 67 / 2 | 6.41% → 1.67% |
| KNB dev (2,167) | 46.5% | **57.4%** (55.3–59.4; 52.1–61.0 resampling the authors) | 282 / 46 | 6.27% → 4.57% |
| KNB held-out (1,901) | 49.9% | **61.1%** (58.9–63.3; 58.6–63.8 resampling the authors) | 264 / 50 | 5.49% → 4.10% |

"Fixed / broken" counts sentences that were wrong and became right, and the
reverse, against the dictionary lane on the same items (`--dump`, then
`--baseline`); all three differences are far outside chance (exact sign
test).

```sh
target/release/tsubame bench accuracy --data data/eval/knbc-dev.json --dump before.tsv
target/release/tsubame bench accuracy --data data/eval/knbc-dev.json --neural --baseline before.tsv
```

How to read this:

* **The two sets disagree about the size of the gain, and the smaller one is
  the safer estimate.** AJIMEE-Bench has 200 items (about ±7 points) and its
  sentences come from Wikipedia, which is in the training data of the zenz
  models; a model does better on text like what it has seen. The KNB set is
  blog text written for a corpus.
* **The gain holds on text that was not used for tuning.** The settings,
  among them the margin below which the model's objections are ignored, were
  chosen on the dev half of the KNB set. The held-out half was not run or
  looked at during development; CI runs it on `main` only. Its first run with
  verification gained 11.3 points (264 sentences fixed, 50 broken), against
  10.9 points on dev (282 fixed, 46 broken).
* **Most of what is left on the KNB set is spelling, not word choice.** By the
  benchmark's mechanical classification, failures where the output is another
  word or another segmentation fell from 449 to 197. Failures that differ
  from what the author wrote only in spelling (kana or kanji for the same
  word, digits, katakana) went from 672 to 695: verification fixed 125
  sentences of this kind and broke 32 into it, and the count still rose
  because a sentence whose wrong word was fixed often still differs in
  spelling. The model has spelling habits of its own (it
  tends towards `時`, `綺麗`, `全て` where these authors wrote kana), so it
  moves the output towards a consistent style rather than towards each
  author's. Exact match against one reference cannot go much higher than
  this without knowing the writer.
* **The dictionary is not the limit.** Replacing the model by a stand-in that
  always prefers a reference answer (`--oracle`) reaches 99.0% on AJIMEE-Bench
  and 98.9% on KNB dev: for all but 2 and 23 sentences, the reference is a
  path through the lattice. Milestone 1 guessed from its top-10 accuracy
  (85.5%) that dictionary coverage would cap the result; that was a limit of
  ranking, not of coverage. Of the 924 KNB sentences still wrong, 25 have no
  path, and 825 are ones where the model itself would not write the
  reference, and 74 are ones where it would but the loop kept a draft it
  objected to by less than the margin. (Since the core's prefix search
  writes the numbers a reading spells, the stand-in reaches 99.1% on KNB
  dev, 19 sentences without a path, in the CI run of the pull request that
  added [special conversions](docs/special-conversions.md).)
* **Near-ties are left alone** (see [The neural lane](#the-neural-lane)). With
  every disagreement acted on, as in Zenzai, KNB dev was 56.0% with 328 fixed
  and 121 broken in an earlier CI run of the same pull request: the same
  accuracy within noise, but two and a half times as many drafts that were
  right and became wrong.
* Admitting words the dictionary lacks was used in 16 of the 2,167 KNB results
  and 7 of the 200 AJIMEE-Bench ones (numerals, mostly). Numerals no longer
  need it (see [The neural lane](#the-neural-lane)): in the CI run of the pull
  request that moved them into the core's search it was used in 5 and 1, with
  the same 173 of 200 on AJIMEE-Bench and 1,244 against 1,243 of 2,167 on KNB
  dev (the two runs were on different processors, and one sentence is within
  what that alone changes).
* CI fails if accuracy with verification drops below 78% on AJIMEE-Bench or
  53% on KNB dev (in the runs that measure the lane: on `main`, every night
  and on demand; [`docs/ci.md`](docs/ci.md) has every limit).

### Learning from commits

There is no log of anyone's typing to test learning with. The larger
evaluation set names the author of every sentence and keeps each author's
sentences in the order they were written, which is enough to play a user:
convert the author's next sentence, score it, then commit the author's own
text for it as a user who corrects the converter would, and go on. Every
sentence is scored before it is committed, and the run without learning
scores the same items, so the two are compared sentence by sentence.

```sh
target/release/tsubame bench learning --data data/eval/knbc-dev.json
```

Dev set, 2,167 sentences by 39 authors, dictionary lane only (the held-out
half was not used for any of this):

| | Top-1 | Fixed | Broken | Net |
| --- | --- | --- | --- | --- |
| No learning | 46.5% (1007) | | | |
| Learning | 49.8% (1080) | 107 | 34 | **+3.4 points** |
| Learning, and the class of the last committed word as context (what the host does) | 49.6% (1075) | 107 | 39 | +3.1 points |

| Sentences the author had committed before | Sentences | Authors | No learning | With learning | Net |
| --- | --- | --- | --- | --- | --- |
| 0–9 | 388 | 39 | 44.8% | 46.4% | +1.5 points |
| 10–49 | 1,021 | 38 | 43.7% | 46.7% | +3.0 points |
| 50–199 | 398 | 7 | 49.0% | 53.8% | +4.8 points |
| 200 and more | 360 | 1 | 53.3% | 56.7% | +3.3 points |

How to read it:

* Learning recovers about 9% of the dictionary lane's failures here, and
  the gain is still growing where the data ends: only seven authors have
  more than 50 sentences and one has more than 200, so the last row is one
  person.
* It can only repeat a correction the user has made before. Most mistakes
  in histories this short are first occurrences.
* The authors wrote these sentences without tsubame. A reference text is a
  cleaner teacher than a person picking from a candidate list.
* Pooling all 39 authors into one "user" gains only 1.0 point (174 fixed,
  153 broken): people spell differently, which is why this is learned per
  user and not shipped pre-trained.
* Remembering the word class of the last committed word, which milestone 1
  left as the right way to use left context, is neutral: 21 sentences fixed
  and 21 broken when sentences are committed in two halves
  (`tsubame bench context`), −0.1 points in the table above. It no longer
  hurts, as guessing the class from text did; it does not help either.
* CI fails if the gain drops below 2.5 points.

What is remembered is a cost change per (reading, spelling) pair, with no
neighbouring context, which is what makes a preference carry over to new
sentences and also what makes two legitimate spellings of one reading
overwrite each other. [`docs/learning.md`](docs/learning.md) has the
model, the alternatives that were measured and dropped, and its limits.

### Reverse lookup (reconversion)

Reconversion needs the reading of text that is already written. `tsubame
bench reverse` reads the text of every item of the dev set back and
compares the result with the reading its author typed. On the KNB corpus
dev set, in CI (an `AMD EPYC 7763` runner), **85.3%** of the readings are
exactly right (1,848 of 2,167), with 0.99% of their characters wrong. A
whole reconversion took 154 µs at p50 and 461 µs at p95. CI fails the job
below 82%. The held-out set is not used for this.
[`docs/reconversion.md`](docs/reconversion.md) has the details.

### Latency

Measured by `tsubame bench latency` on the 200 AJIMEE-Bench readings (5 to 117
kana, median 22). "One keystroke" is a romaji key going through the composer
and an incremental conversion, which is what a frontend does while the user
types; "full conversion" converts a reading with nothing cached.

From the CI run of the pull request that introduced the benchmark, on a
standard GitHub-hosted Linux runner (a shared virtual machine; the benchmark
reported `INTEL(R) XEON(R) PLATINUM 8573C | 4 logical cores | linux x86_64 |
avx512`). Shared runners are noisy, so read these as orders of magnitude; the
`accuracy + latency benchmarks` job of any CI run has current numbers.

| Call | Reading | p50 | p95 | p99 |
| --- | --- | --- | --- | --- |
| Full conversion, best candidate | 1–10 kana | 13.3 µs | 20.9 µs | 23.3 µs |
| | 11–20 kana | 25.6 µs | 35.5 µs | 42.0 µs |
| | 21–30 kana | 44.0 µs | 55.6 µs | 67.1 µs |
| | 31–60 kana | 73.1 µs | 111.0 µs | 121.0 µs |
| | 61+ kana | 130.9 µs | 210.5 µs | 229.1 µs |
| One keystroke (incremental) | 1–10 kana so far | 1.4 µs | 3.5 µs | 4.6 µs |
| | 11–20 kana so far | 2.2 µs | 4.2 µs | 5.2 µs |
| | 21–30 kana so far | 2.7 µs | 4.9 µs | 6.4 µs |
| | 31–60 kana so far | 3.8 µs | 6.2 µs | 7.4 µs |
| | 61+ kana so far | 5.6 µs | 8.3 µs | 10.5 µs |
| 10 candidates, reading already typed | all lengths | 35.7 µs | 117.7 µs | 198.6 µs |
| Re-search under a prefix constraint | all lengths | 24.4 µs | 88.5 µs | 122.7 µs |

| Cold start | |
| --- | --- |
| Open the dictionary (map + header check) | 8.5 µs |
| First conversion in the process | 191.8 µs |
| Process launch to first result (p50 of 20 launches) | 0.78 ms |

For readings of up to 30 kana the p95 was 51.7 µs for a full conversion and
4.2 µs for a keystroke.

The goal for the sync lane is a p95 well under 2 ms for readings of up to
about 30 kana on a modern laptop. The benchmark prints the machine it ran on
and whether the goal was met there; run it on your own hardware rather than
trusting a table.

Cold start is measured with the dictionary file already in the operating
system's page cache. The first launch after a reboot also pays for reading the
touched pages from disk, which this benchmark cannot measure without
privileges.

### Latency with the user's data

`bench latency` repeats the two measurements above with a session that has
the user's data, and times commits, which is where learning happens. The
user data is made to be in the way, not to be typical: a user dictionary of
9,870 entries, 1,107 of them three-kana pieces of the benchmark's own
readings (a real user dictionary mostly holds readings that rarely come up),
and 367 learned reading-spelling pairs, from committing the second candidate
of every reading once.

From the first CI run of the pull request that added the user's data (the
benchmark reported `AMD EPYC 7763 64-Core Processor | 4 logical cores | linux
x86_64 | avx2`; a slower runner than the one in the table above). All three
columns are from that one run, so they can be compared with each other. p95
for readings of up to 30 kana:

| | No user data | Empty user data (a new user) | The user data above |
| --- | --- | --- | --- |
| Full conversion | 68.1 µs | 64.6 µs | **76.1 µs** |
| One keystroke | 5.5 µs | 5.5 µs | **6.4 µs** |

So a large user dictionary and learned preferences on every reading cost
about 12% of a full conversion and 16% of a keystroke here, and an empty
store costs nothing that this benchmark can see (64.6 against 68.1 is the
noise of one run). By length, with the user data above (p50 / p95 / p99; the
same run without user data in brackets):

| Call | Reading | p50 | p95 | p99 |
| --- | --- | --- | --- | --- |
| Full conversion, best candidate | 1–10 kana | 20.1 µs (16.9) | 31.3 µs (27.2) | 38.9 µs (29.5) |
| | 11–20 kana | 39.0 µs (33.2) | 54.2 µs (46.9) | 63.9 µs (55.2) |
| | 21–30 kana | 66.3 µs (58.1) | 84.3 µs (75.1) | 93.6 µs (89.3) |
| | 31–60 kana | 108.7 µs (96.0) | 161.5 µs (142.6) | 174.9 µs (156.6) |
| | 61+ kana | 192.7 µs (168.7) | 303.3 µs (270.3) | 333.8 µs (289.6) |
| One keystroke (incremental) | 1–10 kana so far | 2.0 µs (1.7) | 5.7 µs (4.7) | 7.7 µs (6.3) |
| | 11–20 kana so far | 3.1 µs (2.7) | 6.4 µs (5.5) | 8.2 µs (6.9) |
| | 21–30 kana so far | 3.8 µs (3.3) | 7.4 µs (6.4) | 10.6 µs (8.5) |
| | 31–60 kana so far | 5.0 µs (4.6) | 8.9 µs (7.9) | 11.5 µs (9.9) |
| | 61+ kana so far | 7.2 µs (6.7) | 11.3 µs (10.4) | 14.9 µs (13.7) |

A commit is not a keystroke, but it is on the typing path. It searches once
more for the committed text, and when that was not the first candidate it
adjusts weights and searches again, a few times at most. It never touches
the disk; the host's saving thread does that.

| Commit of a whole reading | p50 | p95 | p99 | max |
| --- | --- | --- | --- | --- |
| The first candidate (nothing to learn) | 40.9 µs | 139.9 µs | 190.9 µs | 237.0 µs |
| Another candidate (the session learns) | 95.1 µs | 408.9 µs | 1.15 ms | 2.18 ms |

**Before and after, without user data.** The fair comparison is the same
benchmark on the code before this change, on the same machine, and CI does
not offer that: every run gets another virtual machine. The nearest thing is
the run on `main` that started within seconds of the one above and reported
the same processor model. It ran the code before the change and measured
60.0 µs and 4.9 µs at p95, against the 68.1 µs and 5.5 µs above: the code
after the change was 13% and 12% slower there. The measurements this change
does not touch agreed between the two runs to within about 5%, some faster
and some slower (ten candidates for a typed reading, opening the dictionary,
process launch, the host's round trips). So either part of the difference
is the change itself (the lattice and the search now look for the user's
words and for learned adjustments even when there are none), or the two
virtual machines differed in what these two measurements depend on most,
which is walking a 56 MiB dictionary in memory. Alternating the two builds
on one development machine did not show a difference (it was within that
machine's noise of about 3%; an AI ran this, on an old processor that is
not representative). It is recorded here as an open question, not as a
result.

### Latency of a candidate list with special conversions

The stage that adds number forms, dates, symbols and the rest
([`docs/special-conversions.md`](docs/special-conversions.md)) runs only
when a list of candidates is asked for, which is when the user presses
Space, not while typing. The best candidate and the keystroke path do not go
through it: in the CI run of the pull request that added it they measured
52.4 µs and 4.5 µs at p95 for readings of up to 30 kana (the benchmark
reported `INTEL(R) XEON(R) PLATINUM 8573C | 4 logical cores | linux x86_64 |
avx512`), against 52.8 µs and 4.7 µs in the run on `main` just before it, on
another processor model (`AMD EPYC 9V74`), so the two agree only as far as
two different machines can.

What the stage itself costs is measured within one run: `bench latency`
asks for the same ten candidates with the stage and without it, turn by
turn. From that run, for the 200 AJIMEE-Bench readings (sentences, to which
the stage adds nothing: this is its cost when it has nothing to say):

| 10 candidates, reading already typed | p50 | p95 | p99 |
| --- | --- | --- | --- |
| The search alone | 37.0 µs | 117.3 µs | 201.5 µs |
| With the stage | 42.3 µs | 120.8 µs | 161.8 µs |

And for twenty readings that the stage does add to (`100えん`, `きょう`,
`やじるし`, `ねこ`, `2026ねん12がつ10にち`, a calculation, ...):

| | p50 | p95 | p99 |
| --- | --- | --- | --- |
| 10 candidates, the search alone | 12.9 µs | 233.4 µs | 257.1 µs |
| 10 candidates, with the stage | 29.4 µs | 254.5 µs | 289.1 µs |
| Commit of a candidate the stage added | 17.8 µs | 203.6 µs | 217.7 µs |

The p95 of these twenty is set by the readings with typed digits and
punctuation, for which the search alone enumerates many paths; the stage
adds about 5 µs to a list at the median when it has nothing to add and
about 17 µs when it does. This is one run on a shared runner; the
`accuracy + latency benchmarks` job of any CI run has current numbers.

**With postal codes in the dictionary.** The run above used a dictionary
without the table of postal codes, which went into the default dictionary
later in the same pull request (59.2 MiB instead of 56.6 MiB). The table is
read only for a reading that has the shape of a postal code, and accuracy
with it is what it was without it: the same first candidate and the same
number of readings with an accepted output among the first ten, on both
sets. The CI run with it landed on a slower processor model (`AMD EPYC 7763
64-Core Processor | 4 logical cores | linux x86_64 | avx2`), where the best
candidate and a keystroke measured 75.7 µs and 6.4 µs at p95, so it cannot
be compared with the run above. Within that run the stage cost what it cost
before: 5.9 µs at the median for a list it adds nothing to (44.9 → 50.8 µs),
and 17.9 µs for the twenty readings it adds to (15.1 → 33.0 µs), one of
which is a postal code. Alternating a build of `main` and this one on one
development machine, an AI model saw no difference in the best candidate or
the keystroke beyond that machine's noise. What a larger file does cost is
at start: the engine host verifies the whole dictionary before it is ready,
and the postal table is part of what it reads.

### Latency through the engine host

`bench latency` ends by starting a real `tsubame-host` process, connecting to
it the way a frontend does, and typing the same readings through it. One
keystroke is then a request and a reply across the process boundary, with the
composer and the incremental conversion running in the host.
`tsubame bench ipc` runs only this part.

From a CI run of the pull request that introduced the host, on a standard
GitHub-hosted Linux runner with the full Mozc dictionary (the benchmark
reported `AMD EPYC 9V45 96-Core Processor | 4 logical cores | linux x86_64 |
avx512`; the caveats about shared runners above apply, and the processor
differs from run to run):

| Call (Unix domain socket) | Reading | p50 | p95 | p99 |
| --- | --- | --- | --- | --- |
| Empty round trip (a request answered without converting) | | 23.8 µs | 25.6 µs | 34.4 µs |
| One keystroke through the host | 1–10 kana so far | 24.8 µs | 35.3 µs | 40.2 µs |
| | 11–20 kana so far | 28.3 µs | 36.1 µs | 41.0 µs |
| | 21–30 kana so far | 30.3 µs | 37.2 µs | 42.4 µs |
| | 31–60 kana so far | 32.9 µs | 38.9 µs | 45.4 µs |
| | 61+ kana so far | 35.6 µs | 41.4 µs | 47.9 µs |
| | all lengths | 29.2 µs | 37.8 µs | 43.1 µs |
| The same keystrokes in-process, same run | all lengths | 2.0 µs | 5.1 µs | 18.3 µs |
| 10 candidates through the host, reading already typed | all lengths | 57.7 µs | 124.0 µs | 194.2 µs |

| Host start | |
| --- | --- |
| Launch until the host accepts connections | 1.71 ms |
| Launch until ready (56 MiB dictionary opened and fully verified) | 75.6 ms |
| Connect and handshake (p50 of 50) | 65.2 µs |

For readings of up to 30 kana the p95 of a keystroke through the host was
36.1 µs. The process boundary costs about 27 µs per keystroke here, nearly
all of it the round trip itself (compare the empty round trip). That is more
than ten times the conversion it carries, and about fifty times below the
2 ms goal.

A phrase's candidate list comes in pages of up to 64 (protocol version 8).
`tsubame bench ipc` also times the pages of the four longest lists (こう,
しょう, かん, き; こう's runs to 505 candidates). From the CI run of the pull
request that brought paging (benchmark line `AMD EPYC 9V74 80-Core Processor
| 4 logical cores`, 4,080 calls of each kind), at p50 / p95 / p99: the
whole list as one reply of 64, as before, 341.6 µs / 959.8 µs / 1.26 ms;
the first page 329.6 µs / 950.8 µs / 1.24 ms; the second page, which makes
the rest of the list once, 1.15 / 2.19 / 2.75 ms; every later page 32.1 /
48.9 / 176.0 µs, as the host keeps the list it made. The first page costs
what the one reply cost, and a user waits for the second only after moving
past the 64th candidate.

The transport differs by operating system, so CI also measures it on macOS
(nightly, see [below](#dependencies-and-supply-chain)) and Windows runners.
Those jobs use the 13-entry fixture dictionary, which
makes the conversion negligible: the numbers are the cost of the IPC.

| Runner (same CI run) | Transport | Empty round trip, p50 / p95 / p99 | One keystroke through the host, p50 / p95 / p99 | Connect and handshake, p50 |
| --- | --- | --- | --- | --- |
| macOS (`Apple M1 (Virtual)`, 3 logical cores) | Unix domain socket | 17.4 / 37.0 / 60.0 µs | 20.5 / 44.4 / 69.0 µs | 77.1 µs |
| Windows (`AMD64 Family 25 Model 17`, 4 logical cores) | named pipe | 28.1 / 35.9 / 48.6 µs | 34.6 / 43.0 / 53.1 µs | 209.0 µs |

The host listens before it is ready because it verifies the whole dictionary
before it converts anything. A frontend that connects in between is told that
the engine is warming up; the Windows text service keeps the keys typed
meanwhile in the composition as typed and turns them into kana once the host
can convert ([docs/windows-frontend.md](docs/windows-frontend.md)).

### Host start-up

The engine host converts nothing until it has verified the whole dictionary:
the checksum of every byte, the reading trie, every entry, the tables
(metadata, symbols and emoji by reading, postal codes) and the index of
reverse lookup. The parts do not depend on each other, so the host runs them
at the same time on three threads (the checksum; the trie, the entries and
the tables; the reverse index) and converts once every one has passed. The
checksum, FNV-1a over the 62.7 MiB file, is a chain of multiplications that
one core runs in order, so it alone is what the start waits for. A faster
checksum would need a new dictionary format; that was not done. The index
that suggestions search by beginning of reading
([suggestions.md](docs/suggestions.md)) is built in the second lane, once
the trie, the entries and the tables have passed (it walks the trie), so it
is ready before the checksum is; the host's log gives its time as
`prediction index`, beside the parts.

From the CI runs of the pull request that made the change (`tsubame bench
ipc --starts 5`; the parts are the host's own account, from its log):

| | Linux (`INTEL(R) XEON(R) PLATINUM 8573C`, 4 logical cores) | Windows, the installed host (`AMD64 Family 25 Model 1`, 4 logical cores) |
| --- | --- | --- |
| The parts one after the other (`dict info --verify`) | 148.6 ms: checksum 89.0, reverse index 26.2, entries 23.9, trie 7.3, tables 2.2 | 166.1 ms: checksum 107.6, reverse index 29.3, entries 20.6, trie 6.0, tables 2.5 |
| Launch until the host accepts connections | 1.4 to 3.6 ms | 7.1 to 9.3 ms |
| Launch until it converts (five starts) | 90.9 to 92.8 ms | 100.0 to 104.4 ms |
| of which verifying, the parts at the same time | 89.2 to 90.9 ms | 91.4 to 95.2 ms |
| warm-up conversion; loading user data (empty) | 0.2 ms; 0.1 to 0.2 ms | 0.2 to 0.3 ms; 0.8 to 0.9 ms |
| Reference: one pass of FNV-1a over 64 MiB in the benchmark's process (on one thread, as then) | 90.4 ms | 83.8 ms |
| Start divided by the reference; the CI limit | 1.01 to 1.03; 1.3 | 1.19 to 1.25; 1.5 |

Before the change the host ran the parts one after the other, so it
converted after about their sum: 118 to 151 ms on the Linux runners in the
last runs before it (see [the neural lane](#through-the-engine-host)), and
182 to 199 ms in the Windows job's start-up with the neural lane on
(`AMD64 Family 25 Model 17`), where this pull request's run measured 102.0
and 103.6 ms (`AMD64 Family 25 Model 1`). Those are other runs on other
processors; the first row of the table against the third is the comparison
on one machine.

**The limit.** CI fails if the fastest of five starts, from launch until the
host converts, takes longer than a multiple of a fixed piece of work timed
in the same process just before each start: one pass of FNV-1a over 64 MiB
in memory on each of three threads at once, as many as the host verifies on.
That work is the kind the start waits for, but its size does not grow with
the dictionary, so a larger dictionary, or more work in front of the first
conversion, raises the ratio on a slow runner as on a fast one; and it runs
on as many threads as the start, so other programs that take processors away
slow both. The limits are a fifth to a quarter above the highest the runners
measured; the host before the change would have been at about 1.7 (Linux)
and 2.1 (Windows). Both checks run on every pull request, in a few seconds
each. Until December 2026 the reference ran on one thread, and the Windows
check failed now and then on changes that did not touch the host: Windows
Update, busy on about two of the runner's four logical processors, slowed
the start by a third and the one-thread reference by a few percent.
[docs/ci.md](docs/ci.md#the-hosts-start-up) has the runs the limits were set
from, those slow runs, how often each way of judging tripped, and what the
checks cannot see.

The user's data is loaded before the first conversion too. CI starts the
host with none, so how long a large user dictionary or a full learning file
takes there is not measured.

### Time to a verified result
### Time to a verified result

What the user feels is the time from a key to the moment the verified
conversion for that key is available. `tsubame bench typing --neural` types
sentences key by key in romaji, as a frontend would, and verifies after every
key that produces new kana.

The benchmark types 60 AJIMEE-Bench sentences: 2,968 keys, 1,682
verifications. CI ran it three times on the same code: twice in the pull
request that introduced the lane and once on `main` after the merge. Each run
got a shared virtual machine with four logical cores and no GPU, but not the
same processor, and the times differ accordingly:

| CI run | Processor the benchmark reported | p50 | p95 | max | Within 50 ms |
| --- | --- | --- | --- | --- | --- |
| Pull request, first | `AMD EPYC 9V45 96-Core Processor` | **21.6 ms** | **43.7 ms** | 94.9 ms | 98.3% |
| Pull request, second | `AMD EPYC 9V74 80-Core Processor` | **30.1 ms** | **60.0 ms** | 129.2 ms | 85.4% |
| `main` after the merge | `INTEL(R) XEON(R) PLATINUM 8573C` | **35.1 ms** | **71.4 ms** | 155.5 ms | 80.6% |

Accuracy, forward passes and tokens were identical in the three runs (1.38
passes per key). So on four cores of a server CPU the median is somewhere
between twenty and thirty-five milliseconds, and whether 50 ms is met for
almost every key or for four in five depends on the machine.

The remaining tables in this section are from the first run, the fastest of
the three. By the length of the text typed so far:

| Kana typed so far | Keys | p50 | p95 | max |
| --- | --- | --- | --- | --- |
| 1–10 | 556 | 13.8 ms | 22.3 ms | 35.5 ms |
| 11–20 | 432 | 19.3 ms | 28.3 ms | 60.1 ms |
| 21–30 | 283 | 23.1 ms | 33.8 ms | 57.9 ms |
| 31–60 | 362 | 36.4 ms | 48.2 ms | 94.9 ms |
| 61+ | 49 | 44.9 ms | 59.8 ms | 64.2 ms |
| all | 1,682 | **21.6 ms** | **43.7 ms** | 94.9 ms |

| Key-value cache (first 15 sentences) | p50 | p95 | Tokens evaluated per key |
| --- | --- | --- | --- |
| Reused | 23.7 ms | 46.0 ms | 24.8 |
| Not reused | 54.7 ms | 165.3 ms | 97.5 |

Reuse cuts the tokens evaluated per key by 75% and the median time by 57%.
In the slowest run the same rows were 38.8 ms / 76.5 ms and 94.4 ms /
285.3 ms: the saving is about the same share, the times are not.
It does not get a keystroke down to "a few tokens": in the prompt of the zenz
models the reading comes before the conversion, so a new key changes the
reading and the conversion after it has to be read again. What survives is
the left context, the reading typed so far, and everything within one
verification.

| Keystroke path, one key every 120 ms | p50 | p95 | p99 |
| --- | --- | --- | --- |
| Lane idle | 31.4 µs | 53.3 µs | 65.7 µs |
| Lane verifying on its own thread | 34.1 µs | 59.7 µs | 90.3 µs |

The keystroke path here is the composer, the dictionary conversion and
handing the request to the lane. It never waits for the model: with the lane
busy on all four cores it stays in the tens of microseconds. At that typing
speed all 373 verified results arrived while they were still current. This
part did not vary: the slowest run measured 31.1 µs and 35.6 µs at the
median, and also delivered all 373 results in time.

Converting a whole sentence at once instead of key by key took a median of
45.7 ms (p95 148.9 ms) on AJIMEE-Bench and 66.5 ms (p95 165.5 ms) on KNB dev;
in the slowest run, 77.6 ms (p95 231.1 ms) and 114.6 ms (p95 283.9 ms).
The slowest KNB dev sentence took 2.8 s in the first run and 4.4 s in the
slowest: time grows with the length of the text
times the number of passes, and the limit is on passes. A frontend that
converts long text at once should set the time budget.

The other systems get only a smoke run in CI: two short sentences (21
verified keys) on the tiny test dictionary. In the first run the median time
per key was 11.8 ms on the macOS runner (`Apple M1 (Virtual) | 3 logical
cores`, CPU with NEON and Accelerate), 26.7 ms on the Windows runner (4
cores, AVX2) and 12.8 ms on the Linux runner. No GPU backend was measured
anywhere.

These are shared runners without a GPU: orders of magnitude, not promises.
The benchmark prints the machine, the CPU features and the llama.cpp backend
it ran on, so that results from elsewhere can be compared:

```sh
target/release/tsubame bench typing --data data/ajimee/evaluation_items.json \
    --neural --items 60 --cache-items 15 --paced-items 10
```

### What the typist sees

A second lane means text on screen can change after it was shown. How much
of that a typist sees depends on the display policy
([`docs/live-conversion.md`](docs/live-conversion.md)), and `tsubame bench
typing` measures it: the sentences are typed on a virtual clock, the policy
decides what is on screen after every key, every result and every timer, and
the displays are compared. The model's answers are the real ones; how long
they take is a parameter (here fitted to a four-core CI runner), so the
counts do not depend on the speed of the machine that ran them. The typing
is simulated: nobody has typed with this yet.

60 AJIMEE-Bench sentences, one key every 120 ms, as printed by the "Live
conversion study" workflow on a CI runner. A *rewrite* is a display in
which text that was already shown converted is replaced by other text; kana
turning into its conversion for the first time is not one.

| Display policy | Rewrites per 100 kana | of which starting 10+ characters back | Mean reach (characters) | Median time until a character is shown converted | Wrong text on screen (share of time) | Sentences right at the end |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `raw`: both lanes as they come | 96.7 | 41.89 | 11.5 | 0 ms | 7.1% | 49 |
| `held`: drafts kept to the verified words | 49.1 | 0.23 | 1.7 | 0 ms | 6.0% | 49 |
| `eager`: everything at once, corrected afterwards | 43.7 | 0.11 | 1.6 | 0 ms | 5.9% | 50 |
| **`steady`** (default): a word converts when the next is begun, as the model read it | 5.6 | 0.11 | 3.5 | 377 ms | 3.9% | 50 |
| `calm`: two words behind the cursor | 1.7 | 0.11 | 4.2 | 720 ms | 2.3% | 50 |

Shown as they come, the two lanes fight: every key brings back the
dictionary's wrong homophone and the verification corrects it again, eleven
characters behind the cursor on average. Holding the drafts to what was
already verified confines the changes to the last word or two. Most of what
is left is the word at the cursor being converted before it is finished; the
default policy leaves that word in kana until the next one is begun and
shows it as the model read it. `calm` waits one word longer. The policies
end with the same text, give or take a sentence (49 or 50 of 60 right; the
dictionary lane alone: 30).

With a model twice as expensive nothing changes (5.8). At four
and ten times, where the model no longer answers within the 150 ms a word
waits for it, the default shows the dictionary's draft and corrects it
later (8.7 and 10.1 rewrites per 100 kana). Without a
model the same rules give 5.8 against 28.9 for
converting everything at once.
The document has the tables by model speed and typing pace, what each
setting does, what the simulation cannot show, and what is still open (above
all: what Enter should do while the last word is still kana).

```sh
# Dictionary lane only; add --neural for the model, --policy to choose.
target/release/tsubame bench typing --data data/ajimee/evaluation_items.json --items 60
```

### Through the engine host

Everything above this section about the neural lane was measured with the
model in the benchmark's own process. A frontend gets it through the engine
host, and the host gets it from the inference process, so the same things
are measured again across both boundaries: the benchmark starts
`tsubame-host`, which starts `tsubame-infer`, and types as a frontend does.

```sh
target/release/tsubame bench typing   --data data/ajimee/evaluation_items.json --through-host
target/release/tsubame bench accuracy --data data/eval/knbc-dev.json --through-host
target/release/tsubame bench learning --data data/eval/knbc-dev.json --through-host
```

The numbers are from the `neural lane through the engine host` job of the
pull request that put the lane into the host: five runs, on shared runners
with four logical cores and no GPU that reported an `AMD EPYC 7763` (twice)
and an `Intel Xeon 6975P-C` (three times); llama.cpp built for
`x86-64-v3`; host defaults (two inference threads, 500 ms per
verification). The first run was cancelled by a newer push after its typing
part, so three busy threads, four inference threads, accuracy and learning
are from four runs or fewer, as said where it matters. Five runs on two
processors are a range, not a distribution.

**Start-up** (three starts per run). The host accepts connections after
1.0 to 3.7 ms and converted with the dictionary after 88 to 124 ms in those
runs, as before the lane; it does not wait for the model. Most of that time
was reading the whole dictionary to verify it (since then the parts of that
check run at the same time, see [Host start-up](#host-start-up)), and the
dictionary has grown
since, from 56.4 to 62.5 MiB (the index for reverse lookup, symbols and
emoji by reading, postal codes): in the run on `main` after those were
merged the host converted after 118 to 121 ms on an `Intel Xeon 6975P-C`
(four starts), and after 139 to 151 ms on an `AMD EPYC 7763` in the last run
of the pull request merged there, which had the same files. Suggestions
while typing need an index of the search by beginning of reading, two bytes
per node of the dictionary's trie (about 3.5 MB), which the host builds
before it says it is ready, beside the checksum (see
[Host start-up](#host-start-up)); `tsubame bench latency` prints how long it
takes ([suggestions.md](docs/suggestions.md#speed-does-it-slow-a-key-press)).
Conversions are also verified after
463 to 646 ms: 264 to 407 ms of that is the SHA-256 of the 74 MB file, 7 to
15 ms loading it, 87 to 103 ms one pass over a long sentence, which the
inference process runs to tell the host how fast the machine is. (Since
TSU-32 it runs that sentence on each thread count it may use, to start on
the fastest: the model is ready about 0.2 s later, 784 to 814 ms after the
start on Linux and 917 to 1160 ms on Windows, against 606 to 628 and 704 to
978 ms before on the same runners.) The hash
is computed on every start and was left that way: it is off the path of any
key, and a cache of "this file was fine" would be one more thing to get
wrong. On the macOS runner (`Apple M1 (Virtual)`, three cores; three runs)
the model was ready after 0.95 to 1.3 s (hash 455 to 630 ms), on the
Windows runners after 0.5 to 0.7 s.

**Memory.** Engine host 66.2 to 67.5 MiB resident with the full dictionary
mapped, in the run on `main` named under start-up (60 to 61 MiB in the five
runs, with the smaller dictionary, and the same before the lane): it grows
by what the dictionary grows, and by the index for suggestions (about
3.5 MB) and the input history (at most 10,000 entries). Inference
process 108 to 109 MiB when ready,
114 MiB at most (168 MiB on macOS, 100 MiB on Windows).

**Key to verified result**, 60 AJIMEE-Bench sentences typed key by key,
each key waiting for its update (1,814 verifications):

| | p50 | p95 | max |
| --- | --- | --- | --- |
| `AMD EPYC 7763`, two runs | 38.1 to 38.9 ms | 73.3 ms | 125 to 130 ms |
| `Intel Xeon 6975P-C`, three runs | 31.4 to 33.3 ms | 61.7 to 64.0 ms | 105 to 125 ms |
| 1 inference thread (20 sentences; five runs) | 62.9 to 72.9 ms | 118 to 143 ms | 162 to 194 ms |
| 4 inference threads (20 sentences; four runs) | 31.5 to 38.1 ms | 64.8 to 81.0 ms | 86 to 191 ms |

These are in the range of the in-process numbers
([Time to a verified result](#time-to-a-verified-result): p50 21.6 to
35.1 ms on three other processors), and that is all that can be said: the
cost of the two process boundaries was not isolated on one machine. A round
trip through one of them costs tens of microseconds
([Latency through the engine host](#latency-through-the-engine-host)).
Four threads are no faster than two on four cores. From the Windows package
as installed (five runs on other `AMD EPYC` processors, ten sentences): p50
42.0 to 52.5 ms, p95 79.3 to 98.9 ms.

**The keystroke path while the model works.** One key through the host and
its best candidate back, on a connection that gets updates, against the
same keys on one that does not:

| | p50 | p95 | p99 | max |
| --- | --- | --- | --- | --- |
| lane idle | 34.5 to 50.8 µs | 47.4 to 67.2 µs | 55.9 to 81.6 µs | 89 to 699 µs |
| lane verifying | 68.2 to 81.0 µs | 162 to 177 µs | 202 to 228 µs | 280 to 597 µs |

A key costs 30 to 40 µs more while the lane is busy (the request for the
verification is handed over, and two more threads are awake), and never
waits for the model.

**When the processor is wanted elsewhere.** Sentences typed at one key
every 120 ms, with busy threads of ordinary priority beside the lane, on
runners with four logical cores. The busy threads count the work they get
done, so the benchmark also shows what the lane takes from them: their work
while a connection with the lane is typed on, as a share of their work
while the same keys go to a connection without it (100%: nothing). The
figures are from the runs of TSU-32 (`-f measure=contention`,
[docs/ci.md](docs/ci.md#the-lane-beside-busy-threads)): before is `main`
as it was (twelve runs per system), after is this version (eight). In
four of the jobs both versions ran alternately on one runner, and the
differences hold within each of them. Linux ran on `AMD EPYC 7763`,
`9V45` and `9V74` and `Intel Xeon 6975P-C`, Windows on four kinds of `AMD`
and `Intel` processor. Each cell is before; after.

| Busy threads | Linux: keys verified before the next key | Linux: busy threads' work | Windows: keys verified before the next key | Windows: busy threads' work |
| --- | --- | --- | --- | --- |
| 0 | 100%; 99.7 to 100% | | 100%; 99.7 to 100% | |
| 2 | 93.9 to 100%; 99.0 to 100% | 99.4 to 99.7%; 98.9 to 99.8% | 54.2 to 100%; 80.3 to 96.9% | 81.5 to 99.0%; 93.4 to 99.4% |
| 3 | 4.7 to 11.5%; **78.3 to 98.0%** | 96.1 to 97.6%; 99.3 to 99.9% | 44.7 to 94.2%; 60.0 to 85.4% | 80.0 to 92.1%; 92.8 to 98.1% |
| 4 | 0 to 0.7%, the lane resting at the end of 11 of 12 runs; 3.4 to 13.6%, resting in none | 93.6 to 97.9%; 95.3 to 97.1% | 14.2 to 56.9%; 46.1 to 75.6% | 71.9 to 84.7%; 85.3 to 92.2% |

Before, the lane gave way as a cliff, and not because of its priority
alone. llama.cpp splits every step of a pass between its threads, and
after each step every thread waits, spinning, for the others (several
hundred steps per pass). When there were more busy threads than free
cores, one of the two inference threads got little time, the other spun
waiting for it, and a pass took several times as long as on one thread;
every pass that the next key stopped also threw away what the model had
cached, so the next one started from the beginning. Now the inference
process times its own passes and computes with as many threads as are
fast at the moment, down to one
([`threads.rs`](crates/tsubame-infer/src/threads.rs)); a stopped pass keeps
what was cached before it; a verification starts no pass that is expected
to end after its time; and the rests after time-outs last seconds. The
busy threads get more done beside the lane than before, not less.

With every core busy, Linux still verifies few keys in time: the inference
thread runs at nice 10 and gets about a tenth of a core, and a pass then
takes longer than the 120 ms between keys. The results come when the
typist pauses. Windows verifies more, probably because a thread there gets
a short boost in priority when it wakes up, which nobody has checked. Doing better on Linux
would mean taking more: an experiment with nice 5 instead of 10 verified
4.7 to 31.5% of the keys instead of 1.4 to 7.8% with every core busy, and
left the busy threads 92.9 to 93.9% of their work instead of 96.2 to
97.3%, twice what the lane takes now; normal priority on Windows verified
75.9 to 89.2% instead of 69.5 to 75.9%, for about one point of the busy
threads' work (two runners each; the branch
`experiment-lane-higher-priority-not-adopted` has the figures). Neither
was adopted: the lane's priority says it should not compete with the
user's programs, and nobody has measured what either costs on a laptop.
Windows's efficiency mode (EcoQoS) was not tried: llama.cpp switches it
off for its own threads, which a hint for the whole process would not
change, and the runners have no cores of two kinds to measure it on.

The longest verification in a run was 514 to 551 ms on Linux (before: 529
to 610 ms) and 248 to 513 ms on Windows (373 to 582 ms), against the
500 ms it is given; the longest wait for the inference process to stop for
a newer reading 61 to 85 ms on Linux (91 to 138 ms) and 23 to 57 ms on
Windows (67 to 185 ms). On Linux the rest of it is the time a thread at
nice 10 waits for a core when every core is busy, which only a higher
priority would shorten. The keystroke path is where it was: on Linux the
slowest key with three or four busy threads took 2.0 to 7.7 ms before and
3.3 to 7.2 ms after. On Windows, keys on the connection with the lane were
slower under load, before and after (the slowest 25 to 37 ms before, 17 to
32 ms after, per number of busy threads), than the same keys without the
lane (at most 21 ms with every core busy, under 3 ms otherwise); what they
wait for there is not known yet.

**A start on a busy machine.** At the end of each run the host was started
once more beside four busy threads, which stopped as soon as the lane had
started. Before, when the pass at start-up took longer than a verification
may (on Linux every time, 3.1 to 4.0 s; on one Windows runner, 0.62 to
0.64 s), the host switched the lane off, and the first verified result came
31.2 s after the machine had calmed down, when the host measured again. Now
the lane rests for two seconds and tries again: the first verified result
came 2.08 to 2.13 s after the busy threads stopped, and 96.3 to 96.6% of
the keys typed in the next minute were verified in time. Where the
start-up pass did fit (the other Windows runners), the lane was ready
before and after.

**Accuracy through the host** is the accuracy in one process:

| | In one process | Through the host | Sentences whose first candidate differs |
| --- | --- | --- | --- |
| AJIMEE-Bench (200) | 86.5% (173) | 86.5% (173) | 0 |
| KNB corpus, dev set (2,167) | 57.4% (1243) | 57.4% (1243) | 0 |

CI compares the two sentence by sentence and fails on any difference. The
top-10 figure is a little lower through the host (dev set 78.6% against
79.0%, 7 sentences; AJIMEE-Bench 91.0% against 91.5%, one sentence): when
the model has been granted a word
the dictionary lacks (digits for a spelled-out number), the host puts that
word into the connection's lattice, so that the result can be reproduced
and committed, and the candidates that follow the verified one then
contain it too, displacing others. Typed key by key instead of set at
once, 52 of the 60 sentences end as the same text; the others differ
because a verification that starts from what the previous one confirmed
can end elsewhere ([`docs/live-conversion.md`](docs/live-conversion.md)
measures what a typist sees of that).

**Learning and verification together** (dev set, each author's sentences
in order through one host, commits teaching it; one inference thread):

| | Top-1 | Against | Fixed | Broken | Net |
| --- | --- | --- | --- | --- | --- |
| Dictionary alone | 46.3% (1004) | | | | |
| Learning | 49.6% (1075) | dictionary alone | 105 | 34 | +3.3 points |
| Verification | 57.4% (1243) | dictionary alone | 285 | 46 | +11.0 points |
| Verification and learning | 58.6% (1270) | verification | 82 | 55 | +1.2 points (sign test p = 0.03) |
| The same, the model free to overrule what the user taught | 58.6% (1270) | with the guard | 50 | 50 | 0.0 points (p = 1.0) |

Verification does not undo learning: the two together are better than
either. But most of what learning fixes the model fixes too, so on top of
verification learning adds about a point (82 sentences fixed, 55 broken).
And the rule that the model may not overrule a word the user taught buys
nothing measurable here: the simulated user never disagrees with the
reference, so the cases where the rule matters (a user who wants their
spelling whatever the model thinks) are not in the data. It is kept for
them. The last two rows are from two runs, one on each processor, that
agree in every figure. Two earlier runs gave 1266 and 1269 for the first of
them and 1270 and 1271 for the second, on the same processor: the host then
recorded a verified conversion as told to the frontend a moment after
writing it, and a commit that arrived in between was not learned as a
correction of it. That is fixed, and
[`docs/learning.md`](docs/learning.md#with-the-neural-lane) has the
details. The host's answers without the lane were compared with the
in-process simulation of the same commits: 0 of 2,167 differ.

## How it works

**Dictionary.** One little-endian file, mapped read-only. Opening it reads a
64-byte header and a section table and checks that sections lie inside the
file: no parsing, no allocation proportional to the dictionary, no reading of
the body. The reading index is a trie stored breadth-first, so a node's
children are one contiguous, sorted range; entries are sorted by trie node and,
within a reading, by left context id. The connection matrix is stored
transposed so that the hot loop scans one row. `tsubame dict info --verify`
checks a checksum and every internal reference; `open` deliberately does not.
The full layout is documented in
[`dict/mod.rs`](crates/tsubame-core/src/dict/mod.rs).

For the Mozc dictionary (1.22M entries after dropping exact duplicates, 744k
readings, 2672 context classes) the file is 59 MiB: 17.5 MiB trie, 11.6 MiB
entries, 13.7 MiB surface strings, 13.6 MiB connection matrix, and 2.8 MiB of
tables for special conversions (0.3 MiB of symbols, 顔文字 and emoji, 2.5 MiB
of postal codes). The format
favours simplicity and lookup speed over size; a succinct trie and a
compressed matrix could roughly halve it.

**Search.** The lattice has one node per dictionary entry per matching stretch
of the reading. The forward pass keeps, for each position, the cheapest path
per distinct right context id; a word's best predecessor is then one scan of
that short list, shared by all entries of the same reading and left id. This
is exact Viterbi, not a beam.

**Incremental.** Words ending at or before a position never change when
characters are appended. A `Session` keeps the trie cursor of every start
position and the forward state of every position, so a keystroke only looks up
and scores the words that end in the new characters. If the reading diverges
(backspace, or a pending romaji consonant turning into kana), state is kept up
to the common prefix.

**N-best.** Paths are enumerated backwards from the end of the sentence, best
first, using the forward costs as an exact priority. Candidates with the same
text are merged. Predecessors are ranked lazily, so asking for ten candidates
does not touch the thousands of words that can end at each position.

**Prefix constraints.** The search state is extended with the number of bytes
of the constraint already produced. Words are accepted while they agree with
the constraint and may straddle its end. The lattice is reused; the forward
pass is redone, because a constraint changes which paths are best. If the
dictionary cannot produce the requested prefix the result is empty and the
caller decides what to do. Every position also offers the typed kana and its
katakana form as expensive fallback words, so a constraint can always ask for
plain kana.

**The user's words and what was learned** live in a second, small trie of
readings that is built in memory and walked alongside the dictionary's.
A reading found there contributes extra words (user dictionary entries,
learned words) and cost changes for dictionary entries with that reading
(what was learned, and suppressed words). They are copied into the lattice
when they match, so a conversion in progress is never looking at data that
changes under it; when the user's data does change, sessions notice a
counter and rebuild their lattice at the next call.

**Phrases.** `Session::phrases` splits the best conversion into phrases
(文節: a content word with the particles and endings after it, decided by
the word classes) and takes a list of phrases fixed from the left, each a
length and optionally a spelling. The search is the constrained one: the
required text is the fixed spellings one after another, and at each fixed
boundary a path must have produced exactly the text up to there, so no word
straddles a boundary the user set. The rest of the reading is converted
freely under that.

**Special conversions.** When a list of candidates is asked for, one more
stage runs after the search and adds what a dictionary cannot hold: the other
ways to write a number (`100円`, `１００円`, `百円`, `壱百円`), today's date and
the time (`きょう`, `あした`, `いま`, `げつようび`; the core is handed a clock
and never asks the operating system itself), era years, the answer to a
calculation, symbols, 顔文字 and emoji by reading, and the address for a
postal code (`100-0001`, or `1000001` after the number's common forms). The
stage never changes the first candidate and never drops what the search
found; apart from moving a user's registered word up to second place, it
only decides between which two ordinary candidates each addition goes. So that such a
candidate can be committed and learned like any other, the stage can also
describe it as words that only a search *for a given text* may use; the
unconstrained search never sees them. Every trigger, the placement rules and
what is left out are in
[`docs/special-conversions.md`](docs/special-conversions.md).

**Limits of the dictionary lane.** The first candidate for a spelled number
is whatever the dictionary prefers (`さんびゃく` becomes `三百`; `300` is the
second candidate); unknown words fall back to single kana
rather than katakana runs (until one is committed once and learned as a
word); learning has no
neighbouring context ([`docs/learning.md`](docs/learning.md)); the left
context is used only as the class of the word tsubame itself committed
last (the neural lane is what reads the text).

### The neural lane

**Verification.** The model is given the left context, the reading and the
draft as one sequence, and one forward pass yields, for every character of
the draft, how likely the model found it and what it would have written
instead. At the first character where the model prefers something else, the
draft up to there plus the model's character becomes a prefix constraint, the
lattice is searched again, and the new draft is read again. The loop ends when
the model agrees with a whole draft, or after a fixed number of forward passes
(8 by default; the benchmark reports how many are used), or optionally after
a time budget. Because a new draft shares its beginning with the one before,
the second pass onwards evaluates only the part that changed.

**Near-ties are left alone.** A disagreement is acted on only if the model
finds its own character at least about 2.7 times as likely as the draft's (a
margin of 1 in log-probability; `--min-margin`). Zenzai acts on every
disagreement, which is a margin of 0. Most near-ties turned out to be two
spellings of one word (`時` or `とき`), where following the model changes the
display for no gain on average. On the KNB dev set, margins of 0, 1 and 2 gave
the same accuracy within noise, but with each step fewer drafts that were
right became wrong, and fewer forward passes were needed. The margin was
chosen on the dev set only.

**Dead ends.** Sometimes no path through the lattice starts the way the model
wants: the model drifted from the reading, or wants a word the dictionary
lacks. Then the constraint is refused and the loop goes on to the model's next
objection. One case needs care: if the model wants `45` for `よんじゅうご`, the
lattice can grant the `4` (`よん`) and then has nothing for `5`, which would
leave `4十五`: worse than not listening at all. So when a dead end directly
follows constraints that were just granted, those are taken back too. In
aggregate the rule changes nothing that can be measured: without it, one
sentence of the 2,167 in the KNB dev set comes out differently, and one of
120 typed key by key
([the measurements](docs/live-conversion.md#the-neural-lanes-heuristics)).

**Words the lattice lacks.** Measured with a stand-in model that always
prefers an accepted output, the lattice could produce an accepted output for
almost every benchmark sentence, so missing words are a small part of the
errors ([the numbers](#accuracy-with-the-neural-lane)). The lane therefore admits a word from the
model only when its reading can be *derived* rather than trusted: a
dictionary word whose first sound is voiced in a compound (`かけ` 駆け read
`がけ` after 夜). An admitted word is added to the lattice of that one
composition and competes like any other word. Everything else the model
proposes without a path, such as `織田信長` for `おだのぶなり`, is refused. This
can be switched off (`--no-admit`).

Digits for a spelled-out number (`よんじゅうご` → `45`, never `54`) used to be
admitted the same way. They no longer need to be: the core's search under a
prefix that contains digits offers the numbers the reading spells itself
([special conversions](docs/special-conversions.md#the-neural-lane)), so the
model's constraint finds a path, in the verifier's session, in the lattice
the engine host verifies on, and in the session that displays the result. Two rules keep what the admission guaranteed. A
number that the reading spells in kana is accepted only where a word of the
draft begins: `じゅうに` inside `あすじゅうに` (明日中に) spells twelve, and a
model that wants a `1` there is not believed. And when the model asked for
`1` and the search wrote `12`,
any objection of the model to the `2` counts, however small, and one that
cannot be followed takes the number back. `--no-admit` switches numbers off
as well, for results made of dictionary words only.

**Left context.** The text before the cursor goes to the model as it is (the
last 40 characters) and nowhere else. Milestone 1 tried to use it in the
dictionary lane by guessing word classes and all three ways made results
worse; those were not tried again.

**Key-value cache.** The scorer remembers the token sequence whose state is
in llama.cpp's cache and re-evaluates only from the first token that differs.
In the prompt of the zenz models the reading comes before the conversion, so
when a key is typed the reading changes and the conversion after it has to be
read again; what survives a keystroke is the left context and the reading
typed so far. Within one verification, and when the same text is asked about
twice, much more survives. The typing benchmark measures what this is worth.

**Across keystrokes.** A verification that has agreed on `教派良い` should not
be forgotten when the next key arrives. The words of the previous result that
lie wholly before the point where the reading changed are carried over as the
starting constraint of the next verification (the word touching that point is
not: it may still grow into another word). The display policy does the same
on its side: the drafts it shows are held to the words that were verified, so
that corrected text does not flip back to the dictionary's reading with the
next key ([what the typist sees](#what-the-typist-sees) compares the two).
Carrying saves about a tenth of the forward passes while typing. The lane
also remembers refusals from one key to the next, but only those 12 kana or
more behind the cursor; measured, that memory saves nothing, and
remembering nearer ones would cost a quarter of the correct sentences
([the measurements](docs/live-conversion.md#the-neural-lanes-heuristics)).

**Off the keystroke path.** `Lane` runs a verifier on its own thread.
Submitting a request never blocks: it replaces any request still waiting and
sets a flag that llama.cpp polls between computation steps, so a pass that is
no longer wanted stops early. Results are tagged with the request's revision.

**Not in the caller's address space.** The loop talks to the model through
a trait with two calls whose arguments and results are plain owned data
naming everything the model needs (left context, reading, draft). No model
handle, token or cache state crosses that line. In the engine host the two
calls travel over a pipe to the inference process (`RemoteScorer`), and the
loop is the same code as in the command-line tool, where the model is in
the caller's process.

**Limits of this milestone.** One CPU instruction level per build, chosen at
compile time (no run-time dispatch: a distributed build needs AVX2 and
checks for it); no GPU backend is built (the model's
process may only compute, see `docs/ipc-security.md`); words are
admitted only for voiced compounds; when the loop runs out of
passes the tail of the result has not been read by the model; the display
policy ([`docs/live-conversion.md`](docs/live-conversion.md)) is measured
by simulated typing, by typing through the engine host, which runs it, and
by the Windows frontend's tests and probe, but nobody has typed with it.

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
  [`llama.cpp.lock`](crates/tsubame-infer/llama.cpp.lock); the build refuses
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
  [`models.lock`](crates/tsubame-neural/models.lock). The inference process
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
  [`docs/windows-frontend.md`](docs/windows-frontend.md).
* The fuzzing runtime is a development tool with its own lockfile under
  `fuzz/`; it is not a dependency of any tsubame crate.
* Nothing in tsubame performs network access, with or without the neural
  lane. Data, llama.cpp and models are fetched by separate scripts (shell,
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
  its author starts them; [CONTRIBUTING.md](CONTRIBUTING.md) says which
  change asks for which, and [`docs/ci.md`](docs/ci.md) has the limits that
  make those runs fail and say why.
* Pull requests and pushes to `main` are built and tested on Linux and
  Windows. The macOS jobs (build and tests, the IPC measurement, the neural
  lane's tests and smoke run) run every night and on demand instead, in
  `.github/workflows/macos.yml`: hosted macOS runners were often not
  available, and every pull request waited for jobs that never started.
  There is no macOS frontend yet, but the transport and the data directory
  have macOS-only code, so a change that breaks it is now seen the next
  night, not on its pull request. macOS returns to pull-request CI when work
  on the macOS frontend starts.

## Third-party data

tsubame does not redistribute dictionary or benchmark data. The script fetches:

* **Mozc's open-source dictionary** (`src/data/dictionary_oss` of
  [google/mozc](https://github.com/google/mozc)), BSD-3-Clause, built largely
  on IPAdic (NAIST/ICOT notices) and the Okinawa Dictionary (public domain).
  A dictionary compiled from it is a derivative work: distribute
  [`THIRD_PARTY_NOTICES`](THIRD_PARTY_NOTICES) with it.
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
[`docs/special-conversions.md`](docs/special-conversions.md#data).

For the neural lane, two more scripts fetch:

* **llama.cpp** ([ggml-org/llama.cpp](https://github.com/ggml-org/llama.cpp)),
  MIT, as source. It is linked into binaries built with the neural lane:
  distribute its notices with such a binary. The Windows test package
  contains one (`tsubame-infer.exe`) and the notices with it.
* **zenz-v3.2-small** by Miwa-Keita, CC BY-SA 4.0: the model weights, read as
  data at run time. Never committed here, not part of any binary, and not
  in the Windows package or any other CI artifact.

The dictionaries used by the tests are tiny and hand-written for this project.

No code was taken from other input methods.

## Roadmap

* **M1:** core engine, dictionary, benchmarks, CI; the engine host process
  and its IPC protocol.
* **M2 (this milestone):** neural verification lane: local inference through
  llama.cpp, the verify → constrain → re-search loop, reuse of the model's
  cache between keystrokes, results tagged for the frontends to patch the
  displayed draft. Also: the user dictionary with import, learning from
  commits, phrase editing, secure input in the protocol; the lane inside
  the engine host, with the model in a process of its own; the display
  policy of live conversion, measured and run by the engine host
  (protocol version 7), shown by the Windows frontend;
  reconversion of committed text (reverse lookup, protocol version 4, the
  Windows frontend).
* **M3:** macOS frontend (Swift + InputMethodKit).
* **M4:** Windows frontend (a Rust TSF DLL talking to the engine host).
  A first version exists and passes an automated end-to-end test on CI, but
  has not been used by a person yet. Sandboxed (AppContainer and
  low-integrity) applications are served too, tested by automation in a
  sandbox of its own and not yet in real Store applications
  ([`docs/windows-frontend.md`](docs/windows-frontend.md#sandboxed-applications)).
* **Later:** learning that knows its
  context, the language model in sandboxed applications on Windows (its
  inference process runs in an AppContainer now; what else that needs is
  in [`docs/ipc-security.md`](docs/ipc-security.md#no-other-process-yet)),
  and training tsubame's own model.

The roadmap above was written from the engine outward.
[`docs/parity.md`](docs/parity.md) looks from the other side: what somebody
switching from Microsoft IME or Google Japanese Input would miss, and a
ranked list of what to build next.

## License

The code is licensed under either of [Apache License, Version 2.0](LICENSE-APACHE)
or [MIT license](LICENSE-MIT) at your option. Third-party material is covered
by its own licenses; see [`THIRD_PARTY_NOTICES`](THIRD_PARTY_NOTICES).
