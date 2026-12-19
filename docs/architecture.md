# How tsubame works

tsubame is a Japanese input method (IME) with a Rust core, for Windows
first and macOS later. This document is the engine's design: what it aims
for, its two lanes, what is where in the repository, the engine host, and
how the dictionary lane and the neural lane work inside. The measurements
behind it are in [benchmarks.md](benchmarks.md); how to build and run it is
in [development.md](development.md). (These sections were the top-level
README until December 2026; [README.md](README.md) lists every document.)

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
[`Session::candidates_with_prefix`](../crates/tsubame-core/src/convert/mod.rs),
which searches only the paths whose text starts with a given string. Every
result of the async lane is tagged with the revision of the reading it was
computed for, so a result that arrives after the next keystroke is recognised
by comparing two numbers.

Two sources of different speed mean that text on screen can change after it
was shown. What is shown, and when, is decided in one place, the display
policy ([`tsubame_core::live`](../crates/tsubame-core/src/live/mod.rs)): by
default a word is converted when the next one is begun, and appears as the
model read it, so that what has been shown rarely changes again.
[`docs/live-conversion.md`](live-conversion.md) has the rules, the
presets and the measurements. The engine host runs it for a frontend that
asks (protocol version 7) unless the user has switched it off
(`tsubame live off`, or the settings window's 入力 page; on by default, and
never in sandboxed or elevated programs), and the Windows frontend shows
what it says. Without the model (the CI packages of pull requests and
`main` have none; a release's installer includes it), the same rules
convert from the dictionary alone.

In the engine host the async lane is split in two once more: the loop and
the lattice stay in the host, and the model answers its questions from a
process of its own that is allowed nothing but computation
([The neural lane in the host](#the-neural-lane-in-the-host)).

## What is in the repository

| Path | Contents |
| --- | --- |
| `crates/tsubame-core` | The engine as a library: no UI, no OS assumptions, no network. |
| `crates/tsubame-neural` | The neural lane, Rust only: the verification loop, its worker thread, model pinning, and the messages by which the loop asks a model in another process. [Its README](../crates/tsubame-neural/README.md). |
| `crates/tsubame-infer` | The `tsubame-infer` binary: the inference process. llama.cpp is compiled into this program only (behind its `llama` feature); the engine host starts it with reduced rights and never links it. [Its README](../crates/tsubame-infer/README.md) covers the build. |
| `crates/tsubame-cli` | The `tsubame` binary: convert text, build dictionaries, run benchmarks. Its `benchdata/` holds 25 readings for the special conversions and what each must offer, written for tsubame. |
| `crates/tsubame-ipc` | The IPC protocol, the local transport with its access checks, and the client a frontend uses. |
| `crates/tsubame-host` | The `tsubame-host` binary: the long-running engine process, with the neural lane in it. |
| `crates/tsubame-frontend` | What a frontend does with a key, independent of the platform: the composition state machine, tested through a real host on every platform. |
| `crates/tsubame-tsf` | The Windows frontend: a Text Services Framework DLL that translates between Windows and the state machine. First milestone; installed and typed with by one person on one machine so far, see [`docs/windows-frontend.md`](windows-frontend.md). |
| `crates/tsubame-look` | The colours and shapes of tsubame's windows on Windows: Windows 11's light and dark palettes, high contrast from the system's colours, anti-aliased rounded shapes. Plain arithmetic without dependencies, shared by the settings program and the candidate window. |
| `crates/tsubame-settings` | The settings program (`tsubame-settings.exe`): the settings window, the romaji and key table windows, word registration, the dictionary tool and the import of another IME's dictionary, Win32 dialogs drawn in the look of Windows 11's Settings, over a model that has no UI and its own tests. The text service starts it from the input indicator's menu and Ctrl+F7; [`docs/windows-frontend.md`](windows-frontend.md#the-settings-program). |
| `packaging/windows` | Install, uninstall and diagnostics scripts for Windows test builds; [`docs/windows-testing.md`](windows-testing.md) says how to try one. |
| `packaging/macos` | The macOS names, the entitlements of each program, the launchd agent's install script and the check of what the input method's sandbox allows; [`docs/macos-frontend.md`](macos-frontend.md). |
| `docs/ipc-protocol.md`, `docs/ipc-security.md` | The protocol specification, and who may connect and why. |
| `docs/special-conversions.md` | [Special conversions](special-conversions.md): number forms, dates and times, eras, the calculator, symbols, 顔文字, emoji and postal codes; every trigger, the rules for where their candidates go, the data behind them, and what is left out. |
| `docs/user-data.md`, `docs/learning.md` | The user dictionary, the learning data and the settings: where they live, who can read them, how to delete them; what is learned from commits and how that was measured. |
| `fuzz` | Fuzz targets for the IPC decoders and for the messages between the host and the inference process (a separate Cargo workspace). |
| `scripts/fetch-data.sh` | Downloads dictionary and benchmark data at pinned commits, and Japan Post's postal code file at a pinned edition, with checksums. |
| `scripts/fetch-llama.sh`, `scripts/fetch-model.sh` | Download the pinned llama.cpp source and the pinned model, with checksums. Only needed for the neural lane. |
| `docs/evaluation.md` | The evaluation sets: sources, derivation, baseline, error analysis. |
| `docs/reconversion.md` | Reconversion (再変換) of committed text: what the user does, what Microsoft IME and Google Japanese Input do, reverse lookup and how well it reads, what is learned and kept. |
| `docs/suggestions.md` | Suggestions while typing: what Microsoft IME and Google Japanese Input do, what tsubame does, the input history, the settings, speed and quality measured. |
| `docs/live-conversion.md` | Live conversion: what is shown while the user types and when it may change. The rules, the settings and presets, how they were measured, what is open. |
| `docs/parity.md` | [Feature comparison](parity.md) with Microsoft IME, Google Japanese Input and macOS's input method: what tsubame lacks, by priority, with sources; the platform rules for distributing an input method; what to build next. |
| `THIRD_PARTY_NOTICES` | Licenses and notices of the data and crates tsubame uses. |

Inside the core:

* **`romaji`**: an incremental state machine fed one key at a time (pending
  consonants, `n`/`nn`, small tsu, backspace), driven entirely by a rule table
  that can be replaced or extended
  ([default table](../crates/tsubame-core/src/romaji_default.tsv)); a user's
  table is read in Google Japanese Input's format, with bounds. Beyond the
  table it decides how a run of one key ends: a run that no kana follows is
  letters, so `www` is laughter (`ｗｗｗ`, full-width) and not `っっw`
  ([romaji.md](romaji.md)).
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
  ([`docs/special-conversions.md`](special-conversions.md)).
* **`user`**: the user dictionary, what was learned, and the input history
  that suggestions come from. The first two are merged into the lattice
  next to the system dictionary's words.
* **`reverse`**: from written text back to its reading, for reconversion:
  a lattice over the text with the same dictionaries and costs, the
  converter's roles swapped
  ([`docs/reconversion.md`](reconversion.md)).
* **`live`**: the display policy of live conversion: a state machine that is
  given keys, drafts, verifications as they arrive, manual choices and the
  time, and says which words are shown converted
  ([`docs/live-conversion.md`](live-conversion.md)).

## Engine host

Frontends do not link the engine. One `tsubame-host` process per user and
login session owns the dictionary, and frontends talk to it over a local
channel: a Unix domain socket on macOS and Linux, a named pipe on Windows.
(On macOS the host is a launchd agent of the user, and tsubame's sandboxed
input method gets its connection through the agent's Mach service:
[macos-frontend.md](macos-frontend.md).)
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
  ([user-data.md](user-data.md#settings)); version 6 suggestions while
  typing ([suggestions.md](suggestions.md)); version 7 live conversion,
  in which the host runs the display policy and says what to show
  ([live-conversion.md](live-conversion.md#in-the-engine-host));
  version 8 a phrase's candidate list in pages, so that a list goes on
  past the 64 one reply carries.
  Specification: [`docs/ipc-protocol.md`](ipc-protocol.md).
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
  [`docs/ipc-security.md`](ipc-security.md) has the reasoning, what is
  tested on which OS, and the known gaps.
* **Hostile input.** Every message is bounded and strictly validated, every
  wait has a deadline, and the decoders are fuzzed ([`fuzz/`](../fuzz/README.md)).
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
  stored. [`docs/user-data.md`](user-data.md).
* **Privacy.** The host has no log statement that can carry typed or
  converted text, in any build. No network code. The installer excludes
  tsubame's programs from Windows' crash reports
  ([`docs/user-data.md`](user-data.md#crash-reports)).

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
  [`docs/ipc-security.md`](ipc-security.md#the-inference-process)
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

[Through the engine host](benchmarks.md#through-the-engine-host) has the measurements.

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
[`dict/mod.rs`](../crates/tsubame-core/src/dict/mod.rs).

For the Mozc dictionary (1.22M entries after dropping exact duplicates, 744k
readings, 2672 context classes) the file is 59 MiB: 17.5 MiB trie, 11.6 MiB
entries, 13.7 MiB surface strings, 13.6 MiB connection matrix, and 2.8 MiB of
tables for special conversions (0.3 MiB of symbols, 顔文字 and emoji, 2.5 MiB
of postal codes). The format
favours simplicity and lookup speed over size; a succinct trie and a
compressed matrix could roughly halve it.

Reading Mozc's data adds one kind of spelling that it lacks. A kanji
repeated within a word is written with `々`, and Mozc has most such words
both ways (`色々` and `色色`), but has 195 spellings only with the kanji
twice: `赤赤` for `あかあか`, `黒黒`, `忌忌しい`. Each of their 205 entries gets a copy with
`々`, in the same class and one point cheaper, so that it comes just before
the doubled spelling wherever that one would be offered, and nowhere else
([`dict/repeat.rs`](../crates/tsubame-core/src/dict/repeat.rs)). Only
readings that say one stretch twice count (`くろぐろ` with the second voiced
too), and never proper nouns: `明明` for `あきまさ` is a given name.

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
[`docs/special-conversions.md`](special-conversions.md).

**Limits of the dictionary lane.** The first candidate for a spelled number
is whatever the dictionary prefers (`さんびゃく` becomes `三百`; `300` is the
second candidate); unknown words fall back to single kana
rather than katakana runs (until one is committed once and learned as a
word); learning has no
neighbouring context ([`docs/learning.md`](learning.md)); the left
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

**Names the dictionary has.** The model knows few of the place names that
the dictionary has, and reads one it does not know as common words that
sound alike: `先斗町` became `ポンと朝`, `宮内庁` became `区内町`. An
objection against a word that the dictionary has only as the name of a
place, an organisation or a thing is therefore acted on only from a margin
of 3 (`--proper-margin`). The dictionary records which word classes
are names, and which of those are people's, from Mozc's class table. A
spelling that the dictionary also has as another kind of word does not
count, nor one that writes a number (`十六` is a place in Mozc), nor one
whose cheapest entry as a name is a person's. Mozc gives 385,000 of its
1.08 million spellings an entry as a name, common words among them (`団`
and `方` as family names, `ボタン` as a given name, `十六日` as a place);
and when the lattice writes a common word as a person's name (`麻衣子` for
`舞妓`, `継体` for `携帯`), the model is usually right to change it: eight of
the KNB dev sentences that verification fixes are such. What the user
taught or registered follows its own rules instead
([learning.md](learning.md#with-the-neural-lane)). On KNB dev the rule
keeps a name in 18 of the 2,167 results and gains 6 sentences (1,244 to
1,250, none broken); AJIMEE-Bench (173 of 200) and the IT loanwords (38 of
38) are unchanged. The margin was chosen on KNB dev and AJIMEE-Bench
together ([the sweep](accuracy-analysis.md#names-the-dictionary-has)).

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
([the measurements](live-conversion.md#the-neural-lanes-heuristics)).

**Words the lattice lacks.** Measured with a stand-in model that always
prefers an accepted output, the lattice could produce an accepted output for
almost every benchmark sentence, so missing words are a small part of the
errors ([the numbers](benchmarks.md#accuracy-with-the-neural-lane)). The lane therefore admits a word from the
model only when its reading can be *derived* rather than trusted:

* a dictionary word whose first sound is voiced in a compound (`かけ` 駆け
  read `がけ` after 夜). The word before it may be one the model wants and
  the draft did not have there (`夜` where the draft had `ヨガ` for `よが`);
  of two readings with the same spelling the longer is taken (`隣` for
  `どなり`, not `どな`, in `南隣`);
* a kanji of the dictionary followed by `々` where its reading is said twice
  (`赤々` for `あかあか`, `進々堂`).

The model is asked to write out what it wants only where one of these could
follow. An admitted word is added to the lattice of that one
composition and competes like any other word. Everything else the model
proposes without a path, such as `織田信長` for `おだのぶなり`, is refused. This
can be switched off (`--no-admit`). [Gaps in the
lattice](accuracy-analysis.md#gaps-in-the-lattice) has what the second
derivation and the wider first one reach.

Digits for a spelled-out number (`よんじゅうご` → `45`, never `54`) used to be
admitted the same way. They no longer need to be: the core's search under a
prefix that contains digits offers the numbers the reading spells itself
([special conversions](special-conversions.md#the-neural-lane)), so the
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
next key ([what the typist sees](benchmarks.md#what-the-typist-sees) compares the two).
Carrying saves about a tenth of the forward passes while typing. The lane
also remembers refusals from one key to the next, but only those 12 kana or
more behind the cursor; measured, that memory saves nothing, and
remembering nearer ones would cost a quarter of the correct sentences
([the measurements](live-conversion.md#the-neural-lanes-heuristics)).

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
admitted only for voiced compounds and kanji said twice; when the loop runs out of
passes the tail of the result has not been read by the model; the display
policy ([`docs/live-conversion.md`](live-conversion.md)) is measured
by simulated typing, by typing through the engine host, which runs it, and
by the Windows frontend's tests and probe, but nobody has typed with it.
