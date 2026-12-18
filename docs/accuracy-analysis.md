# Where conversions go wrong

What is left wrong with verification on, by cause, on the dev sets only,
and what each cause could gain. The evaluation sets are described in
[evaluation.md](evaluation.md) and the totals in
[benchmarks.md](benchmarks.md#accuracy-with-the-neural-lane); this page is
the analysis behind the plan of December 2026 (TSU-109).

Figures are from CI runs 50064367368 and 50085051386 of
`-f measure=analysis` (AMD EPYC 9V74 runners; accuracy does not depend on
the machine, and the two runs agree sentence for sentence), with zenz-v3.2-small
at the shipped settings: KNB dev 57.4% (1,244 of 2,167), AJIMEE-Bench
86.5% (173 of 200), the IT loanwords 38 of 38. The special readings are
left out: their candidates are meant for the list, not the first place,
and CI checks them there.

## In short

* **On KNB dev, about four in five of the sentences still counted wrong
  are written acceptably**: the author wrote `おいしい`, `いろいろ`, `とき`
  and the engine `美味しい`, `色々`, `時`, or the reverse. Counting those as
  right, verification is at about 91–92% on KNB dev, not 57%. The
  sentences a reader would call wrong are about 6% of the set. `bench
  accuracy` now reports a conservative mechanical version of this count
  beside top-1 ([right up to
  spelling](benchmarks.md#right-up-to-spelling), TSU-116): 85.1%, and
  85.3% since TSU-117. None of
  the settings compared below beats the shipped ones by it either (KNB
  dev in run 50122407988: 1,845 as shipped and with four times the
  passes, 1,835 following every objection, 1,831 and 1,830 with 20 and 80
  characters of context, 1,819 without context, 1,774 for the model
  alone).
* **On AJIMEE-Bench the failures are real.** It lists several accepted
  spellings per item, so 26 of its 27 failures are real mistakes, mostly
  rare or technical ones (`弱冠`, `大政翼賛会`, `弁識`, `遮光下`) and names.
* **The loop is not where the losses are.** Four times the forward passes
  change nothing; following every objection, or choosing among the
  dictionary's ten best by the model's probability of the whole sentence,
  is worse. In 790 of the 899 KNB failures that the lattice can write, the
  model itself gives its result a higher probability than the reference.
  What is left is the model's knowledge and its spelling habits.
* **Verification breaks 46 right drafts on KNB dev** (2 on AJIMEE-Bench).
  About 12 of them are real mistakes, most of them Kyoto place names the
  dictionary had right and the model rewrote (`百万遍` as `100万便`, `先斗町`
  as `ポンと朝`). Since TSU-117 the names of the dictionary need a larger
  margin, and KNB dev is at 1,250 (43 broken):
  [Names the dictionary has](#names-the-dictionary-has).
* **The left context is worth 2 points on KNB dev and 4 on AJIMEE-Bench**
  (44 and 8 sentences net), and it misleads the model now and then: after
  sentences about rowing, `東大戦` became `灯台線`.

## What is wrong, by cause

The mechanical kinds ([evaluation.md](evaluation.md#failure-kinds)) say
what differs; they cannot say whether a reader would call it a mistake.
For that, every fourth KNB dev failure (231 sentences) was read and given
one label. **This was done by an AI model in two independent single
passes, not by a human annotator**; the passes agreed on 217 of the 231
(94%, Cohen's κ 0.81), and the figures below give the range between them.
The 27 AJIMEE-Bench failures were read whole, once, the same way.

| What is wrong | KNB dev, of 923 failures (estimated from the sample) | AJIMEE-Bench, of 27 |
| --- | --- | --- |
| Only the spelling: another acceptable way to write the same words | 730–757 (79–82%) | 1 |
| A wrong word: a homophone, a broken word or segmentation | 90–99 (10–11%) | 24 |
| A name or jargon the engine cannot know (`漕暦`, `落柿舎`, a player's name) | 23–45 (2–5%) | 2 |
| The corpus's own text or reading is a slip (`自炊暦`, `計帯電話`, a reading with a letter too many) | 44–58 (5–6%) | 0 |
| Of all of these: no path through the lattice at all | 24 | 2 |

Within the mechanical groups, the sample says:

| Mechanical group | Failures | Only spelling, in the sample |
| --- | --- | --- |
| Same words, other spelling (`kana-expected`, `kanji-expected`, `kana-script`, `numeral`, `okurigana`) | 697 | 171–172 of 178 (96%) |
| Another word or segmentation (`homophone`, `segmentation`) | 195 | 12–17 of 43 (28–40%): variant kanji such as `町`/`街`, `聞`/`聴` |
| Not in the dictionary (`unreachable`, `missing-word`) | 31 | 2 of 10 |

So the mechanical "spelling" group is a good stand-in for "acceptable": a
score that counts it as right would be within a few sentences of a reader's
judgement on this set. The "homophone" kind overstates real mistakes by
about half.

## What the loop could still do

KNB dev and AJIMEE-Bench with one setting changed, against the shipped one
(sentences fixed and broken):

| Change | KNB dev | AJIMEE-Bench |
| --- | --- | --- |
| 32 forward passes instead of 8 | 1,244 (0 / 0) | 173 (0 / 0) |
| Every objection followed (`--min-margin 0`) | 1,215 (77 / 106) | 172 (1 / 2) |
| The ten best of the dictionary and the result, ordered by the model's probability of the whole text | 1,237 (65 / 72) | 171 (1 / 3) |
| No left context | 1,200 (39 / 83) | 165 (1 / 9) |
| 20 characters of left context instead of 40 (`--context-chars`) | 1,219 (21 / 46) | 172 (0 / 1) |
| 80 characters of left context instead of 40 | 1,244 (47 / 47) | 173 (0 / 0) |
| The model writing alone, no dictionary | 1,179 (82 / 147) | 170 (2 / 5) |

* Only one KNB sentence runs out of passes, and the loop uses 1.5 passes
  per sentence. More search finds nothing.
* Of the 899 KNB failures the lattice can write, the model gives the
  reference a higher log-probability than the result in 109, and within
  one nat of it in 261. The first objection the model has to the
  reference is a choice between kana and kanji in 587 of them, and between
  two kanji in 119.
* The 74 failures that the report files under "loop did not reach" (the
  model does not object to the reference at all) are near-ties: 61 of
  them spelling. Following them costs more than it gains (the margin row).
* The left context is worth 44 sentences on KNB dev, and 40 characters of
  it is enough: 80 change 94 sentences without a gain. It also misleads:
  in 39 KNB sentences the result is right without it and wrong with it
  (after sentences about rowing, `東大戦` became `灯台線`).
* The model alone is 2.9 points below verification on KNB dev; the
  dictionary's lattice and the margin are worth that much. The sentences
  it gets right and the loop does not are mostly the margin's (72 of its
  82 fixes are also fixes of `--min-margin 0`).

## What verification breaks

46 KNB dev sentences were right as the dictionary wrote them and wrong
after verification (283 went the other way). By kind: 32 spelling, 14
another word. Read one by one, about 12 are real mistakes, and most are
proper nouns of the corpus's city that the dictionary has: `百万遍` (twice),
`先斗町` (twice), `鞍馬駅`, `宮内庁`, `丹波マンガン記念館`; the others are `携帯` → `形態`,
`裏らへん` → `ウララ編`, `先週` → `泉州`, `足んない` → `炭ない`. On AJIMEE-Bench
one of the two is real (`裸一貫` → `高一貫`).

## Names the dictionary has

Since TSU-117 (December 2026), the loop acts on an objection against a word
that the dictionary has only as the name of a place, an organisation or a
thing only from a margin of 3, not 1 (`--proper-margin`;
[architecture.md](architecture.md#the-neural-lane) says which words count
and why people's names do not). The margin was chosen on KNB dev and
AJIMEE-Bench together, against the loop without the rule, in CI run
50116536221 of the branch `proper-margin-sweep` (an experiment, not merged):

| Margin for names | KNB dev (fixed / broken) | KNB results with a name kept | AJIMEE-Bench | IT loanwords |
| --- | --- | --- | --- | --- |
| 1 (no rule) | 1,244 | — | 173 | 38 of 38 |
| 1.5 | 1,246 (2 / 0) | 4 | 173 (0 / 0) | 38 |
| 2 | 1,248 (4 / 0) | 11 | 173 (0 / 0) | 38 |
| 2.5 | 1,249 (5 / 0) | 16 | 173 (0 / 0) | 38 |
| **3** (shipped) | **1,250 (6 / 0)** | 18 | 173 (0 / 0) | 38 |
| 4 | 1,250 (7 / 1) | 25 | 173 (0 / 0) | 38 |
| 6 | 1,250 (7 / 1) | 28 | 173 (0 / 0) | 38 |
| Never changed | 1,250 (7 / 1) | 30 | 173 (0 / 0) | 38 |

* **Fixed at 3:** `先斗町` twice (it had become `ポンと朝` and `本都町`),
  `宮内庁` (`区内町`), `地主神社` (`自主神社`), `東大` in a sentence about
  rowing (`灯台`) and `川端通り` (`河端通り`). Nothing is broken, and
  verification now turns 43 right drafts wrong instead of 46 (and 286 wrong
  ones right instead of 283). AJIMEE-Bench has no name that the rule keeps
  at 3; its one result that changes at all, never changing names, is wrong
  both ways.
* **Nine more KNB sentences change and stay wrong** for other words. In the
  stretch that changed, five are better (`清水寺`, `角倉了以`, `東大`, `龍安寺`,
  `御上神社`) and four worse (`どこも` → `ドコモ`, `黄桜` → `キザクラ` twice,
  `二本` → `日本`): the model is right about a name now and then.
* **From 4 up**, `鞍馬駅` (`蔵前期`) is kept as well, but a right sentence
  breaks (`どこも対応` → `ドコモ対応`) and more names the model had right are
  kept wrong (`琵琶湖`). 3 is where the gain stops.
* **Not reached:** `百万遍` (twice) is also a number in Mozc (`百` with a
  counter; the word also means "a million times"), so it does not count as
  only a name. Letting numbers through would also make names of 131 number
  words that Mozc lists as places too (`十六日`, `三百人`, `二番`), which the
  model may rightly write in digits. In `丹波マンガン記念館` the model
  rewrites `マンガン`, not the name.
* **Right up to spelling** ([benchmarks.md](benchmarks.md#right-up-to-spelling),
  TSU-116), KNB dev goes from 85.1% to 85.3% (1,845 → 1,849; CI run
  50160934038): the same six fixed, and two broken. In those two the only
  differences had been acceptable spellings, and the rule now keeps the
  lattice's `キザクラ` where the model wanted `黄桜`, the reference's
  spelling. Mozc has both as names of `きざくら` (`キザクラ` the cheaper),
  so the model's objection counts as one against a name. Leaving a name
  open to another name of the same reading would bring the two back, but
  needs a sweep of its own: in `川端通り`, the model's `河端` is a name too.
  AJIMEE-Bench is 87.0% (174) right up to spelling with the rule and
  without it.
* The rule costs a dictionary lookup per objection and changes the forward
  passes little: 1.52 per KNB sentence against 1.53, and 1.37 per typed
  key against 1.36 in the typing benchmark.

## Gaps in the lattice

With a stand-in model that always prefers an accepted output (`--oracle`),
19 KNB dev sentences and 2 of AJIMEE-Bench have no accepted output the loop
can reach. Since TSU-124 (December 2026), two small rules reach 6 of them,
and nothing that was reached before is lost: KNB dev goes from 2,148 to
2,153 (99.1% to 99.4%), AJIMEE-Bench from 198 to 199 (99.0% to 99.5%), the
IT loanwords stay at 38 of 38 and the special readings at 12 of 25.

* **`々` in the dictionary.** Mozc has 195 spellings with one kanji twice
  and none with `々` for the same reading (`赤赤` for `あかあか`); reading its
  data now adds the spelling with `々` beside them
  ([architecture.md](architecture.md#how-it-works)).
* **Two more ways to admit a word** the model wants and the dictionary lacks
  ([architecture.md](architecture.md#the-neural-lane)). A voiced word may now
  follow a word that the model wants and the draft did not have there; of
  two readings with one spelling the longer is taken; and a kanji followed
  by `々` is admitted where its reading is said twice. Before, voicing was
  tried only where the voiced sound began a word of the draft, and took the
  first reading it found.

| Sentence (expected) | The stand-in before | What reaches it |
| --- | --- | --- |
| KNB: `松明が赤々と燃え始める` | `あかあか` | `赤々` in the dictionary (the admission would reach it too) |
| KNB: `道は赤々とし` | `あかあか` | the same |
| KNB: `＜＜進々堂＞＞` | `新振動` | `々` after `進`, which the dictionary has only as a name and a counter |
| KNB: `立命館大学の南隣にある` | `南隣里` | `隣` read `どなり`; before, `どな` (Mozc also has `隣` for `とな`, a verb's stem) |
| KNB: `「ドコモ茸だけが好き。」` | `ドコモダケ` | `茸` (`たけ`) voiced after `ドコモ`, which the draft had as part of `ドコモダケ` |
| AJIMEE-Bench 1129: `「夜駆け」という` | `ヨガ家` | `駆け` (`かけ`) voiced after `夜`, where the draft had `ヨガ` |

* **With the model** (the pull request's CI runs 50199326062, in one
  process on an Intel Xeon 6975P-C and through the engine host on an AMD
  EPYC 9V45, and 50199340759, `-f measure=analysis` on an AMD EPYC 7763,
  against run 50160934038 on `main`'s code before; all three agree sentence
  by sentence): KNB dev 1,250 → 1,252 top-1 and 1,849 → 1,851 right up to
  spelling (the two `赤々`); AJIMEE-Bench 173 → 174 and 174 → 175
  (`夜駆け`); nothing broken; the IT loanwords and special readings
  unchanged. `南隣` is now right in a sentence that stays wrong for another
  word (`当寺院` for `等持院`). The model does not want `進々堂` or
  `ドコモ茸` (it prefers `ドコモダケ`), so those two are reached by the
  stand-in only. The forward passes are the same (1.52 per KNB sentence,
  1.83 per AJIMEE-Bench one); words are admitted in 5 KNB results as before
  and in 2 AJIMEE-Bench ones instead of 1.
* **The dictionary lane**: the same first candidate for every sentence of
  the four dev sets. Right up to spelling, KNB dev goes from 1,567 to 1,569
  (the two `赤々`, which now differ from the lane's `あかあか` in spelling
  only), and its top-10 from 1,654 to 1,656.
* **The lists.** The 205 new entries change the first ten candidates of 4
  KNB dev sentences and of no AJIMEE-Bench one. In two, `赤々` comes in at
  the 7th and 8th place; in one, `又々` beside `又又`; in one an odd form
  comes in at the 8th place: `23日々曜日`, where `日日` (`にちにち`) would
  have spelled the same text as `日` `日曜日`. The admissions change no list
  of the dictionary lane: an admitted word goes only into the lattice of the
  reading it was admitted for (and of the session that shows the result),
  as voiced words did before.
* **Not reached** (14 KNB sentences, 1 AJIMEE-Bench): `酒造り` twice (Mozc
  has `酒` for `さけ`, `しゅ`, `さき` and, after another word, `ざけ`, but not
  for `さか`, its form at the start of a compound; that would need a rule
  for every noun that changes its last vowel there: `かぜ` → `かざ`, `あめ` →
  `あま`); names and
  jargon (`漕暦` twice, `倖田来未`, `出艇`, `花折断層`, `御髪神社`, `霊光殿`,
  `ＭＩ６`); and readings that do not match their text (`しじょうやなぎのばんば`
  for `四条柳馬場`, `ほっする` for `欲っする`, `といういいものの` for
  `といういものの`, `あるじ` for `主人`, `おいしい` for `美味い`).
* **Not done: voiced words in the dictionary itself**, so that the
  dictionary lane would offer `南隣` too. From compounds that Mozc has
  (`両隣` read `りょうどなり`), 713 voiced spellings of common nouns can be
  derived that Mozc does not list (`どなり` 隣, `ぞら` 空, `ごおり` 氷). But
  they include two-kana ones that are also particles or endings (`だけ` 茸
  after any noun, `じゃ` 社, `どう` 灯) and cuts that are not words (`ばこのなかみ`
  箱の中身), and the admission reaches the sentences without changing any
  list. What would change the answer: such a list checked by hand, or
  evidence that the dictionary lane's users miss these words.

## Spelling

The differences in the spelling-only failures, as stretches: the engine
wrote kanji where the author wrote kana 547 times, and the reverse 346
times. The most frequent pairs (engine → author): `美味しい` → `おいしい`
(32), `とき` → `時` (25), `言` → `い` (21), `行` → `い` (21), `僕` → `ぼく` (17),
`時` → `とき` (13), `でき` → `出来` (13), digits → kanji numerals (13 for `2`).

* **The authors do not agree with one another.** `とき` → `時` 25 times
  and `時` → `とき` 13 times; `なん`/`何` and `方`/`ほう` both ways. A fixed
  house style for these words would gain a few sentences on KNB dev at
  most (`美味しい` → `おいしい` is the one clear case) and nothing measurable
  on AJIMEE-Bench, whose items accept both spellings: it would be fitted to
  one corpus.
* **The same author repeats.** 113 of the 697 spelling failures, and 14
  of the 195 word ones, differ from the reference only in ways that the
  same author's earlier sentences already showed. That is the most that
  learning from the user's own commits could fix in the order the corpus
  was written: about 6 points. Learning gains 1.9 points with verification
  today (through the engine host, CI run 50039644208 on `main`;
  [learning.md](learning.md#with-the-neural-lane)). Not all of that is
  within its reach ([What learning adds to the
  model](learning.md#what-learning-adds-to-the-model), TSU-125): learning
  takes lessons from corrections only, and some of the repeats are of a
  spelling the author wrote in a sentence that came out right (`京都`), or
  of one the same author also wrote the other way. Of the sentences still
  wrong with learning, 26 could be put right from the author's corrections
  alone, which would make about 3.1 points, not 6.

## A larger model

The real mistakes that are left are the model's: it does not know the
word, or does not read the sentence right. The one larger model of the
same family that llama.cpp can run unchanged, zenz-v2.5-medium (310M
parameters, an older generation than the shipped 95M zenz-v3.2-small),
was converted to GGUF Q8_0 on the runner and measured against the shipped
model, the two in turn on one runner (run 50064961327, AMD EPYC 9V74, 4
cores, CPU only). Not adopted; the code is on the branch
`experiment-medium-model-not-adopted`.

| | zenz-v3.2-small (shipped) | zenz-v2.5-medium |
| --- | --- | --- |
| KNB dev, top-1 | 1,244 | 1,277 (103 fixed, 70 broken; p = 0.015) |
| AJIMEE-Bench, top-1 | 173 | 170 (9 fixed, 12 broken) |
| Wrong words (`homophone`, `segmentation`), KNB dev / AJIMEE-Bench | 195 / 24 | 184 / 19 |
| Key to verified result while typing, p95 of 1,682 keys | 73.9 and 73.5 ms | 320.9 and 319.1 ms |
| One key every 120 ms: results verified while still current | 100% | 57–58% |

It makes somewhat fewer real mistakes on both sets, writes with other
spelling habits (AJIMEE-Bench's spelling misses go from 1 to 8), and is
more than four times slower: far over the 120 ms budget on a machine
without a GPU, where it would mostly arrive too late to be shown. With
the zenz-v3 prompt layout it was the same within noise (1,269 and 170).
What would change the answer: a GPU or NPU backend in the inference
process, a newer small model, or one trained on the kind of text people
type.

## What each cause could gain

Sentences on KNB dev (2,167) and AJIMEE-Bench (200), at most, if the cause
were removed entirely and nothing else changed.

| Cause | KNB dev | AJIMEE-Bench | What a fix costs |
| --- | --- | --- | --- |
| Spelling against one reference | 697 by the strict score (32 points); a score that accepts other spellings shows it at once ([right up to spelling](benchmarks.md#right-up-to-spelling) since TSU-116) | 1 | Nothing in the engine: a second score, and accepted spellings added to the set by hand |
| The same author's spelling, learned from their commits | about 127 (5.9 points), of which learning gets about 42 today; about 26 more at most from corrections alone ([TSU-125](learning.md#what-learning-adds-to-the-model)) | — (no authors) | Learning work; no latency. The rest repeat text the author accepted, which teaches nothing (TSU-94), or a spelling the author also wrote the other way |
| Wrong words the model chooses | 90–99 | 24 | A better model: size and time (above) or training |
| Proper nouns and jargon | 23–45 | 2 | Dictionary data, with its licence; the user's own dictionary |
| Verification rewriting a right draft into a real mistake | about 12 (TSU-117 fixed 3 of them, and 3 sentences besides) | 1 | A rule in the loop; no latency |
| The corpus's own slips | 44–58 | 0 | Corrected references (a new version of the set) |
| No path in the lattice | 24; 5 reached since TSU-124 (`赤々` twice, `進々堂`, `南隣`, `ドコモ茸`; [gaps in the lattice](#gaps-in-the-lattice)) | 2; 1 reached (`夜駆け`) | Small lattice rules |
| More forward passes, every objection, a rerank | 0 or less | 0 or less | — |
| Left context that misleads the model | 39 | 1 | Unknown: a longer context only trades sentences (above) |
| Typing instead of converting at once ([live-conversion.md](live-conversion.md#the-final-text), 60-sentence samples) | 0 once the text has settled (35 against 34) | 0 once settled (50 against 48); at Enter with a model four times as slow, 12 | Waiting at Enter for the last verification |

## How it is measured

```sh
# On a branch, on GitHub's runners (about 105 minutes; by hand only):
gh workflow run ci.yml --ref <branch> -f measure=analysis
```

The `where conversions go wrong (dev sets)` job converts every dev set
(KNB dev, AJIMEE-Bench, the IT loanwords and the special readings) with the
dictionary lane and with verification, then KNB dev and AJIMEE-Bench again
with one setting changed at a time: no left context (`--no-context`), every
objection followed (`--min-margin 0 --proper-margin off`), the names of the
dictionary treated like any other word (`--proper-margin off`), four times
the forward passes (`--inference-limit 32`), 20 and 80 characters of left
context instead of 40 (`--context-chars`), and the model writing alone
(`--model-alone`). Then it plays the authors of KNB dev through the engine
host, as the through-host job does (`bench learning --through-host
--dump`; [learning.md](learning.md#what-learning-adds-to-the-model)), and
keeps one line per sentence: whether each arm got it right (the dictionary
alone, learning, verification, verification and learning, the same
without the guard), and what verification, the dictionary's draft with
learning, verification with learning and the arm without the guard wrote.
The held-out half is never run. Its files are kept for 30 days as the
artifact `accuracy-analysis`, with the corpora's licence notices.

Locally, with a model (see [development.md](development.md#with-the-neural-lane)):

```sh
target/release/tsubame bench accuracy --data data/eval/knbc-dev.json \
    --neural --explain explain.tsv
```

`--explain FILE` goes with `--neural` or `--oracle` and writes one line per
item. It asks the model about a dozen more questions per item than the
verification does, so it is for analysis, not for every measurement.

| Column | What it is |
| --- | --- |
| `index`, `cluster`, `category` | The item, its author and its topic (empty for AJIMEE-Bench) |
| `correct`, `draft_correct` | 1 if the verified result, or the dictionary's draft, is an accepted output |
| `kind`, `draft_kind` | The mechanical failure kind of each ([evaluation.md](evaluation.md#failure-kinds)); empty when right |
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
