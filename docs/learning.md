# Learning from commits

When the user commits a conversion other than the one tsubame put first,
tsubame prefers it the next time. This document says what is remembered
from a commit and what is not, how learning and the language model work
together, how it is measured, and where it falls short. Where the data
lives, who can read it and how to delete it is in
[user-data.md](user-data.md).

The code is `crates/tsubame-core/src/user/` (the data) and
`Session::commit` and its variants in
`crates/tsubame-core/src/convert/mod.rs` (the learning step).

## The model

**What is remembered** is one number per *(reading, spelling)* pair: a
change to the cost of every word with that reading and that spelling,
whatever its word class. Negative means preferred. `とき → とき: -900` and
`とき → 時: +900` together say "this user writes とき in kana". With each
pair go a count of commits at its last use, how often the user chose it
([How sure a lesson is](#how-sure-a-lesson-is)) and, for a learned word,
its word class. Nothing else is kept: no sentences, no neighbouring words,
no dates.

**The input history is separate.** The whole text of a commit and its
phrases also go into a store of their own, to be suggested while the user
types ([suggestions.md](suggestions.md)). It holds what the user wrote; the
learning data only shows which words were corrected. It obeys the same
switch: with learning off nothing is recorded in it or suggested from it, a
private session records nothing, and clearing what was learned, or taking a
commit back, covers it too.

### What a commit teaches

A commit is compared with what was on screen, and with what the converter
would have put first for the same reading.

* **The converter's own first choice** teaches nothing. Ordinary typing
  moves no number.
* **The text that was shown, committed unchanged,** teaches nothing
  either, also where it is not the converter's first choice (the language
  model's rewrite, or a word live conversion left in kana). Accepting what
  is shown says nothing about the spellings it passed over, and the user may
  not have looked. The commit goes into the input history and renews the
  lessons of its words (*Fading*, below).
* **What the language model wrote, committed as shown,** teaches nothing,
  but where it differs from the converter's first choice it cancels the
  lessons that made the converter put something else there, as long as
  they are not the user's own (`Session::commit_verified`). A lesson the
  user chose twice, one that holds against the model, and any lesson for a
  registered word stay. So a lesson the user never chose does not go on
  putting first what the model keeps correcting.
* **A different text is a correction.** First, the lessons that favoured
  what was on screen are cancelled where the two texts differ
  (`LearningParams::cancel_contrary`): the spelling just written is no
  longer marked as passed over, nor the replaced one as preferred. Then the
  words only the committed text has are made cheaper and the words only the
  converter's choice has are made dearer, by the smallest step with which
  the committed text wins by a margin, repeated against the new first choice
  until the committed text comes first. Without the cancelling, that
  smallest step could leave a strong lesson for the replaced spelling
  standing, to show again in the next sentence with that reading.
* **A text that is not a conversion of the reading** (raw keys, or `neko`
  chosen for `ねこ`) teaches nothing.

A suggestion that is taken is learned from with its whole reading, not the
part that was typed.

### Words the dictionary lacks

A stretch of the committed text that the dictionaries can only spell kana
by kana (a katakana word they do not have) is first added as a *learned
word*, so that the lesson is about that word and not about single kana. It
is two characters long or more. A word the neural lane added to the reading
and the user then committed is added the same way. A commit of what was
shown adds no word: a stretch the model left in kana would become one.

A learned word has the class it had in the text that taught it, and
connects to its neighbours as a dictionary word of that class does. A word
the neural lane added has the class of the word it is a form of (`川` read
`がわ` in `ほそがわ` that of `川` read `かわ`), a number form a number's, an
era year a noun's. A stretch spelled out in kana has no class of its own
and gets that of unknown words, a noun that takes `する`, so it connects
worse than a dictionary word of its own class would.

Class ids mean something only in the dictionary they came from, so the
learning file names that dictionary's classes (a hash of Mozc's `id.def`).
Read with a dictionary of other classes, the learned words stay and get the
class of unknown words. The file is version 1 without classes, 2 with them
and 3 with the user's choices, always the lowest that holds what there is
to keep: a build that does not know a version sets the file aside as
damaged ([user-data.md](user-data.md#damaged-files)).

### Special conversions

A candidate of the rewriting stage
([special-conversions.md](special-conversions.md)) is no path through the
dictionary. What choosing one teaches depends on its kind:

* **A form of a number (`２０２６年`, `百円`) or an era year** becomes a
  learned word. Chosen twice it is the first candidate, in sentences too.
  What is learned is that spelling of that number, not a style for all
  numbers. A number of more than eight digits is not learned: it is more
  likely a telephone or card number than one to keep a spelling for.
* **A symbol, a 顔文字, an emoji or a single kanji from the table of kanji
  by reading** is remembered as a preference for its reading. It moves to
  directly after the first candidate and has no effect on the search, so
  `🐱` chosen for `ねこ` does not turn up in `猫がいる`.
* **A date, a time, the answer to a calculation and an address for a
  postal code** teach nothing. A date or a time would be wrong the next
  time, an answer is worked out again whenever it is asked for, and an
  address would be written into the file.

Nothing is held against the words the converter had there: picking today's
date for `きょう` does not say that `今日` is wrong.

### What carries no lesson

* **Particles and auxiliaries written in kana** (`は`, `の`, `です`). They
  are in nearly every sentence, and one correction in which `は` lost to
  `歯` must not make every later `は` dearer. The word chosen instead still
  carries its half.
* **Single characters the dictionaries only pass through** (digits,
  symbols).
* **A reading of one kana** (`じ`, `わ`), unless the frontend marked the
  commit as the user's choice. A lone `じ` left in kana is too little to
  hold against `時`, and pieces of one kana are in nearly every reading.

### Fading, size and speed

**Fading.** Time is counted in commits, not on a clock. A lesson loses half
its weight every 20,000 commits *since it was last used*, and is dropped
when it no longer matters. Committing a word renews the lesson of that
spelling and not those of the reading's other spellings, so a spelling the
user once passed over fades unless they pass it over again. The first 64
commits between two uses do not count, so a preference in constant use does
not fade. Renewing stops the fading and does not give back what has faded.

| Constant | Value | What it is for |
| --- | ---: | --- |
| `margin` | 500 | How far the committed text wins after a step. Costs are about `-500 · ln(probability)`, so this is a factor of *e*. |
| `max_steps` | 4 | How often a step is repeated, at most, until the committed text comes first. |
| `max_step`, `max_weight` | 6,000; 8,000 | The largest change of one pair in one step, and in total. |
| `half_life` | 20,000 | Commits without use after which a lesson counts half. |
| `min_weight` | 40 | A lesson that has faded below this is dropped. |
| `learned_word_cost` | 6,000 | The cost of a learned word before any lesson about it. A learned word is dropped after four half-lives without use. |
| `refuse_after`, `protect_after` | 1; 2 | Choices after which a lesson holds against the model ([How sure a lesson is](#how-sure-a-lesson-is)). |
| `RENEW_AFTER` | 64 | A lesson in use is renewed once it is this many commits behind, so that ordinary typing does not rewrite the file. The wait itself does not fade it. |
| `MAX_LESSONS` | 20,000 | Pairs kept. Beyond that the weakest, after fading, are dropped. The file is about a megabyte at the limit. |
| `MAX_LESSON_BYTES` | 192 | The longest reading or spelling that is learned, in UTF-8. |

In the simulation below, smaller caps and shorter half-lives do about as
well and break slightly fewer sentences. The defaults are bolder because a
real user expects a correction to stick, which the simulation does not play:
a judgement, not a measurement.

**Speed.** Lessons live in a small trie of readings next to the system
dictionary's, and building the lattice walks both. A commit that agrees with
the converter costs one extra search for the committed text, one that
teaches a few. None of it touches the disk: a thread of its own writes the
file ([benchmarks.md](benchmarks.md#latency-with-the-users-data)).

### Taking back, forgetting, switching off

**Undo.** The changes of a commit are kept until the next commit, and
`Session::undo_commit` (`UNDO_COMMIT` in the protocol) takes them back,
cancelled lessons included. The frontends send it when the user takes the
commit back or deletes it right away. They see that through keys only
(Ctrl+Z, Backspace, Ctrl+Backspace): a text removed with the mouse or a
menu stays learned.

**Forgetting one lesson.** The lessons can be listed, the last used first,
and forgotten one (reading, spelling) pair at a time: on the settings
program's page 覚えたこと
([user-data.md](user-data.md#seeing-what-was-learned)), or with
`LIST_LESSONS` and `FORGET_LESSON`. Lessons that have faded to nothing are
not listed. Forgetting a pair leaves the other lessons of its reading: a
correction from `橋` to `箸` leaves two, `箸` preferred and `橋` passed over,
and forgetting the first still keeps `橋` back. With all of them forgotten,
the reading converts as the dictionaries have it. The change applies from
the next conversion of every connection, the neural lane's included.

**Off, and clear.** With learning off nothing is learned *and* nothing
learned is applied: conversions are those of the system and user
dictionaries alone. What was learned is kept until it is cleared, and
clearing forgets everything, in memory and on disk.

### Where nothing is learned

**Password fields and private mode.** In a secure-input context, and
everywhere while private mode is on, nothing is learned and the commit
leaves no trace ([user-data.md](user-data.md#secure-input)). On Windows a
browser's private window is a secure-input context too; macOS does not say
that a window is private, so there private mode is for that. In private mode
and in such a window, what was learned before still applies; in a password
field nothing is converted at all.

**Text that is converted again.** The text a reconversion
([reconversion.md](reconversion.md)) finds in the document may not be the
user's writing. Committed unchanged, or cancelled, it teaches nothing.
Otherwise each stretch the user changed is learned on its own, as if it had
been typed and corrected there. Undo takes it back like any commit.

**Sandboxed applications on Windows.** A commit from a Store application,
the Start menu's search box, Settings or a low-integrity process changes
nothing that is kept: no lesson, no learned word, no renewal, no entry in
the input history. That includes reconversions, number forms and symbols.
What was learned elsewhere applies there, and the committed text is still
the context of that connection's next conversion. A sandboxed application
may be hostile, and lessons from it would steer the user's conversions in
every application and could crowd real lessons out. The price is that
corrections made there are not remembered
(`Session::set_teaching(false)`;
[ipc-security.md](ipc-security.md#the-contract-of-a-sandboxed-connection)).
On macOS, applications in App Sandbox teach like any other: the input
method is a process of its own there, and keys an application makes itself
do not reach it ([macos-frontend.md](macos-frontend.md#applications-in-app-sandbox)).

## Why this model

**Per word, not per sentence.** Remembering whole conversions is exact and
never wrong, but a sentence is rarely typed twice.

**Without neighbouring words.** About half of the sentences the dictionary
lane gets wrong on KNB dev differ from the reference only in spelling, kana
or kanji for the same word (573 of 1,160 by `bench learning`, which compares
the two texts alone; the failure kinds of `bench accuracy`, which count more
as spelling, give 674). Such a preference recurs in sentences that share
nothing else, so a lesson tied to the words around it would not carry over.
The price is paid on true homophones: `行って` and `言って` are both right, in
different sentences, and this model learns whichever was corrected last.
Lessons that hold only after a given word settle such a conflict where it
repeats, but did no better on KNB dev, and they would write pairs of the
user's words into the file. Lessons tied to the class of the word before
fire in sentences that share only that class.

**Both sides of the choice.** Making only the committed words cheaper
recovers less and breaks more. A bonus on `とき` large enough to beat `時` in
one sentence also makes `とき` win against everything else that could stand
there. A penalty on `時` is specific to the word the user rejected.

**Not carried over to other words.** A lesson about `美味しい` is not applied
to `美味しかった`, nor one about `とき` to `こと` and `ため`. Teaching the other
forms of a word gains a handful of sentences for about twice as many pairs
in the file, and with short stems it confuses verbs (`行った` came out
`言った`). A habit per kind of word ("writes formal nouns in kana") broke
more than it fixed: people's spellings belong to words more than to kinds
of word.

**One user's, never shipped.** With all authors of the evaluation set
played as one user, most of the gain is lost: one author's `できる` is
another's `出来る`. So nothing is pre-trained from a corpus.

## The class of the last committed word

A session remembers the word class of the last word it committed. The next
conversion starts from that class instead of from the beginning of a
sentence, for as long as the text before the cursor still ends with what
was committed. After sentence-ending punctuation a sentence begins again.
The class is never guessed from the text itself, because that lowered
accuracy.

Remembering it does not improve accuracy on KNB dev. `tsubame bench context
--data data/eval/knbc-dev.json` cuts each sentence in two, commits the first
half and converts the second: 21 of 2,134 sentences are fixed and 23 broken.
It is kept because it describes what the user is doing, continuing a
sentence, and costs nothing.

## With the neural lane

The engine host also verifies conversions with a language model
([the lane](../crates/tsubame-neural/README.md)). The model reads the
dictionary's first candidate and may replace it, and learning changes what
that candidate is. These rules keep the two from working against each
other:

* **The model reads what the user taught.** The lane verifies on a lattice
  with the connection's own user dictionary and lessons.
* **The model does not overrule the user.** Its objection to a spelling the
  user chose twice, or registered, is passed over
  (`VerifyOptions::taught_margin`, infinite by default), and it may not
  bring in a spelling the user corrected *away from* with a choice
  (`VerifyOptions::refuse_corrected`). It still has its say about the rest
  of the sentence.
* **A word kept from the model that way is not carried to the next
  keystroke** (`VerifyOptions::carry_stop`). The user's spelling for a
  short reading (`字` for `じ`) holds while that is all there is. Carried on,
  it would stop the dictionary from writing a longer word over it once more
  is typed (`辞書` for `じしょ`), and a sentence once committed in kana would
  stay in kana through every correction.
* **A full name in the dictionary is kept from the model, not from the
  user** (`VerifyOptions::full_name_margin`). Once the user has chosen
  another spelling over it, it is protected no longer, and the model does
  not bring it back.
* **A correction of the model's choice is a correction.** If the frontend
  has had a verified conversion for a quarter of a second and the user
  commits something else, one more step is taken against it
  (`Session::commit_shown`). Otherwise a user whose spelling the dictionary
  lane already agrees with could correct the model for ever: there would be
  nothing to learn. The host notes a verified conversion as told before it
  sends it, so a commit that comes back at once is compared with it too.
  When the lane sent two results for a reading
  ([overtime](architecture.md#the-neural-lane)), a commit of the first
  is a commit of what was shown and no correction of the second, unless the
  user chose it from the list.
* **The width of typed digits is not a correction.** Frontends show and
  commit the digits of a live composition full-width (`１００円`), where the
  host has them as typed (`100円`). The host compares and learns in its own
  width, or every such commit would teach the words beside the number.

**In live conversion** ([live-conversion.md](live-conversion.md)) the
display policy decides what the user sees, and part of it may still be
kana.

* A commit of exactly what was displayed teaches nothing. That includes the
  model's rewrites and a reading too short to be converted.
* Where the model changed words of the display (`Piece::model_changed`),
  such a commit cancels the lessons it contradicts there, as above.
* If part of the display was still kana that the policy was about to
  convert, not even the input history records the commit
  (`Session::commit_unlearned`): the policy held those words back, the user
  did not choose them.
* The same goes for a commit with keys still pending: `みかn` is committed as
  `みかん`. The user accepted a word they had not finished typing, and the
  host does not take the text for a suggestion of the same spelling, which
  would teach みかん over 蜜柑. It cannot tell that commit from picking just
  that suggestion on the list, so that teaches nothing either.
* A word ended with a single `n` is finished once it is converted
  ([live-conversion.md](live-conversion.md#an-n-at-the-end)): `mikan`, Enter,
  Enter counts as `mikann` does. So does a commit with the `n` still pending
  whose text is what the whole reading converts to.
* "What was displayed" includes, for half a second after a push, the
  display that push replaced: a frontend's commit may leave before it has
  drawn the last one. A text marked as chosen is never taken for that.
* Any other commit is compared with what the policy had planned.

### How sure a lesson is

A lesson counts the choices the user made behind it. A frontend says which
commits the user chose (`COMMIT_CHOSEN`, [ipc-protocol.md](ipc-protocol.md)):
a text with a phrase taken from the candidates other than the first, or
written out with a conversion key (F6 to F10) or taken as the same form
from the block at the end of the list ([candidate-list.md](candidate-list.md)).
An Enter on what was converted or displayed is a plain commit.

* **Every lesson puts its spelling first in the dictionary lane**, whatever
  commit taught it. The choices decide whether it also holds against the
  model (`UserData::taught`).
* **A spelling the user replaced is refused after one choice.** The model
  does not bring it back for that reading.
* **The spelling the user wrote in its place is held after two.** From then
  on the model's objection to it is passed over. A word the user registered
  is held from the start.
* A choice counts for the words where the commit differs from what was on
  screen. At most three are counted.
* A plain commit adds no choice. One that moves a lesson further the way it
  points keeps its count. One that turns it around takes the count away, and
  so does a correction the other way. Undo puts the counts back.
* A lesson from a file of version 1 or 2 counts no choice, since those
  versions do not say which commits were choices.

**Why not hold every lesson at once.** One wrong commit would then do
lasting harm. A sentence committed once in hiragana by a slip leaves lessons
for the readings of the whole sentence, and the model would be kept from
correcting them there and in every later sentence with those readings. So
the model goes on correcting a spelling learned from a single choice, and a
user who means it chooses it again.

**Why refuse sooner than hold.** Choosing from the candidates says that what
was displayed is wrong. If both sides waited for two choices, the correction
would put the right spelling first and the model would write its own over it
again when the sentence is typed again.

### What learning adds to the model

Measured through the host on KNB dev (`tsubame bench learning
--through-host`, 2,167 sentences by 39 authors, tsubame 0.5.2 in CI on
GitHub's runners). "Fixed" and "broken" are sentences turned from wrong to
right and from right to wrong. The dictionary alone has 46.5% where each
sentence stands by itself; here the class of the last commit is remembered.

| | Right | Against | Fixed | Broken | Net |
| --- | ---: | --- | ---: | ---: | ---: |
| Dictionary alone | 46.3% (1,004) | | | | |
| Learning | 49.7% (1,076) | dictionary alone | 105 | 33 | +3.3 points |
| Verification | 57.8% (1,252) | dictionary alone | 291 | 43 | +11.4 points |
| Verification and learning | 59.7% (1,294) | verification | 73 | 31 | +1.9 points |
| | | the model free to overrule the user | 37 | 25 | +0.6 points |

* **Together they are better than either alone.** Learning adds less to the
  model than to the dictionary, because the model already corrects most of
  what a lesson would. Most of what it adds is spelling: by the score that
  accepts other spellings of the same words ([right up to
  spelling](benchmarks.md#right-up-to-spelling)) it is +0.5 points.
* **The rule that the model does not overrule the user** gains nothing that
  can be told from chance here (p = 0.16). It is for users who insist on a
  spelling the model disagrees with, and they are not in this data.
* **What it breaks** is mostly a word the author writes both ways: they
  replaced `できる` by `出来る` once, and write `できる` later. The replaced
  spelling is refused then, although the model would have been right. The
  rest follow a correction to another word of the same reading, which
  refuses a common word everywhere (`こと` after it was replaced by `古都`).
* **What is left to fix** is mostly out of reach: few of the sentences still
  wrong differ only where the author has made a correction before.

Ideas that were measured and are not used:

* *Learning from accepted text*, making the words of every commit a little
  cheaper, adds little and also learns from wrong displays the user did not
  notice.
* *A stronger lesson after each choice* breaks more than it fixes.
* *Telling the model the user's style* in its prompt ("much hiragana") gains
  too little when the style has to come from corrections.

## How it is measured

There is no log of anyone's typing to test with, and there should not be.
The KNB evaluation set ([evaluation.md](evaluation.md)) names the author of
every sentence and keeps each author's sentences in the order they were
written. That is enough to play a user: convert the author's next sentence,
score it, commit the author's own text for it (as a choice if the
conversion was wrong), and go on with what was learned so far. Each author
starts with nothing learned, each sentence is scored before it is committed,
and the run without learning scores the same sentences.

```sh
# The dictionary lane, with and without learning.
target/release/tsubame bench learning --data data/eval/knbc-dev.json
# The same users through the engine host, with and without the model.
target/release/tsubame bench learning --data data/eval/knbc-dev.json --through-host
# Recovery from wrong commits, below.
target/release/tsubame bench learning --recover --through-host --data FILE
```

Only the dev half is used, here and in CI. The held-out half is never run or
read for learning.

The report compares two runs sentence by sentence: how many sentences were
fixed and broken, the net change of top-1 accuracy, an exact sign test, and
a 95% interval from resampling whole authors. Trust the interval more, since
the sign test takes one author's sentences as independent. It splits the
failures into those only in spelling and the rest, and counts the pairs
remembered at the end, which is what a rule costs in the file. By the number
of sentences the author had committed before, it shows how fast learning
helps: in the dictionary lane, with the class of the last committed word,
+1.5 points within the first ten, +3.2 from ten to fifty and +4.8 from fifty
to two hundred, where only seven authors are left. The host's answers with
the lane off must be those of the core in one process.

`--dump FILE` writes one line per sentence, `--as-one-user` plays all
authors as one, and options such as `--margin` and `--half-life`
(`tsubame --help`) change the model for experiments in the dictionary lane.
Differences of a few tenths of a point between settings are noise.

In the dictionary lane learning gains +3.4 points (107 fixed, 33 broken),
and +3.2 with the class of the committed word, which is what the host does
([benchmarks.md](benchmarks.md)). CI fails if a gain falls below its floor
([ci.md](ci.md#limits)).

**What the simulation cannot show.** Nobody in it accepts a tolerable
conversion, takes something from a list by mistake or changes their mind, so
the reference is a cleaner teacher than a person. The authors are few and
their histories short, a median of 36 sentences: a habit kept up for months,
or a conflict that repeats, hardly occurs. Blog text is one register, and
learned words are rare in it.

## Wrong commits

Users also commit what they did not mean, and change their minds.
`bench learning --recover --through-host` measures what one such commit
leaves behind. Every sentence and case is played by a user of its own, who
types it through a real engine host with the model and live conversion on,
one key every 120 ms, presses Enter once and looks at what is displayed when
nothing more changes.

* **A choice over a right display, then a change of mind.** The user commits
  another spelling over a right display: the reading in hiragana (what F6
  writes), or the dictionary's best candidate that is not right. Typed
  again, does the display follow the choice? If not, they choose it once
  more. Then they commit the right text, up to three times. Is it displayed
  right again?
* **A wrong display, committed as shown.** The user commits a wrong display
  without noticing, types the sentence again, then corrects it. The control
  is the same sentence corrected at once.

Choices and corrections are marked as the user's choice, a commit of what is
displayed is not. CI runs it on 38 sentences about software work written for
tsubame ([`it-loanwords.json`](../crates/tsubame-cli/benchdata/it-loanwords.json)),
on the first 60 sentences of AJIMEE-Bench, and for wrong displays on the
first 80 of KNB dev, and holds the shares that are right after one
correction to limits ([ci.md](ci.md#limits)).

### What it found

From the same version as the table above. The sets are small, and which
sentences are displayed right moves by one or two between machines. "Pairs"
is the mean number remembered after the first commit.

A choice over a right display:

| Set, the choice | Played | Followed after 1 | After 2 | Not after 2 | Right again after 1 correction | Not after 3 | Pairs |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Software sentences, the reading in hiragana | 38 | 10 | 17 | 11 | 27 of 27 | 0 | 8.7 |
| Software sentences, another candidate | 38 | 26 | 12 | 0 | 38 of 38 | 0 | 2.0 |
| AJIMEE-Bench, the reading in hiragana | 52 | 12 | 20 | 20 | 30 of 32 | 2 | 18.0 |
| AJIMEE-Bench, another candidate | 52 | 40 | 11 | 1 | 49 of 51 | 2 | 3.0 |

A wrong display:

| Set, case | Played | Right after 1 correction | After 2 | Not after 3 | Pairs |
| --- | ---: | ---: | ---: | ---: | ---: |
| AJIMEE-Bench, committed as shown first | 8 | 7 | 1 | 0 | 0 |
| AJIMEE-Bench, corrected at once | 8 | 7 | 1 | 0 | 5.0 |
| KNB dev, committed as shown first | 28 | 16 | 4 | 8 | 0 |
| KNB dev, corrected at once | 28 | 17 | 3 | 8 | 3.1 |

* **One correction almost always undoes a wrong choice.**
* **A sentence chosen in hiragana does not always stay in hiragana.** The
  model writes over a spelling that was chosen once, and in about a third of
  the sentences the display does not follow two choices either.
* **A choice in hiragana leaves many pairs behind**, because the step is
  repeated past candidates the user never saw. They are not held against the
  model, as no choice counts for them. Taking a single step instead leaves
  fewer pairs, but then the display follows the choice in far fewer
  sentences.
* **A wrong display committed as shown leaves nothing behind** and costs a
  later correction next to nothing.
* **Where a correction leaves no lesson, it does not help.** All eight KNB
  sentences that are not right after three corrections have Latin letters in
  the reading (`softbank`, `au`), and correcting them taught nothing.

## Limits

* **The last correction wins on true homophones.** A user who writes both
  `行って` and `言って` teaches the converter back and forth, and each lesson
  can break the other use, also where the model would have been right.
* **A correction is repeated, not generalized.** Another form of the word,
  another number or another word of the same kind is corrected on its own.
* **One spelling per reading, wherever it stands.** `にわにわ → 二羽庭` cannot
  be learned: both halves have the same reading, and a lesson does not say
  which half it is for.
* **Single characters.** If a correction leaves one character that no
  dictionary knows next to known words, there is no word to carry the
  lesson.
* **None of this has been measured on anyone's real typing.**
