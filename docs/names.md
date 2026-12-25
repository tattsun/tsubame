# Names added to the dictionary

Mozc's open-source dictionary has few recent names of people, VTubers and
characters. tsubame adds names from four lists when the dictionary is built.
This page says what the lists are, which of their rows become words, how those
words get a class and a cost, and what to do when a list is updated.

## The lists

| List | What it has | Version | Licence | Rows | Words added |
| --- | --- | --- | --- | ---: | ---: |
| [Wikidata](https://www.wikidata.org/) | every item with a name in kana (P1814) and a Japanese label: people, places, organisations, works | answers of 2026-12-23 | CC0 1.0 | 304,829 | 232,111 |
| [buimei-dict](https://github.com/sayuu-fvckyou/buimei-dict) (ぶいめい辞書) | VTubers | v1.0.0 | CC0 1.0 | 3,357 | 1,627 |
| [VTuberDictionary](https://github.com/AkioPonkotu/VTuberDictionary) | VTubers | of 2026-12-23 | MIT | 1,553 | 685 |
| [otaku-game-ime-dict](https://github.com/kotodamaP/otaku-game-ime-dict) | VTubers, voice actors, game characters | v2_1_25 | CC0 1.0 | 14,544 | 3,492 |

`scripts/fetch-data.sh` downloads them into `data/names/`, each at a pinned
commit or release and checked against a SHA-256 (`--no-names` skips them).
They are parsed as text; nothing in those repositories is run. `tsubame dict
build` finds the directory next to Mozc's data (`--names <DIR>` names another,
`--no-names` leaves the names out). If the directory is there, all four lists
must be. `tsubame dict info` shows how many words each list gave and its
version. Notices: [`THIRD_PARTY_NOTICES`](../THIRD_PARTY_NOTICES), "Names added
to the dictionary".

Wikidata's answers change every day and cannot be asked for again as they were.
So the table made from them is kept as an asset of a release of this repository
that holds only data ([release.md](release.md#data-releases)). It is neutral:
reading, name, kind, and the number of sites that have a page about the item.
Nothing of Mozc is in it, so a newer Mozc dictionary does not make it stale.

## Which rows become words

[`dict/names.rs`](../crates/tsubame-core/src/dict/names.rs) only adds. A word
that Mozc has, in any class, stays as it is, with its cost.

First, a reading is written in hiragana without spaces, `・` and `=`; a note in
brackets at the end of a name and spaces between Japanese characters are taken
off. Then a row is left out if, in this order:

| Reason | What it means | Wikidata | buimei-dict | VTuberDictionary | otaku-game-ime-dict |
| --- | --- | ---: | ---: | ---: | ---: |
| `abbreviation` | the list itself marks the reading as one (`短縮よみ`) | – | – | – | 6,046 |
| `reading` | it is not 2 to 32 kana | 776 | 0 | 0 | 2 |
| `characters` | emoji, brackets, tags, other scripts; decoration in a person's name | 287 | 20 | 13 | 61 |
| `hiragana` | the name is its reading: nothing to convert | 1,602 | 116 | 443 | 175 |
| `misaligned` | the name's kana are not in the reading in their order, or a kanji would have none or more than seven | 3,091 | 1,110 | 39 | 211 |
| `bracket` | the reading goes on with that of the note in brackets | 9 | 0 | 0 | 3 |
| `part-of-name` | the reading is that of the family name or the given name alone | 292 | 266 | 3 | 6 |
| `in-source` | Mozc has the word | 66,108 | 87 | 14 | 3,380 |
| `short-latin` | the name is in Latin letters and its reading two kana, which are an ordinary word of Mozc's too | 71 | 13 | 0 | 5 |
| `duplicate` | another row or list gave it | 482 | 118 | 356 | 1,163 |

Two of the lists are made to offer a full name for a part of it. tsubame does
not want that: typing a family name would bring up one person's full name. That
is what `misaligned` and `part-of-name` are mostly for.

`short-latin` is there for the model of the neural lane. `あい` is a reading of
`AI`, and with that in the dictionary the model writes `AIは` where `愛は` was
meant. A higher cost does not help, because the model asks for the word itself.
The rule takes out 87 names (89 rows): `ZOZO`, `HANA`, `GO` and `EYE` are
others. It stops at two kana. At three it would take out 302, and among them
are names that people do write: `LINE`, `Suica`, `PASMO`, `ICOCA`, `ABEMA`.

A row that is wrong and that no rule finds goes into `CORRECTIONS` in the same
file, with what to write instead. It has one entry: otaku-game-ime-dict writes
`Vtuber`.

## Classes and costs

A name gets the word class that Mozc has for its kind: a person's full name
(fictional people too), a family name, a given name, a place, an organisation,
another proper noun, or an ordinary noun.

For Wikidata, the kind comes from what the item is an instance of (P31): the
first of family name, given name, human, character, station, place,
organisation, work that this is, or is a subclass of. The lists of VTubers have
people only, and otaku-game-ime-dict says the part of speech.

The cost is the median cost of Mozc's words of that class. For Wikidata, 500 is
added, and 100 taken off for each site that has a page about the item, up to 15
of them: from 500 above the median to 1,000 below it. A word that several lists
have gets the class of the first (in the order Wikidata, buimei-dict,
VTuberDictionary, otaku-game-ime-dict) and the lowest cost. So an added name
counts about as much as the middle one of Mozc's names of its kind, and a
widely known one more.

### Names that sound like a phrase

Some names have, from end to end, the reading of something people write every
day, as a name read `きょうはいい` would have that of `今日はいい`. One word costs
less than the words of the phrase together, so the name would come first, and
the model could not put it right, because it leaves a person's full name in the
dictionary alone ([evaluation.md](evaluation.md#full-names)).

So the build ([`dict/phrases.rs`](../crates/tsubame-core/src/dict/phrases.rs))
converts the reading of every added name with the dictionary as it is without
them. The name gets a higher cost if the best conversion

* has only words that the dictionary knows, and no proper noun,
* has a particle, an auxiliary, a verb or an adjective in it,
* does not begin with a particle or an auxiliary, and
* costs less than the name on its own plus 3,000.

The new cost puts the name, on its own, 1,000 behind that conversion. No cost
is lowered, and nothing of Mozc's is touched. The name is still in the
dictionary: it can be chosen from the candidates, and learned.

This raises 5,072 of the names, half of them by 2,300 or more. It needs no list
of its own, so it follows Mozc's data and the names.

## When a list is updated

1. Raise the pin in `scripts/fetch-data.sh` (commit and SHA-256) and in
   `THIRD_PARTY_NOTICES`. For Wikidata, make a new table first (below).
2. Fetch, and build with a report:

   ```sh
   scripts/fetch-data.sh
   tsubame dict build --mozc data/mozc --output data/tsubame.dic --names-report names.tsv
   ```

   The build compares each list's readings with the other lists' and Mozc's,
   over the names of three characters or more with a kanji that another source
   has too. It **fails** if fewer than 92% are read as there (in a list with 50
   such names or more), if a list gives no
   word at all, or if a row has a part of speech or a kind it does not know.
   CI builds the dictionary, so it checks this too. For the lists above:

   | List | Compared | Read the same |
   | --- | ---: | ---: |
   | Wikidata | 49,805 | 97.6% |
   | buimei-dict | 422 | 96.2% |
   | VTuberDictionary | 347 | 95.7% |
   | otaku-game-ime-dict | 1,892 | 98.9% |

3. Read `names.tsv`: every row left out, with the reason, and every name that
   two sources read differently (`differs`). A difference is not always a
   mistake, because two people can write one name and read it differently. Look
   at what is new since the last version, above all in the small lists: each is
   kept by one person. The lines `phrase` are the names that sound like a
   phrase: the reading, the name, the phrase, the cost before and after.
4. If the build notes that a correction matches no row any more, take it out of
   `CORRECTIONS`.
5. Update the counts on this page, and look at what the measurements in
   [ci.md](ci.md) say about ordinary sentences.

**A new table from Wikidata** takes some forty requests to its public query
service:

```sh
python3 -I scripts/wikidata-names.py fetch --answers wikidata-answers
python3 -I scripts/wikidata-names.py pack --answers wikidata-answers --date 2026-12-23 --out .
```

The date is the day of the answers. The same answers and date give the same
file, byte for byte. [Data releases](release.md#data-releases) says how it is
published; then `WIKIDATA_NAMES` and its two checksums in
`scripts/fetch-data.sh` change.

## What they change

* **Ordinary sentences stay right.** Of AJIMEE-Bench and the KNB corpus's dev
  half, the dictionary lane alone gets the same sentences right with the names
  and without them. With the model one sentence of AJIMEE-Bench is fixed and
  one of the KNB corpus breaks
  ([benchmarks.md](benchmarks.md#accuracy-with-the-neural-lane) has the
  totals).
* **Names and titles come out right far more often** when they are converted
  on their own. The model leaves a person's full name in the dictionary alone
  ([evaluation.md](evaluation.md#full-names)); without that it would rewrite
  many of the added names into other kanji of the same reading.
* A few ordinary words get another first candidate with the model, each in
  Latin letters: `らいん`, for one, gives `LINE` instead of `ライン`.
* The dictionary grows from 62.7 to 74.7 MiB. How long the host takes to start
  with it is in [benchmarks.md](benchmarks.md#host-start-up).

## Limits

* The names are those of the day the lists were made. An installed tsubame gets
  new ones only with a new version of tsubame.
* Anybody can edit Wikidata, and the readings in the small lists were not
  checked against the official ones. The rules find readings that cannot be
  right, not ones that are merely wrong.
* A name that sounds like ordinary words can still come up in a sentence where
  those were meant: the rule leaves alone a phrase with a proper noun in it and
  two nouns in a row, and it compares name and phrase on their own only, not
  beside the words or the punctuation that may follow.
* The other way round, a name that sounds like a phrase comes after it, also
  where the name was meant, and a few widely known names are among them. Choosing
  it once teaches it.
* Recent games, companies and works are mostly not in these lists.
