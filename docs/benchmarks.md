# Benchmarks

What tsubame's accuracy, learning, latency and start-up measured, on which
runner, and how to read each number. Every figure names the CI run or
machine it came from; the limits that make CI fail are in [ci.md](ci.md),
and the evaluation sets are described in [evaluation.md](evaluation.md).
(This was the top-level README's *Benchmarks* section until December 2026;
the figures are the ones recorded when each change was made.)

Both benchmarks run from the CLI and in CI on every pull request. The latency
benchmark also times keystrokes through the engine host if `tsubame-host` has
been built (`cargo build --release` builds both).
The neural lane's benchmarks need the build and the model from
[With the neural lane](development.md#with-the-neural-lane); CI runs them on pushes to
`main`, every night, and on a pull request's branch when it is asked to
([CONTRIBUTING.md](../CONTRIBUTING.md)), and fails them at the limits listed in
[`docs/ci.md`](ci.md).

```sh
cargo build --release
target/release/tsubame bench accuracy --data data/ajimee/evaluation_items.json
target/release/tsubame bench latency  --data data/ajimee/evaluation_items.json
```

## Accuracy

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

## Accuracy on the larger evaluation set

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
spelling (`色々` for `いろいろ`), which no engine can fully match. The
second score, [right up to spelling](#right-up-to-spelling), counts most of
those as right: 72.4% on dev.
[`docs/evaluation.md`](evaluation.md) has the sources that were
considered, the derivation rules, the error analysis and the limits of the
measure. CI fails if dev accuracy drops below 46%.

## Accuracy with the neural lane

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
test). Later changes are listed below; since the latest of them (TSU-124),
KNB dev is 57.8% (1,252; 288 fixed, 43 broken against the dictionary lane)
and 85.4% [right up to spelling](#right-up-to-spelling) (1,851), and
AJIMEE-Bench 87.0% (174; 68 fixed, 2 broken) and 87.5% right up to spelling
(175), in the CI runs of its pull request.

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
  this without knowing the writer; [right up to
  spelling](#right-up-to-spelling) is the score that does not count it.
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
  added [special conversions](special-conversions.md). Since TSU-124 it is
  99.4% on KNB dev and 99.5% on AJIMEE-Bench, 14 and 1 sentences without a
  path: [gaps in the lattice](accuracy-analysis.md#gaps-in-the-lattice).)
* **Near-ties are left alone** (see [The neural lane](architecture.md#the-neural-lane)). With
  every disagreement acted on, as in Zenzai, KNB dev was 56.0% with 328 fixed
  and 121 broken in an earlier CI run of the same pull request: the same
  accuracy within noise, but two and a half times as many drafts that were
  right and became wrong.
* **The names of the dictionary need a surer objection** (TSU-117; see
  [The neural lane](architecture.md#the-neural-lane)). An objection against
  a word that the dictionary has only as the name of a place, an
  organisation or a thing is acted on from a margin of 3: KNB dev 57.7%
  (1,250, against 1,244 without the rule; 6 fixed, none broken), and 85.3%
  right up to spelling (1,849 against 1,845; the same 6 fixed, 2 broken),
  AJIMEE-Bench and the IT loanwords unchanged
  ([the sweep](accuracy-analysis.md#names-the-dictionary-has)).
* **Six sentences that no path could write** (TSU-124): the dictionary has
  `々` where Mozc writes a kanji twice (`赤々`), and the lane admits a voiced
  word after a word the model wants (`夜駆け`) and a kanji with `々`. With
  the model, KNB dev 57.8% (1,252 against 1,250; the two `赤々`) and 85.4%
  right up to spelling (1,851 against 1,849), AJIMEE-Bench 87.0% (174
  against 173: `夜駆け`) and 87.5% (175), nothing broken
  ([gaps in the lattice](accuracy-analysis.md#gaps-in-the-lattice)).
* **The near-ties left alone are where the marks of live conversion come
  from** ([live-conversion.md](live-conversion.md#unsure-phrases)). The
  report ends with a section "unsure phrases": for each threshold of the
  margin, with and without spelling near-ties, how many phrases would be
  marked, how many of those are wrong, how many wrong phrases are marked,
  and in how many sentences the alternative at a mark gives the reference;
  then the objections the loop could not follow, and the shipped choice
  (`default`). On KNB dev the shipped choice marks 8.4 phrases per 100
  sentences, 43.6% of them wrong, against 8.4% of the phrases without a
  mark (CI's `neural lane (ubuntu-latest)` job; its limits are in
  [ci.md](ci.md)).
* Admitting words the dictionary lacks was used in 16 of the 2,167 KNB results
  and 7 of the 200 AJIMEE-Bench ones (numerals, mostly). Numerals no longer
  need it (see [The neural lane](architecture.md#the-neural-lane)): in the CI run of the pull
  request that moved them into the core's search it was used in 5 and 1, with
  the same 173 of 200 on AJIMEE-Bench and 1,244 against 1,243 of 2,167 on KNB
  dev (the two runs were on different processors, and one sentence is within
  what that alone changes).
* CI fails if accuracy with verification drops below 78% on AJIMEE-Bench or
  53% on KNB dev (in the runs that measure the lane: on `main`, every night
  and on demand; [`docs/ci.md`](ci.md) has every limit).

## Right up to spelling

Each KNB sentence has one reference: the text its author wrote. Where the
author wrote `おいしい` and the engine `美味しい`, top-1 accuracy counts the
sentence wrong, though a reader would not call it a mistake. With
verification, about four in five of the KNB dev failures are of this kind
([accuracy-analysis.md](accuracy-analysis.md#what-is-wrong-by-cause)). So
`bench accuracy` reports a second score under top-1: the share of sentences
whose first candidate is an accepted output, or writes the same words as one
in another acceptable spelling.

```text
top-1 accuracy         57.4%  (1244/2167)  95% CI 55.3-59.5
                                           95% CI 52.2-61.1  (resampling the 39 authors/documents)
right up to spelling   85.1%  (1845/2167)  95% CI 83.6-86.6
                                           95% CI 83.3-86.8  (resampling the 39 authors/documents)
```

Top-1 stays the headline and keeps its limits. AJIMEE-Bench lists several
accepted spellings per item already, so it is still compared by top-1; the
second line is printed for it too, but CI sets no limit on it.

| Set | Dictionary lane: top-1 | right up to spelling | With verification: top-1 | right up to spelling |
| --- | --- | --- | --- | --- |
| KNB dev (2,167) | 46.5% | **72.3%** (1,567) | 57.4% | **85.1%** (1,845) |
| AJIMEE-Bench (200) | 54.0% | 59.0% (118) | 86.5% | 87.0% (174) |
| IT loanwords (38) | 97.4% | 97.4% (37) | 100% | 100% (38) |
| Special readings (25) | 28.0% | 44.0% (11) | 40.0% | 48.0% (12) |

From the CI runs of the pull request that added the score:
[50122389940](https://github.com/tattsun/tsubame/actions/runs/50122389940)
(`-f measure=both`, an AMD EPYC 7763 for the model) and
[50122407988](https://github.com/tattsun/tsubame/actions/runs/50122407988)
(`-f measure=analysis`, every dev set), which agree wherever both measured. The
held-out half is reported on `main` only, as top-1 is. The special readings
are there for the candidate list, not the first place; their gains are
number forms (`100円` for `１００円`, `二千二十六年` for `2026年`).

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
   reading: `お煎餅`/`お|せんべい` and `次に`/`つぎ|に` pass, `使用`/`し|よう`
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

The rule was written while reading KNB dev's failures, and frozen before
anything below was drawn. Of the sentences it accepts but top-1 does not, a
systematic sample was read and each sentence labelled: the same words in a
spelling a reader would accept, or not. **This was done by an AI model in
two independent passes, not by a human annotator**; the ranges are the two
passes. The samples were drawn from a run of the same build outside CI. In
CI's run 50122407988, all 140 of the dictionary lane's have the same output,
and 194 of the 200 with verification, among them every one either pass
found not acceptable; the other six were acceptable in both passes and
changed into other acceptable spellings or into the reference.

| Lane, KNB dev | Accepted beyond top-1 | Read | Not acceptable | Of the 2,167 sentences | Passes agree on |
| --- | --- | --- | --- | --- | --- |
| With verification | 601 | every third (200) | 7–11 (3.5–5.5%) | about 21–33 (1.0–1.5 points) | 197 of 200 (κ 0.89) |
| Dictionary lane | 560 | every fourth (140) | 16–21 (11–15%) | about 64–84 (3.0–3.9 points) | 135 of 140 |

Most false accepts are a kanji spelling of the same reading that is another
word: the author wrote `え` and the engine `絵` or `得`, `いった` (行った) and
`言った`, `しゅん` (旬) and `春`, `つゆ` and `梅雨`; and the reverse, kana
for a word that is something else in that sentence (`こと` for `古都`, `は`
for `派`). The rule sees readings, not meanings, so these look like `とき`
and `時`. The dictionary lane makes more of them because it picks the wrong
homophone more often. On AJIMEE-Bench, the dictionary lane's ten sentences
accepted beyond top-1 include `聞か` for `きか` (利かない), `上げ` for
`あげ` (挙げ) and `1人前` for `一人前`; verification's one is `50` for `５０`.

The rule also misses acceptable spellings. With verification it accepts
596 of the 697 failures whose mechanical kind is a spelling one
([evaluation.md](evaluation.md#failure-kinds)), and none of the
`homophone` failures, among which variant kanji such as `町`/`街` are
acceptable. The labelled sample of
[accuracy-analysis.md](accuracy-analysis.md#what-is-wrong-by-cause) (read
the same way, by an AI model) put KNB dev with verification at about
91–92% right for a reader, and counting every failure of a spelling kind
as right gives 89.6% (1,941 sentences). The rule's 85.1% is below both,
by design. Among what it misses, seen while it was written: katakana for
kanji (about a third of those were real mistakes, so they stay out), hiragana for two words, compounds with one part in kana
(`なべ料理`/`鍋料理`) and `ヶ所`/`箇所`. Read the score as a floor with
about a point of false accepts in it (three or four in the dictionary
lane), and compare two runs with `--baseline`, as for top-1.

## Learning from commits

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
| Learning | 49.8% (1080) | 105 | 32 | **+3.4 points** |
| Learning, and the class of the last committed word as context (what the host does) | 49.6% (1075) | 105 | 37 | +3.1 points |

| Sentences the author had committed before | Sentences | Authors | No learning | With learning | Net |
| --- | --- | --- | --- | --- | --- |
| 0–9 | 388 | 39 | 44.8% | 46.4% | +1.5 points |
| 10–49 | 1,021 | 38 | 43.7% | 46.8% | +3.1 points |
| 50–199 | 398 | 7 | 49.0% | 53.8% | +4.8 points |
| 200 and more | 360 | 1 | 53.3% | 56.4% | +3.1 points |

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
overwrite each other. [`docs/learning.md`](learning.md) has the
model, the alternatives that were measured and dropped, and its limits.

## Reverse lookup (reconversion)

Reconversion needs the reading of text that is already written. `tsubame
bench reverse` reads the text of every item of the dev set back and
compares the result with the reading its author typed. On the KNB corpus
dev set, in CI (an `AMD EPYC 7763` runner), **85.3%** of the readings are
exactly right (1,848 of 2,167), with 0.99% of their characters wrong. A
whole reconversion took 154 µs at p50 and 461 µs at p95. CI fails the job
below 82%. The held-out set is not used for this.
[`docs/reconversion.md`](reconversion.md) has the details.

## Latency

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

## Latency with the user's data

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

**The settings program's lists.** `bench latency` also fills the learning
store to its limit of 20,000 lessons and times what the page 覚えたこと
asks of it ([user-data.md](user-data.md#seeing-what-was-learned)): a page
of 1,024 lessons in the order of the last used first, the last page, a
page of a search, the whole list in pages, and forgetting one lesson. It
is reported on every pull request and has no limit.

## Latency of a candidate list with special conversions

The stage that adds number forms, dates, symbols and the rest
([`docs/special-conversions.md`](special-conversions.md)) runs only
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

## Latency through the engine host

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
(nightly, see [supply-chain.md](supply-chain.md#dependencies-and-supply-chain)) and Windows runners.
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
can convert ([docs/windows-frontend.md](windows-frontend.md)).

## Host start-up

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
([suggestions.md](suggestions.md)) is built in the second lane, once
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
[docs/ci.md](ci.md#the-hosts-start-up) has the runs the limits were set
from, those slow runs, how often each way of judging tripped, and what the
checks cannot see.

The user's data is loaded before the first conversion too. CI starts the
host with none, so how long a large user dictionary or a full learning file
takes there is not measured.

## Time to a verified result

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

## What the typist sees

A second lane means text on screen can change after it was shown. How much
of that a typist sees depends on the display policy
([`docs/live-conversion.md`](live-conversion.md)), and `tsubame bench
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

## Through the engine host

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
takes ([suggestions.md](suggestions.md#speed-does-it-slow-a-key-press)).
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
[docs/ci.md](ci.md#the-lane-beside-busy-threads)): before is `main`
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
([`threads.rs`](../crates/tsubame-infer/src/threads.rs)); a stopped pass keeps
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
can end elsewhere ([`docs/live-conversion.md`](live-conversion.md)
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
[`docs/learning.md`](learning.md#with-the-neural-lane) has the
details. The host's answers without the lane were compared with the
in-process simulation of the same commits: 0 of 2,167 differ.

**Recovery from wrong commits** (`bench learning --recover
--through-host`): a user of its own for every sentence and case types it
with live conversion on, in real time, commits something wrong once
(another spelling chosen over a right display, or a wrong display
committed as shown) and then what they meant. In the first run (CI, EPYC
7763), the reading committed once in hiragana over a right display was not
right again after three corrections in 27 of the 31 IT sentences whose
display followed it (30 of 41 on AJIMEE-Bench); another candidate was
undone by one correction in 30 of 36 (43 of 47). A wrong display committed
as shown was right after one correction in 16 of 29 KNB dev sentences,
against 19 of 28 corrected at once; since a commit of what was shown
teaches nothing (TSU-94), in 19 of 29. Since the carry of the neural lane
stops before a word kept from the model (TSU-94), one correction undoes
the hiragana in 28 of 28 IT sentences and 35 of 38 on AJIMEE-Bench, and
another candidate in 37 of 37 and 46 of 48. Since a lesson holds against
the model only once the user chose it (TSU-94: a spelling the user
replaced after one choice, the one written in its place after two), a
wrong display corrected at once is right after one correction in 8 of 9
on AJIMEE-Bench and 17 of 28 on KNB dev, committed as shown first in 8 of
9 and 18 of 29 (CI, Xeon 6975P-C); with both after two choices it was 4
of 10 and 2 of 27. Learning a reading of one kana only from a choice, and
renewing only the pairs used (TSU-94), change none of these figures, and
nor does a commit of what the model wrote cancelling the lessons it
contradicts (TSU-94): these users start with nothing learned. The
tables and what they say are in
[`docs/learning.md`](learning.md#what-it-found).
