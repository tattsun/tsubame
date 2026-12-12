# Special conversions

A dictionary lists words. It cannot list every number in every way of writing
it, today's date, or the answer to `1+1=`, and a symbol such as `→` listed as
a word for `やじるし` would compete with `矢印` in every sentence. tsubame adds
those candidates in one stage that runs after the dictionary search: *candidate
rewriting* ([`crates/tsubame-core/src/rewrite`](../crates/tsubame-core/src/rewrite/mod.rs)).

This page lists every special conversion, what triggers it, where its
candidates go in the list and why, what the converter learns from them, where
the data comes from, and what is left out.

> **How this was checked.** The examples on this page were produced by an AI
> model running `tsubame convert --now 2026-12-10T13:05` with the dictionary
> that `scripts/fetch-data.sh` and `tsubame dict build` make, and the rules
> below each have an automated test. **No person has typed these into an
> application yet**: the engine host passes the lists on, and the Windows
> frontend shows them, but nobody has looked.

To see a list: `tsubame convert -n 12 100えん`. `--now 2026-12-10T13:05` fixes
the clock, and `--no-rewrite` shows what the search alone finds.

## What is offered

### Numbers

Triggered by a candidate that writes a number: digits that were typed
(`100えん`), a number that was spelled out (`ひゃくにじゅうさん`,
`にせんにじゅうろくねん`), or a word with a native reading that stands for a
number (`ふたり`, `とおか`, `はたち`). The forms are made from the candidate
the search found, so the counter and everything else in it stay as they are.

| Form | Example | Offered |
| --- | --- | --- |
| Half-width digits | `100円` | always |
| Full-width digits | `１００円` | always |
| Digit grouping, half- and full-width | `12,345円`, `１２，３４５円` | from 1,000 up; not for years |
| Kanji | `百円`, `一万二千三百四十五円` | always (years: after `二〇二六年`) |
| Digits with 万, 億, 兆 | `1万2345円`, `3兆` | from 10,000 up; not for years |
| One kanji per digit | `一〇〇円`, `二〇二六年` | always |
| 大字 | `壱百円`, `壱万弐千参百四拾五円` | with `円`, or when the number stands alone |
| Circled | `⑫` | 0 to 50, when the number stands alone |
| Roman numerals | `Ⅻ`, `ⅻ` | 1 to 12, when the number stands alone |
| Hexadecimal, octal, binary | `0x4D2`, `02322`, `0b10011010010` | typed digits standing alone |

```text
100えん                  100円  １００円  百円  100えん  100園  一〇〇円  壱百円  …
12345えん                12345円  １２３４５円  12,345円  １２，３４５円  一万二千三百四十五円  1万2345円  …
1234                     1234  １２３４  1,234  １，２３４  千二百三十四  一二三四  壱千弐百参拾四  0x4D2  02322  0b10011010010
にせんにじゅうろくねん   二千二十六年  2026年  ２０２６年  二〇二六年  令和8年  …
ふたり                   二人  2人  ２人  …
3じ15ふん                3時15分  ３時１５分  三時十五分  …
2026ねん12がつ10にち     2026年12月10日  ２０２６年１２月１０日  二〇二六年十二月十日  …
```

Details:

* The first candidate is whatever the search puts first; this stage never
  changes it (rule 1 below). With the Mozc open-source dictionary that is
  digits for typed digits and usually kanji for a spelled number.
* `1,234`, `1、234` (the comma key in Japanese input) and `3.14`, `3。14`
  are read as one number. A number with a decimal point, or with leading
  zeros (`007`), is offered in half-width, full-width and, for leading zeros,
  one-kanji-per-digit forms only.
* Numbers are read as numbers below 10^16 (up to 9,999 兆 …); longer rows of
  digits get the digit-by-digit forms only.
* When a candidate has several numbers (`2026ねん12がつ10にち`), they are
  written alike: all half-width, all full-width, all kanji.
* In a sentence, the forms are not in the sentence's list; see rule 4.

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
| `こんげつ`, `らいげつ`, `さらいげつ`, `せんげつ`, `せんせんげつ` | a month | `1月`, `2027年1月`, `2027/01`, `令和9年1月` |
| `ことし`, `こんねん`, `ほんねん` | this year | `2026年`, `令和8年` |
| `らいねん`, `みょうねん`, `さらいねん`, `きょねん`, `さくねん`, `おととし`, `いっさくねん` | a year | `2025年`, `令和7年` (every era the year had) |
| `いま`, `じこく`, `げんざいじこく` | now | `13:05`, `13時05分`, `午後1時5分` |
| `にちじ` | date and time | `2026/12/10 13:05`, `2026年12月10日13時05分` |

**The clock.** The core never asks the operating system for the time. Whoever
runs it gives it a clock (`tsubame_core::Clock`): the engine host and the
command-line tool give it the machine's local time (read with `localtime_r` on
Unix and `GetLocalTime` on Windows, no new dependency), and tests give it a
fixed moment. Without a clock no date is offered. The date is computed when the
list is made, so a composition that stays open over midnight shows the new day
the next time a list is asked for. Dates are in the proleptic Gregorian
calendar, years 1 to 9999; eras from 明治 (1868-01-25) to 令和.

### Era years

Triggered by a year in a candidate, in either direction.

```text
へいせい20ねん    平成20年  2008年  …
れいわがんねん    令和元年  2019年  …
2008ねん          2008年  ２００８年  二〇〇八年  平成20年  …
2019ねん          2019年  ２０１９年  二〇一九年  令和元年  平成31年  …
れいわ8ねんど     令和8年度  2026年度  …
```

A year that two eras share offers both. The era of a whole year is by year
number (`2019年` is `平成31年` and `令和元年`); a full date is converted by its
day.

### Calculator

Triggered by an expression that ends in `=`: digits, `+ - * / ^`, parentheses
and a decimal point, up to 64 characters. Keys that arrive as other characters
in Japanese input are read as the keys they came from (`ー` as `-`, `・` as `/`,
`。` as `.`, full-width forms of all of them).

```text
1+1=        1+1=  2  1+1=2
(1+2)*3=    (1+2)*3=  9  (1+2)*3=9
10/4=       10/4=  2.5  10/4=2.5
1/0=        1/0=
```

Arithmetic is in 64-bit floating point, printed with up to twelve significant
digits; a result that is not a finite number is not offered.

### Postal codes

Triggered by a postal code typed with its hyphen: three digits, a hyphen,
four digits (`100-0001`). The hyphen may be any of `-`, `ー`, `－`, `−` and
`‐`, because a keyboard in kana input gives `ー` for that key. The default
dictionary contains the codes (see [Data](#data)); in one built with
`--no-postal` nothing is offered.

```text
100-0001    100-0001  東京都千代田区千代田  〒100-0001 東京都千代田区千代田
452-0961    452-0961  愛知県清須市春日明河原  愛知県清須市春日一番割  …
1000001     1000001  １０００００１  1,000,001  １，０００，００１  百万一  100万1
            東京都千代田区千代田  〒100-0001 東京都千代田区千代田  一〇〇〇〇〇一  壱百万壱  0xF4241  …
```

**Seven digits without a hyphen offer the address too, after the number.**
Exactly seven digits, half-width or full-width (`1000001`, `１０００００１`),
that are a code in the table; a trailing particle is left out as for every
trigger (`1000001は`). Such a reading is usually a number, so its first
candidate stays the number (rule 1), and the addresses come after the
number's common forms (`１０００００１`, `1,000,001`, `百万一`, `100万1`) and
before its rare ones (`一〇〇〇〇〇一`, `壱百万壱`, other bases): seventh and
eighth for `1000001`, on the first page of the candidate window. A code
that covers many towns has the first eight there and the rest at the end
(rule 7). Six or eight digits, or seven that are not a code, get no
address.

This was the project owner's decision (2026-12-11), made knowing that
Google Japanese Input does not do it and that what Microsoft IME does is not
confirmed. Mozc's dictionary build writes each code's reading as `XXX-XXXX`
(`src/dictionary/gen_zip_code_seed.py`), so only the hyphenated code
converts there. For Microsoft IME no statement by Microsoft was found. Two PC
makers' support pages only say "type the postal code"
([HP](https://jp.ext.hp.com/v-ivr/common/os-howto/faq/116/),
[Fujitsu](https://www.fmworld.net/cs/azbyclub/qanavi/jsp/qacontents.jsp?PID=4003-8683));
a 2026 [article](https://digital-dive.com/column/4351/) says to type the
hyphen and that `1000001` "may not be converted to an address"; another
[2026 article](https://way2se.ringtrees.com/20260114-01/) says to try both.
An AI model read these pages; nobody on this project has typed a postal code
into Microsoft IME. Before that decision tsubame offered no address for seven
digits, so that a price or a count was never followed by an address that
happens to have its code; placing the address after the number's common
forms keeps it out of the way of someone who typed a number.

A code that covers several towns offers each. Japan Post's notes in the town
column (`以下に掲載がない場合`, `（次のビルを除く）`, ranges of 地割) are left
out, so such a code gives the municipality. Only the addresses of the general
file are known: the separate codes of large offices (大口事業所個別番号) are
not.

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
  default): about two thousand symbols with their readings, including ones
  typed as ASCII (`->` gives `→`, `...` gives `…`). Rare groups (変体仮名,
  kana with unusual marks, Ainu kana, hieroglyphs) are kept only under
  readings of three kana or more, so that `あ` does not list them.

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
Emoji up to Unicode Emoji 16.0 are offered, on the reasoning that an emoji the
receiving system cannot draw is worse than none; skin-tone variants are not in
the data. Whether an emoji can be drawn in the candidate window is up to the
frontend's font.

### Single kanji

Triggered by the whole reading or phrase being a reading in Mozc's table of
kanji by reading (`single_kanji.tsv`; at the pinned commit 3,724 readings
in kana with 23,682 kanji, and two lines whose reading is not kana, which
are left out): `かん` offers `汗`, `乾`, `看`, `患`, `監`, … Each reading's
kanji are in the table's order, which puts the common ones first (they
appear to be sorted by school grade and stroke count; Mozc offers them in
the same order). A few lines of the table give a kanji with its kana
ending (`恵み` for `めぐみ`); that is offered as written.

The dictionary already has many kanji as words of their own (`感`, `間`,
`館` for `かん`); those stay where the search put them. Only the others are
added, after the words (rule 9 below):

```text
かん   感  間  館  干  甘  官  観  管  🥫  巻  缶  …  霞  汗  函  柑  看  竿  莞  陥  乾  患  喚  …
きた   きた  来た  北  着た  キタ  喜多  ⬆️  …  木多  来  阿  鍛  來  釟  期他  …
```

**A list goes on in pages** (protocol 8). One reply carries at most 64
candidates, and readings with many words in the dictionary fill the first
64 before rule 9's place: on the first page `こう` and `しょう` get none of
the added kanji (for `こう` that leaves out `交`, `構`, `硬`, `降`, among
259), `かん` gets 15 of its 133 and `き` 24 of 171. The candidate window
asks for the next 64 when the user moves past the last candidate it has
([ipc-protocol.md](ipc-protocol.md), `PHRASE_PAGE`), so the rest come on
the pages after: with them, every kanji of every one of the 3,724 readings
is in its list (none is left without, against 333 that get none within the
first 64; all 18,765 kanji the lists lacked, against 13,829 within it).
The longest list is that of `こう`, 505 candidates, its last kanji at
place 333; a list may hold 1,024.

The pages after the first are one list with it, as one longer reply would
have it, rewritten by the same rules (rule 9 places the kanji in the whole
list). For that the search behind the rest of a list goes further than
the first page's: up to 256 drafts of the phrase instead of the 64 asked
for, fewer for a long phrase (8,192 characters of drafts at most, never
fewer than the first page asked for); `tsubame bench ipc` times the
pages through the host. The longer search does not
reorder what the shorter one found: the whole list starts with the 64 a
single request gets, in their order (checked on all 3,724 readings; the
reading in hiragana and katakana, which a first page always has, are the
exception and stay where the first page put them). The host sends the
first page as a single request would and keeps it; the pages after it are
the rest of the whole list without what the first page had, so no text
comes twice and none is skipped. Rule 10 below is the one rule that
looks at every ordinary candidate the search found, so in a whole list it
moves only the registered words that the first page's search found too:
those are second on the first page and in the whole list, and one that
only the longer search reaches stays where its cost puts it, after the
first page, rather than in front of what the window already shows.

Microsoft IME has single kanji as a separate system dictionary, off by
default; Google Japanese Input appends them to every phrase's list, as here
(Mozc's `SingleKanjiRewriter`). Neither is switched off in tsubame yet:
there is no setting for it.

## Where the candidates go

Ranking is the hard part: `きょう` has to keep giving `今日` first, and the
ordinary candidates behind it must stay within reach. The rules, each with a
test of that name in
[`convert/tests_rewrite.rs`](../crates/tsubame-core/src/convert/tests_rewrite.rs):

1. **The first candidate is the search's first candidate.** This stage never
   changes what is shown without the user asking for a list. (It runs only
   when a list is asked for.)
2. **Ordinary candidates keep their order.** A special candidate is put
   between two of them; none is removed and none overtakes another.
3. **A text is listed once**, at the earlier of the places it would have.
4. **Number forms follow the candidate they are forms of.** They are made
   for the first of the top three ordinary candidates in which every phrase
   (文節) has a number: `100えん`, `3じ15ふん`, `2026ねん12がつ10にち`. The
   everyday forms (`１００円`, `百円`) come directly after that candidate and
   the rare ones (`一〇〇円`, `壱百円`, `0x64`) after the first three ordinary
   candidates. A longer conversion gets none: its candidates are whole
   sentences, and a form of one number in it would push another reading of
   the sentence out of the list. The phrase with the number has the forms in
   its own list, which is where a user goes to change one word.
5. **Everything else is triggered by the whole reading**, or the whole phrase,
   apart from the particles that end it. `きょうはあめ` offers no date in the
   sentence's list.
6. **Such candidates come after the ordinary candidates that are words for the
   same reading**, up to three of them: `きょう` gives `今日`, `きょう`, `教`
   and then the dates; `やじるし` gives `矢印` and then `→`, because the next
   ordinary candidate there is no longer a word but a guess at a phrase. The
   answer to a calculation and a postal address come directly after the first
   candidate. Emoji come after six ordinary candidates, because their readings
   are everyday words.
7. **At most eight candidates of one kind stand at the kind's place.** A
   reading with more (`きごう`, `かおもじ`, a postal code that covers many
   towns) has the rest after the last ordinary candidate.
8. **The user's own data comes first.** See the next section.
9. **Single kanji come after the words.** The kanji the list does not have
   yet follow the ordinary candidates that are words for the reading (one
   word, followed by the particles that end the first candidate, if any)
   and those within 5,000 cost units of the first candidate (a factor of
   about 20,000 in probability; Mozc drops candidates further behind than
   about 6,900 altogether). They go before the first ordinary candidate that
   is neither: `かん` has its 48 words first and the kanji before the guess
   `家ん`, and `きた` has `来た`, `着た` and `木多` before them because those
   are close to the first candidate. All of them stand there, in the order
   of the data; rule 7 does not cut them to eight, since the whole list is
   what a user is looking for there.
10. **A registered word comes second.** An ordinary candidate that is one of
    the user's registered words, or a form of one, over the start of the
    reading and followed only by particles and auxiliaries written as typed
    (`映え|ない`, `乞う|た`, `翼沙|に`), is put directly after the first
    candidate, as Mozc's `UserDictionaryRewriter` does; several keep their
    order. A registered word inside a longer reading moves nothing. When
    the search's best few have no such candidate, the session searches for
    one (up to four registered words that start the reading): `こうた` has
    a dozen names before `乞うた`. See [user-data.md](user-data.md), "Where
    a user's word stands".

The numbers in these rules (three, six, eight, 5,000) are constants at the
top of `rewrite/mod.rs`. They were chosen by reading lists, not tuned on data: there
is no data on which special candidate a person wanted.

```text
きょう    今日  きょう  教  2026/12/10  2026-12-10  2026年12月10日  令和8年12月10日  12月10日(木)  木曜日  強  共  鏡
ねこ      猫  ねこ  ネコ  (ΦωΦ)  (=^・^=)  (=^・・^=)  ((≡ﾟ♀ﾟ≡))  根子  ね子  眠子  🐈  🐈‍⬛
```

## Learning and the user dictionary

* **User-dictionary words** are ordinary candidates and win or lose by
  cost, except that rule 10 puts one second when it is what was typed.
* **A suppressed spelling** (`抑制単語` in the user dictionary) is not offered
  by this stage either, and cannot be committed through it.
* **A number form or an era year that was chosen is learned as a word.**
  Choosing `２０２６年` for `2026ねん` twice makes it the first candidate, in
  sentences too, exactly like any other learned word
  ([learning.md](learning.md)); `undo` takes it back. What is learned is that
  spelling of that number: choosing `２０２６年` does not teach `２０２７年`.
  Numbers of more than eight digits are not learned, so that telephone and
  card numbers do not end up in the learning file. The learned word is a
  number to what follows it: after `百` was chosen for `100`, `100えん` is
  `百円`, with the counter that followed the digits. (At first it was a
  word of no particular class and the same reading came out as `百園`. No
  benchmark has a user who chooses a number form, so none showed it; it was
  found by trying reconversion on such text.)
* **A symbol, a 顔文字 or an emoji that was chosen is remembered as a
  preference for that reading**: from then on it comes directly after the
  first candidate, the most often chosen first. It is not learned as a word,
  because then `🐱` chosen once for `ねこ` would turn up in `猫がいる`.
* **A single kanji that was chosen is remembered as a preference for that
  reading**, like a symbol: `乾` chosen for `かん` comes directly after the
  first candidate for `かん` (and `かんで`) from then on, and is never put
  into a sentence by the search. It was first learned as a word, as a kanji
  that the dictionary lists is; in the learning benchmark that turned
  `田`, chosen for `だ` in a name, into the `だ` of `スタートだ`, and lost a
  sentence net. A kanji the dictionary lists as a word (`缶` for `かん`) is
  an ordinary candidate and is learned as any word is.
* **Dates, answers and addresses teach nothing.** A date would be wrong
  tomorrow, and an address would be written into the learning file. They
  are not kept in the input history that suggestions come from either,
  and neither are numbers of more than eight digits
  ([suggestions.md](suggestions.md#the-input-history)).
* With learning off, or in a private session, nothing of the above is
  recorded.
* **Text that is converted again** ([reconversion.md](reconversion.md)) is
  read back and split into phrases as without this stage, and the lists of
  its phrases have the stage's candidates like any list: `100円` selected
  and converted again offers `１００円` and `百円`. Choosing one teaches what
  reconversion teaches, the stretch that changed, so here the number form
  and not the counter. A symbol or an emoji in the text is read back as
  itself; only symbols that can be typed (`→`) have a list.

## The neural lane

The model never sees a special candidate unless it asks for one. The first
candidate is the search's (rule 1), so the draft the model verifies is the
same as before. When the model wants digits where the draft has kanji
(`ごじゅうにん` → `50人`), it says so as a prefix constraint, and the core's
prefix search can now follow it: under a prefix that contains digits, the
half- and full-width forms of the numbers in the reading are words of the
lattice. This replaces the neural crate's own admission of numerals, which did
the same for fewer cases with its own number parser. The verifier accepts
such a number only where a word of its draft begins, and takes it back if the
model objects to any digit of it ([architecture.md](architecture.md#the-neural-lane),
"Words the lattice lacks"), so a
reading that happens to spell a number inside a word (`じゅうに` in
`あすじゅうに`, 明日中に) is not turned into one. Symbols, dates, emoji and
the other kinds are never offered to that search, so the model cannot be
steered into them. The lane verifies the first candidate only; it does not
look at the rest of the list, so a special candidate the user picks from it
is not something the model gets to correct.

**In the engine host** the lane verifies on a lattice of its own, a session
like any other, so the digits and the two rules are there as in one process
(the loop is the same code on any lattice). The host hands the words that
the lane's lattice *added* to the connection's lattice; the special words of
this stage are not among them (`Session::added_words`), because in another
lattice they would be ordinary words that every search may use, and the
first candidate would change. The connection's session makes its own when it
is asked for the verified text, and a commit of that text teaches what it
teaches in one process. A user who is shown `45年` and commits `四十五年` has
corrected the model like anywhere else, and the lane leaves `四十五年` alone
from then on.

What was checked, all by tests and CI and none by a person typing: the lists
for special readings through the host are the lists of a session in one
process, word for word (host tests with a small dictionary; and in CI, 25
readings with the real dictionary and the real model, `neural lane through
the engine host`); committing a special candidate through the host teaches
the same; the digits and both rules through the host's lane with a stand-in
model. For this the host and `bench accuracy` take `--now`, a fixed date and
time: the host otherwise reads the system's clock and the benchmarks have
none.

## Data

| Data | Source | In the default dictionary | Compiled size |
| --- | --- | --- | --- |
| Number forms, dates, eras, calculator, 192 symbol readings | written for tsubame, part of the program | always | — |
| Symbols, 顔文字, emoji by reading | Mozc's `symbol.tsv`, `emoticon.tsv`, `emoji_data.tsv` at the pinned commit | yes | 267 KiB (6,261 readings) |
| Single kanji by reading | Mozc's `single_kanji.tsv` at the pinned commit | yes | 186 KiB (3,724 readings; same table as the row above, which is 453 KiB for 9,433 readings with them) |
| Postal codes | Japan Post's `utf_ken_all.csv`, edition of 2026-11-30 | yes | 2.5 MiB (124,190 rows) |

Both tables are optional sections of the dictionary file, and a dictionary
without them works: `tsubame dict build --no-special` leaves the first one
out and `--no-postal` the second. `scripts/fetch-data.sh` downloads the
postal file with everything else (`--no-postal` skips it), `dict build` finds
it next to Mozc's data (`--postal <FILE>` names another), and the CI
benchmarks and the Windows package are built with it. With both tables the
default dictionary is 62.7 MiB, 3.0 MiB of it this stage's (the index for
reverse lookup, which came later, is 3.3 MiB of it). The single kanji are
entries of a new kind in the same table: a build from before them skips
entries of a kind it does not know, so the file format did not change.
`tsubame dict info` shows what a file contains. Licences and notices are in
[`THIRD_PARTY_NOTICES`](../THIRD_PARTY_NOTICES) (the sections "Mozc open-source
dictionary data" and "Japan Post postal code data").

**Postal codes are in the default dictionary by the owner's decision**
(Mozc ships the same data, 2.5 MiB does not matter, and a postal code that
converts without a special build is worth more than either concern below).
What a user or a packager should know about this data:

* *Terms.* Japan Post does not publish the file under a named licence. Its
  description of the file says, under 「使用・再配布・移植・改良について」:
  「郵便番号データに限っては日本郵便株式会社は著作権を主張しません。自由に配布
  していただいて結構です。」 (for the postal code data only, Japan Post does
  not assert copyright; you are free to distribute it). The site's general
  terms reserve all rights and forbid redistribution without consent, and say
  that a site's own terms take precedence where it has them; no page says in
  so many words which applies to this file. tsubame relies on the statement,
  as Mozc and many others do. `THIRD_PARTY_NOTICES` quotes both, and a
  dictionary that contains the data should be distributed with that file.
* *Staleness.* Japan Post replaces the file every month: municipalities
  merge, towns are renamed, codes are added and withdrawn. **tsubame has no
  way to update a dictionary**, and the engine never uses the network, so a
  dictionary holds the edition it was built from until somebody builds
  another, and an installed one gets older every month without saying so.
  The fetch script pins one edition (through a mirror that keeps each edition
  under version control, because Japan Post's own address always serves the
  latest); moving to a newer one is a change of a commit and two checksums in
  the script. The build records the edition in the dictionary's notes
  (`postal_edition=2026-11-30` in `tsubame dict info`), which is the only
  place a user can see how old the addresses are. How a newer dictionary
  reaches an installed tsubame is not designed; it is the same question as
  for the main dictionary and the neural model.
* *Size.* 2.5 MiB of 62.7 MiB.

## What was measured

Numbers are from CI runs on GitHub-hosted runners: the run of the pull
request that added the stage, and the run on `main` just before it. An AI
model also compared the two versions item by item on a development machine;
what that showed is stated in words, without that machine's numbers.

**Accuracy of the first candidate cannot change** by rule 1, and did not:
with the dictionary lane, 108 of 200 on AJIMEE-Bench and 1,007 of 2,167 on
the KNB dev set before and after, the same items right and wrong. The share
of items with an accepted output among the first ten candidates did not
change either (171 and 1,654). That second number is the one the stage could
have hurt, by pushing ordinary candidates down: an earlier version of rule 4,
which gave number forms to sentences, lost a net three KNB items from the
first ten, and that is why sentences get none.

**What each set can tell.** The KNB set types numbers as digits (`3にん`):
232 of the 2,167 dev sentences have digits in the reading, so it says
whether the stage leaves sentences with numbers alone, and it cannot say
whether a spelled number gets its digits. AJIMEE-Bench spells numbers out
(`さんびゃく`; no reading has a digit) and expects digits in 16 of its 200
items, so it is the set on which digits matter; but the stage does not
change the first candidate, so the dictionary lane's score there cannot
improve from it. Those items are won by the neural lane, which now gets its
digits from the core's search. Neither set has dates, symbols, emoji or
postal codes: for those there is no measurement of whether the right
candidate is offered at the right place, only the rules and their tests.

**With the neural lane**: 173 of 200 on AJIMEE-Bench before and after, and
1,243 and 1,244 of 2,167 on KNB dev (the two CI runs were on different
processors, which alone moves a sentence or two). In the item-by-item
comparison on one machine, no item became wrong on either set and one KNB
item became right. Words admitted from the model went from 7 to 1 results on
AJIMEE-Bench and from 16 to 5 on KNB dev, the difference being numerals.

**With postal codes in the dictionary** (they were added to the default one
after the runs above): the dictionary lane's numbers are the same, 108 and
171 of 200 and 1,007 and 1,654 of 2,167, and so are the neural lane's in CI,
173 and 1,244. On the development machine, the results of all four runs
(both sets, with and without the neural lane) were the same, reading by
reading, as those of the build without postal codes. This is as it must be:
no reading of either set has the shape of a postal code, and nothing else
looks at the table. That also means **no measurement says anything about
the postal candidates themselves**; they have their tests, and an AI model
read the lists for a few codes.

**With the neural lane in the engine host.** The lane moved into the engine
host on `main` while this stage was in review, and the two were merged. The
numbers of the CI run after that, against the run on `main` at the commit
that put the lane into the host: the dictionary lane has the same four
numbers again; the neural lane has 173 of 200 on AJIMEE-Bench on both sides
and 1,244 against 1,243 of 2,167 on KNB dev, in one process and through the
host alike (no first candidate differs between the two ways on either set;
the neural jobs of the two runs were on the same processor models). In the
learning simulation through the host, verification with learning has 1,271
against 1,270. Results with a word admitted from the model are 1 against 7
and 5 against 16, as before the merge. The item-by-item comparison on one
development machine was repeated against that `main`: with the dictionary
lane no first candidate differs and the same readings have an accepted
output among the first ten; with the neural lane one KNB item became right
(`3斤` where the model had settled for `3銀`), none became wrong, and six
outputs that were wrong before are wrong with another text.

The 25 readings of `crates/tsubame-cli/benchdata/special-readings.json`
(number forms, eras, sums, symbols, 顔文字, a postal code, dates, the time,
three sentences with numbers) give the same list of candidates in one
process and through the host, which CI now fails on if it is ever not so.
An accepted output is among the first ten for all 25 and at the top for 10
(7 before the model has spoken). That says the lists are the same and that
the candidates exist; 25 readings chosen by the author of the stage say
nothing about how often the right one is first.

**Speed.** The engine host reads the whole dictionary to verify it when it
starts, so the two tables of this stage are hashed and checked on every
start, and they stay in its memory: 63 to 64 MiB resident in that CI run,
where `main` had 60 to 61. The keystroke path and the best candidate do not
go through the stage. A list of ten candidates costs about 5 µs more at the
median when the stage has nothing to add, and about 17 µs more when it does;
the tables are in
[benchmarks.md](benchmarks.md#latency-of-a-candidate-list-with-special-conversions).

**Single kanji** (added later, in their own pull request). An AI model
compared the versions before and after item by item on a development
machine. With the dictionary lane, every item of both sets has the same
output and the same first ten candidates, as rule 1 and the placement
after the words require. The learning simulation scores the same
sentences right and wrong as before (107 fixed, 34 broken); 12 more of
its commits are now texts the dictionaries can spell (2,154 of 2,167,
through a kanji the dictionary had no word for), which changes the wrong
output of 5 sentences that stay wrong. A first version that learned a
chosen kanji as a word lost one sentence net (`田` for `だ`, see
[Learning](#learning-and-the-user-dictionary)); that is why it is a
preference. The suggestion benchmark can type 12 more sentences through
and its shares move by 0.1 point at most. Speed, on the same machine with
the two builds run in turn: conversions, keystrokes and lists of ten are
the same within the noise; committing a special candidate costs about
4 µs more at the median, because the stage now also looks through the
kanji of every stretch of the reading, and less than before at the 95th
percentile, because it no longer compares each candidate with every
earlier one. The pull request has the CI runner's figures.

## Weak points of this design

Written by the AI model that built the stage, so that the next person to
change it knows where it is thin.

* **The placement constants are not measured.** Three listed words before a
  date, six before emoji and eight candidates per kind were chosen by reading
  lists. There is no data on which special candidate a person wanted, and no
  person has used these lists in an application.
* **Rule 4 is blunt.** `きょうは100えん` gets no number forms in its own list
  and depends on the phrase's list, which needs phrase editing that no person
  has used either.
* **Digits are handled in two places.** The core offers them and the neural
  lane's verifier guards them. The two guards came from two regressions on
  the KNB dev set; a reading that needs a third would not show on that set.
* **Special words are a second kind of word in the lattice.** The
  unconstrained search must never see them and learning has to step around
  them; both are held by tests, not by the types.
* **Postal codes age.** The dictionary carries one month's edition and
  nothing replaces it (see [Data](#data)).
* **One choice of a number form goes a long way.** Whoever chooses `百` for
  `100` once gets `百円` and `百人` from then on, until they choose the digits
  again. That is what "learned as a word" means, and whether people want it
  was not asked of anybody. The class of that word was wrong until a late
  check by hand, which is a sign of how little of the learning of special
  candidates is covered by anything but the tests written with it.
* **Rule 9 judges "word" from the search's own list.** A rare name
  spelling that the dictionary has (`耿`, `鳫` for `かん`) is a word and
  stays above the kanji if it is near the first candidate, and goes below
  them if it is far behind and after a guess. The margin of 5,000 was
  chosen by reading the lists of a few dozen readings, not measured on
  what people pick.
* **The name.** "Rewriting" here means adding candidates to a list, after
  Mozc's word for it, while [live-conversion.md](live-conversion.md) uses
  "rewrite" for a change of what is displayed while typing.

## What is left out

| Not done | Why |
| --- | --- |
| Changing the first candidate (`にせんにじゅうろくねん` → `2026年` first) | Rule 1. Which spelling a writer wants is not knowable from the reading; the neural lane and learning decide it. |
| A learned *style* (choosing `２０２６年` teaching full-width for all numbers) | Learning is per reading and spelling. A style setting belongs with the settings that do not exist yet. |
| Number forms in a sentence's own list | Rule 4: measured, they pushed other readings of the sentence out of the first ten. The phrase's list has them. |
| Spelled decimals (`いちてんご` → `1.5`), fractions, negative numbers | Not written. |
| Typed dates and times without units (`1210` → `12月10日`, `1305` → `13:05`) | Too many false triggers for four typed digits without a way to rank them. |
| Dates anywhere but as a whole reading or phrase (`きょうのよてい` in one list) | Rule 5, for the same reason as rule 4. |
| Superscript and subscript digits, Roman numerals above 12, circled numbers above 50 | Rare; the characters for some do not exist. |
| The codes of large offices (大口事業所個別番号) | Japan Post publishes that file in Shift_JIS only; reading it needs a decoder the project does not have. |
| The first three or five digits of a code giving the municipality | A [2008 article](https://atmarkit.itmedia.co.jp/fwin2k/win2ktips/1043imezipdic/imezipdic.html) says Microsoft IME's postal dictionary converts three, five and seven digits, and a [2016 question](https://learn.microsoft.com/ja-jp/answers/questions/4928991/ime) on Microsoft's forum describes three digits giving the city. Not checked on a current version, and not written: Japan Post's file has no rows for shorter codes, so they would have to be derived. |
| Address → postal code | Not written. |
| Bringing a newer edition of the postal codes to an installed tsubame | No update mechanism exists for any of tsubame's data. See [Data](#data). |
| Emoji newer than Emoji 16.0; skin tones; an `えもじ` list of all emoji | See [Emoji](#emoji). A list of two thousand candidates is not a usable picker. |
| Notes beside candidates (`大字`, `令和`, the name of a symbol, `単漢字` and a kanji's readings) | A candidate has no field for a note; the candidate window would need one too. |
| A setting to switch single kanji off (Microsoft IME has them off by default) | No setting yet. |
| Katakana word → English spelling, variant kanji, おみくじ, dice, version string | Other rows of [parity.md](parity.md) §2 and §4; none shares this stage's triggers. |
| Full-width digits in the reading (`１００えん`) | They get forms, but the search itself reads them worse than half-width digits (`１００園` first). Frontends send half-width digits. |
