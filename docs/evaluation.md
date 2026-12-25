# Evaluation data

tsubame measures conversion accuracy on two sets:

| Set | Items | What it is for |
| --- | --- | --- |
| [AJIMEE-Bench](https://github.com/azooKey/AJIMEE-Bench) `JWTD_v2/v1` | 200 | A public benchmark of kana-kanji conversion with several accepted outputs per item. Too small to steer development: its 95% interval is about ±7 points. |
| **KNB set** (`tsubame-knbc-1`), derived from the KNB corpus | 2,167 dev + 1,901 held-out | Tuning (dev) and confirming (held-out). Intervals of about ±2 points, and a paired test that sees much smaller changes. |

This document says how the KNB set is derived, the rules for using it, how to
read the benchmark's report, what conversions get wrong, and what is weak
about the measure. The figures themselves are in
[benchmarks.md](benchmarks.md).

Three small sets are in the repository itself
(`crates/tsubame-cli/benchdata/`), all made up for tsubame: 38 sentences with
IT loanwords, 25 readings for special conversions, and 33 sentences with a
user dictionary of made-up words.

## The rules

* **Tune on dev only.** Settings, margins and costs are chosen on the dev half
  of the KNB set and on AJIMEE-Bench.
* **The held-out half is for confirming, not for looking.** Run it with
  `--summary` when a change that helped on dev is about to be kept, and do not
  read its failures or tune against it. CI runs it only on pushes to `main`
  and prints only its totals, so that nobody iterates against held-out numbers
  while a gap opening between dev and held-out is still noticed. The run on
  `main` fails if held-out accuracy falls below 48% for the dictionary lane or
  57% with verification ([ci.md](ci.md)).
* **The output of other input methods is not used**, neither to tune the
  converter nor as references.

## Running it

```sh
scripts/fetch-data.sh                      # downloads and verifies the corpus too
cargo build --release
target/release/tsubame dict build --mozc data/mozc --output data/tsubame.dic
target/release/tsubame bench derive \
    --knbc data/knbc/KNBC_v1.0_090925_utf8/corpus1 --output data/eval

target/release/tsubame bench accuracy --data data/eval/knbc-dev.json
```

`bench derive` writes `knbc-dev.json` and `knbc-heldout.json` and fails if they
are not byte for byte the reference set (it compares a checksum), so two
people who both see "this is the reference set tsubame-knbc-1" measured the
same items.

Working on the converter:

```sh
# Before the change: keep one line per item.
target/release/tsubame bench accuracy --data data/eval/knbc-dev.json --dump before.tsv
# After the change: the same report, plus which items were fixed and broken.
target/release/tsubame bench accuracy --data data/eval/knbc-dev.json --baseline before.tsv
# Read the failures (or filter the dump by its `kind` column).
target/release/tsubame bench accuracy --data data/eval/knbc-dev.json --failures | less
```

The same file measures learning. It names the author of every sentence
(`cluster`) and keeps each author's sentences in the order they were written,
so a user can be played: convert, score, commit the author's own text, go on
([learning.md](learning.md)).

```sh
# What learning from commits recovers, against the same run without it.
target/release/tsubame bench learning --data data/eval/knbc-dev.json
# What remembering the class of the last committed word does inside a sentence.
target/release/tsubame bench context --data data/eval/knbc-dev.json
```

`bench typing` types sentences key by key and measures what a typist would see
under each display policy ([live-conversion.md](live-conversion.md)). It uses
AJIMEE-Bench and a sample of the dev half.

## Why the KNB corpus

* **Readings were checked by people**, word by word, as part of a
  morphological annotation, and the text is segmented into sentences with
  their order kept, which gives a real left context.
* **The license is clear and permissive.** The corpus's own README carries a
  3-clause BSD license covering the whole package; the text was commissioned
  for the corpus rather than collected from the web, so there is no second
  layer of rights underneath it, and nothing private in it.
* **It is not Wikipedia.** It is casual blog prose on four topics (mobile
  phones, sightseeing in Kyoto, sports, food), closer to what people type than
  encyclopedia sentences are, and unlikely to be in the training data of the
  neural models, which is Wikipedia and text crawled from the web. A model
  scores higher on sentences it has seen, so overlap inflates its number;
  AJIMEE-Bench, whose sentences come from Wikipedia, has that weakness. That
  the KNB text is not in the training data is reasoned, not checked.

Other public corpora have no readings, readings made by a tool, readings that
say how a word sounds rather than what one types (`わ` for `は`), licences
that do not allow this use, or text from Wikipedia. If more items are needed,
the best candidates are the
[Anthy corpus](https://github.com/fujiwarat/anthy-unicode) (short phrases with
readings typed by hand; LGPL) and the reviewed furigana of
[Tatoeba](https://tatoeba.org/en/downloads) (CC BY; its exports change every
week under one file name, so they would need a dated copy).

## How the set is derived

`tsubame bench derive` (source:
[`bench/knbc.rs`](../crates/tsubame-cli/src/bench/knbc.rs)) reads the
corpus's `corpus1` directory, where each file is one sentence as a list of
words with readings, and writes one item per sentence in AJIMEE-Bench's JSON
layout, so anything that reads AJIMEE-Bench can read these files:

```json
{"index": "…", "context_text": "…", "input": "…", "expected_output": ["…"],
 "category": "Kyoto", "cluster": "KN012"}
```

* `input` is the reading (in katakana, as in AJIMEE-Bench), `expected_output`
  the sentence as the author wrote it, `context_text` the up to 100 characters
  of the article before it.
* `category` is the article's topic and `cluster` its author, by the corpus's
  own code; AJIMEE-Bench has neither and tsubame treats both as optional.

The rules:

1. **A word written in kana and kanji is read as annotated.** Katakana in a
   reading counts as hiragana.
2. **A word with neither kana nor kanji is typed as written**: digits, Latin
   letters and symbols go into the reading unchanged, whatever the annotation
   says. The corpus reads `１５００` as `せんごひゃく` and `ａｕ` as `えーゆー`,
   but people type `1500` and `au`. (AJIMEE-Bench makes the other choice and
   spells numbers out; its handful of such items keep measuring that.)
3. **Width is not judged.** The corpus stores every character full-width, so
   what the authors typed is unknown. Digits and Latin letters are half-width
   in `input`, and `expected_output` lists the text both ways.
4. **Parenthesised remarks** are stored by the corpus as separate units, cut
   out of their sentence. Each is an item of its own; for context, they are
   put back where the corpus says they were. (The corpus gives the place as a
   character offset that counts each bracket as one character, including the
   two-character `——` used in one sentence.)
5. **A sentence is left out** (118 of 4,186) when
   * a reading is not kana, for example `笑` annotated as `笑` (48);
   * the typed form of a word cannot be recovered: `２万` read `にまん`, or a
     number followed by a counter with a native reading, as in `２４日` or
     `２人`, where nobody types `24か` or `2り` (45);
   * nothing in it needs converting: URLs, bare numbers, rows of dots (25).
   Left-out sentences still appear in the context of later ones.
6. **Two readings are corrected** to what is typed: `餃子` from `ぎょーざ` to
   `ぎょうざ` (18 occurrences) and one `中` from `ぢゅう` to `じゅう`.
7. **Split by author.** Authors with an even number (`KN002`, …) are the dev
   set, odd ones the held-out set. No author, and so no article, is in both.

| | dev | held-out |
| --- | --- | --- |
| Items | 2,167 | 1,901 |
| Authors | 39 | 42 |
| With left context | 2,031 | 1,788 |
| Median / mean / longest reading (characters) | 30 / 34.9 / 197 | 32 / 37.3 / 198 |
| Kyoto / Keitai / Gourmet / Sports | 732 / 526 / 574 / 335 | 725 / 714 / 283 / 179 |
| Largest share of one author | 25.8% | 5.2% |
| SHA-256 | `756fa0837ab318fe2deb81c70af3617928eab3c5e20b7bb1141fe392f89cd576` | `1361c74a7beae4fa0ae97b45a1f6640db559854f336a2a7de3aa66415ecedd05` |

One author is a quarter of the dev set. Of the two ways to assign the
parities, the one that puts this author in dev was taken, so that the held-out
set is not dominated by one person. The report's second confidence interval
exists because of this concentration.

**How good the readings are.** Every eleventh dev item (198) was read against
its text by an AI model, not by a human annotator, so this is indicative: after
the two corrections of rule 6, an estimated 0.5% of the items have a reading
that nobody would type. About 2% reproduce a slip of the author's
(`こった返して`); they are kept, since the reading has the same slip. Several
readings are one of two valid ones (`何か` as `なんか`, `日本` as `にっぽん`).

## Reading the report

```text
top-1 accuracy         46.5%  (1007/2167)  95% CI 44.4-48.6
                                           95% CI 41.6-49.9  (resampling the 39 authors/documents)
right up to spelling   72.4%  (1569/2167)  95% CI 70.5-74.2
                                           95% CI 69.9-74.9  (resampling the 39 authors/documents)
```

* **The first interval** (Wilson score) treats items as independent draws. It
  is the right one for "how precisely does this run measure this engine on
  texts like these".
* **The second interval** resamples whole authors (a bootstrap with a fixed
  seed, so it does not change between runs). Sentences by one person share
  vocabulary and style and are not independent; this interval answers "what
  would the number be on other authors", and it is about twice as wide.
  Absolute levels therefore carry over to other text only roughly: dev and
  held-out differ by 3.4 points on the same engine.
* **To compare two versions of the engine, use neither: use `--baseline`.**
  Both versions see the same items, so only the items whose result changed
  matter. The report gives how many were fixed and broken and an exact sign
  test. A change that fixes 30 items and breaks 10 is a 0.9-point gain on dev
  with p = 0.002; no interval on a single run could show that.
* **Right up to spelling** also counts a sentence as right when it writes
  the same words as an accepted output in another spelling (kana or kanji
  of one word, digits or kanji numerals, width, okurigana), by the
  mechanical rule of
  [benchmarks.md](benchmarks.md#right-up-to-spelling). It has both
  intervals, and `--baseline` counts fixed and broken items by it too. The
  categories and failure kinds below are by top-1.
* **Categories** (context, length, topic, content of the expected text) each
  come with their own interval; small ones are wide. "With" and "without
  context" are different items, not an ablation: those without context are
  titles and opening sentences, which are short. `--no-context` gives the
  paired comparison.
* **Mean CER** has a bootstrap interval, over authors when the data names them
  and over items otherwise.

### Failure kinds

For every failure the benchmark searches the lattice again with the expected
text as a constraint and compares that path with the one it chose. The item is
filed under the first of these that applies:

| Kind (name in the dump) | Meaning |
| --- | --- |
| cannot be produced (`unreachable`) | No path spells an accepted output: a word or a reading is missing. |
| needs a word not in the dictionary (`missing-word`) | Reachable only by spelling a stretch kana by kana. |
| different segmentation (`segmentation`) | The words exist; the chosen path cuts the reading elsewhere. |
| different kanji (`homophone`) | Same stretch of reading, other kanji. |
| kana where kanji was expected (`kanji-expected`) | |
| kanji where kana was expected (`kana-expected`) | |
| digits or kanji for a number (`numeral`) | `2年` against `二年`. |
| hiragana or katakana (`kana-script`) | `おすすめ` against `オススメ`. |
| same kanji, different kana (`okurigana`) | `税込み` against `税込`. |

This is mechanical and should be read as such:

* An item with several differences gets one label, the most serious. The last
  five kinds therefore mean "*only* spelling differs".
* "Different kanji" includes pairs that are the same word in another spelling
  (`町`/`街`, `怖い`/`恐い`), and proper nouns the dictionary lacks but can
  assemble from single characters, which a person would call a missing word.
* "Kana where kanji was expected" includes real mistakes where the wrong
  split leaves a word in kana (`も蚊に` converted as `モカに`).

## Where conversions go wrong

KNB dev, by the mechanical kinds:

| Kind | Dictionary lane alone (1,160 failures) | With verification (916 failures) |
| --- | ---: | ---: |
| cannot be produced at all | 22 | 21 |
| needs a word not in the dictionary | 14 | 7 |
| different segmentation | 48 | 27 |
| different kanji, same reading | 402 | 165 |
| kana where kanji was expected | 264 | 258 |
| kanji where kana was expected | 350 | 359 |
| digits or kanji for a number | 14 | 24 |
| hiragana or katakana | 35 | 46 |
| same kanji, different kana | 9 | 9 |
| other | 2 | 0 |

* **The model's gain is in the words.** The dictionary lane picks homophones
  without regard to the sentence (`言って`/`行って`, `機能`/`昨日`), and the right
  word is nearly always in the dictionary. That is what verification repairs.
* **Most of what is left is not a mistake a reader would see.** The author
  wrote `いろいろ` and the engine `色々`. Samples labelled by an AI model put
  this at about four in five of the KNB dev failures with verification. The
  authors do not agree with one another (`とき` and `時` go both ways), so a house
  style for such words would only be fitted to this
  corpus. What a writer prefers is for [learning](learning.md) to find out.
* **On AJIMEE-Bench the failures are real**, since it lists several accepted
  spellings per item: mostly rare or technical words and names.
* **The loop is not where the losses are.** Of the KNB dev failures with
  verification, nine in ten are ones where the model itself would not write
  the reference. More forward passes change nothing, and following every
  objection of the model, or letting it choose among the dictionary's ten best
  candidates, gives fewer right sentences. The model writing alone, without
  the dictionary's lattice, is worse too.
* **The left context is worth about 2 points on KNB dev and 4 on
  AJIMEE-Bench.** 40 characters of it are enough: 80 change results without a
  gain. It misleads the model now and then: after sentences about rowing,
  `東大戦` can become `灯台線`.
* **Missing words are a small share**, and so is what verification breaks. A
  larger model of the same family makes somewhat fewer real mistakes, but
  takes several times as long per key without a GPU, too long to be shown
  before the next key.

### Names the dictionary has

The model knows few of the names of places and organisations that the
dictionary has, and rewrites one it does not know as common words of the same
sound (`先斗町` as `ポンと朝`). So an objection against a word that the
dictionary has only as the name of a place, an organisation or a thing is
followed only from a margin of 3, not 1 (`--proper-margin`;
[architecture.md](architecture.md#the-neural-lane) says which words count).
The margin was chosen on KNB dev and AJIMEE-Bench together: at 3 it fixes 6
KNB sentences and breaks none; above it, a right sentence breaks (`どこも対応`
becomes `ドコモ対応`), and more names that the model had right are kept wrong.

Not reached: a name that Mozc also has as an ordinary word, such as
`百万遍`, which is a number too.

### Full names

The loop never follows an objection against a person's full name that the
dictionary has (`--full-name-margin`, `never` by default). A full name is long
enough that it seldom stands for anything else, and the model rewrites the
ones it does not know with more usual kanji of the same sound. Family names
and given names on their own are left to the model: those are often homophones
that the lattice picked wrongly.

* **Which words count.** Mozc files most full names under family names, next
  to some facilities and works, so a word of that class counts from four
  characters on. Asking that a family name and a given name of the dictionary
  make up the word would drop a third of the entries, real names among them,
  and keeps no mistake out. Names of three characters are left to the model:
  too many in that class are family names alone.
* **What it does to ordinary text.** KNB dev and AJIMEE-Bench do not change,
  and names converted on their own come out right far more often.
* **What it costs.** Of several people of the same sound, the dictionary may
  write another one than was meant, and the model is not allowed to correct
  it. One exception makes up for that where the text before the cursor already
  has the name as the model would write it, two characters of it at least.
* **While a name is typed**, its beginning is read as other words, the model
  confirms them, and carried to the next keystroke they would keep the
  dictionary from writing the name; so what is carried gives way to a full
  name ([live-conversion.md](live-conversion.md#the-neural-lanes-heuristics)).

### Gaps in the lattice

With a stand-in for the model that always prefers an accepted output
(`--oracle`), all but 16 sentences of KNB dev and one of AJIMEE-Bench can be
reached. Two things help the lattice there:

* **`々`.** Mozc writes some words with one kanji twice (`赤赤` for `あかあか`)
  and has no spelling with `々` for the same reading. Reading its data adds
  the spelling with `々` beside them.
* **Words the model wants and the dictionary lacks** are admitted where their
  reading can be derived: a word whose first sound is voiced in a compound
  (`夜駆け`, `南隣`), and a kanji followed by `々` where its reading is said
  twice ([architecture.md](architecture.md#the-neural-lane)).

What stays out of reach is names and jargon, readings that do not match their
text, and nouns that change their last vowel in a compound (`酒` read `さか` in
`酒造り`). Voiced spellings are not added to the dictionary itself: derived
mechanically, they include short ones that are also particles or endings
(`だけ` for `茸`) and cuts that are not words, and they would fill the
candidate lists.

### How it is measured

`--explain FILE` goes with `--neural` or `--oracle` and writes one line per
item. It asks the model about a dozen more questions per item than the
verification does, so it is for analysis, not for every measurement.

```sh
target/release/tsubame bench accuracy --data data/eval/knbc-dev.json \
    --neural --explain explain.tsv
```

| Column | What it is |
| --- | --- |
| `index`, `cluster`, `category` | The item, its author and its topic (empty for AJIMEE-Bench) |
| `correct`, `draft_correct` | 1 if the verified result, or the dictionary's draft, is an accepted output |
| `kind`, `draft_kind` | The mechanical [failure kind](#failure-kinds) of each; empty when right |
| `cause` | As the benchmark's report: `coverage` (no accepted output is a path), `model` (one is, and the model objects to it somewhere), `search` (one is and the model does not object to it at all) |
| `status`, `passes` | How the loop ended, and the forward passes it used |
| `lp_output`, `lp_draft`, `lp_reference` | The model's log-probability (natural log) of the result, of the draft and of the accepted output it likes best. The end of the text is not scored, so texts of different length compare slightly in favour of the longer one |
| `reference_is_path` | 1 if that accepted output is a path through the lattice |
| `reference_objections` | How many of the model's objections to it reach the loop's margin |
| `reference_first`, `output_first` | The model's first objection to the reference and to the result, whatever its margin: `position\|what the text has\|what the model wants\|margin`, the position in characters |
| `reference_max`, `output_max` | The strongest objection's margin; 0 when there is none |
| `rerank_rank` | The result and the dictionary's ten best candidates, ordered by the model's log-probability: the place of the first accepted one, 0 if none of them is |
| `rerank_right`, `rerank_pick` | 1 if the first of that order is accepted; that text, if it is not the result |
| `context` | The last 40 characters of the left context, as the model sees it |
| `reading`, `output`, `draft`, `expected` | The texts; `expected` lists every accepted output |

In CI, `gh workflow run quality.yml --ref <branch> -f measure=analysis`
converts every dev set with the dictionary lane and with verification, then
KNB dev and AJIMEE-Bench again with one setting changed at a time: no left
context (`--no-context`), 20 and 80 characters of it instead of 40
(`--context-chars`), every objection followed but those to a person's full
name (`--min-margin 0 --proper-margin off`), the names of the dictionary
treated like any other word
(`--proper-margin off`), four times the forward passes (`--inference-limit
32`), and the model writing alone (`--model-alone`). It also plays the authors
of KNB dev through the engine host
([learning.md](learning.md#what-learning-adds-to-the-model)) and keeps one
line per sentence. The held-out half is never run there. The files are kept
for 30 days as an artifact, with the corpora's licence notices.

## What is still weak

* **One reference per item.** About a third of all dev items fail only on
  spelling. The failure kinds make this visible, but the headline number does
  not discount it. [Right up to
  spelling](benchmarks.md#right-up-to-spelling) treats a word's kana and kanji
  forms as equal by its reading, without word identity: it accepts some real
  mistakes and misses some acceptable spellings. So read gains in the last
  five failure kinds with suspicion, compare runs by both scores, and prefer
  changes that move "different kanji".
* **No human annotator checked** the sample of readings or the labels of the
  failures; an AI model did.
* **One corpus, one city, one age group, 2008.** The 81 authors were students
  in Kyoto. Its place names and university slang are frequent, and dialect
  (Kansai) appears in several authors.
* **The dev set leans on one author** (25.8%). The author-resampled interval
  accounts for it; the plain one does not.
* **Sentences are converted whole.** People often convert phrase by phrase;
  long sentences make exact match low and the measure coarse there.
* **As a test of learning, the authors are few and their histories short**:
  39 authors with a median of 36 sentences, seven with more than 50 and one
  with more than 200. How learning behaves after months of use cannot be
  read from it.
* **Typed form is a rule, not an observation.** Nobody recorded keystrokes;
  rule 2 is a judgement about how digits and letters are entered.
