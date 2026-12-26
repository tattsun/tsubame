# How tsubame works

tsubame is a Japanese input method (IME) for Windows and macOS with a core
in Rust. This document is the engine's design. Measurements are in
[benchmarks.md](benchmarks.md), building and running it in
[development.md](development.md); [README.md](README.md) lists every
document.

## Goals

In priority order:

1. **Latency that feels instant.** A key press never waits for anything
   slow.
2. **Accuracy.** The first candidate should be the right one, also where
   only the sentence tells which of several homophones is meant.
3. **Code and a supply chain that can be audited.** Few, well-known
   dependencies; pinned and checksummed data; no network code in any program
   that sees what the user types.

## Two lanes

A dictionary converter answers in microseconds but often picks the wrong
homophone. A language model reads the whole sentence but takes tens of
milliseconds. tsubame runs both, in two lanes, so that the model never holds
up the display:

```text
 key press
     │
     ▼
 ┌──────────────────────────── sync lane (tsubame-core) ─────────────────────┐
 │ romaji → kana → dictionary lattice → Viterbi → draft, answered at once    │
 └───────────────┬───────────────────────────────────────────▲───────────────┘
                 │ draft                                      │ "the result must
                 ▼                                            │  start with …"
 ┌──────────────────────────── async lane (tsubame-neural) ──┴───────────────┐
 │ a small local language model reads the draft in one forward pass; where   │
 │ it disagrees it sends back a prefix constraint, and the lattice is        │
 │ searched again under it                                                   │
 └───────────────────────────────────────────────────────────────────────────┘
```

The async lane follows the *Zenzai* approach of the azooKey project
([article, in Japanese](https://zenn.dev/azookey/articles/ea15bacf81521e)):
the model does not generate text, it *verifies* the draft and corrects it
through constraints, so every result is still a path through the lattice.
The model is [zenz-v3.2-small](https://huggingface.co/Miwa-Keita/zenz-v3.2-small-gguf),
a GPT-2-class network of about 95 million parameters (a 74 MB file, CC BY-SA
4.0), run on the CPU through llama.cpp. It is optional: without it, tsubame
converts from the dictionary alone.

The lanes meet in one call of the core,
[`Session::candidates_with_prefix`](../crates/tsubame-core/src/convert/mod.rs),
which searches only the paths whose text starts with a given string. Every
result of the async lane carries the revision of the reading it was computed
for, so one that arrives after the next key press is recognised and dropped.

So text on screen can change after it was shown. What is shown, and when, is
decided in one place, the display policy
([live-conversion.md](live-conversion.md)). By default a word is converted
when the next one is begun, and appears as the model read it.

### From a key press to the text

1. The operating system hands the key to the input method.
2. The state machine of `tsubame-frontend` decides what the key does, from
   the key table and the state of the composition. If that needs a
   conversion, it sends the host one request, with a short deadline, and
   goes on without the host if no answer comes.
3. The host adds the key to the connection's composition: the romaji table
   makes kana of it, the lattice grows by the new kana, and the search gives
   a draft. With live conversion on, the display policy says which words are
   shown converted. The answer goes back.
4. The neural lane reads the draft. When it is done, the host pushes the
   result to the frontend, unless the user has typed on.
5. On a commit the host learns from what was chosen
   ([learning.md](learning.md)). Its files are written later, on another
   thread.

## Processes

| | Windows | macOS |
| --- | --- | --- |
| Input method | `tsubame_tsf.dll`, a text service loaded into each application the user types in | `tsubame`, an InputMethodKit program in App Sandbox |
| Engine host | `tsubame-host.exe`, one per user and login session, started at sign-in or by the text service; one more for applications that run as administrator | `tsubame-host`, a launchd agent of the user, in a sandbox without IP networking |
| Inference process | `tsubame-infer.exe`, started by the host in an AppContainer | `tsubame-infer`, an XPC service of the bundle, in a sandbox that allows only computation |
| Settings | `tsubame-settings.exe` | `tsubame-settings`, in App Sandbox |
| Updater, the only program with network code | `tsubame-update.exe` | `tsubame-update`, in App Sandbox |

`tsubame` is also the command-line tool, which converts, builds
dictionaries, runs the benchmarks and talks to the host. It, the host and
the inference process run on Linux too, for development and tests; there is
no Linux frontend.

More: [windows-frontend.md](windows-frontend.md),
[macos-frontend.md](macos-frontend.md), [updater.md](updater.md), and who
may talk to whom in [ipc-security.md](ipc-security.md).

## What is in the repository

| Path | Contents |
| --- | --- |
| `crates/tsubame-core` | The engine as a library: no UI, no network. |
| `crates/tsubame-neural` | The neural lane: the verification loop, its thread, the check of the model file, the messages to a model in another process ([README](../crates/tsubame-neural/README.md)). |
| `crates/tsubame-infer` | The inference process, with llama.cpp. The engine host never links it ([README](../crates/tsubame-infer/README.md)). |
| `crates/tsubame-ipc` | The protocol, the local transport with its access checks, the names and values of the settings, the user data's folder, and the client a frontend uses. |
| `crates/tsubame-host` | The engine host. |
| `crates/tsubame-cli` | The command-line tool, and the benchmarks with their data (`benchdata/`). |
| `crates/tsubame-frontend` | What a key does and what is displayed, on every platform: the composition state machine. |
| `crates/tsubame-tsf` | The Windows text service: a Text Services Framework DLL that translates between Windows and the state machine. |
| `crates/tsubame-look` | Colours and shapes of tsubame's windows on Windows. |
| `crates/tsubame-settings` | The settings program for Windows, over a model without windows that the Mac's settings app uses too. |
| `crates/tsubame-update` | The Windows updater, and the checks both updaters make. |
| `crates/tsubame-imk`, `crates/tsubame-settings-macos`, `crates/tsubame-update-macos` | The cores of the macOS input method, settings app and updater, each behind a C interface for its Swift layer. |
| `packaging/windows` | The installer, its custom actions (`setup`, a crate of the workspace), and scripts for development installs. |
| `packaging/macos` | The bundle, the entitlements, the launchd agents and the installer package. |
| `fuzz` | Fuzz targets, a Cargo workspace of its own ([README](../fuzz/README.md)). |
| `scripts` | Fetching pinned data with checksums; building, signing and checking. |
| `THIRD_PARTY_NOTICES` | Licences and notices of the data and crates tsubame uses. |

Inside the core:

* **`romaji`**: a state machine fed one key at a time, driven by a rule
  table that the user can replace ([romaji.md](romaji.md)).
* **`dict`**: the compiled dictionary, mapped into memory and read in place,
  and the builder that makes it.
* **`convert`**: the lattice, the search, N-best, prefix constraints,
  phrases, suggestions, and the `Session` that reuses work between key
  presses.
* **`rewrite`**: the candidates a dictionary cannot hold
  ([special-conversions.md](special-conversions.md)).
* **`user`**: the user dictionary, what was learned, and the input history
  ([user-data.md](user-data.md)).
* **`reverse`**: from written text back to its reading, for reconversion
  ([reconversion.md](reconversion.md)).
* **`live`**: the display policy ([live-conversion.md](live-conversion.md)).

## Engine host

An input method is present in every application the user types in. Frontends
therefore do not link the engine: one host per user and login session owns
the dictionary, the inference process and the user's data. That keeps what
is loaded into applications small, and a fault in the engine cannot take an
application down.

`tsubame-host serve --dict <FILE>` starts one from a build, and
`tsubame-host status` says how it is. On Windows the program has no console:
`tsubame-host status | more` shows its output.

* **Protocol.** Versioned, length-prefixed binary messages over a named pipe
  on Windows, a Unix domain socket on Linux, and on macOS a socket that the
  input method gets through the agent's Mach service
  ([ipc-protocol.md](ipc-protocol.md)).
* **Who may connect.** Only processes of the same user in the same login
  session, checked by both ends. Sandboxed applications on Windows use a
  second, untrusted endpoint where they can only type
  ([ipc-security.md](ipc-security.md)).
* **Hostile input.** Every message is bounded and strictly checked, every
  wait has a deadline, and the decoders are fuzzed. A request that panics
  ends its own connection and nothing else.
* **Start.** The endpoint opens at once, and a background thread verifies
  the whole dictionary. Conversions are refused until that has passed, and
  for good if it fails: a damaged file means no conversion, not a crash
  while typing.
* **Failure.** A host that dies is noticed at once; the frontend connects
  again and can start a new one.
* **The user's data.** Kept in memory, and written atomically by a thread of
  its own to a folder that only the user can read
  ([user-data.md](user-data.md)). Nothing typed can reach the log.

### The neural lane in the host

* **Two answers.** A key press is answered by the dictionary. The model then
  reads the draft, and the host pushes one update for that reading, the
  verified conversion first, to a frontend that asked for updates. A
  frontend that asks for candidates later gets the verified conversion first
  too.
* **The model is in another process.** The host gives `tsubame-infer` a
  private channel and the model file, already open. That process has no
  dictionary and no user data, and the operating system confines it
  ([ipc-security.md](ipc-security.md#the-inference-process) says how far on
  each system). The verification loop and the lattice stay in the host, so
  whatever the process answers, the result is a path through the host's own
  lattice.
* **It may fail.** If the process crashes, hangs or is killed, conversion
  goes on from the dictionary and the host starts another, after 0.5 to 60
  seconds. When several in a row do no work, it gives up until the host is
  restarted. Without a model file, with a file that is not the pinned one,
  or on an x86-64 processor without AVX2, which a distributed build needs,
  the host converts from the dictionary alone, and `tsubame-host status`
  says why. The host never downloads a model.
* **It yields.** The inference threads run at lowered priority, on half the
  processors and at most four, and on fewer when the machine is busy. A
  verification gets 500 ms, and is given up when the reading changes. When
  verifications keep running out of time, the lane rests for 2 to 16 seconds
  and tries again.
* **It finishes what it started, if nobody waits**
  ([overtime](#the-neural-lane)): what it has after those 500 ms is pushed, and
  the verification goes on until 1.5 seconds after the key. In that time it
  also makes sure that the result does not depend on how the sentence was
  typed.
* **It keeps what the user taught.** The loop's lattice has the user's
  dictionary and what was learned in it, and a word the user corrected away
  from is not brought back ([learning.md](learning.md#with-the-neural-lane)).
* **Secure input.** Nothing typed in a place marked secure, or in private
  mode, is given to the inference process.

## How it works

**Dictionary.** One little-endian file, mapped read-only. Opening it checks a
64-byte header and that the sections lie inside the file; it parses nothing.
The readings are a trie stored breadth-first, so that a node's children are
one contiguous, sorted range; entries are sorted by trie node and then by
left context class. The matrix of connection costs is stored transposed, so
that the search scans one row. The layout is in
[`dict/mod.rs`](../crates/tsubame-core/src/dict/mod.rs); `tsubame dict info
--verify` checks the checksum and every internal reference.

It has about 1.46 million entries, from Mozc's open-source dictionary and
from lists of names ([names.md](names.md)). The build adds spellings with
`々` where Mozc's data has only the doubled kanji (`赤々` next to `赤赤`), for
readings that say one stretch twice and never for proper nouns.

**Search.** The lattice has one node per dictionary entry per matching
stretch of the reading. For each position the forward pass keeps the
cheapest path per right context class; a word's best predecessor is one scan
of that short list. This is exact Viterbi, not a beam.

**Incremental.** Words that end at or before a position do not change when
kana are added after it. A `Session` keeps the state of every position, so a
key press looks up and scores only the words that end in the new kana. If
the reading changes earlier, the state is kept up to the common beginning.

**N-best.** Paths are enumerated backwards from the end, best first, with
the forward costs as an exact priority. Candidates with the same text are
merged. Predecessors are ranked only when needed.

**Prefix constraints.** The search state also holds how much of the required
beginning has been produced. A word is accepted while it agrees with the
constraint, and may reach past its end. If the dictionary cannot produce the
beginning, the result is empty and the caller decides. Every position also
offers the typed kana and its katakana as expensive fallback words, so a
constraint can always ask for plain kana.

**The user's words and what was learned** are in a second, small trie in
memory, walked beside the dictionary's. A reading found there adds words and
changes the costs of dictionary words with that reading. They are copied
into the lattice, so a conversion never looks at data that changes under it;
after a change a session rebuilds its lattice at the next call.

**Phrases.** `Session::phrases` splits the best conversion into phrases
(文節: a content word with the particles and endings after it, decided by
the word classes). It takes phrases fixed from the left, each a length and
optionally a spelling, and searches under them: no word straddles a fixed
boundary, and the rest of the reading is converted freely.

**Special conversions.** When a list of candidates is asked for, one more
stage adds what a dictionary cannot hold: other ways to write a number,
dates and times, the answer to a calculation, symbols, emoji, addresses for
postal codes. It never changes the first candidate and never drops what the
search found. The additions can be committed and learned like any other
candidate ([special-conversions.md](special-conversions.md)).

**Limits of the dictionary lane.** A number spelled in kana becomes what the
dictionary prefers (`さんびゃく` becomes `三百`, and `300` is a later
candidate). An unknown word falls back to single kana, until it is committed
once and learned. The text before the cursor counts only through the class
of the word that tsubame committed last; the neural lane is what reads the
text.

### The neural lane

The flags below are options of the command-line tool; the engine host uses
the defaults.

**Verification.** The model gets the text before the cursor, the reading and
the draft as one sequence. One forward pass yields, for every character of
the draft, how likely the model found it and what it would have written
instead. At the first character where the model prefers something else, the
draft up to there plus the model's character becomes a prefix constraint;
the lattice is searched again, and the new draft is read again. The loop
ends when the model agrees with a whole draft, after 8 forward passes, or
when its time is up. The part of a draft that stayed the same is not
computed again. When the passes run out, the model has not read the end of
the result.

**Near-ties are left alone.** An objection is acted on only if the model
finds its own character at least about 2.7 times as likely as the draft's (a
margin of 1 in log-probability, `--min-margin`). Most near-ties are two
spellings of one word (`時` or `とき`), where following the model changes the
display for no gain.

**Names the dictionary has.** The model knows few place names, and reads one
it does not know as common words that sound alike (`先斗町` as `ポンと朝`). An
objection against a word that the dictionary has only as the name of a
place, an organisation or a thing therefore needs a margin of 3
(`--proper-margin`; [how it was
chosen](evaluation.md#names-the-dictionary-has)). People's names do not
count: there the model is usually right to change what the lattice wrote.

**Full names.** A person's full name that the model does not know it writes
with more usual kanji of the same sound, which makes it somebody else's. An
objection against a full name that the dictionary has is therefore never
acted on (`--full-name-margin`, `never` by default). A full name is a word of
five kana or more in the class for whole personal names, or in the class for
family names with four characters or more, unless it is an ordinary word too.
One exception: if the text before the cursor already has the name as the
model would write it, in two characters at least, the model is followed.
[Full names](evaluation.md#full-names) says what the rule costs.

**Dead ends.** Sometimes no path through the lattice starts the way the
model wants: the model drifted from the reading, or wants a word that the
dictionary lacks. The constraint is then refused, and the loop goes on to
the model's next objection. If the dead end directly follows constraints
that were just granted, those are taken back too. Otherwise a wish followed
halfway would remain: a `4` granted for `45` where nothing gives the `5`.

**Words the lattice lacks.** The lane admits a word from the model only when
its reading can be *derived*: a dictionary word whose first sound is voiced
in a compound (`駆け`, read `がけ`, after `夜`), or a kanji of the dictionary
followed by `々` where its reading is said twice (`進々` for `しんしん`). The
word, of at most 8 characters, is added to the lattice of that one
verification and competes like any other. Everything else that the model
proposes without a path is refused, because it may not be a reading of what
was typed. [Gaps in the lattice](evaluation.md#gaps-in-the-lattice) says
what stays out of reach.

Numbers need no admission: a search under a prefix with digits offers the
numbers that the reading spells
([special-conversions.md](special-conversions.md#the-neural-lane)). A number
spelled in kana is accepted only where a word of the draft begins, because
`じゅうに` inside `あすじゅうに` (明日中に) spells twelve too. When the search
writes more digits than the model asked for, any objection to the added ones
counts, however small, and one that cannot be followed takes the number
back. `--no-admit` switches admitted words and numbers off.

**Left context.** The last 40 characters before the cursor go to the model.
The dictionary lane does not use them: guessing word classes from that text
makes its results worse.

**Key-value cache.** The scorer computes only from about the first token
that differs from the last sequence. In the model's prompt the reading comes
before the conversion, so after a key press the left context and the earlier
reading are reused, and the conversion is read again.

**The same answer, whatever was asked before.** llama.cpp picks its kernels by
the number of tokens in a batch, and they round differently: the same draft,
continued from a cached prefix or computed as a whole, had margins that were
0.2 apart in one case of twenty and 0.6 at most. Near a threshold that decides
whether an objection counts, so the first candidate of a few sentences in two
thousand depended on what had been typed before them. The scorer therefore
keeps only what it computed in batches for which the kernels are the same
ones: 8 to 63 tokens on x86-64, multiples of four up to 63 on ARM. Where fewer
tokens are new, up to seven cached ones (three on ARM) are computed again. An
answer is then the same to the bit with anything cached and on any number of
threads, though not on another kind of processor. The sizes belong to the
pinned llama.cpp: they are in
[`batches.rs`](../crates/tsubame-infer/src/batches.rs), and tests fail when
another version changes them.

**Overtime.** A verification starts no pass that would end after 300 ms, and
gives up one that is still running after 500 ms. What it has by then is a
conversion that the model has read only in part, and how far depends on how
busy the machine was. So the host pushes it and lets the loop go on from
there. The final result is the one that a verification without a limit would
have had, and it replaces the first (`NeuralOptions::overtime`).

* Overtime is for when nobody else needs the lane. The next kana, a request of
  another connection and a closed connection end it at once, and it does not
  begin while a request waits. A change of the user's data and private mode end
  it with the pass that is running.
* It ends 1.5 seconds after the key that asked for the verification. That is
  as long as the frontends look for an update after Space, which comes after
  that key: a later result would not be shown.
* It ends when the user opens the list of a phrase or moves its end, because a
  frontend changes nothing by itself after that.
* Whatever ends it before it is done, the first result stands.
* For the lane's rests only the first 500 ms count. A verification that did
  not finish one pass in them counts as one that ran out of time even if
  overtime brings its result, and overtime that reaches its end does not
  count.
* A live composition has none. Its display policy sets the time of each
  request and asks again.
* Nor has a sandboxed application's connection: nothing it sends reaches the
  lane at all.

**Across key presses.** Words of the last result that the model agreed with,
and that lie wholly before the point where the reading changed, are the
starting constraint of the next verification. That ends before the first
word that the model objected to and that stayed as it was, and it gives way
where the longer reading now has a dictionary word that reaches into what was
typed since ([live-conversion.md](live-conversion.md#an-answer-from-before-the-word-was-there)).
Refusals are remembered from one key press to the next only 12 kana or more
behind the cursor: nearer to it, the next kana may make the word possible.

**The same sentence, the same conversion.** The model has mostly agreed with
the beginning of a sentence by the time its last kana is typed, so its answer
is there before Space. But where the loop ends can depend on where it starts,
and which of the readings on the way were verified depends on how fast the
user typed. So the same long sentence came out differently now and then. A
verification in which earlier readings had a say is therefore done a second
time in overtime, from the dictionary's draft (`Verifier::verify_afresh_on`),
and if that ends elsewhere, its result replaces the first.

* The two differ for one sentence in nine (236 of the 2,167 of KNB dev, with
  every kana verified on the way). The second is the right one no less often:
  1,247 sentences against 1,236, and 174 against 172 of the 200 of
  AJIMEE-Bench.
* The model computes 12 to 17% more while a sentence is typed. It reads no
  draft twice for one reading, and the next kana interrupts it.
* Starting every verification from the dictionary's draft would cost no second
  one, but its answer comes later. With one inference thread and Space 150 ms
  after the last key, the conversion on screen then changed for 18 of 54
  sentences of 40 kana and more, and for 4 of them as it is.
* A live composition is verified once. The words the model confirmed are on
  screen there, and to keep them there is worth more.

What is on screen changes once at the most after Space: a first result that is
found after it waits for the last one, and is shown only if none comes
(`Conn::deliver_verified`).

A sentence can still come out differently on a machine that is too slow or too
busy for the model: if the lane rests, the dictionary's conversion stays, and
if a verification is not done after 1.5 seconds, what it had found at first.

**Off the path of a key press.** `Lane` runs the verifier on a thread of its
own. A new request replaces one that is still waiting and stops a pass that
is running.

**Not in the caller's address space.** The loop talks to the model through a
trait of two calls whose arguments and results are plain data. In the host
the calls travel to the inference process (`RemoteScorer`); in the
command-line tool the model is in the same process, and the loop is the same
code.

**One instruction level per build.** llama.cpp is compiled for one level of
CPU instructions, chosen at build time, and without a GPU backend, because
the model's process may only compute.
