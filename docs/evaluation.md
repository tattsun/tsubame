# Evaluation data

tsubame measures conversion accuracy on two sets:

| Set | Items | What it is for |
| --- | --- | --- |
| [AJIMEE-Bench](https://github.com/azooKey/AJIMEE-Bench) `JWTD_v2/v1` | 200 | The number other input methods report. Too small to steer development: its 95% interval is about ±7 points. |
| **KNB set** (`tsubame-knbc-1`), derived from the KNB corpus | 2,167 dev + 1,901 held-out | Tuning (dev) and confirming (held-out). Intervals of about ±2 points, and a paired test that sees much smaller changes. |

This document records which sources were considered, why the KNB corpus was
chosen, how the set is derived, how to read the benchmark's report, the
baseline of the dictionary lane, and what is still weak about all of it.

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
(`cluster`) and keeps each author's sentences in the order they were
written, so a user can be played: convert, score, commit the author's own
text, go on.

```sh
# What learning from commits recovers, against the same run without it.
target/release/tsubame bench learning --data data/eval/knbc-dev.json
# What remembering the class of the last committed word does inside a sentence.
target/release/tsubame bench context --data data/eval/knbc-dev.json
```

[learning.md](learning.md) describes the method and has the results. Both
run on the dev half only, in CI too.

`bench typing` types sentences key by key and measures what a typist would
see under each display policy: how often text that was already shown is
rewritten, how long text waits to be converted, whether the text is right
at Enter. [live-conversion.md](live-conversion.md) describes the measures
and has the results. It uses AJIMEE-Bench and a sample of the dev half,
never the held-out half.

**The held-out set is for confirming, not for looking.** Run it with
`--summary` when a change that helped on dev is about to be kept, and do not
read its failures or tune against it. CI runs it only on pushes to `main`,
never on pull requests, and prints only its totals: nobody, human or agent,
iterates against held-out numbers while working on a change, and a gap opening
between dev and held-out is still noticed after each merge. To make sure it
is, the run on `main` fails if held-out accuracy falls below a floor set from
the figures recorded when the set was introduced: 48% for the dictionary lane
(49.9% then), 57% with verification (61.1%); see [ci.md](ci.md).

## Sources considered

Checked in December 2026. "Overlap" is whether the text is likely to be in the
training data of the neural models tsubame plans to use: the
[zenz-v2.5 dataset](https://huggingface.co/datasets/Miwa-Keita/zenz-v2.5-dataset)
is built from a February 2024 Japanese Wikipedia dump and the Common Crawl
part of llm-jp-corpus-v3, and the zenz models are fine-tuned from
[a GPT-2](https://huggingface.co/ku-nlp/gpt2-small-japanese-char) pre-trained
on Japanese Wikipedia, CC-100 and OSCAR. A model scores higher on sentences it
has seen, so overlap inflates the neural lane's number relative to the
dictionary lane's.

| Source | Size | Readings | License | Overlap | Verdict |
| --- | --- | --- | --- | --- | --- |
| **KNB corpus** 1.0 (Kyoto Univ. / NTT) | 4,186 sentences in 249 blog articles | Hand-corrected word segmentation with a reading per word | BSD-3-Clause (in the archive's README) | Unlikely: written for the corpus by 81 students, distributed as an archive | **Chosen** |
| Anthy corpus (`calctrans/corpus.*.txt` in [anthy-unicode](https://github.com/fujiwarat/anthy-unicode)) | 1,745 + 9,315 phrase and sentence pairs in the two main files | Typed by hand, with segment boundaries | LGPL-2.1 (package `COPYING`); one file says "public domain" in its header | Unlikely | Best second source; see below |
| AJIMEE-Bench | 200 | Estimated, then corrected by hand | CC BY-SA 3.0 | Yes: Wikipedia | Kept as the comparable number |
| [Japanese Wikipedia Typo Dataset](https://nlp.ist.i.kyoto-u.ac.jp/?日本語Wikipedia入力誤りデータセット) v2 | About 700,000 sentence pairs | None | CC BY-SA 3.0 | Yes: Wikipedia | Would need readings from a tool; AJIMEE-Bench is its hand-checked sample |
| zenz-v2.5 dataset | About 190M context/reading/text triples (dataset card) | From a morphological analyser; the card says their accuracy was not a priority | CC BY-SA 4.0; part under ODC-BY and the Common Crawl terms | It is the training data | Not usable to evaluate the models trained on it |
| Mozc test data (`evaluation.tsv`, `quality_regression_test/*.tsv`) | About 680 conversion checks, some as regular expressions; 50,000 surname predictions | Written by hand | BSD-3-Clause | Unlikely | Small, and recorded as passing with Mozc's dictionary, which tsubame uses: biased upwards |
| [Wikipedia Annotated Corpus](https://github.com/ku-nlp/WikipediaAnnotatedCorpus) | 9,419 sentences | Hand-corrected, same format as KNB | CC BY-SA 4.0 | Yes: Wikipedia | Usable for the dictionary lane only |
| [KWDLC](https://github.com/ku-nlp/KWDLC) | 15,381 sentences (first three of web pages) | Hand-corrected, same format | **None stated**; the README says the pages' owners were not asked | Likely | Not usable |
| [Annotated FKC Corpus](https://github.com/ku-nlp/AnnotatedFKCCorpus) | 1,282 sentences | Hand-corrected | CC BY-NC-SA 4.0, academic research only | Unlikely | Not usable |
| [Tatoeba](https://tatoeba.org/en/downloads) furigana | 249,119 Japanese sentences, 108,274 of them with a reading reviewed by a named contributor (export of 5 December 2026) | Machine-made, then reviewed for those 108,274 | CC BY 2.0 FR | Possible: widely mirrored | Best source for a much larger set; see below |
| [UD Japanese-GSD](https://github.com/UniversalDependencies/UD_Japanese-GSD) | 8,100 sentences | UniDic pronunciation per word, not the kana one types | Annotation CC BY-SA 4.0; the sentences were "collected under exceptions to copyright" | Likely | License of the text unclear |
| [jsut-label](https://github.com/sarulab-speech/jsut-label) (JSUT BASIC5000) | 5,000 sentences | Hand-checked pronunciation (`は` as `わ`), not typed kana | CC BY-SA 4.0 and others | Yes: partly Wikipedia | Not typed readings |
| [ROHAN](https://github.com/mmorise/rohan4600), [ITA](https://github.com/mmorise/ita-corpus) | 4,600 and 424 sentences | Ruby on every kanji | CC0 / public domain | Unlikely | Sentences built to cover rare sounds, full of invented names: not what people type |
| Microsoft Research IME Corpus | 6,000 news sentences | Assigned following written guidelines | No license on the download page | Unknown | Not usable without terms |
| BCCWJ, Kyoto University Text Corpus | Large | Hand-corrected | Paid licence, or needs separately licensed newspaper text | — | Not usable |

### Why the KNB corpus

* **Readings were checked by people**, word by word, as part of a
  morphological annotation, and the text is segmented into sentences with
  their order kept, which gives a real left context.
* **The license is clear and permissive.** The corpus's own README carries a
  3-clause BSD license covering the whole package; the text was commissioned
  for the corpus rather than collected from the web, so there is no second
  layer of rights underneath it.
* **It is not Wikipedia.** It is casual blog prose on four topics (mobile
  phones, sightseeing in Kyoto, sports, food), closer to what people type than
  encyclopedia sentences are, and unlikely to be in the neural models'
  training data. *Not verified*: nobody searched the 36 GB training set for
  these sentences, and the newer zenz models (v3.x) do not document their data.
* **Nothing private**: the articles were written to be published as a corpus.

What it costs: one source, one period (2008), 81 authors who are students of
one university in Kyoto. Place names and student vocabulary of that city are
over-represented; see [What is still weak](#what-is-still-weak).

### If more is needed

* **Anthy corpus** (about 11,000 more items, no context): short phrases typed
  into an input method, contributed by Anthy's users and developers, which is
  exactly the register an IME sees. It is LGPL data from another input method; fetching it
  for evaluation without redistributing it is within the license, but adopting
  it is the project owner's call, not a technical one. The files with
  misconversions (`corpus.4.txt`) and of unknown origin (`corpus.5.txt`)
  should be left out.
* **Tatoeba** (tens of thousands of items, no context): the exports are
  regenerated weekly under the same file name, so they cannot be pinned by
  checksum. It would need a dated mirror, or committing a derived subset with
  attribution (which CC BY permits). Its sentences are widely copied on the
  web, so overlap with web-crawled training data should be measured first.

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
* `category` is the article's topic and `cluster` its author; AJIMEE-Bench has
  neither and tsubame treats both as optional.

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
   `ぎょうざ` (18 occurrences) and one `中` from `ぢゅう` to `じゅう`. Both were
   found in the sample check below.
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

One author wrote 28 of the 249 articles and is a quarter of the dev set. This
was known when the rule was written: of the two ways to assign the parities,
the one that puts this author in dev was taken, so that the held-out set is
not dominated by one person. The report's second confidence interval exists
because of this concentration.

### How good the readings are

Every eleventh dev item (198 items) was read against its text **by an AI
model, in a single pass**. No human annotator, and no native speaker in
particular, checked the readings or the model's judgments, so the figures
below are indicative, not a measured error rate. Held-out items were not
looked at.

* 5 items (2.5%; 95% interval 1.1–5.8%) had a reading that nobody would type
  for the word or that is probably wrong: `餃子` as `ぎょーざ` three times,
  `体中` as `からだぢゅう`, and `形` read `かた` where `かたち` is meant. The
  first two are corrected by rule 6, which leaves an estimated **0.5% (0.1–2.8%)**.
* 1 item had `２４日` typed as `24か`, an artefact of rule 2; rule 5 now leaves
  such sentences out.
* About 2% of items reproduce a slip of the author's (`こった返して`,
  `開放されいていない`). They are kept: the reading has the same slip.
* Several readings are one of two valid ones (`何か` as `なんか`, `日本` as
  `にっぽん`, `貴船` as `きふね` and `きぶね`). These are not errors, but a
  different person might have typed the other.

## Reading the report

```text
top-1 accuracy         46.5%  (1007/2167)  95% CI 44.4-48.6
                                           95% CI 41.6-49.9  (resampling the 39 authors/documents)
right up to spelling   72.4%  (1569/2167)  95% CI 70.5-74.2
                                           95% CI 69.9-74.9  (resampling the 39 authors/documents)
```

* **The first interval** (Wilson score) treats items as independent draws. It
  is the right one for "how precisely does this run measure this engine on
  texts like these", and it is what AJIMEE-Bench's ±7 corresponds to.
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
  intervals, and `--baseline` counts fixed and broken items by it too. It
  accepts some sentences a reader would not (about 1 point of KNB dev with
  verification, 3 to 4 in the dictionary lane) and misses others; the
  categories and failure kinds below are by top-1.
* **Categories** (context, length, topic, content of the expected text) each
  come with their own interval; small ones are wide. "With" and "without
  context" are different items, not an ablation: those without context are
  titles and opening sentences, with a median reading of 17 characters
  against 31.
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
  assemble from single characters (`和楽庵` from `和楽` + `庵`), which a person
  would call a missing word.
* "Kana where kanji was expected" includes real mistakes where the wrong
  split leaves a word in kana (`も蚊に` converted as `モカに`).

## Baseline: dictionary lane, Mozc open-source dictionary

From the CI run of the pull request that added the set (accuracy does not
depend on the machine; the `accuracy + latency benchmarks` job of any run
prints current numbers).

| Set | Items | Top-1 | 95% CI | 95% CI over authors | Top-10 | Mean CER |
| --- | --- | --- | --- | --- | --- | --- |
| KNB dev | 2,167 | **46.5%** (1007) | 44.4–48.6 | 41.6–49.9 | 76.3% | 6.27% |
| KNB held-out | 1,901 | **49.9%** (948) | 47.6–52.1 | 46.6–53.2 | 81.2% | 5.49% |
| AJIMEE-Bench | 200 | 54.0% (108) | 47.1–60.8 | — | 85.5% | 6.41% |

On dev, by length of the reading: 74% up to 10 characters, 64% for 11–20, 54%
for 21–30, 34% for 31–60, 17% above 60. Exact match on a whole sentence is a
harsh measure for long sentences: the average failing item is still about 88%
right by characters.

### What it gets wrong (dev, 1,160 failures)

Mechanical kinds:

| Kind | Items | Share | Accepted output in top 10 |
| --- | --- | --- | --- |
| cannot be produced at all | 25 | 2.2% | 0 |
| needs a word not in the dictionary | 14 | 1.2% | 2 |
| different segmentation | 48 | 4.1% | 12 |
| different kanji, same reading | 401 | 34.6% | 198 |
| kana where kanji was expected | 262 | 22.6% | 153 |
| kanji where kana was expected | 350 | 30.2% | 235 |
| digits or kanji for a number | 14 | 1.2% | 9 |
| hiragana or katakana | 35 | 3.0% | 27 |
| same kanji, different kana | 9 | 0.8% | 9 |
| other | 2 | 0.2% | 2 |

Every ninth failure (129 items) was also read and labelled one by one, by the
question "what would it have taken to get this right". **The labelling was
done by an AI model in a single pass, not by a human annotator**, and nobody
checked the labels, so the shares below are indicative. Sampling alone makes
the two large ones uncertain by about ±8 points.

| What the failure is | Share | Examples |
| --- | --- | --- |
| **Only the spelling differs from the author's**: kana or kanji for the same word, okurigana, katakana, digits, or a variant kanji | **59%** (76) | `できる`/`出来る`, `いろいろ`/`色々`, `おいしい`/`美味しい`, `とき`/`時`, `町`/`街`, `登った`/`上った` |
| **Wrong word, right word is in the dictionary**: a homophone chosen without regard to the sentence | **33%** (43) | `言って`/`行って`, `経って`/`立って`, `形態`/`携帯`, `教徒`/`京都`, `兄弟`/`京大`, `灯台`/`東大`, `機能`/`昨日` |
| A proper noun or rare word the dictionary lacks | 5% (6) | `柳馬場`, `和楽庵`, `艇速`, a baseball player's given name |
| Wrong segmentation | 2% (3) | `車で` as `来るまで` |
| The reference itself | 1% (1) | a reading the dictionary does not list |

What this says about what to work on:

1. **A third of the failures are homophones where context decides**, and the
   right word is almost always in the dictionary (about half of them have an
   accepted output in the top ten). This is the neural lane's job, and the
   largest real gain available. Many are local to this corpus (`京大`, `東大`,
   `滋賀`, `回生`), which a general model will not necessarily fix.
2. **More than half of the failures are not mistakes a user would correct in
   the same way.** The author wrote `いろいろ` and the engine wrote `色々`.
   Kanji where the author preferred kana is the more frequent direction (350
   items against 262 by the mechanical count). No engine without knowledge of the writer can get all of these
   right, so the ceiling of exact match on this set is well below 100%, and a
   strict score moves when an engine's taste in kana and kanji moves, without
   it getting better or worse. This is the main weakness of the measure; see
   below.
3. **Missing words are a small share** (about 5% of the labelled sample, 3.4%
   by the first two mechanical kinds). A bigger dictionary is not where the points are.
4. **Numbers and symbols are not a problem on this set**, by construction
   (rule 2). Spelled-out numbers (`さんびゃく` to `300`) are measured only by
   AJIMEE-Bench's few items.

## What is still weak

* **One reference per item.** As above: about 30% of all dev items fail only
  on spelling (31% by the mechanical kinds, 59% of failures in the labelled
  sample). The failure-kind table makes this visible but the headline number
  does not discount it. The second score, [right up to
  spelling](benchmarks.md#right-up-to-spelling), treats a word's kana and
  kanji forms as equal by its reading, without word identity: it cannot
  tell `時` for `とき` from `絵` for `え`, so it accepts some real mistakes
  and, being conservative, misses some acceptable spellings. Several
  accepted spellings per item, checked by a person, would settle it; that
  is hand work and waits. Until then, read gains in the last five failure
  kinds with suspicion, compare runs by both scores, and prefer changes
  that move "different kanji".
* **The reading check and the failure labelling were done by an AI model,
  not by a human annotator**, each in a single pass: 198 items for readings
  and 129 failures for kinds, with no second opinion and no agreement measure.
  The share of questionable readings (2.5%, an estimated 0.5% after the two
  corrections) and the failure shares are indicative for that reason. A native
  speaker going through the same samples would turn them into figures to rely
  on.
* **Overlap with model training data was reasoned about, not measured.**
* **One corpus, one city, one age group, 2008.** Kyoto place names and
  university slang are frequent. Dialect (Kansai) appears in several authors.
* **The dev set leans on one author** (25.8%). The author-resampled interval
  accounts for it; the plain one does not.
* **Sentences are converted whole.** People often convert phrase by phrase;
  long sentences make exact match low (17% above 60 characters) and the
  measure coarse there. Per-phrase items could be cut from the same corpus,
  which also marks phrase boundaries.
* **Left context is the article's text**, which the dictionary lane ignores
  (it uses only the class of a word it committed itself, which the accuracy
  benchmark never does); `--no-context` gives the paired ablation once
  something uses the text.
* **As a test of learning, the authors are few and their histories short**:
  39 authors with a median of 36 sentences, seven with more than 50 and one
  with more than 200. How learning behaves after months of use cannot be
  read from it.
* **Typed form is a rule, not an observation.** Nobody recorded keystrokes;
  rule 2 is a judgement about how digits and letters are entered.
