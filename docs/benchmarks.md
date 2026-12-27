# Benchmarks

What tsubame's accuracy, learning, latency and start-up measure, and how to
read each number. The figures are those of **tsubame 0.5.2**, measured in CI
on GitHub's standard hosted runners: virtual machines with four logical cores
and no GPU, shared with others. Accuracy does not depend on the machine.
Times do: read them as orders of magnitude, and run the benchmark on your own
hardware rather than trusting a table. Each table of times names the
processor that the benchmark reported. None of the figures is from a Mac.

The evaluation sets are described in [evaluation.md](evaluation.md), and the
limits that make CI fail in [ci.md](ci.md).

```sh
cargo build --release
target/release/tsubame bench accuracy --data data/ajimee/evaluation_items.json
target/release/tsubame bench latency  --data data/ajimee/evaluation_items.json
```

The benchmarks of the neural lane need the build and the model from
[development.md](development.md#with-the-neural-lane), and those that end in
`--through-host` need `tsubame-host` beside the command-line tool
(`cargo build --release` builds both).

## Accuracy

[AJIMEE-Bench](https://github.com/azooKey/AJIMEE-Bench) (`JWTD_v2/v1`) has 200
sentences, half of them with text before the cursor. An item is right when the
best candidate is exactly one of the accepted outputs.

| Engine | Top-1 | Top-10 | Mean CER |
| --- | --- | --- | --- |
| Dictionary lane alone | **54.0%** (108; 47.1–60.8) | 86.5% (173) | 6.32% |
| With verification | **87.5%** (175; 82.2–91.4) | 93.0% (186) | 1.57% |

* With 200 items the 95% interval is about ±7 points. Small differences on
  this set are noise.
* The dictionary lane does not use the text before the cursor for scoring:
  guessing the class of the word there from its text makes that half of the
  set slightly worse. The model does use it.

## Accuracy on the larger evaluation set

AJIMEE-Bench is too small to develop against. For that there is a set of
4,068 sentences derived from the
[KNB corpus](https://nlp.ist.i.kyoto-u.ac.jp/kuntt/) (blog articles with
hand-checked readings, BSD-3-Clause), split by author into a dev half for
tuning and a held-out half for confirming:

```sh
target/release/tsubame bench derive --knbc data/knbc/KNBC_v1.0_090925_utf8/corpus1 --output data/eval
target/release/tsubame bench accuracy --data data/eval/knbc-dev.json
```

| Dictionary lane alone | Items | Top-1 (95% interval) | Top-10 | Mean CER |
| --- | --- | --- | --- | --- |
| KNB dev | 2,167 | **46.5%** (44.4–48.6) | 76.5% | 6.25% |
| KNB held-out | 1,901 | **49.9%** (47.6–52.1) | 81.3% | 5.48% |

The report also breaks results down by length, topic and content, sorts
failures into kinds, and compares two runs item by item (`--dump`,
`--baseline`), which is how a one-point change is told from noise.
[evaluation.md](evaluation.md) has the derivation rules, what goes wrong and
the limits of the measure.

## Accuracy with the neural lane

The same sets with `zenz-v3.2-small` verifying every draft, at the default
settings, each sentence converted at once:

| Set | Dictionary lane | With verification (95% interval) | Fixed / broken | Mean CER |
| --- | --- | --- | --- | --- |
| AJIMEE-Bench (200) | 54.0% (108) | **87.5%** (175; 82.2–91.4) | 69 / 2 | 6.32% → 1.57% |
| KNB dev (2,167) | 46.5% (1,007) | **57.7%** (1,251; 55.6–59.8) | 287 / 43 | 6.25% → 4.51% |
| KNB held-out (1,901) | 49.9% (948) | **61.1%** (1,162; 58.9–63.3) | 264 / 50 | 5.48% → 4.07% |

"Fixed / broken" counts the sentences that were wrong and became right, and
the reverse, against the dictionary lane on the same items. All three
differences are far outside chance (exact sign test).

```sh
target/release/tsubame bench accuracy --data data/eval/knbc-dev.json --dump before.tsv
target/release/tsubame bench accuracy --data data/eval/knbc-dev.json --neural --baseline before.tsv
```

* **The sets disagree about the size of the gain, and the smaller gain is the
  safer estimate.** AJIMEE-Bench's sentences come from Wikipedia, which is in
  the training data of the zenz models; a model does better on text like what
  it has seen. The KNB set is blog text written for a corpus.
* **The gain holds on text that was not used for tuning.** The settings were
  chosen on the dev half. The held-out half runs in CI on `main` only, and
  only its totals are printed.
* **Most of what is left on the KNB set is spelling, not word choice.** With
  verification, failures where the output is another word or another
  segmentation fall from 450 to 192. Failures that differ from the author's
  text only in spelling stay about as many (674 and 696), because a sentence
  whose wrong word is fixed often still differs in spelling. The model has
  habits of its own (it tends towards `時`, `綺麗`, `全て` where these authors
  wrote kana). [Right up to spelling](#right-up-to-spelling) is the score that
  does not count this.
* **The dictionary is not the limit.** With a stand-in for the model that
  always prefers an accepted output (`--oracle`), 99.5% of AJIMEE-Bench and
  99.3% of KNB dev are right. Of the 916 KNB dev sentences that stay wrong
  with the real model, 21 have no path through the lattice, 820 are ones
  where the model itself would not write the reference, and 75 are ones where
  it would, but objects to the draft by less than the margin.
* **Near-ties are left alone.** An objection of the model below a margin is
  not followed: following every one breaks far more drafts that were right
  without making more sentences right
  ([architecture.md](architecture.md#the-neural-lane)). The names of the
  dictionary need a surer objection still, and a person's full name is almost
  never rewritten ([evaluation.md](evaluation.md#names-the-dictionary-has)).
* **The near-ties are where the marks of live conversion come from**
  ([live-conversion.md](live-conversion.md#unsure-phrases)). The report's
  section "unsure phrases" says, for each threshold, how many phrases would
  be marked and how many of those are wrong. As shipped, KNB dev gets 8.3
  marks per 100 sentences; 43.3% of the marked phrases are wrong, against
  8.4% of the others.
* A word the dictionary lacks is admitted in 5 of the 2,167 KNB dev results
  and 2 of the 200 AJIMEE-Bench ones.

## Right up to spelling

Each KNB sentence has one reference: the text its author wrote. Where the
author wrote `おいしい` and the engine `美味しい`, top-1 counts the sentence
wrong, though a reader would not call it a mistake. So `bench accuracy`
reports a second score under top-1: the share of sentences whose first
candidate is an accepted output, or writes the same words as one in another
acceptable spelling.

| Set | Dictionary lane: top-1 | right up to spelling | With verification: top-1 | right up to spelling |
| --- | --- | --- | --- | --- |
| KNB dev (2,167) | 46.5% | **72.4%** (1,569) | 57.7% | **85.4%** (1,850) |
| KNB held-out (1,901) | 49.9% | **73.7%** (1,401) | 61.1% | **85.5%** (1,626) |
| AJIMEE-Bench (200) | 54.0% | 59.0% (118) | 87.5% | 88.0% (176) |

Top-1 stays the headline. AJIMEE-Bench lists several accepted spellings per
item already, so it is still compared by top-1; the second line is printed for
it too, but CI sets no limit on it.

### The rule

The rule is mechanical (no list of words that may be written either way)
and errs towards calling a sentence wrong. For a sentence that is not exactly
right, it takes the cheapest path through the dictionary's lattice of the
sentence's reading that spells the output, and the same for each accepted
output. A text that no path spells is wrong. The two paths are compared
stretch by stretch, cut where both have reached the same point of the
reading, so each stretch stands for the same sounds on both sides. Every
stretch where the two differ must pass one of these:

1. **Width and kana script.** The same once full-width letters, digits and
   symbols are made half-width, katakana is made hiragana and `ヶ`, `ヵ` are
   read as `か`: `ＣＭ`/`CM`, `ユリ`/`ゆり`, `ヶ月`/`か月`.
2. **Numbers.** Both are a number and nothing else, of the same value, in
   digits of either width or in kanji numerals: `2`/`二`, `２０２６`/`二千二十六`.
3. **A number and a counter.** The same number, in digits on at least one
   side, followed by the same text, which starts with one of 52 counters
   (`年`, `月`, `日`, `時間`, `分`, `回`, `人`, `個`, `つ`, `本`, `円`, `倍`, …):
   `2時間`/`二時間`, `3回`/`三回`. `分` counts only where the side in digits
   reads it `ふん` or `ぷん` (`十分` read `じゅうぶん` is another word). `時`,
   `番` and `杯` alone are not counters, because `一時`, `一番` and `一杯`
   are also words.
4. **Kana for the kanji of one word.** One side is a single word of the
   dictionary that contains kanji, and the other writes its kanji, wholly or
   in part, in hiragana: `美味しい`/`おいしい`, `最も`/`もっとも`,
   `子供`/`子ども`, `取れ`/`とれ`. Where the hiragana side is several words,
   each place between them must fall where the kanji word can be cut without
   splitting a run of kanji, with both halves spelling their part of the
   reading: `お煎餅`/`お|せんべい` and `次に`/`つぎ|に` pass, `使用`/`しよ|う`
   and `東京都`/`東京|と` do not. Kana written out on one side and left out on
   the other next to kanji they share passes too (`行う`/`行なう`,
   `取扱い`/`取り扱い`).

Never accepted: kanji against other kanji, even for the same word
(`町`/`街`, `聞く`/`聴く`); katakana against kanji (`ダメ`/`駄目`);
hiragana for two or more words written with kanji (`なんか`/`何か`,
`ほんの`/`本の`); digits inside a word (`1緒`); other symbols and letters.
The code is in `crates/tsubame-cli/src/bench/spelling.rs`, with a test for
each case above. The dump (`--dump`) has a column `spelling` (1 or 0), and
`--baseline` counts the sentences fixed and broken up to spelling as well.

### How often it is wrong

The rule sees readings, not meanings. It accepts some sentences a reader
would not: another word of the same reading (the author wrote `え` and the
engine `絵`, `いった` and `言った`), which looks to it like `とき` and `時`.
And it misses acceptable spellings: variant kanji (`町`/`街`), katakana for
kanji, hiragana for two words, compounds with one part in kana
(`なべ料理`/`鍋料理`), `ヶ所`/`箇所`.

Samples of what it accepts beyond top-1 on KNB dev were read and labelled **by
an AI model, in two passes, not by a human annotator**: about 1 point of the
score with verification is such false accepts, and 3 to 4 points in the
dictionary lane, which picks the wrong homophone more often. Read the score as
a floor with that much in it, and compare two runs with `--baseline`, as for
top-1.

## Learning from commits

There is no log of anyone's typing to test learning with. The KNB set names
the author of every sentence and keeps each author's sentences in the order
they were written, which is enough to play a user: convert the author's next
sentence, score it, then commit the author's own text for it, as a user who
corrects the converter would, and go on. Every sentence is scored before it is
committed, and the run without learning scores the same items.

```sh
target/release/tsubame bench learning --data data/eval/knbc-dev.json
```

KNB dev, 2,167 sentences by 39 authors, dictionary lane alone:

| | Top-1 | Fixed | Broken | Net |
| --- | --- | --- | --- | --- |
| No learning | 46.5% (1,007) | | | |
| Learning | 49.9% (1,081) | 107 | 33 | **+3.4 points** |
| Learning, and the class of the last committed word as context (what the host does) | 49.7% (1,076) | 107 | 38 | +3.2 points |

| Sentences the author had committed before | Sentences | Authors | No learning | With learning and the class | Net |
| --- | --- | --- | --- | --- | --- |
| 0–9 | 388 | 39 | 44.8% | 46.4% | +1.5 points |
| 10–49 | 1,021 | 38 | 43.7% | 46.9% | +3.2 points |
| 50–199 | 398 | 7 | 49.0% | 53.8% | +4.8 points |
| 200 and more | 360 | 1 | 53.3% | 56.4% | +3.1 points |

With verification, through the engine host (each author's sentences in order,
commits teaching it):

| | Top-1 | Against | Fixed | Broken | Net |
| --- | --- | --- | --- | --- | --- |
| Dictionary alone | 46.3% (1,004) | | | | |
| Learning | 49.7% (1,076) | dictionary alone | 105 | 33 | +3.3 points |
| Verification | 57.8% (1,252) | dictionary alone | 291 | 43 | +11.4 points |
| Verification and learning | **59.7%** (1,294) | verification | 73 | 31 | +1.9 points |

* Learning can only repeat a correction the user has made before, and most
  mistakes in histories this short are first occurrences. The gain still grows
  where the data ends: only seven authors have more than 50 sentences, and the
  last row of the second table is one person.
* The authors wrote these sentences without tsubame. A reference text is a
  cleaner teacher than a person picking from a candidate list.
* Verification and learning together are better than either. Much of what
  learning fixes the model fixes too, so learning adds less on top of it.
* The class of the last committed word, as context, neither helps nor hurts
  (`tsubame bench context`: 21 sentences fixed and 23 broken when sentences
  are committed in two halves).

What is remembered, why, and how a wrong commit is taken back (`bench
learning --recover`) are in [learning.md](learning.md).

## Reverse lookup (reconversion)

Reconversion needs the reading of text that is already written. `tsubame bench
reverse` reads the text of every KNB dev item back and compares the result
with the reading its author typed: **85.3%** of the readings are exactly right
(1,848 of 2,167), with 0.99% of their characters wrong. A whole reconversion
took 126 µs at p50 and 366 µs at p95 (AMD EPYC 9V74).
[reconversion.md](reconversion.md) has the details.

## Latency

Measured by `tsubame bench latency` on the 200 AJIMEE-Bench readings (5 to 117
kana, median 22), on an AMD EPYC 9V74 with the full dictionary (74.7 MiB,
1,455,517 entries). "One keystroke" is a romaji key going through the composer
and an incremental conversion, which is what happens while the user types;
"full conversion" converts a reading with nothing cached.

| Call | Reading | p50 | p95 | p99 |
| --- | --- | --- | --- | --- |
| Full conversion, best candidate | 1–10 kana | 12.9 µs | 21.5 µs | 24.6 µs |
| | 11–20 kana | 25.5 µs | 35.4 µs | 40.1 µs |
| | 21–30 kana | 44.2 µs | 56.7 µs | 64.1 µs |
| | 31–60 kana | 73.1 µs | 109.7 µs | 119.3 µs |
| | 61+ kana | 129.9 µs | 207.6 µs | 225.9 µs |
| One keystroke (incremental) | 1–10 kana so far | 1.4 µs | 3.8 µs | 5.1 µs |
| | 11–20 kana so far | 2.2 µs | 4.5 µs | 5.6 µs |
| | 21–30 kana so far | 2.8 µs | 5.3 µs | 7.1 µs |
| | 31–60 kana so far | 4.0 µs | 6.7 µs | 8.4 µs |
| | 61+ kana so far | 5.8 µs | 8.7 µs | 11.4 µs |
| 10 candidates, reading already typed | all lengths | 40.4 µs | 119.8 µs | 191.6 µs |
| Re-search under a prefix constraint | all lengths | 23.1 µs | 91.2 µs | 127.1 µs |

| Cold start | |
| --- | --- |
| Open the dictionary (map and header check) | 18.4 µs |
| First conversion in the process | 283.1 µs |
| Process launch to first result (p50 of 20 launches) | 1.24 ms |

The goal is a p95 under 2 ms for readings of up to 30 kana. Here it was
51.7 µs for a full conversion and 4.5 µs for a keystroke. The benchmark prints
the machine it ran on and whether the goal was met there.

Cold start is measured with the dictionary file already in the operating
system's page cache. The first launch after a reboot also pays for reading the
touched pages from disk, which this benchmark cannot measure without
privileges.

## Latency with the user's data

`bench latency` repeats the measurements with a session that has the user's
data, and times commits, which is where learning happens. The data is made to
be in the way, not to be typical: a user dictionary of 9,870 entries, 1,107 of
them pieces of the benchmark's own readings, 369 learned pairs of reading and
spelling, and 1,251 entries of input history. All columns are from the run
above; p95 for readings of up to 30 kana:

| | No user data | Empty user data (a new user) | The user data above |
| --- | --- | --- | --- |
| Full conversion | 51.7 µs | 55.6 µs | **62.4 µs** |
| One keystroke | 4.5 µs | 5.8 µs | **5.4 µs** |
| One keystroke and five suggestions | 7.1 µs | 8.1 µs | **7.9 µs** |

Differences of a microsecond are the noise of one run. To see a small change
in speed, compare two builds on one machine, in turn: two CI runs are on
different machines.

A commit is not a keystroke, but it is on the typing path. It searches once
more for the committed text, and when that was not the first candidate it
adjusts weights and searches again, a few times at most. It never touches the
disk; the host's saving thread does that.

| Commit of a whole reading | p50 | p95 | p99 | max |
| --- | --- | --- | --- | --- |
| The first candidate (nothing to learn) | 44.5 µs | 167.2 µs | 223.7 µs | 269.9 µs |
| Another candidate (the session learns) | 78.7 µs | 324.4 µs | 454.9 µs | 1.45 ms |

**The settings program's lists.** With the learning store at its limit of
20,000 lessons, a page of 1,024 lessons ([覚えたこと](user-data.md#seeing-what-was-learned))
takes about 0.5 ms, a page of a search 1.3 ms, the whole list in pages
17.4 ms, and forgetting one lesson 28 µs.

## Latency of a candidate list with special conversions

The stage that adds number forms, dates, symbols and the rest
([special-conversions.md](special-conversions.md)) runs only when a list of
candidates is asked for, not while typing. `bench latency` asks for the same
ten candidates with the stage and without it, in turn: for the 200 sentences,
to which the stage adds nothing, 40.4 against 35.5 µs at p50; for twenty
readings it does add to (`100えん`, `きょう`, `やじるし`, a calculation, …),
28.1 against 12.0 µs.

## Latency through the engine host

`bench latency` ends by starting a real `tsubame-host` process, connecting to
it the way a frontend does, and typing the same readings through it. One
keystroke is then a request and a reply across the process boundary.
`tsubame bench ipc` runs only this part. What an application takes to draw the
text is not in these times, and neither is the model: how long a verified
conversion takes is measured on its own, in one process and on another
processor ([Time to a verified result](#time-to-a-verified-result)).

| Call (Unix domain socket, AMD EPYC 9V74) | p50 | p95 | p99 |
| --- | --- | --- | --- |
| Empty round trip (a request answered without converting) | 27.7 µs | 30.6 µs | 41.6 µs |
| One keystroke through the host | 36.8 µs | 46.7 µs | 54.1 µs |
| The same keystrokes in one process | 2.7 µs | 6.2 µs | 8.3 µs |
| One keystroke with live conversion on | 43.6 µs | 60.6 µs | 71.1 µs |
| One keystroke with suggestions | 39.4 µs | 49.9 µs | 58.0 µs |
| 10 candidates, reading already typed | 89.2 µs | 189.0 µs | 263.0 µs |
| A phrase's list: the first page of 64 | 332.7 µs | 951.5 µs | 1.43 ms |
| its second page (the host makes the rest of the list once) | 1.15 ms | 2.14 ms | 2.70 ms |
| every later page | 36.2 µs | 50.7 µs | 58.3 µs |

The process boundary costs about 34 µs per keystroke here, nearly all of it
the round trip itself: more than ten times the conversion it carries, and far
below the 2 ms goal. Over the named pipe on Windows, with a dictionary of 13
entries so that conversion costs next to nothing, a round trip took 49.3 µs
and a keystroke 61.2 µs at p50 (66.6 and 83.3 µs at p95;
`AMD64 Family 25 Model 1`).

## Host start-up

The engine host converts nothing until it has verified the whole dictionary:
the checksum of every byte, the reading trie, every entry, the tables
(metadata, symbols and emoji by reading, postal codes) and the index of
reverse lookup. The parts do not depend on each other, so the host runs them
at the same time on three threads (the checksum; the trie, the entries and the
tables; the reverse index) and converts once every one has passed. The index
that suggestions search by beginning of reading
([suggestions.md](suggestions.md)) is built in the second lane, once the trie,
the entries and the tables have passed (it walks the trie). The host's log has
the time of each part.

`tsubame bench ipc --starts 5`, with the shipped dictionary (74.7 MiB):

| Five starts | Linux (AMD EPYC 9V74) | Windows, the installed host (`AMD64 Family 25 Model 1`) |
| --- | --- | --- |
| Launch until it converts | 56.2 to 62.4 ms | 84.6 to 95.5 ms |
| of which verifying, the parts at the same time | 54.0 to 60.1 ms | 73.3 to 84.1 ms |
| checksum | 5.8 to 8.2 ms | 30.9 to 35.6 ms |
| reverse index | 25.7 to 30.6 ms | 64.4 to 78.5 ms |
| Reference: one pass of FNV-1a over 64 MiB on each of three threads | 73.5 to 73.9 ms | 84.0 to 85.3 ms |
| Fastest start divided by the reference; the CI limit | 0.76; 1.3 | 1.01; 1.5 |

**The limit.** CI fails if the fastest of five starts takes longer than a
multiple of a fixed piece of work timed in the same process just before each
start. That work does not grow with the dictionary, so a larger dictionary, or
more work in front of the first conversion, raises the ratio on a slow runner
as on a fast one; and it runs on as many threads as the start, so other
programs that take processors away slow both. [ci.md](ci.md#the-hosts-start-up)
says what the checks cannot see.

A frontend that connects before the host is ready is told that the engine is
warming up; the keys typed meanwhile are kept and turned into kana once the
host can convert ([windows-frontend.md](windows-frontend.md)). The user's data
is loaded before the first conversion too. CI starts the host with none, so
how long a large user dictionary or a full learning file takes there is not
measured.

## Time to a verified result

What the user feels is the time from a key to the moment the verified
conversion for that key is available. `tsubame bench typing --neural` types 60
AJIMEE-Bench sentences key by key in romaji, as a frontend would, and verifies
after every key that produces new kana (Intel Xeon 6975P-C, CPU only):

| Kana typed so far | Keys | p50 | p95 | max |
| --- | --- | --- | --- | --- |
| 1–10 | 556 | 20.3 ms | 31.9 ms | 68.8 ms |
| 11–20 | 432 | 26.1 ms | 41.6 ms | 358.4 ms |
| 21–30 | 283 | 34.6 ms | 47.9 ms | 74.3 ms |
| 31–60 | 362 | 54.3 ms | 69.3 ms | 151.7 ms |
| 61+ | 49 | 66.9 ms | 79.5 ms | 89.2 ms |
| all | 1,682 | **31.8 ms** | **64.4 ms** | 358.4 ms |

82.5% of the keys are verified within 50 ms and 99.8% within 100 ms. The
runners' processors differ, and these times with them.

| Key-value cache (first 15 sentences) | p50 | p95 | Tokens evaluated per key |
| --- | --- | --- | --- |
| Reused | 34.9 ms | 70.1 ms | 24.6 |
| Not reused | 79.0 ms | 226.2 ms | 90.4 |

Reuse does not get a keystroke down to a few tokens: in the prompt of the zenz
models the reading comes before the conversion, so a new key changes the
reading, and the conversion after it has to be read again. What survives is
the left context, the reading typed so far, and everything within one
verification.

| Keystroke path, one key every 120 ms | p50 | p95 | p99 |
| --- | --- | --- | --- |
| Lane idle | 41.0 µs | 67.3 µs | 80.1 µs |
| Lane verifying on its own thread | 46.8 µs | 78.3 µs | 100.8 µs |

The keystroke path here is the composer, the dictionary conversion and handing
the request to the lane. It never waits for the model. At that typing speed
all 373 verified results arrived while they were still current.

Converting a whole sentence at once took a median of 68 ms (p95 200 ms) on
AJIMEE-Bench and 101 ms (p95 249 ms, at most 3.7 s) on KNB dev: time grows
with the length of the text times the number of passes, and the limit is on
passes. A frontend that converts long text at once should set the time budget.

No GPU backend is measured anywhere. To compare another machine:

```sh
target/release/tsubame bench typing --data data/ajimee/evaluation_items.json \
    --neural --items 60 --cache-items 15 --paced-items 10
```

## What the typist sees

A second lane means text on screen can change after it was shown. How much of
that a typist sees depends on the display policy
([live-conversion.md](live-conversion.md)), and `tsubame bench typing`
measures it: the sentences are typed on a virtual clock, the policy decides
what is on screen after every key, every result and every timer, and the
displays are compared. The model's answers are the real ones; how long they
take is a parameter (fitted to a four-core runner), so the counts do not
depend on the speed of the machine. The typing is simulated.

60 AJIMEE-Bench sentences, one key every 120 ms. A *rewrite* is a display in
which text that was already shown converted is replaced by other text; kana
turning into its conversion for the first time is not one.

| Display policy | Rewrites per 100 kana | of which starting 10+ characters back | Mean reach (characters) | Median time until a character is shown converted | Wrong text on screen (share of time) | Sentences right at the end |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `raw`: both lanes as they come | 95.9 | 41.32 | 11.5 | 0 ms | 6.6% | 50 |
| `held`: drafts kept to the verified words | 47.2 | 0.29 | 1.6 | 0 ms | 5.4% | 50 |
| `eager`: everything at once, corrected afterwards | 42.1 | 0.11 | 1.6 | 0 ms | 5.3% | 52 |
| **`steady`** (default): a word converts when the next is begun, as the model read it | 6.5 | 0.11 | 2.7 | 350 ms | 3.4% | 52 |
| `calm`: two words behind the cursor | 0.9 | 0.11 | 5.4 | 720 ms | 1.8% | 52 |

Shown as they come, the two lanes fight: every key brings back the
dictionary's wrong homophone and the verification corrects it again, eleven
characters behind the cursor on average. Holding the drafts to what was
already verified confines the changes to the last word or two. Most of what is
left is the word at the cursor being converted before it is finished; the
default policy leaves that word in kana until the next one is begun. The
dictionary lane alone gets 30 of the 60 sentences right.

```sh
# Dictionary lane only; add --neural for the model, --policy to choose.
target/release/tsubame bench typing --data data/ajimee/evaluation_items.json --items 60
```

## Through the engine host

A frontend gets the neural lane through the engine host, and the host gets it
from the inference process, so the same things are measured again across both
boundaries: the benchmark starts `tsubame-host`, which starts `tsubame-infer`,
and types as a frontend does.

```sh
target/release/tsubame bench typing   --data data/ajimee/evaluation_items.json --through-host
target/release/tsubame bench accuracy --data data/eval/knbc-dev.json --through-host
target/release/tsubame bench learning --data data/eval/knbc-dev.json --through-host
```

The figures are with the host's defaults: half the processors as inference
threads, at most four (two on these runners), and at most 500 ms until the
first result of a verification.

**Start-up.** The host accepts connections after a few milliseconds and
converts with the dictionary as in [Host start-up](#host-start-up); it does not
wait for the model. Conversions are also verified after 639 to 661 ms on Linux
(Intel Xeon 6975P-C, three starts) and about 0.9 s on Windows
(`AMD64 Family 25 Model 1`, two starts). About 0.3 s of that is the SHA-256 of
the 74 MB model file. It is computed on every start: it is off the path of any
key, and a cache of "this file was fine" would be one more thing to get wrong.
The rest is one pass over a long sentence on each thread count the process may
use, to start on the fastest.

**Memory.**

| | Linux | Windows |
| --- | --- | --- |
| Engine host, with the full dictionary mapped | 84 to 85 MiB | 89 MiB |
| Inference process | 108 to 112 MiB | about 100 MiB |

**Key to verified result**, each key waiting for its update:

| | p50 | p95 | max |
| --- | --- | --- | --- |
| Linux, Intel Xeon 6975P-C, 60 sentences | 30.5 ms | 60.1 ms | 95.7 ms |
| Linux, AMD EPYC 7763, 2 inference threads, 20 sentences | 40.8 ms | 82.7 ms | 122.3 ms |
| the same with 1 inference thread | 72.6 ms | 141.0 ms | 174.0 ms |
| the same with 4 inference threads | 40.4 ms | 79.4 ms | 138.1 ms |
| Windows, `AMD64 Family 25 Model 1`, 10 sentences | 49.8 ms | 102.9 ms | 132.4 ms |

Four threads are no faster than two on four cores.

**The keystroke path while the model works.** A key through the host and its
best candidate back took 64.7 µs at p50 and 148.8 µs at p95 while the lane was
verifying, against 33.5 and 48.3 µs on a connection without it. It never waits
for the model.

**When the processor is wanted elsewhere.** Eight sentences at one key every
120 ms, with busy threads of ordinary priority beside the lane on four logical
cores (Intel Xeon 6975P-C, Linux). The busy threads count the work they get
done while a connection with the lane is typed on, as a share of their work
while the same keys go to a connection without it:

| Busy threads | Keys verified before the next key | Busy threads' work |
| --- | --- | --- |
| 0 | 100% | |
| 2 | 71.9% | 99.8% |
| 3 | 71.5% | 99.8% |
| 4 | 3.4% | 96.4% |

On Windows it takes more: with four busy threads 70.9% of the keys were
verified before the next key, and the busy threads got 84.9% of their work done
(five sentences, one run).

The lane gives way to the user's programs. The inference process times its own
passes and computes with as many threads as are fast at the moment, down to
one ([`threads.rs`](../crates/tsubame-infer/src/threads.rs)); a stopped pass
keeps what was cached before it; a verification starts no pass that is
expected to end after its time; and when verifications do not fit their time
the lane rests for a few seconds and tries again. With every core busy, a
thread at the low priority the lane has on Linux gets about a tenth of a core,
so few keys are verified in time and the results come when the typist pauses.
A higher priority would verify more and take more from the user's programs.
These shares vary a good deal from runner to runner.

**Accuracy through the host** is the accuracy in one process: 87.5% on
AJIMEE-Bench and 57.7% on KNB dev, with the same first candidate for every
sentence. CI compares the two sentence by sentence and fails on any
difference. Typed key by key instead of set at once, all of the 60 sentences
end as the same text, because a result that earlier readings had a say in is
looked into once more
([The same sentence, the same conversion](architecture.md#the-neural-lane)).
