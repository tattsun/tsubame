# Special conversions

A dictionary lists words. It cannot list every number in every way of writing
it, today's date, or the answer to `1+1=`, and a symbol such as `→` listed as
a word for `やじるし` would compete with `矢印` in every sentence. tsubame adds
those candidates in a stage of its own after the dictionary search, *candidate
rewriting* ([`crates/tsubame-core/src/rewrite`](../crates/tsubame-core/src/rewrite/mod.rs)).
It runs only when a list of candidates is asked for, not at every key.

To see a list: `tsubame convert -n 12 100えん`. `--now 2026-12-10T13:05` fixes
the clock, and `--no-rewrite` shows what the search alone finds. The examples
below are the output of that command with that clock and the default
dictionary.

## What is offered

### Numbers

Triggered by a candidate that writes a number: digits that were typed
(`100えん`), a number that was spelled out (`ひゃくにじゅうさん`,
`にせんにじゅうろくねん`), or a word whose native reading is a number with its
counter (`ひとつ` … `ここのつ`, `ひとり`, `ふたり`, `ついたち`, `ふつか` …
`とおか`, `はつか`, `はたち`). The forms are made from the candidate the search
found, so the counter and everything else in it stay as they are. A *near* form
stands directly after that candidate, a *far* one further down
([rule 4](#where-the-candidates-go)).

| Form | Example | Offered | Place |
| --- | --- | --- | --- |
| Half-width digits | `100円` | always | near |
| Full-width digits | `１００円` | always | near |
| Digit grouping, half- and full-width | `12,345円`, `１２，３４５円` | from 1,000 up; not for years | near |
| Kanji | `百円`, `一万二千三百四十五円` | always | near; for years far |
| Digits with 万, 億, 兆 | `1万2345円`, `3兆` | from 10,000 up; not for years | near |
| One kanji per digit | `一〇〇円`, `二〇二六年` | always | far; for years near |
| 大字 | `壱百円`, `壱万弐千参百四拾五円` | with `円`, or when the number stands alone | far |
| Circled | `⑫` | 0 to 50, when the number stands alone | far |
| Roman numerals | `Ⅻ`, `ⅻ` | 1 to 12, when the number stands alone | far |
| Hexadecimal, octal, binary | `0x4D2`, `02322`, `0b10011010010` | typed digits standing alone | far |

```text
100えん                  100円  １００円  百円  100えん  100園  一〇〇円  壱百円  …
12345えん                12345円  １２３４５円  12,345円  １２，３４５円  一万二千三百四十五円  1万2345円  …
1234                     1234  １２３４  1,234  １，２３４  千二百三十四  一二三四  壱千弐百参拾四  0x4D2  02322  0b10011010010
にせんにじゅうろくねん   二千二十六年  2026年  ２０２６年  二〇二六年  令和8年  …
ふたり                   二人  2人  ２人  …
3じ15ふん                3時15分  ３時１５分  三時十五分  …
2026ねん12がつ10にち     2026年12月10日  ２０２６年１２月１０日  二〇二六年十二月十日  …
```

* `1,234`, `1、234` (the comma key in Japanese input) and `3.14`, `3。14` are
  read as one number. A number with a decimal point is offered in
  half-width and full-width digits only, from 1,000 up also grouped
  (`1,234.5`); one with leading zeros (`007`) in half-width, full-width and
  one kanji per digit.
* Numbers are read as numbers below 10^16; longer rows of digits, up to 40,
  get the digit-by-digit forms and grouping only.
* A candidate with several numbers (`2026ねん12がつ10にち`) has them written
  alike: all half-width, all full-width, or all kanji.

### Dates and times

Triggered by the whole reading, or the whole phrase, being one of the readings
below. Particles after it are kept: `きょうは` offers `2026/12/10は`.

| Readings | Stands for | Candidates (at 2026-12-10 13:05) |
| --- | --- | --- |
| `きょう`, `ほんじつ`, `ひづけ` | today | `2026/12/10`, `2026-12-10`, `2026年12月10日`, `令和8年12月10日`, `12月10日(木)`, `木曜日` |
| `あした`, `あす`, `みょうにち` | tomorrow | the same six forms |
| `あさって`, `みょうごにち` · `しあさって` | in two · three days | the same six forms |
| `きのう`, `さくじつ` | yesterday | the same six forms |
| `おととい`, `おとつい`, `いっさくじつ` · `さきおととい` | two · three days ago | the same six forms |
| `にちようび` … `どようび`, `にちよう` … `どよう` | that weekday, the next one from today on (today if it is that day) | `12月14日(月)`, `2026/12/14`, `2026年12月14日` |
| `ようび` | today's weekday | `木曜日`, `木曜`, `(木)` |
| `こんげつ` · `らいげつ`, `さらいげつ` · `せんげつ`, `せんせんげつ` | this month · one, two months on · one, two back | `1月`, `2027年1月`, `2027/01`, `令和9年1月` |
| `ことし`, `こんねん`, `ほんねん` | this year | `2026年`, `令和8年` |
| `らいねん`, `みょうねん` · `さらいねん` · `きょねん`, `さくねん` · `おととし`, `いっさくねん` | one · two years on, one · two back | `2025年`, `令和7年` (every era the year had) |
| `いま`, `じこく`, `げんざいじこく` | now | `13:05`, `13時05分`, `午後1時5分` |
| `にちじ` | date and time | `2026/12/10 13:05`, `2026年12月10日13時05分` |

**The clock.** The core never asks the operating system for the time, so that
its results can be reproduced. Whoever runs it gives it a clock
(`tsubame_core::Clock`): the engine host and the command-line tool the
machine's local time, tests a fixed moment. Without a clock no date is
offered. The date is computed when the list is made, so a composition that
stays open over midnight shows the new day the next time a list is asked for.
Dates are in the proleptic Gregorian calendar, years 1 to 9999; eras from 明治
(1868-01-25) to 令和.

### Era years

Triggered by a reading that is one year, `…ねん` or `…ねんど`, in either
direction; the number may be typed or spelled out.

```text
へいせい20ねん    平成20年  2008年  …
れいわがんねん    令和元年  2019年  …
2008ねん          2008年  ２００８年  二〇〇八年  平成20年  …
2019ねん          2019年  ２０１９年  二〇一九年  令和元年  平成31年  …
れいわ8ねんど     令和8年度  2026年度  …
```

A year that two eras share offers both, the newer first. A full date
(`きょう`) has the era of its day.

### Calculator

Triggered by an expression that ends in `=`: digits, `+ - * / ^`, parentheses
and a decimal point, at least one operator, up to 64 characters. Keys that
arrive as other characters in Japanese input are read as the keys they came
from (`ー` as `-`, `・` as `/`, `。` as `.`, full-width forms of all of them),
and so are `×` and `÷`.

```text
1+1=        1+1=  2  1+1=2
(1+2)*3=    (1+2)*3=  9  (1+2)*3=9
10/4=       10/4=  2.5  10/4=2.5
2×3=        2×3=  6  2*3=6
1/0=        1/0=
```

`^` comes first and groups from the right; the rest is as usual. Arithmetic is
in 64-bit floating point; a result that is not a whole number is printed with
up to twelve significant digits. No answer is offered for a division by zero,
for a result of 10^15 or more, or for one that is not zero but closer to it
than 10^-9. A number in the expression cannot have
separators (`1,000`).

### Postal codes

Triggered by a postal code typed with its hyphen: three digits, a hyphen,
four digits. The hyphen may be any of `-`, `ー`, `－`, `−` and `‐`, because a
keyboard in Japanese input gives `ー` for that key.

```text
100-0001    100-0001  東京都千代田区千代田  〒100-0001 東京都千代田区千代田
452-0961    452-0961  愛知県清須市春日明河原  愛知県清須市春日一番割  …
1000001     1000001  １０００００１  1,000,001  １，０００，００１  百万一  100万1
            東京都千代田区千代田  〒100-0001 東京都千代田区千代田  一〇〇〇〇〇一  壱百万壱  0xF4241  …
```

**Seven digits without a hyphen offer the address too, after the number**:
exactly seven, half-width or full-width, that are a code in the table. Such a
reading is usually a number, so its first candidate stays the number, and the
addresses come after the number's common forms, where they are out of the way of
somebody who typed a price or a count, and before its rare ones. Six or eight
digits, or seven that are not a code, get no address.

A code that covers several towns offers each. Japan Post's notes in the town
column (`以下に掲載がない場合`, `（次のビルを除く）`, ranges of 地割) are left
out, so such a code gives the municipality.

### Symbols

Triggered by the whole reading or phrase being the reading of a symbol. Two
sources, merged:

* **A table that is part of the program** (192 readings, written for tsubame):
  arrows (`やじるし`, `みぎ`, `ひだり`, `うえ`, `した`), shapes (`まる`,
  `さんかく`, `しかく`, `ほし`, `ばつ`, `はーと`), marks (`こめ`, `きごう`,
  `ゆうびん`, `おんぷ`, `しめ`, `おなじ`, `かぶ`, `げんごう`), punctuation and
  brackets (`から`, `てん`, `さんてん`, `かっこ`, `かぎかっこ`, `すみかっこ`),
  mathematics (`たす`, `かける`, `わる`, `いこーる`, `むげんだい`, `るーと`,
  `すうがく`, `ぶんすう`), units and money (`たんい`, `ど`, `せんち`, `きろ`,
  `へいべい`, `えん`, `どる`, `ゆーろ`), Greek letters (`ぎりしゃ`, `あるふぁ` …
  `おめが`), Roman and circled numerals (`ろーますうじ`, `まるすうじ`) and
  box drawing (`けいせん`). The full list is
  [`rewrite/symbol.rs`](../crates/tsubame-core/src/rewrite/symbol.rs). It
  works with any dictionary.
* **Mozc's symbol table**, when the dictionary was built with it (the
  default), including readings typed as ASCII (`->` gives `→`, `...` gives
  `…`). Rare groups (変体仮名, kana with unusual marks, Ainu kana, hieroglyphs)
  are kept only under readings of three kana or more, so that `あ` does not
  list them.

```text
やじるし    矢印  →  ←  ↑  ↓  ⇒  ⇔  ↔  ⇐  …
まる        丸  マル  まる  ○  ●  ◎  ◯  〇  …
から        から  殻  カラ  〜  ～  …
かっこ      カッコ  括弧  かっこ  「」  『』  （）  【】  …
```

### 顔文字

Triggered by `かお` (a short list), `かおもじ` (all of them), or a reading
from Mozc's emoticon table (`ねこ`, `にこにこ`, `ばんざい`, …).

### Emoji

Triggered by a reading from Mozc's emoji table: `ねこ` → `🐈`, `はーと` → `❤`.
Emoji up to Unicode Emoji 16.0 are offered, because an emoji the receiving
system cannot draw is worse than none. Skin-tone variants are not in the data.
Whether the candidate window can draw one is up to its font.

### Single kanji

Triggered by the whole reading or phrase being a reading in Mozc's table of
kanji by reading: `かん` offers `汗`, `乾`, `看`, `患`, `監`, … Each reading's
kanji are in the table's order, which puts the common ones first. A few lines
of the table give a kanji with its kana ending (`恵み` for `めぐみ`); that is
offered as written. The dictionary already has many kanji as words of their own
(`感`, `間`, `館` for `かん`); those stay where the search put them, and only
the others are added, after the words (rule 9 below).

```text
かん   感  間  館  干  甘  官  観  管  🥫  巻  缶  …  霞  汗  函  柑  看  竿  莞  陥  乾  患  喚  …
```

## Where the candidates go

`きょう` has to keep giving `今日` first, and the ordinary candidates behind it
must stay within reach. The search's candidates are the *ordinary* ones. The
rules, each with a test of that name in
[`convert/tests_rewrite.rs`](../crates/tsubame-core/src/convert/tests_rewrite.rs):

1. **The first candidate is the search's first candidate.** This stage never
   changes what is shown without the user asking for a list.
2. **Ordinary candidates keep their order.** A special candidate is put
   between two of them; none is removed and none overtakes another (rule 10 is
   the one exception).
3. **A text is listed once**, at the earlier of the places it would have.
4. **Number forms follow the candidate they are forms of.** They are made
   for the first of the top three ordinary candidates in which every phrase
   (文節) has a number: `100えん`, `3じ15ふん`, `2026ねん12がつ10にち`. The
   near forms (`１００円`, `百円`) come directly after that candidate and the
   far ones (`一〇〇円`, `壱百円`, `0x64`) after the first three ordinary
   candidates. A longer conversion gets none: its candidates are whole
   sentences, and a form of one number would push another reading of the
   sentence out of the list. The phrase with the number has the forms in its
   own list, which is where a user goes to change one word. An expression with
   an answer gets no number forms either.
5. **Everything else is triggered by the whole reading**, or the whole phrase,
   apart from the particles that end it. `きょうはあめ` offers no date in the
   sentence's list.
6. **Such candidates come after the ordinary candidates that are words for the
   same reading**, up to three of them: `きょう` gives `今日`, `きょう`, `教`
   and then the dates; `やじるし` gives `矢印` and then `→`, because the next
   ordinary candidate there is no longer a word but a guess at a phrase. The
   answer to a calculation and the address of a code with its hyphen come
   directly after the first candidate. Emoji come after six ordinary
   candidates, because their readings are everyday words.
7. **At most eight candidates of one kind stand at the kind's place.** A
   reading with more (`きごう`, `かおもじ`, a postal code that covers many
   towns) has the rest after the last ordinary candidate.
8. **The user's own data comes first.** What the user chose before comes
   directly after the first candidate, or first ([Learning](#learning)). A
   suppressed spelling (`抑制単語` in the user dictionary) is not offered by
   this stage either, and cannot be committed through it.
9. **Single kanji come after the words.** The kanji the list does not have
   yet follow the ordinary candidates that are words for the reading (one
   word, followed by the particles that end the first candidate, if any) and
   those within 5,000 cost units of the first candidate, a factor of about
   20,000 in probability. They go before the first ordinary candidate that is
   neither: `かん` has them before the guess `家ん`, and `きた` has `来た` and
   `着た` before them because those are close to the first candidate. Rule 7
   does not cut them to eight, since the whole list is what a user looks for
   there.
10. **A registered word comes second.** An ordinary candidate that is one of
    the user's registered words, or a form of one, over the start of the
    reading and followed only by particles and auxiliaries written as typed
    (`映え|ない`, `乞う|た`), is put directly after the first candidate;
    several keep their order. A registered word inside a longer reading moves
    nothing. When the search's best few have no such candidate, the session
    searches for one, for up to four registered words that start the reading:
    `こうた` has a dozen names before `乞うた`
    ([user-data.md](user-data.md)).

Of several kinds at one place, the order is: answers and addresses, registered
words, what the user chose before, number forms, dates, era years, symbols,
顔文字, emoji, single kanji.

```text
きょう    今日  きょう  教  2026/12/10  2026-12-10  2026年12月10日  令和8年12月10日  12月10日(木)  木曜日  強  共  鏡
ねこ      猫  ねこ  ネコ  (ΦωΦ)  (=^・^=)  (=^・・^=)  ((≡ﾟ♀ﾟ≡))  根子  ね子  眠子  🐈  🐈‍⬛
```

The numbers in these rules (three, six, eight, 5,000) are constants at the top
of `rewrite/mod.rs`. They were chosen by reading lists: there is no data on
which special candidate a person wanted.

**A list goes on in pages.** One reply of the host carries at most 64
candidates, and readings with many words (`こう`, `しょう`) fill the first 64
before rule 9's place. The candidate window asks for the next 64 when the user
moves past the last one it has (`PHRASE_PAGE`,
[ipc-protocol.md](ipc-protocol.md)), up to 1,024, so every kanji of a reading
can be reached. The pages are one list, rewritten by the same rules, and no
text comes twice. The search behind the later pages goes further than the first
page's (up to 256 ordinary candidates, fewer for a phrase of more than 32
characters) but does not reorder what that one found, and rule 10 leaves a
registered word that only the longer search reaches after the first page,
rather than in front of what the window already shows. The window's list ends
with a block of plain forms of the phrase
([candidate-list.md](candidate-list.md)).

## Learning

A special candidate is not a path through the dictionary, so for a commit of
its text the stage turns the reading into *special words* that only a search
for a given text may use. The unconstrained search never sees them, which is
what keeps rule 1. What the commit teaches depends on the kind:

* **A number form or an era year is learned as a word**, like any other learned
  word ([learning.md](learning.md)): chosen twice, `２０２６年` is the first
  candidate for `2026ねん`, in sentences too, and one choice is often enough.
  Taking the commit back takes the lesson back. What is learned is that
  spelling of that number, not a style: choosing `２０２６年` does not teach
  `２０２７年`. The learned word is a number to what follows it, so whoever
  chose `百` for `100` gets `百円` for `100えん` as well, until they choose the
  digits again. A number of more than eight digits is not learned: it is more
  likely a telephone or card number than one to keep a spelling for.
* **A symbol, a 顔文字, an emoji or a single kanji is remembered as a
  preference for that reading**: from then on it comes directly after the first
  candidate for it (`かん`, and `かんで`), the most often chosen first. It is
  not learned as a word, because then `🐱` chosen once for `ねこ` would turn up
  in `猫がいる`, and `田` chosen for `だ` in a name in `スタートだ`. A kanji the
  dictionary lists as a word (`缶` for `かん`) is an ordinary candidate and is
  learned as any word is.
* **Dates, answers and addresses teach nothing.** A date would be wrong
  tomorrow, and an address would be written into the learning file. The input
  history that suggestions come from does not keep them either
  ([suggestions.md](suggestions.md#the-input-history)).

Under secure input, in private mode and in a sandboxed application on Windows,
nothing of the above is recorded; what was learned before still applies. With
learning off, nothing is recorded and nothing learned is applied.

**Text that is converted again** ([reconversion.md](reconversion.md)) is read
back and split into phrases as without this stage, and its phrases' lists have
the stage's candidates: `100円` selected and converted again offers `１００円`
and `百円`. Choosing one teaches the stretch that changed, here the number form
and not the counter. A symbol or an emoji in the text is read back as itself;
only symbols that can be typed (`→`) have a list.

## The neural lane

The language model verifies the first candidate only
([architecture.md](architecture.md#the-neural-lane)). That is the search's
(rule 1), so this stage changes nothing in the draft the model reads, and a
special candidate the user picks from the list is not something the model gets
to correct.

**Digits are the one kind the model can ask for.** Where it wants digits and
the draft has kanji (`ごじゅうにん` → `50人`), it says so as a prefix the
conversion has to start with. Under a prefix that contains digits, the half-
and full-width forms of the numbers in the reading are words of the lattice.
The verifier accepts such a number only where a word of its draft begins, and
takes it back if the model objects to any digit of it, so a reading that
happens to spell a number inside a word (`じゅうに` in `あすじゅうに`, 明日中に)
is not turned into one. Symbols, dates, emoji and the other kinds are never
offered to that search, so the model cannot be steered into them.

**In the engine host** the lane verifies on a lattice of its own. The host hands
the words the lane *added* there to the connection's session, but not the
special words of this stage (`Session::added_words`): in another lattice they
would be ordinary words that every search may use, and the first candidate would
change. The connection's session makes its own when it is asked for the verified
text, to cut it into phrases for Space
([live-conversion.md](live-conversion.md#space-keeps-the-text)) or because it was
committed. A user who is shown `45年` and commits `四十五年` has corrected the
model as anywhere else ([learning.md](learning.md#with-the-neural-lane)).

CI converts the 25 readings of
[`special-readings.json`](../crates/tsubame-cli/benchdata/special-readings.json)
(number forms, eras, sums, symbols, 顔文字, a postal code, dates, the time,
sentences with numbers) with the real dictionary and model, in one process and
through the host, and fails if any list differs.

## Data

| Data | Source | Licence | In the dictionary |
| --- | --- | --- | --- |
| Number forms, dates, eras, calculator, 192 symbol readings, the short list for `かお` | written for tsubame, part of the program | tsubame's | — |
| Symbols (5,459 pairs of reading and text), 顔文字 (1,418), emoji (9,043) | Mozc's `symbol.tsv`, `emoticon.tsv`, `emoji_data.tsv` | Mozc's (3-clause BSD); for emoji the Unicode licence's notice too | with the single kanji 0.4 MiB, 9,433 readings |
| Single kanji (23,682 pairs) | Mozc's `single_kanji.tsv` | Mozc's (3-clause BSD) | as above |
| Postal codes (124,190 rows) | Japan Post's `utf_ken_all.csv`, edition of 2026-11-30 | none named; free to distribute (below) | 2.5 MiB |

Notices and licence texts are in
[`THIRD_PARTY_NOTICES`](../THIRD_PARTY_NOTICES), in the sections "Mozc
open-source dictionary data" and "Japan Post postal code data". A dictionary
that contains the data must be distributed with that file.

The two tables are optional sections of the dictionary file (74.7 MiB in all),
and a dictionary without them works. The host keeps them in memory and checks
them at every start with the rest of the file.

**Building it.** `scripts/fetch-data.sh` downloads every file at a pinned
commit and checks its SHA-256; `tsubame dict build` compiles what it finds:

```sh
scripts/fetch-data.sh
tsubame dict build --mozc data/mozc --output data/tsubame.dic
tsubame dict info data/tsubame.dic      # what the file contains
```

* `dict build --no-special` leaves out the symbols, 顔文字, emoji and single
  kanji. `--no-postal`, on either command, leaves out the postal codes, and
  `dict build --postal <FILE>` names another file than the one beside Mozc's
  data.
* **A newer edition of the postal codes**: in `scripts/fetch-data.sh`, change
  `JAPANPOST_MIRROR_COMMIT`, `JAPANPOST_EDITION` and the two checksums (the
  archive's and the file's), and the edition in `THIRD_PARTY_NOTICES` and on
  this page. Japan Post's own address always serves the latest edition, so the
  script uses a mirror that keeps each one under version control. The build
  records the edition in the dictionary (`postal_edition` in `dict info`).
* **Newer Mozc tables**: `MOZC_COMMIT` and the files' checksums, and the
  commit in `THIRD_PARTY_NOTICES`. It is one commit for the whole dictionary,
  so accuracy has to be measured again ([benchmarks.md](benchmarks.md)).

**The terms of the postal codes.** Japan Post publishes the file under no named
licence. Its
[description of the file](https://www.post.japanpost.jp/service/search/zipcode/download/utf-readme.html)
says: 「郵便番号データに限っては日本郵便株式会社は著作権を主張しません。自由に配布
していただいて結構です。」 (for the postal code data only, Japan Post does not
assert copyright; you are free to distribute it). The site's
[general terms](https://www.post.japanpost.jp/sitepolicy.html) reserve all
rights and forbid redistribution without consent, and say that a site's own
terms take precedence where it has them; no page says in so many words which
applies to this file. tsubame relies on the statement about the data. Whoever
does not want to can build without it.

**The postal codes age.** Japan Post replaces the file every month:
municipalities merge, towns are renamed, codes are added and withdrawn. An
installed dictionary holds the edition it was built from until a newer release
of tsubame brings another ([updater.md](updater.md)).

## Speed

The best candidate and a key press do not go through the stage. A list of ten
candidates takes 40 µs at the median with it and 36 µs without, for 200
sentences to which it adds nothing, and 28 µs against 12 µs for 20 readings to
which it does add (0.5.2, in CI on GitHub's runners;
[benchmarks.md](benchmarks.md)).

## Limits

Whether the right special candidate stands at the right place is not measured:
the stage does not change the first candidate, and the evaluation sets have no
dates, symbols, emoji or postal codes. It rests on the rules and their tests.

What is left out:

| Not offered | Why |
| --- | --- |
| Another first candidate (`2026年` first for `にせんにじゅうろくねん`) | Rule 1. Which spelling a writer wants cannot be known from the reading; the neural lane and learning decide it. |
| A learned *style* (full-width for all numbers after one choice) | Learning is per reading and spelling, and there is no setting for a style. |
| Number forms in a sentence's own list | Rule 4: they push other readings of the sentence out of the first ten. The phrase's list has them. |
| Spelled decimals (`いちてんご` → `1.5`), fractions, negative numbers; the postal code of an address; a setting to switch single kanji off | Not written. |
| Dates and times typed without units (`1210` → `12月10日`, `1305` → `13:05`) | Four typed digits are usually a number, and there is no way to rank the date. |
| Dates anywhere but as a whole reading or phrase (`きょうのよてい` in one list) | Rule 5, for the same reason as rule 4. |
| Roman numerals above 12, circled numbers above 50, superscript and subscript digits as forms of a number | Rare; for some there is no character. |
| The postal codes of large offices (大口事業所個別番号) | Japan Post publishes them in a separate file, which the build does not read. |
| The first three or five digits of a postal code giving the municipality | The file has no rows for shorter codes. |
| Emoji newer than Emoji 16.0, skin tones, an `えもじ` list of all emoji | See [Emoji](#emoji). A list of two thousand candidates is not a usable picker. |
| Notes beside candidates (`大字`, the name of a symbol, a kanji's readings) | A candidate has no field for a note. |
| Full-width digits in the reading (`１００えん`) read as well as half-width ones | They get forms, but the search puts `１００園` first. The frontends send half-width digits. |
