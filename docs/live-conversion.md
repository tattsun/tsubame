# Live conversion: what is shown, and when

tsubame converts while the user types, without a conversion key. Two sources
feed the display: the dictionary lane answers every key in microseconds with
a *draft*, and the neural lane answers some tens of milliseconds later with a
*verified* text that is right far more often. Shown as they come, the draft
appears, changes with every key, and is then replaced by the verified text:
the display twitches.

This document describes the component that decides what is shown when
([`tsubame_core::live`](../crates/tsubame-core/src/live/mod.rs)): its rules,
its settings and their reasons, how the engine host runs it, how it is
measured, and [what it cannot do](#limits).

In short, with the default (`steady`):

* A word converts when the next word is begun, or the user pauses or presses
  Enter, and it appears as the model read it. If the model takes too long,
  the dictionary's draft is shown and corrected when the answer arrives.
* What the user chose is never changed by anything automatic, text shown
  converted never goes back to kana, and text 12 kana behind the end no
  longer moves.
* A key never waits for the model. With no model the same rules give a live
  conversion from the dictionary alone.

## The component

`Live` is a state machine. It never reads a clock, starts a thread or talks
to a model; it is given events and says what the display is. The same events
therefore give the same display on every platform, and its tests need no
model. An event is a key, an answer of the model, a timer, Enter, a move of
the caret, a choice of the user, or the candidate list opening or closing.
Each returns a `Step`: whether the display changed, a verification to order
from the neural lane (`Order`), and when to call again if nothing else
happens first.

The display is `Live::screen()`: the composition word by word, each with its
reading, the text shown for it, a state (`Kana`, `Draft`, `Verified`,
`Manual`), whether it is settled (nothing automatic will change it), and the
marks for [unsure](#unsure-phrases) and [changed](#changed-phrases) phrases;
and the keys that are no kana yet, shown as typed.

The policy asks the dictionary lane for one thing: the best conversion of the
reading *that starts with the text it has decided to keep*
(`Session::candidates_with_prefix`). That takes tens of microseconds.

## The rules

The display is a prefix that is kept, followed by a tail that is free.

1. **Decided by hand.** Whatever the user chose from the candidate list, and
   everything before it. Nothing automatic changes it: not a draft, not a
   verification that was already on its way, not a timer. Only the user does,
   by choosing again or deleting into it. The neural lane is told
   (`Order::locked`), so that it spends no work arguing with it, and a result
   that does not line up with it is not used.
2. **Frozen.** Verified, converted text that ends `window` kana or more
   before the end of the reading. From then on it is treated like text
   decided by hand.
3. **Verified.** The words a verification agreed with; if it ran out of time,
   as far as the model read. Drafts keep to them, so typing on does not bring
   the dictionary's own reading of the start back. A later verification may
   still change them until they are frozen, and they give way to a longer
   word that the model had not seen ([An answer from before the word was
   there](#an-answer-from-before-the-word-was-there)).
4. **The tail.** The best conversion of the rest, each word shown converted
   or kept in kana:
   * the last `hold` words stay kana while the user is typing;
   * a word that may be shown waits up to `patience` for a verification to
     cover it, and is shown as the draft if none comes (`tail=kana`); or it
     is shown as the draft at once (`tail=draft`);
   * a reading shorter than `min` kana is not converted at all, not on Enter
     either (Space still offers its candidates).

Around these:

* **Text never goes back to kana.** Once a character has been shown
  converted, its word is shown converted for as long as the reading stands,
  whatever the rules above would say. It may become another word.
* **Late results are used as far as they still apply** (`stale=salvage`). A
  verification of an older reading is right about the words before the point
  where the reading has changed since. The word that touches that point is
  not taken: it may be growing into another word.
* **While the candidate list is open nothing moves.** Results that arrive are
  discarded, timers do nothing. When it closes, the tail is composed again
  and, if part of it is unverified, a verification is ordered.
* **Enter** (`Live::flush`) shows everything that was held back or waiting
  for the model, converted as planned, until the next key. Whether it commits
  at once is the user's setting ([`live.enter`](#the-users-settings)).
* **An `n` that no key follows is `ん`.** While the user types it is a key like
  any other that is no kana yet. At a pause, and on Enter, the word it ends is
  converted with the `ん` in it ([An `n` at the end](#an-n-at-the-end)).
* **A request has a time budget** (`budget`). A request that runs out returns
  what the model has read so far; the policy shows that part as verified and
  asks again, for as long as each request gets further. Without a budget a
  long sentence would show nothing before the model had read all of it.
* **Requests queue instead of interrupting** (`interrupt=off`). The newest
  request waits for the one that is running and replaces any other that is
  waiting.
* **With no model** (none installed, or it failed) nothing is ordered and
  nothing waits.
* **The caret.** The words held back are the ones at the caret, wherever it
  is. A converted word the caret is inside is shown in kana, so that the
  caret has a place between two of its characters, and converted again when
  the caret leaves. After an edit in the middle, text behind the change stays
  converted, though it is drafted again; a word the change cuts through
  starts over.
* **A burst of keys** (`burst`): three keys or more, each less than 15 ms
  after the one before, are a paste, a macro or keys that queued up, not
  typing. No verification is ordered for them key by key. Once no key has
  come for three times that gap, one is ordered for the whole reading; until
  it answers, or `patience` ends, the burst's text stays kana.

For example, `たとえばちょっこうざひょう` typed with the default. Brackets
mark words kept as the kana typed; each line is the display after an event:

```text
例えば (ちょっこう)          a key: the word being typed stays kana
例えば (ちょっこう) (ざ)     a key: the next word has begun; the wait for the model starts
例えば 直行 (ざ)             the answer
例えば 直行 座 (ひょう)      four keys later; an answer on the way has shown 座
例えば 直交 座標             the answer: with 座標 after it, the model reads 直交
```

The last line is the kind of rewrite that is left with the default: the model
changes its mind once more of the sentence is there, and is usually right to.

## Settings and presets

A configuration (a *display policy*) is written as a preset name, `key=value`
pairs, or both, separated by commas: `steady,hold=2,window=off`. A preset
name can only come first; without one the pairs change `steady`. The user's
settings that choose a policy are [below](#the-users-settings).

| Key | Values | `steady` | What it does |
| --- | --- | --- | --- |
| `tail` | `kana`, `draft`, `confident:<margin>` | `kana` | What unverified text shows: kana until the model has read it, the dictionary's draft, or the draft only where no other conversion (of the best eight) is within `margin` cost of the best |
| `patience` | ms, `off` | 150 | How long a word that could be shown waits for the model before its draft is shown. `off` waits for ever |
| `hold` | words, from 0 | 1 | Words at the cursor kept in kana while typing |
| `settle` | kana, from 0 | 0 | A word is shown only after its boundaries have stood while this many more kana were typed. Lapses at a pause, as `hold` does |
| `pause` | ms | 350 | No key for this long is a pause: held words convert. 1.5 times as long [after an `n`](#an-n-at-the-end) |
| `min` | kana, from 0 | 2 | A shorter reading is not converted (a lone `は` stays `は`) |
| `keep` | `on`, `off` | `on` | Drafts keep to the verified words |
| `keep-last` | `on`, `off` | `off` | Also keep the word a verification ended with, if the draft still ends a word there after the next key. Needs `keep` |
| `window` | kana, `off` | 12 | Converted text this far behind the end is frozen |
| `freeze-after` | ms, `off` | `off` | Text unchanged on screen for this long is frozen |
| `freeze-verified` | `on`, `off` | `off` | Verified text is frozen as soon as another word follows it |
| `freeze-unverified` | `on`, `off` | `off` | The freezing rules also apply to text no verification has covered |
| `stale` | `salvage`, `drop` | `salvage` | What happens to a result for an older reading |
| `interrupt` | `on`, `off` | `off` | Whether a key cancels the running verification |
| `budget` | ms, `off` | 150 | Time budget of one request |
| `burst` | ms, `off` (or 0) | 15 | Three keys or more closer together than this are a burst |
| `adapt` | `on`, `off` | `on` | `patience` and `pause` follow the measured model and typist (in the engine host) |

| Preset | Differs from `steady` in | In words |
| --- | --- | --- |
| **`steady`** (default) | | One word behind the cursor, as the model read it |
| **`eager`** | `tail=draft`, `hold=0`, `min=1`, `keep-last=on` | Everything at once from the dictionary's draft; the model corrects afterwards |
| **`calm`** | `hold=2` | Two words behind the cursor; hardly ever changes what it has shown |
| `held` | `tail=draft`, `hold=0`, `min=1`, `window=off`, `stale=drop`, `interrupt=on`, `budget=off`, `patience=off`, `burst=off`, `adapt=off` | A baseline for measurements: the draft on every key, kept to the verified words |
| `raw` | `held` with `keep=off` | The other baseline: both lanes as they come |

In simulated typing (60 sentences of AJIMEE-Bench, a key every 120 ms, the
model as fast as on a four-core CI runner), text already shown converted is
rewritten 95.9 times per 100 kana with `raw`, 42.1 with `eager`, 6.5 with
`steady` and 0.9 with `calm`. The price is a wait: a character that needs
converting is first shown converted 350 ms after it was typed with `steady`
(median), 720 ms with `calm`, at once with the others. All presets end with
the same text, give or take a sentence or two ([the
table](benchmarks.md#what-the-typist-sees)).

### Adapting

With `adapt=on` the engine host measures the model's answer times and the
gaps between the user's keys, across all connections, and gives each
composition values that fit them as it starts, so that nothing shifts in the
middle of a sentence (`tsubame live status` shows them):

* **patience** covers nine answers in ten with a quarter to spare: 1.25 × the
  90th percentile, between half and four times the configured value (75 to
  600 ms with the default), once 5 answers are measured. `off` stays off.
* **pause** is 2.5 × the median gap, never shorter than configured and never
  longer than 1.2 s, once 8 gaps are measured. For somebody who types slowly,
  350 ms is hardly more than the time between two keys.

Gaps under 15 ms (bursts) or over 1.5 s (the user stopped) are not counted.
The last 64 of each kind are kept, in memory only.

### Why the defaults are what they are

* **`hold=1`.** The word being typed is the one most likely to become another
  with the next key: `きょ` is shown as a word, then `きょう` as another.
  Leaving it in kana has the largest effect of all settings, for one word of
  delay. A second word held back removes most of what is left (`calm`); with
  three, much of the line is kana waiting.
* **`tail=kana`, `patience=150`** have the second largest effect: the draft is
  never shown where the model would change it. That only works while the
  model answers within the patience. More patience changes nothing on a fast
  machine and is paid on every word on a slow one; 150 ms is a judgement
  about that, which adapting corrects for the machine.
* **`keep-last`** helps a policy that shows drafts (`eager`). Under `steady`
  it would show the model's reading of a shorter sentence where a short wait
  brings its reading of the present one.
* **`tail=confident`** is in no preset. The dictionary's cost margin says
  little about what the model will change, so it only lands between `kana`
  and `draft`.
* **`window=12`, no other freezing.** Freezing bounds how far back a rewrite
  can reach, which matters when results are late. Freezing early costs
  accuracy: the model reads `きょうはいい` differently once `てんき` follows, and
  the later reading is usually right. `freeze-verified=on` loses most of the
  sentences the model would have got right; a window much narrower than 12
  loses some, more with a slow model. `freeze-after` is the wrong unit: what
  a word needs is the context after it and the model's answer about that,
  however long they take.
* **`stale=salvage`, `interrupt=off`** make a slow model of use while the
  user types. If every key interrupted it, or answers for readings that have
  grown since were dropped, nothing would be corrected until the user stops,
  and then far back. Where answers come about one key late, dropping them
  would give somewhat fewer rewrites; the default takes what fails gently.
* **`budget=150`** is the length of the patience, so that a word shown as a
  draft has its correction on the way. At a human pace it is seldom reached;
  it is there to bound long texts.
* **`settle=0`.** `settle` catches what `hold` does not, fragments of a
  half-typed word ([Limits](#limits)), at a similar price in delay. It does
  most without a model.
* **`burst=15`.** Converting a paste key by key would order a verification
  for each key, show and freeze drafts on the way, and carry what the model
  said about fragments into the final text. The price of the rule is that the
  text stays kana until the burst ends. A frontend that receives a whole text
  at once should still hand it over as one event.
* **`min=2` and `pause=350`** are judgements.

### An answer from before the word was there

`nihongo` typed quickly, then Space, must give `日本語`, whatever moment an
answer comes at. The danger lies between two keys:

1. The lane answers for `にほ`. That reading can only be `に` and `ほ`, and the
   model agrees with those two kana.
2. `ん` and `ご` are typed before the next answer. If `に` counted as verified,
   every draft would have to start with it, and no word that starts with a
   kana `に` is `日本語`: the best of the rest is `にほん五`.
3. Space or Enter would take that plan as it is. The answer for `にほんご`
   comes too late: the user is choosing.

The same would happen in the lane, which starts each request from what the
last one confirmed, and there no waiting would help either. It takes only a
key that comes before the answer to the one before it. With a slow model,
keeping such answers is worse for short phrases than having no model.

So what the model said about an older reading counts only as far as the model
could know better. Where the dictionary's own conversion of the present
reading has a word that *begins in what the model read and ends in what was
typed since*, the verified words from that word on are given up, in the
policy (`Live::give_up_outgrown`) and in what the lane carries
(`before_outgrown` in `verify.rs`). What the model preferred within what it
had read stays.

**Text on screen.** Words still in kana lose nothing by this. Where they are
shown converted, the text would change with the key, and the longer word is
often the wrong one of two that sound alike (`専攻` to `選考` and back). They
give way only if a sentence that keeps them costs 2,000 more than the
dictionary's best (`OUTGROWN`; about fifty times less likely): `装置` when
`そうちゃく` has been typed, which would otherwise leave `装置ゃ区`. Anything
from 1,000 to 4,000 does nearly the same.

### An `n` at the end

`n` is `ん` if nothing follows it, and the beginning of `な` or `にゃ` if a vowel
or a `y` does. Very many words end in `ん` (`写真`, `時間`, `すみません`), and
many people type that last one with a single `n` and press Enter. The reading
of `konosyasin` without its last key is `このしゃし`: converted so, with the `ん`
put after it, it gives `この斜視ん`.

* **While typing** the `n` is shown as typed and the reading ends before it.
  Converting it as `ん` on every such key would be wrong each time `な`, `に` or
  `の` is meant, which in Japanese text is two times in three.
* **At a pause and on Enter** the policy takes it into the reading as `ん`
  (`Live::take_up`) and converts the word again: `この写真`. The user sees that
  before it is committed, unless they chose `convert`. Space, punctuation and
  the next consonant make it `ん` too, as anywhere.
* **The next key may still take it back.** An `a` makes it `な`, a second `n` or
  a `'` leaves the one `ん` there is, Backspace deletes the `n`. The words are
  then drafted again, as if there had been no pause.
* **What is on screen is what is committed.** With `live.enter` at `shown`, and
  when the focus leaves, the text is committed as it stands: `このしゃしん`
  if the word is still kana.
* It is the romaji table that says whether a key is a kana when nothing
  follows. `k`, `sh` or `ny` are none and stay as typed.

**The pause is 1.5 times as long while an `n` waits** (`ALONE_PAUSE`), and the
word it is in stays kana until then. Everybody hesitates now and then between
the `n` and the `a` of `な`, and each time would see a word with an `ん` that is
not meant. So many times did the vowel after an `n` replace converted text, in
the 6,156 places in the KNB dev set (2,167 sentences) where one follows, with
`steady` and no model:

| Typing | `n` never taken as `ん` | after the usual pause | after 1.5 × the pause |
| --- | ---: | ---: | ---: |
| even, a key every 120, 400 or 600 ms | 89 | 89 | 89 |
| uneven, median 200 ms | 172 | 374 | 208 |
| uneven, median 400 ms | 176 | 383 | 213 |
| uneven, median 600 ms | 255 | 613 | 308 |

Typing evenly is no trouble at any speed, since the pause
[adapts](#adapting) to it. Typing unevenly would have more than doubled the
rewrites; at 1.5 there are about 1.2 times as many as before. Twice the pause
would save a few more, but who does end a word with one `n` and then waits,
without pressing Enter, waits for it: 0.53 s instead of 0.35 s with the usual
pause, up to 1.8 s for somebody who types slowly. Enter never waits. It is a
constant, not a setting. How uneven typing is was made up for this
measurement, not taken from anybody's: the time between two keys is spread
around the median (log-normal, σ 0.6), so that about one in sixteen is more
than 2.5 times the median.

## The neural lane's heuristics

Three rules of the verification loop
([architecture.md](architecture.md#the-neural-lane)) act from one key to the
next. Each can be switched off for a measurement (`VerifyOptions`, and the
options of `bench` in brackets).

**The carried prefix** (`--no-carry`). Each request starts from the words the
last one confirmed, instead of from the dictionary's draft. That saves work
of the model and some rewrites while typing, at the same accuracy. (Without
live conversion the host verifies a sentence once more [without
it](architecture.md#the-neural-lane), so that the result does not depend on how
fast it was typed.) The word
that touches the point where the reading changed is not carried, and the
carry ends earlier in two cases:

* **It gives way to a word that was not there yet**, by the rule
  [above](#an-answer-from-before-the-word-was-there). A person's full name is
  such a word: until its last kana is typed, its beginning is read as other
  words. The model may not rewrite a full name the dictionary has, but
  carried words would keep the dictionary from writing it.
* **It stops before an objection left standing** (`--carry-stop`): the first
  word the model objected to by a margin of 1 or more and that stayed. That
  is most often a word the user taught, which is kept from the model
  ([learning.md](learning.md#with-the-neural-lane)). Carried, it would stay
  however the reading grew, and a sentence once committed in kana would keep
  its kana through every correction.

**The dead-end rule** (`--no-rollback`). When constraints the model was just
granted lead to a dead end, they are taken back too. No measurement tells the
two apart; the rule costs nothing and prevents an ugly result (`4十五` for
`よんじゅうご`), which a test reproduces.

**The memory of dead ends** (`--settled-kana`). A dead end is remembered for
the following keys only if it lies 12 kana or more before the end of the
reading. Do not shorten that distance: what cannot be granted now can often
be granted one key later, when the word is complete, and remembering every
refusal loses a large part of the right sentences. The memory itself saves
nothing that can be measured; the distance is what makes it harmless.

## The final text

A display policy changes when text appears, not what the engine concludes.
Typing is not worse than converting whole: once all results are in, 52 of the
60 AJIMEE-Bench sentences are right on screen, and the engine given each
whole sentence at once gets 50. The difference is noise.

Two things a policy can do cost accuracy: freezing early, and throwing
results away on a slow machine. The default does neither. What Space or Enter
gives before the model has answered is [a limit](#limits).

## Unsure phrases

A phrase that the model nearly wrote another way gets a faint mark while it
is shown: on Windows a dashed underline in the application's colour
([windows-frontend.md](windows-frontend.md#live-conversion)). Ctrl+. goes to
the next marked phrase with its candidates open, what is shown selected and
the model's alternative right after it. Most sentences have no mark. The
setting `live.unsure` switches the marks off; it is on by default.

**Where a mark comes from.** An objection of the model with a margin under
1.0 (`VerifyOptions::min_margin`) is not followed: the model would have
written something else, by too little to change the text. Such a near-tie on
the final draft is marked when its margin is 0.6 or more (`DoubtOptions`).
Never marked: what the user taught or registered, the locked text, and a
phrase the user decided. The marks come only from the model, so there are
none in secure input or private mode, none in a sandboxed application (it has
no live conversion), and none while the lane is off or has not answered.

Objections the loop could not follow (the model wanted a word the lattice
cannot spell) are not marked: on the KNB dev set a phrase under one is not
much more often wrong than any other.

**The threshold.** Marks are to be rare, under about one in ten sentences,
and worth looking at. On the KNB dev set (2,167 sentences) 0.6 gives 8.3
marks per 100 sentences. A marked phrase is wrong in 43.3% of the cases, an
unmarked one in 8.4%. The first figure hardly changes with the threshold,
only the number of marks does, and 0.6 is the lowest threshold that keeps
under the limit with room to spare. So a mark is a hint, not an alarm; and no
mark does not mean checked: 94% of the wrong phrases on that set have none,
mostly because the model was sure of a wrong answer. CI fails if the marks go
over 12 per 100 sentences or if fewer than 35% of the marked phrases are
wrong ([ci.md](ci.md)).

**Spellings are marked too.** Many near-ties are two spellings of one word,
one of them the reading in kana (`時`/`とき`). The mark then says that the
model could have gone either way, which a writer with a habit of their own
settles with one key. Leaving them out would halve the marks, and the rest
would be less worth looking at (33.0% wrong).

**Marks wait for a pause.** The reading comes first in the model's prompt, so
every key changes the margins of the whole draft; shown as each result came,
marks would appear and go away under text that did not change. So a complete
verification of the reading as it is puts its marks in place when the user
pauses (`pause`) or presses Enter. While the user types, the marks shown stay
as long as their words do, and a key drops what the last result said about
the words still in play. Text that freezes while the user types keeps the
model's last marks on it, since the model does not read locked text again,
and shows them at the next pause. A pause in the middle of a sentence shows
marks too, and a later pause can take one back.

**Where the mark is not seen.** The application draws the underline, and some
draw a dashed line like the dotted one under typed text (rich edit controls,
for example). The macOS input method shows neither this mark nor the one
below.

## Changed phrases

A phrase that the model wrote differently from the dictionary's draft is
underlined in blue while it is shown, and in its candidate list the model's
spelling has a ✦ at the end of its row
([windows-frontend.md](windows-frontend.md#live-conversion)). Without it
nothing on screen would say whether the model did anything. No setting
switches it off.

**What counts as changed.** The verifier (`Verified::changes`) compares its
result with the dictionary's own conversion of the same reading, under the
same locked text. A stretch between two word boundaries that both have,
written differently, is one change: `今日は良い転機` against `今日は良い天気` is
a change on `転機`. Only what the model read and confirmed, after the locked
text, is reported.

**How long it stays.** The line appears with the model's words, without
waiting for a pause, because the text changes at the same moment. It goes
away when the user types inside the phrase, chooses another candidate for it,
or commits. Text that freezes keeps its line. A phrase the user chose never
has it, nor does anything the model was not asked about: secure input,
private mode, sandboxed and elevated applications (live conversion is off
there), and a lane that is off or has not answered.

**After Space** a phrase keeps the line while it shows the model's text; a
phrase resized to other boundaries has it only if it still shows exactly what
the model wrote over its reading. The star stays on the model's text wherever
that stands on the page. Moving the selection away takes the line off the
phrase; moving it back to the model's text puts it back.

**What it does not say.** The line is common, on about every second sentence,
and says where the model acted, not whether it was right: of the 60
AJIMEE-Bench sentences, 27 of the 32 with a line at the end are right, and 25
of the 28 without one.

`bench typing --trace` prints both marks, `^` after a changed piece and `~`
after an unsure one: `とても きれい~ な 字^ です ね`, where the dictionary
writes `地`.

## In the engine host

The host runs one `Live` per composition, next to the `Session` it reads, so
that every frontend shows the same thing. The messages are in
[ipc-protocol.md](ipc-protocol.md); in short:

* **One owner of the reading.** With `EDIT` the host keeps the whole reading
  and the caret in it. The frontend sends what the user did: keys, Backspace,
  Delete, a caret move, Enter (`FLUSH`).
* **What to show** comes back in the reply to every request (`DISPLAY`: the
  pieces, the caret, the pending keys, and the suggestions of
  [suggestions.md](suggestions.md) while the caret is at the end). A run of
  `w` is not among the pending keys: it is letters of the reading, `ｗｗ`,
  until the key after it decides ([romaji.md](romaji.md)). Nor is the `n` of a
  word shown converted [with its `ん`](#an-n-at-the-end). Between keys a
  display is pushed when a result or a timer changed it. Every request gets a
  new revision, and a display is only pushed for the current one, after the
  reply that started it has been written: the frontend's rule "apply only the
  current revision" needs no exception.
* **The timer.** One thread of the host (`tsubame-live`) calls `Live::tick`
  when a composition asked for it. It is the only thread that pushes
  displays, so two pushes for one connection never overtake each other.
* **The lane.** Orders queue; a running verification is interrupted only if
  the policy asks (`interrupt`) or the composition ended. A result for an
  older revision goes to `Live::verified` all the same. After the order's
  `budget` no further pass over the text is started, nor one expected to end
  after it; the first pass always runs. Whatever `budget` says, the host
  abandons a verification that takes longer than its own limit (500 ms by
  default). In secure input and private mode
  ([user-data.md](user-data.md#private-mode)), and while the lane is not
  ready, the policy runs without a model.
* **Space and candidates.** `CONVERTING` says the candidate list opened or
  closed; `PHRASES` without fixed phrases splits the reading as it is
  displayed ([Space keeps the text](#space-keeps-the-text)); `DECIDE` passes
  phrases the user chose (`Live::decide`). The frontends do not use `DECIDE`:
  a candidate chosen after Space is committed when the user types on, so
  nothing the host does afterwards can replace it.
* **Commit.** Committing exactly what was shown, with words still in kana
  that the policy would have converted, teaches the learner nothing
  ([learning.md](learning.md#with-the-neural-lane)). Nor is the width of
  typed digits a correction: a frontend shows and commits them full-width,
  and the host compares them in its own width, half-width. Nor are keys still
  pending: a frontend that commits what is shown writes the `n` of `にほn` as
  `ん`, and the host, whose reading ends before it, counts it as part of what
  was shown.
* **Marks.** With `live.unsure` on and a frontend of protocol 10 or later the
  display marks unsure pieces, and the candidates of a phrase that holds one
  start with the model's alternative. With protocol 11 or later it also marks
  what the model changed, whatever `live.unsure` says. An older frontend gets
  no marks.
* **Reconversion** ([reconversion.md](reconversion.md)) is a conversion the
  user asked for by hand. It gives up a live composition under way, and its
  own composition is not live: no policy runs on it and nothing is pushed for
  it.
* **What is live.** A composition that starts in hiragana mode while live
  conversion is on. F6 to F10, another input mode or a lost host end that for
  the composition ([windows-frontend.md](windows-frontend.md#live-conversion)).

### The user's settings

Kept with the others ([user-data.md](user-data.md#settings)) and read when a
composition starts, so a change applies from the next one:

| Setting | Values | Default | |
| --- | --- | --- | --- |
| `live` | `on`, `off` | `on` | Live conversion. Off, text converts on Space |
| `live.preset` | `steady`, `eager`, `calm`, `held`, `raw` | `steady` | The display policy, by name |
| `live.policy` | a policy as [above](#settings-and-presets): one line of printable ASCII, at most 512 bytes | empty | Used instead of the preset while it is set. One that does not parse is refused |
| `live.enter` | `twice`, `shown`, `convert` | `twice` | What Enter does while part of the text is still kana |
| `live.unsure` | `on`, `off` | `on` | The marks under [unsure phrases](#unsure-phrases) |

`tsubame live off`, `tsubame live preset calm`, `tsubame live enter shown`
and `tsubame live policy calm,pause=500` change them, as `tsubame settings
set` does.

**Enter.** With `twice` the first Enter converts what is still kana and shows
it, and the second commits; if converting changes nothing on screen, the
first commits. `shown` commits what is on screen, kana included. `convert`
converts and commits in one press. Enter soon after the last key meets the
word at the caret still in kana: in the simulation, one key interval after
the last key, the screen is right for 37 of the 60 AJIMEE-Bench sentences,
and for 52 once the kana is converted (19 and 30 without a model). `twice`
gets the higher figure without committing text the user has not seen, at the
cost of a second Enter.

**Where live conversion is off whatever the setting says:**

* In a host that keeps no user data (on Windows, the one that serves elevated
  programs). It cannot read what the user chose, and an "off" must not be
  overridden.
* In Windows' sandboxed applications (Store applications, the Start menu).
  The policy's timer and pushes run on one thread shared by every connection,
  outside a sandboxed connection's time budget, so the requests are refused
  there ([ipc-security.md](ipc-security.md#the-contract-of-a-sandboxed-connection)).

### Space keeps the text

Space takes the composition from the policy and gives it to the user, phrase
by phrase. It converts the words still in kana and changes nothing else on
screen, a number no more than a word, whatever wrote it. Two parts do this:

* **The host cuts the displayed text into phrases**
  (`Session::phrases_shown`). The model writes numbers in digits
  (`１きんひゃくえん` → `1斤100円`), and `100` for `ひゃく` is a word no dictionary
  lists: it is one of the special words of
  [special-conversions.md](special-conversions.md), which only a search for a
  given text may use. So the session adds those the text needs and searches
  again. Where a part of the text still has no path (a word the lane knows
  and this connection does not, for example), the words on screen stand in
  for it, for this one search; they teach nothing. As a last resort the whole
  text is one phrase. The host never answers with a conversion of its own
  instead: that would undo every word the model had corrected.
* **The frontend keeps the width of the digits.** The host has typed digits
  half-width; the frontend shows them full-width while typing, and goes on
  doing so after Space (`Live::keep_on_screen` in `tsubame-frontend`). Enter
  commits what is shown, so a number has the same width with Space and
  without. The candidates of such a phrase come in the width on screen first
  and then as the host has them: `１００円`, `100円`, … Digits the model wrote
  for a number spelled in kana, and digits in a Latin word (`Windows11`), are
  half-width on screen and stay so.

## How it is measured

`tsubame bench typing` types every sentence of a benchmark in romaji, key by
key, on a **virtual clock**, and records every display. The dictionary lane
answers at once. The model's answers are the real model's; how long they take
is a parameter, so the results do not depend on the machine that runs it.

* **Model speed.** A request costs 11.8 ms per forward pass and 0.98 ms per
  token that the (simulated) key-value cache does not hold, at "model cost
  ×1": fitted to a GitHub-hosted runner with four logical cores and no GPU.
  ×4 is a machine that much slower, or busy; `none` is no model.
* **Pace.** A key every so many milliseconds; or `bursty`: 70 to 130 ms
  between keys, with pauses after punctuation and some particles; or
  `uneven400`: 400 ms at the median, unevenly, as [above](#an-n-at-the-end).
  Enter comes one key interval after the last key.
* **Typist.** The *exact* one types every reading right, a last `ん` as `nn`,
  or with `--one-n` as a single `n`. The *editing* one
  mistypes a vowel in 55 of 1,000 kana; 40 it fixes after 250 to 450 ms with
  Backspace, 15 it notices 3 to 8 kana later and fixes by moving the caret
  back. It looks at the display after punctuation and after its last key, and
  where a complete word before the caret is shown wrong it picks the
  reference's words up to that one from the candidates.
* **Sentences.** The first 60 of AJIMEE-Bench, and 60 of the KNB dev set,
  every 36th, so that all authors are in it ([evaluation.md](evaluation.md)).
  The KNB held-out set is never used for the display policy.

What is counted, with the names of the output:

* **Rewrites per 100 kana**: displays in which text already shown *converted*
  is replaced by other text. Kana turning into its conversion for the first
  time is not one: it is the conversion that was asked for. Nor is a display
  the typist caused by moving the caret or choosing. *On key* rewrites come
  with a key; *late* ones between keys, where nothing the user did explains
  them; *far* ones start 10 or more displayed characters behind the cursor.
* **Reach**: displayed characters from the first replaced one to the cursor.
* **First shown, final form**: for every character the reference converts,
  the time from typing it until it is first shown converted, and until it
  shows its right form for good.
* **Share of time**: of all character-time on screen while typing, how much
  was *wrong* (and how much of that was corrected later), and how much was
  *kana* still waiting to be converted.
* **Correct**: sentences right as displayed when Enter follows the last key
  (*shown*), or if that Enter converts what is still kana (*enter*); in how
  many it then commits text the typist had not seen (*unseen*); right once
  everything has settled (*end*); right when the engine is given the whole
  sentence at once (*whole*); settled text that is that result (*same*).
* **After an `n`**: how often the vowel after it replaced converted text.
* **Without waiting**: how often Space or Enter gives another text than it
  would once everything has settled, and how often that text is wrong where
  the dictionary alone is right: harm a model does by being late.
* The model's load (share of the time it was computing, time from a key to
  its result, forward passes per kana) and the two marks.

"Right" is judged word by word along the reference's path through the
lattice. Sentences whose reference the lattice cannot write are left out of
the time-based measures and count as wrong in the sentence counts. After an
edit the time-based measures look only at the part of the reading that agrees
with the reference.

**A run fails** if converted text ever goes back to kana, or if text the
typist chose is ever shown otherwise.

## With edits and through the host

**Mistakes and corrections** bring rewrites of their own: without a model,
`steady` makes 5.7 per 100 kana with the exact typist and 7.9 with the
editing one (`eager` 28.9 and 30.8, `calm` 0.6 and 2.7).

**Through the host, in real time.** `bench typing --through-host --live`
types the same actions into a real `tsubame-host` with its neural lane, with
real waits, and measures the displays it gets with the same code. CI does
this with 6 sentences: enough to hold the host to the two rules that fail a
run, too few to compare settings.

**The keystroke path.** The host runs the policy on the key's own request,
before it replies. `bench ipc` times that round trip (0.5.2, in CI on
GitHub's runners):

| | p50 | p95 | p99 |
| --- | ---: | ---: | ---: |
| a key, live conversion off | 36.8 µs | 46.7 µs | 54.1 µs |
| a key, live conversion on (`steady`) | 43.6 µs | 60.6 µs | 71.1 µs |
| the policy alone, in one process | 3.3 µs | 11.9 µs | 16.2 µs |

The goal for a key is 2 ms. While the model computes on the same four cores a
key takes longer, with live conversion off (median 157 µs) or on (176 µs).
Whether live conversion is on is asked when a key is released or the focus
changes, so that the key that starts a composition does not wait for it (only
on a new connection to the host does it).

## Limits

* **The default trades a visible delay for stability.** That far fewer
  rewrites are worth a word's delay is a judgement; nothing here measures it.
* **Space or Enter right after the last key comes before the model's
  answer.** The last word or two are then the dictionary's. In the simulation
  that gives another text than waiting in 8 of the 60 AJIMEE-Bench sentences,
  7 of them worse; one key interval later, in none. With a slower model it
  takes longer than that.
* **A slow model means drafts and corrections.** The host waits for it for at
  most 600 ms with the default. A model that is slow only sometimes (a busy
  machine) lengthens the wait of every word. If the model never keeps up, a
  typist who never pauses gets something between the dictionary's accuracy and
  the model's.
* **The pause follows the typist coarsely.** Somebody who is fast in bursts
  and slow in between gets the median's pause. Its factor and the limits of
  the patience are not tuned on anybody's typing.
* **With `adapt=off` a slow typist sees an `ん` for a `な`.** At a key every
  600 ms, longer than 1.5 × 350 ms, every `n` is followed by a pause: in the
  table [above](#an-n-at-the-end) that makes 3,087 rewrites instead of 626.
* **`eager` with `live.enter` at `shown` commits `この斜視ん`** if Enter follows
  the single `n` at once: that is what is on screen until the pause.
* **Words are the dictionary's words.** "The word at the cursor" is a segment
  of the lattice path, for a half-typed word often a fragment: `へいめ` is
  `へい|め`, so `へい` is released and shown as `兵` just before `平面` replaces
  it. `settle` addresses this at the price of delay.
* **A burst is recognised by timing alone.** Keys that queued up behind a
  slow application look like one; their text waits a little longer.
* **"Verified" means "the model did not object", once.** It may object after
  the next word. The flag for text that is final is `settled`.
* **The model is asked on every key**, although the answer for a half-typed
  word is mostly not shown: that request is what makes the answer for the
  word before it arrive in time.

### What the simulation cannot show

It counts every rewrite alike, wherever the eyes are, and cannot weigh a
rewrite against kana that waits, nor say whether the marks help a writer.
Real mistakes are of many kinds, and real pauses fall where the typist
thinks, which is where held-back words convert; typing through the host only
replays the simulated typists. The model's cost is a formula, with no
variance, no other program that wants the CPU and no cold start. And with 60
sentences per set, one or two more or less are noise.

## Running it

```sh
# Build with --features neural (docs/development.md); without --neural, no model.
target/release/tsubame bench typing --data data/ajimee/evaluation_items.json --items 60 \
    --neural --no-timings --score-cache answers.tsv \
    --policy steady --policy steady,hold=2 --typist exact,editing \
    --pace 120,bursty --model-speed 1,4,10,none

# Through a real host, in real time (needs tsubame-host and tsubame-infer):
target/release/tsubame bench typing --data data/ajimee/evaluation_items.json \
    --through-host --live --paced-items 6
```

`--score-cache` keeps the model's answers between runs, so that only the first
run is slow, and `--oracle` tries a policy without a model. `--trace 0` prints
every display of the first sentence; `--by-phrase` types every phrase as a
composition of its own, since short words are where a late answer hurts most.

The "Live conversion study" workflow (`.github/workflows/live-study.yml`)
runs every setting against model speed and typing pace, and the lane's
heuristics switched off one at a time. Run it after a change to the policy,
the verifier or the simulation. Two runs do not agree to the last digit:
where the model is nearly undecided, its answer can fall either way on
another processor.
