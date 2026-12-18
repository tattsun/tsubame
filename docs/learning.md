# Learning from commits

When the user commits a conversion other than the one tsubame put first,
tsubame prefers it the next time. This document says what exactly is
remembered, why that and not something richer, how it was measured, and
where it falls short. Where the data lives and how to delete it is in
[user-data.md](user-data.md).

The code is `crates/tsubame-core/src/user/` (the data) and
`Session::commit` in `crates/tsubame-core/src/convert/mod.rs` (the
learning step).

## The model

**What is remembered** is one number per *(reading, spelling)* pair: a
change to the cost of every word with that reading and that spelling,
whatever its word class. Negative means preferred. `とき → とき: -900` and
`とき → 時: +900` together say "this user writes とき in kana". Nothing else
is kept here: no sentences, no neighbouring words, no times.

The same commit also goes into the *input history*: the whole text and
its phrases, so that they can be suggested while the user types them
again ([suggestions.md](suggestions.md)). That store is separate because
it holds what the user wrote, not weights, and is looked up by the
beginning of a reading. It obeys this document's switch:

* while learning is off, nothing is recorded in it and nothing is
  suggested from it;
* nothing is recorded in a private session;
* clearing what was learned clears it too.

Taking a commit back (`UNDO_COMMIT`) takes back what the commit recorded
in the history as well.

**When it changes.** A commit is compared with what the converter would
have put first for the same reading.

* Same text: nothing is learned. Agreeing with the converter teaches it
  nothing, so ordinary typing does not move any number.
* The text that was *shown*, committed unchanged: nothing is learned
  either, also where what was shown is not the converter's own first
  choice (the neural lane's verified conversion, or what live conversion
  displayed). The user accepted what they saw; that says nothing about
  the spellings it passed over, and they may not have looked. The commit
  still goes into the input history, and renews the lessons of its
  words (below). Until TSU-94 such a commit was compared with the
  converter's first choice like any other, so an Enter on the model's
  rewrite, or on a word left in kana, taught the converter to avoid its
  own choice and each of its runners-up in turn
  ([Wrong commits](#wrong-commits)).
* What the neural lane wrote, committed as it was shown: nothing is
  taught, but where it differs from the converter's first choice, the
  lessons that made the converter put something else first there are
  cancelled, as long as they are not the user's own
  (`Session::commit_verified`, since TSU-94). A lesson the user chose
  twice or more stays, and so does one that holds against the model
  ([How sure a lesson is](#how-sure-a-lesson-is)) and any lesson for a
  word the user registered. The lessons are compared as for a
  correction (below), on the words in the stretches the model wrote.
  Undoing the commit puts them back.
* Different text: the two are compared as paths through the lattice. The
  words only the committed text has are made cheaper, the words only the
  converter's choice has are made dearer, by one step sized so that the
  committed text now wins by a margin (500 cost units; costs are about
  `-500 · ln(probability)`). This is a passive-aggressive update: the
  smallest change that would have made the converter right. The step is
  repeated against the new first choice, at most four times, until the
  committed text comes first.
* A correction is a full one (since TSU-94). Before the step, the lessons
  that favoured what was on screen over the committed text, on the pairs
  where the two differ, are cancelled (`LearningParams::cancel_contrary`):
  the spelling the user just wrote is no longer marked as passed over, and
  the one they replaced no longer as preferred. What was on screen is the
  text that was shown (above), or else the converter's first choice. The
  step then makes the committed text win as above. Without the
  cancelling, the smallest step that puts the committed text first could
  leave a strong lesson for the replaced spelling standing: one made
  cheaper with nothing against its rival survives a correction, and shows
  again in the next sentence with that reading. Undoing the commit
  (**Undo**, below) puts the cancelled lessons back.
* A text that is not a conversion of the reading at all (the frontend
  committed raw keys, say) teaches nothing.

**Words the dictionary lacks.** A stretch of the committed text that the
dictionaries can only spell character by character in kana (a katakana word
they do not have) is first added as a *learned word*, so that the lesson is
about that word and not about single kana. The same happens to a word that
was added to the reading by the neural lane (`Session::add_word`) and then
committed, where the commit teaches at all: a commit of what was shown adds
no word either (a stretch the model left in kana would become one).
Learned words have a fixed cost. They are stored with the lessons, and
dropped when they have not been used for four half-lives (below).

**The class of a learned word** is the one it had in the text that taught
it, where it had one of its own. A word the neural lane added has the class
of the dictionary word it is a form of (`川` read `がわ` in `ほそがわ` has the
class of `川` read `かわ`), a number form a number's, an era year a noun's. A stretch spelled out in kana has no class
of its own and gets the converter's class for words it does not know (a
noun that takes `する`, as most katakana words are). The class decides how
the word connects to its neighbours, as a dictionary word's does.

The class is kept in the learning file as the dictionary's class ids. An id
means something only in the dictionary it came from, so the file also names
that dictionary's classes (the `classes=` line `dict build` records, a hash
of Mozc's `id.def`). Read with a dictionary whose classes are others, the
learned words stay and get the class of unknown words. A file with no class
to keep is written in the format of builds before classes were kept
(version 1); one with a class is version 2, which those builds set aside as
damaged ([user-data.md](user-data.md#damaged-files)). A file that counts
the user's choices ([How sure a lesson is](#how-sure-a-lesson-is)) is
version 3, with the classes line only if some word has a class.

The learning simulation below cannot show what the class changes. In its
2,167 sentences, the dictionary lane makes six learned words: one katakana
word and number forms, whose class is the same as before. Learned words
come from the neural lane, and the run of learning through the host with
the neural lane is the measurement that includes them.

**Special conversions.** A candidate that the rewriting stage added
([special-conversions.md](special-conversions.md)) is not a path through
the dictionary either. What committing one teaches depends on its kind:

* A form of a number (`２０２６年`, `百円`) or an era year is added as a
  learned word, like the words above, and then learned about like any
  other: chosen twice, it is the first candidate, in sentences too. What is
  learned is that spelling of that number, not a style for all numbers.
  Numbers of more than eight digits are not learned, so that telephone and
  card numbers stay out of the file.
* A symbol, a 顔文字, an emoji or a single kanji from the table of kanji
  by reading is remembered as a preference for its reading: a lesson
  without a word. It moves the candidate to directly
  after the first one for that reading and has no effect on the search, so
  `🐱` chosen for `ねこ` does not turn up in `猫がいる`.
* A date, a time, the answer to a calculation and an address for a postal
  code teach nothing: the first three would be wrong the next time, and
  the last would write an address into the file.

**What carries no lesson.** Particles and auxiliaries written in kana (`は`,
`の`, `です`): they are in nearly every sentence, and one correction in which
`は` lost to `歯` must not make every later `は` dearer. The word chosen
instead still carries its half. Single characters the dictionaries only pass
through (digits, symbols) carry none either. A reading of one character
(`じ`, `わ`) is learned only from a commit the frontend marked as the
user's choice ([How sure a lesson is](#how-sure-a-lesson-is)): a lone `じ`
left in kana, or committed over `時` by a frontend that does not say, is
too little to hold against `時`, and pieces of one kana are in nearly
every reading.

**Decay.** Time is counted in commits, not on a clock. A lesson loses half
its weight every 20,000 commits *since it was last used*. Committing a word
renews the lesson of that spelling of its reading, and only that one
(since TSU-94): a spelling the user passed over fades unless they pass it
over again. Before, committing any word with a reading renewed every
lesson about the reading, so the rows one commit left behind stayed while
the user went on writing the reading. A preference in daily use never
fades; a one-off choice does, and is dropped when it no longer matters.
Until TSU-94 a lesson in use faded all the same: a renewal comes once a
lesson is 64 commits behind, so that ordinary typing does not rewrite the
file, and each renewal kept what had faded in those 64.

**Size.** At most 20,000 pairs. Beyond that the weakest (after decay) are
dropped. A lesson is two short strings and two numbers, so the file is
about a megabyte at the limit.

**Undo.** A commit's changes are kept as a list until the next commit, and
`Session::undo_commit` (`UNDO_COMMIT` in the protocol) takes them back
exactly. A frontend sends it when the user deletes or retypes what they
have just committed.

**Reconversion.** A commit of a reconverted text
([reconversion.md](reconversion.md)) is not compared with the converter's
first choice for the whole reading. The text that was in the document may
not be the user's writing at all, so it teaches nothing by itself:

* the text committed unchanged, or a cancelled reconversion: nothing;
* otherwise, each stretch the user changed is learned on its own, as if it
  had been typed and corrected (against the converter's first choice for
  that stretch);
* undo takes it back like any commit (`Session::commit_reconversion`).

**Off, and clear.** With learning switched off nothing is learned *and*
nothing learned is applied: conversions are those of the system and user
dictionaries alone. What was learned is kept until it is cleared, and
clearing forgets everything, in memory and on disk. In a secure-input
context (a password field) nothing is learned and the commit leaves no
trace, and so it is everywhere while the user has private mode on; see
[user-data.md](user-data.md).

**Forgetting one lesson.** The lessons can be listed, the last used first
(by the commit clock: no date is kept), and forgotten one (reading,
spelling) pair at a time (`UserData::lessons` and
`UserData::forget_lesson`; `LIST_LESSONS` and `FORGET_LESSON` in protocol
version 9; the settings program's page 覚えたこと,
[user-data.md](user-data.md#seeing-what-was-learned)). Lessons whose
weight has decayed below what counts are not listed. A learned word is a
lesson with its word class, and is forgotten the same way. Forgetting a
pair leaves the other lessons of its reading: a correction from `橋` to
`箸` leaves two, `箸` preferred and `橋` passed over, and forgetting the
first still keeps `橋` back. With every lesson of a reading forgotten it
converts as the dictionaries have it. The change applies from the next
conversion of every connection, the neural lane's included, and is saved
as any lesson is.

**Sandboxed applications teach nothing on Windows.** There, a commit from a
sandboxed application (a Store application, the Start menu's search box,
Settings, a low-integrity process; they reach the host through an endpoint
of their own) changes nothing that is kept: no lesson, no learned word, no
renewal of the lessons of its words, and no entry in the input
history ([suggestions.md](suggestions.md#sandboxed-applications)). That includes the commit of a
reconversion, however much of it the user changed, and a number form or
symbol chosen there. What was learned elsewhere
applies to their conversions as to any. The committed text is still the
context of that connection's next conversion. A commit there can be taken
back (`UNDO_COMMIT`), and there is nothing to take back. Why: a sandboxed
application may be hostile, and lessons from it would steer the user's
conversions in every application and could crowd real lessons out. The
price is that corrections made there are not remembered, which Microsoft's
input method and Google Japanese Input do remember. The reasoning is in
[ipc-security.md](ipc-security.md#the-contract-of-a-sandboxed-connection);
in the code it is `Session::set_teaching(false)`. On macOS, applications
in App Sandbox teach like any other: the input method is a process of
its own there, and keys an application makes itself do not reach it
([macos-frontend.md](macos-frontend.md#applications-in-app-sandbox)).

**Cost.** Lessons live in a small trie of readings next to the system
dictionary's; building the lattice walks both. A commit that agrees with
the converter costs one extra search for the committed text; one that
teaches costs a few. None of it touches the disk: a separate thread writes
the file. [benchmarks.md](benchmarks.md#latency-with-the-users-data) has
the numbers.

## Why this model

**Per word, not per sentence.** Remembering whole conversions (reading of
the sentence → text) is exact and never wrong, but a sentence is rarely
typed twice: of the 2,167 dev sentences, 16 have a reading their author had
typed before.

**Without neighbouring context.** Most of what a converter gets "wrong" is
a consistent personal spelling of a common word (an estimated 59% of the
failures in a labelled sample; see
[evaluation.md](evaluation.md#what-it-gets-wrong-dev-1160-failures); the
labelling was done by an AI model in one pass and not checked by a person,
so that share is indicative). Such a preference recurs in sentences that
share nothing else, so a lesson tied to the words around it would not carry
over. The price is paid on true homophones: `行って` and `言って` are both
right, in different sentences, and this model learns "whichever was
corrected last". That is the main thing wrong with it; see the limits
below.

**Both sides of the choice.** Making only the committed words cheaper
(`--no-penalize` below) recovers about half as much and breaks twice as
many sentences. The likely reason: a bonus on `とき` large enough to beat
`時` in one sentence also makes `とき` win against everything else that
could stand there, while a penalty on `時` is specific to the word the user
rejected.

**Not carried over to other forms of the word.** A lesson about `行って` is
not applied to `行った`. Doing that (finding the other forms of the same
word through the dictionary and moving them together) was implemented and
measured: 116 sentences fixed and 46 broken on dev against 116 and 40
without it, so it was removed. It was tried again through the host with
the model, for corrections between kana and kanji only and with the forms
refused to the model as well (TSU-125), and gained one or two sentences
for 60 to 100% more pairs ([What learning adds to the
model](#what-learning-adds-to-the-model)).

**Not tied to the word before.** A reading could keep a spelling for each
context: a lesson that holds only after a word of a given class (`と` before
`言って`, `二羽` before `庭`), next to the one that holds after any word. The
search can apply that at little cost, because it already keeps the best
path for each class of the word before. It was implemented and measured in
four variants (2026-12, AI-run, on a development machine): the step shared
between the two kinds of lesson or the tied one added on top, and tied
lessons for every word in dispute or only for readings that already had
another chosen spelling.

| Variant | Learning: top-1 (fixed / broken) | Learning + class | Pairs kept |
| --- | --- | --- | --- |
| Without (what ships) | 1080 (107 / 34) | 1075 | 3,427 |
| Step shared | 1068 (84 / 23) | 1063 | 7,293 |
| Added on top | 1078 (103 / 32) | 1072 | 6,930 |
| Readings with another chosen spelling, step shared | 1075 (99 / 31) | 1070 | 4,012 |
| Readings with another chosen spelling, added on top | 1076 (104 / 35) | 1070 | 3,933 |

None is better. The tied lessons fix what they are meant for (`と言ってくれた`
came out right), but they also break unrelated sentences (`少しは` →
`す腰は`): a class is wide, and a lesson about it fires in places that share
only the class. Sharing the step halves what the plain lesson learns, and
the plain lesson is what carries over to new sentences. So it was removed.
Tying a lesson to the word before itself, not its class, is narrower. It
writes pairs of the user's words into the learning file, which holds no
neighbouring words by design (above), so at first it was not tried. With
the project owner's agreement it was then built and measured, and it is not
adopted either (next). The learning file still holds no neighbouring words.

**Not tied to the word itself either.** Here a lesson holds only directly
after one word, known by its reading and spelling (`ゴメン` after `ほんと`).
It sits next to the plain lesson, which holds after any word. The search
keeps a word that such a lesson follows apart from the other words of its
class, so the lesson fires only there. It was measured the same way
(2026-12, AI-run, on a development machine) in three modes, and with the
pair's step scaled:

| Mode | Learning: top-1 (fixed / broken) | Learning + class |
| --- | --- | --- |
| Without (what ships) | 1080 (107 / 34) | 1075 (107 / 39) |
| A pair on top of every plain lesson | 1082 (105 / 30) | 1074 (105 / 38) |
| Pairs only for readings with another chosen spelling, on top | 1081 (107 / 33) | 1075 (107 / 39) |
| The same, in place of the plain lesson | 1040 (106 / 73) | 1036 (106 / 77) |
| On top of every lesson, pair step 50% / 200% | 1078 / 1079 | 1071 / 1071 |
| Readings with another chosen spelling, pair step 200% | 1079 (106 / 34) | 1073 (106 / 40) |

None is better. The first three rows differ by at most two sentences of
2,167. Item by item against "without" (learning + class):

* **On top of every lesson:** 13 sentences fixed and 14 broken.
* **Only for readings with another chosen spelling:** 4 fixed and 4 broken.

The fixed sentences are what pairs are for:

* `といってくれた` → `と言ってくれた`
* `1晩最近行った` → `一番最近行った`
* `イイぞ` → `いいぞ`
* `わけでは無い` → `わけではない`

The broken ones follow a pair the author did not keep to:

* `ショップに行った` came out `ショップにいった`.
* `感謝できたこと` came out `感謝できた古都`.
* The first mode also brings back `少しは` → `す腰は` from the class
  variant. The second mode does not.

In place of the plain lesson is clearly worse: the plain lesson is what
carries over to new sentences. Pairs made each commit of the simulation
about 1% slower, within the noise of runs made side by side.

The mechanism works where a conflict repeats. A made-up user typed six
sentences eight times over: `ほんとゴメン`, `それはごめん`, `彼に言ってもらった`,
`店へ行ってきた`, `そういってくれた`, `何と言っても`. The learning that ships
got 15 of the 48 right; it flips between the spellings and never settles.
With pairs on top of every lesson it got 43 right, and with pairs only for
readings with another chosen spelling, 42.

The code is kept, unmerged, on the branch
`experiment-word-pairs-not-adopted`. Its commit message has the details. It
does not save pairs in the learning file, does not clear or cap them, and
has no tests of its own.

Mozc keeps context of this kind:

* `rewriter/user_segment_history_rewriter.cc` learns a choice together with
  the segments to its left and right. It keeps up to 20,000 entries with
  their last use. They are keyed by fingerprints of the words, not the
  words themselves.
* `prediction/user_history_storage.cc` links each history entry to the
  entries that followed it.

Microsoft IME's documentation says nothing about what its learning keeps.
A fingerprint does not hide a word from someone who can try the
dictionary's words one by one, so it would not change what the file
reveals.

**What would change the answer.**

* **Longer histories.** A lesson about a pair helps only when the same
  conflict comes back, and in this data it rarely does:
  * The simulation's authors have 56 sentences each on average (median
    36).
  * In the dev half's morpheme annotation, 269 (author, reading) pairs of
    content words of two or more kana are written two ways by the same
    author. 176 are homophones (`行った` and `いった`, of `行く` and
    `言う`); 93 are one word in two spellings (`言う` and `いう`). This
    count was AI-run.
  * Only 43 of them have both spellings at least twice.
  * A pair lesson could reach at most 192 later occurrences. Many of
    those the dictionary already gets right (`という`).

  A real user types for months. A simulation that could show a difference
  needs:
  * authors with thousands of sentences each, in the order written, with
    checked readings, under a licence the fetch scripts can pin;
  * commits of phrases, as people type, not whole sentences.

  The experiment pairs words within one conversion only, so for commits
  of phrases it would also have to carry the last committed word over to
  the next conversion.
* **The neural lane.** With a model installed, verification reads the
  sentence and the text before it. It could settle `行って` against `言って`
  by meaning. It does not settle the made-up sequence above, because of how
  it treats what the user taught ("With the neural lane", below):
  * While the sequence flips, the spelling in the dictionary's draft is
    always the one the user chose last. That is a taught spelling
    (`UserData::taught` < 0), so the model's objection to it is passed
    over.
  * The other spelling is one the user corrected away from (> 0), so a
    constraint that brings it in is not applied.

  So a conflict that repeats is left to learning, model or not. Four of
  the made-up sequence's six sentences hinge on habits (`ゴメン` or
  `ごめん`, `言って` or `いって`), which a model cannot know.

  Pairs as built would also need `taught` to answer for the word before.
  Otherwise a pair lesson that overrules the plain lesson (`ゴメン` after
  `ほんと`, where the plain lesson now prefers `ごめん`) stands on a
  spelling the user last corrected away from. The model could then undo
  it.

  This is read from the code, not measured through the host.

**Not carried over to words of the same kind either.** A user who
corrected `時` to `とき` and `事` to `こと` has taught nothing about `ため`,
`ほど` or `もの`, which they may well write in kana too. A *writing habit*
would carry the choice over: this user writes formal nouns in kana, so
write the ones they never corrected in kana as well, and do not let the
model respell them. It was built and measured (2026-12, AI-run, on a
development machine and in CI), and it is not adopted. How it worked:

* **Groups.** Words were grouped by part of speech, coarsely: formal nouns
  (`こと`, `とき`, `ため`), auxiliary verbs (`ください`, `しまう`), auxiliary
  adjectives, adverbs, adnominals, conjunctions, interjections, pronouns,
  adverbial nouns, suffixes, prefixes, verbs, adjectives, adjectival nouns
  and general nouns. Proper nouns, numbers, particles and auxiliaries were
  in none. The part of speech of a word class came from Mozc's `id.def`
  (the first two fields of the class's name), kept in a new section of the
  dictionary.
* **Votes.** A reading of two characters or more that the user taught voted
  for kana or for kanji if its lessons chose between a kana and a kanji
  spelling of it in one group: one preferred, the other corrected away
  from.
* **Habit.** A group's habit was a cost change of
  `1000 · (kana − kanji) / (kana + kanji + 2)` towards the side with more
  votes: 333 after one vote, 833 after ten that agree.
* **Where.** Only readings the user had said nothing about: no lesson, no
  word of their own. What the user taught or registered still decided the
  rest.
* **The model.** An objection of the neural lane whose only effect was to
  write one word the other way, against a habit, was passed over, as an
  objection to a taught spelling is ("With the neural lane", below).
* **Nothing stored.** The habits were worked out in memory from the lessons
  whenever a lesson changed, so undo, clearing and the learning switch took
  them with the lessons. Private sessions, secure input and sandboxed
  applications on Windows teach nothing, so they made no habits.

In the dictionary lane (`tsubame bench learning`; learning and the class
of the committed word, against no learning, and the habits against none):

| Variant | Top-1 | Fixed | Broken | Habits: fixed / broken | Habits: net |
| --- | --- | --- | --- | --- | --- |
| Without habits (what ships) | 1075 | 107 | 39 | | |
| Habits | 1059 | 131 | 79 | 30 / 46 | −0.74 points (p = 0.08) |
| Habits that only make the other spelling dearer | 1068 | 132 | 71 | 33 / 40 | −0.32 points |
| The same at half the weight | 1072 | 120 | 55 | 18 / 21 | −0.14 points |
| Formal nouns to adverbial nouns only (no suffixes, prefixes, verbs, adjectives or nouns) | 1070 | 116 | 53 | 12 / 17 | −0.23 points |
| Formal nouns and auxiliary verbs and adjectives only | 1067 | 111 | 51 | 6 / 14 | −0.37 points |
| All 39 authors as one user (1027 without habits) | 1027 | 192 | 172 | 37 / 37 | 0.00 points |

The first two rows are also what CI measured on the experiment branch,
figure for figure; with habits, learning fell below CI's floor of +2.5
points.

Through the host with the model (`--through-host`; CI runs of the
experiment branch, the second with the habits for the model only, which
change no cost of the dictionary lane):

| | Top-1 | Learning added to verification: fixed / broken | Habits against none: fixed / broken |
| --- | --- | --- | --- |
| Verification | 57.4% (1244) | | |
| Verification and learning, without habits (what ships) | 58.7% (1271) | 82 / 55 (+1.25 points) | |
| Habits in both lanes | 58.1% (1260) | 110 / 94 (+0.74 points) | 37 / 48 (−0.51 points, p = 0.28) |
| Habits for the model only | 58.2% (1262) | 84 / 66 (+0.83 points) | 4 / 13 (−0.42 points, p = 0.049) |

Neither variant helps. For the model only, the interval from resampling
the authors is −0.69 to −0.14 points: below zero. With the habits, more of
the failures that remain are a matter of spelling than without them (590
and 586 against 576).

Why it does not help on this data:

* **These authors' spellings belong to words more than to kinds of
  word.** Of the words of the authors' texts that a habit had a say about,
  it pointed to the author's spelling for 68%: verbs 73%, formal nouns 55%,
  general nouns 42%, suffixes 18%. That includes the words the dictionary
  already wrote the author's way. Where a habit changed the output, it
  broke more sentences than it fixed (46 against 30). By a rough count of
  the texts (AI-run, by pattern), 6 of the 30 authors who use the formal
  noun `とき` write it both ways, and an author who writes `こと` in kana may write `時` with
  its kanji: one writes `時` eleven times and `とき` once, `こと` seven
  times and `事` twice.
* **The rule for the model** passes over the model where the habit is
  wrong as well as where it is right. On this data it broke more sentences
  than it fixed (13 against 4).
* **A habit that makes a spelling cheaper also draws the search to short
  words** (`幹部` came out `完部`). Only making the other spelling dearer
  removes most of that, but not the first problem.

The mechanism works for a user whose habit is consistent. In its tests, a
made-up user corrected `とき` and `こと` to kana once each. The converter
then wrote `ため` and `もの` in kana without being corrected. It kept `物`
once the user taught it, and dropped the habit with the lessons that made
it.

The code is kept, unmerged, on the branch
`experiment-writing-habits-not-adopted`. Its commit messages have the
details. Its learning benchmark, with the failures split into spelling
only and the rest, the table by how many sentences the author had
committed before and the intervals from resampling the authors, is on
`main` (see [How it is measured](#how-it-is-measured)). The dictionary section with each
class's part of speech could still be taken on its own.

**What would change the answer.**

* **Users whose spelling is a habit.** The simulation's authors wrote blog
  posts for a corpus, with short histories, and the reference is their
  text as written. A real user may be more consistent, and one who prefers
  kana for formal nouns would notice the difference. Measuring that needs
  histories of people with a known, consistent style; this data does not
  have them.
* **Groups that match how people write.** A part of speech is too wide a
  group: a verb's spelling tells little about the next verb. Narrower
  groups need a table made by hand, and at the limit, one word per group,
  they are the lesson per reading again.
* **Telling the model the user's style** instead of passing over its
  objections. The model's prompt format has a style condition, which its
  format document calls experimental. A probe put a style line in front of
  every prompt (on the experiment branch; in one process, verification
  without learning, on a development machine, where verification alone
  gets 1241 of 2,167):
  * `ひらがな多め` for every sentence: 1253 (35 fixed, 23 broken,
    p = 0.15). Kanji where the author wrote kana went from 356 failures to
    332, kana where the author wrote kanji from 254 to 266.
  * `漢字多め` for every sentence: 1244 (26 fixed, 23 broken).
  * Each author's style taken from the corrections of their earlier
    sentences, which is what a style derived from the lessons would be: at
    best 6 more right (19 fixed, 13 broken, p = 0.38), depending on how
    many corrections decide it.

  So the model follows the style line, but a style that comes from what
  the user corrected gains too little to measure here, and the change to
  the inference process's messages that would carry it was not made. It
  would take users whose style is more consistent than these authors', as
  above. `ひらがな多め` gave +12 sentences (p = 0.15). That is not
  significant, but it is worth trying again once there is a simulation
  with longer histories.

## How it is measured

There is no log of anyone's typing to test with, and there should not be.
What exists is the larger evaluation set ([evaluation.md](evaluation.md)):
blog sentences with hand-checked readings, **with the author of every
sentence known and each author's sentences in the order they were
written**. That is enough to play a user:

1. take one author's sentences in order;
2. convert the sentence's reading and score the result, as the accuracy
   benchmark does;
3. then *commit the author's own text* for it, as a user who corrects the
   converter would;
4. go on to the next sentence with whatever was learned so far.

Every sentence is scored before it is committed, so nothing is ever tested
on itself, and the run without learning scores exactly the same items: the
two are compared item by item (which sentences were fixed, which broken,
and an exact sign test on those). Each author starts with nothing learned.
The sign test treats the sentences as independent, and one author's
sentences are not, so each comparison also has a 95% interval from
resampling whole authors, as in the accuracy benchmark
([evaluation.md](evaluation.md)). The benchmark prints it for all
sentences and by how many sentences the author had committed before, and
splits the failures into those that differ from the reference only in
spelling (kana or kanji for the same word) and the rest. On the dev set,
of the 107 sentences that learning and the class fixed, 62 had failed only
in spelling; of the 39 they broke, 28 now fail only in spelling.

`tsubame bench learning --data data/eval/knbc-dev.json` runs it. Only the
dev half of the set is used, here and in CI; the held-out half was not run
or looked at for any of this.

What the simulation cannot show: the authors wrote these sentences without
tsubame, so nobody ever *accepted* a wrong-but-tolerable conversion, picked
from a candidate list, or changed their mind. A real user teaches less
cleanly than a reference text does. [Wrong commits](#wrong-commits), below,
plays such users. The authors are also few (39), their
histories short (a median of 36 sentences; seven authors have more than 50
and one has more than 200), and blog text is one register.

## Results (dev set, 2,167 sentences by 39 authors)

Top-1 accuracy, dictionary lane only. "Fixed" and "broken" are sentences
that learning turned from wrong to right and from right to wrong.

| | Top-1 | Fixed | Broken | Net | Sign test |
| --- | --- | --- | --- | --- | --- |
| No learning | 46.5% (1007) | | | | |
| Learning | 49.8% (1080) | 105 | 32 | **+3.4 points** | p < 0.0001 |
| Learning, and the class of the committed word as context | 49.6% (1075) | 105 | 37 | +3.1 points | p < 0.0001 |
| The class of the committed word alone | 46.3% (1004) | 2 | 5 | −0.1 points | p = 0.45 |

The third row is what the product does (the host both learns and remembers
the class; see below for the class). The figures are from the CI run of
TSU-94's change that a correction is a full one ([run
49863302157](https://github.com/tattsun/tsubame/actions/runs/49863302157),
on a Xeon Platinum 8573C). The totals are the same as under the rule
before it, which fixed two sentences more and broke two more
(`--keep-contrary` below).

**How fast.** The same run, by how many sentences the author had committed
before the one being scored:

| Sentences committed before | Sentences | Authors | No learning | With learning | Fixed | Broken | Net | Sign test |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 0–9 | 388 | 39 | 44.8% | 46.4% | 8 | 2 | +1.5 points | p = 0.11 |
| 10–49 | 1,021 | 38 | 43.7% | 46.8% | 43 | 11 | +3.1 points | p < 0.0001 |
| 50–199 | 398 | 7 | 49.0% | 53.8% | 27 | 8 | +4.8 points | p = 0.002 |
| 200 and more | 360 | 1 | 53.3% | 56.4% | 27 | 16 | +3.1 points | p = 0.13 |

So: about a point and a half within the first ten sentences, three points
by fifty, close to five between fifty and two hundred. Beyond two hundred
there is one author, and that row says nothing about users in general. The
gain keeps growing over the range the data covers and the data ends before
it levels off.

**How much of the possible.** Of 2,167 commits, 2,154 were texts the
dictionaries can spell and 1,078 taught something. Learning recovers about
9% of the failures (105 of 1,160). It cannot recover a failure whose
correction the author has not made before. A count made during development,
at the level of characters, found that of the roughly 1,090 sentences still
wrong after learning about 50 consist entirely of corrections the same
author had already made earlier, and about 130 contain at least one. With
histories this short, most mistakes are first occurrences.

**Different users, different habits.** Treating all 39 authors as one user
(`--as-one-user`) gains 1.0 point: 174 sentences fixed, 153 broken. One
author's `できる` is another's `出来る`, and a model that remembers the last
correction is pulled back and forth. This is why learning belongs to the
user and is not something to ship pre-trained from a corpus.

### Variations

Each row changes one thing against the defaults; "learning" row of the
table above, without the class. The rows after the second were measured
before TSU-94, against the defaults of then, which the second row
restores. With about 140 sentences changing either
way, differences of a few tenths of a point between rows are noise; the
defaults were not tuned to them.

| Variation | Fixed | Broken | Net |
| --- | --- | --- | --- |
| Defaults | 105 | 32 | +3.37 |
| A correction leaves the lessons it contradicts (`--keep-contrary`, the rule before TSU-94) | 107 | 34 | +3.37 |
| Only make the committed words cheaper (`--no-penalize`) | 109 | 69 | +1.85 |
| Words written as read carry no lesson (`--no-identity`) | 104 | 34 | +3.23 |
| Particles carry lessons too (`--function-words`) | 116 | 40 | +3.51 |
| Margin 0 / 1000 (default 500) | 94 / 111 | 29 / 40 | +3.00 / +3.28 |
| One step per commit, not up to four (`--max-steps 0`) | 101 | 27 | +3.41 |
| Weight capped at 2000 (default 8000) | 108 | 28 | +3.69 |
| Step capped at 1500 (default 6000) | 109 | 31 | +3.60 |
| Half-life 200 / 2000 commits (default 20,000) | 104 / 106 | 26 / 32 | +3.60 / +3.41 |

Two things can be read from it. Penalizing the rejected word matters; the
rest does not, on this data. And the smaller caps and the short half-lives
all break fewer sentences: a more timid learner looks slightly better here.
The defaults stay bolder because the simulation understates how persistent
a real user's preference is (a user corrects the same word until it sticks,
and expects it to stick), but that is a judgement, not a measurement.

## The class of the last committed word

Milestone 1 found that guessing the class of the word before the cursor
from raw text lowered accuracy, and left the idea of remembering the class
at commit time, when it is known. That is now done: a session remembers the
class of the last word of each commit, and the next conversion starts from
that class instead of from the beginning of a sentence, for as long as the
text before the cursor still ends with what was committed. After
sentence-ending punctuation the next conversion starts a sentence again.

Measured two ways on dev:

* In the simulation above, where a commit is a whole sentence: −0.1 points
  (2 fixed, 5 broken). Nothing to gain was expected here: the next sentence
  starts a sentence.
* Where it should matter, inside a sentence (`tsubame bench context`): each
  sentence is cut in two at a word boundary near its middle, the first half
  is committed, and the second half is converted with and without the
  remembered class. 2,131 sentences: 66.9% both ways, 21 fixed and 21
  broken.

So remembering the class is **neutral**, not an improvement: it no longer
hurts, as guessing did, and it does not help on this data. It is kept
because it is the correct model of what the user is doing (continuing a
sentence) and it costs nothing, and because it is what the neural lane's
context will build on. The honest summary is a null result.

## With the neural lane

The engine host also verifies conversions with a language model
([the lane](../crates/tsubame-neural/README.md)). The model reads the
dictionary's first candidate and may replace it; learning changes what the
dictionary's first candidate is. Three rules keep the two from working
against each other:

* **The model reads what the user taught.** The lane verifies on a lattice
  built from the same user dictionary and the same lessons as the
  connection's, so its starting point is the learned conversion, not the
  factory one.
* **The model does not overrule the user.** Where the first candidate has a
  word in a spelling the user chose twice for that reading (below), the
  model's objection to it is passed over (`VerifyOptions::taught_margin`,
  infinite by default), and a constraint that would bring in a spelling
  the user corrected *away from* with a choice is not applied
  (`VerifyOptions::refuse_corrected`). The model still has its say about
  everything else in the sentence. A word kept from the model that way is
  not carried to the next keystroke (`VerifyOptions::carry_stop`, since
  TSU-94): the user's spelling for a short reading (`字` for `じ`) holds
  while that is all there is, and does not stop the dictionary from
  writing a longer word over it once more is typed (`辞書` for `じしょ`).
  Before, each keystroke started from the words the one before had kept,
  so the short word stayed however long the reading grew.
* **A correction of the model's choice is a correction.** If the frontend
  has had a verified conversion for a moment and the user then commits
  something else, the commit is compared with the verified conversion as
  well as with the dictionary's (`Session::commit_shown`): the word the
  model chose and the user replaced is recorded as corrected away from,
  and once the user has done so with a choice the model will not bring it
  back for that reading. A commit of the
  verified conversion itself, once the frontend was told it, is a commit
  of what was shown and teaches nothing (since TSU-94; before, it taught
  the dictionary lane the model's choice). It only cancels the lessons
  it contradicts that are not the user's choices ("When it changes",
  above).

### How sure a lesson is

Since TSU-94 a lesson counts the choices the user made behind it. A
frontend says which commits the user chose (`COMMIT_CHOSEN`, protocol 12,
[ipc-protocol.md](ipc-protocol.md)): a text with a phrase taken from the
candidates other than the first, or written out with a conversion key (F6
to F10) or with the same form taken from the block at the end of the list
([candidate-list.md](candidate-list.md), which counts as a key). An Enter
on what was converted or displayed is a plain commit. Letters taken for a
kana reading (`neko` for ねこ) teach nothing, as with F10: the host learns
only a spelling that has a path through the reading.

* Every lesson puts its spelling first in the dictionary lane, as before,
  whatever commit taught it.
* A lesson is held against the model by the rules above only once the
  user chose it, and the two sides of a lesson ask for a different number
  of choices (the lane asks `UserData::taught`). A spelling the user
  replaced is refused after one choice: the model does not bring it back
  for that reading (`LearningParams::refuse_after`, 1). The spelling the
  user wrote in its place is held after two: the model's objection to it
  is passed over (`LearningParams::protect_after`, 2). A word the user
  registered always is held.
* A choice counts for the words where the commit differs from what was
  on screen: the spellings it wrote there, and the ones it replaced.
* A plain commit adds no choice. One that moves a lesson further the way it
  points keeps its count; one that turns it around takes the count away,
  and so does a correction the other way, which cancels the lesson ("A
  correction is a full one", above). At most three choices are counted.
  Undoing a commit puts the counts back.

The reason is what one wrong commit did when every lesson was held against
the model ([Wrong commits](#wrong-commits)). A sentence committed once in
hiragana, by a slip or by a word left in kana, left lessons for the
readings of the whole sentence. The model was then kept from correcting
them, in that sentence and in every later one with those readings. Now the
model goes on correcting the user's spelling that was learned from a
single choice, and a user who means it chooses it again.

A spelling the user replaced is refused sooner because that is what the
user asks for when correcting the display: with a choice from the
candidates, the user says the model's rewrite was wrong. While both sides
asked for two choices, a wrong display corrected once came back when the
sentence was typed again: the user's correction put the right spelling
first, and the model wrote its own over it again. In the benchmark below
it was right after one correction in 4 of 10 AJIMEE-Bench sentences and 2
of 27 on KNB dev, against 8 of 8 and 19 of 28 before TSU-94 ([run
49883169244](https://github.com/tattsun/tsubame/actions/runs/49883169244),
on a Xeon 6975P-C). Refusing after one choice brings that back without
letting a single choice hold a sentence against the model
([What it found](#what-it-found)).

Lessons in a file written before TSU-94 count no choice: they still put
their spellings first, as a plain commit's do, and are held against the
model once the user chooses them (once for a spelling replaced, twice for
the one written in its place). So the model now corrects what such a
lesson gets wrong. A lesson for one kana is an example: a commit that went
through the kana one by one could leave `っ` spelled `ッ` preferred, and
the model was then kept from correcting `いらッしゃいますか` wherever the
dictionary lane wrote it. In a check by an AI agent (the real dictionary
and model, through the host with live conversion, six short sentences
with `いらっしゃいますか`), a version 1 file with that lesson at a weight
of 4,000 put `ッ` in four of the six sentences on v0.3.0, and at 6,000 or
more in all six; since TSU-94, in none. The first commit of what the
model wrote over such a lesson cancels it, as the lesson was never a
choice; until then the dictionary lane writes `ッ` until the model's
answer arrives, and always with the model off. A test plays the case through the host
(`an_old_lesson_for_one_kana_does_not_hold_the_lane_back` in
[`crates/tsubame-host/tests/neural.rs`](../crates/tsubame-host/tests/neural.rs)).

**Live conversion** ([live-conversion.md](live-conversion.md)) works the
same way. There the display policy decides what the user sees, and part of
it may still be kana, held back until the next word begins. A commit of
exactly what was displayed teaches nothing: the user accepted what was on
screen. That includes the model's rewrites and a reading too short to
convert, which stays kana (shorter than the policy's `min`, two kana by
default). Where the display has words the model changed
(`Piece::model_changed`), such a commit cancels the lessons it
contradicts there that are not the user's choices, as above; a word in
kana is never one the model changed. While part of it was kana the policy would have converted, not
even the input history records it (`Session::commit_unlearned`). "What was
displayed" includes, for half a second after a push, the display that push
replaced: the frontend looks for pushes every so often, and its commit may
leave before it has drawn the last one. Any other commit in a live
composition is compared with what the policy had planned, as with a
verified conversion above. Text the user chose from the candidates reaches
the commit, and learning, as before.

Measured through the host on the dev set (`tsubame bench learning
--through-host`: every author's sentences in order, each converted,
verified, scored and then committed as the author wrote it; CI runs of
the pull request that put the lane into the host):

| | Top-1 | Against | Fixed | Broken | Net |
| --- | --- | --- | --- | --- | --- |
| Dictionary alone | 46.3% (1004) | | | | |
| Learning | 49.6% (1075) | dictionary alone | 105 | 34 | +3.3 points |
| Verification | 57.4% (1243) | dictionary alone | 285 | 46 | +11.0 points |
| Verification and learning | 58.6% (1270) | verification | 82 | 55 | +1.2 points |
| Verification and learning | | learning | 240 | 45 | +9.0 points |
| The same, without the second rule | 58.6% (1270) | with it | 50 | 50 | 0.0 points |

(The first row is 46.3% and not the 46.5% of the tables above because
through the host every sentence is converted with the previous commit
behind it: the host remembers the class of the last committed word, as
described in the previous section. The in-process simulation of the same
commits gives the same 1004 and 1075, sentence for sentence.)

What this says, and does not:

* Verification does not undo learning. Together they are better than
  either alone.
* Learning adds little to verification: +1.2 points, 82 sentences fixed
  and 55 broken (sign test p = 0.03). The model corrects most of what a
  lesson would have corrected, and
  where it would have been right, a lesson without context can make it
  wrong: "last correction wins" (below) now also overrides a model that
  reads the context.
* The second rule is not supported by this measurement: with it 50
  sentences are fixed and 50 broken. The simulated user's
  choices are the reference text, so a user who insists on a spelling the
  model disagrees with does not exist in it; the rule is for that user.
  The honest summary is that it costs nothing measurable and that its
  benefit was not measured.
* The third rule was tested for what it does, not for what it gains: the
  simulation commits right after the verified conversion arrives, and
  counts it as seen.
* This measurement found a fault in the third rule: the host recorded a
  verified conversion as told to the frontend only after it had written
  the update, so a commit that arrived in between (the simulation's commit,
  when the host's thread was slow to come back) was not compared with it.
  Two runs on the same processor before that was fixed gave 1266 and 1269
  for verification and learning, and 1270 and 1271 without the second
  rule; the rows without learning or without verification were the same
  in every run. The host now records it before writing, and a test commits
  the moment each update arrives. The two runs since, on two different
  processors, agree in every figure of the table: evidence that the
  figures now repeat, from two runs.
* Since TSU-94 a commit of what was shown teaches nothing. Here that is
  every sentence the model got right: before, each taught the dictionary
  lane the model's choice. In the run of that change ([run
  49855369915](https://github.com/tattsun/tsubame/actions/runs/49855369915),
  on a Xeon 6973P-C) verification and learning gave 1270, 80 sentences
  fixed and 54 broken against verification, where 1271 (82 and 55) was
  recorded before: those lessons were worth about one sentence. The rows
  without verification are unchanged.
* With a correction a full one (TSU-94, [run
  49863302157](https://github.com/tattsun/tsubame/actions/runs/49863302157),
  on a Xeon 6973P-C), verification and learning gave 1267: 76 sentences
  fixed and 53 broken against verification, three fewer than the 1270 of
  the run before on the same processor. Without verification learning is
  unchanged (1075).
* Since a lesson holds against the model only once the user chose it
  (TSU-94, [How sure a lesson is](#how-sure-a-lesson-is); [run
  49975633701](https://github.com/tattsun/tsubame/actions/runs/49975633701),
  on a Xeon 6975P-C), verification and learning gave 1286: 74 sentences
  fixed and 32 broken against verification (+1.9 points), where the run
  before gave 1267 (76 and 53). The simulated user corrects a wrong
  conversion from the candidates, so each correction is a choice: the
  spelling it replaced is refused from then on, and the one it wrote holds
  once it is chosen again. The guard is now worth 14 sentences: with it
  against the model free to overrule what the user taught, 41 sentences
  fixed and 27 broken (1286 against 1272, sign test p = 0.11). The
  simulated user corrects to the reference, so a spelling refused after
  one correction is one the model would have brought back wrongly. Before
  the choices were counted the guard fixed 46 and broke 51. With both
  sides held only after two choices the total was 1292 (60 fixed and 12
  broken against verification; the guard 25 and 5; [run
  49883169244](https://github.com/tattsun/tsubame/actions/runs/49883169244)),
  but a wrong display corrected once came back, which is what a user
  sees first ([How sure a lesson is](#how-sure-a-lesson-is)).

### What learning adds to the model

TSU-125 (December 2026) set out to make learning pick up a user's
spellings faster with the model on: from +1.9 points of learning added to
verification to +3.5. It did not get there. The ideas measured are below,
and so is why the gain stops where it does, read sentence by sentence from
the benchmark (dev half only; the held-out half was not run). `tsubame
bench learning --through-host --dump FILE` writes one line per sentence:
whether each arm got it right, and what verification, the dictionary's
draft with learning, verification with learning and the arm without the
guard wrote. CI's analysis job keeps that file
([accuracy-analysis.md](accuracy-analysis.md#how-it-is-measured)), and the
benchmark now prints each arm's score right up to spelling.

The run of `main` it started from, before the lattice rules of TSU-124
([run
50196397629](https://github.com/tattsun/tsubame/actions/runs/50196397629),
the arm `baseline`, on an EPYC 7763): verification 1,250, verification and
learning 1,291, so 73 sentences fixed and 32 broken (+1.89 points). By the
score that accepts other spellings of the same words ([right up to
spelling](benchmarks.md#right-up-to-spelling)) learning adds less: 1,848
right up to spelling with verification, 1,857 with learning too (+0.42
points). Most of what learning fixes is a spelling the score accepts
anyway.

**What it breaks.** In 27 of the 32 sentences learning broke, the author
had once replaced the spelling the sentence now uses, and writes it again
(`できる` replaced by `出来る` once, `できる` later). After that one choice
the model may not bring it back ([How sure a lesson is](#how-sure-a-lesson-is)),
and here the model would have been right. Most of them are one author's,
the one with 560 sentences, who writes many words both ways. The other
five follow a correction to another word of the same reading: after
`こと` was replaced by `古都` once, `こと` is a spelling the user replaced,
in every sentence. So a refused spelling is not always one the model
would have brought back wrongly: the simulated user corrects to the
reference, and the reference changes its mind too.

**What is left to fix.** Of the 876 sentences still wrong with learning, a
program written for this by an AI agent counted, mechanically, those that
differ from the
reference only in stretches the same author had corrected before, or in
another form of a word whose spelling the author had corrected (a
correction of `美味しい` to `おいしい`, and `美味しかった` later): 55. In 29 of
them the author had also written the other spelling before. That leaves 26
that a learner could get right from the author's corrections alone:

* 14 are another form of a corrected word (`行こ` after `行っ`, `うらやましく`
  after `うらやましい`);
* 12 had a lesson that was too weak in the new sentence, or one chosen
  once that the model overruled, which the rules allow (a preference holds
  against the model after two choices).

All 26 right and nothing more broken would make +3.1 points, not 3.5. The
other repeats that TSU-109 counted ([accuracy-analysis.md](accuracy-analysis.md#spelling))
are not corrections: 33 sentences still wrong differ only by a spelling
the author had written in an earlier sentence that came out right (`京都`,
which `教徒` replaces in a later sentence). That earlier commit is a commit
of what was shown, and it teaches nothing.

**What was measured** (through the host, KNB dev; CI runs
[50196397629](https://github.com/tattsun/tsubame/actions/runs/50196397629),
[50200648996](https://github.com/tattsun/tsubame/actions/runs/50200648996)
and [50203173268](https://github.com/tattsun/tsubame/actions/runs/50203173268)
of an experiment branch, each arm on a runner of its own: EPYC 7763, 9V45
and 9V74, Xeon 6975P-C; accuracy does not depend on the processor, and
verification is 1,250 in every arm):

| Variant | Verification and learning | Against verification: fixed / broken | Learning added | Right up to spelling | Pairs at the end |
| --- | --- | --- | --- | --- | --- |
| Shipped | 1,291 | 73 / 32 | +1.89 points | 1,857 | 3,244 |
| A preference held after one choice, not two (a diagnostic; against the rules of TSU-94) | 1,279 | 75 / 46 | +1.34 points | 1,856 | 3,277 |
| Other forms of a corrected word | 1,295 | 80 / 35 | +2.08 points | 1,858 | 6,471 |
| The same, for stems of two kana or more | 1,292 | 75 / 33 | +1.94 points | 1,857 | 5,760 |
| Other forms, and a choice between kana and kanji made at least 1,000 strong | 1,293 | 81 / 38 | +1.98 points | 1,858 | 6,488 |
| Accepted text a little cheaper (a diagnostic; against the rules of TSU-94) | 1,295 | 77 / 32 | +2.08 points | 1,859 | 7,154 |
| Both | 1,299 | 84 / 35 | +2.26 points | 1,860 | 10,344 |

How each worked (the code is on the branch
`experiment-learning-forms-not-adopted`; its commit message has the
details):

* **Other forms of a corrected word.** A correction between the reading in
  kana and a spelling with kanji, of a verb or adjective, was applied to
  the word's other forms as well: the dictionary's tables of endings
  (`cforms.def`, as for the user dictionary's verbs) cut the word to its
  stem and put every other ending on it, and the forms the system
  dictionary has were taught the same step, and counted the same choices.
  So `おいしかっ` became cheaper and `美味しかっ` was refused to the model
  after `美味しい` was corrected to `おいしい` once. A correction between two
  kanji (`行っ` and `言っ`) was not carried over.
* **Stems of two kana or more.** The same, without words whose stem is one
  kana (`行く`, `言う`, `見る`, `出る`): their kana forms are forms of several
  words, and a correction of `行っ` to `いっ` may be one to `言っ` written in
  kana (`六波羅蜜寺に行った` came out `言った`).
* **At least 1,000 strong.** After a commit chosen by the user, a lesson
  between a reading's kana and a kanji spelling was made at least 1,000
  strong either way, so that it holds in sentences where the step sized
  for the first one is too small.
* **Accepted text a little cheaper.** A commit of what was shown made the
  content words in it at least 600 cheaper, where their reading has
  another spelling: what Mozc's history of the user's words does. It is a
  lesson from a passive commit, which TSU-94 ruled out; it was measured to
  know what that rule costs here.

Why none is adopted:

* The other forms gain four sentences against the shipped rules (11 fixed,
  7 broken), and one for stems of two kana or more (3 fixed, 2 broken),
  while the learning file holds 78 to 99% more pairs, each listed on the
  page 覚えたこと. The sentences they break are those of an author who
  writes one form one way and another the other (`美味しかった` after
  `美味しい` was corrected to `おいしい`), or, with stems of one kana, a
  correction that was about another word (`行った` came out `言った`).
* A stronger lesson breaks more in the dictionary lane than it fixes
  (in one process, learning and the class: 1,073 at 1,000, 1,068 at 2,000
  and 1,050 at 4,000, against 1,075), and through the host it adds
  nothing to the other forms.
* Even learning from accepted text, which the rules of TSU-94 exclude,
  adds four sentences (+2.08 points), and with the other forms eight
  (+2.26). It also learns from a wrong display committed as shown: 5.0
  pairs on average on AJIMEE-Bench and 8.2 on KNB dev, where CI requires
  none ([ci.md](ci.md#limits)).
* Recovery from wrong commits stays within CI's limits in both measured
  arms. With the other forms, a wrong display was right within one
  correction in 9 of 11 AJIMEE-Bench sentences, corrected at once or
  committed as shown first, and in 18 of 29 KNB dev sentences in both
  cases; with accepted text a little cheaper, in 9 of 11 and 10 of 11, and
  in 17 of 28 and 18 of 29.

What would change the answer: users whose histories are longer and more
consistent than these blog authors' (a median of 36 sentences each; one
author writes `できる` and `出来る`, `いく` and `行く`, `とき` and `時` in turn),
or a reference that accepts both spellings, so that a correction made to
match it is a choice a user would make.

## Wrong commits

The simulations above play authors who always commit what they meant.
Users also commit what they did not mean, and change their minds.
`tsubame bench learning --recover --through-host` measures what one such
commit leaves behind. Every sentence and case is played by a user of its
own, who types the sentence through a real engine host with its neural
lane and live conversion on, in real time (one key every 120 ms, in
romaji), presses Enter once and looks at what is displayed when nothing
more changes. The cases:

* **A choice over a right display, then a change of mind.** For the
  sentences displayed right with nothing learned. The user commits another
  spelling over the right display: the reading in hiragana (what F6
  writes), or the dictionary's best candidate that is not right. Typed
  again, does the display follow the choice? If not, the user makes the
  same choice once more and types the sentence again. Then the user
  changes their mind: commits the right text over what is displayed, and
  types the sentence again, up to three times. Is it displayed right
  again?
* **A wrong display, committed as shown.** For the sentences displayed
  wrong with nothing learned: the user commits what was shown (did not
  notice, or let it be), types the sentence again, then corrects it as
  above. The control is the same sentence corrected at once.

Each commit reaches the host as a frontend's does: a commit of what is
displayed is a plain one; a choice and a correction are marked as the
user's choice (protocol 12, [How sure a lesson is](#how-sure-a-lesson-is)),
with a conversion key for the hiragana and from the candidates otherwise.
Nothing tells the host which case it is in. The benchmark also counts the
(reading, spelling) pairs remembered after the first wrong commit.

CI runs it in the job that measures through the host
([ci.md](ci.md#limits)) on three sets: the 38 sentences about software
work in [`it-loanwords.json`](../crates/tsubame-cli/benchdata/it-loanwords.json)
(loanwords in katakana next to ordinary words; written for tsubame, the
sentences and their references by an AI model and not checked by a
person), the first 60 sentences of AJIMEE-Bench, and, for wrong displays
only, the first 80 of the KNB dev set.

### What it found

From the run on the change that added the benchmark ([run
49851868426](https://github.com/tattsun/tsubame/actions/runs/49851868426),
on an EPYC 7763). A choice over a right display, for the sentences displayed
right with nothing learned (38 of 38 IT sentences, 51 of 60 AJIMEE-Bench
sentences). "Right again" counts the sentences whose display followed the
choice; "pairs" is the mean number of (reading, spelling) pairs remembered
after the first choice:

| Set, the choice | Played | Followed after 1 | After 2 | Not followed | Right again after 1 correction | 2 | 3 | Not after 3 | Pairs |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| IT, the reading in hiragana | 38 | 26 | 5 | 7 | 3 | 1 | 0 | 27 | 8.7 |
| IT, another candidate | 38 | 36 | 0 | 2 | 30 | 2 | 3 | 1 | 2.0 |
| AJIMEE-Bench, the reading in hiragana | 51 | 34 | 7 | 10 | 7 | 2 | 2 | 30 | 18.1 |
| AJIMEE-Bench, another candidate | 51 | 42 | 5 | 4 | 43 | 0 | 1 | 3 | 3.1 |

A wrong display, for the sentences displayed wrong with nothing learned
and displayed the same when typed again (9 and 8 of the 9 on AJIMEE-Bench,
29 and 28 of the 29 on KNB dev). "Right at once" is a display that came
right with no correction:

| Set, case | Played | Right at once | After 1 correction | 2 | 3 | Not after 3 | Pairs |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| AJIMEE-Bench, committed as shown, then corrected | 9 | 0 | 6 | 1 | 0 | 2 | 3.1 |
| AJIMEE-Bench, corrected at once | 8 | 0 | 8 | 0 | 0 | 0 | 5.2 |
| KNB dev, committed as shown, then corrected | 29 | 0 | 16 | 0 | 1 | 12 | 2.7 |
| KNB dev, corrected at once | 28 | 0 | 19 | 0 | 0 | 9 | 3.0 |

What this says:

* **A sentence committed once in hiragana mostly stays in hiragana.** The
  display follows the choice in four sentences of five. After that, three
  corrections bring the right spelling back in one sentence of eight on
  the IT set and one of four on AJIMEE-Bench. The choice leaves 9 to 18
  pairs behind, from the words of the whole sentence, where another
  candidate leaves 2 or 3. The pairs a correction does not reach stay, and
  the model does not overrule what the user taught (["The model does not
  overrule the user"](#with-the-neural-lane)).
* **Another candidate is undone by one correction** in five sentences of
  six on the IT set and eleven of twelve on AJIMEE-Bench.
* **A wrong display committed as shown cost a later correction** on KNB
  dev: 16 of 29 right after one correction, against 19 of 28 corrected at
  once. Committing what was shown taught it, so the correction had more to
  undo. On AJIMEE-Bench the sets are too small to tell. Since a commit of
  what was shown teaches nothing (TSU-94, [run
  49855369915](https://github.com/tattsun/tsubame/actions/runs/49855369915)
  on a Xeon 6973P-C), it costs nothing: 19 of 29 on KNB dev and 9 of 9 on
  AJIMEE-Bench, and no pair is left behind by the commit as shown.

* **Since the carry stops before a word kept from the model** (TSU-94,
  ["The model does not overrule the user"](#with-the-neural-lane); [run
  49858755898](https://github.com/tattsun/tsubame/actions/runs/49858755898)
  on an EPYC 9V74), one correction undoes the hiragana: in 28 of 28 IT
  sentences and 35 of 38 on AJIMEE-Bench, and three corrections fail in 0
  and 3, where they failed in 27 and 30. Another candidate is undone by one
  correction in 37 of 37 and 46 of 48. The display follows the hiragana
  in fewer sentences than before (28 of 38 and 38 of 50 within two
  choices, from 31 of 38 and 41 of 51): what the user taught is kept where
  the model objects to it, but no longer holds the rest of the sentence
  as the reading grows.

* **A correction made a full one** (TSU-94, [run
  49863302157](https://github.com/tattsun/tsubame/actions/runs/49863302157))
  changes none of these figures: after the carry stop, one correction was
  already enough wherever the display had followed the choice.

* **A lesson that holds only once the user chose it** (TSU-94, [How sure
  a lesson is](#how-sure-a-lesson-is); [run
  49975633701](https://github.com/tattsun/tsubame/actions/runs/49975633701),
  on a Xeon 6975P-C): a wrong display corrected at once is right after one
  correction in 8 of 9 on AJIMEE-Bench and 17 of 28 on KNB dev, and
  committed as shown first in 8 of 9 and 18 of 29 (before: 8 of 8, 19 of
  28, 9 of 9 and 19 of 29). With both sides of a lesson held only after
  two choices it was 4 of 10 and 2 of 27 corrected at once, 3 of 10 and 2
  of 29 committed as shown ([run
  49883169244](https://github.com/tattsun/tsubame/actions/runs/49883169244)):
  the model wrote its rewrite again over the correction. The display
  follows another candidate within two choices in 37 of 38 IT sentences
  and 49 of 51 on AJIMEE-Bench, and the hiragana in 26 of 38 and 31 of 51
  (28 of 38 and 38 of 50 before). One correction undoes the hiragana in 26
  of 26 and 29 of 31, another candidate in 37 of 37 and 47 of 49.

* **A reading of one kana learned only from a choice, and the renewal of
  only the pairs used** (TSU-94, [run
  49988691603](https://github.com/tattsun/tsubame/actions/runs/49988691603),
  on an EPYC 9V45), change none of these figures. The display follows the
  hiragana within two choices in 26 of 38 IT sentences and 30 of 50 on
  AJIMEE-Bench, with 8.7 and 18.0 pairs, and another candidate in 37 of
  38 and 48 of 50. A wrong display corrected at once is right after one
  correction in 9 of 10 and 18 of 29, committed as shown first in 8 of 10
  and 18 of 29. KNB learning with verification gives 1286 (74 fixed, 32
  broken). Every choice and correction here is marked as the user's, so
  the first rule does not come into play, and the histories are far
  shorter than a half-life.

* **A commit of what the model wrote cancels the lessons it contradicts**
  (TSU-94, [run
  50063567237](https://github.com/tattsun/tsubame/actions/runs/50063567237),
  on an EPYC 9V74). Sentence by sentence against run 49988691603 above,
  the only differences come from the machine. On this one, one
  AJIMEE-Bench sentence and one KNB dev sentence are displayed right with
  nothing learned, so the sets of wrong displays have 9 and 28. A long KNB
  dev sentence is displayed differently from one typing to the next: it
  was right after two corrections, committed as shown first, and was not
  played corrected at once. A wrong display corrected at once is right
  after one correction in 8 of 9 on AJIMEE-Bench and 16 of 27 on KNB dev,
  committed as shown first in 8 of 9 and 16 of 28, and the commit as shown
  leaves no pair behind. The display follows the hiragana within two
  choices in 26 of 38 IT sentences and 31 of 51 on AJIMEE-Bench, with 8.7
  and 18.0 pairs, and another candidate in 37 of 38 and 49 of 51. Every
  user here starts with nothing learned and makes every choice and
  correction their own, so such a commit has nothing to cancel. KNB
  learning with verification gives 1286 again (74 fixed, 32 broken).
  There the users commit what they meant, often what the model wrote, so
  such commits do cancel lessons: the users end with 3,278 pairs instead
  of 3,302, and the guard fixes 40 sentences and breaks 26 (41 and 27
  before).

* **One step for the reading in kana was tried and not adopted** (TSU-94,
  branch `experiment-kana-one-step-not-adopted`). A commit of the reading
  in kana as it was typed (F6, F7, the kana candidate) took one step
  against the converter's first choice, and one against what was shown,
  instead of stepping until the kana came first. Where no word of the
  dictionaries is written in kana for the stretch, no lesson can make the
  kana cheaper, so the steps go on from one first choice to the next and
  pass over runners-up the user never saw. With one step a choice in
  hiragana left fewer pairs (7.0 on the IT set and 14.9 on AJIMEE-Bench,
  from 8.7 and 18.0), but the display followed it after one choice in 2
  of 38 and 4 of 51 sentences, from 10 and 12, and within two choices in
  22 of 38 and 16 of 51, from 26 and 31 ([run
  49975637730](https://github.com/tattsun/tsubame/actions/runs/49975637730)
  on an EPYC 7763, against run 49975633701 above; without the rule of one
  choice for a replaced spelling, 19 of 38 and 17 of 50 from 23 and 25,
  [run 49892162031](https://github.com/tattsun/tsubame/actions/runs/49892162031)
  against run 49883169244). KNB dev did not change. A user who writes a
  reading in hiragana on purpose wants it to stay, and the pairs of the
  runners-up are not held against the model (they were not on screen, so
  no choice counts for them), so the steps stay. What would change the
  answer: a lesson that makes the kana itself cheaper where the
  dictionaries lack it, so that one step is enough; or evidence that the
  pairs left behind cost later sentences more than a display that does
  not follow the user's choice.

CI has limits on both choices and on a wrong display, corrected at once
or committed as shown ([ci.md](ci.md#limits)).

## Limits, and what is wrong with this design

* **Last correction wins on true homophones.** With no context in the
  lesson, a user who writes both `行って` and `言って` teaches the
  converter back and forth, and each lesson can break the other use. The
  broken sentences in the tables above are where this shows (they were not
  classified one by one). A lesson conditioned on the class of the word
  before was built and measured, and did worse; one conditioned on the
  word itself did no better on this data, though it settles a conflict
  that repeats ("Not tied to the word before", above).
* **The ceiling is low on this data.** Three points, where failures that
  are a matter of spelling habit are estimated at over half. With the
  model, learning adds 1.9 points, and corrections alone could add about
  1.2 more at best ([What learning adds to the
  model](#what-learning-adds-to-the-model)). Most of a
  short history's mistakes are first occurrences; the model can only repeat
  a correction, not generalize from one. Generalizing to words of the same
  kind was tried and did worse ("Not carried over to words of the same
  kind either", above).
* **One spelling per reading and context.** `にわにわ → 二羽庭` cannot be
  learned: both halves have the same reading, and the lesson is per
  (reading, spelling), not per position. A reading does keep a number for
  each spelling, but which one wins does not depend on the words around
  it (see above for the attempt).
* **Single characters.** If a correction leaves one character that no
  dictionary knows next to known words, there is no word to carry the
  lesson. Runs of two or more become a learned word.
* **A kana stretch has no real class.** A learned word spelled out in kana
  is treated like an unknown word (a noun that takes `する`), so it connects
  to its neighbours worse than a dictionary word of its own class would.
  Words the neural lane added keep their class (above).
* **The simulation is optimistic about the teacher and pessimistic about
  time** (above). None of this has been measured on anyone's real typing.
